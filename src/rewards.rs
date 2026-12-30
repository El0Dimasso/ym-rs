//! Тонармы-награды: условия открытия скинов и учёт прогресса (`rewards.json`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Пороги (часы прослушивания).
pub const HOURS_WOODBRASS: u64 = 100;
pub const HOURS_GOLD: u64 = 150;
pub const HOURS_CRYSTAL: u64 = 200;
/// Ночное прослушивание (23:00–03:00 по местному времени).
pub const NIGHT_MOON_MS: u64 = 3 * 3_600_000;
pub const NIGHT_SPACE_MS: u64 = 10 * 3_600_000;
/// Сколько запусков ИИ-волны нужно для «Стимпанка».
pub const VIBE_RUNS_STEAMPUNK: u32 = 15;
/// Сколько нужно прослушать в сессии, чтобы она засчиталась для «ночных»/«жанровых» наград.
pub const MIN_TRACK_LISTEN_MS: u64 = 10_000;

/// id скинов-наград в порядке `draw::TONEARM_SKINS` (индексы 3..13).
pub const REWARD_SKIN_IDS: [&str; 10] = [
    "crystal", "gold", "woodbrass", "neon", "newyear", "moon", "sakura", "steampunk", "space",
    "carbon",
];

#[derive(Clone, Debug, PartialEq)]
pub struct RewardsState {
    /// Суммарное ночное прослушивание, мс (тикает в `listen_tick`).
    pub night_ms: u64,
    /// Слышали трек исполнителя с жанром рок / фонк.
    pub rock_heard: bool,
    pub phonk_heard: bool,
    /// Слушали музыку в окне цветения сакуры (Токио, 20 марта — 10 апреля).
    pub sakura_ever: bool,
    /// Попробованные стили визуализатора: "place:style_id".
    pub viz_tried: BTreeSet<String>,
    /// Запуски ИИ-волны (непустой запрос в `submit_vibe_prompt`).
    pub vibe_runs: u32,
    /// Скины, которые уже когда-либо открывались (пригодится для уведомлений/будущих покупок).
    pub unlocked_ever: BTreeSet<String>,
    /// Кэш жанров исполнителей: artist_id -> genres (пустой vec = «нет жанров, не спрашивать снова»).
    pub genre_cache: BTreeMap<String, Vec<String>>,
}

impl Default for RewardsState {
    fn default() -> Self {
        RewardsState {
            night_ms: 0,
            rock_heard: false,
            phonk_heard: false,
            sakura_ever: false,
            viz_tried: BTreeSet::new(),
            vibe_runs: 0,
            unlocked_ever: BTreeSet::new(),
            genre_cache: BTreeMap::new(),
        }
    }
}

/// Снимок прогресса для отрисовки карточек.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RewardProgress {
    pub total_hours_ms: u64,
    pub night_ms: u64,
    pub rock_heard: bool,
    pub phonk_heard: bool,
    pub sakura_ever: bool,
    /// Сейчас идёт окно сакуры (Токио).
    pub sakura_active: bool,
    /// Сейчас идёт новогоднее окно (местное время).
    pub newyear_active: bool,
    pub viz_tried: usize,
    pub viz_total: usize,
    pub vibe_runs: u32,
}

pub fn rewards_file() -> std::path::PathBuf {
    crate::config_dir().join("rewards.json")
}

pub fn load_from(path: &Path) -> RewardsState {
    let Ok(text) = std::fs::read_to_string(path) else {
        return RewardsState::default();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return RewardsState::default();
    };
    let mut st = RewardsState::default();
    st.night_ms = v.get("night_ms").and_then(|x| x.as_u64()).unwrap_or(0);
    st.rock_heard = v
        .get("rock_heard")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    st.phonk_heard = v
        .get("phonk_heard")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    st.sakura_ever = v
        .get("sakura_ever")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    st.vibe_runs = v
        .get("vibe_runs")
        .and_then(|x| x.as_u64())
        .unwrap_or(0)
        .min(u32::MAX as u64) as u32;
    if let Some(arr) = v.get("viz_tried").and_then(|x| x.as_array()) {
        for s in arr {
            if let Some(s) = s.as_str() {
                st.viz_tried.insert(s.to_string());
            }
        }
    }
    if let Some(arr) = v.get("unlocked_ever").and_then(|x| x.as_array()) {
        for s in arr {
            if let Some(s) = s.as_str() {
                st.unlocked_ever.insert(s.to_string());
            }
        }
    }
    if let Some(obj) = v.get("genre_cache").and_then(|x| x.as_object()) {
        for (k, g) in obj {
            let list = g
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            st.genre_cache.insert(k.clone(), list);
        }
    }
    st
}

pub fn save_to(path: &Path, st: &RewardsState) -> Result<(), String> {
    let v = serde_json::json!({
        "v": 1,
        "night_ms": st.night_ms,
        "rock_heard": st.rock_heard,
        "phonk_heard": st.phonk_heard,
        "sakura_ever": st.sakura_ever,
        "vibe_runs": st.vibe_runs,
        "viz_tried": st.viz_tried.iter().collect::<Vec<_>>(),
        "unlocked_ever": st.unlocked_ever.iter().collect::<Vec<_>>(),
        "genre_cache": st.genre_cache,
    });
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    crate::store::write_atomic(path, text.as_bytes())
}

// -- Жанры (Карбон) ----------------------------------------------------------

pub fn is_rock_genre(g: &str) -> bool {
    g.to_ascii_lowercase().contains("rock")
}

pub fn is_phonk_genre(g: &str) -> bool {
    g.to_ascii_lowercase().contains("phonk")
}

/// Отмечает рок/фонк по списку жанров исполнителя. Возвращает `true`, если флаг поменялся.
pub fn note_genres(st: &mut RewardsState, genres: &[String]) -> bool {
    let mut changed = false;
    if !st.rock_heard && genres.iter().any(|g| is_rock_genre(g)) {
        st.rock_heard = true;
        changed = true;
    }
    if !st.phonk_heard && genres.iter().any(|g| is_phonk_genre(g)) {
        st.phonk_heard = true;
        changed = true;
    }
    changed
}

// -- Ночь (Лунное серебро, Комета) -------------------------------------------

/// Ночные часы по местному времени: 23, 0, 1, 2 (окно 23:00–03:00).
pub fn is_night_hour(hour: usize) -> bool {
    matches!(hour, 23 | 0 | 1 | 2)
}

pub fn add_night_ms(st: &mut RewardsState, hour: usize, ms: u64) -> bool {
    if ms == 0 || !is_night_hour(hour) {
        return false;
    }
    st.night_ms = st.night_ms.saturating_add(ms);
    true
}

// -- Календарные окна --------------------------------------------------------

/// Новогодний скин: 1 декабря — 14 января включительно (местное время).
pub fn newyear_active(month: u32, day: u32) -> bool {
    month == 12 || (month == 1 && day <= 14)
}

/// Сакура: 20 марта — 10 апреля включительно (Токио).
pub fn sakura_active_month_day(month: u32, day: u32) -> bool {
    (month == 3 && day >= 20) || (month == 4 && day <= 10)
}

/// (месяц, день) по токийскому времени (UTC+9, без перехода на летнее время) из unix-секунд.
pub fn tokyo_month_day(ts: u64) -> (u32, u32) {
    // Howard Hinnant, civil_from_days.
    let local = ts as i64 + 9 * 3600;
    let z = local.div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 }.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let _ = y;
    (m, d)
}

pub fn sakura_window_tokyo(ts: u64) -> bool {
    let (m, d) = tokyo_month_day(ts);
    sakura_active_month_day(m, d)
}

/// "2026-12-28" -> Some((12, 28)).
pub fn month_day_from_date(date: &str) -> Option<(u32, u32)> {
    let mut it = date.split('-');
    let _y = it.next()?;
    let m: u32 = it.next()?.parse().ok()?;
    let d: u32 = it.next()?.parse().ok()?;
    Some((m, d))
}

// -- Визуализаторы (Неон) ----------------------------------------------------

/// Запоминает выбранный стиль (`place` 0..3, id стиля). Возвращает `true`, если это новый стиль.
pub fn note_viz_style(st: &mut RewardsState, place: usize, style: &str) -> bool {
    if style.is_empty() {
        return false;
    }
    st.viz_tried.insert(format!("{place}:{style}"))
}

/// (сколько уникальных пар место:стиль опробовано, сколько всего есть).
pub fn viz_counts(tried: &BTreeSet<String>) -> (usize, usize) {
    use crate::ui::viz::VizPlace;
    let mut n = 0;
    let mut total = 0;
    for (pi, p) in VizPlace::ALL.iter().enumerate() {
        for def in p.styles() {
            total += 1;
            if tried.contains(&format!("{pi}:{}", def.id)) {
                n += 1;
            }
        }
    }
    (n, total)
}

// -- Прогресс и условия ------------------------------------------------------

pub fn progress(st: &RewardsState, total_ms: u64, now: &crate::listen::Stamp) -> RewardProgress {
    let (m, d) = month_day_from_date(&now.date).unwrap_or((1, 1));
    let (viz_tried, viz_total) = viz_counts(&st.viz_tried);
    RewardProgress {
        total_hours_ms: total_ms,
        night_ms: st.night_ms,
        rock_heard: st.rock_heard,
        phonk_heard: st.phonk_heard,
        sakura_ever: st.sakura_ever,
        sakura_active: sakura_window_tokyo(now.ts),
        newyear_active: newyear_active(m, d),
        viz_tried,
        viz_total,
        vibe_runs: st.vibe_runs,
    }
}

/// Открыт ли скин. Базовые (`chrome`/`classic`/`photo`) и неизвестные id — открыты.
pub fn is_skin_unlocked(id: &str, _st: &RewardsState, p: &RewardProgress) -> bool {
    match id {
        "crystal" => p.total_hours_ms >= HOURS_CRYSTAL * 3_600_000,
        "gold" => p.total_hours_ms >= HOURS_GOLD * 3_600_000,
        "woodbrass" => p.total_hours_ms >= HOURS_WOODBRASS * 3_600_000,
        "moon" => p.night_ms >= NIGHT_MOON_MS,
        "space" => p.night_ms >= NIGHT_SPACE_MS,
        "carbon" => p.rock_heard || p.phonk_heard,
        "sakura" => p.sakura_ever,
        "neon" => p.viz_total > 0 && p.viz_tried >= p.viz_total,
        "steampunk" => p.vibe_runs >= VIBE_RUNS_STEAMPUNK,
        "newyear" => p.newyear_active,
        _ => true,
    }
}

/// Условие открытия текстом для `status_text`, когда пользователь кликнул по закрытому тонару.
pub fn locked_message(id: &str, title: &str, p: &RewardProgress) -> String {
    match id {
        "newyear" => format!("Тонарм «{title}» откроется 1 декабря"),
        "neon" => format!(
            "Тонарм «{title}» ещё закрыт: попробуйте все стили визуализатора ({}/{})",
            p.viz_tried, p.viz_total
        ),
        "steampunk" => format!(
            "Тонарм «{title}» ещё закрыт: запусков ИИ-волны {}/{}",
            p.vibe_runs, VIBE_RUNS_STEAMPUNK
        ),
        "sakura" => format!(
            "Тонарм «{title}» ещё закрыт: слушайте музыку 20 марта — 10 апреля (Токио)"
        ),
        _ => format!("Тонарм «{title}» ещё закрыт"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress_with(total_ms: u64, night_ms: u64) -> RewardProgress {
        RewardProgress {
            total_hours_ms: total_ms,
            night_ms,
            viz_total: 9,
            ..Default::default()
        }
    }

    #[test]
    fn newyear_window_boundaries() {
        for (m, d) in [(12, 1), (12, 31), (1, 14)] {
            assert!(newyear_active(m, d), "{m}-{d}");
        }
        for (m, d) in [(1, 15), (11, 30), (6, 1)] {
            assert!(!newyear_active(m, d), "{m}-{d}");
        }
    }

    #[test]
    fn sakura_window_boundaries() {
        for (m, d) in [(3, 20), (3, 31), (4, 1), (4, 10)] {
            assert!(sakura_active_month_day(m, d), "{m}-{d}");
        }
        for (m, d) in [(3, 19), (4, 11), (12, 20)] {
            assert!(!sakura_active_month_day(m, d), "{m}-{d}");
        }
    }

    #[test]
    fn tokyo_date_boundaries() {
        assert_eq!(tokyo_month_day(1773932399), (3, 19));
        assert!(!sakura_window_tokyo(1773932399));
        assert_eq!(tokyo_month_day(1773932400), (3, 20));
        assert!(sakura_window_tokyo(1773932400));
        assert_eq!(tokyo_month_day(1775833199), (4, 10));
        assert!(sakura_window_tokyo(1775833199));
        assert_eq!(tokyo_month_day(1775833200), (4, 11));
        assert!(!sakura_window_tokyo(1775833200));
    }

    #[test]
    fn night_hours() {
        assert!(!is_night_hour(22));
        assert!(!is_night_hour(3));
        for h in [23, 0, 1, 2] {
            assert!(is_night_hour(h));
        }
        let mut st = RewardsState::default();
        assert!(add_night_ms(&mut st, 23, 1000));
        assert!(!add_night_ms(&mut st, 12, 1000));
        assert!(!add_night_ms(&mut st, 0, 0));
        assert_eq!(st.night_ms, 1000);
    }

    #[test]
    fn note_genres_sets_flags() {
        let mut st = RewardsState::default();
        assert!(note_genres(&mut st, &["rock".into()]));
        assert!(st.rock_heard && !st.phonk_heard);
        assert!(!note_genres(&mut st, &["hardrock".into(), "pop".into()]));

        let mut st = RewardsState::default();
        assert!(note_genres(&mut st, &["phonkgenre".into()]));
        assert!(st.phonk_heard && !st.rock_heard);

        let mut st = RewardsState::default();
        assert!(note_genres(&mut st, &["hardrock".into(), "pop".into()]));
        assert!(st.rock_heard);
        assert!(note_genres(&mut st, &["phonk".into()]));
        assert!(st.phonk_heard);

        let mut st = RewardsState::default();
        assert!(!note_genres(&mut st, &["pop".into(), "electronic".into()]));
        assert!(!st.rock_heard && !st.phonk_heard);
    }

    #[test]
    fn unlock_conditions_and_boundaries() {
        let base = progress_with(0, 0);
        assert!(is_skin_unlocked("chrome", &RewardsState::default(), &base));
        assert!(is_skin_unlocked("classic", &RewardsState::default(), &base));
        assert!(is_skin_unlocked("photo", &RewardsState::default(), &base));
        assert!(!is_skin_unlocked("crystal", &RewardsState::default(), &base));
        assert!(!is_skin_unlocked("gold", &RewardsState::default(), &base));
        assert!(!is_skin_unlocked("woodbrass", &RewardsState::default(), &base));

        let st = RewardsState::default();
        assert!(!is_skin_unlocked("woodbrass", &st, &progress_with(100 * 3_600_000 - 1, 0)));
        assert!(is_skin_unlocked("woodbrass", &st, &progress_with(100 * 3_600_000, 0)));
        assert!(!is_skin_unlocked("gold", &st, &progress_with(150 * 3_600_000 - 1, 0)));
        assert!(is_skin_unlocked("gold", &st, &progress_with(150 * 3_600_000, 0)));
        assert!(!is_skin_unlocked("crystal", &st, &progress_with(200 * 3_600_000 - 1, 0)));
        assert!(is_skin_unlocked("crystal", &st, &progress_with(200 * 3_600_000, 0)));

        assert!(!is_skin_unlocked("moon", &st, &progress_with(0, NIGHT_MOON_MS - 1)));
        assert!(is_skin_unlocked("moon", &st, &progress_with(0, NIGHT_MOON_MS)));
        assert!(!is_skin_unlocked("space", &st, &progress_with(0, NIGHT_SPACE_MS - 1)));
        assert!(is_skin_unlocked("space", &st, &progress_with(0, NIGHT_SPACE_MS)));

        let mut p = progress_with(0, 0);
        p.rock_heard = true;
        assert!(is_skin_unlocked("carbon", &st, &p));
        let mut p = progress_with(0, 0);
        p.phonk_heard = true;
        assert!(is_skin_unlocked("carbon", &st, &p));

        let mut p = progress_with(0, 0);
        p.viz_tried = p.viz_total;
        assert!(is_skin_unlocked("neon", &st, &p));
        p.viz_tried = p.viz_total - 1;
        assert!(!is_skin_unlocked("neon", &st, &p));

        let mut p = progress_with(0, 0);
        p.vibe_runs = 14;
        assert!(!is_skin_unlocked("steampunk", &st, &p));
        p.vibe_runs = 15;
        assert!(is_skin_unlocked("steampunk", &st, &p));

        let mut p = progress_with(0, 0);
        p.newyear_active = true;
        assert!(is_skin_unlocked("newyear", &st, &p));
        p.newyear_active = false;
        assert!(!is_skin_unlocked("newyear", &st, &p));

        let mut p = progress_with(0, 0);
        p.sakura_ever = true;
        assert!(is_skin_unlocked("sakura", &st, &p));
        p.sakura_ever = false;
        assert!(!is_skin_unlocked("sakura", &st, &p));
    }

    #[test]
    fn locked_message_mentions_progress() {
        let p = RewardProgress {
            viz_tried: 4,
            viz_total: 9,
            vibe_runs: 3,
            ..Default::default()
        };
        assert!(locked_message("neon", "Неон", &p).contains("4/9"));
        assert!(locked_message("steampunk", "Стимпанк", &p).contains("3/15"));
        assert!(locked_message("newyear", "Новогодний", &p).contains("1 декабря"));
        assert!(locked_message("crystal", "Хрусталь", &p).contains("Хрусталь"));
    }

    #[test]
    fn viz_style_counting_is_dynamic() {
        use crate::ui::viz::VizPlace;
        let total: usize = VizPlace::ALL.iter().map(|p| p.styles().len()).sum();
        assert_eq!(viz_counts(&BTreeSet::new()), (0, total));

        let mut st = RewardsState::default();
        let mut tried = BTreeSet::new();
        for (pi, place) in VizPlace::ALL.iter().enumerate() {
            for def in place.styles() {
                assert!(note_viz_style(&mut st, pi, def.id));
                assert!(!note_viz_style(&mut st, pi, def.id));
                tried.insert(format!("{pi}:{}", def.id));
            }
        }
        assert_eq!(viz_counts(&st.viz_tried), (total, total));
        assert_eq!(viz_counts(&tried), (total, total));

        let mut extra = tried.clone();
        extra.insert("9:nonsense".into());
        extra.insert("junk".into());
        assert_eq!(viz_counts(&extra), (total, total));
        assert!(!note_viz_style(&mut st, 0, ""));
    }

    #[test]
    fn state_roundtrip_and_bad_json() {
        let dir = std::env::temp_dir().join(format!("ym-rs-rewards-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rewards.json");
        let _ = std::fs::remove_file(&path);

        assert_eq!(load_from(&path), RewardsState::default());

        let mut st = RewardsState::default();
        st.night_ms = 123_456;
        st.rock_heard = true;
        st.phonk_heard = true;
        st.sakura_ever = true;
        st.viz_tried.insert("0:aurora".into());
        st.viz_tried.insert("2:ribbon".into());
        st.vibe_runs = 7;
        st.unlocked_ever.insert("gold".into());
        st.genre_cache.insert("42".into(), vec!["rock".into(), "pop".into()]);
        st.genre_cache.insert("43".into(), vec![]);
        save_to(&path, &st).unwrap();
        assert_eq!(load_from(&path), st);

        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(load_from(&path), RewardsState::default());

        std::fs::write(&path, r#"{"night_ms":5,"unknown":"x","vibe_runs":"bad"}"#).unwrap();
        let partial = load_from(&path);
        assert_eq!(partial.night_ms, 5);
        assert_eq!(partial.vibe_runs, 0);
        assert!(!partial.rock_heard);
        assert!(partial.viz_tried.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn month_day_parser() {
        assert_eq!(month_day_from_date("2026-12-28"), Some((12, 28)));
        assert_eq!(month_day_from_date(""), None);
        assert_eq!(month_day_from_date("2026"), None);
        assert_eq!(month_day_from_date("2026-xx-01"), None);
    }
}
