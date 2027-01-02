//! Custom GDI+ UI: window, message loop, single instance, startup log.

#![allow(non_snake_case)]

pub mod draw;
pub mod icons;
pub mod input;
pub mod login;
pub mod snow_layer;
pub mod sound_page;
pub mod theme;
pub mod tonearm_fx;
pub mod views;
pub mod widgets;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::api;
use crate::image;
use crate::listen;
use crate::net;
use crate::player::{NextAction, Queue, Repeat, Source, WaveState};
use crate::store;
use crate::wave_plan;
use crate::workers::{AudioCmd, PrepareTx};
pub mod anim;
pub mod viz;
use draw::G;
use theme::s;

pub const CLASS_NAME: &str = "ym_rs_gui";
pub const MINI_CLASS: &str = "ym_rs_mini";
pub const WM_APP_EVENT: u32 = 0x8001;
pub const WM_APP_SHOW_WINDOW: u32 = 0x8002;
pub const WM_APP_TRAY: u32 = 0x8003;
/// Posted from WM_SIZE / tray handlers to show (wp=1) or hide (wp=0) the
/// auto mini player outside the message that triggered the transition.
pub const WM_APP_MINI: u32 = 0x8004;
pub const TIMER_ID: usize = 1;
pub const TIMER_EXIT: usize = 2;
/// 16-ms animation tick; does nothing (no invalidation) while idle.
pub const TIMER_ANIM: usize = 3;
/// Интервал анимационного таймера, мс.
const ANIM_MS: u32 = 16;
/// Как часто фоновая сверка обновляет «Мне нравится» с сервером, мс.
pub const LIKES_SYNC_INTERVAL_MS: u64 = 10_000;
/// Пауза после неудачной фоновой сверки лайков, мс (в офлайн её тихо ждём).
pub const LIKES_SYNC_RETRY_MS: u64 = 15_000;
/// Сколько после локального лайка не применяем ответ фоновой сверки: запрос
/// сверки мог уйти на сервер раньше, чем ToggleLike.
pub const LIKES_SYNC_SETTLE_MS: u128 = 3_000;
/// Минимальный промежуток между принудительными сверками по клику/активации, мс.
pub const LIKES_SYNC_KICK_MS: u64 = 1_500;
pub const MUTEX_NAME: &str = "Local\\ym-rs-gui-single";

/// Вкладки «Коллекции»: обзор, лайкнутые треки, альбомы, исполнители.
pub const COL_TAB_OVERVIEW: usize = 0;
pub const COL_TAB_TRACKS: usize = 1;
pub const COL_TAB_ALBUMS: usize = 2;
pub const COL_TAB_ARTISTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn inset(&self, d: i32) -> Rect {
        Rect { x: self.x + d, y: self.y + d, w: (self.w - 2 * d).max(0), h: (self.h - 2 * d).max(0) }
    }
    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect { x: self.x + dx, y: self.y + dy, w: self.w, h: self.h }
    }
}

// ---------------------------------------------------------------------------
// Navigation model
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Home,
    Search,
    Collection,
    Wave,
    Playlist { owner_uid: String, kind: u64 },
    /// Personal sub-genre mix («Мои миксы»); carries `mixes::Mix::id`.
    Mix(String),
    /// Страница сохранённого «Радио по треку».
    Radio(String),
    Album(String),
    Artist(String),
    /// Spotify playlist opened via matched Yandex tracks (state in App::sp_view_*).
    SpPlaylist,
    Lyrics,
    Settings,
    YearReview,
}

static HOME_VIEW: View = View::Home;

pub struct Nav {
    stack: Vec<(View, i32)>,
    fwd: Vec<(View, i32)>,
    pub scroll: i32,
}

impl Nav {
    pub fn new(home: View) -> Nav {
        Nav { stack: vec![(home, 0)], fwd: Vec::new(), scroll: 0 }
    }
    fn save_scroll(&mut self) {
        if let Some(top) = self.stack.last_mut() {
            top.1 = self.scroll;
        }
    }
    pub fn open(&mut self, v: View) {
        self.save_scroll();
        self.fwd.clear();
        self.stack.push((v, 0));
        self.scroll = 0;
    }
    pub fn replace(&mut self, v: View) {
        if let Some(top) = self.stack.last_mut() {
            top.0 = v;
        } else {
            self.stack.push((v, 0));
        }
    }
    pub fn back(&mut self) -> bool {
        if self.stack.len() <= 1 {
            return false;
        }
        self.save_scroll();
        let cur = self.stack.pop().unwrap();
        self.fwd.push(cur);
        self.scroll = self.stack.last().map(|e| e.1).unwrap_or(0);
        true
    }
    pub fn forward(&mut self) -> bool {
        let next = match self.fwd.pop() {
            Some(n) => n,
            None => return false,
        };
        self.save_scroll();
        self.scroll = next.1;
        self.stack.push(next);
        true
    }
    pub fn current(&self) -> &View {
        self.stack.last().map(|e| &e.0).unwrap_or(&HOME_VIEW)
    }
    pub fn set_scroll(&mut self, y: i32) {
        self.scroll = y;
        if let Some(top) = self.stack.last_mut() {
            top.1 = y;
        }
    }
    pub fn can_back(&self) -> bool {
        self.stack.len() > 1
    }
    pub fn can_forward(&self) -> bool {
        !self.fwd.is_empty()
    }
    /// Adds a delta to the content scroll offset, never going above the top.
    pub fn scroll_by(&mut self, delta: i32) {
        self.set_scroll((self.scroll + delta).max(0));
    }
}

// ---------------------------------------------------------------------------
// Events from worker threads
// ---------------------------------------------------------------------------

/// How much of the window a handled event requires to be repainted.
/// `AudioState` ticks arrive 4 times a second during playback; repainting only
/// the player bar for them instead of the whole window keeps 60 fps smooth.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum EventDirty {
    None,
    Player,
    Full,
}

pub enum UiEvent {
    Net { epoch: u64, ev: net::NetEvent },
    Spotify(crate::spotify::SpotifyEvent),
    Prepared {
        gen: u64,
        track_id: String,
        result: Result<String, String>,
        play: bool,
        cache_freed: Option<u64>,
        stream_url: Option<String>,
    },
    AudioState { pos_ms: u64, len_ms: u64, mode: String },
    /// A cover download/transcode finished (ok=false on any failure).
    Cover { key: String, ok: bool },
    /// Sign-in: Yandex returned (or failed to return) a device code.
    LoginCode { gen: u64, result: Result<crate::oauth::DeviceCode, String> },
    /// Sign-in: final outcome of the device flow.
    LoginDone { gen: u64, result: Result<login::LoginSuccess, String> },
    /// Self-updater: check result / download progress / download done.
    Update(crate::updater::UpdateEvent),
    /// Перенос музыки из библиотеки/плейлиста по ссылке.
    Import(crate::importer::ImportEvent),
    /// Ответ API с жанрами исполнителя (для «Карбона»): artist_id, genres (None — запрос не удался).
    RewardGenres { artist_id: String, genres: Option<Vec<String>> },
}

static HWND_MAIN: AtomicIsize = AtomicIsize::new(0);
static EVENTS: Mutex<VecDeque<UiEvent>> = Mutex::new(VecDeque::new());

pub fn post_event(ev: UiEvent) {
    if let Ok(mut q) = EVENTS.lock() {
        q.push_back(ev);
    }
    let h = HWND_MAIN.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            PostMessageW(h as *mut c_void, WM_APP_EVENT, 0, 0);
        }
    }
}

/// Fills `snap.window` from the live main window: the normal (restored)
/// placement from `GetWindowPlacement` plus the maximized flag, so a window
/// closed while maximized still remembers its restored geometry.
fn capture_window(snap: &mut store::Snapshot) {
    let hwnd = HWND_MAIN.load(Ordering::SeqCst) as HWND;
    if hwnd.is_null() {
        return;
    }
    unsafe {
        let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
        wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        let placed = GetWindowPlacement(hwnd, &mut wp) != 0;
        let maximized = IsZoomed(hwnd) != 0 || (placed && wp.showCmd == 3);
        let r = if placed {
            wp.rcNormalPosition
        } else {
            let mut rr = RECT::default();
            if GetWindowRect(hwnd, &mut rr) == 0 {
                return;
            }
            rr
        };
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        if w > 0 && h > 0 {
            snap.window = Some(store::WindowState { x: r.left, y: r.top, w, h, maximized });
        }
    }
}

// ---------------------------------------------------------------------------
// CLI & view specs
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Cli {
    pub view: Option<String>,
    pub exit_after_ms: Option<u64>,
    pub dump_state: Option<PathBuf>,
    pub queue: bool,
    pub search: Option<String>,
    pub vibe: Option<String>,
}

pub fn parse_cli(args: impl Iterator<Item = String>) -> Cli {
    let mut c = Cli::default();
    let v: Vec<String> = args.collect();
    let mut i = 0;
    while i < v.len() {
        match v[i].as_str() {
            "--view" => {
                if i + 1 < v.len() {
                    c.view = Some(v[i + 1].clone());
                    i += 2;
                    continue;
                }
            }
            "--exit-after-ms" => {
                if i + 1 < v.len() {
                    if let Ok(n) = v[i + 1].parse::<u64>() {
                        c.exit_after_ms = Some(n);
                    }
                    i += 2;
                    continue;
                }
            }
            "--dump-state" => {
                if i + 1 < v.len() {
                    c.dump_state = Some(PathBuf::from(&v[i + 1]));
                    i += 2;
                    continue;
                }
            }
            "--queue" => {
                c.queue = true;
                i += 1;
                continue;
            }
            "--search" => {
                if i + 1 < v.len() {
                    c.search = Some(v[i + 1].clone());
                    i += 2;
                    continue;
                }
            }
            "--vibe" => {
                if i + 1 < v.len() {
                    c.vibe = Some(v[i + 1].clone());
                    i += 2;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    c
}

pub fn spec_to_view(spec: &str) -> Option<View> {
    match spec {
        "home" => Some(View::Home),
        "liked" | "collection" => Some(View::Collection),
        "search" => Some(View::Search),
        "wave" => Some(View::Wave),
        "settings" => Some(View::Settings),
        "lyrics" => Some(View::Lyrics),
        "year" | "year_review" => Some(View::YearReview),
        s if s.starts_with("album:") => {
            let id = &s["album:".len()..];
            if id.is_empty() {
                None
            } else {
                Some(View::Album(id.to_string()))
            }
        }
        s if s.starts_with("artist:") => {
            let id = &s["artist:".len()..];
            if id.is_empty() {
                None
            } else {
                Some(View::Artist(id.to_string()))
            }
        }
        s if s.starts_with("playlist:") => {
            let rest = &s["playlist:".len()..];
            let mut it = rest.splitn(2, ':');
            let uid = it.next().unwrap_or("");
            let kind = it.next()?.parse::<u64>().ok()?;
            if uid.is_empty() {
                return None;
            }
            Some(View::Playlist { owner_uid: uid.to_string(), kind })
        }
        s if s.starts_with("mix:") => {
            let id = &s["mix:".len()..];
            if id.is_empty() {
                None
            } else {
                Some(View::Mix(id.to_string()))
            }
        }
        s if s.starts_with("radio:") => {
            let id = &s["radio:".len()..];
            if id.is_empty() {
                None
            } else {
                Some(View::Radio(id.to_string()))
            }
        }
        _ => None,
    }
}

fn last_view_to_view(lv: &store::LastView) -> View {
    match lv {
        store::LastView::Home => View::Home,
        store::LastView::Liked => View::Collection,
        store::LastView::Playlist { uid, kind, .. } => {
            View::Playlist { owner_uid: uid.clone(), kind: *kind }
        }
    }
}

/// Maps a screen to what gets persisted as `last_view` (only the screens that
/// can be restored meaningfully: Home, Liked and a playlist).
pub fn view_to_last_view(v: &View) -> store::LastView {
    match v {
        View::Collection => store::LastView::Liked,
        View::Playlist { owner_uid, kind } => {
            store::LastView::Playlist { uid: owner_uid.clone(), kind: *kind, scroll: 0 }
        }
        _ => store::LastView::Home,
    }
}

/// The screen shown at startup: an explicit `--view` wins over the snapshot.
pub fn initial_view(cli: Option<&str>, lv: &store::LastView) -> View {
    cli.and_then(spec_to_view).unwrap_or_else(|| last_view_to_view(lv))
}

/// Builds the snapshot that gets persisted: profile data, the current screen
/// (only Home, Liked and a playlist can be restored), the tracks of an open
/// playlist (when the rows belong to that screen) and the window placement
/// already known to the app (refreshed separately from the live window).
pub fn snapshot_from_app(app: &App) -> store::Snapshot {
    let scroll = app.nav.scroll.max(0) as usize;
    let mut snap = app.snapshot.clone();
    snap.profile = crate::active_profile().to_string();
    snap.profile = crate::active_profile().to_string();
    snap.account = app.account.clone();
    snap.playlists = app.playlists.clone();
    snap.liked_count = app.liked.len() as u64;
    snap.last_view = match &app.view {
        View::Collection => store::LastView::Liked,
        View::Playlist { owner_uid, kind } => {
            store::LastView::Playlist { uid: owner_uid.clone(), kind: *kind, scroll }
        }
        _ => store::LastView::Home,
    };
    snap.last_tracks = match &app.view {
        View::Playlist { owner_uid, kind } if app.rows_source.as_ref() == Some(&app.view) => {
            Some(store::LastTracks {
                uid: owner_uid.clone(),
                kind: *kind,
                tracks: app.rows.iter().take(500).cloned().collect(),
            })
        }
        _ => None,
    };
    snap
}

/// Time-of-day greeting: «Доброе утро, me» / «Добрый вечер» without a login.
pub fn greeting(hour: u32, login: &str) -> String {
    let base = if hour < 5 {
        "Доброй ночи"
    } else if hour < 12 {
        "Доброе утро"
    } else if hour < 18 {
        "Добрый день"
    } else {
        "Добрый вечер"
    };
    if login.is_empty() {
        base.to_string()
    } else {
        format!("{base}, {login}")
    }
}

fn local_hour() -> u32 {
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        GetLocalTime(&mut st);
    }
    st.wHour as u32
}

/// Human-readable screen name for the top bar and tests.
pub fn view_title(v: &View) -> String {
    match v {
        View::Home => "Главное".to_string(),
        View::Search => "Поиск".to_string(),
        View::Collection => "Коллекция".to_string(),
        View::Wave => "Моя волна".to_string(),
        View::Playlist { .. } => "Плейлист".to_string(),
        View::Mix(_) => "Микс".to_string(),
        View::Radio(_) => "Радио".to_string(),
        View::Album(_) => "Альбом".to_string(),
        View::Artist(_) => "Исполнитель".to_string(),
        View::SpPlaylist => "Плейлист Spotify".to_string(),
        View::Lyrics => "Текст песни".to_string(),
        View::Settings => "Настройки".to_string(),
        View::YearReview => "Итоги года".to_string(),
    }
}

/// True when `View::Search` has something to show: an active query, results,
/// an in-flight request or an error (otherwise the search history is shown).
pub fn search_active(query: &str, results: &Option<api::SearchResults>, loading: bool, error: &Option<String>) -> bool {
    !query.is_empty() || results.is_some() || loading || error.is_some()
}

fn view_spec(v: &View) -> &'static str {
    match v {
        View::Home => "home",
        View::Search => "search",
        View::Collection => "liked",
        View::Wave => "wave",
        View::Playlist { .. } => "playlist",
        View::Mix(_) => "mix",
        View::Radio(_) => "radio",
        View::Album(_) => "album",
        View::Artist(_) => "artist",
        View::SpPlaylist => "sp_playlist",
        View::Lyrics => "lyrics",
        View::Settings => "settings",
        View::YearReview => "yearreview",
    }
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

/// Rotor station id used by the «Моя волна» station.
pub const WAVE_STATION: &str = "user:onyourwave";

/// Активная «Моя волна по треку»: rotor-станция `track:{id}` и подпись для шапки.
#[derive(Clone, Debug)]
pub struct TrackWaveInfo {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: String,
}

impl TrackWaveInfo {
    pub fn station(&self) -> String {
        format!("track:{}", self.track_id)
    }
}

/// Текст уведомления «В начало очереди».
fn play_next_notice(title: &str) -> String {
    format!("Трек «{}» добавлен в начало очереди", title.trim())
}

/// High bit of `gen` marks a «Волна по настроению» batch (routed to the vibe
/// state machine instead of the personal wave).
pub const VIBE_GEN_BIT: u64 = 1 << 63;

pub fn is_vibe_gen(gen: u64) -> bool {
    gen & VIBE_GEN_BIT != 0
}

/// Filters vibe stations to the verified catalog, caps their count and falls
/// back to «Моя волна» when nothing valid is left.
pub fn sanitize_vibe_stations(stations: &[String]) -> Vec<String> {
    let mut out: Vec<String> = stations
        .iter()
        .filter(|s| wave_plan::allowed_station(s))
        .cloned()
        .collect();
    out.truncate(wave_plan::MAX_STATIONS);
    if out.is_empty() {
        out.push(WAVE_STATION.to_string());
    }
    out
}

/// Multi-request state machine of the wave station.
#[derive(Clone, Debug, PartialEq)]
pub enum WaveMode {
    Idle,
    /// Gathering the first batches of a fresh wave session.
    Collect { gen: u64, collected: Vec<api::Track>, ms: u128, stage: u8 },
    /// Gathering additional tracks: keeps requesting rotor batches until
    /// `collected.len() >= WAVE_EXTEND_TARGET` (or tries run out).
    Extend { gen: u64, tries: u8, collected: Vec<api::Track>, stage: u8 },
}

/// «Моя волна» keeps at least this many preloaded upcoming tracks; when the
/// count drops to the minimum, the queue is topped up with a whole target.
pub const WAVE_AHEAD_MIN: usize = 3;
pub const WAVE_EXTEND_TARGET: usize = 4;
const WAVE_EXTEND_MAX_TRIES: u8 = 5;
pub const WAVE_COLLECT_TARGET: usize = 5;
pub const WAVE_COLLECT_MAX_REQUESTS: u8 = 8;
pub const WAVE_EXTEND_MAX_REQUESTS: u8 = WAVE_EXTEND_MAX_TRIES + 1;

/// Recovery stages used when the server stops returning fresh tracks.
pub const WAVE_STAGE_FRESH_SESSION: u8 = 1;
pub const WAVE_STAGE_WIDEN: u8 = 2;
pub const WAVE_STAGE_WIDEN_MORE: u8 = 3;
pub const WAVE_STAGE_COOLDOWN: u8 = 4;
pub const WAVE_STAGE_RESET: u8 = 5;
pub const WAVE_MAX_STAGE: u8 = WAVE_STAGE_RESET;
/// How many last accepted tracks are not repeated on the cooldown stage.
pub const WAVE_REPEAT_COOLDOWN: usize = 50;
/// Length of the id queue sent to the server, same as vibe_queue.
pub const WAVE_QUEUE_CAP: usize = 50;
/// Maximum seeds passed to session/new (the server takes up to 6 itself).
pub const WAVE_MAX_SEEDS: usize = 8;
/// Retry delay after the last recovery stage, ms.
pub const WAVE_WAIT_RETRY_MS: u128 = 1200;

/// What to do after the next wave batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoundStep {
    Again,
    Finish,
    Escalate,
    Wait,
}

pub fn wave_round_step(
    collected: usize,
    requests: u8,
    target: usize,
    max_requests: u8,
    stage: u8,
    max_stage: u8,
) -> RoundStep {
    if collected >= target {
        return RoundStep::Finish;
    }
    if requests < max_requests {
        return RoundStep::Again;
    }
    if collected > 0 {
        return RoundStep::Finish;
    }
    if stage < max_stage {
        return RoundStep::Escalate;
    }
    RoundStep::Wait
}

pub fn stage_filter(stage: u8) -> crate::player::SeenFilter {
    if stage >= WAVE_STAGE_RESET {
        crate::player::SeenFilter::Off
    } else if stage >= WAVE_STAGE_COOLDOWN {
        crate::player::SeenFilter::Cooldown
    } else {
        crate::player::SeenFilter::Strict
    }
}

/// Adds unique extra seeds, keeping the total within `WAVE_MAX_SEEDS`.
pub fn widen_seeds(mut seeds: Vec<String>, extras: &[&str]) -> Vec<String> {
    for e in extras {
        if !seeds.iter().any(|s| s == e) {
            seeds.push((*e).to_string());
        }
    }
    seeds.truncate(WAVE_MAX_SEEDS);
    seeds
}

/// Добавляет сид направления «Встряхнуть» (`artist:<id>`), если он выбран.
/// Сид всегда сохраняется: при переполнении вытесняется последний из базовых.
pub fn add_shake_seed(mut seeds: Vec<String>, shake: Option<&str>) -> Vec<String> {
    let Some(a) = shake else {
        return seeds;
    };
    if seeds.iter().any(|s| s == a) {
        return seeds;
    }
    if seeds.len() >= WAVE_MAX_SEEDS {
        seeds.truncate(WAVE_MAX_SEEDS - 1);
    }
    widen_seeds(seeds, &[a])
}

/// Следующий артист по кругу от `pos`; пропускает `skip`.
pub fn next_shake_artist(cands: &[u64], pos: usize, skip: &[u64]) -> Option<(usize, u64)> {
    if cands.is_empty() {
        return None;
    }
    for step in 1..=cands.len() {
        let i = (pos + step) % cands.len();
        let id = cands[i];
        if !skip.contains(&id) {
            return Some((i, id));
        }
    }
    None
}

/// Топ-16 любимых артистов по числу лайков (при равенстве — по имени).
pub fn shake_candidates_from(order: &[String], tracks: &HashMap<String, api::Track>) -> Vec<u64> {
    let mut stats: HashMap<u64, (usize, String)> = HashMap::new();
    for id in order {
        let Some(t) = tracks.get(id) else {
            continue;
        };
        let Ok(aid) = t.artist_id.trim().parse::<u64>() else {
            continue;
        };
        let e = stats.entry(aid).or_insert_with(|| (0, String::new()));
        e.0 += 1;
        if e.1.is_empty() && !t.artist.trim().is_empty() {
            e.1 = t.artist.trim().to_string();
        }
    }
    let mut v: Vec<(u64, usize, String)> = stats
        .into_iter()
        .map(|(id, (count, name))| (id, count, name))
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)).then_with(|| a.0.cmp(&b.0)));
    v.into_iter().take(16).map(|(id, _, _)| id).collect()
}

/// Сиды вайба на ступени `stage` без учёта «Встряхнуть».
fn vibe_seeds_base(stations: &[String], mood: Option<&str>, stage: u8) -> Vec<String> {
    let base = wave_plan::session_seeds(stations, mood);
    if stage <= WAVE_STAGE_FRESH_SESSION {
        base
    } else if stage == WAVE_STAGE_WIDEN {
        widen_seeds(base, &["personal:hits"])
    } else {
        widen_seeds(base, &["personal:hits", WAVE_STATION])
    }
}

/// Сиды личной/трековой волны на ступени `stage` без учёта «Встряхнуть».
fn wave_seeds_base(tw: Option<&TrackWaveInfo>, stage: u8) -> Vec<String> {
    if let Some(tw) = tw {
        let base = vec![tw.station()];
        let artist = if tw.artist_id.is_empty() {
            None
        } else {
            Some(format!("artist:{}", tw.artist_id))
        };
        if stage <= WAVE_STAGE_FRESH_SESSION {
            base
        } else if stage == WAVE_STAGE_WIDEN {
            match &artist {
                Some(a) => widen_seeds(base, &[a.as_str()]),
                None => widen_seeds(base, &["personal:hits"]),
            }
        } else {
            let seeds = match &artist {
                Some(a) => widen_seeds(base, &[a.as_str()]),
                None => base,
            };
            widen_seeds(seeds, &["personal:hits", WAVE_STATION])
        }
    } else {
        let base = vec![WAVE_STATION.to_string()];
        if stage <= WAVE_STAGE_FRESH_SESSION {
            base
        } else {
            widen_seeds(base, &["personal:hits"])
        }
    }
}

/// Appends fresh ids to the server queue ring (keeps the last `cap` ids).
pub fn push_queue_ring(queue: &mut Vec<String>, fresh: &[api::Track], cap: usize) {
    for t in fresh {
        queue.push(t.id.clone());
    }
    if queue.len() > cap {
        let excess = queue.len() - cap;
        queue.drain(0..excess);
    }
}

/// Deferred retry after the last recovery stage is exhausted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaveWait {
    VibeCollect,
    WaveCollect,
    VibeExtend,
    WaveExtend,
}

/// Counts upcoming queue items after the current one that satisfy
/// `is_preloaded` (already cached on disk or queued for background prefetch).
pub fn count_preloaded_ahead(q: &Queue, is_preloaded: impl Fn(&api::Track) -> bool) -> usize {
    if q.order.is_empty() || q.pos >= q.order.len() {
        return 0;
    }
    q.order
        .iter()
        .skip(q.pos + 1)
        .filter_map(|&idx| q.items.get(idx))
        .filter(|t| is_preloaded(t))
        .count()
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Какое однострочное поле сейчас в фокусе.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFocus {
    None,
    Search,
    Ai(isize),
    SpotifyClient,
    /// Поле со ссылкой на библиотеку в карточке «Перенос музыки».
    Import,
}

pub struct App {
    pub view: View,
    pub nav: Nav,
    pub playlists: Vec<api::Playlist>,
    pub offline: bool,
    pub first_paint_ms: Option<u128>,
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
    pub pending_events: Vec<UiEvent>,
    pub started: Instant,
    pub log_path: PathBuf,
    /// `YM_RS_PERF=1` enables paint timing lines in `perf.log` next to the startup log.
    pub perf: bool,
    pub snapshot: store::Snapshot,
    pub token: String,
    // Yandex sign-in overlay (OAuth device flow).
    pub login: Option<login::LoginState>,
    pub login_gen: u64,
    pub login_cancel: Option<Arc<AtomicBool>>,
    // Перенос музыки из библиотеки другого аккаунта по ссылке.
    pub import_field: input::TextField,
    pub import_ui: crate::importer::ImportUi,
    pub import_gen: u64,
    pub import_cancel: Option<Arc<AtomicBool>>,
    pub dump_state: Option<PathBuf>,
    pub exit_after_ms: Option<u64>,
    pub hits: widgets::Hits,
    /// Small intern table for artist ids in `Hit::ArtistLink`/`Hit::PlayerArtist`:
    /// cloning an `Arc<str>` on a 60 fps frame is O(1) and allocation-free.
    pub artist_intern: HashMap<String, Arc<str>>,
    pub hover: Option<widgets::Hit>,
    pub hover_target: Option<HoverTarget>,
    /// Предыдущая hover-цель и момент, когда курсор с неё ушёл (для затухания).
    pub hover_left: Option<(HoverTarget, Instant)>,
    pub pressed: Option<widgets::Hit>,
    pub uid: String,
    pub volume: u16,
    pub position_ms: u64,
    pub length_ms: u64,
    // Task 8: snapshot-backed profile data and list rows.
    pub account: Option<store::Account>,
    pub liked_order: Vec<String>,
    pub liked: HashSet<String>,
    pub liked_tracks: HashMap<String, api::Track>,
    pub liked_loaded: bool,
    /// Фоновая сверка «Мне нравится» с сервером: одна в пути, раз в
    /// `LIKES_SYNC_INTERVAL_MS`, ошибки тихие (с паузой `LIKES_SYNC_RETRY_MS`).
    pub likes_sync_inflight: bool,
    pub likes_sync_last_ms: u64,
    pub likes_sync_retry_at_ms: u64,
    /// Сколько `ToggleLike` сейчас в пути (сверка ждёт их завершения).
    pub likes_toggle_pending: u32,
    /// Когда последний раз лайк/анлайк менялся локально (защита от гонки со сверкой).
    pub likes_toggled_at: Option<Instant>,
    /// Порядковый номер запросов `LikedIds` и номер последнего применённого:
    /// ответы, пришедшие не по порядку, не перезаписывают более свежие данные.
    pub likes_seq: u64,
    pub likes_applied_seq: u64,
    pub rows: Vec<api::Track>,
    pub rows_gen: u64,
    pub rows_source: Option<View>,
    pub loading: bool,
    pub status_text: String,
    /// Короткое уведомление в подзаголовке плеера: текст и момент истечения.
    pub notice: Option<(String, Instant)>,
    // Task 9: playback state.
    pub queue: Option<Queue>,
    pub queue_ctx: Option<View>,
    pub playing_item: Option<usize>,
    pub want_playing: bool,
    pub paused: bool,
    pub play_gen: u64,
    pub prefetch_inflight: HashSet<String>,
    pub consecutive_errors: u8,
    pub tx_audio: Sender<AudioCmd>,
    pub tx_prepare: PrepareTx,
    pub audio_playing: bool,
    /// The current track has been observed playing at least once (`mode == "playing"`).
    pub audio_active: bool,
    pub rng_state: u64,
    // Task 10: network, likes and wave.
    pub wave: WaveState,
    pub wave_mode: WaveMode,
    /// Set when a wave extend was requested because playback ran out of
    /// tracks: the appended batch should auto-advance. Proactive top-ups
    /// (while the current track is still playing) leave this false.
    pub wave_extend_advance: bool,
    /// Активная «Моя волна по треку» (None — персональная волна).
    pub track_wave: Option<TrackWaveInfo>,
    pub wave_session: Option<String>,
    pub wave_queue: Vec<String>,
    pub wave_stage: u8,
    pub wave_wait: Option<(WaveWait, u128)>,
    /// artist:<id> — дополнительный сид направления после «Встряхнуть».
    pub wave_shake_artist: Option<String>,
    /// Индекс последнего выбранного артиста в списке кандидатов.
    pub wave_shake_pos: usize,
    pub tx_net: crate::net::EpochPool,
    /// Profile epoch: stale network responses from a previous profile are ignored.
    pub profile_epoch: u64,
    // Spotify profile state (loaded from profiles/spotify).
    pub sp: crate::spotify::SpState,
    pub sp_status: Option<String>,
    pub sp_auth_pending: bool,
    pub sp_importing: Option<(String, usize, usize)>,
    pub sp_import_error: Option<String>,
    pub sp_liked_total: usize,
    pub spotify_client_field: input::TextField,
    pub sp_client_rect: Option<Rect>,
    pub sp_view_title: String,
    pub sp_view_sub: String,
    pub sp_view_tracks: Vec<api::Track>,
    pub sp_view_source: String,
    pub sp_playlist_idx: usize,
    // Listening history (spec 5.16): accrued actual playback time per year.
    pub listen: listen::ListenLog,
    pub listen_path: PathBuf,
    /// Track of the current play session (from `start_at` until it is finalized).
    pub listen_track: Option<api::Track>,
    pub listen_session_ms: u64,
    pub listen_last_tick: Option<Instant>,
    pub listen_dirty: bool,
    pub listen_saved: Instant,
    // Plan B: data screens (Home shelves, Search, Collection tabs, Album, Artist).
    pub home_landing: Option<Vec<api::Shelf>>,
    pub home_feed: Option<Vec<api::Shelf>>,
    pub home_error: Option<String>,
    pub home_loading: bool,
    pub home_feed_loading: bool,
    pub shelf_off: Vec<usize>,
    pub search_gen: u64,
    pub search_results: Option<api::SearchResults>,
    pub search_loading: bool,
    pub search_error: Option<String>,
    pub search_query: String,
    /// Поле поиска в топбаре (рисуется в backbuffer, без нативного EDIT).
    pub search_field: input::TextField,
    /// Поля «Адрес API», «Модель», «API-ключ» в настройках.
    pub ai_fields: [input::TextField; 3],
    pub text_focus: TextFocus,
    pub text_edited_at: Option<Instant>,
    pub text_caret_on: bool,
    /// Накопленная дробная дельта колеса в пикселях.
    pub wheel_accum: f32,
    pub scroll_info: Option<widgets::ScrollInfo>,
    pub scrollbar_drag: Option<widgets::ScrollbarDrag>,
    /// Текущая (анимированная) ширина боковой панели в dp.
    pub sidebar_visual: f32,
    pub search_tab: usize,
    pub search_history: Vec<String>,
    pub search_debounce: Option<(String, Instant)>,
    pub collection_tab: usize,
    pub col_albums: Option<Vec<api::Album>>,
    pub col_artists: Option<Vec<api::Artist>>,
    pub col_playlists: Option<Vec<api::Playlist>>,
    pub col_error: Option<String>,
    pub col_loading: bool,
    /// Which collection tab currently has a request in flight (at most one).
    pub col_loading_tab: Option<usize>,
    pub album_gen: u64,
    pub album_data: Option<(api::Album, Vec<api::Track>)>,
    pub album_error: Option<String>,
    pub album_loading: bool,
    /// Album id of the in-flight `LoadAlbum` request, to avoid duplicates.
    pub album_req_id: Option<String>,
    pub artist_gen: u64,
    pub artist_data: Option<api::ArtistPage>,
    pub artist_error: Option<String>,
    pub artist_loading: bool,
    /// Artist id of the in-flight `LoadArtist` request, to avoid duplicates.
    pub artist_req_id: Option<String>,
    // Stage 4: cover images (disk-cached PNG + in-memory LRU of decoded bitmaps).
    pub covers: image::CoverCache,
    pub tx_img: crate::net::WorkerPool<image::ImgCmd>,
    // Stage 5: queue panel, settings, lyrics, year review.
    pub queue_open: bool,
    pub queue_scroll: i32,
    /// Позиция текущего трека, к которой очередь уже автоматически подкручена.
    /// Пока значение совпадает, ручная прокрутка колесом не сбрасывается.
    pub queue_scroll_for: Option<usize>,
    /// Максимальная прокрутка списка очереди (обновляется при отрисовке панели).
    pub queue_scroll_max: i32,
    pub settings: store::Settings,
    pub cache_bytes: u64,
    pub cache_msg: Option<String>,
    pub lyrics_gen: u64,
    pub lyrics_track: Option<api::Track>,
    pub lyrics_text: Option<String>,
    pub lyrics_error: Option<String>,
    pub lyrics_loading: bool,
    pub year_year: Option<i32>,
    pub postcard_msg: Option<String>,
    pub tray_added: bool,
    pub hidden_to_tray: bool,
    /// Reusable offscreen buffer for WM_PAINT; recreated only on size change.
    pub(crate) backbuffer: Option<BackBuffer>,
    // Settings screen: unsaved AI-wave field edits (saved after a pause).
    pub settings_dirty: Option<Instant>,
    // Stage 7: «Волна по настроению» (spec 5.15).
    pub vibe_edit: HWND,
    pub vibe_panel_open: bool,
    /// Hint under the vibe strip (missing AI settings or an empty prompt).
    pub vibe_panel_msg: Option<String>,
    /// Selected preset tab and first visible preset row.
    pub vibe_tab: usize,
    pub vibe_scroll: usize,
    pub vibe_input: String,
    pub vibe_ai: bool,
    pub vibe_planning: bool,
    pub vibe_plan_gen: u64,
    pub vibe_pending_prompt: String,
    pub vibe_status: Option<String>,
    pub vibe_prompt: Option<String>,
    pub vibe_title: String,
    pub vibe_stations: Vec<String>,
    pub vibe_mood: Option<String>,
    pub vibe_session: Option<String>,
    pub vibe_queue: Vec<String>,
    pub vibe_note: Option<String>,
    pub vibe_station_idx: usize,
    pub vibe_state: WaveState,
    pub vibe_mode: WaveMode,
    pub vibe_stage: u8,
    /// Metadata (title, cover, track count) of the currently opened playlist,
    /// kept even when it is not part of the sidebar list (e.g. a generated
    /// landing card).
    pub playlist_meta: Option<api::Playlist>,
    /// Personal sub-genre mixes («Мои миксы») on the Home screen.
    pub mixes: Vec<crate::mixes::Mix>,
    /// Last built/saved mixes metadata used by `needs_rebuild`.
    pub mixes_file: Option<crate::mixes::MixesFile>,
    pub mixes_built_ms: u64,
    pub mixes_building: bool,
    pub mixes_gen: u64,
    pub mixes_scroll: usize,
    /// Сохранённые «Радио по треку» (radios.json).
    pub saved_radios: Vec<crate::radios::Radio>,
    /// Трек, для которого сейчас собирается новое радио (ждём N::RadioBuilt).
    pub radio_building: Option<api::Track>,
    /// id радио, которое сейчас реально играет (для дописывания треков).
    pub saved_radio: Option<String>,
    pub radio_gen: u64,
    /// Поколение фоновых авто-обновлений радио (отдельно от ручного radio_gen).
    pub radio_auto_gen: u64,
    /// Радио (seed.id), которое сейчас пересобирается в фоне.
    pub radio_auto_inflight: Option<String>,
    /// Когда в последний раз проверяли необходимость авто-обновления (wall ms).
    pub radio_auto_last_check_ms: u64,
    /// До какого времени (wall ms) не повторять авто-обновление после ошибки сети.
    pub radio_auto_retry_at_ms: u64,
    /// Недельный кэш рекомендаций «Собираем для вас».
    pub weekly: Option<crate::weekly::WeeklyFile>,
    pub weekly_loading: bool,
    pub weekly_gen: u64,
    /// Infinite radio continuation of a finished playlist, seeded by it.
    pub radio: Option<RadioContinuation>,
    /// Active needle drag: (cursor angle around the pivot at press, progress at press).
    pub vinyl_drag: Option<(f32, f32)>,
    /// Трек, у которого только что переключили лайк, и время — для «пульса» сердца.
    pub like_pulse: Option<(String, Instant)>,
    pub hover_since: Option<Instant>,
    pub view_anim_started: Option<Instant>,
    pub queue_t: f32,
    pub scroll_visual: f32,
    pub anim_last: Instant,
    pub position_at: Option<Instant>,
    // Audio-reactive equalizer marks (playing track row) for 60 fps partial blits.
    pub eq_marks: Vec<views::EqMark>,
    // Vinyl record overlay (cover click) and always-on-top mini player.
    pub vinyl_open: bool,
    pub vinyl_t: f32,
    pub vinyl_src: Rect,
    pub vinyl_angle: f32,
    pub vinyl_arm: f32,
    /// Smoothed playback progress (0..1) driving the tonearm position.
    pub vinyl_progress: f32,
    /// Показывать ли стрелки скинов тонарма (курсор в зоне тонарма/стрелок).
    pub vinyl_arm_ui: bool,
    /// Когда стрелки были показаны (для плавного появления за anim::HOVER_MS).
    pub vinyl_arm_ui_since: Option<Instant>,
    /// Открыт ли каталог тонармов в оверлее вертушки.
    pub tonearm_catalog_open: bool,
    /// Плавность каталога 0..1 (открытие/закрытие).
    pub tonearm_catalog_t: f32,
    /// Курсор в верхней зоне вертушки — видна кнопка «Скины».
    pub vinyl_skins_ui: bool,
    pub vinyl_skins_ui_since: Option<Instant>,
    // Тонармы-награды: прогресс, открытые скины, кэш жанров (`rewards.json`).
    pub rewards: crate::rewards::RewardsState,
    pub rewards_path: PathBuf,
    /// artist_id, для которых уже идёт фоновая загрузка жанров.
    pub reward_genres_inflight: HashSet<String>,
    /// Главное окно скрыто (свёрнуто или в трее) — не рисовать и не анимировать его.
    pub background: bool,
    /// Анимационный таймер и анализатор спектра уже усыплены (окно скрыто и мини закрыт).
    background_paused: bool,
    pub mini_open: bool,
    /// The mini window needs a repaint this animation tick (set by `anim_tick`).
    pub mini_dirty: bool,
    pub mini_hwnd: HWND,
    // Зимний снежок: отдельное прозрачное click-through окно поверх главного.
    pub snow: crate::snow::Snow,
    pub snow_hwnd: HWND,
    pub snow_pixels: Vec<u32>,
    pub snow_w: i32,
    pub snow_h: i32,
    /// Снежное окно сейчас показано.
    pub snow_shown: bool,
    /// Накопитель времени до следующего кадра снега (33 мс).
    pub snow_acc_ms: u64,
    /// Метка прошлого тика симуляции.
    pub snow_last: Option<Instant>,
    /// Сейчас зимний сезон (1 декабря — 28 февраля), обновляется в `listen_tick`.
    pub snow_season: bool,
    pub mini_drag: Option<(i32, i32)>,
    pub mini_auto: bool,
    pub mini_hover: Option<widgets::MiniHit>,
    pub mini_hits: Vec<(Rect, widgets::MiniHit)>,
    /// Общий сглаженный/авто-нормированный драйвер визуализаторов (мини, винил, бар).
    pub viz: viz::VizDrive,
    pub viz_auto: viz::VizAuto,
    /// Какой ползунок «Сила» сейчас тянут: индекс места 0..2.
    pub viz_strength_drag: Option<usize>,
    /// Идёт перетаскивание ползунка «Задержка визуализатора».
    pub viz_delay_drag: bool,
    /// Текущие настройки звукового тракта (общие для всех профилей).
    pub fx: crate::audio_fx::FxSettings,
    /// Активная вкладка карточки «Звук» в настройках.
    pub sound_tab: sound_page::SoundTab,
    /// Ползунки звука, запомненные при последней отрисовке карточки.
    pub sound_rows: Vec<sound_page::SoundRow>,
    /// Активное перетаскивание ползунка звука: (id, прямоугольник дорожки).
    pub sound_drag: Option<(u16, Rect)>,
    /// Кэш PARGB-слоёв и спрайтов слоёного мини-окна.
    pub mini_cache: views::MiniCache,
    /// Пользователь тянет ползунок размера в настройках.
    pub mini_size_drag: bool,
    /// Окно мини-плеера показано как превью размера над ползунком.
    pub mini_preview: bool,
    pub mini_was_open: bool,
    /// Мини-плеер: выдвижение диска 0..1 (0 — видно ~12 %, 1 — ~60 %), скорость 1/с.
    pub mini_slide: f32,
    pub mini_slide_vel: f32,
    /// Собственный угол поворота диска мини-плеера, градусы 0..360.
    pub mini_angle: f32,
    /// Угловая скорость диска мини-плеера, град/мс (0..anim::MINI_SPIN_DEG_PER_MS).
    pub mini_spin: f32,
    /// Производная угловой скорости (для пружины), град/мс².
    pub mini_spin_vel: f32,
    // Progressive playback: first partial stream file, later swapped to the full track.
    pub stream_partial: bool,
    pub stream_path: Option<String>,
    /// Self-updater UI state (overlay, background check).
    pub update: crate::updater::UpdateUi,
    /// Automatic update checks are allowed (off with `--no-update-check` / `YM_RS_NO_UPDATE`).
    pub update_check_allowed: bool,
    /// App start time (ms epoch): the first automatic check waits a few seconds.
    pub update_started_ms: u64,
    /// No automatic retry before this moment (ms epoch) after a failed check.
    pub update_auto_backoff_until: u64,
}

/// Rotor continuation for any finite queue (playlist, album, artist, liked,
/// search, feed) that ran out of tracks: an infinite radio seeded by the
/// current track (`track:{id}`), kept alive by one rotor session.
#[derive(Clone, Debug)]
pub struct RadioContinuation {
    /// Stable key of the queue source the continuation belongs to.
    pub key: String,
    /// Track used as the `track:{id}` seed when the session is created.
    pub seed_track: String,
    pub session_id: Option<String>,
    pub heard: Vec<String>,
    pub gen: u64,
    pub tries: u8,
    pub pending: bool,
    /// Playback already reached the end of the queue and waits for the batch.
    pub wake: bool,
}

/// Dedicated gen bit for radio-continuation responses so they never collide
/// with the vibe session or the personal wave.
pub const RADIO_GEN_BIT: u64 = 1 << 62;

fn is_radio_gen(gen: u64) -> bool {
    gen & RADIO_GEN_BIT != 0 && gen & VIBE_GEN_BIT == 0
}

/// What needs repainting after an animation tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimDirty {
    None,
    Player,
    /// Only the scroll offset moved: the content area needs a repaint, the
    /// sidebar, top bar and player bar are unchanged.
    Content,
    /// Одновременно анимируются контент и плеер (например, hover перешёл из
    /// списка на кнопку плеера): перерисовать обе области без всего окна.
    ContentAndPlayer,
    /// Hover на сайдбаре/топбаре: перерисовать только эти две области.
    Chrome,
    Full,
}

/// Logical hover object: a widget group (track row, card, hero) or a single
/// ungrouped hit. Moving between children of the same group keeps the target
/// and does not restart the hover fade.
#[derive(Clone, Debug, PartialEq)]
pub enum HoverTarget {
    Group(widgets::HoverGroup),
    Hit(widgets::Hit),
}

impl HoverTarget {
    pub fn new(hit: &widgets::Hit, group: Option<widgets::HoverGroup>) -> Self {
        match group.or_else(|| hit.hover_group()) {
            Some(g) => HoverTarget::Group(g),
            None => HoverTarget::Hit(hit.clone()),
        }
    }

    /// Область окна, которую нужно перерисовать при затухании этой цели.
    pub fn region(&self) -> widgets::HoverRegion {
        match self {
            HoverTarget::Group(_) => widgets::HoverRegion::Content,
            HoverTarget::Hit(hit) => widgets::hover_region(hit),
        }
    }

    /// Относится ли цель к данному хиту (сам хит или его hover-группа).
    fn matches_hit(&self, hit: &widgets::Hit) -> bool {
        match self {
            HoverTarget::Hit(old) => old == hit,
            HoverTarget::Group(old) => hit.hover_group().as_ref() == Some(old),
        }
    }
}

/// True when a prepared-track event belongs to the track we are waiting for.
pub fn is_current_prepared(ev_gen: u64, active_gen: u64, ev_track_id: &str, want_track_id: &str) -> bool {
    ev_gen == active_gen && ev_track_id == want_track_id
}

/// Small xorshift64 PRNG (same idea as the legacy GUI) for shuffle order.
pub fn rand_below(state: &mut u64, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let mut x = *state;
    if x == 0 {
        x = 0x9E37_79B9_7F4A_7C15;
    }
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    ((x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize) % n
}

/// Updates one AI-wave setting from text typed in the Settings screen.
/// Returns true when the stored value changed.
pub fn apply_ai_field(ai: &mut store::AiWave, id: isize, text: &str) -> bool {
    let value = text.trim();
    let slot = match id {
        ID_SET_ENDPOINT => &mut ai.endpoint,
        ID_SET_MODEL => &mut ai.model,
        ID_SET_KEY => &mut ai.api_key,
        _ => return false,
    };
    if slot.as_str() == value {
        false
    } else {
        *slot = value.to_string();
        true
    }
}

/// Индекс поля «ИИ-волна» (0 — адрес API, 1 — модель, 2 — ключ) по id контрола.
pub fn ai_field_index(id: isize) -> Option<usize> {
    match id {
        ID_SET_ENDPOINT => Some(0),
        ID_SET_MODEL => Some(1),
        ID_SET_KEY => Some(2),
        _ => None,
    }
}

/// id контрола поля «ИИ-волна» по индексу.
pub fn ai_field_id(i: usize) -> isize {
    match i {
        0 => ID_SET_ENDPOINT,
        1 => ID_SET_MODEL,
        _ => ID_SET_KEY,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldEdit {
    None,
    TextChanged,
    Copy,
    Cut,
    Paste,
    Submit,
    Escape,
}

/// Обрабатывает клавишу в однострочном поле. Возвращает (обработана ли
/// клавиша полем, что именно произошло с текстом/фокусом).
fn apply_field_key(field: &mut input::TextField, vk: usize, ctrl: bool, shift: bool) -> (bool, FieldEdit) {
    match vk {
        VK_LEFT => {
            if ctrl {
                field.move_word_left(shift);
            } else {
                field.move_left(shift);
            }
            (true, FieldEdit::None)
        }
        VK_RIGHT => {
            if ctrl {
                field.move_word_right(shift);
            } else {
                field.move_right(shift);
            }
            (true, FieldEdit::None)
        }
        VK_HOME => {
            field.move_home(shift);
            (true, FieldEdit::None)
        }
        VK_END => {
            field.move_end(shift);
            (true, FieldEdit::None)
        }
        VK_BACK => {
            if field.backspace() {
                (true, FieldEdit::TextChanged)
            } else {
                (true, FieldEdit::None)
            }
        }
        VK_DELETE => {
            if field.delete() {
                (true, FieldEdit::TextChanged)
            } else {
                (true, FieldEdit::None)
            }
        }
        VK_RETURN => (true, FieldEdit::Submit),
        VK_ESCAPE => (true, FieldEdit::Escape),
        _ if ctrl && vk == b'A' as usize => {
            field.select_all();
            (true, FieldEdit::None)
        }
        _ if ctrl && vk == b'C' as usize => (true, FieldEdit::Copy),
        _ if ctrl && vk == b'X' as usize => (true, FieldEdit::Cut),
        _ if ctrl && vk == b'V' as usize => (true, FieldEdit::Paste),
        _ => (false, FieldEdit::None),
    }
}

/// True when the AI wave has everything it needs before offering the prompt
/// box: the toggle is on and the endpoint, model and API key are all set.
pub fn ai_wave_ready(ai: &store::AiWave) -> bool {
    ai.enabled
        && !ai.endpoint.trim().is_empty()
        && !ai.model.trim().is_empty()
        && !ai.api_key.trim().is_empty()
}

/// Top of the header buttons row on the Wave screen (clear of the subtitle,
/// which ends at `c.y + s(70, dpi)`).
pub fn wave_buttons_top(c: Rect, dpi: u32) -> i32 {
    c.y + s(96, dpi)
}

/// Top of the «Подобрать станции с помощью ИИ» strip on the Wave screen.
pub fn wave_tab_top(c: Rect, dpi: u32) -> i32 {
    wave_buttons_top(c, dpi) + s(30, dpi) + s(16, dpi)
}

/// Visible band of an input field (in field-local Y coordinates) when its
/// frame `[edit_y, edit_y + edit_h)` is clipped to `[area_y, area_bottom)`.
/// `None` means the field is completely outside the visible area.
pub fn edit_visible_band(edit_y: i32, edit_h: i32, area_y: i32, area_bottom: i32) -> Option<(i32, i32)> {
    let top = (area_y - edit_y).max(0);
    let bottom = (area_bottom - edit_y).min(edit_h).max(0);
    if bottom > top {
        Some((top, bottom))
    } else {
        None
    }
}

/// New first-row index of the preset browser after an up/down arrow click.
pub fn clamp_preset_scroll(cur: usize, dir: i32, n: usize, cols: usize) -> usize {
    let rows = (n + cols.max(1) - 1) / cols.max(1);
    let max = rows.saturating_sub(1) as i32;
    (cur as i32).saturating_add(dir).clamp(0, max).max(0) as usize
}

/// Rows of `View::Mix(id)`: the tracks stored in the loaded mix, or an empty
/// list after a rebuild renamed the slugs (the screen falls back to «Микс»).
fn mix_rows(mixes: &[crate::mixes::Mix], id: &str) -> Vec<api::Track> {
    mixes
        .iter()
        .find(|m| m.id == id)
        .map(|m| m.tracks.clone())
        .unwrap_or_default()
}

/// Главное окно скрыто от пользователя: свёрнуто в панель задач или скрыто в трей.
pub fn main_is_hidden(visible: bool, iconic: bool) -> bool {
    !visible || iconic
}

/// Нужно ли полностью усыпить главный поток и анализатор спектра:
/// главное окно скрыто и мини-плеер не открыт.
pub fn background_needed(visible: bool, iconic: bool, mini_open: bool) -> bool {
    main_is_hidden(visible, iconic) && !mini_open
}

/// Всплывать ли мини-плееру автоматически при сворачивании или уходе в трей.
pub(crate) fn auto_show_mini(mini_open: bool, auto_on_minimize: bool) -> bool {
    !mini_open && auto_on_minimize
}

impl App {
    /// Number of rows in the current list view.
    pub fn rows_count(&self) -> usize {
        self.rows.len()
    }

    /// Recomputes `rows` for `self.view` from local data (likes cache and
    /// snapshot's last tracks). Never touches the network.
    pub fn refresh_rows(&mut self) {
        let v = self.view.clone();
        let rows: Vec<api::Track> = match &v {
            View::Collection => {
                if self.liked_loaded {
                    self.liked_order
                        .iter()
                        .filter_map(|id| self.liked_tracks.get(id).cloned())
                        .collect()
                } else {
                    Vec::new()
                }
            }
            View::Playlist { owner_uid, kind } => match &self.snapshot.last_tracks {
                Some(lt) if lt.uid == *owner_uid && lt.kind == *kind => lt.tracks.clone(),
                _ => Vec::new(),
            },
            View::Mix(id) => mix_rows(&self.mixes, id),
            View::Radio(id) => {
                if self.saved_radio.as_deref() == Some(id.as_str()) {
                    if let Some(q) = self.queue.as_ref() {
                        q.items.clone()
                    } else {
                        self.find_saved_radio(id).map(|r| r.tracks).unwrap_or_default()
                    }
                } else {
                    self.find_saved_radio(id).map(|r| r.tracks).unwrap_or_default()
                }
            }
            View::Wave => match (&self.queue, &self.queue_ctx) {
                (Some(q), Some(ctx)) if *ctx == View::Wave => q.items.clone(),
                _ => Vec::new(),
            },
            View::Album(_) => self.album_data.as_ref().map(|(_, t)| t.clone()).unwrap_or_default(),
            View::Artist(_) => self.artist_data.as_ref().map(|p| p.tracks.clone()).unwrap_or_default(),
            View::SpPlaylist => self.sp_view_tracks.clone(),
            View::Search => self.search_results.as_ref().map(|r| r.tracks.clone()).unwrap_or_default(),
            _ => Vec::new(),
        };
        self.rows = rows;
        self.rows_source = Some(v);
        self.rows_gen = self.rows_gen.wrapping_add(1);
    }

    /// Restores the playlist scroll offset remembered in `last_view`.
    pub fn restore_scroll(&mut self, lv: &store::LastView) {
        if let (
            store::LastView::Playlist { uid, kind, scroll },
            View::Playlist { owner_uid, kind: k },
        ) = (lv, &self.view)
        {
            if uid == owner_uid && kind == k && *scroll > 0 {
                self.nav.set_scroll(*scroll as i32);
            }
        }
    }

    /// Copies live state into the snapshot (called right before saving).
    pub fn snapshot_sync(&mut self) {
        self.snapshot = snapshot_from_app(self);
    }

    /// Rebuilds the snapshot from live state, refreshes the window placement
    /// from the live window and writes `ui_snapshot.json`. Cheap (a few KB),
    /// so it is called on screen switches, like changes, move/resize end and exit.
    pub fn persist_snapshot(&mut self) {
        let mut snap = snapshot_from_app(self);
        capture_window(&mut snap);
        self.snapshot = snap;
        let _ = store::save_snapshot(&self.snapshot);
    }

    // -- Yandex sign-in overlay (OAuth device flow) --------------------------

    fn refresh_native_edits(&mut self) {
        place_vibe_edit(self);
    }

    fn cancel_login_worker(&mut self) {
        if let Some(flag) = self.login_cancel.take() {
            flag.store(true, Ordering::SeqCst);
        }
    }

    /// Opens the full-window sign-in overlay from Settings (or first run).
    pub fn open_login(&mut self) {
        if self.login.is_some() {
            return;
        }
        // Opened only from the Settings button: the overlay can always be
        // dismissed back to Settings, even if the saved token is empty.
        let switching = true;
        self.blur_text_field();
        self.cancel_login_worker();
        self.login_gen = self.login_gen.wrapping_add(1);
        self.login = Some(login::LoginState::new(switching));
        self.clear_hover();
        self.pressed = None;
        self.refresh_native_edits();
    }

    /// Closes the overlay (cancel / Esc) and stops the background poller.
    pub fn close_login(&mut self) {
        self.cancel_login_worker();
        self.login = None;
        self.login_gen = self.login_gen.wrapping_add(1);
        self.clear_hover();
        self.pressed = None;
        self.refresh_native_edits();
    }

    /// Esc / «Отмена»: closes the overlay when switching accounts, or stops a
    /// hanging request on first run (returns to the sign-in button).
    pub fn login_cancel(&mut self) {
        let Some(st) = self.login.as_mut() else { return; };
        if st.switching {
            self.close_login();
            return;
        }
        if st.is_busy() {
            st.phase = login::LoginPhase::Idle;
            self.cancel_login_worker();
            self.login_gen = self.login_gen.wrapping_add(1);
        }
    }

    /// «Войти через Яндекс» / «Попробовать снова».
    pub fn login_action(&mut self) {
        let Some(st) = self.login.as_mut() else { return; };
        if st.is_busy() {
            return;
        }
        st.begin_request();
        self.cancel_login_worker();
        self.login_gen = self.login_gen.wrapping_add(1);
        let gen = self.login_gen;
        let cancel = Arc::new(AtomicBool::new(false));
        self.login_cancel = Some(cancel.clone());
        login::spawn_login(gen, cancel);
    }

    /// «Открыть страницу»: opens the verification URL in the default browser
    /// (falls back to copying the link).
    pub fn login_open_url(&mut self) {
        let url = match self.login.as_ref().and_then(|l| l.waiting(Instant::now())).map(|(c, _)| c.verification_url.clone()) {
            Some(u) => u,
            None => return,
        };
        let ok = unsafe {
            let op = wide("open");
            let file = wide(&url);
            let r = ShellExecuteW(ptr::null_mut(), op.as_ptr(), file.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL);
            r as isize > 32
        };
        if !ok {
            self.copy_to_clipboard(&url);
            if let Some(st) = self.login.as_mut() {
                st.link_copied_until = Some(Instant::now() + Duration::from_millis(2500));
            }
        }
    }

    /// «Скопировать код».
    pub fn login_copy(&mut self) {
        let code = match self.login.as_ref().and_then(|l| l.waiting(Instant::now())).map(|(c, _)| c.user_code.clone()) {
            Some(c) => c,
            None => return,
        };
        self.copy_to_clipboard(&code);
        if let Some(st) = self.login.as_mut() {
            st.copied_until = Some(Instant::now() + Duration::from_millis(2500));
        }
    }

    /// Drops every piece of profile data of the previous account before a
    /// different account is signed in (history and settings are kept).
    fn clear_account_data(&mut self) {
        self.cancel_import();
        self.import_ui = crate::importer::ImportUi::default();
        self.stop_playback();
        self.listen_track = None;
        self.listen_last_tick = None;
        self.listen_session_ms = 0;
        self.play_gen = self.play_gen.wrapping_add(1);
        self.radio = None;
        self.queue = None;
        self.queue_ctx = None;
        self.playing_item = None;
        self.position_ms = 0;
        self.length_ms = 0;
        self.position_at = None;
        self.queue_open = false;
        self.queue_t = 0.0;
        self.queue_scroll = 0;
        self.prefetch_inflight.clear();
        self.wave = WaveState::new(Vec::new());
        self.wave_mode = WaveMode::Idle;
        self.wave_extend_advance = false;
        self.wave_session = None;
        self.wave_queue.clear();
        self.wave_stage = 0;
        self.vibe_stage = 0;
        self.wave_wait = None;
        self.playlists.clear();
        self.liked_order.clear();
        self.liked.clear();
        self.liked_tracks.clear();
        self.liked_loaded = false;
        self.rows_gen = self.rows_gen.wrapping_add(1);
        self.rows.clear();
        self.rows_source = None;
        self.loading = false;
        self.status_text.clear();
        self.home_landing = None;
        self.home_feed = None;
        self.home_error = None;
        self.home_loading = false;
        self.home_feed_loading = false;
        self.shelf_off.clear();
        self.search_gen = self.search_gen.wrapping_add(1);
        self.search_results = None;
        self.search_error = None;
        self.search_loading = false;
        self.col_albums = None;
        self.col_artists = None;
        self.col_playlists = None;
        self.col_error = None;
        self.col_loading = false;
        self.col_loading_tab = None;
        self.album_gen = self.album_gen.wrapping_add(1);
        self.album_data = None;
        self.album_error = None;
        self.album_loading = false;
        self.album_req_id = None;
        self.artist_gen = self.artist_gen.wrapping_add(1);
        self.artist_data = None;
        self.artist_error = None;
        self.artist_loading = false;
        self.artist_req_id = None;
        self.lyrics_gen = self.lyrics_gen.wrapping_add(1);
        self.lyrics_track = None;
        self.lyrics_text = None;
        self.lyrics_error = None;
        self.lyrics_loading = false;
        self.year_year = None;
        self.cache_msg = None;
        self.postcard_msg = None;
        self.vibe_status = None;
        self.vibe_prompt = None;
        self.vibe_title.clear();
        self.vibe_stations.clear();
        self.vibe_mood = None;
        self.vibe_session = None;
        self.vibe_queue.clear();
        self.vibe_note = None;
        self.vibe_station_idx = 0;
        self.wave_shake_artist = None;
        self.vibe_planning = false;
        self.vibe_pending_prompt.clear();
        self.vibe_plan_gen = self.vibe_plan_gen.wrapping_add(1);
        self.vibe_state = WaveState::new(Vec::new());
        self.vibe_mode = WaveMode::Idle;
        self.close_vibe_panel();
        self.snapshot.playlists.clear();
        self.snapshot.liked_count = 0;
        self.snapshot.account = None;
        self.snapshot.last_view = store::LastView::Home;
    }

    /// Перенос лайков и публичных плейлистов из библиотеки другого аккаунта
    /// в текущий. Запускается из карточки «Перенос музыки» (Настройки).
    fn start_import(&mut self) {
        if self.import_ui.busy {
            return;
        }
        if crate::is_spotify_profile() {
            self.import_ui.error = Some("Перенос работает в профиле Яндекс Музыки.".to_string());
            self.import_ui.summary = None;
            return;
        }
        if self.token.is_empty() || self.uid.is_empty() {
            self.import_ui.error = Some("Сначала войдите в аккаунт — музыка перенесётся в него.".to_string());
            self.import_ui.summary = None;
            return;
        }
        let link = self.import_field.text.trim().to_string();
        if link.is_empty() {
            self.import_ui.error = Some("Вставьте ссылку на библиотеку или плейлист.".to_string());
            self.import_ui.summary = None;
            return;
        }
        let source = match crate::importer::parse_library_link(&link) {
            Ok(s) => s,
            Err(e) => {
                self.import_ui.error = Some(e);
                self.import_ui.summary = None;
                return;
            }
        };
        self.cancel_import();
        self.import_ui.busy = true;
        self.import_ui.progress = "Начинаю перенос…".to_string();
        self.import_ui.summary = None;
        self.import_ui.error = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.import_cancel = Some(cancel.clone());
        crate::importer::spawn_import(
            self.import_gen,
            self.token.clone(),
            self.uid.clone(),
            source,
            cancel,
        );
        self.blur_text_field();
    }

    fn cancel_import(&mut self) {
        if let Some(c) = self.import_cancel.take() {
            c.store(true, Ordering::SeqCst);
        }
        self.import_ui.busy = false;
        self.import_gen = self.import_gen.wrapping_add(1);
    }

    fn handle_import_event(&mut self, ev: crate::importer::ImportEvent) {
        match ev {
            crate::importer::ImportEvent::Progress { gen, text } => {
                if gen == self.import_gen {
                    self.import_ui.progress = text;
                }
            }
            crate::importer::ImportEvent::Done { gen, result } => {
                if gen != self.import_gen {
                    return;
                }
                self.import_cancel = None;
                self.import_ui.busy = false;
                match result {
                    Ok(summary) => {
                        self.import_ui.error = None;
                        let changed = summary.liked_added > 0
                            || summary.playlists.iter().any(|p| p.added > 0);
                        self.import_ui.summary = Some(summary);
                        if changed {
                            let uid = self.uid.clone();
                            self.reload_liked();
                            self.tx_net.submit(net::NetCmd::RefreshPlaylists { uid });
                        }
                    }
                    Err(e) => {
                        self.import_ui.summary = None;
                        self.import_ui.error = Some(e);
                    }
                }
            }
        }
    }

    fn finish_login(&mut self, ok: login::LoginSuccess) {
        self.login_cancel = None;
        if let Err(e) = crate::save_token(&ok.token) {
            if let Some(st) = self.login.as_mut() {
                st.fail(format!("Не удалось сохранить токен: {e}"));
            }
            return;
        }
        let old_uid = self.uid.clone();
        let same = !old_uid.is_empty() && old_uid == ok.uid;
        if !old_uid.is_empty() && !same {
            self.clear_account_data();
        }
        let uid = ok.uid;
        self.token = ok.token;
        self.uid = uid.clone();
        self.account = Some(store::Account { uid: uid.clone(), login: ok.login });
        self.snapshot.account = self.account.clone();
        let token = self.token.clone();
        let old_tx = std::mem::replace(
            &mut self.tx_net,
            net::start_epoch(
                token,
                Arc::new(|(epoch, ev): (u64, net::NetEvent)| post_event(UiEvent::Net { epoch, ev })),
            ),
        );
        // У нового пула своя уникальная эпоха: запоздавшие ответы старого
        // пула (со старым аккаунтом) не пройдут проверку epoch в handle_event.
        self.profile_epoch = self.tx_net.epoch();
        self.likes_sync_inflight = false;
        self.likes_sync_last_ms = 0;
        self.likes_sync_retry_at_ms = 0;
        self.likes_toggle_pending = 0;
        self.likes_toggled_at = None;
        let _ = std::thread::Builder::new().name("ym-net-old".into()).spawn(move || drop(old_tx));
        self.cancel_login_worker();
        self.login = None;
        self.login_gen = self.login_gen.wrapping_add(1);
        self.clear_hover();
        self.pressed = None;
        self.refresh_native_edits();
        self.nav = Nav::new(View::Home);
        self.view = View::Home;
        self.sync_view();
        self.initial_net();
    }

    /// Handles a click on `hit` (mouse released over the zone that was pressed).
    pub fn on_hit(&mut self, hit: widgets::Hit, x: i32, _y: i32) {
        use widgets::Hit as H;
        match hit {
            H::SidebarHome => self.go(View::Home),
            H::SidebarSearch => self.go(View::Search),
            H::SidebarCollection => {
                self.collection_tab = 0;
                self.col_error = None;
                self.go(View::Collection);
                self.ensure_collection();
            }
            H::SidebarLiked => {
                self.set_collection_tab(1);
            }
            H::SidebarWave | H::HeroWave => self.go(View::Wave),
            H::SidebarPlaylist(idx) => {
                if let Some(p) = self.settings.pinned_playlists.get(idx) {
                    let (uid, kind) = (p.uid.clone(), p.kind);
                    self.open_playlist(uid, kind);
                }
            }
            H::SidebarMix(idx) => {
                if let Some(id) = self.settings.pinned_mixes.get(idx).cloned() {
                    if self.mixes.iter().any(|m| m.id == id) {
                        self.open_mix(id);
                    }
                }
            }
            H::SidebarRadio(idx) => {
                if let Some(id) = self.settings.pinned_radios.get(idx).cloned() {
                    if self.saved_radios.iter().any(|r| r.seed.id == id) {
                        self.open_radio(&id, false);
                    }
                }
            }
            H::SidebarSpPlaylist(idx) => {
                if let Some(id) = self.settings.pinned_spotify.get(idx).cloned() {
                    if let Some(pi) = self.sp.playlists.iter().position(|p| p.id == id) {
                        self.open_sp_playlist(pi);
                    }
                }
            }
            H::ProfileSwitch(to) => {
                let hwnd = HWND_MAIN.load(Ordering::SeqCst) as HWND;
                let name = if to == 1 { crate::PROFILE_SPOTIFY } else { crate::PROFILE_YANDEX };
                self.switch_profile(hwnd, name);
            }
            H::SidebarSettings | H::Gear => self.go(View::Settings),
            H::SidebarToggle => {
                self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
                self.settings_dirty = Some(Instant::now());
                self.settings_flush();
                self.clear_hover();
            }
            H::SidebarZone => {}
            H::CollectionLiked => {
                if self.view != View::Collection {
                    self.go(View::Collection);
                }
                self.set_collection_tab(1);
                self.nav.set_scroll(0);
            }
            H::HeroLiked => {
                self.go(View::Collection);
                if !self.rows.is_empty() {
                    self.play_rows(0, false);
                }
            }
            H::Back => {
                if self.nav.back() {
                    self.sync_view();
                }
            }
            H::Forward => {
                if self.nav.forward() {
                    self.sync_view();
                }
            }
            H::SearchFocus => {
                self.focus_text_field(TextFocus::Search);
                self.search_field.caret = self.search_field.text.len();
                self.search_field.anchor = None;
            }
            H::PlayPause => self.toggle_play_pause(),
            H::Prev => self.prev_track(),
            H::Next => self.next_manual(),
            H::Shuffle => self.toggle_shuffle(),
            H::Repeat => self.cycle_repeat(),
            H::TrackRow { index } => {
                if self.playing_item == Some(index) && self.want_playing {
                    self.toggle_play_pause();
                } else {
                    self.play_rows(index, false);
                }
            }
            H::TrackCover { index } => {
                let src = self.hit_rect(&hit).unwrap_or(Rect::new(0, 0, 0, 0));
                if self.playing_item != Some(index) || !self.want_playing {
                    self.play_rows(index, false);
                }
                self.open_vinyl(src);
            }
            H::TrackLike { index } => {
                if let Some(t) = self.rows.get(index).cloned() {
                    self.toggle_like(&t);
                }
            }
            H::VinylOpen => {
                let l = self.current_layout();
                self.open_vinyl(l.player_cover);
            }
            H::VinylClose => self.close_vinyl(),
            H::VinylArm => {}
            H::VinylArmZone => {}
            H::VinylArmPrev => self.cycle_tonearm_skin(-1),
            H::VinylArmNext => self.cycle_tonearm_skin(1),
            H::VinylSkinsZone => {}
            H::VinylSkinsBtn => self.open_tonearm_catalog(),
            H::CatalogBackdrop => self.close_tonearm_catalog(),
            H::CatalogPanel => {}
            H::CatalogClose => self.close_tonearm_catalog(),
            H::CatalogCard(i) => self.pick_tonearm_skin(i as usize),
            H::TonearmCard(i) => self.pick_tonearm_skin(i as usize),
            H::MiniToggle => self.toggle_mini(),
            H::MiniSizeSlider => self.set_mini_size_from_x(x),
            H::VizStyle { place, style } => self.set_viz_style(place as usize, style as usize),
            H::VizStrength(_) => {}
            H::VizDelaySlider => {}
            H::SoundTab(i) => {
                let tab = sound_page::SoundTab::from_u8(i);
                if self.sound_tab != tab {
                    self.sound_tab = tab;
                }
            }
            H::SoundToggle(id) => self.toggle_sound(id),
            H::SoundSlider(_) => {}
            H::SoundChoice(group, idx) => self.apply_sound_choice(group, idx),
            H::SoundPreset(i) => self.apply_sound_preset(i),
            H::SoundReset => self.reset_sound(),
            H::PlayerArtist(id) => self.open_artist(id.to_string()),
            H::PlayAll => {
                if !self.rows.is_empty() {
                    self.play_rows(0, false);
                }
            }
            H::ShuffleAll => {
                if !self.rows.is_empty() {
                    self.play_rows(0, true);
                }
            }
            H::SeekBar => {
                let l = self.current_layout();
                let sk = l.player_seek;
                if sk.w > 0 && self.length_ms > 0 {
                    let frac = ((x - sk.x) as f64 / sk.w as f64).clamp(0.0, 1.0);
                    let ms = (frac * self.length_ms as f64).round() as u64;
                    self.seek_to(ms);
                }
            }
            H::VolumeBar => {
                let l = self.current_layout();
                let vh = l.player_vol;
                if vh.w > 0 {
                    let frac = ((x - vh.x) as f64 / vh.w as f64).clamp(0.0, 1.0);
                    self.set_volume((frac * 100.0).round() as u16);
                }
            }
            H::WaveRefresh => {
                let is_vibe = self.vibe_prompt.is_some()
                    || self.queue.as_ref().map(|q| matches!(q.source, Source::Vibe(_))).unwrap_or(false);
                if is_vibe {
                    self.restart_vibe();
                } else if let Some(tw) = self.track_wave.clone() {
                    self.start_track_wave(&tw.track_id, &tw.title, &tw.artist, &tw.artist_id, false);
                } else {
                    self.start_wave(false);
                }
            }
            H::WaveShake => self.shake_active_wave(),
            H::WavePersonal => self.start_wave(false),
            H::VibeCreate => {
                self.go(View::Wave);
                self.open_vibe_panel(None);
            }
            H::VibeEdit => {
                let prefill = self
                    .vibe_prompt
                    .clone()
                    .unwrap_or_else(|| self.vibe_input.clone());
                self.open_vibe_panel(Some(&prefill));
            }
            H::VibeToggle => self.toggle_vibe_panel(),
            H::VibeSubmit => {
                let text = self.vibe_text();
                self.submit_vibe_prompt(&text);
            }
            H::VibeTab(i) => {
                if i < widgets::VIBE_TABS.len() && self.vibe_tab != i {
                    self.vibe_tab = i;
                    self.vibe_scroll = 0;
                }
            }
            H::VibePreset(i) => {
                if let Some(p) = widgets::VIBE_PRESETS
                    .get(self.vibe_tab.min(widgets::VIBE_TABS.len() - 1))
                    .and_then(|sets| sets.get(i))
                {
                    let prompt = p.prompt.to_string();
                    self.submit_vibe_prompt(&prompt);
                }
            }
            H::VibeArrow(dir) => self.vibe_scroll_by(dir),
            H::VibeOpenSettings => self.go(View::Settings),
            H::Like => self.toggle_like_current(),
            H::Dislike => self.dislike_current(),
            H::QueueBtn => self.toggle_queue(),
            H::LyricsBtn => {
                if let Some(t) = self.current_track() {
                    self.request_lyrics(t);
                } else if self.view != View::Lyrics {
                    self.go(View::Lyrics);
                }
            }
            H::PagerArrow(_) => {}
            H::MixCard(idx) => {
                if let Some(id) = self.mixes.get(idx).map(|m| m.id.clone()) {
                    self.open_mix(id);
                }
            }
            H::MixPlay(idx) => {
                if let Some(m) = self.mixes.get(idx).cloned() {
                    if !m.tracks.is_empty() {
                        let v = View::Mix(m.id.clone());
                        self.play_list(m.tracks, 0, false, Source::Mix(m.id), v);
                    }
                }
            }
            H::MixArrow(dir) => self.scroll_mixes(dir),
            H::MixesRefresh => self.maybe_refresh_mixes(true),
            H::RadioRow(idx) => {
                if let Some(id) = self.saved_radios.get(idx).map(|r| r.seed.id.clone()) {
                    self.open_radio(&id, false);
                }
            }
            H::Card { shelf, item } | H::CardPlay { shelf, item } => self.activate_shelf_card(shelf, item),
            H::ShelfArrow { shelf, dir } => self.shift_shelf(shelf, dir),
            H::SearchTab(i) => self.search_tab = i.min(4),
            H::SearchHistory(i) => {
                if let Some(q) = self.search_history.get(i).cloned() {
                    self.submit_search(&q);
                }
            }
            H::SearchShowAll(i) => self.search_tab = i.min(4),
            H::CollectionTab(i) => self.set_collection_tab(i),
            H::GridCard { section, index } => self.activate_grid_card(section, index),
            H::HeroPlay(0) => self.start_wave(true),
            H::HeroPlay(_) => {
                self.go(View::Collection);
                if !self.rows.is_empty() {
                    self.play_rows(0, false);
                }
            }
            H::AlbumPlay | H::ArtistPlay => {
                if !self.rows.is_empty() {
                    self.play_rows(0, false);
                }
            }
            H::AlbumShuffle | H::ArtistShuffle => {
                if !self.rows.is_empty() {
                    self.play_rows(0, true);
                }
            }
            H::ArtistLink(id) => self.open_artist(id.to_string()),
            H::QueuePanel => {}
            H::QueueClose => self.toggle_queue(),
            H::QueueRow { index } => {
                if let Some(q) = self.queue.as_mut() {
                    if q.jump_to(index) {
                        self.start_at(index);
                    }
                }
            }
            H::SettingsClearCache => self.settings_clear_cache(),
            H::SettingsLimit(mb) => self.settings_set_limit(mb as u64),
            H::SettingsTrayToggle => self.settings_toggle_tray(),
            H::SettingsDiscordToggle => self.settings_toggle_discord(),
            H::SettingsMiniAutoToggle => self.settings_toggle_mini_auto(),
            H::SettingsSnowToggle => self.toggle_snow(),
            H::SettingsAiToggle => self.settings_toggle_ai(),
            H::SettingsYearReview => self.open_year_review(),
            H::YearShare => self.make_postcard(),
            H::SettingsLogin => self.open_login(),
            H::ImportStart => self.start_import(),
            H::UpdateCheck => self.update_check_manual(),
            H::SettingsUpdateToggle => self.update_toggle_auto(),
            H::UpdateInstall => self.update_start_download(),
            H::UpdateLater => self.update_later(),
            H::UpdateSkip => self.update_skip(),
            H::UpdateOpenPage => self.update_open_page(),
            H::UpdateRetry => self.update_start_download(),
            H::UpdateRestart => self.update_restart_now(),
            H::UpdateNextLaunch => self.update_restart_next(),
            H::LoginAction => self.login_action(),
            H::LoginCancel => self.login_cancel(),
            H::LoginOpenUrl => self.login_open_url(),
            H::LoginCopy => self.login_copy(),
            H::SpClientField => {
                self.focus_text_field(TextFocus::SpotifyClient);
                self.spotify_client_field.caret = self.spotify_client_field.text.len();
                self.spotify_client_field.anchor = None;
            }
            H::SpLogin => self.sp_login(),
            H::SpImport => self.sp_import(),
            H::SpLikedPlay => self.play_sp_liked(false),
            H::SpLikedShuffle => self.play_sp_liked(true),
            H::SpPlaylistCard(idx) => self.open_sp_playlist(idx),
            H::SpArtist(idx) => self.open_sp_artist(idx),
            H::SpRecentPlay(idx) => {
                if let Some(sp) = self.sp.recent.get(idx).cloned() {
                    if let Some(t) = crate::spotify::resolve_track(&self.sp, &sp) {
                        self.play_list(vec![t], 0, false, Source::Spotify, View::Home);
                    }
                }
            }
            H::SpViewPlay => self.play_sp_view(0, false),
            H::SpViewShuffle => self.play_sp_view(0, true),
            H::SpViewTrack(idx) => self.play_sp_view(idx, false),
            H::ScrollbarThumb => {}
        }
    }

    /// Screen-space rectangle of a registered hit zone (first matching hit,
    /// topmost added last).
    fn hit_rect(&self, hit: &widgets::Hit) -> Option<Rect> {
        self.hits.0.iter().rev().find(|h| &h.hit == hit).map(|h| h.rect)
    }

    /// Opens the spinning vinyl overlay growing out of `src` (the clicked art).
    pub fn open_vinyl(&mut self, src: Rect) {
        if !self.vinyl_open {
            self.vinyl_t = 0.0;
            self.vinyl_angle = 0.0;
            self.vinyl_arm = 0.0;
            self.vinyl_progress = 0.0;
            self.vinyl_src = src;
        }
        self.vinyl_open = true;
        self.vinyl_arm_ui = false;
        self.vinyl_arm_ui_since = None;
        self.tonearm_catalog_open = false;
        self.tonearm_catalog_t = 0.0;
        self.vinyl_skins_ui = false;
        self.vinyl_skins_ui_since = None;
        self.blur_text_field();
    }

    pub fn close_vinyl(&mut self) {
        self.vinyl_open = false;
        self.vinyl_drag = None;
        self.vinyl_arm_ui = false;
        self.vinyl_arm_ui_since = None;
        self.tonearm_catalog_open = false;
        self.tonearm_catalog_t = 0.0;
        self.vinyl_skins_ui = false;
        self.vinyl_skins_ui_since = None;
    }

    pub fn open_tonearm_catalog(&mut self) {
        if self.vinyl_open && !self.tonearm_catalog_open {
            self.tonearm_catalog_open = true;
            self.tonearm_catalog_t = 0.0;
            self.vinyl_arm_ui = false;
            self.vinyl_arm_ui_since = None;
            self.vinyl_skins_ui = false;
            self.vinyl_skins_ui_since = None;
        }
    }

    pub fn close_tonearm_catalog(&mut self) {
        self.tonearm_catalog_open = false;
    }

    /// Открыт ли скин с индексом `idx` из `draw::TONEARM_SKINS` в данный момент.
    pub fn skin_unlocked(&self, idx: usize) -> bool {
        let Some(skin) = draw::TONEARM_SKINS.get(idx) else {
            return false;
        };
        crate::rewards::is_skin_unlocked(skin.id, &self.rewards, &self.rewards_progress())
    }

    /// Индекс скина для отрисовки на проигрывателе: сохранённый, если он сейчас открыт, иначе `chrome` (0).
    pub fn display_tonearm_index(&self) -> usize {
        let raw = draw::tonearm_skin_index(&self.settings.tonearm_skin);
        if self.skin_unlocked(raw) {
            raw
        } else {
            0
        }
    }

    pub fn rewards_progress(&self) -> crate::rewards::RewardProgress {
        let total_ms: u64 = self.listen.years.values().map(|y| y.total_ms).sum();
        let now = listen::now_stamp();
        crate::rewards::progress(&self.rewards, total_ms, &now)
    }

    /// Отмечает в `unlocked_ever` все открытые сейчас скины; сохраняет `rewards.json`, если что-то новое.
    pub fn rewards_evaluate(&mut self) {
        // Сакура: если в истории уже есть прослушивания в окне цветения (Токио, 20.03–10.04),
        // награда остаётся навсегда. Часы/ночь/жанры считаются по мере поступления.
        if !self.rewards.sakura_ever {
            let mut ever = false;
            'years: for ys in self.listen.years.values() {
                if ys.total_ms == 0 {
                    continue;
                }
                for date in ys.days.keys() {
                    if let Some((m, d)) = crate::rewards::month_day_from_date(date) {
                        if crate::rewards::sakura_active_month_day(m, d) {
                            ever = true;
                            break 'years;
                        }
                    }
                }
            }
            if ever {
                self.rewards.sakura_ever = true;
                self.rewards_save();
            }
        }
        let rp = self.rewards_progress();
        let mut changed = false;
        for skin in draw::TONEARM_SKINS.iter() {
            if crate::rewards::is_skin_unlocked(skin.id, &self.rewards, &rp)
                && self.rewards.unlocked_ever.insert(skin.id.to_string())
            {
                changed = true;
            }
        }
        if changed {
            self.rewards_save();
        }
    }

    fn rewards_save(&mut self) {
        if let Err(e) = crate::rewards::save_to(&self.rewards_path, &self.rewards) {
            append_log(&self.log_path, &format!("save rewards failed: {e}"));
        }
    }

    /// Выбор тонарма кликом по карточке в настройках.
    pub fn pick_tonearm_skin(&mut self, idx: usize) {
        let Some(skin) = draw::TONEARM_SKINS.get(idx) else {
            return;
        };
        if !self.skin_unlocked(idx) {
            let rp = self.rewards_progress();
            self.status_text = crate::rewards::locked_message(skin.id, skin.title, &rp);
            return;
        }
        if self.settings.tonearm_skin != skin.id {
            self.settings.tonearm_skin = skin.id.to_string();
            if let Err(e) = store::save_settings(&self.settings) {
                append_log(&self.log_path, &format!("save settings failed: {e}"));
            }
            self.settings_dirty = None;
        }
    }

    /// Переключение стрелками в оверлее: только по открытым скинам, по кругу.
    pub fn cycle_tonearm_skin(&mut self, step: i32) {
        let n = draw::TONEARM_SKINS.len() as i32;
        if n == 0 {
            return;
        }
        let cur = self.display_tonearm_index() as i32;
        for k in 1..=n {
            let next = (cur + step * k).rem_euclid(n);
            if self.skin_unlocked(next as usize) {
                let id = draw::TONEARM_SKINS[next as usize].id;
                if self.settings.tonearm_skin != id {
                    self.settings.tonearm_skin = id.to_string();
                    if let Err(e) = store::save_settings(&self.settings) {
                        append_log(&self.log_path, &format!("save settings failed: {e}"));
                    }
                    self.settings_dirty = None;
                }
                break;
            }
        }
    }

    /// Учёт прослушанного: ночные часы, сакура, жанры для «Карбона».
    fn rewards_note_play(&mut self, track: &api::Track, st: &listen::Stamp, dt_ms: u64) {
        let mut changed = crate::rewards::add_night_ms(&mut self.rewards, st.hour, dt_ms);
        if !self.rewards.sakura_ever && crate::rewards::sakura_window_tokyo(st.ts) {
            self.rewards.sakura_ever = true;
            changed = true;
        }
        // Жанры нужны, только пока «Карбон» не открыт.
        if !(self.rewards.rock_heard || self.rewards.phonk_heard) {
            let aid = track.artist_id.clone();
            if !aid.is_empty() {
                if let Some(gs) = self.rewards.genre_cache.get(&aid).cloned() {
                    if crate::rewards::note_genres(&mut self.rewards, &gs) {
                        changed = true;
                    }
                } else if !self.reward_genres_inflight.contains(&aid) {
                    // 1) Кэш жанров из «Моих миксов» (файл `artist_cache.json`) — без сети.
                    let cached = crate::mixes::load_artist_cache_from(&crate::mixes::artist_cache_file())
                        .artists
                        .get(&aid)
                        .map(|a| a.genres.clone())
                        .filter(|g| !g.is_empty());
                    if let Some(gs) = cached {
                        if crate::rewards::note_genres(&mut self.rewards, &gs) {
                            changed = true;
                        }
                        self.rewards.genre_cache.insert(aid, gs);
                    } else if !self.token.trim().is_empty() {
                        // 2) Спросить API в фоне (не более одного запроса на исполнителя).
                        self.reward_genres_inflight.insert(aid.clone());
                        let token = self.token.clone();
                        std::thread::spawn(move || {
                            let genres = crate::api::artist_page(&token, &aid)
                                .ok()
                                .map(|p| p.artist.genres);
                            post_event(UiEvent::RewardGenres { artist_id: aid, genres });
                        });
                    }
                }
            }
        }
        if changed {
            self.rewards_evaluate();
            self.rewards_save();
        }
    }

    fn on_reward_genres(&mut self, artist_id: String, genres: Option<Vec<String>>) {
        self.reward_genres_inflight.remove(&artist_id);
        let gs = genres.unwrap_or_default();
        let changed = crate::rewards::note_genres(&mut self.rewards, &gs);
        self.rewards.genre_cache.insert(artist_id, gs);
        if changed {
            self.rewards_evaluate();
        }
        self.rewards_save();
    }

    /// Shows the compact always-on-top mini player. `auto` marks windows shown
    /// automatically while the main window is minimized/hidden, so restoring
    /// the main window hides them again.
    pub fn show_mini(&mut self, auto: bool) {
        self.mini_auto = auto;
        self.mini_open = true;
        self.mini_preview = false;
        self.mini_was_open = false;
        unsafe {
            if self.mini_hwnd.is_null() {
                self.mini_hwnd = create_mini_window(self.dpi, self.settings.mini_size);
            }
            let hwnd = self.mini_hwnd;
            if !hwnd.is_null() {
                set_mini_transparent(hwnd, false);
                // SW_SHOWNOACTIVATE = 4, keeps focus in the main window.
                ShowWindow(hwnd, 4);
                SetWindowPos(
                    hwnd,
                    -1isize as HWND,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                views::present_mini(self, hwnd);
            }
        }
        let main = HWND_MAIN.load(Ordering::SeqCst) as HWND;
        if !main.is_null() {
            self.update_background_state(main);
            if !self.background {
                unsafe {
                    InvalidateRect(main, ptr::null(), 0);
                }
            }
        }
    }

    /// Hides the mini player window (keeps its position for the next show).
    pub fn hide_mini(&mut self) {
        self.mini_open = false;
        self.mini_auto = false;
        self.mini_hover = None;
        self.mini_preview = false;
        self.mini_was_open = false;
        self.mini_size_drag = false;
        self.viz_delay_drag = false;
        unsafe {
            if !self.mini_hwnd.is_null() {
                set_mini_transparent(self.mini_hwnd, false);
                ShowWindow(self.mini_hwnd, SW_HIDE);
            }
        }
        let main = HWND_MAIN.load(Ordering::SeqCst) as HWND;
        if !main.is_null() {
            self.update_background_state(main);
            if !self.background {
                unsafe {
                    InvalidateRect(main, ptr::null(), 0);
                }
            }
        }
    }

    /// Меняет размер обложки мини-плеера: сразу двигает/перерисовывает окно
    /// (если оно открыто или показано превью) и перерисовывает настройки.
    pub fn set_mini_size(&mut self, px: u16) {
        let v = px.clamp(widgets::MINI_SIZE_MIN, widgets::MINI_SIZE_MAX);
        if self.settings.mini_size == v {
            return;
        }
        self.settings.mini_size = v;
        if self.mini_open && !self.mini_hwnd.is_null() {
            let l = widgets::mini_layout(self.dpi, v);
            let (x, y) = mini_default_pos(self.dpi, l.w, l.h);
            let hwnd = self.mini_hwnd;
            unsafe {
                SetWindowPos(
                    hwnd,
                    -1isize as HWND,
                    x.max(0),
                    y.max(0),
                    l.w,
                    l.h,
                    SWP_NOACTIVATE,
                );
            }
            views::present_mini(self, hwnd);
        }
        let main = HWND_MAIN.load(Ordering::SeqCst) as HWND;
        if !main.is_null() {
            self.update_background_state(main);
            if !self.background {
                unsafe {
                    InvalidateRect(main, ptr::null(), 0);
                }
            }
        }
    }

    /// Переводит клиентский x ползунка размера в mini_size.
    pub fn set_mini_size_from_x(&mut self, x: i32) {
        let l = self.current_layout();
        let tr = widgets::settings_layout(l.content, self.dpi, 0).mini_track;
        let px = widgets::mini_size_from_track_x(tr, x);
        self.set_mini_size(px);
    }

    /// Настройки визуализатора для места 0=мини, 1=проигрыватель, 2=строка.
    pub fn viz_setting(&self, place: usize) -> &store::VizSetting {
        match place {
            0 => &self.settings.viz_mini,
            1 => &self.settings.viz_player,
            _ => &self.settings.viz_bar,
        }
    }

    fn viz_setting_mut(&mut self, place: usize) -> &mut store::VizSetting {
        match place {
            0 => &mut self.settings.viz_mini,
            1 => &mut self.settings.viz_player,
            _ => &mut self.settings.viz_bar,
        }
    }

    /// Выбирает стиль визуализатора для места и сохраняет настройки.
    pub fn set_viz_style(&mut self, place: usize, style_idx: usize) {
        let p = viz::VizPlace::from_index(place);
        let Some(def) = p.styles().get(style_idx).copied() else {
            return;
        };
        if self.viz_setting(place).style != def.id {
            self.viz_setting_mut(place).style = def.id.to_string();
            if let Err(e) = store::save_settings(&self.settings) {
                append_log(&self.log_path, &format!("save settings failed: {e}"));
            }
            if crate::rewards::note_viz_style(&mut self.rewards, place, def.id) {
                self.rewards_evaluate();
                self.rewards_save();
            }
        }
    }

    /// Ставит силу визуализатора −100..+100 (шаг 5), без записи на диск.
    pub fn set_viz_strength(&mut self, place: usize, level: i16) {
        let v = level.clamp(viz::STRENGTH_MIN, viz::STRENGTH_MAX);
        if self.viz_setting(place).strength != v {
            self.viz_setting_mut(place).strength = v;
        }
    }

    /// Клиентский x ползунка «Сила» → strength для тянущегося места.
    pub fn set_viz_strength_from_x(&mut self, x: i32) {
        let Some(place) = self.viz_strength_drag else {
            return;
        };
        let l = self.current_layout();
        let tr = widgets::settings_layout(l.content, self.dpi, self.scroll_px()).viz_tracks[place.min(2)];
        let level = widgets::viz_strength_from_track_x(tr, x);
        self.set_viz_strength(place, level);
    }

    /// Устанавливает задержку визуализатора (мс), зажимая в допустимый диапазон.
    pub fn set_viz_delay(&mut self, ms: u16) {
        let max = crate::audio_eq::DELAY_MAX_MS;
        let v = ms.min(max);
        if self.settings.viz_delay_ms != v {
            self.settings.viz_delay_ms = v;
            crate::audio_eq::set_delay_ms(v as u32);
        }
    }

    /// Пересчитывает задержку по x ползунка «Задержка визуализатора».
    pub fn set_viz_delay_from_x(&mut self, x: i32) {
        if !self.viz_delay_drag {
            return;
        }
        let l = self.current_layout();
        let tr = widgets::settings_layout(l.content, self.dpi, self.scroll_px()).viz_delay_track;
        let ms = widgets::viz_delay_from_track_x(tr, x);
        self.set_viz_delay(ms);
    }

    /// Сохраняет звуковые настройки в settings, отправляет их в аудио-поток
    /// и при `save_now` сразу пишет на диск (иначе — отложенное сохранение).
    pub fn sound_changed(&mut self, save_now: bool) {
        self.settings.fx = self.fx.clone();
        let _ = self.tx_audio.send(AudioCmd::SetFx(self.fx.clone()));
        if save_now {
            if let Err(e) = store::save_settings(&self.settings) {
                append_log(&self.log_path, &format!("save settings failed: {e}"));
            }
            self.settings_dirty = None;
        } else {
            self.settings_dirty = Some(Instant::now());
        }
    }

    /// Тумблер параметра звука; любой параметр кроме мастер-выключателя
    /// переводит пресет в «Пользовательский».
    pub fn toggle_sound(&mut self, id: u16) {
        if sound_page::fx_toggle(&mut self.fx, id).is_some() {
            if id != 200 {
                self.fx.preset = "user".to_string();
            }
            self.sound_changed(true);
        }
    }

    /// Выбор готового пресета звука по индексу в `audio_fx::PRESETS`.
    pub fn apply_sound_preset(&mut self, idx: u8) {
        if let Some((id, _)) = crate::audio_fx::PRESETS.get(idx as usize) {
            self.fx.apply_preset(id);
            self.sound_changed(true);
        }
    }

    /// Выбор пилюли-варианта (режим Bass Boost, crossfeed, реверб, окружение).
    pub fn apply_sound_choice(&mut self, group: u8, idx: u8) {
        if sound_page::apply_choice(&mut self.fx, group, idx as usize) {
            self.fx.preset = "user".to_string();
            self.sound_changed(true);
        }
    }

    /// Сброс звуковых настроек на плоский пресет по умолчанию.
    pub fn reset_sound(&mut self) {
        self.fx = crate::audio_fx::FxSettings::default();
        self.sound_changed(true);
    }

    /// Устанавливает значение ползунка звука по клиентской координате x.
    pub fn set_sound_from_x(&mut self, id: u16, track: Rect, x: i32) {
        let Some(meta) = sound_page::param_meta(id) else {
            return;
        };
        let v = sound_page::slider_value(track, x, &meta);
        if (sound_page::fx_get(&self.fx, id) - v).abs() < 1e-4 {
            return;
        }
        if !sound_page::fx_set(&mut self.fx, id, v) {
            return;
        }
        self.fx.preset = "user".to_string();
        self.sound_changed(false);
    }

    /// Показывает мини-плеер как превью размера (клики проходят сквозь окно,
    /// если оно не было открыто пользователем).
    pub fn show_mini_preview(&mut self) {
        if self.mini_preview {
            return;
        }
        self.mini_was_open = self.mini_open;
        self.mini_preview = true;
        self.mini_open = true;
        unsafe {
            if self.mini_hwnd.is_null() {
                self.mini_hwnd = create_mini_window(self.dpi, self.settings.mini_size);
            }
            let hwnd = self.mini_hwnd;
            if !hwnd.is_null() {
                if !self.mini_was_open {
                    set_mini_transparent(hwnd, true);
                }
                ShowWindow(hwnd, 4);
                SetWindowPos(
                    hwnd,
                    -1isize as HWND,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                views::present_mini(self, hwnd);
            }
        }
        let main = HWND_MAIN.load(Ordering::SeqCst) as HWND;
        if !main.is_null() {
            self.update_background_state(main);
            if !self.background {
                unsafe {
                    InvalidateRect(main, ptr::null(), 0);
                }
            }
        }
    }

    /// Убирает бейдж размера; если мини-плеер не был открыт пользователем,
    /// прячет его.
    pub fn leave_mini_preview(&mut self) {
        if !self.mini_preview {
            return;
        }
        self.mini_preview = false;
        let was_open = self.mini_was_open;
        self.mini_was_open = false;
        let hwnd = self.mini_hwnd;
        if hwnd.is_null() {
            return;
        }
        unsafe {
            set_mini_transparent(hwnd, false);
        }
        if !was_open {
            self.hide_mini();
        } else {
            views::present_mini(self, hwnd);
        }
        let main = HWND_MAIN.load(Ordering::SeqCst) as HWND;
        if !main.is_null() {
            self.update_background_state(main);
            if !self.background {
                unsafe {
                    InvalidateRect(main, ptr::null(), 0);
                }
            }
        }
    }

    /// Shows or hides the compact always-on-top mini player window.
    pub fn toggle_mini(&mut self) {
        if self.mini_open {
            self.hide_mini();
        } else {
            self.show_mini(false);
        }
    }

    /// Toggles like on the currently playing track (used by the player bar and
    /// the mini player).
    pub fn toggle_like_current(&mut self) {
        if let Some(t) = self.queue.as_ref().and_then(|q| q.current()).cloned() {
            self.toggle_like(&t);
        }
    }

    /// «Не нравится» для текущего трека волны: убирает его из очереди волны,
    /// сразу включает следующий и отправляет дизлайк в Яндекс (+ фидбэк сессии).
    pub fn dislike_current(&mut self) {
        if crate::is_spotify_profile() {
            return;
        }
        let Some(q) = self.queue.as_ref() else { return };
        if !q.is_wave() {
            return;
        }
        let Some(track) = q.current().cloned() else { return };
        let played_seconds = self.display_position_ms() as f64 / 1000.0;
        let is_vibe = matches!(q.source, Source::Vibe(_));
        let (session_id, batch_id) = if is_vibe {
            (self.vibe_session.clone(), self.vibe_state.batch_id.clone())
        } else {
            (self.wave_session.clone(), self.wave.batch_id.clone())
        };
        // 1. Локально и сразу: убираем трек из очереди волны и переходим к следующему.
        let next = self.queue.as_mut().map(|q| q.remove_current()).unwrap_or(NextAction::Stop);
        match next {
            NextAction::Play(idx) => self.start_at(idx),
            NextAction::WaveNeedBatch => {
                // Убрали последний трек волны: звук снимаем сразу, следующую порцию
                // дозапрашиваем; Extend сам запустит её первый трек (см. drained).
                self.stop_playback();
                self.extend_active_wave(true);
            }
            NextAction::Stop => self.stop_playback(),
        }
        // 2. Списки и снимки.
        if self.view == View::Wave {
            self.refresh_rows();
        }
        self.prefetch_upcoming();
        self.maybe_extend_wave();
        if is_vibe {
            self.sync_vibe_snapshot();
        }
        self.persist_snapshot();
        // 3. «Нравится» и «Не нравится» не должны стоять одновременно.
        if self.liked.contains(&track.id) {
            self.toggle_like(&track);
        }
        // 4. Серверу: дизлайк в профиль и (если есть сессия) фидбэк волны.
        if !self.uid.is_empty() && !self.token.trim().is_empty() {
            self.tx_net.submit(net::NetCmd::Dislike {
                uid: self.uid.clone(),
                track: track.clone(),
                session_id,
                batch_id,
                played_seconds,
            });
        }
    }

    /// После дозаправки исчерпанной волны `pos` уже указывает на первый новый
    /// трек, поэтому его запускаем напрямую (next его бы перескочил).
    fn advance_after_wave_extend(&mut self, drained: bool) {
        if drained {
            if let Some(idx) = self.queue.as_ref().and_then(|q| q.current_item_index()) {
                self.start_at(idx);
                return;
            }
        }
        self.advance_auto();
    }

    // -- Plan B: data screens (Home, Search, Collection, Album, Artist) ------

    /// Number of shelves on Home: landing shelves followed by feed shelves.
    pub fn home_shelf_count(&self) -> usize {
        self.home_landing.as_ref().map(|v| v.len()).unwrap_or(0)
            + self.home_feed.as_ref().map(|v| v.len()).unwrap_or(0)
    }

    /// Shelf `idx` of Home (landing first, then feed) — the same indexing the
    /// view uses for `Hit::Card { shelf, .. }` and `Hit::ShelfArrow { shelf, .. }`.
    pub fn home_shelf(&self, idx: usize) -> Option<&api::Shelf> {
        let n = self.home_landing.as_ref().map(|v| v.len()).unwrap_or(0);
        if idx < n {
            self.home_landing.as_ref().and_then(|v| v.get(idx))
        } else {
            self.home_feed.as_ref().and_then(|v| v.get(idx - n))
        }
    }

    /// Number of mix cards that fit on the Home shelf at the current width:
    /// up to `MIX_VISIBLE` (4), but never more than the content row holds.
    pub fn mix_capacity(&self) -> usize {
        let dpi = self.dpi;
        let c = self.current_layout().content;
        let row_w = (c.w - 2 * s(widgets::CONTENT_PAD, dpi)).max(0);
        let step = s(widgets::MIX_CARD_STEP, dpi).max(1);
        let fit = ((row_w + s(6, dpi)) / step).max(1) as usize;
        fit.min(widgets::MIX_VISIBLE).max(1)
    }

    /// Horizontal pager of the «Мои миксы» shelf (one mixed card per click).
    fn scroll_mixes(&mut self, dir: i32) {
        let cap = self.mix_capacity();
        let max_off = self.mixes.len().saturating_sub(cap);
        let cur = self.mixes_scroll.min(max_off);
        let next = if dir < 0 {
            cur.saturating_sub(1)
        } else {
            (cur + 1).min(max_off)
        };
        if next != self.mixes_scroll {
            self.mixes_scroll = next;
        }
    }

    /// Starts a background build of «Мои миксы» when the daily cache is stale
    /// (or immediately when `force` is true, e.g. the «Пересобрать» button).
    pub fn maybe_refresh_mixes(&mut self, force: bool) {
        if self.mixes_building || self.token.trim().is_empty() {
            return;
        }
        let (order, _) = store::load_likes_cache();
        let hist = listen::ListenLog::load_from(&store::listen_history_file());
        let likes_len = order.len();
        let listen_ms: u64 = hist.years.values().map(|y| y.total_ms).sum();
        let now = crate::mixes::wall_now_ms();
        if !force
            && !crate::mixes::needs_rebuild(self.mixes_file.as_ref(), now, likes_len, listen_ms)
        {
            return;
        }
        self.mixes_building = true;
        self.mixes_gen = self.mixes_gen.wrapping_add(1);
        self.tx_net.submit(net::NetCmd::BuildMixes { gen: self.mixes_gen });
    }

    fn ensure_home(&mut self) {
        if crate::is_spotify_profile() {
            return;
        }
        if self.home_landing.is_none() && !self.home_loading {
            self.home_error = None;
            self.home_loading = true;
            self.tx_net.submit(net::NetCmd::Landing);
        }
        if self.home_landing.is_some() && self.home_feed.is_none() && !self.home_feed_loading {
            self.home_feed_loading = true;
            self.tx_net.submit(net::NetCmd::Feed);
        }
        self.maybe_refresh_weekly(false);
        self.maybe_auto_refresh_radios(crate::radios::wall_now_ms());
    }

    fn ensure_collection(&mut self) {
        if crate::is_spotify_profile() {
            return;
        }
        if self.uid.is_empty() {
            return;
        }
        let tab = self.collection_tab.min(3);
        if tab == COL_TAB_TRACKS {
            self.reload_liked();
            return;
        }
        let have = match tab {
            COL_TAB_OVERVIEW => self.col_playlists.is_some(),
            COL_TAB_ALBUMS => self.col_albums.is_some(),
            _ => self.col_artists.is_some(),
        };
        if have || self.col_loading_tab == Some(tab) {
            return;
        }
        self.col_error = None;
        self.col_loading_tab = Some(tab);
        self.col_loading = true;
        let uid = self.uid.clone();
        let cmd = match tab {
            COL_TAB_OVERVIEW => net::NetCmd::LikedPlaylists { uid },
            COL_TAB_ALBUMS => net::NetCmd::LikedAlbums { uid },
            _ => net::NetCmd::LikedArtists { uid },
        };
        self.tx_net.submit(cmd);
    }

    fn finish_col_request(&mut self, tab: usize) {
        if self.col_loading_tab == Some(tab) {
            self.col_loading_tab = None;
        }
        self.col_loading = self.col_loading_tab == Some(self.collection_tab.min(3));
    }

    /// Switches the Collection tab and loads its data on demand.
    pub fn set_collection_tab(&mut self, tab: usize) {
        self.collection_tab = tab.min(3);
        self.col_error = None;
        self.col_loading = self.col_loading_tab == Some(self.collection_tab);
        self.sync_view();
    }

    fn ensure_album(&mut self, album_id: &str) {
        if album_id.is_empty() {
            return;
        }
        if self.album_data.as_ref().map(|(a, _)| a.id == album_id).unwrap_or(false) {
            return;
        }
        if self.album_loading && self.album_req_id.as_deref() == Some(album_id) {
            return;
        }
        self.album_gen = self.album_gen.wrapping_add(1);
        let gen = self.album_gen;
        self.album_req_id = Some(album_id.to_string());
        self.album_loading = true;
        self.album_error = None;
        self.album_data = None;
        self.tx_net.submit(net::NetCmd::LoadAlbum { album_id: album_id.to_string(), gen });
    }

    fn ensure_artist(&mut self, artist_id: &str) {
        if artist_id.is_empty() {
            return;
        }
        if self.artist_data.as_ref().map(|p| p.artist.id == artist_id).unwrap_or(false) {
            return;
        }
        if self.artist_loading && self.artist_req_id.as_deref() == Some(artist_id) {
            return;
        }
        self.artist_gen = self.artist_gen.wrapping_add(1);
        let gen = self.artist_gen;
        self.artist_req_id = Some(artist_id.to_string());
        self.artist_loading = true;
        self.artist_error = None;
        self.artist_data = None;
        self.tx_net.submit(net::NetCmd::LoadArtist { artist_id: artist_id.to_string(), gen });
    }

    /// Opens the Album screen (or retries a failed load when already there).
    pub fn open_album(&mut self, album_id: String) {
        if album_id.is_empty() {
            return;
        }
        let v = View::Album(album_id);
        if *self.nav.current() != v {
            self.nav.open(v);
            self.sync_view();
        } else {
            self.ensure_view();
        }
    }

    /// Opens the screen of a personal mix; playback stays untouched.
    pub fn open_mix(&mut self, id: String) {
        if id.is_empty() {
            return;
        }
        let v = View::Mix(id);
        if *self.nav.current() != v {
            self.nav.open(v);
            self.sync_view();
        } else {
            self.ensure_view();
        }
    }

    /// Opens the Artist screen (or retries a failed load when already there).
    pub fn open_artist(&mut self, artist_id: String) {
        if artist_id.is_empty() {
            return;
        }
        let v = View::Artist(artist_id);
        if *self.nav.current() != v {
            self.nav.open(v);
            self.sync_view();
        } else {
            self.ensure_view();
        }
    }

    /// Returns a shared, interned artist id for hit zones. Keeps the Arc clone
    /// on hot paint paths allocation-free.
    pub fn intern_artist(&mut self, id: &str) -> Arc<str> {
        if let Some(existing) = self.artist_intern.get(id) {
            return existing.clone();
        }
        if self.artist_intern.len() >= 4096 {
            self.artist_intern.clear();
        }
        let shared: Arc<str> = Arc::from(id);
        self.artist_intern.insert(id.to_string(), shared.clone());
        shared
    }

    fn open_card(&mut self, card: &api::Card) {
        match card {
            api::Card::Playlist(p) => {
                // The generated/landing card carries the real title, cover and
                // track count even when the playlist is not in the sidebar.
                self.playlist_meta = Some(p.clone());
                self.open_playlist(p.uid.clone(), p.kind);
            }
            api::Card::Album(a) => self.open_album(a.id.clone()),
            api::Card::Artist(a) => self.open_artist(a.id.clone()),
            api::Card::Track(t) => {
                if !t.album_id.is_empty() {
                    self.open_album(t.album_id.clone());
                }
            }
        }
    }

    fn activate_shelf_card(&mut self, shelf: usize, item: usize) {
        let card = match self.home_shelf(shelf).and_then(|s| s.items.get(item)) {
            Some(c) => c.clone(),
            None => return,
        };
        match card {
            api::Card::Track(t) => {
                // A track card plays its shelf starting from that track.
                let tracks: Vec<api::Track> = self
                    .home_shelf(shelf)
                    .map(|s| {
                        s.items
                            .iter()
                            .filter_map(|c| match c {
                                api::Card::Track(tr) => Some(tr.clone()),
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let start = tracks.iter().position(|x| x.id == t.id).unwrap_or(0);
                let ctx = if self.view == View::Home { View::Home } else { self.view.clone() };
                self.play_list(tracks, start, false, Source::Feed, ctx);
            }
            other => self.open_card(&other),
        }
    }

    fn shift_shelf(&mut self, shelf: usize, dir: i32) {
        let count = self.home_shelf(shelf).map(|s| s.items.len()).unwrap_or(0);
        let cw = self.current_layout().content.w;
        let cap = widgets::shelf_capacity(cw, self.dpi);
        let max_off = count.saturating_sub(cap);
        let cur = self.shelf_off.get(shelf).copied().unwrap_or(0);
        let next = (cur as i32 + dir).clamp(0, max_off as i32) as usize;
        if self.shelf_off.len() <= shelf {
            self.shelf_off.resize(shelf + 1, 0);
        }
        self.shelf_off[shelf] = next;
    }

    /// Card grid sections (shared with `views.rs`):
    /// Search: 1 albums, 2 artists, 3 playlists;
    /// Collection: 1 albums, 2 artists, 3 playlists;
    /// Artist: 3 albums, 4 similar artists.
    fn activate_grid_card(&mut self, section: usize, index: usize) {
        let card = match self.view.clone() {
            View::Search => {
                let Some(r) = self.search_results.as_ref() else { return };
                match section {
                    0 => r.best.clone(),
                    1 => r.albums.get(index).map(|a| api::Card::Album(a.clone())),
                    2 => r.artists.get(index).map(|a| api::Card::Artist(a.clone())),
                    3 => r.playlists.get(index).map(|p| api::Card::Playlist(p.clone())),
                    _ => None,
                }
            }
            View::Collection => match section {
                0 => self.col_playlists.as_ref().and_then(|v| v.get(index)).map(|p| api::Card::Playlist(p.clone())),
                2 => self.col_albums.as_ref().and_then(|v| v.get(index)).map(|a| api::Card::Album(a.clone())),
                3 => self.col_artists.as_ref().and_then(|v| v.get(index)).map(|a| api::Card::Artist(a.clone())),
                _ => None,
            },
            View::Artist(_) => {
                let Some(p) = self.artist_data.as_ref() else { return };
                match section {
                    3 => p.albums.get(index).map(|a| api::Card::Album(a.clone())),
                    4 => p.similar.get(index).map(|a| api::Card::Artist(a.clone())),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(c) = card {
            self.open_card(&c);
        }
    }

    /// Plays an arbitrary track list in `ctx` (used for Home shelf tracks).
    fn play_list(&mut self, tracks: Vec<api::Track>, start: usize, shuffle: bool, source: Source, ctx: View) {
        if tracks.is_empty() || start >= tracks.len() {
            return;
        }
        self.saved_radio = match &source {
            Source::Radio(id) => Some(id.clone()),
            _ => None,
        };
        let mut st = self.rng_state;
        self.radio = None;
        let q = Queue::play_context(tracks, start, source, shuffle, &mut |n| rand_below(&mut st, n));
        self.rng_state = st;
        let idx = q.current_item_index().unwrap_or(0);
        self.queue = Some(q);
        self.queue_ctx = Some(ctx);
        self.start_at(idx);
    }

    /// Runs a search: remembers the query in the history and asks the network.
    pub fn submit_search(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            self.clear_search();
            return;
        }
        store::push_search_history(&mut self.search_history, text);
        let _ = store::save_search_history(&self.search_history);
        self.search_gen = self.search_gen.wrapping_add(1);
        let gen = self.search_gen;
        self.search_query = text.to_string();
        self.search_results = None;
        self.search_loading = true;
        self.search_error = None;
        self.search_tab = 0;
        self.search_debounce = None;
        // Поле поиска рисуется в backbuffer и принадлежит App: текст и
        // каретка остаются как есть, здесь только отправляется запрос.
        if self.nav.current() != &View::Search {
            self.nav.open(View::Search);
            self.sync_view();
        }
        self.tx_net.submit(net::NetCmd::Search { query: text.to_string(), gen });
    }

    /// Clears the active search (results, query and any pending debounce).
    pub fn clear_search(&mut self) {
        self.search_gen = self.search_gen.wrapping_add(1);
        self.search_query.clear();
        self.search_results = None;
        self.search_loading = false;
        self.search_error = None;
        self.search_tab = 0;
        self.search_debounce = None;
        if !self.search_field.text.is_empty() {
            self.search_field.clear();
            self.text_edited_at = Some(Instant::now());
            self.text_caret_on = true;
        }
        if self.view == View::Search {
            self.refresh_rows();
        }
    }

    /// Обработка изменения текста в поле поиска: (пере)взвести дебаунс,
    /// если текст ещё не совпадает с активным запросом.
    pub fn on_search_text_changed(&mut self, text: &str) {
        if text.trim() == self.search_query {
            self.search_debounce = None;
        } else {
            self.search_debounce = Some((text.to_string(), Instant::now()));
        }
    }

    /// Видимость каретки в данный момент (для отрисовки в backbuffer).
    pub fn caret_on(&self) -> bool {
        let ms = self
            .text_edited_at
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(u64::MAX);
        input::caret_visible(ms)
    }

    /// Перевести текстовый фокус на поле (или снять). При уходе с поля
    /// «ИИ-волны» несохранённые настройки сбрасываются на диск.
    pub fn focus_text_field(&mut self, focus: TextFocus) {
        if self.text_focus != focus && matches!(self.text_focus, TextFocus::Ai(_) | TextFocus::SpotifyClient) {
            self.settings_flush();
        }
        self.text_focus = focus;
        self.text_edited_at = Some(Instant::now());
        self.text_caret_on = true;
        let main = HWND_MAIN.load(Ordering::SeqCst) as HWND;
        if !main.is_null() {
            unsafe {
                SetFocus(main);
            }
        }
    }

    pub fn blur_text_field(&mut self) {
        if matches!(self.text_focus, TextFocus::Ai(_) | TextFocus::SpotifyClient) {
            self.settings_flush();
        }
        self.text_focus = TextFocus::None;
        self.text_edited_at = None;
        self.text_caret_on = true;
    }

    /// Прямоугольник сфокусированного поля для точечной инвалидации.
    pub fn text_field_rect(&self, l: &widgets::Layout) -> Option<Rect> {
        match self.text_focus {
            TextFocus::Search => Some(l.search_edit),
            TextFocus::Ai(id) if self.view == View::Settings => {
                let i = ai_field_index(id)?;
                let lay = widgets::settings_layout(l.content, self.dpi, self.scroll_px());
                Some(lay.ai_edits[i])
            }
            TextFocus::SpotifyClient if self.view == View::Home && crate::is_spotify_profile() => {
                self.sp_client_rect
            }
            TextFocus::Import if self.view == View::Settings => {
                let lay = widgets::settings_layout(l.content, self.dpi, self.scroll_px());
                Some(lay.import_edit)
            }
            _ => None,
        }
    }

    /// Печатный символ (из WM_CHAR). true — текст/состояние изменились.
    pub fn text_char(&mut self, ch: char) -> bool {
        if ch.is_control() {
            return false;
        }
        match self.text_focus {
            TextFocus::None => false,
            TextFocus::Search => {
                self.search_field.insert(&ch.to_string());
                let text = self.search_field.text.clone();
                self.on_search_text_changed(&text);
                self.text_edited_at = Some(Instant::now());
                self.text_caret_on = true;
                true
            }
            TextFocus::Ai(id) => {
                let Some(i) = ai_field_index(id) else {
                    return false;
                };
                self.ai_fields[i].insert(&ch.to_string());
                let text = self.ai_fields[i].text.clone();
                self.on_ai_field_changed(id, &text);
                self.text_edited_at = Some(Instant::now());
                self.text_caret_on = true;
                true
            }
            TextFocus::SpotifyClient => {
                self.spotify_client_field.insert(&ch.to_string());
                self.settings.spotify_client_id = self.spotify_client_field.text.trim().to_string();
                self.settings_dirty = Some(Instant::now());
                self.text_edited_at = Some(Instant::now());
                self.text_caret_on = true;
                true
            }
            TextFocus::Import => {
                self.import_field.insert(&ch.to_string());
                self.import_ui.error = None;
                self.text_edited_at = Some(Instant::now());
                self.text_caret_on = true;
                true
            }
        }
    }

    /// Клавиша в поле (из WM_KEYDOWN): стрелки, Home/End, Backspace/Delete,
    /// Enter/Escape, Ctrl+A/C/X/V. true — клавиша обработана полем.
    pub fn text_key(&mut self, vk: usize, ctrl: bool, shift: bool) -> bool {
        let focus = self.text_focus;
        if focus == TextFocus::None {
            return false;
        }
        match focus {
            TextFocus::None => false,
            TextFocus::Search => {
                let (handled, edit) = apply_field_key(&mut self.search_field, vk, ctrl, shift);
                if !handled {
                    return false;
                }
                self.text_edited_at = Some(Instant::now());
                self.text_caret_on = true;
                match edit {
                    FieldEdit::None => {}
                    FieldEdit::TextChanged => {
                        let text = self.search_field.text.clone();
                        self.on_search_text_changed(&text);
                    }
                    FieldEdit::Copy => {
                        let s = self.search_field.selected().to_string();
                        input::clipboard_set(&s);
                    }
                    FieldEdit::Cut => {
                        let s = self.search_field.selected().to_string();
                        input::clipboard_set(&s);
                        self.search_field.insert("");
                        let text = self.search_field.text.clone();
                        self.on_search_text_changed(&text);
                    }
                    FieldEdit::Paste => {
                        if let Some(s) = input::clipboard_get() {
                            self.search_field.insert(&s);
                            let text = self.search_field.text.clone();
                            self.on_search_text_changed(&text);
                        }
                    }
                    FieldEdit::Submit => {
                        let q = self.search_field.text.clone();
                        self.submit_search(&q);
                        self.blur_text_field();
                    }
                    FieldEdit::Escape => self.blur_text_field(),
                }
                true
            }
            TextFocus::Ai(id) => {
                let Some(i) = ai_field_index(id) else {
                    return false;
                };
                let (handled, edit) = apply_field_key(&mut self.ai_fields[i], vk, ctrl, shift);
                if !handled {
                    return false;
                }
                self.text_edited_at = Some(Instant::now());
                self.text_caret_on = true;
                match edit {
                    FieldEdit::None => {}
                    FieldEdit::TextChanged => {
                        let text = self.ai_fields[i].text.clone();
                        self.on_ai_field_changed(id, &text);
                    }
                    FieldEdit::Copy => {
                        let s = self.ai_fields[i].selected().to_string();
                        input::clipboard_set(&s);
                    }
                    FieldEdit::Cut => {
                        let s = self.ai_fields[i].selected().to_string();
                        input::clipboard_set(&s);
                        self.ai_fields[i].insert("");
                        let text = self.ai_fields[i].text.clone();
                        self.on_ai_field_changed(id, &text);
                    }
                    FieldEdit::Paste => {
                        if let Some(s) = input::clipboard_get() {
                            self.ai_fields[i].insert(&s);
                            let text = self.ai_fields[i].text.clone();
                            self.on_ai_field_changed(id, &text);
                        }
                    }
                    FieldEdit::Submit => {
                        let next = match i {
                            0 => Some(1),
                            1 => Some(2),
                            _ => None,
                        };
                        if let Some(n) = next {
                            self.focus_text_field(TextFocus::Ai(ai_field_id(n)));
                        } else {
                            self.blur_text_field();
                        }
                    }
                    FieldEdit::Escape => self.blur_text_field(),
                }
                true
            }
            TextFocus::SpotifyClient => {
                let (handled, edit) = apply_field_key(&mut self.spotify_client_field, vk, ctrl, shift);
                if !handled {
                    return false;
                }
                self.text_edited_at = Some(Instant::now());
                self.text_caret_on = true;
                match edit {
                    FieldEdit::None => {}
                    FieldEdit::TextChanged | FieldEdit::Cut => {
                        if edit == FieldEdit::Cut {
                            let s = self.spotify_client_field.selected().to_string();
                            input::clipboard_set(&s);
                            self.spotify_client_field.insert("");
                        }
                        self.settings.spotify_client_id = self.spotify_client_field.text.trim().to_string();
                        self.settings_dirty = Some(Instant::now());
                    }
                    FieldEdit::Copy => {
                        let s = self.spotify_client_field.selected().to_string();
                        input::clipboard_set(&s);
                    }
                    FieldEdit::Paste => {
                        if let Some(s) = input::clipboard_get() {
                            self.spotify_client_field.insert(&s);
                            self.settings.spotify_client_id = self.spotify_client_field.text.trim().to_string();
                            self.settings_dirty = Some(Instant::now());
                        }
                    }
                    FieldEdit::Submit | FieldEdit::Escape => self.blur_text_field(),
                }
                true
            }
            TextFocus::Import => {
                let (handled, edit) = apply_field_key(&mut self.import_field, vk, ctrl, shift);
                if !handled {
                    return false;
                }
                self.text_edited_at = Some(Instant::now());
                self.text_caret_on = true;
                match edit {
                    FieldEdit::None => {}
                    FieldEdit::TextChanged | FieldEdit::Cut | FieldEdit::Paste => {
                        if edit == FieldEdit::Cut {
                            let s = self.import_field.selected().to_string();
                            input::clipboard_set(&s);
                            self.import_field.insert("");
                        } else if edit == FieldEdit::Paste {
                            if let Some(s) = input::clipboard_get() {
                                self.import_field.insert(&s);
                            }
                        }
                        self.import_ui.error = None;
                    }
                    FieldEdit::Copy => {
                        let s = self.import_field.selected().to_string();
                        input::clipboard_set(&s);
                    }
                    FieldEdit::Submit => self.start_import(),
                    FieldEdit::Escape => self.blur_text_field(),
                }
                true
            }
        }
    }

    /// Called from the 250 ms timer: toggles the caret blink phase for the
    /// active field and submits (or clears) the query once the user has
    /// stopped typing for 300 ms. Returns true when state changed.
    pub fn search_tick(&mut self) -> bool {
        let mut changed = false;
        if self.text_focus != TextFocus::None {
            let on = self.caret_on();
            if on != self.text_caret_on {
                self.text_caret_on = on;
                changed = true;
            }
        } else if !self.text_caret_on {
            self.text_caret_on = true;
        }
        let due = match &self.search_debounce {
            Some((_, t)) => t.elapsed() >= std::time::Duration::from_millis(300),
            None => false,
        };
        if !due {
            return changed;
        }
        let (text, _) = match self.search_debounce.take() {
            Some(x) => x,
            None => return changed,
        };
        let q = text.trim().to_string();
        if q.is_empty() {
            if search_active(&self.search_query, &self.search_results, self.search_loading, &self.search_error) {
                self.clear_search();
                return true;
            }
            changed
        } else if q != self.search_query {
            self.submit_search(&q);
            true
        } else {
            changed
        }
    }

    // -- Stage 5: queue panel, settings, lyrics, year review -----------------

    pub fn toggle_queue(&mut self) {
        self.queue_open = !self.queue_open;
        if self.queue_open {
            self.queue_scroll = 0;
            self.queue_scroll_for = None;
        }
    }

    pub fn settings_clear_cache(&mut self) {
        self.cache_msg = Some("Очищаю кеш…".to_string());
        self.tx_prepare.clean_cache(0, Vec::new(), true);
    }

    pub fn settings_set_limit(&mut self, mb: u64) {
        self.settings.cache_limit_mb = mb;
        let _ = store::save_settings(&self.settings);
    }

    pub fn settings_toggle_tray(&mut self) {
        self.settings.close_to_tray = !self.settings.close_to_tray;
        let _ = store::save_settings(&self.settings);
    }

    /// Flips mini-player-on-minimize and saves; hides an auto-shown mini player.
    pub fn settings_toggle_mini_auto(&mut self) {
        self.settings.mini_auto_on_minimize = !self.settings.mini_auto_on_minimize;
        let _ = store::save_settings(&self.settings);
        if !self.settings.mini_auto_on_minimize && self.mini_open && self.mini_auto {
            self.hide_mini();
        }
    }

    /// Flips Discord Rich Presence, saves settings and updates the status at once.
    pub fn settings_toggle_discord(&mut self) {
        self.settings.discord_rpc = !self.settings.discord_rpc;
        let _ = store::save_settings(&self.settings);
        self.sync_discord();
    }

    /// Включает/выключает зимний снежок и сразу сохраняет настройку.
    pub fn toggle_snow(&mut self) {
        self.settings.snow = !self.settings.snow;
        let _ = store::save_settings(&self.settings);
    }

    /// Human-readable place the current queue came from: playlist / album /
    /// artist / wave / search / liked / home.
    pub fn playback_location(&self) -> String {
        let Some(q) = self.queue.as_ref() else {
            return String::new();
        };
        let base = match &q.source {
            Source::Playlist { owner_uid, kind } => self
                .playlists
                .iter()
                .find(|p| p.uid == *owner_uid && p.kind == *kind)
                .map(|p| format!("Плейлист «{}»", p.title))
                .unwrap_or_else(|| "Плейлист".to_string()),
            Source::Album(id) => self
                .album_data
                .as_ref()
                .filter(|(a, _)| a.id == *id)
                .map(|(a, _)| format!("Альбом «{}»", a.title))
                .unwrap_or_else(|| "Альбом".to_string()),
            Source::Artist(id) => self
                .artist_data
                .as_ref()
                .filter(|p| p.artist.id == *id)
                .map(|p| format!("Исполнитель: {}", p.artist.name))
                .unwrap_or_else(|| "Исполнитель".to_string()),
            Source::Search => "Поиск".to_string(),
            Source::Liked => "Мне нравится".to_string(),
            Source::Wave => "Моя волна".to_string(),
            Source::Vibe(_) => {
                let t = self.vibe_title.trim();
                if t.is_empty() {
                    "Волна по настроению".to_string()
                } else {
                    format!("Волна «{}»", t)
                }
            }
            Source::Feed => "Главное".to_string(),
            Source::Mix(id) => self
                .mixes
                .iter()
                .find(|m| m.id == *id)
                .map(|m| format!("Микс «{}»", m.title))
                .unwrap_or_else(|| "Микс".to_string()),
            Source::Radio(id) => self
                .saved_radios
                .iter()
                .find(|r| r.seed.id == *id)
                .map(|r| crate::radios::list_title(r))
                .unwrap_or_else(|| "Радио".to_string()),
            Source::Spotify => "Мне нравится (Spotify)".to_string(),
            Source::SpotifyPlaylist => {
                let t = self.sp_view_title.trim();
                if t.is_empty() {
                    "Плейлист Spotify".to_string()
                } else {
                    format!("Плейлист Spotify «{t}»")
                }
            }
        };
        if q.current_item_index().is_some_and(|i| q.is_radio_item(i)) {
            format!("{base} · Моя волна")
        } else {
            base
        }
    }

    /// Pushes the current playback state to Discord Rich Presence.
    /// `YM_RS_DISCORD=0` turns the integration off for this run.
    pub fn sync_discord(&mut self) {
        let env_off = std::env::var("YM_RS_DISCORD").map(|v| v == "0").unwrap_or(false);
        let on = self.settings.discord_rpc && !env_off;
        crate::discord_rpc::set_enabled(on);
        if !on {
            return;
        }
        // While a track is still downloading (`want_playing` without audio)
        // there is nothing to show yet; paused audio keeps its status.
        let audible = self.want_playing && (self.audio_playing || self.paused);
        let track = self.current_track().filter(|_| audible && self.queue.is_some());
        let Some(t) = track else {
            crate::discord_rpc::clear_presence();
            return;
        };
        let position_ms = self.display_position_ms();
        let location = self.playback_location();
        let cover_url = crate::image::cover_url(&t.cover_uri, 400);
        let track_url = if t.id.is_empty() {
            None
        } else if !t.album_id.is_empty() {
            Some(format!("https://music.yandex.ru/album/{}/track/{}", t.album_id, t.id))
        } else {
            Some(format!("https://music.yandex.ru/track/{}", t.id))
        };
        crate::discord_rpc::set_presence(crate::discord_rpc::PresenceInput {
            track_id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            duration_ms: t.duration_ms,
            position_ms,
            paused: self.paused,
            location,
            cover_url,
            track_url,
        });
    }

    pub fn settings_toggle_ai(&mut self) {
        self.settings.ai_wave.enabled = !self.settings.ai_wave.enabled;
        let _ = store::save_settings(&self.settings);
    }

    /// Applies text typed into one of the Settings AI inputs.
    pub fn on_ai_field_changed(&mut self, id: isize, text: &str) -> bool {
        if apply_ai_field(&mut self.settings.ai_wave, id, text) {
            self.settings_dirty = Some(Instant::now());
            true
        } else {
            false
        }
    }

    /// Saves settings once typing in the AI inputs has paused (~400 ms).
    pub fn settings_tick(&mut self) -> bool {
        let due = self.settings_dirty.map(|t| t.elapsed() >= Duration::from_millis(400)).unwrap_or(false);
        if due {
            self.settings_flush();
            true
        } else {
            false
        }
    }

    /// Saves the settings immediately if there are unsaved edits.
    /// Текущая (анимированная) ширина боковой панели в px.
    pub fn sidebar_w(&self, dpi: u32) -> i32 {
        (self.sidebar_visual * dpi as f32 / 96.0).round() as i32
    }

    /// Раскладка окна с учётом текущей ширины боковой панели.
    pub fn current_layout(&self) -> widgets::Layout {
        widgets::layout_with_sidebar(self.width, self.height, self.dpi, self.sidebar_w(self.dpi))
    }

    pub fn is_playlist_pinned(&self, owner_uid: &str, kind: u64) -> bool {
        self.settings.pinned_playlists.iter().any(|p| p.uid == owner_uid && p.kind == kind)
    }

    /// Закрепить/открепить плейлист; сохраняет настройки.
    pub fn toggle_pin_playlist(&mut self, owner_uid: &str, kind: u64) {
        store::toggle_pinned(&mut self.settings.pinned_playlists, owner_uid, kind);
        self.settings_dirty = Some(Instant::now());
        self.settings_flush();
    }

    pub fn is_mix_pinned(&self, id: &str) -> bool {
        self.settings.pinned_mixes.iter().any(|x| x == id)
    }

    /// Закрепить/открепить микс; сохраняет настройки.
    pub fn toggle_pin_mix(&mut self, id: &str) {
        store::toggle_pinned_mix(&mut self.settings.pinned_mixes, id);
        self.settings_dirty = Some(Instant::now());
        self.settings_flush();
    }

    pub fn is_radio_pinned(&self, seed_id: &str) -> bool {
        self.settings.pinned_radios.iter().any(|x| x == seed_id)
    }

    pub fn toggle_pin_radio(&mut self, seed_id: &str) {
        store::toggle_pinned_radio(&mut self.settings.pinned_radios, seed_id);
        self.settings_dirty = Some(Instant::now());
        self.settings_flush();
    }

    pub fn find_saved_radio(&self, seed_id: &str) -> Option<crate::radios::Radio> {
        self.saved_radios.iter().find(|r| r.seed.id == seed_id).cloned()
    }

    fn persist_radios(&mut self) {
        let file = crate::radios::RadiosFile {
            v: crate::radios::RADIOS_V,
            radios: self.saved_radios.clone(),
        };
        if let Err(e) = crate::radios::save(&file) {
            append_log(&self.log_path, &format!("radios save: {e}"));
        }
    }

    /// Открывает страницу сохранённого радио; при `play` запускает воспроизведение.
    pub fn open_radio(&mut self, seed_id: &str, play: bool) {
        let Some(radio) = self.find_saved_radio(seed_id) else {
            self.status_text = "Радио не найдено".to_string();
            return;
        };
        let v = View::Radio(seed_id.to_string());
        if !play && *self.nav.current() == v {
            return;
        }
        self.nav.open(v.clone());
        self.view = v.clone();
        self.rows = radio.tracks.clone();
        self.rows_source = Some(v);
        self.rows_gen = self.rows_gen.wrapping_add(1);
        self.loading = false;
        self.persist_snapshot();
        if play {
            self.play_radio(seed_id);
        }
    }

    /// Запускает сохранённое радио с начала (семя — первый трек).
    pub fn play_radio(&mut self, seed_id: &str) {
        let Some(radio) = self.find_saved_radio(seed_id) else {
            return;
        };
        if radio.tracks.is_empty() {
            return;
        }
        let v = View::Radio(seed_id.to_string());
        self.play_list(radio.tracks, 0, false, Source::Radio(seed_id.to_string()), v);
    }

    /// Сохраняет собранное радио (или обновляет существующее) и возвращает его id.
    fn save_radio(&mut self, seed: api::Track, tracks: Vec<api::Track>, now_ms: u64) -> String {
        let id = seed.id.clone();
        let radio = crate::radios::Radio { seed, tracks, updated_ms: now_ms };
        if let Some(existing) = self.saved_radios.iter_mut().find(|r| r.seed.id == id) {
            *existing = radio;
        } else {
            self.saved_radios.push(radio);
            if self.saved_radios.len() > crate::radios::RADIOS_MAX {
                let overflow = self.saved_radios.len() - crate::radios::RADIOS_MAX;
                self.saved_radios.drain(0..overflow);
            }
        }
        let ids: Vec<String> = self.saved_radios.iter().map(|r| r.seed.id.clone()).collect();
        let before = self.settings.pinned_radios.len();
        self.settings.pinned_radios.retain(|id| ids.iter().any(|x| x == id));
        if self.settings.pinned_radios.len() != before {
            self.settings_dirty = Some(Instant::now());
            self.settings_flush();
        }
        self.persist_radios();
        id
    }

    /// Дописывает свежие треки радио-континуации в сохранённое радио.
    fn extend_saved_radio(&mut self, seed_id: &str, fresh: &[api::Track]) {
        if fresh.is_empty() {
            return;
        }
        let now = crate::radios::wall_now_ms();
        let Some(radio) = self.saved_radios.iter_mut().find(|r| r.seed.id == seed_id) else {
            return;
        };
        crate::radios::extend(radio, fresh, now);
        self.persist_radios();
    }

    /// Создаёт (или открывает существующее) «Радио по треку» и запускает его.
    pub fn start_radio(&mut self, seed: api::Track) {
        let id = seed.id.clone();
        if id.is_empty() {
            return;
        }
        if let Some(radio) = self.find_saved_radio(&id) {
            if !radio.tracks.is_empty() {
                self.open_radio(&id, true);
                return;
            }
        }
        self.radio_building = Some(seed);
        self.status_text = "Собираем радио по треку…".to_string();
        self.radio_gen = self.radio_gen.wrapping_add(1);
        let gen = self.radio_gen;
        self.tx_net.submit(net::NetCmd::RadioBuild { seed: id, gen, auto: false });
    }

    /// Принудительно пересобирает сохранённое радио, не открывая его.
    pub fn rebuild_radio(&mut self, seed: api::Track) {
        if seed.id.is_empty() {
            return;
        }
        self.radio_building = Some(seed.clone());
        self.status_text = "Пересобираем радио…".to_string();
        self.radio_gen = self.radio_gen.wrapping_add(1);
        let gen = self.radio_gen;
        self.tx_net.submit(net::NetCmd::RadioBuild { seed: seed.id, gen, auto: false });
    }

    /// Проверяет, пора ли фоново пересобрать какое-нибудь радио, и запускает
    /// сборку самого старого устаревшего (не чаще одной проверки в минуту,
    /// один запрос за раз).
    pub fn maybe_auto_refresh_radios(&mut self, now_ms: u64) {
        if self.radio_auto_inflight.is_some() || self.offline || self.login.is_some() || crate::is_spotify_profile() {
            return;
        }
        if now_ms.saturating_sub(self.radio_auto_last_check_ms) < 60_000 {
            return;
        }
        self.radio_auto_last_check_ms = now_ms;
        if now_ms < self.radio_auto_retry_at_ms {
            return;
        }
        let oldest = self
            .saved_radios
            .iter()
            .filter(|r| crate::radios::needs_auto_refresh(r, now_ms))
            .min_by_key(|r| r.updated_ms)
            .map(|r| r.seed.id.clone());
        let Some(id) = oldest else {
            return;
        };
        self.radio_auto_inflight = Some(id.clone());
        self.radio_auto_gen = self.radio_auto_gen.wrapping_add(1);
        let gen = self.radio_auto_gen;
        self.tx_net.submit(net::NetCmd::RadioBuild { seed: id, gen, auto: true });
    }

    /// Пришла свежая сборка радио из фона: тихо обновляем сохранённое радио.
    fn on_radio_auto_built(&mut self, result: Result<Vec<api::Track>, String>) {
        let Some(id) = self.radio_auto_inflight.take() else {
            return;
        };
        let now = crate::radios::wall_now_ms();
        match result {
            Ok(tracks) => {
                let Some(radio) = self.saved_radios.iter().find(|r| r.seed.id == id).cloned() else {
                    self.radio_auto_last_check_ms = 0;
                    self.maybe_auto_refresh_radios(now);
                    return;
                };
                let mut refreshed = radio;
                crate::radios::replace_tracks(&mut refreshed, tracks, now);
                let fresh_all = refreshed.tracks.clone();
                if let Some(slot) = self.saved_radios.iter_mut().find(|r| r.seed.id == id) {
                    *slot = refreshed;
                }
                self.persist_radios();
                if self.saved_radio.as_deref() == Some(id.as_str()) {
                    if let Some(q) = self.queue.as_mut() {
                        if matches!(&q.source, Source::Radio(rid) if rid == &id) {
                            let fresh: Vec<api::Track> = fresh_all
                                .iter()
                                .filter(|t| !q.items.iter().any(|x| x.id == t.id))
                                .cloned()
                                .collect();
                            if !fresh.is_empty() {
                                q.append_radio(fresh);
                            }
                        }
                    }
                }
                let viewing = matches!(&self.view, View::Radio(vid) if vid == &id);
                if viewing {
                    self.refresh_rows();
                }
                append_log(&self.log_path, &format!("radio auto refresh: {id} ({} tracks)", fresh_all.len()));
                self.radio_auto_last_check_ms = 0;
                self.maybe_auto_refresh_radios(now);
            }
            Err(e) => {
                self.radio_auto_retry_at_ms = now.saturating_add(10 * 60 * 1000);
                append_log(&self.log_path, &format!("radio auto refresh {id}: {e}"));
            }
        }
    }

    /// Запускает фоновое обновление недельных рекомендаций, если кэш устарел
    /// (или force). Тихо: ошибки только в лог.
    fn maybe_refresh_weekly(&mut self, force: bool) {
        if self.offline || crate::is_spotify_profile() || self.token.trim().is_empty() || self.weekly_loading {
            return;
        }
        let now = crate::mixes::wall_now_ms();
        if !force && !crate::weekly::needs_refresh(self.weekly.as_ref(), now) {
            return;
        }
        self.weekly_gen = self.weekly_gen.wrapping_add(1);
        self.weekly_loading = true;
        let gen = self.weekly_gen;
        self.tx_net.submit(net::NetCmd::WeeklyRefresh { gen });
    }

    /// Подменяет карточки полки «Собираем для вас» карточками из кэша.
    fn apply_weekly_to_home(&mut self) {
        let Some(file) = self.weekly.as_ref() else {
            return;
        };
        if let Some(shelves) = self.home_landing.as_mut() {
            crate::weekly::apply_to_shelves(shelves, file);
        }
        if let Some(shelves) = self.home_feed.as_mut() {
            crate::weekly::apply_to_shelves(shelves, file);
        }
    }

    pub fn settings_flush(&mut self) {
        if self.settings_dirty.take().is_some() {
            let _ = store::save_settings(&self.settings);
        }
    }

    // -- Self-updater -------------------------------------------------------

    /// Automatic check: at most once per CHECK_INTERVAL_MS (24 h), a few
    /// seconds after start, only when enabled in settings. Silent when offline.
    pub fn update_auto_tick(&mut self) {
        use crate::updater::{CHECK_INTERVAL_MS, CHECK_RETRY_MS, UpdatePhase};
        if !self.update_check_allowed || !self.settings.update_check_enabled {
            return;
        }
        if self.update.checking || self.update.phase != UpdatePhase::Idle {
            return;
        }
        let now = crate::updater::now_ms();
        if now < self.update_started_ms.saturating_add(4000) {
            return;
        }
        if now < self.update_auto_backoff_until {
            return;
        }
        let last = self.settings.update_last_check_ms;
        if last != 0 && now < last.saturating_add(CHECK_INTERVAL_MS) {
            return;
        }
        let _ = CHECK_RETRY_MS;
        self.start_update_check(false);
    }

    /// «Проверить обновления» в настройках: ручная проверка (даже если авто выключено).
    pub fn update_check_manual(&mut self) {
        if self.update.checking {
            return;
        }
        self.update_check_allowed = true;
        self.start_update_check(true);
    }

    fn start_update_check(&mut self, manual: bool) {
        if self.update.checking {
            return;
        }
        self.update.checking = true;
        self.update.manual_check = manual;
        self.update.status = Some("Проверяю обновления…".to_string());
        self.update.error = None;
        std::thread::spawn(move || {
            let result = crate::updater::fetch_latest();
            post_event(UiEvent::Update(crate::updater::UpdateEvent::CheckDone { manual, result }));
        });
    }

    pub fn handle_update_event(&mut self, ev: crate::updater::UpdateEvent) {
        use crate::updater::{UpdateEvent, UpdatePhase};
        match ev {
            UpdateEvent::CheckDone { manual, result } => {
                self.update.checking = false;
                self.update.manual_check = manual;
                self.settings.update_last_check_ms = crate::updater::now_ms();
                self.settings_dirty = Some(Instant::now());
                match result {
                    Ok(Some(info)) => {
                        let skipped = self.settings.update_skipped_version.trim() == info.version;
                        if skipped && !manual {
                            self.update.status = Some(format!("Версия {} пропущена", info.version));
                        } else {
                            self.update.info = Some(info.clone());
                            self.update.ready_path = None;
                            self.update.ready_version = None;
                            self.update.error = None;
                            self.update.phase = UpdatePhase::Available;
                            self.update.status = Some(format!("Доступна версия {}", info.version));
                        }
                    }
                    Ok(None) => {
                        self.update.error = None;
                        self.update.status = Some("У вас последняя версия".to_string());
                    }
                    Err(e) => {
                        self.update.error = Some(e.clone());
                        self.update.status = Some(format!("Не удалось проверить обновления: {e}"));
                        if !manual {
                            self.update_auto_backoff_until =
                                crate::updater::now_ms() + crate::updater::CHECK_RETRY_MS;
                        }
                    }
                }
            }
            UpdateEvent::DownloadProgress { done, total } => {
                if self.update.phase == UpdatePhase::Downloading {
                    self.update.done = done;
                    self.update.total = total;
                }
            }
            UpdateEvent::DownloadDone { version, result } => {
                match result {
                    Ok(path) => {
                        self.update.phase = UpdatePhase::Ready;
                        self.update.ready_path = Some(path);
                        self.update.ready_version = Some(version.clone());
                        self.update.error = None;
                        self.update.status = Some(format!("Версия {version} готова к установке"));
                    }
                    Err(e) => {
                        self.update.phase = UpdatePhase::Error;
                        self.update.error = Some(e.clone());
                        self.update.status = Some(format!("Не удалось скачать обновление: {e}"));
                    }
                }
            }
        }
    }

    /// «Обновить» / «Повторить»: скачиваем ассет в фоне с прогрессом.
    pub fn update_start_download(&mut self) {
        use crate::updater::{UpdateEvent, UpdatePhase};
        if self.update.checking {
            return;
        }
        if !matches!(self.update.phase, UpdatePhase::Available | UpdatePhase::Error) {
            return;
        }
        let Some(info) = self.update.info.clone() else {
            return;
        };
        self.update.phase = UpdatePhase::Downloading;
        self.update.done = 0;
        self.update.total = info.asset_size;
        self.update.error = None;
        self.update.status = Some(format!("Загрузка {}…", info.version));
        std::thread::spawn(move || {
            let mut last_post = std::time::Instant::now();
            let total_hint = info.asset_size;
            let mut progress = |done: u64, total: Option<u64>| {
                let total = total.unwrap_or(total_hint);
                let finished = total > 0 && done >= total;
                if finished || last_post.elapsed().as_millis() >= 100 {
                    last_post = std::time::Instant::now();
                    post_event(UiEvent::Update(UpdateEvent::DownloadProgress { done, total }));
                }
            };
            let res = crate::updater::download_update(&info, &mut progress);
            match res {
                Ok((path, _sha)) => post_event(UiEvent::Update(UpdateEvent::DownloadDone {
                    version: info.version.clone(),
                    result: Ok(path.to_string_lossy().to_string()),
                })),
                Err(e) => post_event(UiEvent::Update(UpdateEvent::DownloadDone {
                    version: info.version.clone(),
                    result: Err(e),
                })),
            }
        });
    }

    /// «Позже» / «Скрыть» / Esc: закрыть оверлей (загрузка в фоне продолжится).
    pub fn update_later(&mut self) {
        use crate::updater::UpdatePhase;
        if self.update.phase != UpdatePhase::Idle {
            self.update.phase = UpdatePhase::Idle;
        }
    }

    /// «Пропустить эту версию»: авто-проверка больше не предлагает её.
    pub fn update_skip(&mut self) {
        if let Some(info) = self.update.info.clone() {
            self.settings.update_skipped_version = info.version.clone();
            self.settings_dirty = Some(Instant::now());
            self.settings_flush();
            self.update.status = Some(format!("Версия {} пропущена", info.version));
        }
        self.update.phase = crate::updater::UpdatePhase::Idle;
    }

    pub fn update_toggle_auto(&mut self) {
        self.settings.update_check_enabled = !self.settings.update_check_enabled;
        if self.settings.update_check_enabled {
            // Включили — разрешаем проверить на ближайшем тике, не дожидаясь суток.
            self.settings.update_last_check_ms = 0;
            self.update_auto_backoff_until = 0;
            self.update.status = None;
        }
        self.settings_dirty = Some(Instant::now());
        self.settings_flush();
    }

    /// «Открыть страницу релиза» в браузере по умолчанию.
    pub fn update_open_page(&mut self) {
        let url = self
            .update
            .info
            .as_ref()
            .map(|i| i.html_url.clone())
            .unwrap_or_else(|| "https://github.com/El0Dimasso/ym-rs/releases/latest".to_string());
        open_url_external(&url);
    }

    /// «Перезапустить сейчас»: подменяем exe на скачанный и запускаем новую версию.
    pub fn update_restart_now(&mut self) {
        use crate::updater::UpdatePhase;
        let Some(path) = self.update.ready_path.clone().filter(|p| !p.is_empty()) else {
            return;
        };
        self.settings_flush();
        let exe = crate::updater::current_exe();
        if let Err(e) = crate::updater::swap_executable(&exe, std::path::Path::new(&path)) {
            self.update.phase = UpdatePhase::Error;
            self.update.error = Some(e.clone());
            self.update.status = Some(format!("Не удалось установить обновление: {e}"));
            return;
        }
        crate::updater::clear_pending();
        let _ = std::fs::remove_file(&path);
        // Новая версия сама подождёт освобождения мьютекса (--after-update).
        match std::process::Command::new(&exe).arg("--after-update").spawn() {
            Ok(_) => {
                std::process::exit(0);
            }
            Err(e) => {
                self.update.phase = UpdatePhase::Error;
                self.update.error = Some(format!("не удалось запустить новую версию: {e}"));
                self.update.status = Some(format!("Не удалось перезапустить: {e}"));
            }
        }
    }

    /// «При следующем запуске»: pending.json уже сохранён, установка при старте.
    pub fn update_restart_next(&mut self) {
        self.update.phase = crate::updater::UpdatePhase::Idle;
        self.update.status = Some("Обновление установится при следующем запуске".to_string());
    }

    /// Stored value of an AI settings field by control id.
    pub fn ai_field_value(&self, id: isize) -> &str {
        let ai = &self.settings.ai_wave;
        match id {
            ID_SET_ENDPOINT => &ai.endpoint,
            ID_SET_MODEL => &ai.model,
            ID_SET_KEY => &ai.api_key,
            _ => "",
        }
    }

    /// The track that is currently selected in the player (if any).
    pub fn current_track(&self) -> Option<api::Track> {
        let idx = self.playing_item?;
        self.queue.as_ref().and_then(|q| q.items.get(idx)).cloned()
    }

    /// Fetches lyrics for `track` unless they are already loaded/loading for it.
    pub fn load_lyrics_if_needed(&mut self, track: &api::Track) {
        let same = self.lyrics_track.as_ref().map(|t| t.id == track.id).unwrap_or(false);
        let have = self.lyrics_text.is_some() || self.lyrics_error.is_some() || self.lyrics_loading;
        if !same || !have {
            self.lyrics_gen = self.lyrics_gen.wrapping_add(1);
            let gen = self.lyrics_gen;
            self.lyrics_track = Some(track.clone());
            self.lyrics_text = None;
            self.lyrics_error = None;
            self.lyrics_loading = true;
            self.tx_net.submit(net::NetCmd::LoadLyrics { track_id: track.id.clone(), gen });
        }
    }

    /// Requests lyrics for `track` and shows the lyrics screen.
    pub fn request_lyrics(&mut self, track: api::Track) {
        self.load_lyrics_if_needed(&track);
        if self.view != View::Lyrics {
            self.go(View::Lyrics);
        }
    }

    pub fn open_year_review(&mut self) {
        if self.year_year.is_none() {
            self.year_year = Some(listen::now_stamp().year);
        }
        self.postcard_msg = None;
        self.go(View::YearReview);
    }

    /// Years with stored history, newest first (the current year is always
    /// included even before the first play).
    pub fn year_years(&self) -> Vec<i32> {
        let cur = listen::now_stamp().year;
        let mut v: Vec<i32> = self.listen.years.keys().copied().collect();
        if !v.contains(&cur) {
            v.push(cur);
        }
        v.sort_unstable_by(|a, b| b.cmp(a));
        v
    }

    pub fn current_year(&self) -> i32 {
        self.year_year.unwrap_or_else(|| listen::now_stamp().year)
    }

    pub fn year_summary(&self) -> listen::YearSummary {
        self.listen.summarize(self.current_year())
    }

    pub fn set_year(&mut self, year: i32) {
        self.year_year = Some(year);
        self.postcard_msg = None;
    }

    /// Where the year-review postcard PNG is saved.
    pub fn postcard_path(year: i32) -> std::path::PathBuf {
        let base = std::env::var_os("USERPROFILE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(crate::config_dir);
        base.join("Pictures").join("YandexMusic(Rust)").join(format!("year_{year}.png"))
    }

    /// Renders the year-in-review postcard (960×540) into
    /// `Pictures\YandexMusic(Rust)\year_<year>.png`.
    pub fn make_postcard(&mut self) {
        let year = self.current_year();
        let sum = self.listen.summarize(year);
        if !sum.has_data {
            self.postcard_msg = Some("Пока нет данных за этот год".to_string());
            return;
        }
        let path = Self::postcard_path(year);
        let res = draw::draw_dib_to_png(
            960,
            540,
            |g| {
                use crate::ui::draw::{Font, TextFlags};
                use crate::ui::theme;
                g.fill_rect(Rect::new(0, 0, 960, 540), 0xFF141418);
                g.fill_round(Rect::new(24, 24, 912, 492), 24.0, 0xFF1C1C22);
                g.fill_round(Rect::new(24, 48, 8, 444), 4.0, theme::ACCENT);
                let f_small = Font::new(18.0, false);
                let f_label = Font::new(16.0, true);
                let f_big = Font::new(84.0, true);
                let f_num = Font::new(42.0, true);
                let f_mid = Font::new(26.0, true);
                g.text("ИТОГИ ГОДА", &f_label, Rect::new(64, 54, 400, 24), theme::ACCENT, TextFlags::LEFT | TextFlags::VCENTER);
                g.text(&year.to_string(), &f_big, Rect::new(60, 74, 420, 96), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
                let hours = sum.total_ms as f64 / 3_600_000.0;
                g.text(&format!("{hours:.1} ч прослушано"), &f_num, Rect::new(64, 176, 560, 56), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
                let l1 = format!("{} треков · {} исполнителей · {} прослушиваний", sum.unique_tracks, sum.artists, sum.tracks_played);
                g.text(&l1, &f_small, Rect::new(64, 236, 600, 24), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
                let day = sum.best_day.as_ref().map(|(d, _)| d.clone()).unwrap_or_default();
                g.text(&format!("Серия: {} дн. · Лучший день: {day}", sum.streak_days), &f_small, Rect::new(64, 264, 600, 24), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
                g.text("ТОП-3 ТРЕКА", &f_label, Rect::new(64, 312, 400, 24), theme::ACCENT, TextFlags::LEFT | TextFlags::VCENTER);
                for (i, (_, t)) in sum.top_tracks.iter().take(3).enumerate() {
                    let title = if t.title.is_empty() { "Без названия".to_string() } else { t.title.clone() };
                    let artist = if t.artist.is_empty() { String::new() } else { format!(" — {}", t.artist) };
                    g.text(&format!("{}. {}{}", i + 1, title, artist), &f_mid, Rect::new(64, 342 + i as i32 * 38, 840, 34), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
                }
                if let Some((name, _)) = sum.top_artists.first() {
                    g.text(&format!("Любимый исполнитель: {name}"), &f_mid, Rect::new(64, 466, 620, 32), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
                }
                g.text("YandexMusic(Rust)", &f_small, Rect::new(700, 466, 212, 32), theme::TEXT_DIM, TextFlags::RIGHT | TextFlags::VCENTER);
            },
            &path,
        );
        self.postcard_msg = Some(match res {
            Ok(()) => format!("Открытка сохранена: {}", path.display()),
            Err(e) => format!("Не удалось сохранить открытку: {e}"),
        });
    }

    pub fn ensure_settings(&mut self) {
        self.cache_bytes = crate::cache_stats().0;
    }

    /// Plays queue item `item_idx` (moves the queue position to it).
    pub fn play_queue_item(&mut self, item_idx: usize) {
        if let Some(q) = self.queue.as_mut() {
            if q.jump_to(item_idx) {
                self.start_at(item_idx);
            }
        }
    }

    /// Shows a short notice in the player subtitle (~4 s).
    pub fn notify(&mut self, text: String) {
        self.notice = Some((text.clone(), Instant::now() + Duration::from_secs(4)));
        self.status_text = text;
    }

    /// Inserts `track` right after the current queue item, or starts a new
    /// queue with it when nothing is queued.
    pub fn queue_item_play_next(&mut self, track: &api::Track) {
        let inserted = self.queue.as_mut().map(|q| q.insert_next(vec![track.clone()])).unwrap_or(false);
        if inserted {
            self.notify(play_next_notice(&track.title));
            self.prefetch_upcoming();
            return;
        }
        self.play_list(vec![track.clone()], 0, false, Source::Feed, self.view.clone());
    }

    pub fn queue_item_append(&mut self, track: &api::Track) {
        if let Some(q) = self.queue.as_mut() {
            if !q.items.is_empty() {
                q.append(vec![track.clone()]);
                self.prefetch_upcoming();
                return;
            }
        }
        self.play_list(vec![track.clone()], 0, false, Source::Feed, self.view.clone());
    }

    /// Resolves the context-menu target for `hit` (track or card).
    pub fn menu_target_at(&self, hit: &widgets::Hit) -> Option<MenuTarget> {
        match hit {
            widgets::Hit::TrackRow { index } => {
                let track = self.rows.get(*index)?.clone();
                Some(MenuTarget::Track { track, tracks_ctx: self.rows.clone(), index: *index })
            }
            widgets::Hit::QueueRow { index } => {
                let q = self.queue.as_ref()?;
                let track = q.items.get(*index)?.clone();
                Some(MenuTarget::Track { track, tracks_ctx: q.items.clone(), index: *index })
            }
            widgets::Hit::Card { shelf, item } | widgets::Hit::CardPlay { shelf, item } => {
                let card = self.home_shelf(*shelf)?.items.get(*item)?.clone();
                Some(MenuTarget::Card(card))
            }
            widgets::Hit::GridCard { section, index } => self.grid_card_at(*section, *index).map(MenuTarget::Card),
            widgets::Hit::SidebarPlaylist(idx) => {
                let p = self.settings.pinned_playlists.get(*idx)?;
                self.find_playlist_meta(&p.uid, p.kind).map(MenuTarget::Playlist)
            }
            widgets::Hit::MixCard(idx) | widgets::Hit::MixPlay(idx) => {
                self.mixes.get(*idx).map(|m| MenuTarget::Mix(m.id.clone()))
            }
            widgets::Hit::SidebarMix(idx) => {
                let id = self.settings.pinned_mixes.get(*idx).cloned();
                let mixes = &self.mixes;
                id.filter(|id| mixes.iter().any(|m| &m.id == id)).map(MenuTarget::Mix)
            }
            widgets::Hit::SidebarRadio(idx) => {
                let id = self.settings.pinned_radios.get(*idx)?.clone();
                let radios = &self.saved_radios;
                if radios.iter().any(|r| r.seed.id == id) {
                    Some(MenuTarget::Radio(id))
                } else {
                    None
                }
            }
            widgets::Hit::RadioRow(idx) => self.saved_radios.get(*idx).map(|r| MenuTarget::Radio(r.seed.id.clone())),
            widgets::Hit::SpPlaylistCard(idx) => {
                let id = self.sp.playlists.get(*idx)?.id.clone();
                Some(MenuTarget::SpPlaylist(id))
            }
            widgets::Hit::SidebarSpPlaylist(idx) => {
                let id = self.settings.pinned_spotify.get(*idx)?.clone();
                Some(MenuTarget::SpPlaylist(id))
            }
            _ => {
                if let View::Playlist { owner_uid, kind } = &self.view {
                    if let Some(p) = self.playlist_meta.as_ref().filter(|p| p.uid == *owner_uid && p.kind == *kind) {
                        return Some(MenuTarget::Playlist(p.clone()));
                    }
                }
                if self.view == View::SpPlaylist {
                    if let Some(p) = self.sp.playlists.get(self.sp_playlist_idx) {
                        return Some(MenuTarget::SpPlaylist(p.id.clone()));
                    }
                }
                None
            }
        }
    }

    fn grid_card_at(&self, section: usize, index: usize) -> Option<api::Card> {
        match self.view.clone() {
            View::Search => {
                let r = self.search_results.as_ref()?;
                match section {
                    0 => r.best.clone(),
                    1 => r.albums.get(index).cloned().map(api::Card::Album),
                    2 => r.artists.get(index).cloned().map(api::Card::Artist),
                    3 => r.playlists.get(index).cloned().map(api::Card::Playlist),
                    _ => None,
                }
            }
            View::Collection => match section {
                0 => self.col_playlists.as_ref()?.get(index).cloned().map(api::Card::Playlist),
                2 => self.col_albums.as_ref()?.get(index).cloned().map(api::Card::Album),
                3 => self.col_artists.as_ref()?.get(index).cloned().map(api::Card::Artist),
                _ => None,
            },
            View::Artist(_) => {
                let page = self.artist_data.as_ref()?;
                match section {
                    3 => page.albums.get(index).cloned().map(api::Card::Album),
                    4 => page.similar.get(index).cloned().map(api::Card::Artist),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Items of the context menu for `target`: (command id, label, enabled).
    pub fn context_menu_items(&self, target: &MenuTarget) -> Vec<(u32, String, bool)> {
        match target {
            MenuTarget::Track { track, .. } => {
                let liked = self.liked.contains(&track.id);
                vec![
                    (1, "Играть".to_string(), true),
                    (2, "В начало очереди".to_string(), true),
                    (3, "В очередь".to_string(), true),
                    (4, if liked { "Убрать из избранного" } else { "В избранное" }.to_string(), !track.id.is_empty()),
                    (5, "К исполнителю".to_string(), !track.artist_id.is_empty()),
                    (6, "К альбому".to_string(), !track.album_id.is_empty()),
                    (7, "Скопировать ссылку".to_string(), !track.id.is_empty()),
                    (8, "Моя волна по треку".to_string(), !track.id.is_empty()),
                    (10, "Радио по треку".to_string(), !track.id.is_empty()),
                ]
            }
            MenuTarget::Card(card) => match card {
                api::Card::Playlist(p) => {
                    let pin = if self.is_playlist_pinned(&p.uid, p.kind) { "Открепить от панели" } else { "Закрепить на панели" };
                    vec![
                        (1, "Открыть".to_string(), true),
                        (9, pin.to_string(), true),
                        (7, "Скопировать ссылку".to_string(), true),
                    ]
                }
                api::Card::Album(a) => vec![
                    (1, "Открыть".to_string(), true),
                    (5, if a.artist_id.is_empty() { "К исполнителю".to_string() } else { "К исполнителю".to_string() }, !a.artist_id.is_empty()),
                    (7, "Скопировать ссылку".to_string(), !a.id.is_empty()),
                ],
                api::Card::Artist(_) => {
                    vec![(1, "Открыть".to_string(), true), (7, "Скопировать ссылку".to_string(), true)]
                }
                api::Card::Track(t) => {
                    let liked = self.liked.contains(&t.id);
                    vec![
                        (1, "Играть".to_string(), true),
                        (2, "В начало очереди".to_string(), true),
                        (3, "В очередь".to_string(), true),
                        (4, if liked { "Убрать из избранного" } else { "В избранное" }.to_string(), true),
                        (7, "Скопировать ссылку".to_string(), !t.id.is_empty()),
                        (8, "Моя волна по треку".to_string(), !t.id.is_empty()),
                        (10, "Радио по треку".to_string(), !t.id.is_empty()),
                    ]
                }
            },
            MenuTarget::Playlist(p) => {
                let pin = if self.is_playlist_pinned(&p.uid, p.kind) { "Открепить от панели" } else { "Закрепить на панели" };
                vec![(9, pin.to_string(), true), (7, "Скопировать ссылку".to_string(), true)]
            }
            MenuTarget::SpPlaylist(id) => {
                let pin = if self.is_sp_pinned(id) { "Открепить от панели" } else { "Закрепить на панели" };
                vec![(1, "Открыть".to_string(), true), (9, pin.to_string(), true), (7, "Скопировать ссылку".to_string(), true)]
            }
            MenuTarget::Mix(id) => {
                let pin = if self.is_mix_pinned(id) { "Открепить от панели" } else { "Закрепить на панели" };
                vec![(1, "Открыть".to_string(), true), (9, pin.to_string(), true)]
            }
            MenuTarget::Radio(id) => {
                let pin = if self.is_radio_pinned(id) { "Открепить от панели" } else { "Закрепить на панели" };
                let mut items = vec![(1, "Открыть".to_string(), true), (9, pin.to_string(), true)];
                if let Some(r) = self.find_saved_radio(id) {
                    items.push((11, format!("Пересобрать радио ({} тр.)", r.tracks.len()), true));
                }
                items
            }
        }
    }

    /// Цель контекстного меню для самой страницы открытого плейлиста
    /// (нужна, когда ПКМ нажата не по строке трека и под курсором нет хита).
    pub fn playlist_page_menu_target(&self) -> Option<MenuTarget> {
        if let View::Playlist { owner_uid, kind } = &self.view {
            if let Some(p) = self.find_playlist_meta(owner_uid, *kind) {
                return Some(MenuTarget::Playlist(p));
            }
        }
        if self.view == View::SpPlaylist {
            if let Some(p) = self.sp.playlists.get(self.sp_playlist_idx) {
                return Some(MenuTarget::SpPlaylist(p.id.clone()));
            }
        }
        None
    }

    /// Цель контекстного меню для страницы открытого микса.
    pub fn mix_page_menu_target(&self) -> Option<MenuTarget> {
        if let View::Mix(id) = &self.view {
            if self.mixes.iter().any(|m| &m.id == id) {
                return Some(MenuTarget::Mix(id.clone()));
            }
        }
        None
    }

    /// Цель контекстного меню для страницы открытого радио.
    pub fn radio_page_menu_target(&self) -> Option<MenuTarget> {
        if let View::Radio(id) = &self.view {
            if self.saved_radios.iter().any(|r| &r.seed.id == id) {
                return Some(MenuTarget::Radio(id.clone()));
            }
        }
        None
    }

    /// Executes a context-menu command for `target`.
    pub fn apply_menu_cmd(&mut self, cmd: u32, target: MenuTarget) {
        match target {
            MenuTarget::Track { track, tracks_ctx, index } => match cmd {
                1 => {
                    let src = Self::source_for(&self.view.clone());
                    self.play_list(tracks_ctx, index, false, src, self.view.clone());
                }
                2 => self.queue_item_play_next(&track),
                3 => self.queue_item_append(&track),
                4 => self.toggle_like(&track),
                5 if !track.artist_id.is_empty() => self.open_artist(track.artist_id.clone()),
                6 if !track.album_id.is_empty() => self.open_album(track.album_id.clone()),
                7 => self.copy_link(&track_url(&track.id)),
                8 => self.start_track_wave(&track.id, &track.title, &track.artist, &track.artist_id, true),
                10 => self.start_radio(track.clone()),
                _ => {}
            },
            MenuTarget::Card(card) => match cmd {
                1 => match card.clone() {
                    api::Card::Track(t) => self.queue_item_play_next(&t),
                    other => self.open_card(&other),
                },
                2 => {
                    if let api::Card::Track(t) = &card {
                        self.queue_item_play_next(t);
                    }
                }
                3 => {
                    if let api::Card::Track(t) = &card {
                        self.queue_item_append(t);
                    }
                }
                4 => {
                    if let api::Card::Track(t) = &card {
                        self.toggle_like(t);
                    }
                }
                5 => match &card {
                    api::Card::Album(a) if !a.artist_id.is_empty() => self.open_artist(a.artist_id.clone()),
                    _ => {}
                },
                7 => self.copy_link(&card_url(&card)),
                8 => {
                    if let api::Card::Track(t) = &card {
                        self.start_track_wave(&t.id, &t.title, &t.artist, &t.artist_id, true);
                    }
                }
                9 => {
                    if let api::Card::Playlist(p) = &card {
                        self.toggle_pin_playlist(&p.uid.clone(), p.kind);
                    }
                }
                10 => {
                    if let api::Card::Track(t) = &card {
                        self.start_radio(t.clone());
                    }
                }
                _ => {}
            },
            MenuTarget::Playlist(p) => match cmd {
                9 => self.toggle_pin_playlist(&p.uid, p.kind),
                7 => self.copy_link(&playlist_url(&p.uid, p.kind)),
                _ => {}
            },
            MenuTarget::SpPlaylist(id) => match cmd {
                1 => {
                    if let Some(idx) = self.sp.playlists.iter().position(|p| p.id == id) {
                        self.open_sp_playlist(idx);
                    }
                }
                9 => self.toggle_pin_sp_id(&id),
                7 => self.copy_link(&format!("https://open.spotify.com/playlist/{id}")),
                _ => {}
            },
            MenuTarget::Mix(id) => match cmd {
                1 => self.open_mix(id),
                9 => self.toggle_pin_mix(&id),
                _ => {}
            },
            MenuTarget::Radio(id) => match cmd {
                1 => self.open_radio(&id, false),
                9 => self.toggle_pin_radio(&id),
                11 => {
                    if let Some(seed) = self.find_saved_radio(&id).map(|r| r.seed) {
                        self.rebuild_radio(seed);
                    }
                }
                _ => {}
            },
        }
    }

    /// Copies `text` to the Windows clipboard (CF_UNICODETEXT).
    pub fn copy_to_clipboard(&self, text: &str) {
        let w = wide(text);
        let bytes = w.len() * 2;
        unsafe {
            if OpenClipboard(ptr::null_mut()) == 0 {
                return;
            }
            EmptyClipboard();
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if !mem.is_null() {
                let dst = GlobalLock(mem);
                if !dst.is_null() {
                    std::ptr::copy_nonoverlapping(w.as_ptr() as *const u8, dst as *mut u8, bytes);
                    GlobalUnlock(mem);
                    SetClipboardData(CF_UNICODETEXT, mem);
                }
            }
            CloseClipboard();
        }
    }

    pub fn copy_link(&mut self, url: &str) {
        self.copy_to_clipboard(url);
        self.status_text = "Ссылка скопирована".to_string();
    }

    // -- Listening history (spec 5.16) ---------------------------------------

    /// Ends the current play session: counts a play if 30 s or half of the
    /// track was heard, and persists the history if something changed.
    fn listen_finalize(&mut self) {
        if let Some(track) = self.listen_track.take() {
            self.listen_last_tick = None;
            if self.listen_session_ms > 0 {
                let st = listen::now_stamp();
                self.listen.finish_play(st.year, &track, self.listen_session_ms);
                self.listen_dirty = true;
            }
            self.listen_session_ms = 0;
            self.listen_save();
        }
    }

    fn listen_save(&mut self) {
        if !self.listen_dirty {
            return;
        }
        match self.listen.save_to(&self.listen_path) {
            Ok(()) => {
                self.listen_dirty = false;
                self.listen_saved = Instant::now();
            }
            Err(e) => append_log(&self.log_path, &format!("history save error: {e}")),
        }
    }

    /// Called from the 250 ms UI timer: while audio is really playing, accrues
    /// the wall-clock time since the previous tick (capped so a sleep/hang
    /// cannot add minutes). Persists with a ~2 s debounce.
    pub fn listen_tick(&mut self) {
        let now = Instant::now();
        self.snow_season = crate::snow::in_season(&crate::listen::now_stamp());
        let playing = self.want_playing
            && !self.paused
            && self.audio_playing
            && self.audio_active
            && self.listen_track.is_some();
        if playing {
            if let Some(last) = self.listen_last_tick {
                // Cap the step so a sleep/hang while "playing" cannot add minutes.
                let dt = now.duration_since(last).as_millis().min(1_500) as u64;
                if dt > 0 {
                    if let Some(track) = self.listen_track.clone() {
                        let st = listen::now_stamp();
                        self.listen.accrue(&st, &track, dt);
                        self.listen_session_ms = self.listen_session_ms.saturating_add(dt);
                        self.listen_dirty = true;
                        if self.listen_session_ms >= crate::rewards::MIN_TRACK_LISTEN_MS {
                            self.rewards_note_play(&track, &st, dt);
                        }
                    }
                }
            }
            self.listen_last_tick = Some(now);
        } else {
            self.listen_last_tick = None;
        }
        self.rewards_evaluate();
        self.maybe_auto_refresh_radios(crate::radios::wall_now_ms());
        self.maybe_sync_likes();
        if self.listen_dirty && self.listen_saved.elapsed().as_millis() >= 2_000 {
            self.listen_save();
        }
    }

    // -- Animations ---------------------------------------------------------

    /// Hover fade amount 0..=1 for `hit` (`HOVER_MS` to fade in, instant out).
    pub fn hover_amt(&self, hit: &widgets::Hit) -> f32 {
        if self.hover.as_ref() == Some(hit) {
            let elapsed = self.hover_since.map(|t| t.elapsed().as_secs_f32() * 1000.0);
            return anim::hover_amount(true, elapsed);
        }
        if let Some((old, at)) = &self.hover_left {
            if old.matches_hit(hit) {
                return anim::hover_leave_amount(at.elapsed().as_secs_f32() * 1000.0);
            }
        }
        0.0
    }

    /// Hover fade for a widget that may own nested child hit zones: every
    /// child under the cursor keeps its parent's fade running.
    pub fn hover_amt_group(&self, hit: &widgets::Hit) -> f32 {
        let target = HoverTarget::new(hit, hit.hover_group());
        if self.hover_target.as_ref() == Some(&target) {
            let elapsed = self.hover_since.map(|t| t.elapsed().as_secs_f32() * 1000.0);
            return anim::hover_amount(true, elapsed);
        }
        if let Some((old, at)) = &self.hover_left {
            if old == &target {
                return anim::hover_leave_amount(at.elapsed().as_secs_f32() * 1000.0);
            }
        }
        0.0
    }

    /// Видимость кнопки-шеврона панели: 1.0 пока курсор над панелью,
    /// плавно гаснет после ухода курсора с панели.
    pub fn sidebar_toggle_visibility(&self) -> f32 {
        if self.hover.as_ref().map(widgets::is_sidebar_hit).unwrap_or(false) {
            return 1.0;
        }
        if let Some((HoverTarget::Hit(h), at)) = &self.hover_left {
            if widgets::is_sidebar_hit(h) {
                return anim::hover_leave_amount(at.elapsed().as_secs_f32() * 1000.0);
            }
        }
        0.0
    }

    /// Сбрасывает наведение, сохраняя старую цель для плавного затухания.
    pub fn clear_hover(&mut self) {
        if let Some(old) = self.hover_target.take() {
            self.hover_left = Some((old, Instant::now()));
        }
        self.hover = None;
        self.hover_target = None;
        self.hover_since = None;
    }

    /// Мгновенный сброс наведения (для драгов и переходов без затухания).
    pub fn reset_hover(&mut self) {
        self.hover = None;
        self.hover_target = None;
        self.hover_since = None;
        self.hover_left = None;
    }

    /// Снег вообще должен идти: включён в настройках, зимний сезон и окно не в фоне.
    pub fn snow_visible(&self) -> bool {
        self.settings.snow && self.snow_season && !self.background
    }

    /// Тик снега из `TIMER_ANIM` (вызывается каждый кадр 16 мс, рисуем ~30 fps).
    fn snow_step(&mut self, hwnd: HWND) {
        if !self.snow_visible() {
            if self.snow_shown && !self.snow_hwnd.is_null() {
                unsafe {
                    ShowWindow(self.snow_hwnd, SW_HIDE);
                }
                self.snow_shown = false;
            }
            self.snow_last = None;
            self.snow_acc_ms = 0;
            return;
        }
        if self.snow_hwnd.is_null() {
            return;
        }
        let now = Instant::now();
        let dt_ms = self
            .snow_last
            .map(|t| now.duration_since(t).as_millis().min(100) as u64)
            .unwrap_or(16);
        self.snow_last = Some(now);
        self.snow.tick(dt_ms as f32 / 1000.0);
        self.snow_acc_ms += dt_ms;
        if self.snow_acc_ms >= snow_layer::SNOW_FRAME_MS || !self.snow_shown {
            self.snow_acc_ms = 0;
            if !self.snow_shown {
                unsafe {
                    ShowWindow(self.snow_hwnd, 4); // SW_SHOWNOACTIVATE
                }
                self.snow_shown = true;
            }
            snow_layer::present_snow(self, hwnd);
        }
    }

    /// Включает или выключает фоновремя для главного окна.
    fn set_background(&mut self, hwnd: HWND, on: bool) {
        if self.background == on {
            return;
        }
        self.background = on;
        if on {
            // Фоновый режим: окно снега прячем (TIMER_ANIM при этом останавливается).
            if !self.snow_hwnd.is_null() {
                unsafe {
                    ShowWindow(self.snow_hwnd, SW_HIDE);
                }
            }
            self.snow_shown = false;
            self.snow_last = None;
            self.snow_acc_ms = 0;
            // Прячем наведение и не копим догоняющие анимации во время скрытия.
            self.hover = None;
            self.hover_target = None;
            self.hover_since = None;
            self.hover_left = None;
            self.scrollbar_drag = None;
        } else {
            // При возвращении — мгновенно полный кадр без догоняющих скачков.
            self.hover = None;
            self.hover_target = None;
            self.hover_since = None;
            self.hover_left = None;
            self.wheel_accum = 0.0;
            self.scroll_visual = self.nav.scroll as f32;
            self.view_anim_started = None;
            self.queue_t = if self.queue_open { 1.0 } else { 0.0 };
            self.sidebar_visual = if self.settings.sidebar_collapsed {
                widgets::SIDEBAR_W_COLLAPSED as f32
            } else {
                widgets::SIDEBAR_W as f32
            };
            self.mini_dirty = false;
            self.anim_last = Instant::now();
        }
        if on {
            self.prefetch_inflight.clear();
        }
        self.sync_background_activity(hwnd, on && !self.mini_open);
        if !on {
            // Возобновляем префетч следующих треков, отложенный в фоне.
            self.prefetch_upcoming();
            unsafe {
                InvalidateRect(hwnd, std::ptr::null(), 1);
            }
        }
    }

    /// Усыпляет/будит анимационный таймер, анализатор спектра и точность таймеров Windows.
    fn sync_background_activity(&mut self, hwnd: HWND, pause: bool) {
        if self.background_paused == pause {
            return;
        }
        self.background_paused = pause;
        crate::audio_eq::set_background(pause);
        crate::workers::set_prepare_background(pause);
        let _ = self.tx_audio.send(AudioCmd::SetBackground(pause));
        unsafe {
            if pause {
                KillTimer(hwnd, TIMER_ANIM);
                timeEndPeriod(1);
            } else {
                SetTimer(hwnd, TIMER_ANIM, ANIM_MS, std::ptr::null_mut());
                timeBeginPeriod(1);
            }
        }
    }

    /// Обновляет состояние фонового режима по текущей видимости окна.
    fn update_background_state(&mut self, hwnd: HWND) {
        let (visible, iconic) = unsafe { (IsWindowVisible(hwnd) != 0, IsIconic(hwnd) != 0) };
        let hidden = main_is_hidden(visible, iconic);
        if self.background != hidden {
            self.set_background(hwnd, hidden);
        } else {
            let pause = background_needed(visible, iconic, self.mini_open);
            self.sync_background_activity(hwnd, pause);
        }
    }

    /// Vertical offset of the content while the view-change slide plays.
    pub fn view_slide_px(&self) -> i32 {
        match self.view_anim_started {
            None => 0,
            Some(t) => {
                let p = anim::progress(t.elapsed().as_secs_f32() * 1000.0, anim::VIEW_MS);
                if p >= 1.0 {
                    0
                } else {
                    ((1.0 - p) * 14.0 * theme::s(1, self.dpi) as f32).round() as i32
                }
            }
        }
    }

    /// Smoothed scroll offset used for painting (wheel scroll eases toward it).
    pub fn scroll_px(&self) -> i32 {
        self.scroll_visual.round() as i32
    }

    /// Position for the progress bar: MCI polls plus time elapsed since the poll.
    pub fn display_position_ms(&self) -> u64 {
        let elapsed = self.position_at.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0);
        anim::playback_position(self.position_ms, elapsed, self.length_ms, self.audio_playing, self.paused)
    }

    /// Тикает пружины мини-плеера: выдвижение диска и его раскрутку.
    /// Вызывается и в обычном режиме, и в фоне (главное окно скрыто).
    fn tick_mini(&mut self, dt: f32, like_active: bool, like_finished: bool) -> bool {
        if !self.mini_open {
            return false;
        }
        let mut mini_anim = self.viz.active || like_active || like_finished;
        let playing = self.want_playing && !self.paused;
        let dt_s = dt / 1000.0;
        let slide_target = if playing { 1.0 } else { 0.0 };
        let (slide, slide_vel) = anim::spring_settle(
            self.mini_slide,
            self.mini_slide_vel,
            slide_target,
            anim::MINI_SLIDE_LAMBDA,
            anim::MINI_SLIDE_SNAP,
            dt_s,
        );
        if slide != self.mini_slide || slide_vel != self.mini_slide_vel {
            self.mini_slide = slide;
            self.mini_slide_vel = slide_vel;
            mini_anim = true;
        }
        let spin_target = if playing { anim::MINI_SPIN_DEG_PER_MS } else { 0.0 };
        let spin_lambda = if playing { anim::MINI_SPIN_UP_LAMBDA } else { anim::MINI_SPIN_DOWN_LAMBDA };
        let (spin, spin_vel) = anim::spring_settle(
            self.mini_spin,
            self.mini_spin_vel,
            spin_target,
            spin_lambda,
            anim::MINI_SPIN_SNAP,
            dt_s,
        );
        if spin != self.mini_spin || spin_vel != self.mini_spin_vel {
            self.mini_spin = spin;
            self.mini_spin_vel = spin_vel;
            mini_anim = true;
        }
        if self.mini_spin > 0.0 {
            self.mini_angle = (self.mini_angle + dt * self.mini_spin) % 360.0;
            mini_anim = true;
        }
        mini_anim
    }

    /// Advances all time-based animations; returns what needs repainting.
    pub fn anim_tick(&mut self, now: Instant) -> AnimDirty {
        let dt = (now.duration_since(self.anim_last).as_secs_f32() * 1000.0).clamp(0.0, 100.0);
        self.anim_last = now;
        if self.background {
            // Главное окно не видно: тикаем только мини-плеер (если открыт)
            // и не трогаем анимации главного окна.
            let mut mini_dirty = false;
            if self.mini_open {
                let viz_ms = crate::audio_eq::now_ms();
                let viz_raw = crate::audio_eq::spectrum(viz_ms);
                self.viz = self.viz_auto.tick(dt, viz_raw, viz_ms);
                let mut like_active = false;
                let mut like_finished = false;
                if let Some((_, at)) = &self.like_pulse {
                    if at.elapsed().as_secs_f32() * 1000.0 < anim::LIKE_PULSE_MS {
                        like_active = true;
                    } else {
                        self.like_pulse = None;
                        like_finished = true;
                    }
                }
                mini_dirty = self.tick_mini(dt, like_active, like_finished)
                    || like_active
                    || like_finished
                    || self.viz.active;
            }
            self.mini_dirty = mini_dirty;
            return AnimDirty::None;
        }
        if self.login.is_some() {
            // The overlay only animates the «Получаем код…» spinner and hover fades.
            let phase = self.login.as_ref().map(|l| l.phase.clone());
            self.anim_last = now;
            if matches!(phase, Some(login::LoginPhase::Requesting)) {
                return AnimDirty::Full;
            }
            let hover_anim = match self.hover_since {
                Some(t) => {
                    if t.elapsed().as_secs_f32() * 1000.0 < anim::HOVER_MS {
                        true
                    } else {
                        self.hover_since = None;
                        false
                    }
                }
                None => false,
            };
            let leave_anim = match &self.hover_left {
                Some((_, at)) => {
                    if at.elapsed().as_secs_f32() * 1000.0 < anim::HOVER_MS {
                        true
                    } else {
                        self.hover_left = None;
                        false
                    }
                }
                None => false,
            };
            return if hover_anim || leave_anim { AnimDirty::Full } else { AnimDirty::None };
        }
        // Единый драйвер визуализаторов тикает всегда (мини, винил и бар).
        let viz_ms = crate::audio_eq::now_ms();
        let viz_raw = crate::audio_eq::spectrum(viz_ms);
        self.viz = self.viz_auto.tick(dt, viz_raw, viz_ms);
        let mut full = false;
        let mut content = false;
        let mut player_hover = false;
        let mut chrome = false;
        // Smooth wheel scrolling.
        let next_scroll = anim::smooth_to(self.scroll_visual, self.nav.scroll as f32, dt, anim::SCROLL_TAU_MS, 0.5);
        if (next_scroll - self.scroll_visual).abs() > f32::EPSILON {
            self.scroll_visual = next_scroll;
            content = true;
        }
        // Sidebar collapse/expand animation.
        let sb_target = if self.settings.sidebar_collapsed {
            widgets::SIDEBAR_W_COLLAPSED as f32
        } else {
            widgets::SIDEBAR_W as f32
        };
        let prev_sb = self.sidebar_visual;
        self.sidebar_visual = anim::smooth_to(self.sidebar_visual, sb_target, dt, 55.0, 0.2);
        if (self.sidebar_visual - prev_sb).abs() > 1e-4 {
            full = true;
        }
        // Queue panel slide.
        let qtarget = if self.queue_open { 1.0 } else { 0.0 };
        let next_q = anim::smooth_to(self.queue_t, qtarget, dt, anim::QUEUE_TAU_MS, 0.004);
        if (next_q - self.queue_t).abs() > f32::EPSILON {
            self.queue_t = next_q;
            full = true;
        }
        // Hover fade-in: repaint only the region of the hovered widget and
        // drop the start stamp once the fade has finished.
        if let Some(t) = self.hover_since {
            if t.elapsed().as_secs_f32() * 1000.0 < anim::HOVER_MS {
                match self.hover.as_ref().map(widgets::hover_region) {
                    Some(widgets::HoverRegion::Full) | None => full = true,
                    Some(widgets::HoverRegion::Chrome) => chrome = true,
                    Some(widgets::HoverRegion::Content) => content = true,
                    Some(widgets::HoverRegion::Player) => player_hover = true,
                }
            } else {
                self.hover_since = None;
            }
        }
        // Hover fade-out: the previous target fades for HOVER_MS and then
        // releases the timer; while the new target is hovered both run together.
        let mut drop_hover_left = false;
        if let Some((old, at)) = &self.hover_left {
            if at.elapsed().as_secs_f32() * 1000.0 < anim::HOVER_MS {
                match old.region() {
                    widgets::HoverRegion::Full => full = true,
                    widgets::HoverRegion::Chrome => chrome = true,
                    widgets::HoverRegion::Content => content = true,
                    widgets::HoverRegion::Player => player_hover = true,
                }
            } else {
                drop_hover_left = true;
            }
        }
        if drop_hover_left {
            self.hover_left = None;
        }
        // Плавное появление стрелок скинов тонарма (исчезновение мгновенное).
        if let Some(t) = self.vinyl_arm_ui_since {
            if t.elapsed().as_secs_f32() * 1000.0 >= anim::HOVER_MS {
                // Стрелки уже полностью видны (vinyl_arm_ui = true), таймеру
                // больше нечего анимировать.
                self.vinyl_arm_ui_since = None;
            } else if self.vinyl_arm_ui {
                full = true;
            }
        }
        // Плавное появление кнопки «Скины» у верхнего края вертушки.
        if let Some(t) = self.vinyl_skins_ui_since {
            if t.elapsed().as_secs_f32() * 1000.0 >= anim::HOVER_MS {
                self.vinyl_skins_ui_since = None;
            } else if self.vinyl_skins_ui {
                full = true;
            }
        }
        // Каталог тонармов: плавное открытие/закрытие поверх оверлея.
        let cat_target = if self.tonearm_catalog_open { 1.0 } else { 0.0 };
        if (self.tonearm_catalog_t - cat_target).abs() > 0.0005 {
            self.tonearm_catalog_t = anim::smooth_to(self.tonearm_catalog_t, cat_target, dt, 70.0, 0.001);
            if (self.tonearm_catalog_t - cat_target).abs() <= 0.001 {
                self.tonearm_catalog_t = cat_target;
            }
            full = true;
        }
        // View-change slide.
        if let Some(t) = self.view_anim_started {
            if t.elapsed().as_secs_f32() * 1000.0 >= anim::VIEW_MS {
                self.view_anim_started = None;
            } else {
                full = true;
            }
        }
        // Пульс сердца при лайке: 260 мс, последний кадр возвращает масштаб 1.0.
        let mut like_active = false;
        let mut like_finished = false;
        if let Some((_, at)) = &self.like_pulse {
            if at.elapsed().as_secs_f32() * 1000.0 < anim::LIKE_PULSE_MS {
                like_active = true;
            } else {
                self.like_pulse = None;
                like_finished = true;
            }
        }
        if like_active || like_finished {
            player_hover = true;
        }
        // Vinyl overlay zoom-in/out, disc rotation and tonearm swing; the mini
        // player drives its own spin/slide with critically damped springs below.
        let vinyl_overlay = self.vinyl_open || self.vinyl_t > 0.001;
        let mut arm_progress_anim = false;
        if vinyl_overlay || self.mini_open {
            let prev_t = self.vinyl_t;
            let mut vinyl_changed = false;
            if vinyl_overlay {
                let target = if self.vinyl_open { 1.0 } else { 0.0 };
                let step = (dt / 220.0).max(0.0);
                if self.vinyl_t < target {
                    self.vinyl_t = (self.vinyl_t + step).min(target);
                } else if self.vinyl_t > target {
                    self.vinyl_t = (self.vinyl_t - step).max(target);
                }
                if (self.vinyl_t - prev_t).abs() > 1e-5 {
                    vinyl_changed = true;
                }
            }
            let spinning = self.want_playing && self.audio_playing && !self.paused;
            if spinning {
                self.vinyl_angle = (self.vinyl_angle + dt * anim::VINYL_DEG_PER_MS) % 360.0;
                vinyl_changed = true;
            }
            // The tonearm stays on the record while a track is loaded/playing
            // (paused holds the stylus in place) and follows playback progress:
            // outer groove first, then closer to the centre groove by groove.
            let engaged = self.want_playing && self.audio_playing;
            let arm_target = if engaged { 1.0 } else { 0.0 };
            let prev_arm = self.vinyl_arm;
            self.vinyl_arm = anim::smooth_to(self.vinyl_arm, arm_target, dt, 110.0, 0.01);
            let progress = if self.length_ms > 0 {
                (self.display_position_ms() as f32 / self.length_ms as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let prev_progress = self.vinyl_progress;
            if self.vinyl_drag.is_none() {
                self.vinyl_progress = anim::smooth_to(self.vinyl_progress, progress, dt, 140.0, 0.0005);
            }
            let arm_moved = (self.vinyl_arm - prev_arm).abs() > 1e-4;
            let progress_moved = (self.vinyl_progress - prev_progress).abs() > 1e-4;
            if vinyl_overlay {
                // Пока винил открыт, кадры нужны только при реальном движении:
                // зум, вращение, тонарм, прогресс или затухающий визуализатор.
                // На паузе/в простое таймер замолкает и полных перерисовок нет.
                if vinyl_changed || arm_moved || progress_moved || self.viz.active {
                    full = true;
                }
            } else if self.mini_open && (arm_moved || progress_moved) {
                arm_progress_anim = true;
            }
        }
        // Мини-плеер тикает своими пружинами; главное окно не должно геренерировать
        // кадры плеера или всё окно из-за этого таймера 60 раз в секунду.
        let mini_anim = arm_progress_anim || self.tick_mini(dt, like_active, like_finished);
        self.mini_dirty = mini_anim;
        if full {
            AnimDirty::Full
        } else if chrome {
            // Pure chrome fade repaints sidebar/topbar directly; if content or
            // player fade runs at the same time, a full frame is simpler.
            if content || player_hover {
                AnimDirty::Full
            } else {
                AnimDirty::Chrome
            }
        } else if content && (player_hover || (self.audio_playing && !self.paused)) {
            AnimDirty::ContentAndPlayer
        } else if content {
            AnimDirty::Content
        } else if player_hover || (self.audio_playing && !self.paused) {
            AnimDirty::Player
        } else {
            AnimDirty::None
        }
    }

    // -- Playback -----------------------------------------------------------

    /// Starts the queue item at `idx`: prepares the file and asks the audio
    /// worker to play it once ready.
    pub fn start_at(&mut self, idx: usize) {
        let track = match self.queue.as_ref().and_then(|q| q.items.get(idx)) {
            Some(t) => t.clone(),
            None => return,
        };
        // A new track ends the previous play session (counts its plays).
        self.listen_finalize();
        self.listen_track = Some(track.clone());
        self.listen_session_ms = 0;
        self.listen_last_tick = None;
        self.play_gen = self.play_gen.wrapping_add(1);
        let gen = self.play_gen;
        self.wave_extend_advance = false;
        self.paused = false;
        self.want_playing = true;
        self.playing_item = Some(idx);
        self.status_text = "Загрузка…".to_string();
        self.audio_active = false;
        self.audio_playing = false;
        self.position_ms = 0;
        self.length_ms = 0;
        self.position_at = Some(Instant::now());
        self.vinyl_progress = 0.0;
        if self.view == View::Lyrics {
            self.load_lyrics_if_needed(&track);
        }
        if let Some(path) = crate::cached_track_path(&track.id) {
            // Fast path: the file is already on disk, so skip the preparation
            // thread entirely and start MCI right away.
            self.begin_playback(path);
        } else {
            // Start prefetching the upcoming tracks immediately so they are
            // ready by the time this track finishes.
            self.prefetch_upcoming();
            self.tx_prepare.play(gen, self.token.clone(), track);
            self.maybe_extend_wave();
        }
        // Last track of a finite queue: fetch similar tracks from rotor now so
        // they arrive before the track ends and playback never stops.
        self.maybe_continue_radio();
    }

    /// Shared playback start: hands `path` to the audio thread (preserving a
    /// paused state) and prefetches upcoming queue items.
    fn begin_playback(&mut self, path: String) {
        self.status_text.clear();
        self.consecutive_errors = 0;
        let _ = self.tx_audio.send(AudioCmd::Play(path));
        if self.paused {
            let _ = self.tx_audio.send(AudioCmd::Pause);
        }
        self.prefetch_upcoming();
        self.maybe_extend_wave();
    }

    /// Streaming start: plays the remote URL through MFPlay right away while
    /// the background thread caches the current track and prefetches upcoming
    /// queue items for instant local playback later.
    fn begin_stream(&mut self, url: String, current: Option<api::Track>) {
        self.consecutive_errors = 0;
        let _ = self.tx_audio.send(AudioCmd::PlayUrl(url));
        if self.paused {
            let _ = self.tx_audio.send(AudioCmd::Pause);
        }
        if let Some(t) = current {
            if self.prefetch_inflight.insert(t.id.clone()) {
                self.tx_prepare.prefetch(self.token.clone(), vec![t]);
            }
        }
        self.prefetch_upcoming();
        self.maybe_extend_wave();
    }

    fn stop_playback(&mut self) {
        self.listen_finalize();
        self.want_playing = false;
        self.playing_item = None;
        self.paused = false;
        self.audio_active = false;
        self.audio_playing = false;
        let _ = self.tx_audio.send(AudioCmd::Stop);
    }

    fn on_play_error(&mut self, e: &str) {
        self.status_text = format!("Ошибка: {e}");
        self.consecutive_errors = self.consecutive_errors.saturating_add(1);
        if self.consecutive_errors <= 3 {
            self.advance_auto();
        } else {
            self.listen_finalize();
            self.want_playing = false;
            self.playing_item = None;
            self.paused = false;
            self.audio_active = false;
            let _ = self.tx_audio.send(AudioCmd::Stop);
        }
    }

    fn advance_auto(&mut self) {
        let action = self.queue.as_mut().map(|q| q.next(true)).unwrap_or(NextAction::Stop);
        match action {
            NextAction::Play(idx) => self.start_at(idx),
            NextAction::WaveNeedBatch => self.extend_active_wave(true),
            NextAction::Stop => self.finish_or_continue(),
        }
    }

    fn next_manual(&mut self) {
        let action = self.queue.as_mut().map(|q| q.next(false)).unwrap_or(NextAction::Stop);
        match action {
            NextAction::Play(idx) => self.start_at(idx),
            NextAction::WaveNeedBatch => self.extend_active_wave(true),
            NextAction::Stop => self.finish_or_continue(),
        }
    }

    /// Queue ran out: any finite source continues as an infinite radio seeded
    /// by its last track; wave/vibe extend themselves and never reach here.
    fn finish_or_continue(&mut self) {
        if !self.continue_radio(true) {
            self.stop_playback();
        }
    }

    /// True for sources that have a finite track list and should flow into a
    /// similar-tracks radio when they end.
    fn radio_source(source: &Source) -> bool {
        !matches!(source, Source::Wave | Source::Vibe(_) | Source::Spotify | Source::SpotifyPlaylist)
    }

    fn radio_key(source: &Source) -> String {
        match source {
            Source::Playlist { owner_uid, kind } => format!("playlist:{owner_uid}:{kind}"),
            Source::Album(id) => format!("album:{id}"),
            Source::Artist(id) => format!("artist:{id}"),
            Source::Search => "search".to_string(),
            Source::Liked => "liked".to_string(),
            Source::Feed => "feed".to_string(),
            Source::Wave => "wave".to_string(),
            Source::Vibe(p) => format!("vibe:{p}"),
            Source::Mix(id) => format!("mix:{id}"),
            Source::Radio(id) => format!("radio:{id}"),
            Source::Spotify => "spotify".to_string(),
            Source::SpotifyPlaylist => "spotify:playlist".to_string(),
        }
    }

    /// Proactive hook called when a new track starts: if this is the last
    /// track of a finite queue, ask rotor for the next batch right away so it
    /// arrives before the track ends.
    fn maybe_continue_radio(&mut self) {
        if self.offline {
            return;
        }
        let Some(q) = self.queue.as_ref() else {
            return;
        };
        if q.repeat != Repeat::Off || !Self::radio_source(&q.source) {
            return;
        }
        if !q.order.is_empty() && q.pos + 1 < q.order.len() {
            return;
        }
        self.continue_radio(false);
    }

    /// Starts or resumes the radio continuation for the current queue.
    /// `wake` is true when playback has actually ended and waits for tracks;
    /// returns false when no continuation applies (or offline).
    fn continue_radio(&mut self, wake: bool) -> bool {
        if self.offline {
            return false;
        }
        let Some(q) = self.queue.as_ref() else {
            return false;
        };
        if !Self::radio_source(&q.source) {
            return false;
        }
        let Some(seed_track) = q.current().map(|t| t.id.clone()).filter(|s| !s.is_empty()) else {
            return false;
        };
        let key = Self::radio_key(&q.source);
        let same = self.radio.as_ref().map_or(false, |r| r.key == key);
        if !same {
            self.radio = Some(RadioContinuation {
                key,
                seed_track: seed_track.clone(),
                session_id: None,
                heard: Vec::new(),
                gen: 0,
                tries: 0,
                pending: false,
                wake: false,
            });
        }
        let st = self.radio.as_mut().expect("radio state was just created");
        if wake {
            st.wake = true;
        }
        if st.seed_track.is_empty() {
            st.seed_track = seed_track;
        }
        if st.pending {
            return true;
        }
        self.request_radio();
        true
    }

    /// Sends the next rotor request for the continuation: a new session
    /// seeded by `track:{id}` first, then `/tracks` on that same session with
    /// the already handed-out ids as the queue.
    fn request_radio(&mut self) {
        let (cmd, wake) = {
            let Some(st) = self.radio.as_mut() else {
                return;
            };
            st.gen = st.gen.wrapping_add(1).max(1);
            st.tries = st.tries.saturating_add(1);
            st.pending = true;
            let gen = st.gen | RADIO_GEN_BIT;
            let cmd = match &st.session_id {
                Some(sid) => net::NetCmd::VibeSessionTracks {
                    radio_session_id: sid.clone(),
                    queue: st.heard.clone(),
                    gen,
                },
                None => net::NetCmd::VibeSessionNew {
                    seeds: vec![format!("track:{}", st.seed_track)],
                    gen,
                },
            };
            (cmd, st.wake)
        };
        if wake {
            self.status_text = "Подбираю похожие треки…".to_string();
        }
        self.tx_net.submit(cmd);
    }

    fn on_radio_batch(&mut self, gen: u64, result: Result<api::SessionBatch, String>) {
        let Some(st) = self.radio.as_mut() else {
            return;
        };
        if !st.pending || st.gen != gen {
            return;
        }
        st.pending = false;
        let key = st.key.clone();
        let wake = st.wake;
        let same_source = self
            .queue
            .as_ref()
            .map(|q| Self::radio_source(&q.source) && Self::radio_key(&q.source) == key)
            .unwrap_or(false);
        if !same_source {
            return;
        }
        match result {
            Ok(batch) => {
                if !batch.radio_session_id.is_empty() {
                    if let Some(st) = self.radio.as_mut() {
                        st.session_id = Some(batch.radio_session_id.clone());
                    }
                }
                let mut fresh: Vec<api::Track> = Vec::new();
                if let Some(q) = self.queue.as_ref() {
                    for t in batch.tracks {
                        if t.id.is_empty()
                            || q.items.iter().any(|x| x.id == t.id)
                            || fresh.iter().any(|x| x.id == t.id)
                        {
                            continue;
                        }
                        fresh.push(t);
                    }
                }
                if !fresh.is_empty() {
                    let fresh_for_save = fresh.clone();
                    let radio_id: Option<String> = self.queue.as_ref().and_then(|q| match &q.source {
                        Source::Radio(id) => Some(id.clone()),
                        _ => None,
                    });
                    if let Some(st) = self.radio.as_mut() {
                        st.tries = 0;
                        st.wake = false;
                        st.heard.extend(fresh.iter().map(|t| t.id.clone()));
                    }
                    if let Some(q) = self.queue.as_mut() {
                        q.append_radio(fresh);
                    }
                    let same_view = self.queue_ctx.as_ref() == Some(&self.view);
                    if same_view {
                        if let Some(q) = self.queue.as_ref() {
                            self.rows = q.items.clone();
                        }
                    }
                    if let Some(rid) = radio_id {
                        self.extend_saved_radio(&rid, &fresh_for_save);
                    }
                    if wake {
                        self.status_text.clear();
                        self.advance_auto();
                    } else {
                        self.prefetch_upcoming();
                    }
                } else if self.radio.as_ref().map_or(false, |r| r.tries < 3) {
                    self.request_radio();
                } else if wake {
                    self.status_text = "Похожие треки закончились".to_string();
                    self.stop_playback();
                }
            }
            Err(e) => {
                if !self.offline && self.radio.as_ref().map_or(false, |r| r.tries < 2) {
                    if let Some(st) = self.radio.as_mut() {
                        st.session_id = None;
                    }
                    self.request_radio();
                } else if wake {
                    self.status_text = format!("Похожие треки: {e}");
                    self.stop_playback();
                }
            }
        }
    }

    fn prev_track(&mut self) {
        if self.position_ms > 3000 {
            self.seek_to(0);
            return;
        }
        if let Some(idx) = self.queue.as_mut().and_then(|q| q.prev()) {
            self.start_at(idx);
        }
    }

    fn toggle_play_pause(&mut self) {
        if self.want_playing && !self.paused {
            // Freeze the interpolated position so the bar stops where it was.
            self.position_ms = self.display_position_ms();
            self.position_at = Some(Instant::now());
            self.paused = true;
            let _ = self.tx_audio.send(AudioCmd::Pause);
        } else if self.want_playing && self.paused {
            self.position_at = Some(Instant::now());
            self.paused = false;
            let _ = self.tx_audio.send(AudioCmd::Resume);
        } else if self
            .queue
            .as_ref()
            .map(|q| q.is_wave() && q.current_pos().is_none())
            .unwrap_or(false)
        {
            // Очередь волны исчерпана удалением: дозапрашиваем порцию заново,
            // а не перезапускаем волну с первого трека.
            self.extend_active_wave(true);
        } else if let Some(q) = self.queue.as_ref() {
            let idx = q.current_item_index().unwrap_or(0);
            self.start_at(idx);
        } else if !self.rows.is_empty() {
            self.play_rows(0, false);
        }
    }

    fn source_for(view: &View) -> Source {
        match view {
            View::Collection => Source::Liked,
            View::Wave => Source::Wave,
            View::Playlist { owner_uid, kind } => Source::Playlist { owner_uid: owner_uid.clone(), kind: *kind },
            View::Mix(id) => Source::Mix(id.clone()),
            View::Radio(id) => Source::Radio(id.clone()),
            View::Search => Source::Search,
            View::Album(id) => Source::Album(id.clone()),
            View::Artist(id) => Source::Artist(id.clone()),
            View::SpPlaylist => Source::SpotifyPlaylist,
            _ => Source::Feed,
        }
    }

    /// Replaces the queue with the current screen's rows and starts at `start`.
    pub fn play_rows(&mut self, start: usize, shuffle: bool) {
        if self.rows.is_empty() {
            return;
        }
        let rows = self.rows.clone();
        let view = self.view.clone();
        let source = if view == View::Wave {
            match &self.vibe_prompt {
                Some(p) => Source::Vibe(p.clone()),
                None => Source::Wave,
            }
        } else {
            Self::source_for(&view)
        };
        self.saved_radio = match &source {
            Source::Radio(id) => Some(id.clone()),
            _ => None,
        };
        let mut st = self.rng_state;
        self.radio = None;
        let q = Queue::play_context(rows, start, source, shuffle, &mut |n| rand_below(&mut st, n));
        self.rng_state = st;
        let idx = q.current_item_index().unwrap_or(0);
        self.queue = Some(q);
        self.queue_ctx = Some(view);
        self.start_at(idx);
    }

    fn toggle_shuffle(&mut self) {
        let mut st = self.rng_state;
        if let Some(q) = self.queue.as_mut() {
            let on = !q.shuffle;
            q.set_shuffle(on, &mut |n| rand_below(&mut st, n));
        }
        self.rng_state = st;
    }

    fn cycle_repeat(&mut self) {
        if let Some(q) = self.queue.as_mut() {
            q.cycle_repeat();
        }
    }

    pub fn seek_to(&mut self, ms: u64) {
        let ms = if self.length_ms > 0 { ms.min(self.length_ms) } else { ms };
        let _ = self.tx_audio.send(AudioCmd::Seek(ms));
        self.position_ms = ms;
        self.position_at = Some(Instant::now());
    }

    pub fn set_volume(&mut self, v: u16) {
        let v = v.min(100);
        if self.volume != v {
            self.volume = v;
            let _ = self.tx_audio.send(AudioCmd::SetVolume(v));
            crate::save_volume(v);
        }
    }

    fn prefetch_upcoming(&mut self) {
        // Drop finished/failed or stale ids so the "preloaded ahead" counter
        // reflects the real queue and the set never grows unbounded.
        let queue_ids: HashSet<String> = self
            .queue
            .as_ref()
            .map(|q| q.items.iter().map(|t| t.id.clone()).collect())
            .unwrap_or_default();
        self.prefetch_inflight
            .retain(|id| queue_ids.contains(id) && crate::cached_track_path(id).is_none());
        let mut tracks: Vec<api::Track> = Vec::new();
        if let Some(q) = self.queue.as_ref() {
            for idx in q.planned(WAVE_EXTEND_TARGET) {
                if let Some(t) = q.items.get(idx) {
                    if crate::cached_track_path(&t.id).is_none() && self.prefetch_inflight.insert(t.id.clone()) {
                        tracks.push(t.clone());
                    }
                }
            }
        }
        if !tracks.is_empty() {
            self.tx_prepare.prefetch(self.token.clone(), tracks);
        }
    }

    /// Number of upcoming tracks after the current one that are already on
    /// disk or being downloaded by the background prefetch worker.
    fn preloaded_ahead(&self) -> usize {
        let Some(q) = self.queue.as_ref() else {
            return 0;
        };
        if q.order.is_empty() || q.pos >= q.order.len() {
            return 0;
        }
        count_preloaded_ahead(q, |t| {
            crate::cached_track_path(&t.id).is_some() || self.prefetch_inflight.contains(&t.id)
        })
    }

    /// «Моя волна» top-up: while a wave queue is playing, as soon as the
    /// number of preloaded upcoming tracks drops to `WAVE_AHEAD_MIN` (3) or
    /// fewer, request batches until `WAVE_EXTEND_TARGET` (4) new tracks are
    /// collected and append them without interrupting playback.
    fn maybe_extend_wave(&mut self) {
        if self.offline || !self.want_playing || self.playing_item.is_none() {
            return;
        }
        let is_wave = self
            .queue
            .as_ref()
            .map(|q| matches!(q.source, Source::Wave | Source::Vibe(_)))
            .unwrap_or(false);
        if !is_wave {
            return;
        }
        if matches!(self.wave_mode, WaveMode::Extend { .. })
            || matches!(self.vibe_mode, WaveMode::Extend { .. })
        {
            return;
        }
        if self.preloaded_ahead() > WAVE_AHEAD_MIN {
            return;
        }
        self.extend_active_wave(false);
    }

    /// Applies an event from a worker thread.
    pub fn handle_event(&mut self, ev: UiEvent) -> EventDirty {
        match ev {
            UiEvent::Net { epoch, ev: ne } => {
                if epoch != self.profile_epoch {
                    return EventDirty::None;
                }
                self.handle_net(ne);
                EventDirty::Full
            }
            UiEvent::Spotify(se) => {
                // Drop late events from an import/auth that started in the
                // Spotify profile after the user switched back to Yandex.
                if !crate::is_spotify_profile() {
                    return EventDirty::None;
                }
                self.handle_spotify_event(se);
                EventDirty::Full
            }
            UiEvent::Prepared { gen, track_id, result, play, cache_freed, stream_url } => {
                if let Some(freed) = cache_freed {
                    self.cache_bytes = self.cache_bytes.saturating_sub(freed);
                    self.cache_msg = Some(if freed > 0 {
                        format!("Очищено: {}", fmt_bytes(freed))
                    } else {
                        "Кеш уже пуст".to_string()
                    });
                    self.cache_bytes = crate::cache_stats().0;
                    return EventDirty::Full;
                }
                if !play {
                    return EventDirty::None;
                }
                let want_id = self
                    .queue
                    .as_ref()
                    .and_then(|q| q.current())
                    .map(|t| t.id.clone())
                    .unwrap_or_default();
                if !is_current_prepared(gen, self.play_gen, &track_id, &want_id) {
                    return EventDirty::None;
                }
                match result {
                    Ok(path) if !path.is_empty() => self.begin_playback(path),
                    Ok(_) => match stream_url {
                        Some(url) => {
                            let cur = self.queue.as_ref().and_then(|q| q.current()).cloned();
                            self.begin_stream(url, cur);
                        }
                        None => self.on_play_error("не удалось открыть трек"),
                    },
                    Err(e) => self.on_play_error(&e),
                }
                EventDirty::Full
            }
            UiEvent::AudioState { pos_ms, len_ms, mode } => {
                let prev_playing = self.audio_playing;
                let prev_cur = self
                    .queue
                    .as_ref()
                    .and_then(|q| q.current())
                    .map(|t| (t.id.clone(), t.duration_ms));
                let prev_view = self.view.clone();
                self.position_ms = pos_ms;
                if len_ms > 0 {
                    self.length_ms = len_ms;
                } else if self.length_ms == 0 {
                    // Remote streams occasionally open without MF_PD_DURATION;
                    // the catalog already knows the track length.
                    if let Some(t) = self.queue.as_ref().and_then(|q| q.current()) {
                        self.length_ms = t.duration_ms;
                    }
                }
                self.position_at = Some(Instant::now());
                if mode == "playing" {
                    self.audio_playing = true;
                    self.audio_active = true;
                    if self.status_text == "Загрузка…" {
                        self.status_text.clear();
                    }
                    self.maybe_extend_wave();
                } else if let Some(e) = mode.strip_prefix("error: ") {
                    self.audio_playing = false;
                    self.on_play_error(e);
                } else {
                    self.audio_playing = false;
                    if mode == "stopped" && self.audio_active && self.want_playing && !self.paused && self.length_ms > 0 {
                        self.audio_active = false;
                        self.advance_auto();
                    }
                }
                let cur = self
                    .queue
                    .as_ref()
                    .and_then(|q| q.current())
                    .map(|t| (t.id.clone(), t.duration_ms));
                let full = prev_playing != self.audio_playing
                    || prev_cur != cur
                    || prev_view != self.view
                    || mode.starts_with("error: ");
                if full {
                    EventDirty::Full
                } else {
                    // Plain position/length tick: seek bar, timers and the
                    // playing eq marks live in the player bar / content rows;
                    // the player must be repainted, the rest of the window not.
                    EventDirty::Player
                }
            }
            UiEvent::Cover { key, ok } => {
                self.covers.finish(&key, ok);
                if ok {
                    EventDirty::Full
                } else {
                    EventDirty::None
                }
            }
            UiEvent::LoginCode { gen, result } => {
                if gen != self.login_gen {
                    return EventDirty::None;
                }
                let Some(st) = self.login.as_mut() else { return EventDirty::None; };
                match result {
                    Ok(code) => st.accept_code(code),
                    Err(e) => st.fail(e),
                }
                EventDirty::Full
            }
            UiEvent::LoginDone { gen, result } => {
                if gen != self.login_gen {
                    return EventDirty::None;
                }
                match result {
                    Ok(ok) => self.finish_login(ok),
                    Err(e) => {
                        self.login_cancel = None;
                        if let Some(st) = self.login.as_mut() {
                            st.fail(e);
                        }
                    }
                }
                EventDirty::Full
            }
            UiEvent::Update(ue) => {
                self.handle_update_event(ue);
                EventDirty::Full
            }
            UiEvent::Import(ie) => {
                self.handle_import_event(ie);
                EventDirty::Full
            }
            UiEvent::RewardGenres { artist_id, genres } => {
                self.on_reward_genres(artist_id, genres);
                EventDirty::Full
            }
        }
    }

    /// Decoded cover bitmap handle for `cover_uri` at the smallest CDN bucket
    /// covering `device_px`; queues a download on first use and returns None
    /// while the image is not available yet.
    pub fn cover(&mut self, cover_uri: &str, device_px: i32) -> Option<usize> {
        let size = image::pick_size(device_px);
        self.covers.get(cover_uri, size, &self.tx_img)
    }

    /// Как `cover`, но просит у CDN бакет с запасом ×1.6 под даунскейл (резче края).
    pub fn cover_hq(&mut self, cover_uri: &str, device_px: i32) -> Option<usize> {
        let want = ((device_px.max(1) as f32) * 1.6).ceil() as i32;
        self.cover(cover_uri, want)
    }

    fn go(&mut self, v: View) {
        if let View::Playlist { owner_uid, kind } = &v {
            self.open_playlist(owner_uid.clone(), *kind);
            return;
        }
        if *self.nav.current() != v {
            self.nav.open(v);
            self.sync_view();
        } else {
            self.ensure_view();
        }
    }

    fn sync_view(&mut self) {
        let was_settings = self.view == View::Settings;
        self.view = self.nav.current().clone();
        // Content slides up briefly after every view change.
        self.view_anim_started = Some(Instant::now());
        self.scroll_visual = self.nav.scroll as f32;
        self.wheel_accum = 0.0;
        self.scrollbar_drag = None;
        self.scroll_info = None;
        if was_settings && self.view != View::Settings {
            self.settings_flush();
        }
        if self.vibe_panel_open && self.view != View::Wave {
            self.close_vibe_panel();
        }
        self.refresh_rows();
        self.ensure_view();
        self.persist_snapshot();
    }

    /// Side effects of arriving at a view (refresh likes, start the wave...).
    fn ensure_view(&mut self) {
        match self.view.clone() {
            View::Home => self.ensure_home(),
            View::Collection => self.ensure_collection(),
            View::Wave => self.ensure_wave(),
            View::Album(id) => self.ensure_album(&id),
            View::Artist(id) => self.ensure_artist(&id),
            View::Lyrics => {
                if let Some(t) = self.current_track() {
                    self.load_lyrics_if_needed(&t);
                }
            }
            View::Settings => self.ensure_settings(),
            _ => {}
        }
    }

    // -- Network: likes, playlists, wave ------------------------------------

    /// Requests the authoritative liked ids for the current account.
    fn reload_liked(&mut self) {
        if crate::is_spotify_profile() || self.uid.is_empty() {
            return;
        }
        self.likes_sync_inflight = false;
        self.submit_liked_ids(false);
    }

    /// Отправляет запрос списка лайков с очередным порядковым номером.
    fn submit_liked_ids(&mut self, sync: bool) {
        self.likes_seq = self.likes_seq.wrapping_add(1);
        self.tx_net.submit(net::NetCmd::LikedIds {
            uid: self.uid.clone(),
            reload_view: self.view == View::Collection,
            sync,
            seq: self.likes_seq,
        });
    }

    /// Можно ли сейчас отправить тихую сверку лайков.
    fn likes_sync_ready(&self) -> bool {
        if self.likes_sync_inflight
            || self.likes_toggle_pending > 0
            || self.login.is_some()
            || crate::is_spotify_profile()
            || self.uid.is_empty()
            || self.token.trim().is_empty()
        {
            return false;
        }
        if let Some(t) = self.likes_toggled_at {
            if t.elapsed().as_millis() < LIKES_SYNC_SETTLE_MS {
                return false;
            }
        }
        true
    }

    fn submit_likes_sync(&mut self) {
        self.likes_sync_last_ms = crate::radios::wall_now_ms();
        self.likes_sync_inflight = true;
        self.submit_liked_ids(true);
    }

    /// Фоновая сверка «Мне нравится» по таймеру: треки, добавленные или
    /// убранные в веб-версии / на другом устройстве, появляются сами.
    pub fn maybe_sync_likes(&mut self) {
        if !self.likes_sync_ready() {
            return;
        }
        let now = crate::radios::wall_now_ms();
        if now < self.likes_sync_retry_at_ms {
            return;
        }
        if now.saturating_sub(self.likes_sync_last_ms) < LIKES_SYNC_INTERVAL_MS {
            return;
        }
        self.submit_likes_sync();
    }

    /// Ускоряет сверку лайков после клика/возврата в окно: пользователь мог
    /// только что добавить трек в «Мне нравится» в другом месте.
    pub fn kick_likes_sync(&mut self) {
        if !self.likes_sync_ready() {
            return;
        }
        let now = crate::radios::wall_now_ms();
        if now < self.likes_sync_retry_at_ms {
            return;
        }
        if now.saturating_sub(self.likes_sync_last_ms) < LIKES_SYNC_KICK_MS {
            return;
        }
        self.submit_likes_sync();
    }

    fn request_playlist(&mut self, owner_uid: &str, kind: u64) {
        self.rows_gen = self.rows_gen.wrapping_add(1);
        let gen = self.rows_gen;
        let cached = self
            .weekly
            .as_ref()
            .and_then(|f| crate::weekly::find_playlist(f, owner_uid, kind))
            .cloned();
        if let Some(wp) = cached {
            self.loading = false;
            let v = View::Playlist { owner_uid: owner_uid.to_string(), kind };
            self.rows = wp.tracks.clone();
            self.rows_source = Some(v);
            self.playlist_meta = Some(api::Playlist {
                uid: owner_uid.to_string(),
                kind,
                title: wp.title.clone(),
                count: wp.tracks.len() as u64,
                cover_uri: wp.cover_uri.clone(),
                owner_login: "yandex".to_string(),
            });
            self.maybe_refresh_weekly(false);
            return;
        }
        self.loading = true;
        self.tx_net.submit(net::NetCmd::LoadPlaylist { owner_uid: owner_uid.to_string(), kind, gen });
    }

    /// Opens a playlist screen: shows snapshot rows immediately (if any) and
    /// asks the network for the fresh track list.
    /// Finds playlist metadata (title/cover/count) for `(owner_uid, kind)`
    /// anywhere the app has already received it: the current playlist, own
    /// playlists, collection playlists, home shelves or search results.
    pub(crate) fn find_playlist_meta(&self, owner_uid: &str, kind: u64) -> Option<api::Playlist> {
        let matches = |p: &&api::Playlist| p.uid == owner_uid && p.kind == kind;
        if let Some(p) = self.playlist_meta.as_ref().filter(|p| p.uid == owner_uid && p.kind == kind) {
            return Some(p.clone());
        }
        if let Some(p) = self.playlists.iter().find(matches) {
            return Some(p.clone());
        }
        if let Some(list) = &self.col_playlists {
            if let Some(p) = list.iter().find(|p| p.uid == owner_uid && p.kind == kind) {
                return Some(p.clone());
            }
        }
        for shelves in [&self.home_landing, &self.home_feed].into_iter().flatten() {
            for shelf in shelves {
                for card in &shelf.items {
                    if let api::Card::Playlist(p) = card {
                        if p.uid == owner_uid && p.kind == kind {
                            return Some(p.clone());
                        }
                    }
                }
            }
        }
        if let Some(r) = &self.search_results {
            if let Some(p) = r.playlists.iter().find(|p| p.uid == owner_uid && p.kind == kind) {
                return Some(p.clone());
            }
        }
        None
    }

    pub fn open_playlist(&mut self, owner_uid: String, kind: u64) {
        let v = View::Playlist { owner_uid: owner_uid.clone(), kind };
        if *self.nav.current() == v {
            return;
        }
        if let Some(meta) = self.find_playlist_meta(&owner_uid, kind) {
            self.playlist_meta = Some(meta);
        } else if self.playlist_meta.as_ref().map_or(true, |p| p.uid != owner_uid || p.kind != kind) {
            self.playlist_meta = None;
        }
        self.nav.open(v.clone());
        self.view = v;
        self.refresh_rows();
        self.request_playlist(&owner_uid, kind);
        self.persist_snapshot();
    }

    /// Optimistically toggles a like, saves the cache and asks the network.
    pub fn toggle_like(&mut self, track: &api::Track) {
        if track.id.is_empty() {
            return;
        }
        let on = crate::spotify::apply_local_like(&mut self.liked, &mut self.liked_order, &mut self.liked_tracks, track);
        self.like_pulse = Some((track.id.clone(), Instant::now()));
        let _ = store::save_likes_cache(&self.liked_order, &self.liked_tracks);
        if self.view == View::Collection {
            self.refresh_rows();
        }
        self.persist_snapshot();
        if crate::is_spotify_profile() {
            // Independent profiles: never send Yandex like requests from Spotify.
            if let Some(sp_id) = crate::spotify::find_sp_id_for_yandex(&self.sp, &track.id) {
                self.sp.liked_removed = crate::spotify::update_liked_removed(&sp_id, on);
                crate::spotify::spawn_set_liked_remote(sp_id, on, self.settings.spotify_client_id.clone());
            }
            return;
        }
        if !self.uid.is_empty() {
            self.likes_toggle_pending = self.likes_toggle_pending.saturating_add(1);
            self.likes_toggled_at = Some(Instant::now());
            self.tx_net.submit(net::NetCmd::ToggleLike { uid: self.uid.clone(), track: track.clone(), on });
        }
    }

    // -- Spotify profile & profile switching --------------------------------

    pub fn spotify_active(&self) -> bool {
        crate::is_spotify_profile()
    }

    pub fn toggle_pin_sp_id(&mut self, id: &str) {
        if id.is_empty() {
            return;
        }
        let list = &mut self.settings.pinned_spotify;
        if let Some(pos) = list.iter().position(|x| x == id) {
            list.remove(pos);
        } else {
            list.push(id.to_string());
        }
        self.settings_dirty = Some(Instant::now());
        self.settings_flush();
    }

    pub fn is_sp_pinned(&self, id: &str) -> bool {
        self.settings.pinned_spotify.iter().any(|x| x == id)
    }

    pub fn sp_login(&mut self) {
        if self.sp_auth_pending {
            return;
        }
        self.settings.spotify_client_id = self.spotify_client_field.text.trim().to_string();
        self.settings_dirty = Some(Instant::now());
        self.settings_flush();
        if self.settings.spotify_client_id.is_empty() {
            self.sp_status = Some("Укажите Client ID приложения Spotify".to_string());
            return;
        }
        self.sp_auth_pending = true;
        self.sp_status = Some("Открываю браузер для входа в Spotify…".to_string());
        let client_id = self.settings.spotify_client_id.clone();
        crate::spotify::spawn_auth(
            client_id,
            Arc::new(move |ev| post_event(UiEvent::Spotify(ev))),
        );
    }

    pub fn sp_import(&mut self) {
        if self.sp_importing.is_some() || self.sp_auth_pending {
            return;
        }
        if !crate::spotify::is_connected() {
            self.sp_status = Some("Сначала подключите Spotify".to_string());
            return;
        }
        self.settings.spotify_client_id = self.spotify_client_field.text.trim().to_string();
        self.settings_flush();
        self.sp_import_error = None;
        self.sp_status = Some("Импорт библиотеки Spotify…".to_string());
        self.sp_importing = Some(("Подготовка".to_string(), 0, 1));
        let token = self.token.clone();
        let client_id = self.settings.spotify_client_id.clone();
        crate::spotify::spawn_import(
            token,
            client_id,
            Arc::new(move |ev| post_event(UiEvent::Spotify(ev))),
        );
    }

    fn reload_profile_data(&mut self) {
        let (order, tracks) = store::load_likes_cache();
        self.liked_order = order;
        self.liked = self.liked_order.iter().cloned().collect();
        self.liked_tracks = tracks;
        self.liked_loaded = true;
        self.listen_path = store::listen_history_file();
        self.listen = listen::ListenLog::load_from(&self.listen_path);
        self.wave = WaveState::new(store::load_wave_seen());
        self.vibe_state = WaveState::new(store::load_vibe_seen());
        self.search_history = store::load_search_history();
        let mixes_file = crate::mixes::load_mixes();
        self.mixes_built_ms = mixes_file.as_ref().map(|f| f.built_ms).unwrap_or(0);
        self.mixes = mixes_file.as_ref().map(|f| f.mixes.clone()).unwrap_or_default();
        self.mixes_file = mixes_file;
        self.mixes_scroll = 0;
        self.sp = if crate::is_spotify_profile() { crate::spotify::load_state() } else { crate::spotify::SpState::default() };
        self.sp_liked_total = self.sp.status.as_ref().map(|s| s.liked_total).unwrap_or(self.sp.liked.len());
        if self.sp_liked_total == 0 && !self.sp.liked.is_empty() {
            self.sp_liked_total = self.sp.liked.len();
        }
        self.spotify_client_field = input::TextField::new(&self.settings.spotify_client_id);
    }

    pub fn switch_profile(&mut self, hwnd: HWND, to: &str) {
        let to = if to == crate::PROFILE_SPOTIFY { crate::PROFILE_SPOTIFY } else { crate::PROFILE_YANDEX };
        if to == crate::active_profile() {
            return;
        }
        self.settings_flush();
        self.persist_snapshot();
        let _ = store::save_settings(&self.settings);
        // Stop playback and invalidate every in-flight response of the old profile.
        self.listen_finalize();
        let _ = self.listen.save_to(&self.listen_path);
        self.stop_playback();
        self.play_gen = self.play_gen.wrapping_add(1);
        self.radio = None;
        self.saved_radio = None;
        self.radio_building = None;
        self.radio_auto_inflight = None;
        self.weekly_loading = false;
        self.weekly_gen = self.weekly_gen.wrapping_add(1);
        self.queue = None;
        self.queue_ctx = None;
        self.playing_item = None;
        self.position_ms = 0;
        self.length_ms = 0;
        self.position_at = None;
        self.queue_open = false;
        self.queue_t = 0.0;
        self.prefetch_inflight.clear();
        self.profile_epoch = self.tx_net.bump_epoch();
        self.likes_sync_inflight = false;
        self.likes_sync_last_ms = 0;
        self.likes_sync_retry_at_ms = 0;
        self.likes_toggle_pending = 0;
        self.likes_toggled_at = None;
        self.tx_audio.send(AudioCmd::Stop).ok();
        crate::set_active_profile(to);
        self.settings.profile = to.to_string();
        let _ = store::save_settings(&self.settings);
        // Clear all profile-bound state in memory.
        self.playlists.clear();
        self.liked_order.clear();
        self.liked.clear();
        self.liked_tracks.clear();
        self.liked_loaded = false;
        self.rows.clear();
        self.rows_source = None;
        self.rows_gen = self.rows_gen.wrapping_add(1);
        self.loading = false;
        self.status_text.clear();
        self.home_landing = None;
        self.home_feed = None;
        self.home_error = None;
        self.home_loading = false;
        self.home_feed_loading = false;
        self.shelf_off.clear();
        self.search_results = None;
        self.search_error = None;
        self.search_loading = false;
        self.search_query.clear();
        self.search_field.clear();
        self.col_albums = None;
        self.col_artists = None;
        self.col_playlists = None;
        self.col_error = None;
        self.col_loading = false;
        self.col_loading_tab = None;
        self.album_gen = self.album_gen.wrapping_add(1);
        self.album_data = None;
        self.album_loading = false;
        self.artist_gen = self.artist_gen.wrapping_add(1);
        self.artist_data = None;
        self.artist_loading = false;
        self.wave_mode = WaveMode::Idle;
        self.wave_extend_advance = false;
        self.wave_session = None;
        self.wave_queue.clear();
        self.wave_stage = 0;
        self.wave_wait = None;
        self.track_wave = None;
        self.playlists.clear();
        self.playlist_meta = None;
        self.vibe_status = None;
        self.vibe_planning = false;
        self.vibe_pending_prompt.clear();
        self.reset_vibe_state();
        self.close_vibe_panel();
        self.mixes.clear();
        self.mixes_file = None;
        self.mixes_built_ms = 0;
        self.mixes_building = false;
        self.mixes_gen = self.mixes_gen.wrapping_add(1);
        self.sp = crate::spotify::SpState::default();
        self.sp_status = None;
        self.sp_importing = None;
        self.sp_import_error = None;
        self.sp_liked_total = 0;
        self.sp_view_tracks.clear();
        self.sp_view_title.clear();
        self.sp_view_sub.clear();
        self.sp_view_source.clear();
        self.sp_playlist_idx = 0;
        self.sp_auth_pending = false;
        self.sp_client_rect = None;
        self.text_focus = TextFocus::None;
        self.text_edited_at = None;
        self.text_caret_on = true;
        self.reset_hover();
        self.snapshot = store::Snapshot { profile: to.to_string(), account: self.account.clone(), ..Default::default() };
        self.reload_profile_data();
        self.nav = Nav::new(View::Home);
        self.view = View::Home;
        self.view_anim_started = Some(Instant::now());
        self.refresh_rows();
        if crate::is_spotify_profile() {
            self.maybe_refresh_mixes(false);
        } else {
            self.initial_net();
        }
        self.persist_snapshot();
        if !hwnd.is_null() {
            unsafe {
                InvalidateRect(hwnd, ptr::null(), 1);
            }
        }
    }

    pub fn open_sp_playlist(&mut self, idx: usize) {
        let Some(pl) = self.sp.playlists.get(idx).cloned() else { return };
        let tracks = crate::spotify::resolve_playlist(&self.sp, idx);
        let available = tracks.len();
        let total = pl.tracks.len().max(pl.total as usize);
        self.sp_view_title = if pl.name.is_empty() { "Плейлист Spotify".to_string() } else { pl.name.clone() };
        let owner = if pl.owner_name.is_empty() { "Spotify".to_string() } else { pl.owner_name.clone() };
        self.sp_view_sub = format!("Spotify · {owner} · {available} из {total} доступно в Яндекс Музыке");
        self.sp_view_tracks = tracks;
        self.sp_playlist_idx = idx;
        self.sp_view_source = format!("spotify:playlist:{}", pl.id);
        if *self.nav.current() != View::SpPlaylist {
            self.nav.open(View::SpPlaylist);
            self.sync_view();
        } else {
            self.refresh_rows();
        }
    }

    pub fn play_sp_view(&mut self, start: usize, shuffle: bool) {
        if self.sp_view_tracks.is_empty() {
            return;
        }
        let tracks = self.sp_view_tracks.clone();
        self.play_list(tracks, start.min(self.sp_view_tracks.len().saturating_sub(1)), shuffle, Source::SpotifyPlaylist, View::SpPlaylist);
    }

    pub fn play_sp_liked(&mut self, shuffle: bool) {
        let tracks: Vec<api::Track> = self.liked_order.iter().filter_map(|id| self.liked_tracks.get(id).cloned()).collect();
        if tracks.is_empty() {
            return;
        }
        self.play_list(tracks, 0, shuffle, Source::Spotify, View::Collection);
    }

    /// Spotify top artists followed by followed artists, deduplicated by id.
    pub fn sp_artists(&self) -> Vec<crate::spotify::SpArtist> {
        let mut out = self.sp.top_artists.clone();
        for a in &self.sp.following {
            if !a.id.is_empty() && !out.iter().any(|x| x.id == a.id) {
                out.push(a.clone());
            }
        }
        out
    }

    pub fn open_sp_artist(&mut self, idx: usize) {
        let Some(a) = self.sp_artists().get(idx).cloned() else { return };
        let match_id = self.sp.artist_match.get(&a.id).and_then(|m| m.yandex_artist_id.clone());
        if let Some(id) = match_id.filter(|x| !x.is_empty()) {
            self.open_artist(id);
        } else {
            // Fallback: search the Yandex catalog by artist name.
            self.submit_search(&a.name);
        }
    }

    pub fn handle_spotify_event(&mut self, ev: crate::spotify::SpotifyEvent) {
        use crate::spotify::SpotifyEvent as S;
        match ev {
            S::AuthUrl(_) => {
                self.sp_auth_pending = true;
                self.sp_status = Some("Ожидаю подтверждение в браузере…".to_string());
            }
            S::AuthDone(result) => {
                self.sp_auth_pending = false;
                match result {
                    Ok(auth) => {
                        let who = if auth.display_name.is_empty() { auth.user_id.clone() } else { auth.display_name.clone() };
                        self.sp.auth = Some(auth.clone());
                        self.sp = crate::spotify::load_state();
                        self.sp_status = Some(format!("Spotify подключён: {who}"));
                        self.sp_import_error = None;
                    }
                    Err(e) => {
                        self.sp_status = Some(format!("Ошибка входа Spotify: {e}"));
                    }
                }
            }
            S::Progress { phase, done, total } => {
                self.sp_importing = Some((phase, done, total));
            }
            S::Done(status) => {
                self.sp_importing = None;
                self.sp_import_error = None;
                self.sp = crate::spotify::load_state();
                let (order, tracks) = crate::store::load_likes_cache();
                self.liked_order = order;
                self.liked = self.liked_order.iter().cloned().collect();
                self.liked_tracks = tracks;
                self.liked_loaded = true;
                self.sp_liked_total = status.liked_total;
                self.snapshot.liked_count = self.liked.len() as u64;
                self.sp_status = Some(format!("Импорт Spotify завершён: {} треков, совпало {}", status.liked_total, status.liked_matched));
                self.mixes_file = None;
                self.refresh_rows();
                self.persist_snapshot();
                self.maybe_refresh_mixes(true);
            }
            S::Error(e) => {
                self.sp_importing = None;
                self.sp_import_error = Some(e.clone());
                self.sp_status = Some(format!("Ошибка импорта Spotify: {e}"));
                append_log(&self.log_path, &format!("spotify import: {e}"));
            }
        }
    }

    /// Starts a fresh personal wave session: drops the old queue, any vibe plan
    /// and gathers batches.
    fn start_wave(&mut self, change_view: bool) {
        if change_view && *self.nav.current() != View::Wave {
            self.nav.open(View::Wave);
            self.view = View::Wave;
        }
        self.radio = None;
        self.wave_shake_artist = None;
        self.reset_vibe_state();
        self.wave_session = None;
        self.wave_queue.clear();
        self.wave_stage = 0;
        self.vibe_stage = 0;
        self.wave_wait = None;
        self.listen_finalize();
        let now = now_ms();
        let req = self.wave.refresh(now);
        let gen = req.gen;
        self.wave_mode = WaveMode::Collect { gen, collected: Vec::new(), ms: now, stage: 0 };
        self.wave_extend_advance = false;
        self.play_gen = self.play_gen.wrapping_add(1);
        self.want_playing = false;
        self.playing_item = None;
        self.paused = false;
        self.audio_active = false;
        self.audio_playing = false;
        let _ = self.tx_audio.send(AudioCmd::Stop);
        self.queue = None;
        self.queue_ctx = None;
        self.rows.clear();
        self.rows_source = Some(View::Wave);
        self.rows_gen = self.rows_gen.wrapping_add(1);
        self.loading = false;
        self.status_text = "Загружаю «Мою волну»…".to_string();
        self.submit_wave_session(req);
    }

    /// Запускает «Мою волну по треку»: та же сборка батчей, что у персональной
    /// волны, но rotor-сессия с сидом `track:{id}`.
    fn start_track_wave(&mut self, track_id: &str, title: &str, artist: &str, artist_id: &str, change_view: bool) {
        if track_id.trim().is_empty() {
            return;
        }
        if change_view && *self.nav.current() != View::Wave {
            self.nav.open(View::Wave);
            self.view = View::Wave;
        }
        self.radio = None;
        self.wave_shake_artist = None;
        self.reset_vibe_state();
        self.wave_session = None;
        self.wave_queue.clear();
        self.wave_stage = 0;
        self.vibe_stage = 0;
        self.wave_wait = None;
        self.track_wave = Some(TrackWaveInfo {
            track_id: track_id.to_string(),
            title: title.to_string(),
            artist: artist.to_string(),
            artist_id: artist_id.to_string(),
        });
        self.listen_finalize();
        let now = now_ms();
        let req = self.wave.refresh(now);
        let gen = req.gen;
        self.wave_mode = WaveMode::Collect { gen, collected: Vec::new(), ms: now, stage: 0 };
        self.wave_extend_advance = false;
        self.play_gen = self.play_gen.wrapping_add(1);
        self.want_playing = false;
        self.playing_item = None;
        self.paused = false;
        self.audio_active = false;
        self.audio_playing = false;
        let _ = self.tx_audio.send(AudioCmd::Stop);
        self.queue = None;
        self.queue_ctx = None;
        self.rows.clear();
        self.rows_source = Some(View::Wave);
        self.rows_gen = self.rows_gen.wrapping_add(1);
        self.loading = false;
        self.status_text = format!("Загружаю волну по треку «{title}»…");
        self.submit_wave_session(req);
    }

    /// Asks for one more wave batch when the queue has run out or when the
    /// preloaded ahead buffer drops to 3 tracks.
    fn wave_extend(&mut self) {
        let req = self.wave.next_fresh(now_ms());
        self.wave_mode = WaveMode::Extend { gen: req.gen, tries: 0, collected: Vec::new(), stage: self.wave_stage };
        self.submit_wave_session(req);
    }

    /// Добавляет сид направления «Встряхнуть», если он выбран.
    fn with_shake_seed(&self, seeds: Vec<String>) -> Vec<String> {
        add_shake_seed(seeds, self.wave_shake_artist.as_deref())
    }

    fn vibe_seeds_for(&self, stage: u8) -> Vec<String> {
        let base = vibe_seeds_base(&self.vibe_stations, self.vibe_mood.as_deref(), stage);
        self.with_shake_seed(base)
    }

    fn wave_seeds_for(&self, stage: u8) -> Vec<String> {
        let base = wave_seeds_base(self.track_wave.as_ref(), stage);
        self.with_shake_seed(base)
    }

    /// Кандидаты для «Встряхнуть»: топ любимых артистов из кэша лайков.
    fn shake_candidates(&self) -> Vec<u64> {
        let (order, tracks) = store::load_likes_cache();
        shake_candidates_from(&order, &tracks)
    }

    /// Общий сброс воспроизведения/очереди перед новой сборкой волны.
    fn reset_wave_playback(&mut self) {
        self.radio = None;
        self.listen_finalize();
        self.wave_extend_advance = false;
        self.play_gen = self.play_gen.wrapping_add(1);
        self.want_playing = false;
        self.playing_item = None;
        self.paused = false;
        self.audio_active = false;
        self.audio_playing = false;
        let _ = self.tx_audio.send(AudioCmd::Stop);
        self.queue = None;
        self.queue_ctx = None;
        self.rows.clear();
        self.rows_source = Some(View::Wave);
        self.rows_gen = self.rows_gen.wrapping_add(1);
        self.loading = false;
    }

    /// «Встряхнуть волну»: выбирает новое направление (следующий любимый
    /// артист), сохраняет план вайба и историю показанного, перезапускает сбор.
    fn shake_active_wave(&mut self) {
        let is_vibe = self.vibe_prompt.is_some()
            || self.queue.as_ref().map(|q| matches!(q.source, Source::Vibe(_))).unwrap_or(false);
        let mut skip: Vec<u64> = Vec::new();
        if let Some(t) = self.current_track() {
            if let Ok(id) = t.artist_id.trim().parse::<u64>() {
                skip.push(id);
            }
        }
        if let Some(prev) = self
            .wave_shake_artist
            .as_deref()
            .and_then(|a| a.strip_prefix("artist:"))
            .and_then(|s| s.parse::<u64>().ok())
        {
            if !skip.contains(&prev) {
                skip.push(prev);
            }
        }
        let cands = self.shake_candidates();
        let chosen = next_shake_artist(&cands, self.wave_shake_pos, &skip);
        self.wave_shake_artist = chosen.map(|(_, id)| format!("artist:{id}"));
        if let Some((p, _)) = chosen {
            self.wave_shake_pos = p;
        }
        self.reset_wave_playback();
        let now = now_ms();
        if is_vibe {
            // План вайба (промпт, название, станции, настроение, заметка)
            // сохраняется; меняются только направление и сессия ротора.
            self.vibe_session = None;
            self.vibe_queue.clear();
            self.vibe_stage = WAVE_STAGE_WIDEN;
            self.track_wave = None;
            self.wave_wait = None;
            self.vibe_status = None;
            self.loading = true;
            let req = self.vibe_state.refresh(now);
            let gen = req.gen;
            self.vibe_mode = WaveMode::Collect { gen, collected: Vec::new(), ms: now, stage: WAVE_STAGE_WIDEN };
            self.status_text = "Встряхиваю волну…".to_string();
            self.sync_vibe_snapshot();
            self.persist_snapshot();
            self.submit_vibe_wave(req);
        } else {
            self.wave_session = None;
            self.wave_queue.clear();
            self.wave_stage = WAVE_STAGE_WIDEN;
            self.wave_wait = None;
            let req = self.wave.refresh(now);
            let gen = req.gen;
            self.wave_mode = WaveMode::Collect { gen, collected: Vec::new(), ms: now, stage: WAVE_STAGE_WIDEN };
            self.status_text = "Встряхиваю волну…".to_string();
            self.submit_wave_session(req);
        }
    }

    /// One rotor-session request for the personal wave / wave-by-track.
    /// `gen` carries no VIBE/RADIO bits: `VibeSession` returns to on_wave_session_batch.
    fn submit_wave_session(&mut self, req: crate::player::WaveReq) {
        let gen = req.gen;
        if let Some(sid) = self.wave_session.clone() {
            let queue = self.wave_queue.clone();
            self.tx_net.submit(net::NetCmd::VibeSessionTracks { radio_session_id: sid, queue, gen });
        } else {
            let seeds = self.wave_seeds_for(self.wave_stage);
            self.tx_net.submit(net::NetCmd::VibeSessionNew { seeds, gen });
        }
    }

    // -- Stage 7: «Волна по настроению» (spec 5.15) --------------------------

    /// Expands the inline vibe panel. `prefill` replaces the current text; None
    /// keeps the last prompt (or the last typed text). Refuses to open until the
    /// AI endpoint, model and key are filled in the Settings screen; then leaves
    /// a hint under the strip pointing to the Settings screen.
    pub fn open_vibe_panel(&mut self, prefill: Option<&str>) -> bool {
        if !ai_wave_ready(&self.settings.ai_wave) {
            self.vibe_panel_msg =
                Some("Укажите адрес API, модель и ключ ИИ в «Настройках» — открыть настройки".to_string());
            if self.vibe_panel_open {
                self.close_vibe_panel();
            }
            return false;
        }
        let text = match prefill {
            Some(t) => t.to_string(),
            None if !self.vibe_input.is_empty() => self.vibe_input.clone(),
            None => self.vibe_prompt.clone().unwrap_or_default(),
        };
        self.vibe_input = text.clone();
        self.vibe_panel_open = true;
        self.vibe_panel_msg = None;
        self.vibe_ai = true;
        self.vibe_status = None;
        if !self.vibe_edit.is_null() {
            let w = wide(&text);
            unsafe {
                SetWindowTextW(self.vibe_edit, w.as_ptr());
            }
            place_vibe_edit(self);
            unsafe {
                ShowWindow(self.vibe_edit, SW_SHOWNA);
                SetFocus(self.vibe_edit);
            }
        }
        true
    }

    /// Expands or collapses the inline vibe panel (strip click).
    pub fn toggle_vibe_panel(&mut self) {
        if self.vibe_panel_open {
            self.close_vibe_panel();
        } else {
            self.open_vibe_panel(None);
        }
    }

    /// Moves the preset browser by `dir` rows (up/down arrows).
    pub fn vibe_scroll_by(&mut self, dir: i32) {
        let tab = self.vibe_tab.min(widgets::VIBE_TABS.len() - 1);
        let n = widgets::VIBE_PRESETS[tab].len();
        self.vibe_scroll = clamp_preset_scroll(self.vibe_scroll, dir, n, widgets::VIBE_CARD_COLS);
    }

    /// Collapses the inline vibe panel, keeping the typed text.
    pub fn close_vibe_panel(&mut self) {
        if !self.vibe_edit.is_null() {
            self.vibe_input = edit_text(self.vibe_edit);
        }
        self.vibe_panel_open = false;
        place_vibe_edit(self);
        let main = HWND_MAIN.load(Ordering::SeqCst) as HWND;
        if !main.is_null() {
            unsafe {
                SetFocus(main);
                InvalidateRect(main, ptr::null(), 0);
            }
        }
    }

    /// Current text of the vibe input (the native EDIT when it exists).
    pub fn vibe_text(&self) -> String {
        if self.vibe_edit.is_null() {
            self.vibe_input.clone()
        } else {
            edit_text(self.vibe_edit)
        }
    }

    /// Submits a vibe prompt: plans with the LLM (when enabled and toggled on)
    /// or with the rule planner, then starts collecting the vibe wave.
    pub fn submit_vibe_prompt(&mut self, text: &str) {
        let prompt = text.trim().to_string();
        if prompt.is_empty() {
            if self.vibe_panel_open {
                self.vibe_panel_msg =
                    Some("Опишите настроение, жанр, ситуацию или активность".to_string());
            } else {
                self.vibe_status = Some("Опишите настроение или вайб".to_string());
            }
            return;
        }
        self.vibe_panel_msg = None;
        if self.vibe_panel_open {
            self.close_vibe_panel();
        }
        self.vibe_input = prompt.clone();
        self.rewards.vibe_runs = self.rewards.vibe_runs.saturating_add(1);
        self.rewards_evaluate();
        self.rewards_save();
        if self.settings.ai_wave.enabled && self.vibe_ai {
            self.vibe_planning = true;
            self.vibe_plan_gen = self.vibe_plan_gen.wrapping_add(1);
            let gen = self.vibe_plan_gen;
            self.vibe_pending_prompt = prompt.clone();
            self.vibe_status = None;
            self.status_text = "Собираем волну…".to_string();
            self.go(View::Wave);
            self.tx_net.submit(net::NetCmd::AiWavePlan {
                prompt,
                gen,
                ai: self.settings.ai_wave.clone(),
            });
            return;
        }
        let plan = wave_plan::WavePlanner::plan(&wave_plan::RulePlanner, &prompt);
        self.start_vibe(plan, None);
    }

    /// Starts a vibe wave from a plan: resets the queue and asks the first
    /// batch of the first station.
    pub fn start_vibe(&mut self, plan: wave_plan::WavePlan, note: Option<String>) {
        let prompt = if plan.prompt.trim().is_empty() {
            self.vibe_pending_prompt.clone()
        } else {
            plan.prompt.trim().to_string()
        };
        let title = if plan.title.trim().is_empty() {
            prompt.chars().take(wave_plan::MAX_TITLE_CHARS).collect::<String>()
        } else {
            plan.title.trim().to_string()
        };
        self.vibe_prompt = Some(prompt.clone());
        self.track_wave = None;
        self.vibe_title = title;
        self.vibe_stations = sanitize_vibe_stations(&plan.stations);
        self.vibe_mood = plan.mood.as_deref().and_then(wave_plan::allowed_mood).map(str::to_string);
        self.vibe_session = None;
        self.vibe_queue.clear();
        self.vibe_stage = 0;
        self.wave_stage = 0;
        self.wave_wait = None;
        self.wave_shake_artist = None;
        self.radio = None;
        self.vibe_note = note.or(plan.note);
        self.vibe_station_idx = 0;
        self.vibe_planning = false;
        self.vibe_status = None;
        self.vibe_input = prompt;
        if *self.nav.current() != View::Wave {
            self.nav.open(View::Wave);
        }
        self.view = View::Wave;
        self.listen_finalize();
        self.play_gen = self.play_gen.wrapping_add(1);
        self.want_playing = false;
        self.playing_item = None;
        self.paused = false;
        self.audio_active = false;
        self.audio_playing = false;
        let _ = self.tx_audio.send(AudioCmd::Stop);
        self.queue = None;
        self.queue_ctx = None;
        self.rows.clear();
        self.rows_source = Some(View::Wave);
        self.rows_gen = self.rows_gen.wrapping_add(1);
        self.loading = true;
        let now = now_ms();
        let req = self.vibe_state.refresh(now);
        let gen = req.gen;
        self.vibe_mode = WaveMode::Collect { gen, collected: Vec::new(), ms: now, stage: 0 };
        self.status_text = "Собираем волну…".to_string();
        self.sync_vibe_snapshot();
        self.persist_snapshot();
        self.submit_vibe_wave(req);
    }

    /// Forgets the vibe plan (used when the personal wave starts instead).
    fn reset_vibe_state(&mut self) {
        self.track_wave = None;
        self.wave_shake_artist = None;
        self.vibe_prompt = None;
        self.vibe_title.clear();
        self.vibe_stations.clear();
        self.vibe_mood = None;
        self.vibe_session = None;
        self.vibe_queue.clear();
        self.vibe_stage = 0;
        self.vibe_note = None;
        self.vibe_station_idx = 0;
        self.vibe_status = None;
        self.vibe_panel_msg = None;
        self.vibe_planning = false;
        self.vibe_mode = WaveMode::Idle;
        self.wave_extend_advance = false;
        self.wave_wait = None;
        self.snapshot.vibe = None;
        if self.vibe_panel_open {
            self.close_vibe_panel();
        }
    }

    /// Sends one rotor session request for the vibe (gen carries VIBE_GEN_BIT).
    /// A new session is opened until the server hands out a radioSessionId;
    /// afterwards batches come from `/rotor/session/{id}/tracks`, which accounts
    /// mood settings and the already-heard queue on the server side.
    fn submit_vibe_wave(&mut self, req: crate::player::WaveReq) {
        let gen = req.gen | VIBE_GEN_BIT;
        if let Some(sid) = self.vibe_session.clone() {
            let queue = self.vibe_queue.clone();
            self.tx_net.submit(net::NetCmd::VibeSessionTracks { radio_session_id: sid, queue, gen });
        } else {
            let seeds = self.vibe_seeds_for(self.vibe_stage);
            self.tx_net.submit(net::NetCmd::VibeSessionNew { seeds, gen });
        }
    }

    /// Asks for one more vibe batch (next station, fresh rotor queue id).
    fn vibe_extend(&mut self) {
        let req = self.vibe_state.next_fresh(now_ms());
        self.vibe_mode = WaveMode::Extend { gen: req.gen, tries: 0, collected: Vec::new(), stage: self.vibe_stage };
        self.submit_vibe_wave(req);
    }

    /// NextAction::WaveNeedBatch / proactive top-up handler: vibe queues
    /// extend via the vibe state machine, the personal wave via the wave one.
    /// `advance` is true when playback ran out of tracks (the appended batch
    /// must start playing); false for the proactive top-up while a track is
    /// still playing.
    fn extend_active_wave(&mut self, advance: bool) {
        if advance {
            self.wave_extend_advance = true;
        }
        let is_vibe = self
            .queue
            .as_ref()
            .map(|q| matches!(q.source, Source::Vibe(_)))
            .unwrap_or(false);
        if is_vibe {
            if matches!(self.vibe_mode, WaveMode::Extend { .. }) {
                return;
            }
            self.vibe_extend();
        } else {
            if matches!(self.wave_mode, WaveMode::Extend { .. }) {
                return;
            }
            self.wave_extend();
        }
    }

    /// Retries a wave round deferred by `RoundStep::Wait` once its timer fires.
    fn resume_waiting_wave(&mut self, kind: WaveWait) {
        let now = now_ms();
        match kind {
            WaveWait::VibeCollect => {
                if self.vibe_prompt.is_none() || !matches!(self.rows_source, Some(View::Wave)) {
                    return;
                }
                let req = self.vibe_state.refresh(now);
                self.loading = true;
                self.vibe_mode = WaveMode::Collect { gen: req.gen, collected: Vec::new(), ms: now, stage: self.vibe_stage };
                self.status_text = "Собираем волну…".to_string();
                self.submit_vibe_wave(req);
            }
            WaveWait::WaveCollect => {
                if !matches!(self.rows_source, Some(View::Wave)) || matches!(self.queue_ctx, Some(View::Wave)) {
                    return;
                }
                let req = self.wave.refresh(now);
                self.wave_mode = WaveMode::Collect { gen: req.gen, collected: Vec::new(), ms: now, stage: self.wave_stage };
                self.status_text = match &self.track_wave {
                    Some(tw) => format!("Загружаю волну по треку «{}»…", tw.title),
                    None => "Загружаю «Мою волну»…".to_string(),
                };
                self.submit_wave_session(req);
            }
            WaveWait::VibeExtend | WaveWait::WaveExtend => {
                let wave_ctx = matches!((&self.queue, &self.queue_ctx), (Some(_), Some(View::Wave)));
                if !wave_ctx || (!self.want_playing && self.playing_item.is_some()) {
                    return;
                }
                self.extend_active_wave(self.playing_item.is_none());
            }
        }
    }

    fn sync_vibe_snapshot(&mut self) {
        if let Some(prompt) = self.vibe_prompt.clone() {
            let mut tracks: Vec<api::Track> = match (&self.queue, &self.queue_ctx) {
                (Some(q), Some(ctx)) if *ctx == View::Wave && matches!(q.source, Source::Vibe(_)) => {
                    q.items.clone()
                }
                _ => self.rows.clone(),
            };
            tracks.truncate(store::VIBE_TRACKS_CAP);
            self.snapshot.vibe = Some(store::VibeSnapshot {
                prompt,
                title: self.vibe_title.clone(),
                stations: self.vibe_stations.clone(),
                mood: self.vibe_mood.clone(),
                tracks,
            });
        } else {
            self.snapshot.vibe = None;
        }
    }

    fn current_vibe_plan(&self) -> wave_plan::WavePlan {
        let prompt = self.vibe_prompt.clone().unwrap_or_default();
        let title = if self.vibe_title.is_empty() {
            prompt.chars().take(wave_plan::MAX_TITLE_CHARS).collect()
        } else {
            self.vibe_title.clone()
        };
        wave_plan::WavePlan {
            title,
            prompt,
            stations: self.vibe_stations.clone(),
            mood: self.vibe_mood.clone(),
            fallback: false,
            note: None,
        }
    }

    /// Restarts the current vibe with the same prompt and stations.
    pub fn restart_vibe(&mut self) {
        if self.vibe_prompt.is_none() {
            return;
        }
        let plan = self.current_vibe_plan();
        let note = self.vibe_note.clone();
        self.start_vibe(plan, note);
    }

    /// Restores a vibe saved in the snapshot: with tracks it only rebuilds the
    /// queue (no autoplay); an empty saved vibe re-collects from the plan.
    fn restore_vibe(&mut self, vb: store::VibeSnapshot) {
        let prompt = if vb.prompt.trim().is_empty() {
            vb.title.trim().to_string()
        } else {
            vb.prompt.trim().to_string()
        };
        if prompt.is_empty() {
            self.snapshot.vibe = None;
            return;
        }
        self.vibe_prompt = Some(prompt.clone());
        self.vibe_title = if vb.title.trim().is_empty() {
            prompt.chars().take(wave_plan::MAX_TITLE_CHARS).collect()
        } else {
            vb.title.trim().to_string()
        };
        self.vibe_stations = sanitize_vibe_stations(&vb.stations);
        self.vibe_mood = vb.mood.as_deref().and_then(wave_plan::allowed_mood).map(str::to_string);
        self.vibe_session = None;
        self.vibe_queue.clear();
        self.vibe_stage = 0;
        self.wave_stage = 0;
        self.wave_wait = None;
        self.vibe_note = None;
        self.vibe_input = prompt.clone();
        self.vibe_station_idx = 0;
        self.vibe_mode = WaveMode::Idle;
        let tracks: Vec<api::Track> = vb
            .tracks
            .into_iter()
            .filter(|t| !t.id.is_empty())
            .take(store::VIBE_TRACKS_CAP)
            .collect();
        if tracks.is_empty() {
            let plan = self.current_vibe_plan();
            self.start_vibe(plan, None);
            return;
        }
        self.rows = tracks.clone();
        self.rows_source = Some(View::Wave);
        self.rows_gen = self.rows_gen.wrapping_add(1);
        self.queue = Some(Queue::new(tracks, Source::Vibe(prompt)));
        self.queue_ctx = Some(View::Wave);
        self.loading = false;
    }

    /// Side effects of opening the Wave screen: restores the saved vibe when
    /// there is one, otherwise starts the personal wave.
    fn ensure_wave(&mut self) {
        if self.vibe_planning {
            return;
        }
        if matches!((&self.queue, &self.queue_ctx), (Some(_), Some(ctx)) if *ctx == View::Wave) {
            return;
        }
        if !matches!(self.vibe_mode, WaveMode::Idle) || !matches!(self.wave_mode, WaveMode::Idle) {
            return;
        }
        if let Some(tw) = self.track_wave.clone() {
            self.start_track_wave(&tw.track_id, &tw.title, &tw.artist, &tw.artist_id, false);
            return;
        }
        if self.vibe_prompt.is_none() {
            if let Some(vb) = self.snapshot.vibe.clone() {
                self.restore_vibe(vb);
                return;
            }
        } else if self.queue.is_none() && self.rows.is_empty() {
            let plan = self.current_vibe_plan();
            let note = self.vibe_note.clone();
            self.start_vibe(plan, note);
            return;
        }
        self.start_wave(false);
    }

    fn on_ai_plan(&mut self, gen: u64, result: Result<wave_plan::WavePlan, String>) {
        if !crate::player::accept_gen(gen, self.vibe_plan_gen) || !self.vibe_planning {
            return;
        }
        self.vibe_planning = false;
        match result {
            Ok(plan) => self.start_vibe(plan, None),
            Err(e) => {
                append_log(&self.log_path, &format!("ai wave fallback: {e}"));
                let prompt = self.vibe_pending_prompt.clone();
                let plan = wave_plan::WavePlanner::plan(&wave_plan::RulePlanner, &prompt);
                self.start_vibe(plan, Some("ИИ недоступен — собрано правилами".to_string()));
            }
        }
    }

    fn on_vibe_batch(&mut self, gen: u64, result: Result<api::SessionBatch, String>) {
        if !crate::player::accept_gen(gen, self.vibe_state.gen) {
            return;
        }
        match result {
            Err(e) => {
                if matches!(self.vibe_mode, WaveMode::Collect { .. }) {
                    self.offline = true;
                }
                self.vibe_mode = WaveMode::Idle;
                self.wave_extend_advance = false;
                self.loading = false;
                self.vibe_status = Some(format!("Волна: {e}"));
                self.status_text = format!("Волна: {e}");
            }
            Ok(batch) => {
                if !batch.radio_session_id.is_empty() {
                    self.vibe_session = Some(batch.radio_session_id.clone());
                }
                self.vibe_state.remember_batch(&batch.batch_id);
                if batch.unknown_session {
                    // The server forgot the session (only the latest one lives):
                    // drop it so the next request opens a fresh session.
                    self.vibe_session = None;
                    self.vibe_queue.clear();
                }
                let mode = std::mem::replace(&mut self.vibe_mode, WaveMode::Idle);
                match mode {
                    WaveMode::Idle => {}
                    WaveMode::Collect { gen: _, mut collected, ms, stage } => {
                        let fresh = self.vibe_state.accept_with(batch.tracks, stage_filter(stage), WAVE_REPEAT_COOLDOWN);
                        let _ = store::save_vibe_seen(self.vibe_state.seen());
                        push_queue_ring(&mut self.vibe_queue, &fresh, WAVE_QUEUE_CAP);
                        collected.extend(fresh);
                        let requests = self.vibe_state.attempts.saturating_add(1);
                        match wave_round_step(collected.len(), requests, WAVE_COLLECT_TARGET, WAVE_COLLECT_MAX_REQUESTS, stage, WAVE_MAX_STAGE) {
                            RoundStep::Finish => {
                                let prompt = self.vibe_prompt.clone().unwrap_or_default();
                                let tracks = collected;
                                self.rows = tracks.clone();
                                self.rows_source = Some(View::Wave);
                                self.rows_gen = self.rows_gen.wrapping_add(1);
                                self.queue = Some(Queue::new(tracks, Source::Vibe(prompt)));
                                self.queue_ctx = Some(View::Wave);
                                self.loading = false;
                                self.vibe_status = None;
                                self.status_text.clear();
                                self.sync_vibe_snapshot();
                                self.persist_snapshot();
                                self.start_at(0);
                            }
                            RoundStep::Again => {
                                let req = self.vibe_state.next_fresh(now_ms());
                                self.vibe_mode = WaveMode::Collect { gen: req.gen, collected, ms, stage };
                                self.submit_vibe_wave(req);
                            }
                            RoundStep::Escalate => {
                                let next = stage + 1;
                                self.vibe_stage = next;
                                self.vibe_session = None;
                                self.vibe_queue.clear();
                                let now = now_ms();
                                let req = self.vibe_state.refresh_retry(now);
                                self.vibe_mode = WaveMode::Collect { gen: req.gen, collected: Vec::new(), ms: now, stage: next };
                                self.submit_vibe_wave(req);
                            }
                            RoundStep::Wait => {
                                self.vibe_mode = WaveMode::Idle;
                                self.loading = false;
                                self.vibe_status = None;
                                self.status_text = "Волна: ищу новые треки…".to_string();
                                self.wave_wait = Some((WaveWait::VibeCollect, now_ms() + WAVE_WAIT_RETRY_MS));
                            }
                        }
                    }
                    WaveMode::Extend { gen: _, tries, mut collected, stage } => {
                        if !matches!(self.queue.as_ref().map(|q| &q.source), Some(Source::Vibe(_))) {
                            self.wave_extend_advance = false;
                            return;
                        }
                        let fresh = self.vibe_state.accept_with(batch.tracks, stage_filter(stage), WAVE_REPEAT_COOLDOWN);
                        let _ = store::save_vibe_seen(self.vibe_state.seen());
                        push_queue_ring(&mut self.vibe_queue, &fresh, WAVE_QUEUE_CAP);
                        collected.extend(fresh);
                        let requests = tries.saturating_add(1);
                        match wave_round_step(collected.len(), requests, WAVE_EXTEND_TARGET, WAVE_EXTEND_MAX_REQUESTS, stage, WAVE_MAX_STAGE) {
                            RoundStep::Finish => {
                                let drained = self
                                    .queue
                                    .as_ref()
                                    .map(|q| q.current_pos().is_none())
                                    .unwrap_or(false);
                                if let Some(q) = self.queue.as_mut() {
                                    q.append(collected);
                                    self.rows = q.items.clone();
                                }
                                self.prefetch_upcoming();
                                self.sync_vibe_snapshot();
                                self.persist_snapshot();
                                self.status_text.clear();
                                let advance = self.wave_extend_advance;
                                self.wave_extend_advance = false;
                                if advance {
                                    self.advance_after_wave_extend(drained);
                                } else {
                                    self.maybe_extend_wave();
                                }
                            }
                            RoundStep::Again => {
                                let tries = tries + 1;
                                let req = if collected.is_empty() {
                                    self.vibe_state.next_fresh(now_ms())
                                } else {
                                    self.vibe_state.extend()
                                };
                                self.vibe_mode = WaveMode::Extend { gen: req.gen, tries, collected, stage };
                                self.submit_vibe_wave(req);
                            }
                            RoundStep::Escalate => {
                                let next = stage + 1;
                                self.vibe_stage = next;
                                self.vibe_session = None;
                                self.vibe_queue.clear();
                                let req = self.vibe_state.refresh_retry(now_ms());
                                self.vibe_mode = WaveMode::Extend { gen: req.gen, tries: 0, collected: Vec::new(), stage: next };
                                self.submit_vibe_wave(req);
                            }
                            RoundStep::Wait => {
                                self.wave_extend_advance = false;
                                self.vibe_mode = WaveMode::Idle;
                                self.vibe_status = None;
                                self.status_text.clear();
                                self.wave_wait = Some((WaveWait::VibeExtend, now_ms() + WAVE_WAIT_RETRY_MS));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Network calls to make once the first frame is on screen.
    fn initial_net(&mut self) {
        if crate::is_spotify_profile() {
            if !self.token.trim().is_empty() {
                self.maybe_refresh_mixes(false);
            }
            return;
        }
        if self.token.trim().is_empty() {
            return;
        }
        self.tx_net.submit(net::NetCmd::RefreshAccount);
        if !self.uid.is_empty() {
            self.tx_net.submit(net::NetCmd::RefreshPlaylists { uid: self.uid.clone() });
            self.submit_liked_ids(false);
        }
        if let View::Playlist { owner_uid, kind } = self.view.clone() {
            if self.rows.is_empty() && !self.loading {
                self.request_playlist(&owner_uid, kind);
            }
        }
        match self.view.clone() {
            View::Wave => self.ensure_wave(),
            View::Home => self.ensure_home(),
            View::Album(id) => self.ensure_album(&id),
            View::Artist(id) => self.ensure_artist(&id),
            View::Collection => self.ensure_collection(),
            View::Lyrics => {
                if let Some(t) = self.current_track() {
                    self.load_lyrics_if_needed(&t);
                }
            }
            _ => {}
        }
        // Daily mixes: build on first run / new day / changed taste signal.
        self.maybe_refresh_mixes(false);
    }

    fn handle_net(&mut self, ev: net::NetEvent) {
        use net::NetEvent as N;
        match ev {
            N::Account(res) => match res {
                Ok((uid, login)) => {
                    let had_uid = !self.uid.is_empty();
                    self.offline = false;
                    self.uid = uid.clone();
                    self.account = Some(store::Account { uid: uid.clone(), login });
                    self.snapshot.account = self.account.clone();
                    if !had_uid {
                        self.tx_net.submit(net::NetCmd::RefreshPlaylists { uid: uid.clone() });
                        self.submit_liked_ids(false);
                        if self.view == View::Collection {
                            self.ensure_collection();
                        }
                        self.maybe_refresh_mixes(false);
                    }
                }
                Err(e) => {
                    self.offline = true;
                    self.status_text = format!("Офлайн: {e}");
                }
            },
            N::MixesReady { gen, result } => {
                if gen != self.mixes_gen {
                    return;
                }
                self.mixes_building = false;
                match result {
                    Ok(file) => {
                        if let Err(e) = crate::mixes::save_mixes(&file) {
                            append_log(&self.log_path, &format!("mixes save: {e}"));
                        }
                        self.mixes_built_ms = file.built_ms;
                        self.mixes = file.mixes.clone();
                        self.mixes_file = Some(file);
                        let cap = self.mix_capacity();
                        self.mixes_scroll = self
                            .mixes_scroll
                            .min(self.mixes.len().saturating_sub(cap));
                        if matches!(self.view, View::Home | View::Mix(_)) {
                            self.refresh_rows();
                        }
                    }
                    Err(e) => {
                        // Keep the previous mixes and mixes.json untouched.
                        append_log(&self.log_path, &format!("mixes: {e}"));
                    }
                }
            }
            N::RadioBuilt { gen, auto, result } => {
                if auto {
                    if gen == self.radio_auto_gen {
                        self.on_radio_auto_built(result);
                    }
                    return;
                }
                if gen != self.radio_gen {
                    return;
                }
                let Some(seed) = self.radio_building.take() else {
                    return;
                };
                match result {
                    Ok(tracks) => {
                        self.status_text.clear();
                        let now = crate::radios::wall_now_ms();
                        let mut tracks = tracks;
                        if !tracks.iter().any(|t| t.id == seed.id) {
                            tracks.insert(0, seed.clone());
                        }
                        let id = self.save_radio(seed, tracks, now);
                        self.open_radio(&id, true);
                    }
                    Err(e) => {
                        self.status_text = format!("Радио: {e}");
                    }
                }
            }
            N::WeeklyRecs { gen, result } => {
                if gen != self.weekly_gen {
                    return;
                }
                self.weekly_loading = false;
                match result {
                    Ok(file) => {
                        if let Err(e) = crate::weekly::save(&file) {
                            append_log(&self.log_path, &format!("weekly save: {e}"));
                        }
                        self.weekly = Some(file);
                        self.apply_weekly_to_home();
                        let cached = match &self.view {
                            View::Playlist { owner_uid, kind } => self
                                .weekly
                                .as_ref()
                                .and_then(|f| crate::weekly::find_playlist(f, owner_uid, *kind))
                                .cloned()
                                .map(|wp| (owner_uid.clone(), *kind, wp)),
                            _ => None,
                        };
                        if let Some((uid, kind, wp)) = cached {
                            self.rows = wp.tracks.clone();
                            self.rows_source = Some(View::Playlist { owner_uid: uid.clone(), kind });
                            if let Some(meta) = self.playlist_meta.as_mut() {
                                if meta.uid == uid && meta.kind == kind {
                                    meta.count = wp.tracks.len() as u64;
                                    meta.title = wp.title.clone();
                                    meta.cover_uri = wp.cover_uri.clone();
                                }
                            }
                        }
                        if self.view == View::Home {
                            self.apply_weekly_to_home();
                            self.refresh_rows();
                        }
                    }
                    Err(e) => {
                        append_log(&self.log_path, &format!("weekly: {e}"));
                    }
                }
            }
            N::Playlists(res) => match res {
                Ok(list) => {
                    self.playlists = list;
                    self.snapshot.playlists = self.playlists.clone();
                }
                Err(e) => {
                    self.offline = true;
                    self.status_text = format!("Офлайн: {e}");
                }
            },
            N::PlaylistTracks { owner_uid, kind, gen, result } => {
                if !crate::player::accept_gen(gen, self.rows_gen) {
                    return;
                }
                let v = View::Playlist { owner_uid: owner_uid.clone(), kind };
                if self.view != v {
                    return;
                }
                self.loading = false;
                match result {
                    Ok(tracks) => {
                        let n = tracks.len() as u64;
                        self.rows = tracks;
                        self.rows_source = Some(v);
                        self.status_text.clear();
                        if let Some(meta) = self.playlist_meta.as_mut() {
                            if meta.uid == owner_uid && meta.kind == kind {
                                meta.count = n;
                            }
                        }
                    }
                    Err(e) => {
                        self.offline = true;
                        self.status_text = format!("Офлайн: {e}");
                    }
                }
            }
            N::LikedIds { result, reload_view, sync, seq } => {
                if sync {
                    self.likes_sync_inflight = false;
                }
                if seq < self.likes_applied_seq {
                    // Ответ на более старый запрос, чем уже применённый: не
                    // перезаписываем свежий список лайков устаревшим.
                    if sync {
                        self.likes_sync_last_ms = 0;
                    }
                    return;
                }
                match result {
                Ok(ids) => {
                    if sync {
                        // Сверка могла уйти на сервер до локального лайка/анлайка:
                        // такой ответ устарел — молча перезапросим после паузы.
                        let unsettled = self.likes_toggle_pending > 0
                            || self
                                .likes_toggled_at
                                .map_or(false, |t| t.elapsed().as_millis() < LIKES_SYNC_SETTLE_MS);
                        if unsettled {
                            self.likes_sync_last_ms = 0;
                            return;
                        }
                        self.likes_sync_retry_at_ms = 0;
                    }
                    self.likes_applied_seq = seq;
                    let changed = self.liked_order != ids || {
                        let fresh: HashSet<&String> = ids.iter().collect();
                        self.liked.iter().any(|id| !fresh.contains(id))
                    };
                    self.liked.clear();
                    for id in &ids {
                        self.liked.insert(id.clone());
                    }
                    self.liked_order = ids.clone();
                    let liked = &self.liked;
                    self.liked_tracks.retain(|k, _| liked.contains(k));
                    // Cached tracks from older builds have no cover URI: treat
                    // them as missing so they get refetched with covers.
                    let missing: Vec<String> = ids
                        .iter()
                        .filter(|id| self.liked_tracks.get(*id).map_or(true, |t| t.cover_uri.is_empty()))
                        .cloned()
                        .collect();
                    if missing.is_empty() {
                        if !sync || changed {
                            let _ = store::save_likes_cache(&self.liked_order, &self.liked_tracks);
                        }
                    } else {
                        self.tx_net.submit(net::NetCmd::TracksByIds { ids: missing });
                    }
                    let prev_count = self.snapshot.liked_count;
                    self.snapshot.liked_count = self.liked.len() as u64;
                    if (reload_view && self.view == View::Collection) || (sync && changed && self.view == View::Collection) {
                        self.refresh_rows();
                    }
                    if !sync || changed || prev_count != self.snapshot.liked_count {
                        self.persist_snapshot();
                    }
                }
                Err(e) => {
                    if sync {
                        // Тихая сверка: не пугаем пользователя офлайном, просто ждём.
                        self.likes_sync_retry_at_ms = crate::radios::wall_now_ms().saturating_add(LIKES_SYNC_RETRY_MS);
                    } else {
                        self.offline = true;
                        self.status_text = format!("Офлайн: {e}");
                    }
                }
                }
            }
            N::Tracks { ids: _, result } => match result {
                Ok(tracks) => {
                    for t in tracks {
                        if self.liked.contains(&t.id) {
                            self.liked_tracks.insert(t.id.clone(), t);
                        }
                    }
                    let _ = store::save_likes_cache(&self.liked_order, &self.liked_tracks);
                    if self.view == View::Collection {
                        self.refresh_rows();
                    }
                    self.persist_snapshot();
                }
                Err(e) => {
                    self.status_text = format!("Ошибка: {e}");
                }
            },
            N::LikeToggled { track_id, on, result } => {
                self.likes_toggle_pending = self.likes_toggle_pending.saturating_sub(1);
                if let Err(e) = result {
                    if on {
                        self.liked.remove(&track_id);
                        self.liked_order.retain(|id| id != &track_id);
                        self.liked_tracks.remove(&track_id);
                    } else {
                        self.liked.insert(track_id.clone());
                        self.liked_order.retain(|id| id != &track_id);
                        self.liked_order.insert(0, track_id.clone());
                    }
                    let _ = store::save_likes_cache(&self.liked_order, &self.liked_tracks);
                    if self.view == View::Collection {
                        self.refresh_rows();
                    }
                    self.persist_snapshot();
                    self.status_text = format!("Ошибка: {e}");
                }
            }
            N::DislikeDone { track_id: _, result } => {
                if let Err(e) = result {
                    self.status_text = format!("Ошибка: {e}");
                }
            }
            N::WaveBatch { .. } => {} // legacy: waves no longer use the station endpoint
            N::AiWavePlan { gen, result } => self.on_ai_plan(gen, result),
            N::VibeSession { gen, result } => {
                if is_vibe_gen(gen) {
                    self.on_vibe_batch(gen & !VIBE_GEN_BIT, result);
                } else if is_radio_gen(gen) {
                    self.on_radio_batch(gen & !RADIO_GEN_BIT, result);
                } else {
                    self.on_wave_session_batch(gen, result);
                }
            }
            N::Landing(res) => {
                self.home_loading = false;
                match res {
                    Ok(shelves) => {
                        self.home_landing = Some(shelves);
                        self.home_error = None;
                        self.apply_weekly_to_home();
                        if self.home_feed.is_none() && !self.home_feed_loading {
                            self.home_feed_loading = true;
                            self.tx_net.submit(net::NetCmd::Feed);
                        }
                        self.maybe_refresh_weekly(false);
                    }
                    Err(e) => {
                        self.home_error = Some(e);
                    }
                }
            }
            N::Feed(res) => {
                self.home_feed_loading = false;
                match res {
                    Ok(shelves) => {
                        self.home_feed = Some(shelves);
                        self.apply_weekly_to_home();
                    }
                    Err(e) => {
                        if self.home_error.is_none() {
                            self.home_error = Some(e);
                        }
                    }
                }
            }
            N::Search { query: _, gen, result } => {
                if !crate::player::accept_gen(gen, self.search_gen) {
                    return;
                }
                self.search_loading = false;
                match result {
                    Ok(r) => {
                        self.search_results = Some(r);
                        self.search_error = None;
                    }
                    Err(e) => {
                        self.search_results = None;
                        self.search_error = Some(e);
                    }
                }
                if self.view == View::Search {
                    self.refresh_rows();
                }
            }
            N::LikedAlbums(res) => {
                self.finish_col_request(COL_TAB_ALBUMS);
                match res {
                    Ok(list) => {
                        self.col_albums = Some(list);
                        self.col_error = None;
                    }
                    Err(e) => {
                        self.col_albums = None;
                        self.col_error = Some(e);
                    }
                }
            }
            N::LikedArtists(res) => {
                self.finish_col_request(COL_TAB_ARTISTS);
                match res {
                    Ok(list) => {
                        self.col_artists = Some(list);
                        self.col_error = None;
                    }
                    Err(e) => {
                        self.col_artists = None;
                        self.col_error = Some(e);
                    }
                }
            }
            N::LikedPlaylists(res) => {
                self.finish_col_request(COL_TAB_OVERVIEW);
                match res {
                    Ok(list) => {
                        // Own playlists first, then liked ones; no duplicates by (uid, kind).
                        let mut seen = HashSet::new();
                        let mut merged = Vec::new();
                        for p in self.playlists.iter().cloned().chain(list.into_iter()) {
                            if seen.insert((p.uid.clone(), p.kind)) {
                                merged.push(p);
                            }
                        }
                        self.col_playlists = Some(merged);
                        self.col_error = None;
                    }
                    Err(e) => {
                        self.col_playlists = None;
                        self.col_error = Some(e);
                    }
                }
            }
            N::Album { album_id, gen, result } => {
                if !crate::player::accept_gen(gen, self.album_gen) {
                    return;
                }
                if self.album_req_id.as_deref() != Some(album_id.as_str()) {
                    return;
                }
                self.album_loading = false;
                match result {
                    Ok(data) => {
                        self.album_data = Some(data);
                        self.album_error = None;
                    }
                    Err(e) => {
                        self.album_data = None;
                        self.album_error = Some(e);
                    }
                }
                if self.view == View::Album(album_id) {
                    self.refresh_rows();
                }
            }
            N::Artist { artist_id, gen, result } => {
                if !crate::player::accept_gen(gen, self.artist_gen) {
                    return;
                }
                if self.artist_req_id.as_deref() != Some(artist_id.as_str()) {
                    return;
                }
                self.artist_loading = false;
                match result {
                    Ok(page) => {
                        self.artist_data = Some(page);
                        self.artist_error = None;
                    }
                    Err(e) => {
                        self.artist_data = None;
                        self.artist_error = Some(e);
                    }
                }
                if self.view == View::Artist(artist_id) {
                    self.refresh_rows();
                }
            }
            N::Lyrics { track_id, gen, result } => {
                if !crate::player::accept_gen(gen, self.lyrics_gen) {
                    return;
                }
                if self.lyrics_track.as_ref().map(|t| t.id.as_str()) != Some(track_id.as_str()) {
                    return;
                }
                self.lyrics_loading = false;
                match result {
                    Ok(text) => {
                        self.lyrics_text = Some(text);
                        self.lyrics_error = None;
                    }
                    Err(e) => {
                        self.lyrics_text = None;
                        self.lyrics_error = Some(e);
                    }
                }
            }
        }
    }

    fn on_wave_session_batch(&mut self, gen: u64, result: Result<api::SessionBatch, String>) {
        if !crate::player::accept_gen(gen, self.wave.gen) {
            return;
        }
        match result {
            Err(e) => {
                if matches!(self.wave_mode, WaveMode::Collect { .. }) {
                    self.offline = true;
                }
                self.wave_mode = WaveMode::Idle;
                self.wave_extend_advance = false;
                self.status_text = format!("Волна: {e}");
            }
            Ok(batch) => {
                if !batch.radio_session_id.is_empty() {
                    self.wave_session = Some(batch.radio_session_id.clone());
                }
                self.wave.remember_batch(&batch.batch_id);
                if batch.unknown_session {
                    self.wave_session = None;
                    self.wave_queue.clear();
                }
                let mode = std::mem::replace(&mut self.wave_mode, WaveMode::Idle);
                match mode {
                    WaveMode::Idle => {}
                    WaveMode::Collect { gen: _, mut collected, ms, stage } => {
                        let fresh = self.wave.accept_with(batch.tracks, stage_filter(stage), WAVE_REPEAT_COOLDOWN);
                        if self.track_wave.is_none() {
                            let _ = store::save_wave_seen(self.wave.seen());
                        }
                        push_queue_ring(&mut self.wave_queue, &fresh, WAVE_QUEUE_CAP);
                        collected.extend(fresh);
                        let requests = self.wave.attempts.saturating_add(1);
                        match wave_round_step(collected.len(), requests, WAVE_COLLECT_TARGET, WAVE_COLLECT_MAX_REQUESTS, stage, WAVE_MAX_STAGE) {
                            RoundStep::Finish => {
                                let tracks = collected;
                                self.rows = tracks.clone();
                                self.rows_source = Some(View::Wave);
                                self.rows_gen = self.rows_gen.wrapping_add(1);
                                self.queue = Some(Queue::new(tracks, Source::Wave));
                                self.queue_ctx = Some(View::Wave);
                                self.status_text.clear();
                                self.start_at(0);
                            }
                            RoundStep::Again => {
                                let req = self.wave.next_fresh(now_ms());
                                self.wave_mode = WaveMode::Collect { gen: req.gen, collected, ms, stage };
                                self.submit_wave_session(req);
                            }
                            RoundStep::Escalate => {
                                let next = stage + 1;
                                self.wave_stage = next;
                                self.wave_session = None;
                                self.wave_queue.clear();
                                let now = now_ms();
                                let req = self.wave.refresh_retry(now);
                                self.wave_mode = WaveMode::Collect { gen: req.gen, collected: Vec::new(), ms: now, stage: next };
                                self.submit_wave_session(req);
                            }
                            RoundStep::Wait => {
                                self.wave_mode = WaveMode::Idle;
                                self.status_text = "Волна: ищу новые треки…".to_string();
                                self.wave_wait = Some((WaveWait::WaveCollect, now_ms() + WAVE_WAIT_RETRY_MS));
                            }
                        }
                    }
                    WaveMode::Extend { gen: _, tries, mut collected, stage } => {
                        if !matches!(self.queue.as_ref().map(|q| &q.source), Some(Source::Wave)) {
                            self.wave_extend_advance = false;
                            return;
                        }
                        let fresh = self.wave.accept_with(batch.tracks, stage_filter(stage), WAVE_REPEAT_COOLDOWN);
                        if self.track_wave.is_none() {
                            let _ = store::save_wave_seen(self.wave.seen());
                        }
                        push_queue_ring(&mut self.wave_queue, &fresh, WAVE_QUEUE_CAP);
                        collected.extend(fresh);
                        let requests = tries.saturating_add(1);
                        match wave_round_step(collected.len(), requests, WAVE_EXTEND_TARGET, WAVE_EXTEND_MAX_REQUESTS, stage, WAVE_MAX_STAGE) {
                            RoundStep::Finish => {
                                let drained = self
                                    .queue
                                    .as_ref()
                                    .map(|q| q.current_pos().is_none())
                                    .unwrap_or(false);
                                if let Some(q) = self.queue.as_mut() {
                                    q.append(collected);
                                    self.rows = q.items.clone();
                                }
                                self.status_text.clear();
                                self.prefetch_upcoming();
                                let advance = self.wave_extend_advance;
                                self.wave_extend_advance = false;
                                if advance {
                                    self.advance_after_wave_extend(drained);
                                } else {
                                    self.maybe_extend_wave();
                                }
                            }
                            RoundStep::Again => {
                                let tries = tries + 1;
                                let req = if collected.is_empty() {
                                    self.wave.next_fresh(now_ms())
                                } else {
                                    self.wave.extend()
                                };
                                self.wave_mode = WaveMode::Extend { gen: req.gen, tries, collected, stage };
                                self.submit_wave_session(req);
                            }
                            RoundStep::Escalate => {
                                let next = stage + 1;
                                self.wave_stage = next;
                                self.wave_session = None;
                                self.wave_queue.clear();
                                let req = self.wave.refresh_retry(now_ms());
                                self.wave_mode = WaveMode::Extend { gen: req.gen, tries: 0, collected: Vec::new(), stage: next };
                                self.submit_wave_session(req);
                            }
                            RoundStep::Wait => {
                                self.wave_extend_advance = false;
                                self.wave_mode = WaveMode::Idle;
                                self.status_text.clear();
                                self.wave_wait = Some((WaveWait::WaveExtend, now_ms() + WAVE_WAIT_RETRY_MS));
                            }
                        }
                    }
                }
            }
        }
    }

}

thread_local! {
    static APP: RefCell<Option<App>> = RefCell::new(None);
    static TRACE_FILE: RefCell<Option<std::fs::File>> = RefCell::new(None);
}

#[cfg(debug_assertions)]
fn trace(s: &str) {
    use std::io::Write;
    TRACE_FILE.with(|f| {
        if let Some(file) = f.borrow_mut().as_mut() {
            let _ = writeln!(file, "{s}");
        }
    });
}

#[cfg(not(debug_assertions))]
#[allow(dead_code)]
fn trace(_s: &str) {}

// ---------------------------------------------------------------------------
// Win32 bindings
// ---------------------------------------------------------------------------

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type HICON = *mut c_void;
type HCURSOR = *mut c_void;
type HBRUSH = *mut c_void;
type HMENU = *mut c_void;
type HANDLE = *mut c_void;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const CW_USEDEFAULT: i32 = 0x8000_0000u32 as i32;
const SW_SHOW: i32 = 5;
const SW_SHOWMAXIMIZED: i32 = 3;
const IMAGE_ICON: u32 = 1;
const LR_DEFAULTSIZE: u32 = 0x40;
const IDC_ARROW: usize = 32512;
const ERROR_ALREADY_EXISTS: u32 = 183;
const WM_DESTROY: u32 = 0x0002;
const WM_MOVE: u32 = 0x0003;
const WM_SIZE: u32 = 0x0005;
const WM_ACTIVATE: u32 = 0x0006;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_TIMER: u32 = 0x0113;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_DPICHANGED: u32 = 0x02E0;
const WM_EXITSIZEMOVE: u32 = 0x0232;
const WM_SETFONT: u32 = 0x0030;
const EM_SETCUEBANNER: u32 = 0x1501;
const WS_CHILD: u32 = 0x4000_0000;
const TME_LEAVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const VK_ESCAPE: usize = 0x1B;
const VK_BACK: usize = 0x08;
const VK_DELETE: usize = 0x2E;
const VK_HOME: usize = 0x24;
const VK_END: usize = 0x23;
const VK_SPACE: usize = 0x20;
const VK_LEFT: usize = 0x25;
const VK_RIGHT: usize = 0x27;
const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_CANCELMODE: u32 = 0x001F;
const VK_F: usize = 0x46;
const VK_SHIFT: i32 = 0x10;
const VK_MENU: i32 = 0x12;
const VK_CONTROL: i32 = 0x11;
const VK_RETURN: usize = 0x0D;
const SW_HIDE: i32 = 0;
const SW_SHOWNORMAL: i32 = 1;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_HOTKEY: u32 = 0x0312;
const VK_MEDIA_NEXT_TRACK: u32 = 0xB0;
const VK_MEDIA_PREV_TRACK: u32 = 0xB1;
const VK_MEDIA_STOP: u32 = 0xB2;
const VK_MEDIA_PLAY_PAUSE: u32 = 0xB3;
const NIM_ADD: u32 = 0;
const NIM_DELETE: u32 = 2;
const NIF_MESSAGE: u32 = 1;
const NIF_ICON: u32 = 2;
const NIF_TIP: u32 = 4;
const TPM_RETURNCMD: u32 = 0x0100;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_BOTTOMALIGN: u32 = 0x0020;
const MF_STRING: u32 = 0x0000;
const MF_GRAYED: u32 = 0x0001;
const MF_DISABLED: u32 = 0x0002;
const MF_CHECKED: u32 = 0x0008;
const MF_UNCHECKED: u32 = 0x0000;
const MF_SEPARATOR: u32 = 0x0800;
const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const WM_CHAR: u32 = 0x0102;
const WM_COMMAND: u32 = 0x0111;
const ID_VIBE: isize = 102;
const ID_SET_ENDPOINT: isize = 103;
const ID_SET_MODEL: isize = 104;
const ID_SET_KEY: isize = 105;
const ES_MULTILINE: u32 = 0x0004;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_WANTRETURN: u32 = 0x1000;
const SW_SHOWNA: i32 = 8;
const GWLP_WNDPROC: i32 = -4;

#[repr(C)]
struct WNDCLASSEXW {
    cbSize: u32,
    style: u32,
    lpfnWndProc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HINSTANCE,
    hIcon: HICON,
    hCursor: HCURSOR,
    hbrBackground: HBRUSH,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
    hIconSm: HICON,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wParam: WPARAM,
    lParam: LPARAM,
    time: u32,
    pt: POINT,
    lPrivate: u32,
}

#[repr(C)]
struct MINMAXINFO {
    ptReserved: POINT,
    ptMaxSize: POINT,
    ptMaxPosition: POINT,
    ptMinTrackSize: POINT,
    ptMaxTrackSize: POINT,
}

#[repr(C)]
struct TRACKMOUSEEVENT {
    cbSize: u32,
    dwFlags: u32,
    hwndTrack: HWND,
    dwHoverTime: u32,
}

#[repr(C)]
struct WINDOWPLACEMENT {
    length: u32,
    flags: u32,
    showCmd: u32,
    ptMinPosition: POINT,
    ptMaxPosition: POINT,
    rcNormalPosition: RECT,
}

#[repr(C)]
struct NOTIFYICONDATAW {
    cbSize: u32,
    hWnd: HWND,
    uID: u32,
    uFlags: u32,
    uCallbackMessage: u32,
    hIcon: HICON,
    szTip: [u16; 128],
    dwState: u32,
    dwStateMask: u32,
    szInfo: [u16; 256],
    uVersion: u32,
    szInfoTitle: [u16; 64],
    dwInfoFlags: u32,
    guidItem: [u8; 16],
    hBalloonIcon: HICON,
}

#[repr(C)]
struct PAINTSTRUCT {
    hdc: *mut c_void,
    fErase: i32,
    rcPaint: RECT,
    fRestore: i32,
    fIncUpdate: i32,
    rgbReserved: [u8; 32],
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        exstyle: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: HMENU,
        inst: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
    fn UpdateWindow(hwnd: HWND) -> i32;
    fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const MSG) -> i32;
    fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    fn PostQuitMessage(code: i32);
    fn DefWindowProcW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn DestroyWindow(hwnd: HWND) -> i32;
    fn PostMessageW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> i32;
    fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    fn SetForegroundWindow(hwnd: HWND) -> i32;
    fn IsIconic(hwnd: HWND) -> i32;
    fn IsZoomed(hwnd: HWND) -> i32;
    fn BeginPaint(hwnd: HWND, ps: *mut PAINTSTRUCT) -> *mut c_void;
    fn EndPaint(hwnd: HWND, ps: *const PAINTSTRUCT) -> i32;
    fn InvalidateRect(hwnd: HWND, rect: *const RECT, erase: i32) -> i32;
    fn SetTimer(hwnd: HWND, id: usize, elapse: u32, func: *mut c_void) -> usize;
    fn KillTimer(hwnd: HWND, id: usize) -> i32;
    fn LoadImageW(inst: HINSTANCE, name: *const u16, ty: u32, cx: i32, cy: i32, flags: u32) -> HANDLE;
    fn LoadCursorW(inst: HINSTANCE, name: *const u16) -> HCURSOR;
    fn GetWindowRect(hwnd: HWND, rect: *mut RECT) -> i32;
    fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> i32;
    fn GetWindowPlacement(hwnd: HWND, wp: *mut WINDOWPLACEMENT) -> i32;
    fn GetDpiForSystem() -> u32;
    fn SetProcessDpiAwarenessContext(value: isize) -> i32;
    fn SendMessageW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn SetFocus(hwnd: HWND) -> HWND;
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
    fn TrackMouseEvent(tme: *mut TRACKMOUSEEVENT) -> i32;
    fn MoveWindow(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, repaint: i32) -> i32;
    fn GetDC(hwnd: HWND) -> *mut c_void;
    fn ReleaseDC(hwnd: HWND, hdc: *mut c_void) -> i32;
    fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn GetKeyState(vk: i32) -> i16;
    fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
    fn CallWindowProcW(prev: isize, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn GetWindowTextLengthW(hwnd: HWND) -> i32;
    fn GetWindowTextW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
    fn SetWindowTextW(hwnd: HWND, text: *const u16) -> i32;
    fn GetCursorPos(pt: *mut POINT) -> i32;
    fn AddFontResourceExW(name: *const u16, fl: u32, pdv: *mut c_void) -> i32;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        char_set: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face: *const u16,
    ) -> HANDLE;
    fn SystemParametersInfoW(action: u32, param: u32, pv: *mut c_void, winini: u32) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn IsWindowVisible(hwnd: HWND) -> i32;
    fn CreatePopupMenu() -> HMENU;
    fn AppendMenuW(menu: HMENU, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(menu: HMENU, flags: u32, x: i32, y: i32, reserved: i32, hwnd: HWND, rect: *const c_void) -> i32;
    fn DestroyMenu(menu: HMENU) -> i32;
    fn RegisterHotKey(hwnd: HWND, id: i32, modifiers: u32, vk: u32) -> i32;
    fn UnregisterHotKey(hwnd: HWND, id: i32) -> i32;
    fn OpenClipboard(hwnd: HWND) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, mem: HANDLE) -> HANDLE;
    fn CloseClipboard() -> i32;
    fn LoadIconW(inst: HINSTANCE, name: *const u16) -> HICON;
    fn ClientToScreen(hwnd: HWND, pt: *mut POINT) -> i32;
    fn ScreenToClient(hwnd: HWND, pt: *mut POINT) -> i32;
}

#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(uPeriod: u32) -> u32;
    fn timeEndPeriod(uPeriod: u32) -> u32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> HBRUSH;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn SetBkColor(hdc: *mut c_void, color: u32) -> u32;
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn CreateDIBSection(
        hdc: *mut c_void,
        bmi: *const BitmapInfoHeader,
        usage: u32,
        bits: *mut *mut c_void,
        section: HANDLE,
        offset: u32,
    ) -> HANDLE;
    fn SelectObject(hdc: *mut c_void, obj: HANDLE) -> HANDLE;
    fn DeleteObject(obj: HANDLE) -> i32;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn BitBlt(dst: *mut c_void, x: i32, y: i32, w: i32, h: i32, src: *mut c_void, sx: i32, sy: i32, rop: u32) -> i32;
}

/// Offscreen back buffer for painting: GDI+ draws into a memory DC and the
/// finished frame is blitted to the window in one `BitBlt`. Drawing straight
/// onto the window DC was an order of magnitude slower on the first frame and
/// flickered on repaints.
#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels: i32,
    bi_y_pels: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

pub(crate) struct BackBuffer {
    dc: *mut c_void,
    bmp: HANDLE,
    old: HANDLE,
    w: i32,
    h: i32,
}

impl BackBuffer {
    fn new(hdc: *mut c_void, w: i32, h: i32) -> Option<BackBuffer> {
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let dc = CreateCompatibleDC(hdc);
            if dc.is_null() {
                return None;
            }
            // A 32bpp DIB section instead of a DDB (CreateCompatibleBitmap):
            // GDI+ drawing/alpha-blitting into a DIB-backed memory DC is 3-10x
            // faster (measured: draw_surface 1200x84 1414us -> 325us,
            // fill_round 200x40 194us -> 41us, fill_gradient 11.2ms -> 2.7ms).
            let bmi = BitmapInfoHeader {
                bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                bi_width: w,
                bi_height: -h, // top-down
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0, // BI_RGB
                bi_size_image: 0,
                bi_x_pels: 0,
                bi_y_pels: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(hdc, &bmi, 0 /* DIB_RGB_COLORS */, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp);
                }
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp);
            Some(BackBuffer { dc, bmp, old, w, h })
        }
    }

    fn present(&self, dst: *mut c_void) {
        self.present_rect(dst, Rect { x: 0, y: 0, w: self.w, h: self.h });
    }

    /// Blits only `r` (clamped to the buffer bounds) from the back buffer to `dst`.
    fn present_rect(&self, dst: *mut c_void, r: Rect) {
        let x = r.x.max(0);
        let y = r.y.max(0);
        let w = r.w.min(self.w - x).max(0);
        let h = r.h.min(self.h - y).max(0);
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            // SRCCOPY
            BitBlt(dst, x, y, w, h, self.dc, x, y, 0x00CC_0020);
        }
    }
}

impl Drop for BackBuffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

thread_local! {
    static CARD_BRUSH: std::cell::Cell<isize> = std::cell::Cell::new(0);
}

/// Background brush for the native search EDIT (COLORREF = 0x00BBGGRR).
/// Converts a theme ARGB constant (0xAARRGGBB) to a GDI COLORREF (0x00BBGGRR).
fn colorref(argb: u32) -> u32 {
    let r = (argb >> 16) & 0xFF;
    let g = (argb >> 8) & 0xFF;
    let b = argb & 0xFF;
    r | (g << 8) | (b << 16)
}

fn card_brush() -> isize {
    CARD_BRUSH.with(|c| {
        if c.get() == 0 {
            let b = unsafe { CreateSolidBrush(colorref(theme::CARD)) };
            c.set(b as isize);
        }
        c.get()
    })
}

fn mouse_xy(lp: LPARAM) -> (i32, i32) {
    let x = (lp & 0xFFFF) as u16 as i16 as i32;
    let y = ((lp >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

/// Positions the inline vibe prompt EDIT inside its frame, or hides it when
/// the panel is collapsed or the Wave screen is not active.
fn place_vibe_edit(app: &App) {
    if app.vibe_edit.is_null() {
        return;
    }
    let dpi = app.dpi;
    let c = app.current_layout().content;
    // Same `by` as `paint_wave`: top of the header buttons row.
    let lay = widgets::vibe_layout(c, dpi, wave_buttons_top(c, dpi));
    let show = app.vibe_panel_open && app.view == View::Wave && app.login.is_none();
    let frame = lay.edit_frame;
    let inset = s(5, dpi);
    unsafe {
        if show {
            MoveWindow(
                app.vibe_edit,
                frame.x + inset,
                frame.y + inset,
                (frame.w - inset * 2).max(1),
                (frame.h - inset * 2).max(1),
                1,
            );
            ShowWindow(app.vibe_edit, SW_SHOWNA);
        } else {
            ShowWindow(app.vibe_edit, SW_HIDE);
        }
    }
}

#[repr(C)]
struct SYSTEMTIME {
    wYear: u16,
    wMonth: u16,
    wDayOfWeek: u16,
    wDay: u16,
    wHour: u16,
    wMinute: u16,
    wSecond: u16,
    wMilliseconds: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    fn GetLastError() -> u32;
    fn SetLastError(code: u32);
    fn CreateMutexW(attrs: *mut c_void, owner: i32, name: *const u16) -> HANDLE;
    fn CloseHandle(h: HANDLE) -> i32;
    fn GetLocalTime(st: *mut SYSTEMTIME);
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(mem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(mem: *mut c_void) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(msg: u32, data: *const NOTIFYICONDATAW) -> i32;
    fn ShellExecuteW(hwnd: *mut c_void, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> *mut c_void;
}

/// Что можно выбрать правой кнопкой мыши (контекстное меню).
pub enum MenuTarget {
    Track { track: api::Track, tracks_ctx: Vec<api::Track>, index: usize },
    Card(api::Card),
    Playlist(api::Playlist),
    SpPlaylist(String),
    Mix(String),
    Radio(String),
}

pub fn playlist_url(owner_uid: &str, kind: u64) -> String {
    format!("https://music.yandex.ru/users/{owner_uid}/playlists/{kind}")
}

pub fn track_url(id: &str) -> String {
    format!("https://music.yandex.ru/track/{id}")
}

pub fn card_url(card: &api::Card) -> String {
    match card {
        api::Card::Track(t) => track_url(&t.id),
        api::Card::Album(a) => format!("https://music.yandex.ru/album/{}", a.id),
        api::Card::Artist(a) => format!("https://music.yandex.ru/artist/{}", a.id),
        api::Card::Playlist(p) => {
            let owner = if p.owner_login.is_empty() { p.uid.as_str() } else { p.owner_login.as_str() };
            format!("https://music.yandex.ru/users/{owner}/playlists/{}", p.kind)
        }
    }
}

/// Human-readable byte size ("512 Б", "12,3 МБ", "1,5 ГБ").
pub fn fmt_bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} Б");
    }
    let kb = n as f64 / 1024.0;
    if kb < 1024.0 {
        return format!("{kb:.0} КБ");
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        return format!("{mb:.1} МБ").replace('.', ",");
    }
    format!("{:.2} ГБ", mb / 1024.0).replace('.', ",")
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn append_log(path: &Path, line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Writes a paint-timing line to `perf.log` next to the startup log.
pub(crate) fn perf_log(app: &App, line: &str) {
    append_log(&app.log_path.with_file_name("perf.log"), line);
}

/// GDI font for native EDIT controls, using the bundled Rubik Black family so
/// inputs match the rest of the UI. The resource is registered once per process.
fn ui_edit_font(dpi: u32) -> HANDLE {
    use std::sync::OnceLock;
    static FACE: OnceLock<Vec<u16>> = OnceLock::new();
    let face = FACE.get_or_init(|| {
        if let Some(path) = draw::ensure_ui_font_file() {
            let w: Vec<u16> = path
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                AddFontResourceExW(w.as_ptr(), 0x10, ptr::null_mut()); // FR_PRIVATE
            }
        }
        "Rubik Black".encode_utf16().chain(std::iter::once(0)).collect()
    });
    unsafe {
        // 9.5pt scaled to the window DPI; FW_HEAVY=900, CLEARTYPE_QUALITY=5.
        let height = -((dpi as f64 * 9.5 / 72.0).round() as i32).max(10);
        CreateFontW(height, 0, 0, 0, 900, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr())
    }
}

/// Current text of a native EDIT control.
fn edit_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf: Vec<u16> = vec![0; len as usize + 1];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

static VIBE_OLD_PROC: AtomicIsize = AtomicIsize::new(0);

/// Subclass of the multiline vibe prompt EDIT: Enter sends the prompt,
/// Shift+Enter inserts a line break, Esc collapses the panel, and the mouse
/// wheel scrolls the page under the control instead of the control itself.
unsafe extern "system" fn vibe_edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let shift = || ((GetKeyState(VK_SHIFT) as i32) & 0x8000) != 0;
    match msg {
        WM_KEYDOWN if wp == VK_RETURN => {
            if shift() {
                let old = VIBE_OLD_PROC.load(Ordering::SeqCst);
                return if old != 0 {
                    CallWindowProcW(old, hwnd, msg, wp, lp)
                } else {
                    DefWindowProcW(hwnd, msg, wp, lp)
                };
            }
            let text = edit_text(hwnd);
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.submit_vibe_prompt(&text);
                }
            });
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE => {
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.close_vibe_panel();
                }
            });
            0
        }
        WM_CHAR if (wp == b'\r' as usize || wp == b'\n' as usize) && !shift() => 0,
        WM_MOUSEWHEEL => {
            let main = HWND_MAIN.load(Ordering::SeqCst) as HWND;
            if !main.is_null() {
                SendMessageW(main, msg, wp, lp)
            } else {
                0
            }
        }
        _ => {
            let old = VIBE_OLD_PROC.load(Ordering::SeqCst);
            if old != 0 {
                CallWindowProcW(old, hwnd, msg, wp, lp)
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Window procedure
// ---------------------------------------------------------------------------

/// Adds the notification-area icon for `hwnd`. Returns false if the shell
/// refused it (then close-to-tray stays off).
/// Creates the always-on-top mini player window at the bottom-right corner of
/// the work area, without activating it or stealing focus from the main window.
/// Нижний правый угол рабочей области с отступом s(16, dpi) — стартовая
/// позиция окна мини-плеера.
fn mini_default_pos(dpi: u32, w: i32, h: i32) -> (i32, i32) {
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    let ok = unsafe { SystemParametersInfoW(0x0030, 0, &mut rc as *mut RECT as *mut c_void, 0) };
    if ok != 0 {
        (rc.right - w - s(16, dpi), rc.bottom - h - s(16, dpi))
    } else {
        unsafe { (GetSystemMetrics(0) - w - s(16, dpi), GetSystemMetrics(1) - h - s(16, dpi)) }
    }
}

/// Включает/снимает WS_EX_TRANSPARENT (клики проходят сквозь окно превью).
unsafe fn set_mini_transparent(hwnd: HWND, on: bool) {
    if hwnd.is_null() {
        return;
    }
    let ex = GetWindowLongPtrW(hwnd, -20); // GWL_EXSTYLE
    let next = if on { ex | 0x20 } else { ex & !0x20 };
    if next != ex {
        SetWindowLongPtrW(hwnd, -20, next);
    }
}

unsafe fn create_mini_window(dpi: u32, sleeve_px: u16) -> HWND {
    let hinst = GetModuleHandleW(ptr::null());
    let cls = wide(MINI_CLASS);
    let title = wide("YandexMusic(Rust) — мини-плеер");
    let ml = widgets::mini_layout(dpi, sleeve_px);
    let (w, h) = (ml.w, ml.h);
    let (x, y) = mini_default_pos(dpi, w, h);
    let hwnd = CreateWindowExW(
        // WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW
        0x0008_0088,
        cls.as_ptr(),
        title.as_ptr(),
        0x8000_0000, // WS_POPUP
        x.max(0),
        y.max(0),
        w,
        h,
        ptr::null_mut(),
        ptr::null_mut(),
        hinst,
        ptr::null_mut(),
    );
    if !hwnd.is_null() {
        ShowWindow(hwnd, 4); // SW_SHOWNOACTIVATE
        SetWindowPos(hwnd, -1isize as HWND, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    hwnd
}

unsafe extern "system" fn mini_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            // Слоёное окно обновляется через UpdateLayeredWindow; BeginPaint
            // нужен лишь чтобы подтвердить перерисовку очереди.
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                if !hdc.is_null() {
                    EndPaint(hwnd, &ps);
                }
            }
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    views::present_mini(app, hwnd);
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_xy(lp);
            let mut action: Option<widgets::MiniHit> = None;
            let mut start_drag = false;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.kick_likes_sync();
                    action = app
                        .mini_hits
                        .iter()
                        .rev()
                        .find(|(r, _)| x >= r.x && x < r.right() && y >= r.y && y < r.bottom())
                        .map(|(_, h)| *h);
                    match action {
                        Some(widgets::MiniHit::PlayPause) => app.toggle_play_pause(),
                        Some(widgets::MiniHit::Next) => app.next_manual(),
                        Some(widgets::MiniHit::Like) => app.toggle_like_current(),
                        Some(widgets::MiniHit::Close) => app.hide_mini(),
                        None => {
                            // Empty area (sleeve art / grooves): start dragging
                            // the borderless popup.
                            let mut pt: POINT = std::mem::zeroed();
                            GetCursorPos(&mut pt);
                            let mut wr: RECT = std::mem::zeroed();
                            GetWindowRect(hwnd, &mut wr);
                            app.mini_drag = Some((pt.x - wr.left, pt.y - wr.top));
                            start_drag = true;
                        }
                    }
                }
            });
            if start_drag {
                SetCapture(hwnd);
            } else if action.is_some() {
                let main = HWND_MAIN.load(Ordering::SeqCst) as HWND;
                let mut background = false;
                APP.with(|a| {
                    if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                        background = app.background;
                    }
                });
                if !main.is_null() && !background {
                    InvalidateRect(main, ptr::null(), 0);
                }
                if action != Some(widgets::MiniHit::Close) {
                    APP.with(|a| {
                        if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                            views::present_mini(app, hwnd);
                        }
                    });
                }
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            // Double-clicking the sleeve or the record brings the main window
            // back (the controls themselves keep their single-click actions).
            let (x, y) = mouse_xy(lp);
            let mut on_button = false;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    on_button = app
                        .mini_hits
                        .iter()
                        .rev()
                        .any(|(r, _)| x >= r.x && x < r.right() && y >= r.y && y < r.bottom());
                }
            });
            if !on_button {
                let main = HWND_MAIN.load(Ordering::SeqCst) as HWND;
                if !main.is_null() {
                    show_main_window(main);
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            let mut invalidate = false;
            let mut drag_active = false;
            let (x, y) = mouse_xy(lp);
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if let Some((dx, dy)) = app.mini_drag {
                        drag_active = true;
                        let mut pt: POINT = std::mem::zeroed();
                        GetCursorPos(&mut pt);
                        SetWindowPos(
                            hwnd,
                            ptr::null_mut(),
                            pt.x - dx,
                            pt.y - dy,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    } else {
                        let hover = app
                            .mini_hits
                            .iter()
                            .rev()
                            .find(|(r, _)| x >= r.x && x < r.right() && y >= r.y && y < r.bottom())
                            .map(|(_, h)| *h);
                        if app.mini_hover != hover {
                            app.mini_hover = hover;
                            invalidate = true;
                        }
                        if invalidate {
                            views::present_mini(app, hwnd);
                        }
                    }
                }
            });
            let _ = (drag_active, invalidate);
            0
        }
        WM_LBUTTONUP => {
            let had = APP.with(|a| {
                a.try_borrow_mut()
                    .ok()
                    .as_mut()
                    .and_then(|o| o.as_mut())
                    .and_then(|app| app.mini_drag.take())
                    .is_some()
            });
            if had {
                ReleaseCapture();
            }
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE => {
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if app.mini_open {
                        app.toggle_mini();
                    }
                }
            });
            0
        }
        WM_DESTROY => {
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.mini_hwnd = ptr::null_mut();
                    app.mini_open = false;
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn add_tray_icon(hwnd: HWND) -> bool {
    unsafe {
        let hinst = GetModuleHandleW(ptr::null());
        let mut hicon = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, 0, 0, LR_DEFAULTSIZE) as HICON;
        if hicon.is_null() {
            hicon = LoadIconW(ptr::null_mut(), 32512 as *const u16);
        }
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = 1;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = WM_APP_TRAY;
        data.hIcon = hicon;
        let tip: Vec<u16> = "YandexMusic(Rust)".encode_utf16().collect();
        data.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(NIM_ADD, &data) != 0
    }
}

fn remove_tray_icon(hwnd: HWND) {
    unsafe {
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

fn show_main_window(hwnd: HWND) {
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        SetForegroundWindow(hwnd);
    }
    APP.with(|a| {
        if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
            app.hidden_to_tray = false;
            if app.mini_open && app.mini_auto {
                app.hide_mini();
            }
            app.update_background_state(hwnd);
        }
    });
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let mini_auto = APP.with(|a| {
        a.try_borrow()
            .ok()
            .and_then(|o| o.as_ref().map(|app| app.settings.mini_auto_on_minimize))
            .unwrap_or(true)
    });
    let items: [&str; 4] = ["Открыть", "Играть / Пауза", "Следующий", "Предыдущий"];
    for (i, s) in items.iter().enumerate() {
        let w = wide(s);
        AppendMenuW(menu, MF_STRING, i + 1, w.as_ptr());
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    let w = wide("Мини-плеер при сворачивании");
    AppendMenuW(
        menu,
        MF_STRING | if mini_auto { MF_CHECKED } else { MF_UNCHECKED },
        5,
        w.as_ptr(),
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    let w = wide("Выход");
    AppendMenuW(menu, MF_STRING, 6, w.as_ptr());
    let mut pt = POINT::default();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, ptr::null());
    DestroyMenu(menu);
    match cmd {
        1 => show_main_window(hwnd),
        2 => APP.with(|a| {
            if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                app.toggle_play_pause();
            }
        }),
        3 => APP.with(|a| {
            if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                app.next_manual();
            }
        }),
        4 => APP.with(|a| {
            if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                app.prev_track();
            }
        }),
        5 => APP.with(|a| {
            if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                app.settings_toggle_mini_auto();
            }
        }),
        6 => {
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}

unsafe fn show_context_menu(hwnd: HWND, cx: i32, cy: i32) {
    let resolved: Option<(MenuTarget, Vec<(u32, String, bool)>)> = APP.with(|a| {
        a.borrow().as_ref().and_then(|app| {
            let target = app
                .hits
                .hit(cx, cy)
                .cloned()
                .and_then(|hit| app.menu_target_at(&hit))
                .or_else(|| app.playlist_page_menu_target())
                .or_else(|| app.mix_page_menu_target())
                .or_else(|| app.radio_page_menu_target())?;
            let items = app.context_menu_items(&target);
            Some((target, items))
        })
    });
    let Some((target, items)) = resolved else {
        return;
    };
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    for (id, label, enabled) in &items {
        let w = wide(label);
        let flags = if *enabled { MF_STRING } else { MF_STRING | MF_GRAYED | MF_DISABLED };
        AppendMenuW(menu, flags, *id as usize, w.as_ptr());
    }
    let mut pt = POINT { x: cx, y: cy };
    ClientToScreen(hwnd, &mut pt);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, ptr::null());
    DestroyMenu(menu);
    if cmd != 0 {
        APP.with(|a| {
            if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                app.apply_menu_cmd(cmd as u32, target);
            }
        });
        InvalidateRect(hwnd, ptr::null(), 0);
    }
}

/// Paints sidebar + top bar into the existing back buffer and blits only those
/// two rectangles to the window (hover fades on navigation chrome).
fn present_chrome_direct(hwnd: HWND) -> bool {
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return false;
        }
    }
    APP.with(|a| {
        let mut borrow = a.try_borrow_mut().ok();
        let Some(app) = borrow.as_mut().and_then(|o| o.as_mut()) else {
            return false;
        };
        let l = app.current_layout();
        let Some(bb) = app.backbuffer.take() else {
            return false;
        };
        if bb.w != app.width || bb.h != app.height {
            app.backbuffer = Some(bb);
            return false;
        }
        {
            let g = G::from_hdc(bb.dc);
            views::paint_chrome_only(app, &g, &l);
        }
        let hdc = unsafe { GetDC(hwnd) };
        if !hdc.is_null() {
            bb.present_rect(hdc, views::sidebar_visible_rect(&l));
            bb.present_rect(hdc, l.topbar);
            unsafe { ReleaseDC(hwnd, hdc) };
        }
        app.backbuffer = Some(bb);
        true
    })
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // A panic must never unwind across the FFI boundary (that aborts the
    // process); catch it, let the panic hook write crash.log, and continue.
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wnd_proc_inner(hwnd, msg, wp, lp))) {
        Ok(r) => r,
        Err(_) => 0,
    }
}

unsafe extern "system" fn wnd_proc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    #[cfg(debug_assertions)]
    trace(&format!("msg {msg:04X} wp {wp:X} lp {lp:X}"));
    match msg {
        WM_ERASEBKGND => 1,
        WM_MOVE => {
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if app.snow_shown && !app.snow_hwnd.is_null() {
                        let mut pt = POINT { x: 0, y: 0 };
                        unsafe {
                            ClientToScreen(hwnd, &mut pt);
                            let _ = SetWindowPos(
                                app.snow_hwnd,
                                ptr::null_mut(),
                                pt.x,
                                pt.y,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
            });
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SIZE => {
            let w = (lp & 0xFFFF) as i32;
            let h = ((lp >> 16) & 0xFFFF) as i32;
            let mut show_mini = false;
            let mut hide_mini = false;
            let mut background = false;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if w == 0 && h == 0 {
                        // Main window minimized: pop up the compact vinyl player.
                        show_mini = auto_show_mini(app.mini_open, app.settings.mini_auto_on_minimize);
                    } else if w > 0 && h > 0 {
                        app.width = w;
                        app.height = h;
                        place_vibe_edit(app);
                        // Main window restored: close an auto-shown mini player.
                        hide_mini = app.mini_open && app.mini_auto;
                    }
                    // Начальный WM_SIZE присодит ещё до ShowWindow: тогда окно
                    // невидимо лишь потому, что его ещё не показали — фон тогда не нужен.
                    if IsWindowVisible(hwnd) != 0 {
                        app.update_background_state(hwnd);
                    }
                    background = app.background;
                }
            });
            if show_mini {
                PostMessageW(hwnd, WM_APP_MINI, 1, 0);
            } else if hide_mini {
                PostMessageW(hwnd, WM_APP_MINI, 0, 0);
            }
            if !background {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_GETMINMAXINFO => {
            let mmi = lp as *mut MINMAXINFO;
            if !mmi.is_null() {
                let dpi = APP.with(|a| {
                    a.try_borrow()
                        .ok()
                        .and_then(|b| b.as_ref().map(|x| x.dpi))
                        .unwrap_or(96)
                });
                let (mw, mh) = widgets::min_window_size(dpi);
                (*mmi).ptMinTrackSize = POINT { x: mw, y: mh };
            }
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wp as *mut c_void;
            unsafe {
                SetTextColor(hdc, colorref(theme::TEXT));
                SetBkColor(hdc, colorref(theme::CARD));
            }
            card_brush() as LRESULT
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_xy(lp);
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                TrackMouseEvent(&mut tme);
            }
            let mut full = false;
            let mut dragging = false;
            let mut dirty_chrome = false;
            let mut dirty_content: Option<Rect> = None;
            let mut dirty_player: Option<Rect> = None;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if let Some(d) = app.scrollbar_drag {
                        let sc = views::scrollbar_drag_scroll(y, d.grab_dy, d.track, d.thumb_h, d.total, d.view);
                        app.nav.set_scroll(sc);
                        app.scroll_visual = sc as f32;
                        app.reset_hover();
                        dirty_content = Some(app.current_layout().content);
                    } else if let Some((id, tr)) = app.sound_drag {
                        app.set_sound_from_x(id, tr, x);
                        app.reset_hover();
                        dragging = true;
                    } else if app.viz_delay_drag {
                        app.set_viz_delay_from_x(x);
                        app.reset_hover();
                        dragging = true;
                    } else if app.mini_size_drag {
                        app.set_mini_size_from_x(x);
                        app.reset_hover();
                        dragging = true;
                    } else if app.viz_strength_drag.is_some() {
                        app.set_viz_strength_from_x(x);
                        app.reset_hover();
                        dragging = true;
                    } else if let Some((start_ang, start_prog)) = app.vinyl_drag {
                        // Rotate the arm around its pivot: the stylus follows the
                        // cursor's angle around the pivot 1:1 along the arc.
                        app.vinyl_progress = views::vinyl_drag_progress(
                            app.width, app.height, app.dpi, start_ang, start_prog, x, y,
                        );
                        app.reset_hover();
                        dragging = true;
                    } else {
                        let (top_hit, grp) = match app.hits.hit_ex(x, y) {
                            Some((h, g)) => (Some(h.clone()), g),
                            None => (None, None),
                        };
                        let target = top_hit.as_ref().map(|h| HoverTarget::new(h, grp));
                        let old_hit = app.hover.clone();
                        let over_slider = matches!(top_hit, Some(widgets::Hit::MiniSizeSlider));
                        if over_slider {
                            app.show_mini_preview();
                        } else if app.mini_preview {
                            app.leave_mini_preview();
                        }
                        let in_arm_ui = app.vinyl_open
                            && matches!(
                                top_hit.as_ref(),
                                Some(
                                    widgets::Hit::VinylArmZone
                                        | widgets::Hit::VinylArmPrev
                                        | widgets::Hit::VinylArmNext
                                        | widgets::Hit::VinylArm
                                )
                            );
                        if in_arm_ui {
                            if !app.vinyl_arm_ui {
                                app.vinyl_arm_ui = true;
                                app.vinyl_arm_ui_since = Some(Instant::now());
                                full = true;
                            }
                        } else if app.vinyl_arm_ui {
                            app.vinyl_arm_ui = false;
                            app.vinyl_arm_ui_since = None;
                            full = true;
                        }
                        let in_skins_ui = app.vinyl_open
                            && !app.tonearm_catalog_open
                            && matches!(
                                top_hit.as_ref(),
                                Some(widgets::Hit::VinylSkinsZone | widgets::Hit::VinylSkinsBtn)
                            );
                        if in_skins_ui {
                            if !app.vinyl_skins_ui {
                                app.vinyl_skins_ui = true;
                                app.vinyl_skins_ui_since = Some(Instant::now());
                                full = true;
                            }
                        } else if app.vinyl_skins_ui {
                            app.vinyl_skins_ui = false;
                            app.vinyl_skins_ui_since = None;
                            full = true;
                        }
                        let mut hover_changed = false;
                        if target != app.hover_target {
                            if let Some(old) = app.hover_target.take() {
                                app.hover_left = Some((old, Instant::now()));
                            }
                            app.hover_since = if top_hit.is_some() { Some(Instant::now()) } else { None };
                            app.hover_target = target;
                            app.hover = top_hit.clone();
                            hover_changed = true;
                        } else if app.hover != top_hit {
                            app.hover = top_hit.clone();
                            hover_changed = true;
                        }
                        if hover_changed {
                            for h in [old_hit.as_ref(), top_hit.as_ref()].into_iter().flatten() {
                                match widgets::hover_region(h) {
                                    widgets::HoverRegion::Full => full = true,
                                    widgets::HoverRegion::Chrome => dirty_chrome = true,
                                    widgets::HoverRegion::Content => {
                                        dirty_content = Some(app.current_layout().content);
                                    }
                                    widgets::HoverRegion::Player => {
                                        dirty_player = Some(app.current_layout().player);
                                    }
                                }
                            }
                        }
                    }
                }
            });
            if dragging || full {
                InvalidateRect(hwnd, ptr::null(), 0);
            } else {
                if dirty_chrome {
                    present_chrome_direct(hwnd);
                }
                if let Some(c) = dirty_content {
                    let rc = RECT { left: c.x, top: c.y, right: c.right(), bottom: c.bottom() };
                    InvalidateRect(hwnd, &rc, 0);
                }
                if let Some(p) = dirty_player {
                    let rc = RECT { left: p.x, top: p.y, right: p.right(), bottom: p.bottom() };
                    InvalidateRect(hwnd, &rc, 0);
                }
            }
            0
        }
        WM_MOUSELEAVE => {
            let mut full = false;
            let mut dirty_chrome = false;
            let mut dirty_content: Option<Rect> = None;
            let mut dirty_player: Option<Rect> = None;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    let old_hit = app.hover.clone();
                    let mut changed = false;
                    if app.hover.is_some() || app.hover_target.is_some() || app.hover_since.is_some() {
                        app.clear_hover();
                        changed = true;
                    }
                    if app.vinyl_arm_ui || app.vinyl_arm_ui_since.is_some() {
                        app.vinyl_arm_ui = false;
                        app.vinyl_arm_ui_since = None;
                        full = true;
                    }
                    if app.vinyl_skins_ui || app.vinyl_skins_ui_since.is_some() {
                        app.vinyl_skins_ui = false;
                        app.vinyl_skins_ui_since = None;
                        full = true;
                    }
                    if app.mini_preview && !app.mini_size_drag {
                        app.leave_mini_preview();
                    }
                    if changed {
                        if let Some(h) = old_hit.as_ref() {
                            let l = app.current_layout();
                            match widgets::hover_region(h) {
                                widgets::HoverRegion::Full => full = true,
                                widgets::HoverRegion::Chrome => dirty_chrome = true,
                                widgets::HoverRegion::Content => dirty_content = Some(l.content),
                                widgets::HoverRegion::Player => dirty_player = Some(l.player),
                            }
                        }
                    }
                }
            });
            if full {
                InvalidateRect(hwnd, ptr::null(), 0);
            } else {
                if dirty_chrome {
                    present_chrome_direct(hwnd);
                }
                if let Some(c) = dirty_content {
                    let rc = RECT { left: c.x, top: c.y, right: c.right(), bottom: c.bottom() };
                    InvalidateRect(hwnd, &rc, 0);
                }
                if let Some(p) = dirty_player {
                    let rc = RECT { left: p.x, top: p.y, right: p.right(), bottom: p.bottom() };
                    InvalidateRect(hwnd, &rc, 0);
                }
            }
            0
        }
        WM_ACTIVATE => {
            // Возврат в окно: сразу сверяем «Мне нравится» — трек мог быть
            // добавлен в браузере или на другом устройстве только что.
            if (wp as usize & 0xFFFF) != 0 {
                APP.with(|a| {
                    if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                        app.kick_likes_sync();
                    }
                });
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_xy(lp);
            let mut field_inv: Option<Rect> = None;
            let mut handled = false;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.kick_likes_sync();
                    if app.update.modal() {
                        // Модальный оверлей обновления: клики только по его кнопкам.
                        app.pressed = app.hits.hit(x, y).cloned();
                        field_inv = Some(Rect::new(0, 0, app.width, app.height));
                        handled = true;
                        return;
                    }
                    let l = app.current_layout();
                    if app.login.is_none() && !app.vinyl_open {
                        if l.search_edit.contains(x, y) {
                            app.focus_text_field(TextFocus::Search);
                            app.search_field.caret = app.search_field.text.len();
                            app.search_field.anchor = None;
                            field_inv = Some(l.topbar);
                            handled = true;
                            return;
                        }
                        if app.view == View::Settings {
                            let lay = widgets::settings_layout(l.content, app.dpi, app.scroll_px());
                            for i in 0..3 {
                                if lay.ai_edits[i].contains(x, y) {
                                    app.focus_text_field(TextFocus::Ai(ai_field_id(i)));
                                    app.ai_fields[i].caret = app.ai_fields[i].text.len();
                                    app.ai_fields[i].anchor = None;
                                    field_inv = Some(l.content);
                                    handled = true;
                                    return;
                                }
                            }
                            if lay.import_edit.contains(x, y) {
                                app.focus_text_field(TextFocus::Import);
                                app.import_field.caret = app.import_field.text.len();
                                app.import_field.anchor = None;
                                field_inv = Some(l.content);
                                handled = true;
                                return;
                            }
                        }
                        if app.view == View::Home && crate::is_spotify_profile() {
                            if let Some(r) = app.sp_client_rect {
                                if r.contains(x, y) {
                                    app.focus_text_field(TextFocus::SpotifyClient);
                                    app.spotify_client_field.caret = app.spotify_client_field.text.len();
                                    app.spotify_client_field.anchor = None;
                                    field_inv = Some(l.content);
                                    handled = true;
                                    return;
                                }
                            }
                        }
                    }
                    if app.text_focus != TextFocus::None {
                        app.blur_text_field();
                    }
                    if app.login.is_none()
                        && !app.vinyl_open
                        && matches!(app.hits.hit(x, y), Some(widgets::Hit::ScrollbarThumb))
                    {
                        if let Some(info) = app.scroll_info {
                            if let Some((track, thumb)) =
                                views::scrollbar_rects(l.content, info, app.scroll_px(), app.dpi)
                            {
                                app.scrollbar_drag = Some(widgets::ScrollbarDrag {
                                    grab_dy: y - thumb.y,
                                    track,
                                    thumb_h: thumb.h,
                                    total: info.total,
                                    view: info.view,
                                });
                                app.pressed = None;
                                app.reset_hover();
                                unsafe {
                                    SetCapture(hwnd);
                                }
                                field_inv = Some(l.content);
                                handled = true;
                                return;
                            }
                        }
                    }
                    app.pressed = app.hits.hit(x, y).cloned();
                    match app.pressed.clone() {
                        Some(widgets::Hit::MiniSizeSlider) => {
                            app.pressed = None;
                            app.mini_size_drag = true;
                            app.set_mini_size_from_x(x);
                        }
                        Some(widgets::Hit::VizStrength(place)) => {
                            app.pressed = None;
                            app.viz_strength_drag = Some((place as usize).min(2));
                            app.set_viz_strength_from_x(x);
                        }
                        Some(widgets::Hit::VizDelaySlider) => {
                            app.pressed = None;
                            app.viz_delay_drag = true;
                            app.set_viz_delay_from_x(x);
                        }
                        Some(widgets::Hit::SoundSlider(id)) => {
                            app.pressed = None;
                            if let Some(row) = app.sound_rows.iter().rev().find(|r| r.id == id) {
                                let tr = row.track;
                                app.sound_drag = Some((id, tr));
                                app.set_sound_from_x(id, tr, x);
                            }
                        }
                        Some(widgets::Hit::VinylArm) => {
                            // Grab the tonearm/needle seek arc: remember the cursor
                            // angle around the pivot and the progress until release.
                            app.pressed = None;
                            let ang = views::vinyl_arm_pointer_angle(app.width, app.height, app.dpi, x, y);
                            app.vinyl_drag = Some((ang, app.vinyl_progress));
                        }
                        _ => {}
                    }
                    if app.pressed.is_some()
                        || app.vinyl_drag.is_some()
                        || app.mini_size_drag
                        || app.viz_strength_drag.is_some()
                        || app.viz_delay_drag
                        || app.sound_drag.is_some()
                    {
                        unsafe {
                            SetCapture(hwnd);
                        }
                    }
                }
            });
            if handled {
                if let Some(r) = field_inv {
                    let rc = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
                    InvalidateRect(hwnd, &rc, 0);
                }
                return 0;
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_xy(lp);
            let mut was_scrollbar = false;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    was_scrollbar = app.scrollbar_drag.take().is_some();
                }
            });
            if was_scrollbar {
                unsafe {
                    ReleaseCapture();
                }
                let mut cr = None;
                APP.with(|a| {
                    if let Some(app) = a.try_borrow().ok().as_ref().and_then(|o| o.as_ref()) {
                        cr = Some(app.current_layout().content);
                    }
                });
                if let Some(r) = cr {
                    let rc = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
                    InvalidateRect(hwnd, &rc, 0);
                }
                return 0;
            }
            unsafe {
                ReleaseCapture();
            }
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if app.sound_drag.take().is_some() {
                        app.settings.fx = app.fx.clone();
                        if let Err(e) = store::save_settings(&app.settings) {
                            append_log(&app.log_path, &format!("save settings failed: {e}"));
                        }
                        app.settings_dirty = None;
                    } else if app.viz_delay_drag {
                        app.viz_delay_drag = false;
                        if let Err(e) = store::save_settings(&app.settings) {
                            append_log(&app.log_path, &format!("save settings failed: {e}"));
                        }
                        app.settings_dirty = None;
                    } else if app.viz_strength_drag.take().is_some() {
                        if let Err(e) = store::save_settings(&app.settings) {
                            append_log(&app.log_path, &format!("save settings failed: {e}"));
                        }
                        app.settings_dirty = None;
                    } else if app.mini_size_drag {
                        app.mini_size_drag = false;
                        let over_slider =
                            matches!(app.hits.hit(x, y), Some(widgets::Hit::MiniSizeSlider));
                        if app.mini_preview && !over_slider {
                            app.leave_mini_preview();
                        }
                        if let Err(e) = store::save_settings(&app.settings) {
                            append_log(&app.log_path, &format!("save settings failed: {e}"));
                        }
                        app.settings_dirty = None;
                    } else if app.vinyl_drag.take().is_some() {
                        // Commit the seek position chosen by dragging the arm.
                        if app.length_ms > 0 {
                            let ms = (app.vinyl_progress.clamp(0.0, 1.0) * app.length_ms as f32).round() as u64;
                            app.seek_to(ms);
                        } else {
                            app.vinyl_progress = 0.0;
                        }
                    } else {
                        let pressed = app.pressed.take();
                        let released = app.hits.hit(x, y).cloned();
                        if let (Some(p), Some(r)) = (pressed, released) {
                            if p == r {
                                app.on_hit(r, x, y);
                            }
                        }
                    }
                }
            });
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_RBUTTONUP => {
            let (x, y) = mouse_xy(lp);
            let login_open = APP.with(|a| {
                a.try_borrow().ok().as_ref().and_then(|o| o.as_ref()).map(|app| app.login.is_some() || app.update.modal()).unwrap_or(false)
            });
            if !login_open {
                show_context_menu(hwnd, x, y);
            }
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.scrollbar_drag = None;
                }
            });
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) & 0xFFFF) as u16 as i16 as i32;
            if delta == 0 {
                return 0;
            }
            // В WM_MOUSEWHEEL координаты экранные; переводим их в клиентские,
            // чтобы понять, находится ли курсор над открытой панелью очереди.
            let mut pt = POINT {
                x: (lp & 0xFFFF) as u16 as i16 as i32,
                y: ((lp >> 16) & 0xFFFF) as u16 as i16 as i32,
            };
            unsafe {
                ScreenToClient(hwnd, &mut pt);
            }
            let mut content_rect: Option<Rect> = None;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if app.login.is_some() || app.vinyl_open || app.update.modal() {
                        return;
                    }
                    // Колесо над панелью очереди прокручивает саму очередь,
                    // а не список треков под ней.
                    if app.queue_open
                        && matches!(
                            app.hits.hit(pt.x, pt.y),
                            Some(widgets::Hit::QueuePanel) | Some(widgets::Hit::QueueRow { .. })
                        )
                    {
                        let qstep = (-(delta as i32) * s(120, app.dpi)) / 120;
                        if qstep != 0 {
                            let next = (app.queue_scroll + qstep).clamp(0, app.queue_scroll_max);
                            if next != app.queue_scroll {
                                app.queue_scroll = next;
                                content_rect = Some(app.current_layout().content);
                            }
                        }
                        return;
                    }
                    // 120 единиц = один щелчок = 120 dp; поддерживаем дробные
                    // дельты тачпадов, накапливая остаток между событиями.
                    app.wheel_accum += -(delta as f32) * (s(120, app.dpi) as f32) / 120.0;
                    let step = app.wheel_accum.trunc();
                    app.wheel_accum -= step;
                    if step != 0.0 {
                        app.nav.scroll_by(step as i32);
                        content_rect = Some(app.current_layout().content);
                    }
                }
            });
            if let Some(r) = content_rect {
                let rc = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
                InvalidateRect(hwnd, &rc, 0);
            }
            0
        }
        WM_COMMAND => 0,
        WM_CHAR => {
            let mut changed = false;
            let mut inv: Option<Rect> = None;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if app.login.is_none() && !app.vinyl_open && app.text_focus != TextFocus::None {
                        if let Some(ch) = char::from_u32(wp as u32) {
                            if !ch.is_control() {
                                changed = app.text_char(ch);
                                if changed {
                                    let l = app.current_layout();
                                    inv = app.text_field_rect(&l).or(Some(l.topbar));
                                }
                            }
                        }
                    }
                }
            });
            if changed {
                if let Some(r) = inv {
                    let rc = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
                    InvalidateRect(hwnd, &rc, 0);
                } else {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            0
        }
        WM_KEYDOWN => {
            let alt = unsafe { GetKeyState(VK_MENU) } < 0;
            let ctrl = unsafe { GetKeyState(VK_CONTROL) } < 0;
            let shift = unsafe { GetKeyState(VK_SHIFT) } < 0;
            let mut handled = true;
            let mut handled_by_field = false;
            let mut field_rect: Option<Rect> = None;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if app.login.is_some() {
                        // Only Esc works in the sign-in overlay; shortcut keys
                        // must not touch playback/navigation behind it.
                        if wp == VK_ESCAPE {
                            app.login_cancel();
                        }
                        return;
                    }
                    if app.update.modal() {
                        // В оверлее обновления Esc/Enter закрывают его («Позже»),
                        // остальные горячие клавиши не трогают плеер под ним.
                        if wp == VK_ESCAPE || wp == VK_RETURN {
                            app.update_later();
                        }
                        handled = true;
                        return;
                    }
                    if app.text_focus != TextFocus::None && !app.vinyl_open {
                        if app.text_key(wp as usize, ctrl, shift) {
                            handled_by_field = true;
                            handled = true;
                            let l = app.current_layout();
                            field_rect = app.text_field_rect(&l);
                            return;
                        }
                        // Пробел в поле вставляется через WM_CHAR, а не
                        // переключает воспроизведение; Ctrl+F не крадёт фокус.
                        if (wp == VK_SPACE && !ctrl && !alt) || (wp == VK_F && ctrl) {
                            handled_by_field = true;
                            handled = true;
                            return;
                        }
                    }
                    match wp {
                        VK_LEFT if alt => {
                            if app.nav.back() {
                                app.sync_view();
                            }
                        }
                        VK_RIGHT if alt => {
                            if app.nav.forward() {
                                app.sync_view();
                            }
                        }
                        VK_LEFT if ctrl => app.prev_track(),
                        VK_RIGHT if ctrl => app.next_manual(),
                        VK_LEFT => {
                            let step = if shift { 30000 } else { 5000 };
                            let p = app.position_ms.saturating_sub(step);
                            app.seek_to(p);
                        }
                        VK_RIGHT => {
                            let step = if shift { 30000 } else { 5000 };
                            let p = app.position_ms.saturating_add(step);
                            app.seek_to(p);
                        }
                        VK_SPACE => app.toggle_play_pause(),
                        VK_ESCAPE => {
                            if app.tonearm_catalog_open {
                                app.close_tonearm_catalog();
                            } else if app.vinyl_open {
                                app.close_vinyl();
                            } else if app.vibe_panel_open {
                                app.close_vibe_panel();
                            } else if app.queue_open {
                                app.toggle_queue();
                            } else if app.nav.back() {
                                app.sync_view();
                            }
                        }
                        VK_F if ctrl => {
                            app.focus_text_field(TextFocus::Search);
                            app.search_field.caret = app.search_field.text.len();
                            app.search_field.anchor = None;
                        }
                        _ => handled = false,
                    }
                } else {
                    handled = false;
                }
            });
            if handled_by_field {
                if wp == VK_RETURN || wp == VK_ESCAPE {
                    InvalidateRect(hwnd, ptr::null(), 0);
                } else if let Some(r) = field_rect {
                    let rc = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
                    InvalidateRect(hwnd, &rc, 0);
                }
                return 0;
            }
            if handled {
                InvalidateRect(hwnd, ptr::null(), 0);
                0
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_DPICHANGED => {
            let new_dpi = (wp & 0xFFFF) as u32;
            let rc = unsafe { *(lp as *const RECT) };
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if new_dpi >= 72 {
                        app.dpi = new_dpi;
                    }
                    unsafe {
                        SetWindowPos(hwnd, ptr::null_mut(), rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top, SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                    place_vibe_edit(app);
                }
            });
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                APP.with(|a| {
                    if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                        let stale = app
                            .backbuffer
                            .as_ref()
                            .map(|b| b.w != app.width || b.h != app.height)
                            .unwrap_or(true);
                        if stale {
                            app.backbuffer = BackBuffer::new(hdc, app.width, app.height);
                        }
                        // Partial repaints when the back buffer is warm: the
                        // invalidation rect tells us what changed (player bar,
                        // content area during scroll, or both while playing).
                        let l = app.current_layout();
                        let pr = l.player;
                        let c = l.content;
                        let rc = ps.rcPaint;
                        let dirty = Rect::new(rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top);
                        let both = Rect::new(
                            c.x.min(pr.x),
                            c.y.min(pr.y),
                            c.right().max(pr.right()) - c.x.min(pr.x),
                            c.bottom().max(pr.bottom()) - c.y.min(pr.y),
                        );
                        // Full-window overlays (sign-in / vinyl) own the whole
                        // frame: never patch only the player or content rects
                        // over them, or those patches flash through the overlay.
                        let overlay = app.login.is_some()
                            || app.vinyl_open
                            || app.vinyl_t > 0.001
                            || app.update.modal();
                        let warm = !stale && app.first_paint_ms.is_some() && dirty.w > 0 && dirty.h > 0 && !overlay;
                        let partial = if !warm {
                            0u8
                        } else if dirty == pr {
                            1
                        } else if dirty == c {
                            2
                        } else if dirty == both {
                            3
                        } else {
                            0
                        };
                        if let Some(bb) = app.backbuffer.take() {
                            let g = G::from_hdc(bb.dc);
                            let perf = app.perf;
                            let t0 = Instant::now();
                            match partial {
                                1 => views::paint_player_only(app, &g, pr, &l),
                                2 => views::paint_content_only(app, &g, &l),
                                3 => views::paint_content_and_player(app, &g, &l),
                                _ => views::paint(app, &g),
                            }
                            drop(g);
                            let t1 = Instant::now();
                            match partial {
                                1 => bb.present_rect(hdc, pr),
                                2 => bb.present_rect(hdc, c),
                                3 => {
                                    bb.present_rect(hdc, c);
                                    bb.present_rect(hdc, pr);
                                }
                                _ => bb.present(hdc),
                            }
                            let t2 = Instant::now();
                            if perf {
                                perf_log(
                                    app,
                                    &format!(
                                        "paint {} paint_us={} present_us={}",
                                        match partial {
                                            1 => "player",
                                            2 => "content",
                                            3 => "both",
                                            _ => "full",
                                        },
                                        (t1 - t0).as_micros(),
                                        (t2 - t1).as_micros()
                                    ),
                                );
                            }
                            app.backbuffer = Some(bb);
                        }
                        if app.first_paint_ms.is_none() {
                            let ms = app.started.elapsed().as_millis();
                            app.first_paint_ms = Some(ms);
                            append_log(&app.log_path, &format!("{ms} first_paint"));
                        }
                    }
                });
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_TIMER => {
            if wp == TIMER_EXIT {
                DestroyWindow(hwnd);
            } else if wp == TIMER_ID {
                let mut tick = false;
                let mut player: Option<Rect> = None;
                let mut redraw = false;
                let mut field_inv: Option<Rect> = None;
                let mut expire_rect: Option<Rect> = None;
                let mut background = false;
                APP.with(|a| {
                    if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                        app.listen_tick();
                        background = app.background;
                        let modal_before = app.update.modal();
                        app.update_auto_tick();
                        if app.update.modal() && !modal_before {
                            redraw = true;
                        }
                        if !background && app.login.is_none() {
                            let q_before = app.search_query.clone();
                            let v_before = app.view.clone();
                            let loading_before = app.search_loading;
                            let res_before = app.search_results.is_some();
                            let err_before = app.search_error.clone();
                            let tick_changed = app.search_tick();
                            if app.settings_tick() {
                                // Настройки сохраняются на диск, кадр не нужен.
                            }
                            if tick_changed {
                                let global_changed = app.search_query != q_before
                                    || app.view != v_before
                                    || app.search_loading != loading_before
                                    || app.search_results.is_some() != res_before
                                    || app.search_error != err_before;
                                if global_changed {
                                    redraw = true;
                                } else if app.text_focus != TextFocus::None {
                                    let l = app.current_layout();
                                    field_inv = app.text_field_rect(&l);
                                }
                            }
                        } else if let Some(st) = app.login.as_mut() {
                            if !background {
                                let now = Instant::now();
                                if st.is_expired(now) {
                                    st.mark_expired();
                                    redraw = true;
                                }
                                let mut timed_out = false;
                                if let Some(t) = st.copied_until {
                                    if now >= t {
                                        st.copied_until = None;
                                        timed_out = true;
                                    }
                                }
                                if let Some(t) = st.link_copied_until {
                                    if now >= t {
                                        st.link_copied_until = None;
                                        timed_out = true;
                                    }
                                }
                                if timed_out {
                                    redraw = true;
                                }
                            }
                        }
                        app.sync_discord();
                        if let Some((kind, at)) = app.wave_wait {
                            if now_ms() >= at
                                && matches!(app.wave_mode, WaveMode::Idle)
                                && matches!(app.vibe_mode, WaveMode::Idle)
                            {
                                app.wave_wait = None;
                                app.resume_waiting_wave(kind);
                            }
                        }
                        if let Some((text, until)) = &app.notice {
                            if Instant::now() >= *until {
                                if app.status_text == *text {
                                    app.status_text.clear();
                                }
                                app.notice = None;
                                if !background && !app.vinyl_open && app.vinyl_t <= 0.001 {
                                    expire_rect = Some(app.current_layout().player);
                                }
                            }
                        }
                        if app.want_playing && app.login.is_none() {
                            let _ = app.tx_audio.send(AudioCmd::Query);
                            tick = true;
                            // Playing frames already come from the 60 fps direct
                            // path; paused frames change only on input. Invalidate
                            // only while loading/buffering before the first frame.
                            let overlay = app.vinyl_open || app.vinyl_t > 0.001;
                            if !background && !overlay && !app.paused && !app.audio_playing {
                                player = Some(app.current_layout().player);
                            }
                        }
                        if app.mini_open && !app.mini_hwnd.is_null() {
                            let mh = app.mini_hwnd;
                            views::present_mini(app, mh);
                        }
                    }
                });
                if !background {
                    if redraw {
                        InvalidateRect(hwnd, ptr::null(), 0);
                    } else if let Some(r) = field_inv {
                        let rc = RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
                        InvalidateRect(hwnd, &rc, 0);
                    }
                    if let Some(p) = expire_rect {
                        let rc = RECT { left: p.x, top: p.y, right: p.right(), bottom: p.bottom() };
                        InvalidateRect(hwnd, &rc, 0);
                    }
                    if tick {
                        if let Some(p) = player {
                            let rc = RECT { left: p.x, top: p.y, right: p.right(), bottom: p.bottom() };
                            InvalidateRect(hwnd, &rc, 0);
                        }
                    }
                }
            } else if wp == TIMER_ANIM {
                let mut dirty = AnimDirty::None;
                let mut player: Option<Rect> = None;
                let mut content: Option<Rect> = None;
                let mut direct = false;
                APP.with(|a| {
                    if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                        if app.update.modal() {
                            // Модальный оверлей обновления: анимации под ним не
                            // крутятся (кадр перерисовывается по событиям/прогрессу).
                            dirty = AnimDirty::None;
                        } else {
                            dirty = app.anim_tick(Instant::now());
                        }
                        if matches!(dirty, AnimDirty::Full) {
                            place_vibe_edit(app);
                        }
                        let l = app.current_layout();
                        match dirty {
                            AnimDirty::Player => {
                                // 60 fps playback frame: patch the player bar and the
                                // playing row equalizer directly in the back buffer and
                                // blit only those patches, so no WM_PAINT queueing delay
                                // slows the bars down.
                                if app.audio_playing
                                    && !app.paused
                                    && !app.background
                                    && !app.vinyl_open
                                    && app.vinyl_t <= 0.001
                                    && IsWindowVisible(hwnd) != 0
                                    && IsIconic(hwnd) == 0
                                {
                                    if let Some(bb) = app.backbuffer.take() {
                                        if bb.w == app.width && bb.h == app.height {
                                            let g = G::from_hdc(bb.dc);
                                            views::paint_player_only(app, &g, l.player, &l);
                                            let marks = app.eq_marks.clone();
                                            views::paint_eq_marks(app, &g, &marks);
                                            drop(g);
                                            let hdc = GetDC(hwnd);
                                            if !hdc.is_null() {
                                                bb.present_rect(hdc, l.player);
                                                for m in &marks {
                                                    bb.present_rect(hdc, m.clip);
                                                }
                                                ReleaseDC(hwnd, hdc);
                                            }
                                            direct = true;
                                            app.backbuffer = Some(bb);
                                        } else {
                                            app.backbuffer = Some(bb);
                                        }
                                    }
                                }
                                if !direct {
                                    player = Some(l.player);
                                }
                            }
                            AnimDirty::Content => {
                                content = Some(l.content);
                                if app.audio_playing && !app.paused {
                                    player = Some(l.player);
                                }
                            }
                            AnimDirty::ContentAndPlayer => {
                                content = Some(l.content);
                                player = Some(l.player);
                            }
                            AnimDirty::Chrome | AnimDirty::Full | AnimDirty::None => {}
                        }
                        if app.mini_dirty && app.mini_open && !app.mini_hwnd.is_null() {
                            app.mini_dirty = false;
                            let mh = app.mini_hwnd;
                            views::present_mini(app, mh);
                        }
                        app.snow_step(hwnd);
                    }
                });
                if matches!(dirty, AnimDirty::Chrome) && present_chrome_direct(hwnd) {
                    dirty = AnimDirty::None;
                }
                if direct {
                    dirty = AnimDirty::None;
                }
                match dirty {
                    AnimDirty::Chrome => {}
                    AnimDirty::Full => {
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                    AnimDirty::Content | AnimDirty::Player | AnimDirty::ContentAndPlayer => {
                        if let Some(c) = content {
                            let rc = RECT { left: c.x, top: c.y, right: c.right(), bottom: c.bottom() };
                            InvalidateRect(hwnd, &rc, 0);
                        }
                        if let Some(p) = player {
                            let rc = RECT { left: p.x, top: p.y, right: p.right(), bottom: p.bottom() };
                            InvalidateRect(hwnd, &rc, 0);
                        }
                    }
                    AnimDirty::None => {}
                }
            }
            0
        }
        WM_APP_SHOW_WINDOW => {
            show_main_window(hwnd);
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.hidden_to_tray = false;
                }
            });
            0
        }
        WM_APP_MINI => {
            let show = wp != 0;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    if show {
                        app.show_mini(true);
                    } else {
                        app.hide_mini();
                    }
                }
            });
            0
        }
        WM_APP_EVENT => {
            let drained: Vec<UiEvent> = match EVENTS.lock() {
                Ok(mut q) => q.drain(..).collect(),
                Err(_) => Vec::new(),
            };
            let mut background = false;
            let mut dirty = EventDirty::None;
            let mut player_rect: Option<Rect> = None;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.pending_events.extend(drained);
                    let evs: Vec<UiEvent> = app.pending_events.drain(..).collect();
                    for ev in evs {
                        let d = app.handle_event(ev);
                        if d > dirty {
                            dirty = d;
                        }
                    }
                    background = app.background;
                    if dirty == EventDirty::Player {
                        player_rect = Some(app.current_layout().player);
                    }
                }
            });
            if !background {
                match dirty {
                    EventDirty::Full => {
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                    EventDirty::Player => {
                        if let Some(p) = player_rect {
                            let rc = RECT { left: p.x, top: p.y, right: p.right(), bottom: p.bottom() };
                            InvalidateRect(hwnd, &rc, 0);
                        }
                    }
                    EventDirty::None => {}
                }
            }
            0
        }
        WM_APP_TRAY => {
            let event = (lp as usize) & 0xFFFF;
            match event {
                // WM_LBUTTONUP — toggle the main window.
                0x0202 => {
                    if IsWindowVisible(hwnd) != 0 {
                        ShowWindow(hwnd, SW_HIDE);
                        let mut show_mini = false;
                        APP.with(|a| {
                            if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                                app.hidden_to_tray = true;
                                show_mini = auto_show_mini(app.mini_open, app.settings.mini_auto_on_minimize);
                                app.update_background_state(hwnd);
                            }
                        });
                        if show_mini {
                            PostMessageW(hwnd, WM_APP_MINI, 1, 0);
                        }
                    } else {
                        show_main_window(hwnd);
                    }
                }
                // WM_RBUTTONUP — tray menu.
                0x0205 => {
                    show_tray_menu(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_HOTKEY => {
            let mut background = false;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    match wp {
                        1 => app.toggle_play_pause(),
                        2 => app.next_manual(),
                        3 => app.prev_track(),
                        4 => {
                            if app.want_playing && !app.paused {
                                app.toggle_play_pause();
                            }
                        }
                        _ => {}
                    }
                    background = app.background;
                }
            });
            if !background {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_CLOSE => {
            // X button / Alt+F4: hide to the tray when enabled, else persist and exit.
            let mut to_tray = false;
            let mut show_mini = false;
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.settings_flush();
                    app.persist_snapshot();
                    if app.settings.close_to_tray && app.tray_added {
                        app.hidden_to_tray = true;
                        to_tray = true;
                        show_mini = auto_show_mini(app.mini_open, app.settings.mini_auto_on_minimize);
                    }
                }
            });
            if to_tray {
                ShowWindow(hwnd, SW_HIDE);
                APP.with(|a| {
                    if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                        app.update_background_state(hwnd);
                    }
                });
                if show_mini {
                    PostMessageW(hwnd, WM_APP_MINI, 1, 0);
                }
            } else {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_EXITSIZEMOVE => {
            // The user finished dragging or resizing the window.
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.persist_snapshot();
                }
            });
            0
        }
        WM_DESTROY => {
            remove_tray_icon(hwnd);
            for id in 1..=4 {
                UnregisterHotKey(hwnd, id);
            }
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.listen_finalize();
                    app.listen_save();
                    app.settings_flush();
                    let _ = app.tx_audio.send(AudioCmd::Stop);
                    app.persist_snapshot();
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Formats one line of the crash log: unix timestamp plus panic location/message.
pub fn format_panic_line(info: &str, ts_secs: u64) -> String {
    format!("PANIC [{ts_secs}] {info}\n")
}

/// Installs the process-wide panic hook: every panic is appended to `crash_log`
/// (and mirrored to `YM_RS_TRACE` when that variable is set).
fn install_panic_hook(crash_log: std::path::PathBuf) {
    std::panic::set_hook(Box::new(move |info| {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let line = format_panic_line(&info.to_string(), ts);
        if let Some(parent) = crash_log.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&crash_log) {
            use std::io::Write;
            let _ = f.write_all(line.as_bytes());
        }
        if std::env::var("YM_RS_TRACE").is_ok() {
            trace(&line);
        }
    }));
}

/// Открывает URL в браузере по умолчанию (ShellExecuteW "open").
fn open_url_external(url: &str) -> bool {
    unsafe {
        let op = wide("open");
        let file = wide(url);
        let r = ShellExecuteW(ptr::null_mut(), op.as_ptr(), file.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL);
        r as isize > 32
    }
}

pub fn run(token: &str) -> Result<(), String> {
    #[cfg(debug_assertions)]
    {
        if let Ok(p) = std::env::var("YM_RS_TRACE") {
            if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                TRACE_FILE.with(|t| *t.borrow_mut() = Some(f));
            }
        }
    }
    // Panics are caught at the window-procedure boundary and logged here, so a
    // release build never dies silently with 0xc0000409.
    install_panic_hook(crate::config_dir().join("crash.log"));
    // Real audio-reactive visualizer: start the WASAPI loopback capture thread.
    crate::audio_eq::start();
    let cli = parse_cli(std::env::args().skip(1));
    let after_update = std::env::args().any(|a| a == "--after-update");
    let update_check_allowed = std::env::var("YM_RS_NO_UPDATE").is_err()
        && !std::env::args().any(|a| a == "--no-update-check");

    // Single instance: a second copy just wakes the first window and exits.
    // YM_RS_MUTEX overrides the mutex name (lets a test/second profile run alongside).
    // `--after-update` (started by the self-updater) waits a few seconds for the
    // previous process to exit and release the mutex instead of giving up at once.
    let mutex_name_text = std::env::var("YM_RS_MUTEX").unwrap_or_else(|_| MUTEX_NAME.to_string());
    let mutex_name = wide(&mutex_name_text);
    let mutex = unsafe {
        let tries: usize = if after_update { 40 } else { 0 };
        let mut acquired: HANDLE = ptr::null_mut();
        for attempt in 0..=tries {
            SetLastError(0);
            let m = CreateMutexW(ptr::null_mut(), 0, mutex_name.as_ptr());
            if m.is_null() {
                return Err("CreateMutexW failed".to_string());
            }
            if GetLastError() != ERROR_ALREADY_EXISTS {
                acquired = m;
                break;
            }
            CloseHandle(m);
            if attempt == tries {
                let cls = wide(CLASS_NAME);
                let existing = FindWindowW(cls.as_ptr(), ptr::null());
                if !existing.is_null() {
                    PostMessageW(existing, WM_APP_SHOW_WINDOW, 0, 0);
                }
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        acquired
    };

    let started = Instant::now();
    let log_path = store::startup_log_file();
    if let Some(dir) = log_path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&log_path, "0 start\n");

    let settings_on_start = store::load_settings();
    crate::set_active_profile(&settings_on_start.profile);
    crate::migrate_profiles();
    let loaded_snapshot = store::load_snapshot().unwrap_or_default();
    let snapshot_matches = loaded_snapshot.profile == crate::active_profile();
    let snapshot = if snapshot_matches {
        loaded_snapshot
    } else {
        store::Snapshot {
            profile: crate::active_profile().to_string(),
            account: loaded_snapshot.account.clone(),
            window: loaded_snapshot.window.clone(),
            ..Default::default()
        }
    };
    append_log(&log_path, &format!("{} snapshot_loaded", started.elapsed().as_millis()));

    let view = if cli.view.is_some() || snapshot_matches {
        initial_view(cli.view.as_deref(), &snapshot.last_view)
    } else {
        View::Home
    };

    unsafe {
        // Per-monitor DPI aware v2; harmless if unsupported.
        SetProcessDpiAwarenessContext(-4);
    }
    let mut dpi = unsafe { GetDpiForSystem() };
    if dpi < 72 {
        dpi = 96;
    }

    let mut x = CW_USEDEFAULT;
    let mut y = CW_USEDEFAULT;
    let mut w = s(1180, dpi);
    let mut h = s(760, dpi);
    let mut maximized = false;
    if let Some(ws) = snapshot.window.as_ref() {
        if ws.w >= s(980, dpi) && ws.h >= s(620, dpi) {
            x = ws.x;
            y = ws.y;
            w = ws.w;
            h = ws.h;
            maximized = ws.maximized;
        }
    }

    let offline = std::env::var("YM_RS_OFFLINE").map(|v| v == "1").unwrap_or(false);
    let dump_state = cli.dump_state.clone();
    let exit_after_ms = cli.exit_after_ms;
    // Without a saved token the window opens straight into the sign-in overlay;
    // stale account fields from the snapshot are ignored until the user signs in.
    let has_token = !token.trim().is_empty();
    let uid = if has_token {
        snapshot.account.as_ref().map(|a| a.uid.clone()).unwrap_or_default()
    } else {
        String::new()
    };
    let account = if has_token { snapshot.account.clone() } else { None };
    let login = if has_token { None } else { Some(login::LoginState::new(false)) };
    let last_view = snapshot.last_view.clone();
    let (liked_order, liked_tracks) = store::load_likes_cache();
    let mut liked: HashSet<String> = HashSet::new();
    for id in &liked_order {
        liked.insert(id.clone());
    }
    let tx_audio = crate::workers::spawn_audio(std::sync::Arc::new(|st: crate::workers::AudioState| {
        post_event(UiEvent::AudioState { pos_ms: st.pos_ms, len_ms: st.len_ms, mode: st.mode });
    }));
    let tx_prepare = crate::workers::spawn_prepare(std::sync::Arc::new(|p: crate::workers::Prepared| {
        post_event(UiEvent::Prepared { gen: p.gen, track_id: p.track_id, result: p.result, play: p.play, cache_freed: p.cache_freed, stream_url: p.stream_url });
    }));
    let tx_net = net::start_epoch(
        token.to_string(),
        std::sync::Arc::new(|(epoch, ev): (u64, net::NetEvent)| post_event(UiEvent::Net { epoch, ev })),
    );
    let profile_epoch = tx_net.epoch();
    let tx_img = image::start(std::sync::Arc::new(|ev: image::ImgEvent| {
        post_event(UiEvent::Cover { key: ev.key, ok: ev.ok })
    }));
    let wave = WaveState::new(store::load_wave_seen());
    let mixes_file_saved = crate::mixes::load_mixes();
    let mixes = mixes_file_saved
        .as_ref()
        .map(|f| f.mixes.clone())
        .unwrap_or_default();
    let mixes_built_ms = mixes_file_saved.as_ref().map(|f| f.built_ms).unwrap_or(0);
    let radios_file_saved = crate::radios::load();
    let saved_radios: Vec<crate::radios::Radio> = radios_file_saved
        .map(|f| f.radios)
        .unwrap_or_default();
    let weekly_saved = crate::weekly::load();
    let sp_on_start = if crate::is_spotify_profile() { crate::spotify::load_state() } else { crate::spotify::SpState::default() };
    let sp_liked_total_on_start = sp_on_start.status.as_ref().map(|s| s.liked_total).unwrap_or(sp_on_start.liked.len());
    let spotify_client_field_on_start = input::TextField::new(&settings_on_start.spotify_client_id);
    let vibe_ai_on_start = settings_on_start.ai_wave.enabled;
    crate::audio_eq::set_delay_ms(settings_on_start.viz_delay_ms as u32);
    let _ = tx_audio.send(AudioCmd::SetFx(settings_on_start.fx.clone()));
    let listen_path = store::listen_history_file();
    let listen = listen::ListenLog::load_from(&listen_path);
    let rewards_path = crate::rewards::rewards_file();
    let mut rewards = crate::rewards::load_from(&rewards_path);
    // Уже выбранные стили визуализатора — считаем «попробованными» (для «Неона»).
    for (pi, p) in viz::VizPlace::ALL.iter().enumerate() {
        let raw = match pi {
            0 => settings_on_start.viz_mini.style.as_str(),
            1 => settings_on_start.viz_player.style.as_str(),
            _ => settings_on_start.viz_bar.style.as_str(),
        };
        crate::rewards::note_viz_style(&mut rewards, pi, viz::resolve_style(*p, raw));
    }
    let volume = crate::load_volume();
    let rng_state = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x1234_5678_9ABC_DEF0)
        | 1;
    let app = App {
        view: view.clone(),
        nav: Nav::new(view),
        playlists: snapshot.playlists.clone(),
        offline,
        first_paint_ms: None,
        width: w,
        height: h,
        dpi,
        pending_events: Vec::new(),
        started,
        log_path: log_path.clone(),
        perf: std::env::var("YM_RS_PERF").is_ok(),
        snapshot,
        token: token.to_string(),
        login,
        login_gen: 0,
        login_cancel: None,
        import_field: input::TextField::default(),
        import_ui: crate::importer::ImportUi::default(),
        import_gen: 0,
        import_cancel: None,
        dump_state: dump_state.clone(),
        exit_after_ms,
        hits: widgets::Hits::default(),
        artist_intern: HashMap::new(),
        hover: None,
        hover_target: None,
        hover_left: None,
        pressed: None,
        uid,
        volume,
        position_ms: 0,
        length_ms: 0,
        account,
        liked_order,
        liked,
        liked_tracks,
        liked_loaded: true,
        likes_sync_inflight: false,
        likes_sync_last_ms: 0,
        likes_sync_retry_at_ms: 0,
        likes_toggle_pending: 0,
        likes_toggled_at: None,
        likes_seq: 0,
        likes_applied_seq: 0,
        rows: Vec::new(),
        rows_gen: 0,
        rows_source: None,
        loading: false,
        status_text: String::new(),
        notice: None,
        queue: None,
        queue_ctx: None,
        playing_item: None,
        want_playing: false,
        paused: false,
        play_gen: 0,
        prefetch_inflight: HashSet::new(),
        consecutive_errors: 0,
        tx_audio,
        tx_prepare,
        audio_playing: false,
        audio_active: false,
        rng_state,
        wave,
        wave_mode: WaveMode::Idle,
        wave_extend_advance: false,
        track_wave: None,
        wave_session: None,
        wave_queue: Vec::new(),
        wave_stage: 0,
        wave_wait: None,
        wave_shake_artist: None,
        wave_shake_pos: 0,
        tx_net,
        listen,
        listen_path,
        listen_track: None,
        listen_session_ms: 0,
        listen_last_tick: None,
        listen_dirty: false,
        listen_saved: Instant::now(),
        home_landing: None,
        home_feed: None,
        home_error: None,
        home_loading: false,
        home_feed_loading: false,
        shelf_off: Vec::new(),
        search_gen: 0,
        search_results: None,
        search_loading: false,
        search_error: None,
        search_query: String::new(),
        search_field: input::TextField::default(),
        ai_fields: [
            input::TextField::new(&settings_on_start.ai_wave.endpoint),
            input::TextField::new(&settings_on_start.ai_wave.model),
            input::TextField::new(&settings_on_start.ai_wave.api_key),
        ],
        text_focus: TextFocus::None,
        text_edited_at: None,
        text_caret_on: true,
        wheel_accum: 0.0,
        scroll_info: None,
        scrollbar_drag: None,
        sidebar_visual: if settings_on_start.sidebar_collapsed {
            widgets::SIDEBAR_W_COLLAPSED as f32
        } else {
            widgets::SIDEBAR_W as f32
        },
        search_tab: 0,
        search_history: store::load_search_history(),
        search_debounce: None,
        collection_tab: 0,
        col_albums: None,
        col_artists: None,
        col_playlists: None,
        col_error: None,
        col_loading: false,
        col_loading_tab: None,
        album_gen: 0,
        album_data: None,
        album_error: None,
        album_loading: false,
        album_req_id: None,
        artist_gen: 0,
        artist_data: None,
        artist_error: None,
        artist_loading: false,
        artist_req_id: None,
        covers: image::CoverCache::new(),
        tx_img,
        queue_open: false,
        queue_scroll: 0,
        queue_scroll_for: None,
        queue_scroll_max: 0,
        fx: settings_on_start.fx.clone(),
        settings: settings_on_start,
        cache_bytes: crate::cache_stats().0,
        cache_msg: None,
        lyrics_gen: 0,
        lyrics_track: None,
        lyrics_text: None,
        lyrics_error: None,
        lyrics_loading: false,
        year_year: None,
        postcard_msg: None,
        tray_added: false,
        hidden_to_tray: false,
        backbuffer: None,
        settings_dirty: None,
        vibe_edit: ptr::null_mut(),
        vibe_panel_open: false,
        vibe_panel_msg: None,
        vibe_tab: 0,
        vibe_scroll: 0,
        vibe_input: String::new(),
        vibe_ai: vibe_ai_on_start,
        vibe_planning: false,
        vibe_plan_gen: 0,
        vibe_pending_prompt: String::new(),
        vibe_status: None,
        vibe_prompt: None,
        vibe_title: String::new(),
        vibe_stations: Vec::new(),
        vibe_mood: None,
        vibe_session: None,
        playlist_meta: None,
        mixes,
        mixes_file: mixes_file_saved,
        mixes_built_ms,
        mixes_building: false,
        mixes_gen: 0,
        mixes_scroll: 0,
        saved_radios,
        radio_building: None,
        saved_radio: None,
        radio_gen: 0,
        radio_auto_gen: 0,
        radio_auto_inflight: None,
        radio_auto_last_check_ms: 0,
        radio_auto_retry_at_ms: 0,
        weekly: weekly_saved,
        weekly_loading: false,
        weekly_gen: 0,
        sp: sp_on_start,
        sp_status: None,
        sp_auth_pending: false,
        sp_importing: None,
        sp_import_error: None,
        sp_liked_total: sp_liked_total_on_start,
        spotify_client_field: spotify_client_field_on_start,
        sp_client_rect: None,
        sp_view_title: String::new(),
        sp_view_sub: String::new(),
        sp_view_tracks: Vec::new(),
        sp_view_source: String::new(),
        sp_playlist_idx: 0,
        profile_epoch,
        radio: None,
        vinyl_drag: None,
        vibe_queue: Vec::new(),
        vibe_note: None,
        vibe_station_idx: 0,
        vibe_state: WaveState::new(store::load_vibe_seen()),
        vibe_mode: WaveMode::Idle,
        vibe_stage: 0,
        like_pulse: None,
        hover_since: None,
        view_anim_started: None,
        queue_t: 0.0,
        scroll_visual: 0.0,
        anim_last: Instant::now(),
        position_at: None,
        eq_marks: Vec::new(),
        vinyl_open: false,
        vinyl_t: 0.0,
        vinyl_src: Rect::new(0, 0, 0, 0),
        vinyl_angle: 0.0,
        vinyl_arm: 0.0,
        vinyl_progress: 0.0,
        vinyl_arm_ui: false,
        vinyl_arm_ui_since: None,
        tonearm_catalog_open: false,
        tonearm_catalog_t: 0.0,
        vinyl_skins_ui: false,
        vinyl_skins_ui_since: None,
        rewards,
        rewards_path,
        reward_genres_inflight: HashSet::new(),
        background: false,
        background_paused: false,
        mini_open: false,
        mini_dirty: false,
        mini_hwnd: ptr::null_mut(),
        snow: crate::snow::Snow::new(1200.0, 700.0),
        snow_hwnd: ptr::null_mut(),
        snow_pixels: Vec::new(),
        snow_w: 0,
        snow_h: 0,
        snow_shown: false,
        snow_acc_ms: 0,
        snow_last: None,
        snow_season: crate::snow::in_season(&crate::listen::now_stamp()),
        mini_drag: None,
        mini_auto: false,
        mini_hover: None,
        mini_hits: Vec::new(),
        viz: viz::VizDrive::default(),
        viz_auto: viz::VizAuto::default(),
        viz_strength_drag: None,
        viz_delay_drag: false,
        sound_tab: sound_page::SoundTab::Overview,
        sound_rows: Vec::new(),
        sound_drag: None,
        mini_cache: views::MiniCache::default(),
        mini_size_drag: false,
        mini_preview: false,
        mini_was_open: false,
        mini_slide: 0.0,
        mini_slide_vel: 0.0,
        mini_angle: 0.0,
        mini_spin: 0.0,
        mini_spin_vel: 0.0,
        stream_partial: false,
        stream_path: None,
        update: crate::updater::UpdateUi::default(),
        update_check_allowed,
        update_started_ms: crate::updater::now_ms(),
        update_auto_backoff_until: 0,
    };
    APP.with(|a| {
        let mut slot = a.borrow_mut();
        *slot = Some(app);
        if let Some(app) = slot.as_mut() {
            app.refresh_rows();
            app.restore_scroll(&last_view);
            app.rewards_evaluate();
        }
    });

    let hwnd = unsafe {
        let hinst = GetModuleHandleW(ptr::null());
        let icon = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, 0, 0, LR_DEFAULTSIZE);
        let cls = wide(CLASS_NAME);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0x0003, // CS_HREDRAW | CS_VREDRAW
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon as HICON,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW as *const u16),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: icon as HICON,
        };
        RegisterClassExW(&wc);
        let mini_cls = wide(MINI_CLASS);
        let wc_mini = WNDCLASSEXW {
            cbSize: wc.cbSize,
            // CS_DBLCLKS (0x0008) so the mini player gets WM_LBUTTONDBLCLK.
            style: wc.style | 0x0008,
            lpfnWndProc: Some(mini_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: wc.hIcon,
            hCursor: wc.hCursor,
            hbrBackground: wc.hbrBackground,
            lpszMenuName: ptr::null(),
            lpszClassName: mini_cls.as_ptr(),
            hIconSm: wc.hIconSm,
        };
        RegisterClassExW(&wc_mini);
        let snow_cls = wide(snow_layer::SNOW_CLASS);
        let wc_snow = WNDCLASSEXW {
            cbSize: wc.cbSize,
            style: 0,
            lpfnWndProc: Some(snow_layer::snow_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: wc.hCursor,
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: snow_cls.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        RegisterClassExW(&wc_snow);
        let title = wide("YandexMusic(Rust)");
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            w,
            h,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            return Err("CreateWindowExW failed".to_string());
        }
        HWND_MAIN.store(hwnd as isize, Ordering::SeqCst);
        // Drain anything the workers queued before the window existed.
        PostMessageW(hwnd, WM_APP_EVENT, 0, 0);
        hwnd
    };
    let snow_hwnd = unsafe { snow_layer::create_snow_window(hwnd) };
    APP.with(|a| {
        if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
            app.snow_hwnd = snow_hwnd;
        }
        if let Some(app) = a.borrow().as_ref() {
            let _ = app.tx_audio.send(AudioCmd::SetVolume(volume));
        }
    });

    // Vibe prompt box: multiline with word wrap, created hidden and shown
    // by the inline panel. Search and Settings inputs are drawn in the
    // backbuffer (see ui::input), so they never flicker over the parent.
    unsafe {
        let hinst = GetModuleHandleW(ptr::null());
        let edit_cls = wide("EDIT");
        let vibe = CreateWindowExW(
            0,
            edit_cls.as_ptr(),
            ptr::null(),
            WS_CHILD | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN,
            0,
            0,
            10,
            10,
            hwnd,
            ID_VIBE as usize as HMENU,
            hinst,
            ptr::null_mut(),
        );
        if !vibe.is_null() {
            let font = ui_edit_font(dpi);
            SendMessageW(vibe, WM_SETFONT, font as usize, 1);
            let cue = wide("Опишите настроение, жанр, ситуацию или активность…");
            SendMessageW(vibe, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
            let old = SetWindowLongPtrW(vibe, GWLP_WNDPROC, vibe_edit_proc as *const () as usize as isize);
            VIBE_OLD_PROC.store(old, Ordering::SeqCst);
            APP.with(|a| {
                if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                    app.vibe_edit = vibe;
                    place_vibe_edit(app);
                }
            });
        }
    }

    append_log(&log_path, &format!("{} window_created", started.elapsed().as_millis()));

    unsafe {
        SetTimer(hwnd, TIMER_ID, 250, ptr::null_mut());
        SetTimer(hwnd, TIMER_ANIM, ANIM_MS, ptr::null_mut());
        if let Some(ms) = exit_after_ms {
            SetTimer(hwnd, TIMER_EXIT, ms.min(u32::MAX as u64) as u32, ptr::null_mut());
        }
        ShowWindow(hwnd, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
        APP.with(|a| {
            if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                app.update_background_state(hwnd);
            }
        });
        UpdateWindow(hwnd);
        let tray_ok = add_tray_icon(hwnd);
        RegisterHotKey(hwnd, 1, 0, VK_MEDIA_PLAY_PAUSE);
        RegisterHotKey(hwnd, 2, 0, VK_MEDIA_NEXT_TRACK);
        RegisterHotKey(hwnd, 3, 0, VK_MEDIA_PREV_TRACK);
        RegisterHotKey(hwnd, 4, 0, VK_MEDIA_STOP);
        APP.with(|a| {
            if let Some(app) = a.try_borrow_mut().ok().as_mut().and_then(|o| o.as_mut()) {
                app.tray_added = tray_ok;
                if let Some(p) = cli.vibe.clone() {
                    app.submit_vibe_prompt(&p);
                }
                app.initial_net();
                if cli.queue {
                    app.queue_open = true;
                    app.queue_scroll = 0;
                    if app.queue.is_none() && !app.rows.is_empty() {
                        app.play_rows(0, false);
                    }
                }
                if let Some(q) = cli.search.clone() {
                    app.submit_search(&q);
                }
            }
        });

        let mut msg: MSG = std::mem::zeroed();
        timeBeginPeriod(1);
        loop {
            let r = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
            if r <= 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // В фоновом режиме точность таймера уже снята при входе в фон.
        let paused_in_background = APP
            .with(|a| a.try_borrow().ok().and_then(|b| b.as_ref().map(|x| x.background_paused)))
            .unwrap_or(false);
        if !paused_in_background {
            timeEndPeriod(1);
        }
        HWND_MAIN.store(0, Ordering::SeqCst);
        CloseHandle(mutex);
    }

    if let Some(path) = dump_state {
        APP.with(|a| {
            if let Some(app) = a.borrow().as_ref() {
                let v = serde_json::json!({
                    "view": view_spec(&app.view),
                    "playlists": app.playlists.len(),
                    "tracks": app.rows_count(),
                    "offline": app.offline,
                    "first_paint_ms": app.first_paint_ms,
                    "queue": app.queue.as_ref().map(|q| q.items.len()).unwrap_or(0),
                    "playing": app.want_playing,
                    "paused": app.paused,
                    "position_ms": app.position_ms,
                    "length_ms": app.length_ms,
                    "queue_open": app.queue_open,
                    "lyrics_loading": app.lyrics_loading,
                    "postcard_msg": app.postcard_msg,
                    "vibe_prompt": app.vibe_prompt,
                    "vibe_title": app.vibe_title,
                    "vibe_note": app.vibe_note,
                    "vibe_planning": app.vibe_planning,
                    "vibe_panel_open": app.vibe_panel_open,
                    "login_open": app.login.is_some(),
                    "status": app.status_text,
                    "eq_live": crate::audio_eq::spectrum(crate::audio_eq::now_ms()).is_some(),
                    "eq_peak": crate::audio_eq::peak(),
                });
                let text = serde_json::to_string_pretty(&v).unwrap_or_default();
                let _ = std::fs::write(&path, text);
            }
        });
    }

    APP.with(|a| {
        a.borrow_mut().take();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parsing() {
        let args = [
            "--view",
            "playlist:123:7",
            "--exit-after-ms",
            "900",
            "--dump-state",
            "out.json",
            "--junk",
            "--unknown",
            "x",
        ];
        let c = parse_cli(args.into_iter().map(String::from));
        assert_eq!(c.view.as_deref(), Some("playlist:123:7"));
        assert_eq!(c.exit_after_ms, Some(900));
        assert_eq!(c.dump_state, Some(PathBuf::from("out.json")));

        let empty = parse_cli(std::iter::empty());
        assert!(empty.view.is_none());
        assert!(empty.exit_after_ms.is_none());
        assert!(empty.dump_state.is_none());
    }

    #[test]
    fn spec_to_view_parses_playlist() {
        assert_eq!(spec_to_view("home"), Some(View::Home));
        assert_eq!(spec_to_view("liked"), Some(View::Collection));
        assert_eq!(spec_to_view("wave"), Some(View::Wave));
        assert_eq!(
            spec_to_view("playlist:42:3"),
            Some(View::Playlist { owner_uid: "42".to_string(), kind: 3 })
        );
        assert_eq!(spec_to_view("playlist:bad"), None);
        assert_eq!(spec_to_view("playlist::3"), None);
        assert_eq!(spec_to_view("nope"), None);
    }

    #[test]
    fn spec_to_view_parses_ux_screens_and_queue_flag() {
        assert_eq!(spec_to_view("settings"), Some(View::Settings));
        assert_eq!(spec_to_view("lyrics"), Some(View::Lyrics));
        assert_eq!(spec_to_view("year"), Some(View::YearReview));
        assert_eq!(spec_to_view("year_review"), Some(View::YearReview));
        let c = parse_cli(["--view", "year", "--queue"].into_iter().map(String::from));
        assert!(c.queue);
        assert_eq!(c.view.as_deref(), Some("year"));
        assert!(!parse_cli(std::iter::empty()).queue);
        let s = parse_cli(["--search", "daft punk"].into_iter().map(String::from));
        assert_eq!(s.search.as_deref(), Some("daft punk"));
        assert!(parse_cli(std::iter::empty()).search.is_none());
    }

    #[test]
    fn nav_open_back_forward() {
        let mut n = Nav::new(View::Home);
        assert_eq!(*n.current(), View::Home);
        assert!(!n.back());
        assert!(!n.forward());

        let pl = View::Playlist { owner_uid: "1".to_string(), kind: 3 };
        n.open(pl.clone());
        n.set_scroll(120);
        n.open(View::Collection);
        assert_eq!(*n.current(), View::Collection);
        assert_eq!(n.scroll, 0);

        assert!(n.back());
        assert_eq!(*n.current(), pl);
        assert_eq!(n.scroll, 120);

        assert!(n.forward());
        assert_eq!(*n.current(), View::Collection);
        assert_eq!(n.scroll, 0);
        assert!(!n.forward());

        assert!(n.back());
        assert_eq!(*n.current(), pl);
        assert_eq!(n.scroll, 120);
        assert!(n.back());
        assert_eq!(*n.current(), View::Home);
        assert!(!n.back());

        // A new navigation clears the forward history.
        assert!(n.forward());
        n.open(View::Wave);
        assert!(!n.forward());
        assert_eq!(*n.current(), View::Wave);

        let mut r = Nav::new(View::Home);
        r.replace(View::Collection);
        assert_eq!(*r.current(), View::Collection);
    }

    #[test]
    fn prepared_for_stale_gen_is_ignored() {
        assert!(!is_current_prepared(1, 2, "a", "a"));
        assert!(!is_current_prepared(2, 1, "a", "a"));
        assert!(!is_current_prepared(3, 3, "a", "b"));
        assert!(is_current_prepared(3, 3, "a", "a"));
    }

    #[test]
    fn greeting_by_hour() {
        assert_eq!(greeting(2, ""), "Доброй ночи");
        assert_eq!(greeting(8, ""), "Доброе утро");
        assert_eq!(greeting(14, ""), "Добрый день");
        assert_eq!(greeting(20, ""), "Добрый вечер");
        assert_eq!(greeting(20, "me"), "Добрый вечер, me");
        assert_eq!(greeting(4, "me"), "Доброй ночи, me");
        assert_eq!(greeting(12, "me"), "Добрый день, me");
        assert_eq!(greeting(18, "me"), "Добрый вечер, me");
    }

    #[test]
    fn last_view_and_view_mapping() {
        assert_eq!(view_to_last_view(&View::Home), store::LastView::Home);
        assert_eq!(view_to_last_view(&View::Collection), store::LastView::Liked);
        let pl = View::Playlist { owner_uid: "7".into(), kind: 3 };
        assert_eq!(
            view_to_last_view(&pl),
            store::LastView::Playlist { uid: "7".into(), kind: 3, scroll: 0 }
        );
        for v in [View::Wave, View::Search, View::Album("a".into()), View::Artist("b".into()), View::Settings, View::Lyrics, View::YearReview] {
            assert_eq!(view_to_last_view(&v), store::LastView::Home, "{v:?}");
        }

        assert_eq!(last_view_to_view(&store::LastView::Home), View::Home);
        assert_eq!(last_view_to_view(&store::LastView::Liked), View::Collection);
        assert_eq!(
            last_view_to_view(&store::LastView::Playlist { uid: "7".into(), kind: 3, scroll: 40 }),
            pl
        );
        assert_eq!(view_to_last_view(&last_view_to_view(&store::LastView::Liked)), store::LastView::Liked);
    }

    #[test]
    fn restore_choice_prefers_cli_view() {
        let lv = store::LastView::Liked;
        assert_eq!(initial_view(Some("playlist:5:2"), &lv), View::Playlist { owner_uid: "5".into(), kind: 2 });
        assert_eq!(initial_view(Some("home"), &lv), View::Home);
        assert_eq!(initial_view(None, &lv), View::Collection);
        assert_eq!(initial_view(Some("garbage"), &lv), View::Collection);
        assert_eq!(initial_view(None, &store::LastView::Home), View::Home);
    }

    #[test]
    fn spec_to_view_parses_data_screens() {
        assert_eq!(spec_to_view("collection"), Some(View::Collection));
        assert_eq!(spec_to_view("search"), Some(View::Search));
        assert_eq!(spec_to_view("album:2319819"), Some(View::Album("2319819".into())));
        assert_eq!(spec_to_view("artist:13905"), Some(View::Artist("13905".into())));
        assert_eq!(spec_to_view("album:"), None);
        assert_eq!(spec_to_view("artist:"), None);
    }

    #[test]
    fn initial_view_accepts_data_screens() {
        let lv = store::LastView::Home;
        assert_eq!(initial_view(Some("album:123"), &lv), View::Album("123".into()));
        assert_eq!(initial_view(Some("artist:5"), &lv), View::Artist("5".into()));
        assert_eq!(initial_view(Some("search"), &lv), View::Search);
        assert_eq!(initial_view(Some("collection"), &lv), View::Collection);
        assert_eq!(initial_view(Some("album:"), &lv), View::Home);
    }

    #[test]
    fn source_for_data_screens() {
        assert_eq!(App::source_for(&View::Album("7".into())), Source::Album("7".into()));
        assert_eq!(App::source_for(&View::Artist("9".into())), Source::Artist("9".into()));
        assert_eq!(App::source_for(&View::Search), Source::Search);
        assert_eq!(App::source_for(&View::Home), Source::Feed);
        assert_eq!(App::source_for(&View::Collection), Source::Liked);
        assert_eq!(App::source_for(&View::Mix("synthwave".into())), Source::Mix("synthwave".into()));
    }

    #[test]
    fn mix_rows_refresh_and_queue_use_mix_source() {
        let t = |id: &str| api::Track { id: id.to_string(), title: format!("T {id}"), ..Default::default() };
        let mixes = vec![crate::mixes::Mix {
            id: "synthwave".into(),
            title: "Синтвейв".into(),
            tracks: vec![t("a"), t("b")],
            ..Default::default()
        }];
        // refresh_rows(View::Mix) reads the mix found by slug and falls back empty.
        assert_eq!(mix_rows(&mixes, "synthwave").len(), 2);
        assert!(mix_rows(&mixes, "renamed-after-rebuild").is_empty());
        // play_rows builds the queue from the same source_for(View::Mix).
        let v = View::Mix("synthwave".into());
        let src = App::source_for(&v);
        assert_eq!(src, Source::Mix("synthwave".into()));
        let q = Queue::play_context(mix_rows(&mixes, "synthwave"), 0, src, false, &mut |n| 0 % n.max(1));
        assert_eq!(q.source, Source::Mix("synthwave".into()));
        assert_eq!(q.items.len(), 2);
        assert_eq!(q.order, vec![0, 1]);
        // Hover groups of the new mix hits stay stable.
        for h in [widgets::Hit::MixCard(1), widgets::Hit::MixPlay(1), widgets::Hit::MixArrow(-1), widgets::Hit::MixesRefresh] {
            assert_eq!(h.hover_group().is_some(), matches!(h, widgets::Hit::MixCard(_) | widgets::Hit::MixPlay(_)));
            assert_eq!(widgets::hover_region(&h), widgets::HoverRegion::Content);
        }
        assert_eq!(widgets::Hit::MixCard(3).hover_group(), Some(widgets::HoverGroup::MixCard(3)));
    }

    #[test]
    fn view_titles_for_data_screens() {
        assert_eq!(view_title(&View::Home), "Главное");
        assert_eq!(view_title(&View::Search), "Поиск");
        assert_eq!(view_title(&View::Collection), "Коллекция");
        assert_eq!(view_title(&View::Album("42".into())), "Альбом");
        assert_eq!(view_title(&View::Artist("42".into())), "Исполнитель");
    }

    #[test]
    fn search_active_reflects_state() {
        assert!(!search_active("", &None, false, &None));
        assert!(search_active("kino", &None, true, &None));
        assert!(search_active("kino", &None, false, &Some("e".into())));
        let r = Some(api::SearchResults {
            best: None,
            tracks: Vec::new(),
            albums: Vec::new(),
            artists: Vec::new(),
            playlists: Vec::new(),
        });
        assert!(search_active("kino", &r, false, &None));
    }

    #[test]
    fn vibe_gen_bit_is_high_and_disjoint_from_regular_gens() {
        let vibe = 7u64 | VIBE_GEN_BIT;
        assert!(is_vibe_gen(vibe));
        assert!(!is_vibe_gen(7));
        assert_eq!(vibe & !VIBE_GEN_BIT, 7);
    }

    #[test]
    fn sanitize_vibe_stations_keeps_only_catalog_and_caps() {
        let ok = |i: usize| crate::wave_plan::station_catalog()[i].0.to_string();
        let input = vec![
            "not-a-station".to_string(),
            ok(0),
            ok(1),
            ok(2),
            ok(3),
            ok(4),
        ];
        let got = sanitize_vibe_stations(&input);
        assert_eq!(got.len(), 4);
        assert_eq!(got[0], ok(0));
        assert_eq!(got[3], ok(3));
        assert_eq!(sanitize_vibe_stations(&["bad".to_string()]), vec![crate::wave_plan::WAVE_STATION.to_string()]);
        assert_eq!(sanitize_vibe_stations(&[]), vec![crate::wave_plan::WAVE_STATION.to_string()]);
    }

    #[test]
    fn cli_parsing_vibe_flag() {
        let args = ["--vibe", "ночной драйв", "--view", "wave"].into_iter().map(String::from);
        let c = parse_cli(args);
        assert_eq!(c.vibe.as_deref(), Some("ночной драйв"));
        assert_eq!(c.view.as_deref(), Some("wave"));
    }

    #[test]
    fn apply_ai_field_trims_and_ignores_unknown() {
        let mut ai = store::AiWave::default();
        assert!(apply_ai_field(&mut ai, ID_SET_ENDPOINT, "  https://api.example.com/v1  "));
        assert_eq!(ai.endpoint, "https://api.example.com/v1");
        assert!(!apply_ai_field(&mut ai, ID_SET_ENDPOINT, "https://api.example.com/v1 "));
        assert!(apply_ai_field(&mut ai, ID_SET_MODEL, "gpt-4o-mini"));
        assert_eq!(ai.model, "gpt-4o-mini");
        assert_eq!(ai.endpoint, "https://api.example.com/v1");
        assert!(apply_ai_field(&mut ai, ID_SET_KEY, " sk-test "));
        assert_eq!(ai.api_key, "sk-test");
        assert!(!apply_ai_field(&mut ai, ID_SET_KEY, "sk-test"));
        assert!(!apply_ai_field(&mut ai, 999, "ignored"));
        assert!(!apply_ai_field(&mut ai, 101, "ignored"));
    }

    #[test]
    fn colorref_swaps_argb_to_gdi_order() {
        assert_eq!(colorref(theme::CARD), 0x231E1E);
        assert_eq!(colorref(theme::TEXT), 0xFFFFFF);
        assert_eq!(colorref(theme::BG), 0x100E0E);
        assert_eq!(colorref(theme::TEXT_DIM), 0xB9AEAE);
    }

    #[test]
    fn count_preloaded_ahead_counts_only_upcoming_preloaded() {
        let tracks: Vec<api::Track> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|id| api::Track { id: id.to_string(), ..Default::default() })
            .collect();
        let mut q = Queue::new(tracks, Source::Wave);
        let loaded = |t: &api::Track| matches!(t.id.as_str(), "b" | "d");
        assert_eq!(count_preloaded_ahead(&q, loaded), 2);
        q.pos = 1;
        assert_eq!(count_preloaded_ahead(&q, loaded), 1);
        q.pos = 3;
        assert_eq!(count_preloaded_ahead(&q, loaded), 0);
        q.pos = 4;
        assert_eq!(count_preloaded_ahead(&q, loaded), 0);
        q.append(vec![api::Track { id: "f".to_string(), ..Default::default() }]);
        assert_eq!(count_preloaded_ahead(&q, |t| t.id == "f"), 1);
        assert_eq!(WAVE_AHEAD_MIN, 3);
        assert_eq!(WAVE_EXTEND_TARGET, 4);
    }

    #[test]
    fn ai_wave_ready_requires_enabled_endpoint_model_and_key() {
        let mut ai = store::AiWave {
            enabled: true,
            endpoint: "https://api.example.com/v1".into(),
            model: "m".into(),
            api_key: "k".into(),
        };
        assert!(ai_wave_ready(&ai));
        ai.api_key.clear();
        assert!(!ai_wave_ready(&ai));
        ai.api_key = " k ".into();
        ai.model = "  ".into();
        assert!(!ai_wave_ready(&ai));
        ai.model = "m".into();
        ai.endpoint.clear();
        assert!(!ai_wave_ready(&ai));
        ai.endpoint = "https://api.example.com/v1".into();
        ai.enabled = false;
        assert!(!ai_wave_ready(&ai));
    }

    #[test]
    fn wave_tab_top_leaves_room_below_header() {
        for dpi in [96u32, 120, 144] {
            let c = widgets::content_rect(1180 * dpi as i32 / 96, 760 * dpi as i32 / 96, dpi);
            let buttons_top = wave_buttons_top(c, dpi);
            let subtitle_bottom = c.y + s(70, dpi);
            assert!(buttons_top >= subtitle_bottom + s(20, dpi), "wave buttons must clear the subtitle");
            let tab = wave_tab_top(c, dpi);
            assert!(tab >= buttons_top + s(30, dpi) + s(12, dpi), "vibe strip must clear the buttons");
            let lay = widgets::vibe_layout(c, dpi, buttons_top);
            assert_eq!(lay.tab.y, tab);
        }
    }

    #[test]
    fn edit_visible_band_handles_full_partial_and_hidden() {
        assert_eq!(edit_visible_band(200, 28, 100, 500), Some((0, 28)));
        assert_eq!(edit_visible_band(85, 28, 100, 500), Some((15, 28)));
        assert_eq!(edit_visible_band(490, 28, 100, 500), Some((0, 10)));
        assert_eq!(edit_visible_band(60, 28, 100, 500), None);
        assert_eq!(edit_visible_band(510, 28, 100, 500), None);
    }

    #[test]
    fn clamp_preset_scroll_clamps_to_rows() {
        assert_eq!(clamp_preset_scroll(0, -1, 9, 3), 0);
        assert_eq!(clamp_preset_scroll(0, 1, 9, 3), 1);
        assert_eq!(clamp_preset_scroll(2, 1, 9, 3), 2);
        assert_eq!(clamp_preset_scroll(1, 0, 9, 3), 1);
        assert_eq!(clamp_preset_scroll(0, 1, 2, 3), 0);
    }

    #[test]
    fn radio_continuation_covers_every_finite_source() {
        let playlist = Source::Playlist { owner_uid: "42".into(), kind: 1000 };
        let sources = [
            playlist.clone(),
            Source::Album("al".into()),
            Source::Artist("ar".into()),
            Source::Mix("synthwave".into()),
            Source::Search,
            Source::Liked,
            Source::Feed,
        ];
        for s in &sources {
            assert!(App::radio_source(s), "{s:?} must continue as radio");
            assert!(!App::radio_key(s).is_empty());
        }
        assert!(!App::radio_source(&Source::Wave));
        assert!(!App::radio_source(&Source::Vibe("jazz".into())));
        assert_eq!(App::radio_key(&Source::Mix("synthwave".into())), "mix:synthwave");
        assert_ne!(
            App::radio_key(&playlist),
            App::radio_key(&Source::Playlist { owner_uid: "42".into(), kind: 1001 })
        );
        assert_ne!(App::radio_key(&Source::Album("a".into())), App::radio_key(&Source::Album("b".into())));
        assert!(!is_radio_gen(VIBE_GEN_BIT));
        assert!(is_radio_gen(1 | RADIO_GEN_BIT));
    }

    #[test]
    fn track_wave_station_formats_id() {
        let tw = TrackWaveInfo {
            track_id: "35463261".into(),
            title: "Трек".into(),
            artist: "Артист".into(),
            artist_id: "28189".into(),
        };
        assert_eq!(tw.station(), "track:35463261");
    }

    #[test]
    fn widen_seeds_appends_unique_and_caps() {
        assert_eq!(
            widen_seeds(vec!["mood:calm".into()], &["personal:hits"]),
            vec!["mood:calm".to_string(), "personal:hits".to_string()]
        );
        assert_eq!(
            widen_seeds(vec!["user:onyourwave".into()], &["personal:hits", "user:onyourwave"]),
            vec!["user:onyourwave".to_string(), "personal:hits".to_string()]
        );
        let base: Vec<String> = ["a", "b", "c", "d", "e"].iter().map(|s| s.to_string()).collect();
        let widened = widen_seeds(base, &["f", "g", "h"]);
        assert_eq!(widened.len(), 8);
        assert_eq!(&widened[5..], &["f".to_string(), "g".to_string(), "h".to_string()]);
    }

    #[test]
    fn next_shake_artist_rotates_and_skips() {
        let cands = [10, 20, 30, 40];
        assert_eq!(next_shake_artist(&cands, 0, &[]), Some((1, 20)));
        assert_eq!(next_shake_artist(&cands, 1, &[30]), Some((3, 40)));
        assert_eq!(next_shake_artist(&cands, 3, &[10]), Some((1, 20)));
        assert_eq!(next_shake_artist(&cands, 0, &[20, 40]), Some((2, 30)));
        assert_eq!(next_shake_artist(&[], 0, &[]), None);
        assert_eq!(next_shake_artist(&[10, 20], 0, &[10, 20]), None);
        assert_eq!(next_shake_artist(&[7], 0, &[]), Some((0, 7)));
        assert_eq!(next_shake_artist(&[7], 5, &[]), Some((0, 7)));
        assert_eq!(next_shake_artist(&[7], 0, &[7]), None);
    }

    #[test]
    fn add_shake_seed_keeps_artist_and_respects_cap() {
        let base = vec!["user:onyourwave".to_string()];
        assert_eq!(
            add_shake_seed(base.clone(), Some("artist:28189")),
            vec!["user:onyourwave".to_string(), "artist:28189".to_string()]
        );
        assert_eq!(add_shake_seed(base.clone(), None), base);
        let already = vec!["artist:28189".to_string()];
        assert_eq!(add_shake_seed(already.clone(), Some("artist:28189")), already);
        let full: Vec<String> = ["a", "b", "c", "d", "e", "f", "g", "h"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let capped = add_shake_seed(full, Some("artist:9"));
        assert_eq!(capped.len(), WAVE_MAX_SEEDS);
        assert!(capped.iter().any(|s| s == "artist:9"));
        assert_eq!(capped[WAVE_MAX_SEEDS - 1], "artist:9");
    }

    #[test]
    fn shake_seed_survives_every_seed_stage() {
        let shake = Some("artist:28189");
        for stage in 0..=WAVE_MAX_STAGE {
            let personal = add_shake_seed(wave_seeds_base(None, stage), shake);
            assert!(personal.iter().any(|s| s == "artist:28189"), "personal stage {stage}: {personal:?}");
            let tw = TrackWaveInfo {
                track_id: "35463261".into(),
                title: "Трек".into(),
                artist: "Артист".into(),
                artist_id: "777".into(),
            };
            let track = add_shake_seed(wave_seeds_base(Some(&tw), stage), shake);
            assert!(track.iter().any(|s| s == "artist:28189"), "track stage {stage}: {track:?}");
            assert!(track.iter().any(|s| s == "track:35463261"), "track stage {stage}: {track:?}");
            let stations = vec!["mood:calm".to_string()];
            let vibe = add_shake_seed(vibe_seeds_base(&stations, Some("calm"), stage), shake);
            assert!(vibe.iter().any(|s| s == "artist:28189"), "vibe stage {stage}: {vibe:?}");
            assert!(vibe.iter().any(|s| s == "mood:calm"), "vibe stage {stage}: {vibe:?}");
        }
    }

    #[test]
    fn shake_candidates_rank_liked_artists() {
        let mut tracks: HashMap<String, api::Track> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        let mut add = |id: &str, artist_id: &str, artist: &str| {
            tracks.insert(
                id.to_string(),
                api::Track {
                    id: id.to_string(),
                    title: String::new(),
                    artist: artist.to_string(),
                    album: String::new(),
                    duration_ms: 0,
                    album_id: String::new(),
                    artist_id: artist_id.to_string(),
                    cover_uri: String::new(),
                    lyrics_available: false,
                    artists: Vec::new(),
                },
            );
            order.push(id.to_string());
        };
        add("t1", "20", "Beta");
        add("t2", "10", "Alpha");
        add("t3", "10", "Alpha");
        add("t4", "30", "Gamma");
        add("t5", "", "NoId");
        add("t6", "bad", "BadId");
        assert_eq!(shake_candidates_from(&order, &tracks), vec![10, 20, 30]);

        let mut many_order: Vec<String> = Vec::new();
        let mut many_tracks: HashMap<String, api::Track> = HashMap::new();
        for i in 0..20u64 {
            let id = format!("m{i}");
            many_tracks.insert(
                id.clone(),
                api::Track {
                    id: id.clone(),
                    title: String::new(),
                    artist: format!("Artist{i:02}"),
                    album: String::new(),
                    duration_ms: 0,
                    album_id: String::new(),
                    artist_id: format!("{}", 100 + i),
                    cover_uri: String::new(),
                    lyrics_available: false,
                    artists: Vec::new(),
                },
            );
            many_order.push(id);
        }
        let top = shake_candidates_from(&many_order, &many_tracks);
        assert_eq!(top.len(), 16);
        assert_eq!(top[0], 100);
        assert_eq!(top[15], 115);
    }

    #[test]
    fn stage_filter_maps_stages() {
        use crate::player::SeenFilter;
        for s in 0..=3 {
            assert_eq!(stage_filter(s), SeenFilter::Strict);
        }
        assert_eq!(stage_filter(4), SeenFilter::Cooldown);
        assert_eq!(stage_filter(5), SeenFilter::Off);
        assert_eq!(stage_filter(6), SeenFilter::Off);
    }

    #[test]
    fn round_step_table() {
        use RoundStep::*;
        assert_eq!(wave_round_step(5, 1, 5, 8, 0, 5), Finish);
        assert_eq!(wave_round_step(3, 2, 4, 6, 0, 5), Again);
        assert_eq!(wave_round_step(4, 2, 4, 6, 0, 5), Finish);
        assert_eq!(wave_round_step(0, 5, 4, 6, 0, 5), Again);
        assert_eq!(wave_round_step(2, 6, 4, 6, 0, 5), Finish);
        assert_eq!(wave_round_step(0, 8, 5, 8, 0, 5), Escalate);
        assert_eq!(wave_round_step(0, 6, 4, 6, 3, 5), Escalate);
        assert_eq!(wave_round_step(0, 6, 4, 6, 4, 5), Escalate);
        assert_eq!(wave_round_step(0, 6, 4, 6, 5, 5), Wait);
        assert_eq!(wave_round_step(4, 6, 4, 6, 5, 5), Finish);
    }

    #[test]
    fn push_queue_ring_keeps_last_cap() {
        let mk = |from: usize, to: usize| -> Vec<api::Track> {
            (from..to)
                .map(|i| api::Track {
                    id: format!("t{i}"),
                    title: String::new(),
                    artist: String::new(),
                    album: String::new(),
                    duration_ms: 0,
                    album_id: String::new(),
                    artist_id: String::new(),
                    cover_uri: String::new(),
                    lyrics_available: false,
                    artists: Vec::new(),
                })
                .collect()
        };
        let mut q = Vec::new();
        push_queue_ring(&mut q, &mk(0, 60), 50);
        assert_eq!(q.len(), 50);
        assert_eq!(q.first().map(String::as_str), Some("t10"));
        assert_eq!(q.last().map(String::as_str), Some("t59"));
        push_queue_ring(&mut q, &mk(60, 63), 50);
        assert_eq!(q.len(), 50);
        assert_eq!(q.first().map(String::as_str), Some("t13"));
        assert_eq!(q.last().map(String::as_str), Some("t62"));
    }

    #[test]
    fn play_next_notice_mentions_title() {
        assert_eq!(
            play_next_notice("Blue Room"),
            "Трек «Blue Room» добавлен в начало очереди"
        );
        assert_eq!(
            play_next_notice("  Blue Room  "),
            "Трек «Blue Room» добавлен в начало очереди"
        );
    }

    #[test]
    fn field_key_edits_selects_and_submits() {
        let mut f = input::TextField::new("resonance");
        assert_eq!(apply_field_key(&mut f, VK_BACK, false, false), (true, FieldEdit::TextChanged));
        assert_eq!(f.text, "resonanc");
        assert_eq!(apply_field_key(&mut f, b'A' as usize, true, false), (true, FieldEdit::None));
        assert_eq!(f.selected(), "resonanc");
        assert_eq!(apply_field_key(&mut f, b'C' as usize, true, false), (true, FieldEdit::Copy));
        assert_eq!(apply_field_key(&mut f, b'X' as usize, true, false), (true, FieldEdit::Cut));
        assert_eq!(apply_field_key(&mut f, VK_RETURN, false, false), (true, FieldEdit::Submit));
        assert_eq!(apply_field_key(&mut f, VK_ESCAPE, false, false), (true, FieldEdit::Escape));
        assert_eq!(apply_field_key(&mut f, VK_F, true, false), (false, FieldEdit::None));
    }

    #[test]
    fn field_key_home_end_and_word_navigation() {
        let mut f = input::TextField::new("hello big world");
        assert_eq!(apply_field_key(&mut f, VK_HOME, false, false), (true, FieldEdit::None));
        assert_eq!(f.caret, 0);
        apply_field_key(&mut f, VK_RIGHT, true, false);
        assert_eq!(&f.text[..f.caret], "hello ");
        apply_field_key(&mut f, VK_RIGHT, true, true);
        assert_eq!(f.sel_range(), Some((6, 10)));
        apply_field_key(&mut f, VK_END, false, false);
        assert_eq!(f.caret, f.text.len());
        assert_eq!(f.sel_range(), None);
        apply_field_key(&mut f, VK_LEFT, true, false);
        assert_eq!(&f.text[..f.caret], "hello big ");
    }

    #[test]
    fn background_needed_covers_all_window_states() {
        // visible, iconic, mini_open -> background?
        let cases = [
            (true, false, false, false),
            (true, false, true, false),
            (true, true, false, true),
            (true, true, true, false),
            (false, false, false, true),
            (false, false, true, false),
            (false, true, false, true),
            (false, true, true, false),
        ];
        for (visible, iconic, mini, expected) in cases {
            assert_eq!(
                background_needed(visible, iconic, mini),
                expected,
                "visible={visible} iconic={iconic} mini={mini}"
            );
            assert_eq!(main_is_hidden(visible, iconic), !visible || iconic);
        }
    }

    #[test]
    fn auto_show_mini_respects_setting_and_open_state() {
        assert!(auto_show_mini(false, true));
        assert!(!auto_show_mini(false, false));
        assert!(!auto_show_mini(true, true));
        assert!(!auto_show_mini(true, false));
    }

    #[test]
    fn panic_hook_appends_to_crash_log() {
        let dir = std::env::temp_dir().join(format!("ymrs_crash_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = dir.join("crash.log");
        let prev = std::panic::take_hook();
        install_panic_hook(log.clone());
        let _ = std::panic::catch_unwind(|| panic!("boom-test-panic"));
        std::panic::set_hook(prev);
        let text = std::fs::read_to_string(&log).expect("crash log must be written");
        assert!(text.contains("PANIC ["), "missing PANIC prefix: {text}");
        assert!(text.contains("boom-test-panic"), "missing panic message: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
