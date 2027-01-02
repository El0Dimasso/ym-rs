//! Сохранённые «Радио по треку» (аналог Spotify Song Radio): трек-семя и
//! похожие треки. Хранятся в `%APPDATA%\ym-rs\radios.json`.
//! Во время воспроизведения радио бесконечно продолжается обычной
//! радио-континуацией (`continue_radio`/`on_radio_batch`), новые треки
//! дописываются в сохранённое радио.

use crate::api;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

pub const RADIOS_V: u32 = 1;
/// Сколько радио держим в файле; старые вытесняются.
pub const RADIOS_MAX: usize = 30;
/// Максимум треков в одном сохранённом радио.
pub const RADIO_TRACKS_MAX: usize = 200;
/// Сколько треков собираем при создании радио.
pub const RADIO_BUILD_TRACKS: usize = 40;
/// Раз в сколько сохранённые радио автоматически пересобираются (6 часов).
pub const RADIO_TTL_MS: u64 = 6 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq)]
pub struct Radio {
    pub seed: api::Track,
    pub tracks: Vec<api::Track>,
    pub updated_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RadiosFile {
    pub v: u32,
    pub radios: Vec<Radio>,
}

impl Default for RadiosFile {
    fn default() -> Self {
        RadiosFile { v: RADIOS_V, radios: Vec::new() }
    }
}

pub fn radios_file() -> PathBuf {
    crate::config_dir().join("radios.json")
}

pub fn wall_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn radio_to_json(r: &Radio) -> Value {
    json!({
        "seed": api::track_to_json(&r.seed),
        "tracks": r.tracks.iter().map(api::track_to_json).collect::<Vec<_>>(),
        "updated_ms": r.updated_ms,
    })
}

fn radio_from_json(v: &Value) -> Option<Radio> {
    let seed_v = v.get("seed")?;
    let seed = api::tracks_from_json(&Value::Array(vec![seed_v.clone()])).into_iter().next()?;
    if seed.id.is_empty() {
        return None;
    }
    let tracks = api::tracks_from_json(v.get("tracks").unwrap_or(&Value::Null));
    Some(Radio {
        seed,
        tracks,
        updated_ms: v.get("updated_ms").and_then(|x| x.as_u64()).unwrap_or(0),
    })
}

pub fn radios_to_json(f: &RadiosFile) -> Value {
    json!({
        "v": f.v,
        "radios": f.radios.iter().map(radio_to_json).collect::<Vec<_>>(),
    })
}

pub fn radios_from_json(v: &Value) -> RadiosFile {
    let mut radios: Vec<Radio> = Vec::new();
    if let Some(arr) = v.get("radios").and_then(|x| x.as_array()) {
        for item in arr {
            if let Some(r) = radio_from_json(item) {
                if !radios.iter().any(|x| x.seed.id == r.seed.id) {
                    radios.push(r);
                }
            }
        }
    }
    RadiosFile {
        v: v.get("v").and_then(|x| x.as_u64()).unwrap_or(RADIOS_V as u64) as u32,
        radios,
    }
}

pub fn load() -> Option<RadiosFile> {
    load_from(&radios_file())
}

/// Загружает файл радио из произвольного пути (для тестов и профилей).
pub fn load_from(path: &std::path::Path) -> Option<RadiosFile> {
    let text = fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let file = radios_from_json(&v);
    if file.radios.is_empty() {
        return None;
    }
    Some(file)
}

pub fn save(file: &RadiosFile) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&radios_to_json(file)).map_err(|e| e.to_string())?;
    crate::store::write_atomic(&radios_file(), text.as_bytes())
}

/// Подпись радио в списках: «Радио: <исполнитель> — <трек>».
pub fn list_title(r: &Radio) -> String {
    if r.seed.artist.is_empty() {
        format!("Радио: {}", r.seed.title)
    } else {
        format!("Радио: {} — {}", r.seed.artist, r.seed.title)
    }
}

/// Дописывает новые треки в сохранённое радио, дедуп и лимит.
pub fn extend(r: &mut Radio, fresh: &[api::Track], now_ms: u64) {
    for t in fresh {
        if t.id.is_empty() || t.id == r.seed.id || r.tracks.iter().any(|x| x.id == t.id) {
            continue;
        }
        r.tracks.push(t.clone());
    }
    if r.tracks.len() > RADIO_TRACKS_MAX {
        r.tracks.truncate(RADIO_TRACKS_MAX);
    }
    r.updated_ms = now_ms;
}

/// Пора ли радио пересобрать в фоне: обновлялось больше 6 часов назад.
pub fn needs_auto_refresh(r: &Radio, now_ms: u64) -> bool {
    r.updated_ms == 0 || now_ms.saturating_sub(r.updated_ms) >= RADIO_TTL_MS
}

/// Заменяет треки радио свежей сборкой: семя всегда первым, дедуп, лимит,
/// `updated_ms = now_ms`.
pub fn replace_tracks(r: &mut Radio, tracks: Vec<api::Track>, now_ms: u64) {
    let mut out: Vec<api::Track> = Vec::with_capacity(tracks.len().min(RADIO_TRACKS_MAX));
    out.push(r.seed.clone());
    for t in tracks {
        if t.id.is_empty() || out.iter().any(|x| x.id == t.id) {
            continue;
        }
        out.push(t);
    }
    out.truncate(RADIO_TRACKS_MAX);
    r.tracks = out;
    r.updated_ms = now_ms;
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
            duration_ms: 180_000,
            album_id: String::new(),
            artist_id: String::new(),
            cover_uri: String::new(),
            lyrics_available: false,
            artists: Vec::new(),
        }
    }

    fn radio(seed: &str, tracks: &[&str], updated: u64) -> Radio {
        Radio {
            seed: tr(seed, "Seed"),
            tracks: tracks.iter().map(|id| tr(id, id)).collect(),
            updated_ms: updated,
        }
    }

    #[test]
    fn radios_json_roundtrip() {
        let f = RadiosFile {
            v: RADIOS_V,
            radios: vec![radio("s1", &["a", "b"], 111), radio("s2", &["c"], 222)],
        };
        let back = radios_from_json(&radios_to_json(&f));
        assert_eq!(back, f);
    }

    #[test]
    fn radios_dedup_by_seed_id() {
        let json = json!({
            "v": 1,
            "radios": [
                { "seed": api::track_to_json(&tr("s1", "One")), "tracks": [], "updated_ms": 1 },
                { "seed": api::track_to_json(&tr("s1", "One")), "tracks": [], "updated_ms": 2 },
                { "seed": { "id": "" }, "tracks": [], "updated_ms": 3 },
            ],
        });
        let f = radios_from_json(&json);
        assert_eq!(f.radios.len(), 1);
        assert_eq!(f.radios[0].updated_ms, 1);
    }

    #[test]
    fn radios_load_missing_file_is_none() {
        let path = std::env::temp_dir().join(format!("ym-rs-no-radios-{}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        assert!(load_from(&path).is_none());
        fs::write(&path, "{\"v\":1,\"radios\":[]}").unwrap();
        assert!(load_from(&path).is_none());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn extend_dedups_limits_and_touches_time() {
        let mut r = radio("seed", &["a", "b"], 10);
        r.tracks.truncate(RADIO_TRACKS_MAX - 1);
        let mut fresh = vec![tr("seed", "Seed"), tr("a", "A"), tr("", "Empty"), tr("c", "C")];
        for i in 0..(RADIO_TRACKS_MAX + 10) {
            fresh.push(tr(&format!("n{i}"), "N"));
        }
        extend(&mut r, &fresh, 999);
        assert_eq!(r.updated_ms, 999);
        assert_eq!(r.tracks.len(), RADIO_TRACKS_MAX);
        assert!(r.tracks.iter().all(|t| t.id != "seed"));
        assert_eq!(r.tracks.iter().filter(|t| t.id == "a").count(), 1);
        assert!(r.tracks.iter().any(|t| t.id == "c"));
    }

    #[test]
    fn list_title_uses_artist_dash_title() {
        let mut r = radio("s1", &[], 0);
        assert_eq!(list_title(&r), "Радио: Artist — Seed");
        r.seed.artist.clear();
        assert_eq!(list_title(&r), "Радио: Seed");
    }

    #[test]
    fn needs_auto_refresh_after_six_hours() {
        let now = 100 * RADIO_TTL_MS;
        let mut r = radio("s1", &[], now - RADIO_TTL_MS + 60_000);
        assert!(!needs_auto_refresh(&r, now));
        r.updated_ms = now - RADIO_TTL_MS;
        assert!(needs_auto_refresh(&r, now));
        r.updated_ms = 0;
        assert!(needs_auto_refresh(&r, now));
    }

    #[test]
    fn replace_tracks_puts_seed_first_dedups_and_limits() {
        let mut r = radio("seed", &["old"], 5);
        let mut fresh = vec![tr("a", "A"), tr("seed", "Seed"), tr("a", "A"), tr("", "Empty")];
        for i in 0..(RADIO_TRACKS_MAX + 5) {
            fresh.push(tr(&format!("x{i}"), "X"));
        }
        replace_tracks(&mut r, fresh, 12345);
        assert_eq!(r.tracks.len(), RADIO_TRACKS_MAX);
        assert_eq!(r.tracks[0].id, "seed");
        assert_eq!(r.tracks.iter().filter(|t| t.id == "seed").count(), 1);
        assert_eq!(r.tracks.iter().filter(|t| t.id == "a").count(), 1);
        assert!(r.tracks.iter().all(|t| t.id != "old"));
        assert_eq!(r.updated_ms, 12345);
    }
}
