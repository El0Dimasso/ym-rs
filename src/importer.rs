//! Перенос «Мне нравится» и публичных плейлистов из библиотеки другого
//! аккаунта Яндекс Музыки в текущий (по ссылке на профиль или плейлист).
//!
//! Источник читается без токена (публичные страницы), запись идёт в текущий
//! аккаунт: лайки добавляются пачками через `likes/tracks/add-multiple`,
//! плейлисты создаются и наполняются через `playlists/create` + `change`
//! (JSON-diff API). Повторный запуск безопасен: уже добавленные лайки и
//! плейлисты пропускаются, недостающие треки дописываются в плейлист.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use crate::api::{self, TrackKey};
use crate::ui::{post_event, UiEvent};

/// Сколько лайков отправляем одним запросом add-multiple.
pub const LIKE_BATCH: usize = 100;
/// Сколько треков вставляем в плейлист одним change-запросом.
pub const PLAYLIST_CHUNK: usize = 100;
/// Сколько плейлистов перечисляем в итоговом тексте.
pub const SUMMARY_PLAYLISTS: usize = 4;

/// Что переносим: всю публичную библиотеку профиля или один плейлист.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportSource {
    /// Лайки и публичные плейлисты профиля по логину.
    User { login: String },
    /// Один публичный плейлист профиля (`/users/<login>/playlists/<kind>`).
    UserPlaylist { login: String, kind: u64 },
    /// Публичный плейлист по ссылке `/playlists/<uuid>`.
    PlaylistUuid { uuid: String },
}

/// События фонового переноса для UI-потока.
#[derive(Clone, Debug)]
pub enum ImportEvent {
    Progress { gen: u64, text: String },
    Done { gen: u64, result: Result<ImportSummary, String> },
}

/// Итог одного перенесённого плейлиста.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedPlaylist {
    pub title: String,
    /// Сколько треков добавлено в текущий аккаунт.
    pub added: usize,
    /// Сколько треков уже было в аккаунте / дублей в источнике.
    pub skipped: usize,
    pub error: Option<String>,
}

/// Итог всего переноса.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportSummary {
    pub liked_added: usize,
    pub liked_skipped: usize,
    /// Плейлистов, которые уже были в аккаунте (не считая дополненных).
    pub skipped_playlists: usize,
    pub playlists: Vec<ImportedPlaylist>,
    /// Нефатальная ошибка (например, не удалось добавить часть лайков).
    pub error: Option<String>,
}

/// Состояние карточки «Перенос музыки» в настройках.
#[derive(Clone, Debug, Default)]
pub struct ImportUi {
    pub busy: bool,
    pub progress: String,
    pub summary: Option<ImportSummary>,
    pub error: Option<String>,
}

fn valid_login(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn valid_uuid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Разбирает ссылку на библиотеку/плейлист Яндекс Музыки.
///
/// Понимает:
/// - `https://music.yandex.ru/users/<login>/playlists` (и `music.yandex.com|by|kz|uz`);
/// - `https://music.yandex.ru/users/<login>` и просто `<login>` / `@<login>`;
/// - `https://music.yandex.ru/users/<login>/playlists/<kind>`;
/// - `https://music.yandex.ru/playlists/<uuid>` (ссылка «Поделиться»).
pub fn parse_library_link(input: &str) -> Result<ImportSource, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err("Вставьте ссылку на библиотеку или плейлист Яндекс Музыки".to_string());
    }
    let lower = raw.to_ascii_lowercase();
    let path: &str;
    let mut from_link = false;
    if let Some(pos) = lower.find("music.yandex.") {
        let after_domain = &raw[pos + "music.yandex.".len()..];
        match after_domain.find('/') {
            Some(i) => path = &after_domain[i + 1..],
            None => return Err("В ссылке нет пути к профилю или плейлисту".to_string()),
        }
        from_link = true;
    } else if lower.contains("://") || lower.contains("yandex.") || raw.contains(char::is_whitespace) {
        return Err(
            "Нужна ссылка вида https://music.yandex.ru/users/логин/playlists или ссылка на плейлист"
                .to_string(),
        );
    } else {
        path = raw;
    }
    let path = path.split(['?', '#']).next().unwrap_or("").trim_matches('/');
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Err("В ссылке нет логина или плейлиста".to_string());
    }
    let first = parts[0].to_ascii_lowercase();
    match first.as_str() {
        "users" | "user" => {
            if parts.len() < 2 || !valid_login(parts[1]) {
                return Err("Не удалось разобрать логин из ссылки".to_string());
            }
            let login = parts[1].to_string();
            let rest = &parts[2..];
            if rest.is_empty() || (rest.len() == 1 && rest[0].eq_ignore_ascii_case("playlists")) {
                Ok(ImportSource::User { login })
            } else if rest.len() >= 2 && rest[0].eq_ignore_ascii_case("playlists") {
                let kind: u64 = rest[1]
                    .parse()
                    .map_err(|_| "Номер плейлиста в ссылке должен быть числом".to_string())?;
                Ok(ImportSource::UserPlaylist { login, kind })
            } else {
                Err("Не понял ссылку: нужна страница …/users/логин/playlists или плейлист".to_string())
            }
        }
        "playlists" | "playlist" => {
            if parts.len() < 2 || !valid_uuid(parts[1]) {
                return Err("Не удалось разобрать идентификатор плейлиста из ссылки".to_string());
            }
            Ok(ImportSource::PlaylistUuid { uuid: parts[1].to_string() })
        }
        _ => {
            if !from_link && parts.len() == 1 {
                let login = parts[0].trim_start_matches('@');
                if !valid_login(login) {
                    return Err(
                        "Логин может содержать только латинские буквы, цифры, точку, дефис и подчёркивание"
                            .to_string(),
                    );
                }
                return Ok(ImportSource::User { login: login.to_string() });
            }
            Err("Нужна ссылка вида https://music.yandex.ru/users/логин/playlists или ссылка на плейлист"
                .to_string())
        }
    }
}

/// Запускает перенос в фоне. Прогресс и итог приходят через
/// `UiEvent::Import` с номером поколения `gen`; отмена — флагом `cancel`
/// (тогда `Done` не отправляется).
pub fn spawn_import(
    gen: u64,
    token: String,
    uid: String,
    source: ImportSource,
    cancel: Arc<AtomicBool>,
) {
    let _ = thread::Builder::new()
        .name("ym-import".into())
        .spawn(move || {
            let res = run_import(gen, &token, &uid, &source, &cancel, &mut |ev| {
                post_event(UiEvent::Import(ev));
            });
            if !cancel.load(Ordering::SeqCst) {
                post_event(UiEvent::Import(ImportEvent::Done { gen, result: res }));
            }
        });
}

/// Основной сценарий переноса (без сети не используется, но вынесен отдельно
/// от `spawn_import`, чтобы UI-события и логика были разделены).
fn run_import(
    gen: u64,
    token: &str,
    uid: &str,
    source: &ImportSource,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(ImportEvent),
) -> Result<ImportSummary, String> {
    let mut summary = ImportSummary::default();
    let progress = |emit: &mut dyn FnMut(ImportEvent), text: String| {
        emit(ImportEvent::Progress { gen, text });
    };

    progress(emit, "Читаю текущую библиотеку аккаунта…".to_string());
    let mut target_liked: HashSet<String> = api::liked_ids(token, uid)?.into_iter().collect();
    if cancel.load(Ordering::SeqCst) {
        return Ok(summary);
    }

    match source {
        ImportSource::User { login } => {
            progress(emit, format!("Читаю лайки профиля {login}…"));
            let likes = api::public_likes(login)?;
            let mut seen = HashSet::new();
            let new_ids: Vec<String> = likes
                .iter()
                .filter(|k| seen.insert(k.id.clone()))
                .filter(|k| !target_liked.contains(&k.id))
                .map(|k| k.id.clone())
                .collect();
            summary.liked_skipped = seen.len().saturating_sub(new_ids.len());
            let mut done = 0usize;
            for chunk in new_ids.chunks(LIKE_BATCH) {
                if cancel.load(Ordering::SeqCst) {
                    summary.liked_added = done;
                    return Ok(summary);
                }
                progress(emit, format!("Добавляю лайки: {done} из {}", new_ids.len()));
                match api::likes_add_multiple(token, uid, chunk) {
                    Ok(()) => {
                        done += chunk.len();
                        for id in chunk {
                            target_liked.insert(id.clone());
                        }
                    }
                    Err(e) => {
                        summary.error = Some(format!("Не удалось добавить лайки: {e}"));
                        break;
                    }
                }
            }
            summary.liked_added = done;

            if summary.error.is_none() {
                let playlists = api::public_playlists(login)?;
                let list: Vec<&api::Playlist> = playlists.iter().filter(|p| p.count > 0).collect();
                for (i, p) in list.iter().enumerate() {
                    if cancel.load(Ordering::SeqCst) {
                        return Ok(summary);
                    }
                    progress(
                        emit,
                        format!("Переношу плейлист «{}» ({}/{})", p.title, i + 1, list.len()),
                    );
                    match api::public_playlist_tracks(login, p.kind) {
                        Ok((title, keys)) => {
                            let title = if title.trim().is_empty() { p.title.clone() } else { title };
                            let item = transfer_playlist(gen, token, uid, &title, &keys, cancel, emit);
                            summary.playlists.push(item);
                        }
                        Err(e) => summary.playlists.push(ImportedPlaylist {
                            title: p.title.clone(),
                            added: 0,
                            skipped: 0,
                            error: Some(e),
                        }),
                    }
                }
            }
        }
        ImportSource::UserPlaylist { login, kind } => {
            progress(emit, format!("Читаю плейлист профиля {login}…"));
            let (title, keys) = api::public_playlist_tracks(login, *kind)?;
            summary.playlists.push(transfer_playlist(
                gen,
                token,
                uid,
                &fallback_title(&title),
                &keys,
                cancel,
                emit,
            ));
        }
        ImportSource::PlaylistUuid { uuid } => {
            progress(emit, "Читаю плейлист по ссылке…".to_string());
            let (title, keys) = api::public_playlist_tracks_by_uuid(uuid)?;
            summary.playlists.push(transfer_playlist(
                gen,
                token,
                uid,
                &fallback_title(&title),
                &keys,
                cancel,
                emit,
            ));
        }
    }
    Ok(summary)
}

fn fallback_title(title: &str) -> String {
    let t = title.trim();
    if t.is_empty() {
        "Плейлист из ссылки".to_string()
    } else {
        t.to_string()
    }
}

/// Переносит один плейлист: если в аккаунте уже есть плейлист с таким
/// названием — дописывает недостающие треки, иначе создаёт новый.
fn transfer_playlist(
    gen: u64,
    token: &str,
    uid: &str,
    title: &str,
    keys: &[TrackKey],
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(ImportEvent),
) -> ImportedPlaylist {
    // Дубли внутри исходного плейлиста пропускаем.
    let mut seen = HashSet::new();
    let uniq: Vec<TrackKey> = keys.iter().filter(|k| seen.insert(k.id.clone())).cloned().collect();
    let dup_skipped = keys.len().saturating_sub(uniq.len());
    if uniq.is_empty() {
        return ImportedPlaylist {
            title: title.to_string(),
            added: 0,
            skipped: keys.len(),
            error: None,
        };
    }
    // Ищем в аккаунте плейлист с тем же названием (для повторного запуска).
    let existing = match api::playlists(token, uid) {
        Ok(list) => {
            let key = title.trim().to_lowercase();
            if key.is_empty() {
                None
            } else {
                list.into_iter()
                    .find(|p| p.title.trim().to_lowercase() == key)
                    .map(|p| p.kind)
            }
        }
        Err(e) => {
            return ImportedPlaylist {
                title: title.to_string(),
                added: 0,
                skipped: 0,
                error: Some(e),
            }
        }
    };
    if let Some(kind) = existing {
        return match api::my_playlist_revision_keys(token, uid, kind) {
            Ok((revision, existing_keys)) => {
                let have: HashSet<String> = existing_keys.iter().map(|k| k.id.clone()).collect();
                let missing: Vec<TrackKey> =
                    uniq.iter().filter(|k| !have.contains(&k.id)).cloned().collect();
                let skipped = keys.len().saturating_sub(missing.len());
                if missing.is_empty() {
                    return ImportedPlaylist {
                        title: title.to_string(),
                        added: 0,
                        skipped,
                        error: None,
                    };
                }
                let mut rev = revision;
                let mut at = existing_keys.len();
                let (error, added) =
                    append_chunks(gen, token, uid, kind, &mut rev, &mut at, &missing, title, cancel, emit);
                ImportedPlaylist { title: title.to_string(), added, skipped, error }
            }
            Err(e) => ImportedPlaylist {
                title: title.to_string(),
                added: 0,
                skipped: 0,
                error: Some(e),
            },
        };
    }
    let mut edit = match api::create_playlist(token, uid, title) {
        Ok(e) => e,
        Err(e) => {
            return ImportedPlaylist {
                title: title.to_string(),
                added: 0,
                skipped: 0,
                error: Some(e),
            }
        }
    };
    let mut at = 0usize;
    let (error, added) =
        append_chunks(gen, token, uid, edit.kind, &mut edit.revision, &mut at, &uniq, title, cancel, emit);
    ImportedPlaylist {
        title: title.to_string(),
        added,
        skipped: dup_skipped,
        error,
    }
}

/// Вставляет `keys` в плейлист `kind` кусками по `PLAYLIST_CHUNK` треков,
/// начиная с позиции `*at`, обновляя `revision` и `at`. Возвращает ошибку
/// (если оборвалось) и количество реально добавленных треков.
#[allow(clippy::too_many_arguments)]
fn append_chunks(
    gen: u64,
    token: &str,
    uid: &str,
    kind: u64,
    revision: &mut u64,
    at: &mut usize,
    keys: &[TrackKey],
    title: &str,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(ImportEvent),
) -> (Option<String>, usize) {
    let total = *at + keys.len();
    let mut added = 0usize;
    for chunk in keys.chunks(PLAYLIST_CHUNK) {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        emit(ImportEvent::Progress {
            gen,
            text: format!("Переношу плейлист «{title}»: {} из {total}", *at),
        });
        match api::playlist_insert_tracks(token, uid, kind, *revision, *at, chunk) {
            Ok(new_rev) => {
                *revision = new_rev;
                *at += chunk.len();
                added += chunk.len();
            }
            Err(e) => return (Some(e), added),
        }
    }
    (None, added)
}

/// Итоговый текст для карточки в настройках.
pub fn format_summary(s: &ImportSummary) -> String {
    let mut out = String::new();
    if let Some(e) = &s.error {
        out.push_str(e);
        out.push('\n');
    }
    let mut head = format!("Готово. Лайков добавлено: {}.", s.liked_added);
    if s.liked_skipped > 0 {
        head.push_str(&format!(" Уже были: {}.", s.liked_skipped));
    }
    if s.skipped_playlists > 0 {
        head.push_str(&format!(" Плейлистов уже было: {}.", s.skipped_playlists));
    }
    out.push_str(&head);
    let shown = s.playlists.len().min(SUMMARY_PLAYLISTS);
    for p in &s.playlists[..shown] {
        out.push('\n');
        if let Some(e) = &p.error {
            out.push_str(&format!("• «{}» — ошибка: {}", p.title, e));
        } else if p.added == 0 {
            out.push_str(&format!("• «{}» — уже в аккаунте", p.title));
        } else if p.skipped > 0 {
            out.push_str(&format!("• «{}» — +{} (пропущено {})", p.title, p.added, p.skipped));
        } else {
            out.push_str(&format!("• «{}» — +{}", p.title, p.added));
        }
    }
    if s.playlists.len() > shown {
        out.push_str(&format!("\n…и ещё плейлистов: {}", s.playlists.len() - shown));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_library_link() {
        assert_eq!(
            parse_library_link("https://music.yandex.ru/users/yandex/playlists"),
            Ok(ImportSource::User { login: "yandex".into() })
        );
        assert_eq!(
            parse_library_link("  https://music.yandex.ru/users/alice/playlists/?utm=1#top  "),
            Ok(ImportSource::User { login: "alice".into() })
        );
        assert_eq!(
            parse_library_link("https://music.yandex.com/users/Bob"),
            Ok(ImportSource::User { login: "Bob".into() })
        );
        assert_eq!(
            parse_library_link("https://music.yandex.ru/users/alice/playlists/1003"),
            Ok(ImportSource::UserPlaylist { login: "alice".into(), kind: 1003 })
        );
        assert_eq!(
            parse_library_link("https://music.yandex.ru/playlists/5a0f5b6b-1234-4abc-9def-1234567890ab?from=share"),
            Ok(ImportSource::PlaylistUuid { uuid: "5a0f5b6b-1234-4abc-9def-1234567890ab".into() })
        );
        assert_eq!(
            parse_library_link("@my_login"),
            Ok(ImportSource::User { login: "my_login".into() })
        );
        assert_eq!(
            parse_library_link("my.login-2"),
            Ok(ImportSource::User { login: "my.login-2".into() })
        );
    }

    #[test]
    fn rejects_bad_links() {
        for bad in [
            "",
            "   ",
            "https://music.yandex.ru/users/",
            "https://music.yandex.ru/users/alice/playlists/abc",
            "https://example.com/users/alice/playlists",
            "https://music.yandex.ru/",
            "https://music.yandex.ru/playlists/",
            "два слова",
            "плохой@логин",
        ] {
            assert!(parse_library_link(bad).is_err(), "must reject {bad:?}");
        }
    }

    #[test]
    fn summary_text_lists_playlists_and_truncates() {
        let s = ImportSummary {
            liked_added: 120,
            liked_skipped: 5,
            skipped_playlists: 1,
            playlists: vec![
                ImportedPlaylist { title: "A".into(), added: 10, skipped: 2, error: None },
                ImportedPlaylist { title: "B".into(), added: 0, skipped: 7, error: None },
                ImportedPlaylist { title: "C".into(), added: 3, skipped: 0, error: None },
                ImportedPlaylist { title: "D".into(), added: 0, skipped: 0, error: Some("сбой".into()) },
                ImportedPlaylist { title: "E".into(), added: 1, skipped: 0, error: None },
            ],
            error: None,
        };
        let text = format_summary(&s);
        assert!(text.starts_with("Готово. Лайков добавлено: 120. Уже были: 5. Плейлистов уже было: 1."));
        assert!(text.contains("• «A» — +10 (пропущено 2)"));
        assert!(text.contains("• «B» — уже в аккаунте"));
        assert!(text.contains("• «D» — ошибка: сбой"));
        assert!(text.contains("…и ещё плейлистов: 1"));
        assert!(!text.contains("«E»"));
    }

    #[test]
    fn summary_text_likes_only() {
        let s = ImportSummary { liked_added: 42, ..Default::default() };
        assert_eq!(format_summary(&s), "Готово. Лайков добавлено: 42.");
    }
}
