//! Local UI snapshot, settings and atomic file helpers.

use crate::api;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const SNAPSHOT_V: u32 = 1;
const LAST_TRACKS_CAP: usize = 500;

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub uid: String,
    pub login: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LastView {
    Home,
    Liked,
    Playlist { uid: String, kind: u64, scroll: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub struct LastTracks {
    pub uid: String,
    pub kind: u64,
    pub tracks: Vec<api::Track>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub maximized: bool,
}

/// Saved «Волна по настроению» plan and the tracks it collected (spec 5.15).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct VibeSnapshot {
    pub prompt: String,
    pub title: String,
    pub stations: Vec<String>,
    /// Optional mood preset (`active`/`fun`/`calm`/`sad`).
    pub mood: Option<String>,
    pub tracks: Vec<api::Track>,
}

pub const VIBE_TRACKS_CAP: usize = 500;

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Profile this snapshot belongs to ("yandex" or "spotify").
    pub profile: String,
    pub account: Option<Account>,
    pub playlists: Vec<api::Playlist>,
    pub liked_count: u64,
    pub last_view: LastView,
    pub last_tracks: Option<LastTracks>,
    pub window: Option<WindowState>,
    pub vibe: Option<VibeSnapshot>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot {
            profile: crate::PROFILE_YANDEX.to_string(),
            account: None,
            playlists: Vec::new(),
            liked_count: 0,
            last_view: LastView::Home,
            last_tracks: None,
            window: None,
            vibe: None,
        }
    }
}

/// Optional LLM assistance for «Моя волна» (spec 5.10/5.15); off by default.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AiWave {
    pub enabled: bool,
    pub endpoint: String,
    pub model: String,
    pub api_key: String,
}

/// Style and bipolar strength (-100..100) of one visualizer place.
#[derive(Clone, Debug, PartialEq)]
pub struct VizSetting {
    pub style: String,
    pub strength: i16,
}

impl VizSetting {
    pub fn for_place(p: crate::ui::viz::VizPlace) -> Self {
        Self {
            style: p.default_style().to_string(),
            strength: crate::ui::viz::STRENGTH_DEFAULT,
        }
    }
}

/// Ссылка на плейлист, закреплённый в боковой панели.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedPlaylist {
    pub uid: String,
    pub kind: u64,
}

/// Переключает закрепление плейлиста в списке. Возвращает true, если теперь закреплён.
pub fn toggle_pinned(list: &mut Vec<PinnedPlaylist>, owner_uid: &str, kind: u64) -> bool {
    if let Some(pos) = list.iter().position(|p| p.uid == owner_uid && p.kind == kind) {
        list.remove(pos);
        false
    } else {
        list.push(PinnedPlaylist { uid: owner_uid.to_string(), kind });
        true
    }
}

/// Toggles a pinned mix id; returns true when it is now pinned.
pub fn toggle_pinned_mix(list: &mut Vec<String>, mix_id: &str) -> bool {
    if let Some(pos) = list.iter().position(|x| x == mix_id) {
        list.remove(pos);
        false
    } else {
        list.push(mix_id.to_string());
        true
    }
}

/// Toggles a pinned radio seed id; returns true when it is now pinned.
pub fn toggle_pinned_radio(list: &mut Vec<String>, seed_id: &str) -> bool {
    if let Some(pos) = list.iter().position(|x| x == seed_id) {
        list.remove(pos);
        false
    } else {
        list.push(seed_id.to_string());
        true
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Активный локальный профиль: "yandex" (по умолчанию) или "spotify".
    pub profile: String,
    /// Client ID приложения Spotify (PKCE public client).
    pub spotify_client_id: String,
    /// Закреплённые на панели плейлисты Spotify-профиля (id плейлистов).
    pub pinned_spotify: Vec<String>,
    /// Свёрнута ли боковая панель в узкую колонку с иконками.
    pub sidebar_collapsed: bool,
    /// Плейлисты, закреплённые в боковой панели (быстрый доступ).
    pub pinned_playlists: Vec<PinnedPlaylist>,
    /// id закреплённых «Моих миксов» (crate::mixes::Mix::id), в порядке закрепления.
    pub pinned_mixes: Vec<String>,
    /// id (seed.id) закреплённых «Радио по треку».
    pub pinned_radios: Vec<String>,
    pub close_to_tray: bool,
    /// Показывать мини-плеер автоматически при сворачивании или уходе в трей.
    pub mini_auto_on_minimize: bool,
    pub cache_limit_mb: u64,
    /// Shows what is playing in Discord Rich Presence.
    pub discord_rpc: bool,
    /// Скин тонарма на винил-оверлее: "chrome" | "classic" | "photo".
    pub tonearm_skin: String,
    /// Логическая сторона обложки мини-плеера в DIP при 96 dpi.
    pub mini_size: u16,
    pub ai_wave: AiWave,
    /// Визуализатор мини-плеера (окно с обложкой и пластинкой).
    pub viz_mini: VizSetting,
    /// Визуализатор полноэкранного проигрывателя (винил-оверлей).
    pub viz_player: VizSetting,
    /// Визуализатор нижней строки проигрывания.
    pub viz_bar: VizSetting,
    /// Задержка визуализатора, мс (компенсация задержки вывода звука).
    pub viz_delay_ms: u16,
    /// Зимний снежок за окном (1 декабря — 28 февраля). По умолчанию включён.
    pub snow: bool,
    /// Настройки собственного звукового тракта (общие для всех профилей).
    pub fx: crate::audio_fx::FxSettings,
    /// Автоматически проверять обновления на GitHub (раз в сутки).
    pub update_check_enabled: bool,
    /// Момент последней проверки обновлений, мс эпохи (0 — ещё не проверяли).
    pub update_last_check_ms: u64,
    /// Версия, которую пользователь попросил пропустить («Пропустить эту версию»).
    pub update_skipped_version: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            profile: crate::PROFILE_YANDEX.to_string(),
            spotify_client_id: String::new(),
            pinned_spotify: Vec::new(),
            sidebar_collapsed: false,
            pinned_playlists: Vec::new(),
            pinned_mixes: Vec::new(),
            pinned_radios: Vec::new(),
            close_to_tray: true,
            mini_auto_on_minimize: true,
            cache_limit_mb: 3072,
            discord_rpc: true,
            tonearm_skin: "chrome".to_string(),
            mini_size: crate::ui::widgets::MINI_SIZE_DEFAULT,
            ai_wave: AiWave::default(),
            viz_mini: VizSetting::for_place(crate::ui::viz::VizPlace::Mini),
            viz_player: VizSetting::for_place(crate::ui::viz::VizPlace::Player),
            viz_bar: VizSetting::for_place(crate::ui::viz::VizPlace::Bar),
            viz_delay_ms: crate::audio_eq::DELAY_DEFAULT_MS,
            snow: true,
            fx: crate::audio_fx::FxSettings::default(),
            update_check_enabled: true,
            update_last_check_ms: 0,
            update_skipped_version: String::new(),
        }
    }
}

fn local_app_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(base).join("ym-rs")
}

pub fn snapshot_file() -> PathBuf {
    let d = local_app_dir();
    let _ = fs::create_dir_all(&d);
    d.join("ui_snapshot.json")
}

pub fn startup_log_file() -> PathBuf {
    let d = local_app_dir();
    let _ = fs::create_dir_all(&d);
    d.join("startup.log")
}

/// Listening statistics for «Итоги года» (spec 5.16).
pub fn listen_history_file() -> PathBuf {
    crate::profile_file("listening_history.json")
}

pub fn settings_file() -> PathBuf {
    crate::config_dir().join("settings.json")
}

pub fn load_snapshot() -> Option<Snapshot> {
    load_snapshot_from(&snapshot_file())
}

pub fn save_snapshot(s: &Snapshot) -> Result<(), String> {
    save_snapshot_to(&snapshot_file(), s)
}

pub fn load_snapshot_from(path: &Path) -> Option<Snapshot> {
    let bytes = fs::read(path).ok()?;
    let v = serde_json::from_slice::<Value>(&bytes).ok()?;
    snapshot_from_json(&v)
}

pub fn save_snapshot_to(path: &Path, s: &Snapshot) -> Result<(), String> {
    let v = snapshot_to_json(s);
    let text = serde_json::to_string(&v).map_err(|e| e.to_string())?;
    write_atomic(path, text.as_bytes())
}

fn str_or_num(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn u64_or(v: &Value, key: &str) -> u64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn i32_or(v: &Value, key: &str, default: i32) -> i32 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_i64().map(|x| x as i32).unwrap_or(default),
        _ => default,
    }
}

pub fn last_view_to_json(v: &LastView) -> Value {
    match v {
        LastView::Home => json!({"type": "home"}),
        LastView::Liked => json!({"type": "liked"}),
        LastView::Playlist { uid, kind, scroll } => {
            json!({"type": "playlist", "uid": uid, "kind": kind, "scroll": scroll})
        }
    }
}

pub fn last_view_from_json(v: &Value) -> Option<LastView> {
    match v.get("type").and_then(|t| t.as_str()) {
        Some("home") => Some(LastView::Home),
        Some("liked") => Some(LastView::Liked),
        Some("playlist") => Some(LastView::Playlist {
            uid: str_or_num(v, "uid"),
            kind: u64_or(v, "kind"),
            scroll: u64_or(v, "scroll") as usize,
        }),
        _ => None,
    }
}

pub fn snapshot_to_json(s: &Snapshot) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("v".into(), json!(SNAPSHOT_V));
    obj.insert("profile".into(), json!(if s.profile == crate::PROFILE_SPOTIFY { crate::PROFILE_SPOTIFY } else { crate::PROFILE_YANDEX }));
    if let Some(a) = &s.account {
        obj.insert("account".into(), json!({"uid": a.uid, "login": a.login}));
    }
    obj.insert(
        "playlists".into(),
        Value::Array(s.playlists.iter().map(api::playlist_to_json).collect()),
    );
    obj.insert("liked_count".into(), json!(s.liked_count));
    obj.insert("last_view".into(), last_view_to_json(&s.last_view));
    if let (Some(lt), LastView::Playlist { .. }) = (&s.last_tracks, &s.last_view) {
        let tracks: Vec<Value> = lt.tracks.iter().take(LAST_TRACKS_CAP).map(api::track_to_json).collect();
        obj.insert(
            "last_tracks".into(),
            json!({"uid": lt.uid, "kind": lt.kind, "tracks": tracks}),
        );
    }
    if let Some(w) = &s.window {
        obj.insert(
            "window".into(),
            json!({"x": w.x, "y": w.y, "w": w.w, "h": w.h, "maximized": w.maximized}),
        );
    }
    if let Some(vb) = &s.vibe {
        let tracks: Vec<Value> = vb.tracks.iter().take(VIBE_TRACKS_CAP).map(api::track_to_json).collect();
        let mut v = json!({"prompt": vb.prompt, "title": vb.title, "stations": vb.stations, "tracks": tracks});
        if let Some(m) = &vb.mood {
            v["mood"] = json!(m);
        }
        obj.insert("vibe".into(), v);
    }
    Value::Object(obj)
}

pub fn snapshot_from_json(v: &Value) -> Option<Snapshot> {
    if v.get("v").and_then(|x| x.as_u64()) != Some(SNAPSHOT_V as u64) {
        return None;
    }
    let profile = v
        .get("profile")
        .and_then(|x| x.as_str())
        .filter(|p| *p == crate::PROFILE_SPOTIFY)
        .unwrap_or(crate::PROFILE_YANDEX)
        .to_string();
    let account = v.get("account").and_then(|a| {
        if a.is_object() {
            Some(Account { uid: str_or_num(a, "uid"), login: str_or_num(a, "login") })
        } else {
            None
        }
    });
    let playlists = v
        .get("playlists")
        .map(api::playlists_from_json)
        .unwrap_or_default();
    let liked_count = u64_or(v, "liked_count");
    let last_view = v
        .get("last_view")
        .and_then(last_view_from_json)
        .unwrap_or(LastView::Home);
    let last_tracks = v.get("last_tracks").and_then(|lt| {
        if !lt.is_object() {
            return None;
        }
        let tracks = lt.get("tracks").map(api::tracks_from_json).unwrap_or_default();
        let tracks: Vec<api::Track> = tracks.into_iter().take(LAST_TRACKS_CAP).collect();
        Some(LastTracks { uid: str_or_num(lt, "uid"), kind: u64_or(lt, "kind"), tracks })
    });
    let window = v.get("window").and_then(|w| {
        if !w.is_object() {
            return None;
        }
        Some(WindowState {
            x: i32_or(w, "x", 0),
            y: i32_or(w, "y", 0),
            w: i32_or(w, "w", 1180),
            h: i32_or(w, "h", 760),
            maximized: w.get("maximized").and_then(|b| b.as_bool()).unwrap_or(false),
        })
    });
    let vibe = v.get("vibe").and_then(|vb| {
        if !vb.is_object() {
            return None;
        }
        let stations: Vec<String> = vb
            .get("stations")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .filter(|s| crate::wave_plan::allowed_station(s))
                    .collect()
            })
            .unwrap_or_default();
        let tracks: Vec<api::Track> = vb
            .get("tracks")
            .map(api::tracks_from_json)
            .unwrap_or_default()
            .into_iter()
            .take(VIBE_TRACKS_CAP)
            .collect();
        let prompt = str_or_num(vb, "prompt");
        let title = str_or_num(vb, "title");
        let mood = vb
            .get("mood")
            .and_then(|x| x.as_str())
            .and_then(crate::wave_plan::allowed_mood)
            .map(|m| m.to_string());
        if prompt.is_empty() && title.is_empty() && stations.is_empty() {
            return None;
        }
        Some(VibeSnapshot { prompt, title, stations, mood, tracks })
    });
    Some(Snapshot { profile, account, playlists, liked_count, last_view, last_tracks, window, vibe })
}

pub fn settings_to_json(s: &Settings) -> Value {
    let viz = |v: &VizSetting| json!({ "style": v.style, "strength": v.strength, "v": 2 });
    let pinned: Vec<Value> = s
        .pinned_playlists
        .iter()
        .map(|p| json!({ "uid": p.uid, "kind": p.kind }))
        .collect();
    json!({
        "profile": if s.profile == crate::PROFILE_SPOTIFY { crate::PROFILE_SPOTIFY } else { crate::PROFILE_YANDEX },
        "spotify_client_id": s.spotify_client_id.trim(),
        "pinned_spotify": s.pinned_spotify,
        "sidebar_collapsed": s.sidebar_collapsed,
        "pinned_playlists": pinned,
        "pinned_mixes": s.pinned_mixes,
        "pinned_radios": s.pinned_radios,
        "close_to_tray": s.close_to_tray,
        "mini_auto_on_minimize": s.mini_auto_on_minimize,
        "cache_limit_mb": s.cache_limit_mb,
        "discord_rpc": s.discord_rpc,
        "tonearm_skin": s.tonearm_skin,
        "mini_size": s.mini_size,
        "ai_wave": {
            "enabled": s.ai_wave.enabled,
            "endpoint": s.ai_wave.endpoint,
            "model": s.ai_wave.model,
            "api_key": s.ai_wave.api_key,
        },
        "viz_mini": viz(&s.viz_mini),
        "viz_player": viz(&s.viz_player),
        "viz_bar": viz(&s.viz_bar),
        "viz_delay_ms": s.viz_delay_ms,
        "snow": s.snow,
        "fx": crate::audio_fx::fx_to_json(&s.fx),
        "update_check_enabled": s.update_check_enabled,
        "update_last_check_ms": s.update_last_check_ms,
        "update_skipped_version": s.update_skipped_version.trim(),
    })
}

fn viz_from(v: &Value, key: &str, place: crate::ui::viz::VizPlace) -> VizSetting {
    let d = VizSetting::for_place(place);
    let o = v.get(key).filter(|x| x.is_object());
    let style = o
        .and_then(|o| o.get("style"))
        .and_then(|x| x.as_str())
        .map(|s| crate::ui::viz::resolve_style(place, s).to_string())
        .unwrap_or(d.style);
    let version = o
        .and_then(|o| o.get("v"))
        .and_then(|x| x.as_i64())
        .unwrap_or(0);
    let strength = o
        .and_then(|o| o.get("strength"))
        .and_then(|x| x.as_i64())
        .map(|n| {
            if version >= 2 {
                n.clamp(crate::ui::viz::STRENGTH_MIN as i64, crate::ui::viz::STRENGTH_MAX as i64) as i16
            } else {
                crate::ui::viz::migrate_strength(n.clamp(0, 100) as u8)
            }
        })
        .unwrap_or(d.strength);
    VizSetting { style, strength }
}

pub fn settings_from_json(v: &Value) -> Settings {
    if !v.is_object() {
        return Settings::default();
    }
    let d = Settings::default();
    let ai = v.get("ai_wave").filter(|x| x.is_object());
    let s_of = |key: &str| -> String {
        ai.and_then(|a| a.get(key))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    };
    let pinned_playlists: Vec<PinnedPlaylist> = v
        .get("pinned_playlists")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let uid = p.get("uid")?.as_str()?;
                    let kind = p.get("kind")?.as_u64()?;
                    if uid.is_empty() || kind == 0 {
                        return None;
                    }
                    Some(PinnedPlaylist { uid: uid.to_string(), kind })
                })
                .fold(Vec::new(), |mut acc, p| {
                    if !acc.iter().any(|q: &PinnedPlaylist| q.uid == p.uid && q.kind == p.kind) {
                        acc.push(p);
                    }
                    acc
                })
        })
        .unwrap_or_default();
    let pinned_spotify: Vec<String> = v
        .get("pinned_spotify")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .fold(Vec::new(), |mut acc, id| {
                    if !acc.iter().any(|q: &String| q == id) {
                        acc.push(id.to_string());
                    }
                    acc
                })
        })
        .unwrap_or_default();
    let pinned_mixes: Vec<String> = v
        .get("pinned_mixes")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .filter(|id| !id.is_empty())
                .fold(Vec::new(), |mut acc, id| {
                    if !acc.iter().any(|q: &String| q == id) {
                        acc.push(id.to_string());
                    }
                    acc
                })
        })
        .unwrap_or_default();
    let pinned_radios: Vec<String> = v
        .get("pinned_radios")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .filter(|id| !id.is_empty())
                .fold(Vec::new(), |mut acc, id| {
                    if !acc.iter().any(|q: &String| q == id) {
                        acc.push(id.to_string());
                    }
                    acc
                })
        })
        .unwrap_or_default();
    Settings {
        profile: v
            .get("profile")
            .and_then(|x| x.as_str())
            .filter(|p| *p == crate::PROFILE_SPOTIFY)
            .unwrap_or(crate::PROFILE_YANDEX)
            .to_string(),
        spotify_client_id: v
            .get("spotify_client_id")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        pinned_spotify,
        sidebar_collapsed: v
            .get("sidebar_collapsed")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        pinned_playlists,
        pinned_mixes,
        pinned_radios,
        close_to_tray: v
            .get("close_to_tray")
            .and_then(|b| b.as_bool())
            .unwrap_or(d.close_to_tray),
        mini_auto_on_minimize: v
            .get("mini_auto_on_minimize")
            .and_then(|b| b.as_bool())
            .unwrap_or(d.mini_auto_on_minimize),
        cache_limit_mb: v
            .get("cache_limit_mb")
            .and_then(|x| x.as_u64())
            .filter(|n| *n > 0)
            .unwrap_or(d.cache_limit_mb),
        discord_rpc: v
            .get("discord_rpc")
            .and_then(|b| b.as_bool())
            .unwrap_or(d.discord_rpc),
        tonearm_skin: v
            .get("tonearm_skin")
            .and_then(|x| x.as_str())
            .filter(|s| crate::ui::draw::TONEARM_SKINS.iter().any(|k| k.id == *s))
            .unwrap_or("chrome")
            .to_string(),
        mini_size: v
            .get("mini_size")
            .and_then(|x| x.as_u64())
            .map(|n| n.clamp(
                crate::ui::widgets::MINI_SIZE_MIN as u64,
                crate::ui::widgets::MINI_SIZE_MAX as u64,
            ) as u16)
            .unwrap_or(d.mini_size),
        ai_wave: AiWave {
            enabled: ai
                .and_then(|a| a.get("enabled"))
                .and_then(|b| b.as_bool())
                .unwrap_or(false),
            endpoint: s_of("endpoint"),
            model: s_of("model"),
            api_key: s_of("api_key"),
        },
        viz_mini: viz_from(v, "viz_mini", crate::ui::viz::VizPlace::Mini),
        viz_player: viz_from(v, "viz_player", crate::ui::viz::VizPlace::Player),
        viz_bar: viz_from(v, "viz_bar", crate::ui::viz::VizPlace::Bar),
        viz_delay_ms: v
            .get("viz_delay_ms")
            .and_then(|x| x.as_u64())
            .map(|x| x.min(crate::audio_eq::DELAY_MAX_MS as u64) as u16)
            .unwrap_or(d.viz_delay_ms),
        snow: v.get("snow").and_then(Value::as_bool).unwrap_or(d.snow),
        fx: crate::audio_fx::fx_from_json(v.get("fx")),
        update_check_enabled: v
            .get("update_check_enabled")
            .and_then(|b| b.as_bool())
            .unwrap_or(true),
        update_last_check_ms: v
            .get("update_last_check_ms")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        update_skipped_version: v
            .get("update_skipped_version")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
    }
}

pub fn load_settings() -> Settings {
    let bytes = match fs::read(settings_file()) {
        Ok(b) => b,
        Err(_) => return Settings::default(),
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(v) => settings_from_json(&v),
        Err(_) => Settings::default(),
    }
}

pub fn save_settings(s: &Settings) -> Result<(), String> {
    let text = serde_json::to_string(&settings_to_json(s)).map_err(|e| e.to_string())?;
    write_atomic(&settings_file(), text.as_bytes())
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

// ---------------------------------------------------------------------------
// Likes cache (`%APPDATA%\ym-rs\liked_tracks.json`)
// ---------------------------------------------------------------------------

/// Parses the legacy likes cache: a plain JSON array of tracks in liked order.
/// Anything else (object, garbage, missing ids) is ignored gracefully.
pub fn likes_cache_from_json(v: &Value) -> (Vec<String>, HashMap<String, api::Track>) {
    let mut order = Vec::new();
    let mut tracks = HashMap::new();
    if !v.is_array() {
        return (order, tracks);
    }
    for t in api::tracks_from_json(v) {
        if t.id.is_empty() {
            continue;
        }
        if !tracks.contains_key(&t.id) {
            order.push(t.id.clone());
        }
        tracks.insert(t.id.clone(), t);
    }
    (order, tracks)
}

pub fn likes_cache_to_json(order: &[String], tracks: &HashMap<String, api::Track>) -> Value {
    let arr: Vec<Value> = order
        .iter()
        .filter_map(|id| tracks.get(id).map(api::track_to_json))
        .collect();
    Value::Array(arr)
}

/// Loads the likes cache from the standard profile location (fast, local).
pub fn load_likes_cache() -> (Vec<String>, HashMap<String, api::Track>) {
    load_likes_cache_from(&crate::likes_cache_file())
}

pub fn load_likes_cache_from(path: &Path) -> (Vec<String>, HashMap<String, api::Track>) {
    let parsed = fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    match parsed {
        Some(v) => likes_cache_from_json(&v),
        None => (Vec::new(), HashMap::new()),
    }
}

pub fn save_likes_cache(order: &[String], tracks: &HashMap<String, api::Track>) -> Result<(), String> {
    save_likes_cache_to(&crate::likes_cache_file(), order, tracks)
}

pub fn save_likes_cache_to(path: &Path, order: &[String], tracks: &HashMap<String, api::Track>) -> Result<(), String> {
    let text = serde_json::to_string(&likes_cache_to_json(order, tracks)).map_err(|e| e.to_string())?;
    write_atomic(path, text.as_bytes())
}

// ---------------------------------------------------------------------------
// Wave history (`%APPDATA%\ym-rs\wave_seen.json`)
// ---------------------------------------------------------------------------

pub fn wave_seen_file() -> PathBuf {
    crate::profile_file("wave_seen.json")
}

/// Parses a plain JSON array of track ids; anything else yields an empty list.
pub fn wave_seen_from_json(v: &Value) -> Vec<String> {
    match v {
        Value::Array(items) => items
            .iter()
            .filter_map(|x| match x {
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub fn load_wave_seen_from(path: &Path) -> Vec<String> {
    let parsed = fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    match parsed {
        Some(v) => wave_seen_from_json(&v),
        None => Vec::new(),
    }
}

pub fn load_wave_seen() -> Vec<String> {
    load_wave_seen_from(&wave_seen_file())
}

pub fn save_wave_seen(seen: &[String]) -> Result<(), String> {
    save_wave_seen_to(&wave_seen_file(), seen)
}

pub fn save_wave_seen_to(path: &Path, seen: &[String]) -> Result<(), String> {
    let text = serde_json::to_string(&seen).map_err(|e| e.to_string())?;
    write_atomic(path, text.as_bytes())
}

// ---------------------------------------------------------------------------
// Vibe wave history (`%APPDATA%\ym-rs\vibe_seen.json`, spec 5.15)
// ---------------------------------------------------------------------------

pub const VIBE_SEEN_LIMIT: usize = 400;

pub fn vibe_seen_file() -> PathBuf {
    crate::profile_file("vibe_seen.json")
}

pub fn load_vibe_seen_from(path: &Path) -> Vec<String> {
    load_wave_seen_from(path)
}

pub fn load_vibe_seen() -> Vec<String> {
    load_vibe_seen_from(&vibe_seen_file())
}

pub fn save_vibe_seen(seen: &[String]) -> Result<(), String> {
    save_vibe_seen_to(&vibe_seen_file(), seen)
}

pub fn save_vibe_seen_to(path: &Path, seen: &[String]) -> Result<(), String> {
    let mut capped: Vec<String> = seen.iter().filter(|s| !s.is_empty()).cloned().collect();
    if capped.len() > VIBE_SEEN_LIMIT {
        let extra = capped.len() - VIBE_SEEN_LIMIT;
        capped.drain(..extra);
    }
    let text = serde_json::to_string(&capped).map_err(|e| e.to_string())?;
    write_atomic(path, text.as_bytes())
}

/// Appends `track_id` to the seen list (moves duplicates to the end) and
/// keeps at most `VIBE_SEEN_LIMIT` most recent ids.
pub fn remember_vibe(seen: &mut Vec<String>, track_id: &str) {
    if track_id.is_empty() {
        return;
    }
    seen.retain(|s| s != track_id);
    seen.push(track_id.to_string());
    if seen.len() > VIBE_SEEN_LIMIT {
        let extra = seen.len() - VIBE_SEEN_LIMIT;
        seen.drain(..extra);
    }
}

// ---------------------------------------------------------------------------
// Search history (`%APPDATA%\ym-rs\search_history.json`)
// ---------------------------------------------------------------------------

pub const SEARCH_HISTORY_LIMIT: usize = 10;

pub fn search_history_file() -> PathBuf {
    crate::profile_file("search_history.json")
}

/// Parses a JSON array of strings (tolerates garbage): trims, drops empties/dupes, keeps ≤ 10.
pub fn search_history_from_json(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Value::Array(items) = v {
        for x in items {
            if let Value::String(s) = x {
                let t = s.trim();
                if !t.is_empty()
                    && !out.iter().any(|e| e.eq_ignore_ascii_case(t))
                    && out.len() < SEARCH_HISTORY_LIMIT
                {
                    out.push(t.to_string());
                }
            }
        }
    }
    out
}

pub fn load_search_history_from(path: &Path) -> Vec<String> {
    let parsed = fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    match parsed {
        Some(v) => search_history_from_json(&v),
        None => Vec::new(),
    }
}

pub fn load_search_history() -> Vec<String> {
    load_search_history_from(&search_history_file())
}

pub fn save_search_history_to(path: &Path, h: &[String]) -> Result<(), String> {
    let text = serde_json::to_string(h).map_err(|e| e.to_string())?;
    write_atomic(path, text.as_bytes())
}

pub fn save_search_history(h: &[String]) -> Result<(), String> {
    save_search_history_to(&search_history_file(), h)
}

/// Moves `q` (trimmed) to the front, case-insensitively removing an existing duplicate, caps at 10.
pub fn push_search_history(h: &mut Vec<String>, q: &str) {
    let t = q.trim();
    if t.is_empty() {
        return;
    }
    h.retain(|e| !e.eq_ignore_ascii_case(t));
    h.insert(0, t.to_string());
    h.truncate(SEARCH_HISTORY_LIMIT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn tmp(name: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("ymrs-store-{}-{}", std::process::id(), name)); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d.join("f.json") }

    #[test] fn last_view_json_roundtrip() {
        assert_eq!(last_view_to_json(&LastView::Home), json!({"type":"home"}));
        assert_eq!(last_view_to_json(&LastView::Liked), json!({"type":"liked"}));
        let lv = LastView::Playlist { uid: "1001".into(), kind: 1002, scroll: 120 };
        assert_eq!(last_view_to_json(&lv), json!({"type":"playlist","uid":"1001","kind":1002,"scroll":120}));
        assert_eq!(last_view_from_json(&last_view_to_json(&lv)), Some(lv));
        assert_eq!(last_view_from_json(&json!({"type":"weird"})), None);
        assert_eq!(last_view_from_json(&json!({"type":"playlist","kind":5,"uid":"1"})), Some(LastView::Playlist { uid: "1".into(), kind: 5, scroll: 0 }));
    }

    #[test] fn snapshot_roundtrip_through_file() {
        let p = tmp("rt");
        let s = Snapshot { profile: "yandex".into(), account: Some(Account { uid: "1".into(), login: "me".into() }),
            playlists: vec![api::Playlist { uid: "1".into(), kind: 1002, title: "Спящая Мита".into(), count: 30, cover_uri: "c/%%".into(), owner_login: "me".into() }],
            liked_count: 1011, last_view: LastView::Playlist { uid: "1".into(), kind: 1002, scroll: 40 },
            last_tracks: Some(LastTracks { uid: "1".into(), kind: 1002, tracks: vec![api::Track { id: "t".into(), title: "T".into(), ..Default::default() }] }),
            window: Some(WindowState { x: 100, y: 100, w: 1180, h: 760, maximized: false }),
            vibe: None };
        save_snapshot_to(&p, &s).unwrap();
        assert_eq!(load_snapshot_from(&p), Some(s));
        assert!(!PathBuf::from(format!("{}.tmp", p.display())).exists());
    }

    #[test] fn vibe_snapshot_roundtrip_and_old_snapshots_load() {
        let p = tmp("vibe-rt");
        let tracks: Vec<api::Track> = (0..510)
            .map(|i| api::Track { id: format!("t{i}"), title: format!("T{i}"), artist: "A".into(), duration_ms: 1000, ..Default::default() })
            .collect();
        let s = Snapshot {
            vibe: Some(VibeSnapshot {
                prompt: "ночной драйв".into(),
                title: "Ночной драйв".into(),
                stations: vec!["mood:dark".into(), "activity:driving".into()],
                mood: Some("active".into()),
                tracks,
            }),
            ..Default::default()
        };
        save_snapshot_to(&p, &s).unwrap();
        let loaded = load_snapshot_from(&p).unwrap();
        let vb = loaded.vibe.clone().unwrap();
        assert_eq!(vb.prompt, "ночной драйв");
        assert_eq!(vb.title, "Ночной драйв");
        assert_eq!(vb.stations, vec!["mood:dark".to_string(), "activity:driving".to_string()]);
        assert_eq!(vb.mood.as_deref(), Some("active"));
        assert_eq!(vb.tracks.len(), VIBE_TRACKS_CAP, "tracks are capped at 500");
        assert_eq!(loaded.vibe, s.vibe.map(|mut v| { v.tracks.truncate(VIBE_TRACKS_CAP); v }));
        // Old snapshot without the `vibe` key still loads with vibe = None.
        let old = serde_json::from_str::<Value>(r#"{"v":1,"playlists":[],"liked_count":0,"last_view":{"type":"home"}}"#).unwrap();
        let old_snap = snapshot_from_json(&old).unwrap();
        assert_eq!(old_snap.vibe, None);
        assert_eq!(old_snap.profile, "yandex");
        assert_eq!(snapshot_from_json(&json!({"v":1,"profile":"spotify"})).unwrap().profile, "spotify");
        assert_eq!(snapshot_from_json(&json!({"v":1,"profile":"evil"})).unwrap().profile, "yandex");
        // Unknown stations inside a saved vibe are dropped; a garbage vibe is ignored.
        let bad_st = json!({"v":1,"vibe":{"prompt":"x","title":"X","stations":["mood:dark","evil:station"],"tracks":[],"mood":"evil"}});
        let bad_vb = snapshot_from_json(&bad_st).unwrap().vibe.unwrap();
        assert_eq!(bad_vb.stations, vec!["mood:dark".to_string()]);
        assert_eq!(bad_vb.mood, None);
        let garbage = json!({"v":1,"vibe":"nope"});
        assert_eq!(snapshot_from_json(&garbage).unwrap().vibe, None);
    }

    #[test] fn vibe_seen_roundtrip_and_remember() {
        let p = tmp("vibe-seen");
        let mut seen: Vec<String> = Vec::new();
        remember_vibe(&mut seen, "");
        assert!(seen.is_empty());
        remember_vibe(&mut seen, "a");
        remember_vibe(&mut seen, "b");
        remember_vibe(&mut seen, "a");
        assert_eq!(seen, vec!["b".to_string(), "a".to_string()]);
        for i in 0..VIBE_SEEN_LIMIT + 10 {
            remember_vibe(&mut seen, &format!("t{i}"));
        }
        assert_eq!(seen.len(), VIBE_SEEN_LIMIT);
        assert_eq!(seen.last().unwrap(), &format!("t{}", VIBE_SEEN_LIMIT + 9));
        save_vibe_seen_to(&p, &seen).unwrap();
        assert_eq!(load_vibe_seen_from(&p), seen);
        let bad = p.parent().unwrap().join("bad.json");
        std::fs::write(&bad, "{not json").unwrap();
        assert!(load_vibe_seen_from(&bad).is_empty());
        std::fs::write(&bad, r#"["x","",5,null,"y"]"#).unwrap();
        assert_eq!(load_vibe_seen_from(&bad), vec!["x".to_string(), "5".to_string(), "y".to_string()]);
    }

    #[test] fn snapshot_rejects_other_version_and_garbage() {
        let dir = tmp("bad").parent().unwrap().to_path_buf();
        let v2 = dir.join("v2.json"); std::fs::write(&v2, r#"{"v":2,"playlists":[]}"#).unwrap();
        assert_eq!(load_snapshot_from(&v2), None);
        let garbage = dir.join("g.json"); std::fs::write(&garbage, "{not json").unwrap();
        assert_eq!(load_snapshot_from(&garbage), None);
        assert_eq!(load_snapshot_from(&dir.join("missing.json")), None);
    }

    #[test] fn settings_defaults_and_garbage() {
        let def = Settings { close_to_tray: true, cache_limit_mb: 3072, discord_rpc: true, tonearm_skin: "chrome".into(), mini_size: 236, ai_wave: AiWave::default(), ..Settings::default() };
        assert_eq!(Settings::default(), def);
        let v = serde_json::from_str::<serde_json::Value>(r#"{"close_to_tray":false,"cache_limit_mb":5120,"discord_rpc":false,"unknown":1}"#).unwrap();
        assert_eq!(
            settings_from_json(&v),
            Settings { close_to_tray: false, cache_limit_mb: 5120, discord_rpc: false, tonearm_skin: "chrome".into(), mini_size: 236, ai_wave: AiWave::default(), ..Settings::default() }
        );
        assert_eq!(settings_from_json(&serde_json::json!({})), Settings::default());
        assert_eq!(settings_from_json(&serde_json::json!("garbage")), Settings::default());
        // Discord Rich Presence is on by default and can be switched off.
        assert!(Settings::default().discord_rpc);
        let no_rpc = serde_json::from_str::<serde_json::Value>(r#"{"discord_rpc":false}"#).unwrap();
        assert!(!settings_from_json(&no_rpc).discord_rpc);
        let custom = Settings {
            profile: "spotify".into(),
            spotify_client_id: "client-123".into(),
            pinned_spotify: vec!["sp1".into(), "sp2".into()],
            close_to_tray: false,
            mini_auto_on_minimize: false,
            cache_limit_mb: 2048,
            discord_rpc: false,
            tonearm_skin: "photo".into(),
            mini_size: 300,
            ai_wave: AiWave {
                enabled: true,
                endpoint: "https://example.test/v1".into(),
                model: "m".into(),
                api_key: "k".into(),
            },
            viz_mini: VizSetting { style: "pulse".into(), strength: 35 },
            viz_player: VizSetting { style: "orbit".into(), strength: -40 },
            viz_bar: VizSetting { style: "mirror".into(), strength: 60 },
            viz_delay_ms: 170,
            snow: false,
            fx: crate::audio_fx::FxSettings::default(),
            sidebar_collapsed: true,
            pinned_playlists: vec![
                PinnedPlaylist { uid: "1001".into(), kind: 3 },
                PinnedPlaylist { uid: "42".into(), kind: 7 },
            ],
            pinned_mixes: vec!["mix-a".into(), "mix-b".into()],
            pinned_radios: vec!["seed-1".into(), "seed-2".into()],
            update_check_enabled: true,
            update_last_check_ms: 0,
            update_skipped_version: String::new(),
        };
        assert_eq!(settings_from_json(&settings_to_json(&custom)), custom);
        let bad_profile = settings_from_json(&json!({"profile":"evil","pinned_spotify":"nope"}));
        assert_eq!(bad_profile.profile, "yandex");
        assert!(bad_profile.pinned_spotify.is_empty());
        let sp = settings_from_json(&json!({"profile":"spotify","spotify_client_id":"  id  ","pinned_spotify":["a","","a","b",5]}));
        assert_eq!(sp.profile, "spotify");
        assert_eq!(sp.spotify_client_id, "id");
        assert_eq!(sp.pinned_spotify, vec!["a".to_string(), "b".to_string()]);
        // mini_size: отсутствует → 236, выходит за диапазон → 150/420.
        assert!(Settings::default().snow);
        assert!(!settings_from_json(&json!({"snow": false})).snow);
        assert!(settings_from_json(&json!({})).snow);
        assert!(settings_from_json(&json!({"snow": "нет"})).snow);
        let snow_off = Settings { snow: false, ..Settings::default() };
        assert_eq!(settings_to_json(&snow_off)["snow"], false);
        assert!(!settings_from_json(&settings_to_json(&snow_off)).snow);
        assert_eq!(settings_from_json(&serde_json::json!({})).mini_size, 236);
        assert_eq!(settings_from_json(&serde_json::json!({"mini_size": 10})).mini_size, 150);
        assert_eq!(settings_from_json(&serde_json::json!({"mini_size": 999})).mini_size, 420);
        assert_eq!(settings_from_json(&serde_json::json!({"mini_size": 420})).mini_size, 420);
        // Old settings.json without ai_wave still loads with AI wave disabled.
        let old = serde_json::from_str::<serde_json::Value>(r#"{"close_to_tray":true,"cache_limit_mb":3072}"#).unwrap();
        assert!(!settings_from_json(&old).ai_wave.enabled);
        // Скин тонарма: валидные id читаются и пишутся, старые/битые → chrome.
        for id in ["chrome", "classic", "photo", "gold", "carbon", "newyear"] {
            let v = serde_json::json!({ "tonearm_skin": id });
            assert_eq!(settings_from_json(&v).tonearm_skin, id);
        }
        for bad in [serde_json::json!({ "tonearm_skin": "bogus" }), serde_json::json!({ "tonearm_skin": 123 }), serde_json::json!({ "tonearm_skin": "" }), serde_json::json!({})] {
            assert_eq!(settings_from_json(&bad).tonearm_skin, "chrome");
        }
        let photo = Settings { tonearm_skin: "photo".into(), ..Settings::default() };
        assert_eq!(settings_to_json(&photo)["tonearm_skin"], "photo");
        assert_eq!(settings_from_json(&settings_to_json(&photo)).tonearm_skin, "photo");
    }

    #[test] fn mini_auto_on_minimize_defaults_and_roundtrip() {
        assert!(Settings::default().mini_auto_on_minimize);
        // Старые settings.json без ключа читаются с дефолтом true.
        let old = settings_from_json(&json!({"close_to_tray": true, "cache_limit_mb": 3072}));
        assert!(old.mini_auto_on_minimize);
        let garbage = settings_from_json(&json!({"mini_auto_on_minimize": "no"}));
        assert!(garbage.mini_auto_on_minimize);
        for value in [false, true] {
            let s = Settings { mini_auto_on_minimize: value, ..Settings::default() };
            let v = settings_to_json(&s);
            assert_eq!(v["mini_auto_on_minimize"], value);
            assert_eq!(settings_from_json(&v).mini_auto_on_minimize, value);
        }
    }

    #[test] fn sidebar_and_pinned_defaults_and_roundtrip() {
        let empty = settings_from_json(&json!({}));
        assert!(!empty.sidebar_collapsed);
        assert!(empty.pinned_playlists.is_empty());
        let old = settings_from_json(&json!({"close_to_tray":true,"cache_limit_mb":3072}));
        assert!(!old.sidebar_collapsed && old.pinned_playlists.is_empty());
        let bad = settings_from_json(&json!({"sidebar_collapsed":"yes","pinned_playlists":"nope"}));
        assert!(!bad.sidebar_collapsed && bad.pinned_playlists.is_empty());
        let mixed = settings_from_json(&json!({"pinned_playlists":[{"uid":"1","kind":2},{"uid":"","kind":3},{"uid":5,"kind":1},{"uid":"1","kind":2},{"uid":"2","kind":0}]}));
        assert_eq!(mixed.pinned_playlists, vec![PinnedPlaylist { uid: "1".into(), kind: 2 }]);
        let s = Settings {
            sidebar_collapsed: true,
            pinned_playlists: vec![
                PinnedPlaylist { uid: "1001".into(), kind: 3 },
                PinnedPlaylist { uid: "42".into(), kind: 7 },
            ],
            ..Settings::default()
        };
        let v = settings_to_json(&s);
        assert_eq!(v["sidebar_collapsed"], true);
        assert_eq!(v["pinned_playlists"][0]["uid"], "1001");
        assert_eq!(settings_from_json(&v), s);
    }

    #[test] fn toggle_pinned_mix_roundtrip() {
        let mut list = Vec::new();
        assert!(toggle_pinned_mix(&mut list, "synthwave"));
        assert!(toggle_pinned_mix(&mut list, "lofi"));
        assert_eq!(list, vec!["synthwave".to_string(), "lofi".to_string()]);
        assert!(!toggle_pinned_mix(&mut list, "synthwave"));
        assert_eq!(list, vec!["lofi".to_string()]);
        assert!(!toggle_pinned_mix(&mut list, "lofi"));
        assert!(list.is_empty());
    }

    #[test] fn settings_pinned_mixes_roundtrip() {
        let s = Settings {
            pinned_mixes: vec!["b".into(), "a".into()],
            pinned_radios: vec!["seed-b".into(), "seed-a".into()],
            ..Settings::default()
        };
        let v = settings_to_json(&s);
        assert_eq!(v["pinned_mixes"][0], "b");
        assert_eq!(settings_from_json(&v), s);
        let parsed = settings_from_json(&json!({
            "pinned_mixes": ["b", "", "a", "b", 5],
            "pinned_radios": ["seed-b", "seed-b", "", "seed-a", null],
        }));
        assert_eq!(parsed.pinned_mixes, vec!["b".to_string(), "a".to_string()]);
        assert_eq!(parsed.pinned_radios, vec!["seed-b".to_string(), "seed-a".to_string()]);
        let garbage = settings_from_json(&json!({"pinned_mixes": "nope", "pinned_radios": 7}));
        assert!(garbage.pinned_mixes.is_empty() && garbage.pinned_radios.is_empty());
    }

    #[test] fn toggle_pinned_radio_roundtrip() {
        let mut list = Vec::new();
        assert!(toggle_pinned_radio(&mut list, "s1"));
        assert!(toggle_pinned_radio(&mut list, "s2"));
        assert_eq!(list, vec!["s1".to_string(), "s2".to_string()]);
        assert!(!toggle_pinned_radio(&mut list, "s1"));
        assert_eq!(list, vec!["s2".to_string()]);
    }

    #[test] fn toggle_pinned_adds_removes_and_keeps_order() {
        let mut list = Vec::new();
        assert!(toggle_pinned(&mut list, "a", 1));
        assert!(toggle_pinned(&mut list, "b", 2));
        assert_eq!(list, vec![PinnedPlaylist { uid: "a".into(), kind: 1 }, PinnedPlaylist { uid: "b".into(), kind: 2 }]);
        assert!(!toggle_pinned(&mut list, "a", 1));
        assert_eq!(list, vec![PinnedPlaylist { uid: "b".into(), kind: 2 }]);
        assert!(!toggle_pinned(&mut list, "b", 2));
        assert!(list.is_empty());
        // После снятия закрепления можно закрепить снова — в конец списка.
        assert!(toggle_pinned(&mut list, "b", 2));
        assert!(toggle_pinned(&mut list, "a", 1));
        assert_eq!(list, vec![PinnedPlaylist { uid: "b".into(), kind: 2 }, PinnedPlaylist { uid: "a".into(), kind: 1 }]);
    }

    #[test] fn viz_delay_defaults_clamps_and_roundtrips() {
        let d = Settings::default();
        assert_eq!(d.viz_delay_ms, 100);
        assert_eq!(settings_from_json(&json!({})).viz_delay_ms, 100);
        assert_eq!(settings_from_json(&json!({"viz_delay_ms": 5000})).viz_delay_ms, 300);
        assert_eq!(settings_from_json(&json!({"viz_delay_ms": 170})).viz_delay_ms, 170);
        for bad in [json!({"viz_delay_ms": "170"}), json!({"viz_delay_ms": null}), json!({"viz_delay_ms": -5})] {
            assert_eq!(settings_from_json(&bad).viz_delay_ms, 100, "{bad}");
        }
        let s = Settings { viz_delay_ms: 170, ..Settings::default() };
        assert_eq!(settings_to_json(&s)["viz_delay_ms"], 170);
        assert_eq!(settings_from_json(&settings_to_json(&s)).viz_delay_ms, 170);
    }

    #[test] fn viz_settings_defaults_roundtrip_and_garbage() {
        let d = Settings::default();
        assert_eq!(d.viz_mini.style, "aurora");
        assert_eq!(d.viz_player.style, "aurora");
        assert_eq!(d.viz_bar.style, "ribbon");
        for v in [&d.viz_mini, &d.viz_player, &d.viz_bar] {
            assert_eq!(v.strength, 0);
        }
        let custom = Settings {
            viz_mini: VizSetting { style: "ring".into(), strength: 35 },
            viz_player: VizSetting { style: "orbit".into(), strength: -40 },
            viz_bar: VizSetting { style: "mirror".into(), strength: 60 },
            ..Settings::default()
        };
        let j = settings_to_json(&custom);
        assert_eq!(j["viz_mini"]["style"], "ring");
        assert_eq!(j["viz_mini"]["v"], 2);
        assert_eq!(j["viz_player"]["strength"], -40);
        assert_eq!(j["viz_player"]["v"], 2);
        assert_eq!(j["viz_bar"]["style"], "mirror");
        assert_eq!(j["viz_bar"]["v"], 2);
        assert_eq!(settings_from_json(&j), custom);
        // Старый формат без "v": сила 0..100 мигрирует в биполярную.
        let old = serde_json::json!({
            "viz_mini": { "style": "wave", "strength": 250 },
            "viz_player": { "style": "rays", "strength": 15 },
            "viz_bar": { "style": "bogus", "strength": -3 }
        });
        let got = settings_from_json(&old);
        assert_eq!(got.viz_mini, VizSetting { style: "wave".into(), strength: 50 });
        assert_eq!(got.viz_player.style, "aurora");
        assert_eq!(got.viz_player.strength, crate::ui::viz::migrate_strength(15));
        assert_eq!(got.viz_bar.style, "ribbon");
        assert_eq!(got.viz_bar.strength, -90);
        // Новый формат v:2: значения клампятся в -100..100.
        let new = serde_json::json!({
            "viz_mini": { "style": "pulse", "strength": 500, "v": 2 },
            "viz_player": { "style": "halo", "strength": -500, "v": 2 },
            "viz_bar": { "style": "blocks", "strength": -35, "v": 2 }
        });
        let got = settings_from_json(&new);
        assert_eq!(got.viz_mini, VizSetting { style: "pulse".into(), strength: 100 });
        assert_eq!(got.viz_player, VizSetting { style: "halo".into(), strength: -100 });
        assert_eq!(got.viz_bar, VizSetting { style: "blocks".into(), strength: -35 });
        // Garbage shapes and old JSON without viz keys fall back to defaults.
        for bad in [
            serde_json::json!({ "viz_mini": "oops", "viz_player": 5, "viz_bar": null }),
            serde_json::json!({ "viz_mini": { "style": 7, "strength": "high" } }),
            serde_json::json!({ "close_to_tray": true, "cache_limit_mb": 3072 }),
            serde_json::json!({}),
        ] {
            let s = settings_from_json(&bad);
            assert_eq!(s.viz_mini, Settings::default().viz_mini);
            assert_eq!(s.viz_player, Settings::default().viz_player);
            assert_eq!(s.viz_bar, Settings::default().viz_bar);
        }
    }

    #[test] fn likes_cache_roundtrip_and_garbage() {
        use std::collections::HashMap;
        let p = tmp("likes");
        let mut tracks = HashMap::new();
        let t1 = api::Track { id: "t1".into(), title: "Первый".into(), artist: "A".into(), duration_ms: 1000, ..Default::default() };
        let t2 = api::Track { id: "t2".into(), title: "Второй".into(), artist: "B".into(), duration_ms: 2000, ..Default::default() };
        tracks.insert("t1".into(), t1.clone());
        tracks.insert("t2".into(), t2.clone());
        let order = vec!["t2".to_string(), "t1".to_string()];
        save_likes_cache_to(&p, &order, &tracks).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert!(v.is_array(), "legacy format is a plain array of tracks: {text}");
        let (loaded_order, loaded) = load_likes_cache_from(&p);
        assert_eq!(loaded_order, order);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded.get("t1"), Some(&t1));
        assert_eq!(loaded.get("t2"), Some(&t2));

        let bad = p.parent().unwrap().join("bad.json");
        std::fs::write(&bad, "{not json").unwrap();
        assert_eq!(load_likes_cache_from(&bad), (Vec::new(), HashMap::new()));
        std::fs::write(&bad, r#"{"order":["t1"],"tracks":{}}"#).unwrap();
        assert_eq!(load_likes_cache_from(&bad), (Vec::new(), HashMap::new()));
        assert_eq!(load_likes_cache_from(&p.parent().unwrap().join("missing.json")), (Vec::new(), HashMap::new()));
    }

    #[test] fn wave_seen_roundtrip_and_garbage() {
        let p = tmp("wave-seen");
        let ids = vec!["t1".to_string(), "t2".to_string(), "t3".to_string()];
        save_wave_seen_to(&p, &ids).unwrap();
        assert_eq!(load_wave_seen_from(&p), ids);
        let bad = p.parent().unwrap().join("bad.json");
        std::fs::write(&bad, "{not json").unwrap();
        assert!(load_wave_seen_from(&bad).is_empty());
        std::fs::write(&bad, r#"{"seen":["t1"]}"#).unwrap();
        assert!(load_wave_seen_from(&bad).is_empty());
        std::fs::write(&bad, r#"["a","",5,null,"b"]"#).unwrap();
        assert_eq!(load_wave_seen_from(&bad), vec!["a".to_string(), "5".to_string(), "b".to_string()]);
        assert!(load_wave_seen_from(&p.parent().unwrap().join("missing.json")).is_empty());
    }

    #[test] fn search_history_roundtrip_and_garbage() {
        let p = tmp("search-history");
        let h = vec!["daft punk".to_string(), "мику".to_string()];
        save_search_history_to(&p, &h).unwrap();
        assert_eq!(load_search_history_from(&p), h);
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.trim_start().starts_with('['), "plain JSON array of strings: {text}");
        let bad = p.parent().unwrap().join("bad.json");
        std::fs::write(&bad, "{not json").unwrap();
        assert!(load_search_history_from(&bad).is_empty());
        std::fs::write(&bad, r#"{"q":["a"]}"#).unwrap();
        assert!(load_search_history_from(&bad).is_empty());
        std::fs::write(&bad, r#"["  a  ", "", 5, null, "A", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"]"#).unwrap();
        let got = load_search_history_from(&bad);
        assert_eq!(got.len(), 10);
        assert_eq!(&got[..3], &["a".to_string(), "b".to_string(), "c".to_string()]);
        assert!(load_search_history_from(&p.parent().unwrap().join("missing.json")).is_empty());
    }

    #[test] fn push_search_history_dedupes_trims_and_limits() {
        let mut h: Vec<String> = Vec::new();
        push_search_history(&mut h, "   ");
        assert!(h.is_empty());
        push_search_history(&mut h, "  Daft Punk  ");
        assert_eq!(h, vec!["Daft Punk".to_string()]);
        push_search_history(&mut h, "мику");
        push_search_history(&mut h, "daft punk");
        assert_eq!(h, vec!["daft punk".to_string(), "мику".to_string()]);
        for i in 0..15 {
            push_search_history(&mut h, &format!("q{i}"));
        }
        assert_eq!(h.len(), 10);
        assert_eq!(h.first().map(String::as_str), Some("q14"));
        assert_eq!(h.last().map(String::as_str), Some("q5"));
    }

    #[test] fn settings_fx_defaults_and_roundtrip() {
        let d = Settings::default();
        assert_eq!(d.fx, crate::audio_fx::FxSettings::default());
        // Старый settings.json без "fx" загружается с дефолтами.
        let old = serde_json::json!({"close_to_tray": true, "cache_limit_mb": 3072});
        assert_eq!(settings_from_json(&old).fx, crate::audio_fx::FxSettings::default());
        // Битый "fx" не ломает остальные настройки.
        let bad = serde_json::json!({"close_to_tray": false, "fx": "garbage"});
        let s = settings_from_json(&bad);
        assert!(!s.close_to_tray);
        assert_eq!(s.fx, crate::audio_fx::FxSettings::default());
        // Пользовательские настройки сохраняются и читаются обратно.
        let mut custom = Settings::default();
        custom.fx.apply_preset("rock");
        custom.fx.eq_gains[2] = 5.5;
        custom.fx.bb_mode = "sub".into();
        custom.fx.bb_q = 1.7;
        custom.fx.sur_mode = "field".into();
        custom.fx.comp_enabled = true;
        custom.fx.preset = "user".into();
        let v = settings_to_json(&custom);
        assert!(v.get("fx").and_then(|x| x.as_object()).is_some());
        assert_eq!(settings_from_json(&v).fx, custom.fx);
        assert_eq!(v["fx"]["bb_mode"], "sub");
        // Некорректные значения в "fx" клампятся, а не ломают загрузку.
        let weird = settings_from_json(&json!({"fx": {"eq_gains": [99, -99], "bb_mode": "??", "preamp_db": 100}}));
        assert_eq!(weird.fx.eq_gains[0], 12.0);
        assert_eq!(weird.fx.eq_gains[1], -12.0);
        assert_eq!(weird.fx.bb_mode, "shelf");
        assert_eq!(weird.fx.preamp_db, 12.0);
    }
}
