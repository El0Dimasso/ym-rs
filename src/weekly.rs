//! Недельные рекомендации Яндекса: полка «Собираем для вас» (Премьера,
//! Дежавю, …), зафиксированная на неделю в `%APPDATA%\ym-rs\weekly_recs.json`.

use crate::api;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

pub const WEEKLY_V: u32 = 1;
pub const WEEK_MS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const WEEKLY_SHELF_TITLE: &str = "Собираем для вас";
pub const WEEKLY_MAX_PLAYLISTS: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct WeeklyPlaylist {
    pub uid: String,
    pub kind: u64,
    pub title: String,
    pub cover_uri: String,
    pub tracks: Vec<api::Track>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeeklyFile {
    pub v: u32,
    pub updated_ms: u64,
    pub playlists: Vec<WeeklyPlaylist>,
}

impl Default for WeeklyFile {
    fn default() -> Self {
        WeeklyFile { v: WEEKLY_V, updated_ms: 0, playlists: Vec::new() }
    }
}

pub fn weekly_file() -> PathBuf {
    crate::config_dir().join("weekly_recs.json")
}

pub fn wall_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Номер календарной недели (с 1 января 1970, UTC): меняется раз в 7 дней.
pub fn week_for(now_ms: u64) -> u64 {
    now_ms / WEEK_MS
}

pub fn is_fresh(file: &WeeklyFile, now_ms: u64) -> bool {
    file.updated_ms > 0 && week_for(file.updated_ms) == week_for(now_ms)
}

pub fn needs_refresh(file: Option<&WeeklyFile>, now_ms: u64) -> bool {
    match file {
        None => true,
        Some(f) => !is_fresh(f, now_ms),
    }
}

pub fn find_playlist<'a>(file: &'a WeeklyFile, uid: &str, kind: u64) -> Option<&'a WeeklyPlaylist> {
    file.playlists.iter().find(|p| p.uid == uid && p.kind == kind)
}

fn playlist_to_json(p: &WeeklyPlaylist) -> Value {
    json!({
        "uid": p.uid,
        "kind": p.kind,
        "title": p.title,
        "cover_uri": p.cover_uri,
        "tracks": p.tracks.iter().map(api::track_to_json).collect::<Vec<_>>(),
    })
}

fn playlist_from_json(p: &Value) -> Option<WeeklyPlaylist> {
    let uid = p.get("uid")?.as_str()?.to_string();
    let kind = p.get("kind")?.as_u64()?;
    if uid.is_empty() {
        return None;
    }
    let tracks = api::tracks_from_json(p.get("tracks").unwrap_or(&Value::Null));
    Some(WeeklyPlaylist {
        uid,
        kind,
        title: p.get("title").and_then(|x| x.as_str()).unwrap_or("Плейлист").to_string(),
        cover_uri: p.get("cover_uri").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        tracks,
    })
}

pub fn weekly_to_json(f: &WeeklyFile) -> Value {
    json!({
        "v": f.v,
        "updated_ms": f.updated_ms,
        "playlists": f.playlists.iter().map(playlist_to_json).collect::<Vec<_>>(),
    })
}

pub fn weekly_from_json(v: &Value) -> WeeklyFile {
    let mut playlists: Vec<WeeklyPlaylist> = Vec::new();
    if let Some(arr) = v.get("playlists").and_then(|x| x.as_array()) {
        for p in arr {
            if let Some(wp) = playlist_from_json(p) {
                if !playlists.iter().any(|x| x.uid == wp.uid && x.kind == wp.kind) {
                    playlists.push(wp);
                }
            }
        }
    }
    WeeklyFile {
        v: v.get("v").and_then(|x| x.as_u64()).unwrap_or(WEEKLY_V as u64) as u32,
        updated_ms: v.get("updated_ms").and_then(|x| x.as_u64()).unwrap_or(0),
        playlists,
    }
}

pub fn load() -> Option<WeeklyFile> {
    load_from(&weekly_file())
}

/// Загружает недельный кэш из произвольного пути (для тестов).
pub fn load_from(path: &std::path::Path) -> Option<WeeklyFile> {
    let text = fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let file = weekly_from_json(&v);
    if file.playlists.is_empty() {
        return None;
    }
    Some(file)
}

pub fn save(file: &WeeklyFile) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&weekly_to_json(file)).map_err(|e| e.to_string())?;
    crate::store::write_atomic(&weekly_file(), text.as_bytes())
}

/// Ищет полку «Собираем для вас» в наборе полок.
pub fn find_shelf(shelves: &[api::Shelf]) -> Option<&api::Shelf> {
    shelves.iter().find(|s| s.title == WEEKLY_SHELF_TITLE)
}

/// Чистое извлечение плейлистов из полки (для тестов и `refresh_from`).
pub fn shelf_playlists(shelf: &api::Shelf) -> Vec<(String, u64, String, String)> {
    shelf
        .items
        .iter()
        .filter_map(|card| match card {
            api::Card::Playlist(p) if !p.uid.is_empty() => {
                Some((p.uid.clone(), p.kind, p.title.clone(), p.cover_uri.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Собирает свежий WeeklyFile из полок landing/feed и треков найденных плейлистов.
pub fn refresh_from(token: &str, landing: &[api::Shelf], feed: &[api::Shelf], now_ms: u64) -> Result<WeeklyFile, String> {
    let shelf = find_shelf(landing)
        .or_else(|| find_shelf(feed))
        .ok_or_else(|| "На главной нет полки «Собираем для вас»".to_string())?;
    let mut out: Vec<WeeklyPlaylist> = Vec::new();
    let mut last_err: Option<String> = None;
    for (uid, kind, title, cover_uri) in shelf_playlists(shelf) {
        if out.len() >= WEEKLY_MAX_PLAYLISTS {
            break;
        }
        match api::playlist_tracks(token, &uid, kind) {
            Ok(tracks) if !tracks.is_empty() => out.push(WeeklyPlaylist { uid, kind, title, cover_uri, tracks }),
            Ok(_) => {}
            Err(e) => last_err = Some(e),
        }
    }
    if out.is_empty() {
        return Err(last_err.unwrap_or_else(|| "В полке «Собираем для вас» нет плейлистов".to_string()));
    }
    Ok(WeeklyFile { v: WEEKLY_V, updated_ms: now_ms, playlists: out })
}

/// Полный цикл: landing + feed → refresh_from (вызывается в воркере).
pub fn refresh(token: &str) -> Result<WeeklyFile, String> {
    let landing = api::landing(token)?;
    let feed = api::feed(token).unwrap_or_default();
    refresh_from(token, &landing, &feed, wall_now_ms())
}

/// Заменяет карточки полки «Собираем для вас» карточками из кэша.
pub fn apply_to_shelves(shelves: &mut [api::Shelf], file: &WeeklyFile) {
    for shelf in shelves.iter_mut() {
        if shelf.title != WEEKLY_SHELF_TITLE {
            continue;
        }
        let cards: Vec<api::Card> = file
            .playlists
            .iter()
            .map(|p| {
                api::Card::Playlist(api::Playlist {
                    uid: p.uid.clone(),
                    kind: p.kind,
                    title: p.title.clone(),
                    count: p.tracks.len() as u64,
                    cover_uri: p.cover_uri.clone(),
                    owner_login: "yandex".to_string(),
                })
            })
            .collect();
        if !cards.is_empty() {
            shelf.items = cards;
        }
    }
}

const MONTHS: [&str; 12] = [
    "января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября",
    "октября", "ноября", "декабря",
];

/// Гражданская дата из числа дней с 1970-01-01 (алгоритм Говарда Хиннанта).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// «29 декабря 2026» по UTC-миллисекундам.
pub fn fmt_day(ts_ms: u64) -> String {
    let days = (ts_ms / 86_400_000) as i64;
    let (y, m, d) = civil_from_days(days);
    format!("{} {} {}", d, MONTHS[(m.clamp(1, 12) - 1) as usize], y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tr(id: &str, title: &str) -> api::Track {
        api::Track {
            id: id.to_string(),
            title: title.to_string(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            duration_ms: 200_000,
            album_id: String::new(),
            artist_id: String::new(),
            cover_uri: String::new(),
            lyrics_available: false,
            artists: Vec::new(),
        }
    }

    #[test]
    fn fmt_day_known_dates() {
        assert_eq!(fmt_day(0), "1 января 1970");
        assert_eq!(fmt_day(1798549200000), "29 декабря 2026");
        assert_eq!(fmt_day(951782400000), "29 февраля 2000");
        assert_eq!(fmt_day(4102444800000), "1 января 2100");
    }

    #[test]
    fn week_for_and_fresh() {
        let f = WeeklyFile { v: WEEKLY_V, updated_ms: WEEK_MS * 2800 + 5, playlists: vec![] };
        assert!(is_fresh(&f, WEEK_MS * 2800 + WEEK_MS - 1));
        assert!(is_fresh(&f, WEEK_MS * 2800));
        assert!(!is_fresh(&f, WEEK_MS * 2801));
        assert!(!is_fresh(&WeeklyFile::default(), WEEK_MS * 5));
        assert!(needs_refresh(None, 123));
        assert!(!needs_refresh(Some(&f), WEEK_MS * 2800));
        assert!(needs_refresh(Some(&f), WEEK_MS * 2802));
    }

    #[test]
    fn weekly_json_roundtrip() {
        let f = WeeklyFile {
            v: WEEKLY_V,
            updated_ms: 99,
            playlists: vec![
                WeeklyPlaylist {
                    uid: "u1".into(),
                    kind: 42,
                    title: "Премьера".into(),
                    cover_uri: "cover1".into(),
                    tracks: vec![tr("a", "A")],
                },
                WeeklyPlaylist {
                    uid: "u2".into(),
                    kind: 7,
                    title: "Дежавю".into(),
                    cover_uri: "cover2".into(),
                    tracks: vec![tr("b", "B"), tr("c", "C")],
                },
            ],
        };
        let mut j = weekly_to_json(&f);
        // Duplicate (uid, kind) must be dropped on load.
        j["playlists"].as_array_mut().unwrap().push(playlist_to_json(&f.playlists[0]));
        assert_eq!(weekly_from_json(&j), f);
    }

    #[test]
    fn apply_to_shelves_replaces_cards() {
        let mut shelves = vec![
            api::Shelf {
                title: "Другое".into(),
                items: vec![api::Card::Playlist(api::Playlist { uid: "old".into(), kind: 1, title: "Old".into(), ..Default::default() })],
            },
            api::Shelf {
                title: WEEKLY_SHELF_TITLE.into(),
                items: vec![
                    api::Card::Playlist(api::Playlist { uid: "live".into(), kind: 9, title: "Live".into(), ..Default::default() }),
                    api::Card::Album(api::Album { id: "al".into(), title: "Album".into(), ..Default::default() }),
                ],
            },
        ];
        let file = WeeklyFile {
            v: WEEKLY_V,
            updated_ms: 5,
            playlists: vec![WeeklyPlaylist {
                uid: "cached".into(),
                kind: 3,
                title: "Премьера".into(),
                cover_uri: "c".into(),
                tracks: vec![tr("1", "One"), tr("2", "Two")],
            }],
        };
        apply_to_shelves(&mut shelves, &file);
        assert_eq!(shelves[0].items.len(), 1);
        let items = &shelves[1].items;
        assert_eq!(items.len(), 1);
        match &items[0] {
            api::Card::Playlist(p) => {
                assert_eq!(p.uid, "cached");
                assert_eq!(p.kind, 3);
                assert_eq!(p.count, 2);
                assert_eq!(p.title, "Премьера");
            }
            _ => panic!("expected playlist card"),
        }
    }

    #[test]
    fn shelf_playlists_extracts_only_playlists() {
        let shelf = api::Shelf {
            title: WEEKLY_SHELF_TITLE.into(),
            items: vec![
                api::Card::Playlist(api::Playlist { uid: "u1".into(), kind: 11, title: "Премьера".into(), cover_uri: "cv".into(), ..Default::default() }),
                api::Card::Album(api::Album { id: "a1".into(), ..Default::default() }),
                api::Card::Playlist(api::Playlist { uid: "".into(), kind: 12, title: "Bad".into(), ..Default::default() }),
            ],
        };
        assert_eq!(shelf_playlists(&shelf), vec![("u1".into(), 11, "Премьера".into(), "cv".into())]);
    }

    #[test]
    fn load_missing_and_empty_is_none() {
        let path = std::env::temp_dir().join(format!("ym-rs-no-weekly-{}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        assert!(load_from(&path).is_none());
        fs::write(&path, "{\"v\":1,\"updated_ms\":1,\"playlists\":[]}").unwrap();
        assert!(load_from(&path).is_none());
        let _ = fs::remove_file(&path);
    }
}
