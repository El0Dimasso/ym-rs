//! ym-rs — lightweight Yandex Music client.
//! Shared library: API, WinHTTP, MCI playback, Win32 GUI and config helpers.

pub mod api;
pub mod audio_eq;
pub mod audio_fx;
pub mod audio_out;
pub mod discord_rpc;
pub mod gui;
pub mod image;
pub mod importer;
pub mod listen;
pub mod mci;
pub mod mfplay;
pub mod mixes;
pub mod net;
pub mod oauth;
pub mod player;
pub mod radios;
pub mod rewards;
pub mod sha256;
pub mod snow;
pub mod spotify;
pub mod store;
pub mod ui;
pub mod updater;
pub mod wave_plan;
pub mod weekly;
pub mod winhttp;
pub mod workers;

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

pub const PROFILE_YANDEX: &str = "yandex";
pub const PROFILE_SPOTIFY: &str = "spotify";

static ACTIVE_PROFILE: AtomicU8 = AtomicU8::new(0);

/// Switches the active local profile (`yandex` or `spotify`).
pub fn set_active_profile(p: &str) {
    ACTIVE_PROFILE.store(if p == PROFILE_SPOTIFY { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn active_profile() -> &'static str {
    if ACTIVE_PROFILE.load(Ordering::Relaxed) == 1 {
        PROFILE_SPOTIFY
    } else {
        PROFILE_YANDEX
    }
}

pub fn is_spotify_profile() -> bool {
    active_profile() == PROFILE_SPOTIFY
}

pub fn profiles_root() -> PathBuf {
    config_dir().join("profiles")
}

/// Directory of the active profile inside `%APPDATA%\ym-rs\profiles`.
pub fn profile_dir() -> PathBuf {
    profiles_root().join(active_profile())
}

/// Path to a per-profile data file (likes, history, mixes, ...).
pub fn profile_file(name: &str) -> PathBuf {
    profile_dir().join(name)
}

/// Always points at the Spotify profile, regardless of the active profile.
pub fn spotify_dir() -> PathBuf {
    profiles_root().join(PROFILE_SPOTIFY)
}

const PROFILE_FILES: &[&str] = &[
    "listening_history.json",
    "liked_tracks.json",
    "wave_seen.json",
    "vibe_seen.json",
    "search_history.json",
    "mixes.json",
    "artist_cache.json",
];

/// Creates both profile directories once at startup and moves legacy files
/// from the old flat config directory into `profiles/yandex/`. Existing files
/// in the profile directory are never overwritten; old files are left alone
/// if the destination already exists.
pub fn migrate_profiles() {
    let root = profiles_root();
    let yandex = root.join(PROFILE_YANDEX);
    let spotify = root.join(PROFILE_SPOTIFY);
    let _ = fs::create_dir_all(&yandex);
    let _ = fs::create_dir_all(&spotify);
    let legacy = config_dir();
    for name in PROFILE_FILES {
        let src = legacy.join(name);
        let dst = yandex.join(name);
        if src.is_file() && !dst.exists() {
            let _ = fs::rename(&src, &dst);
        }
    }
}

/// Track ids that are being downloaded right now. A second caller for the same
/// id waits for the first download instead of racing on the same `.part` file.
fn inflight_downloads() -> &'static Mutex<HashSet<String>> {
    static S: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Removes the id from the in-flight set when the download finishes or fails.
struct InflightGuard(String);

impl Drop for InflightGuard {
    fn drop(&mut self) {
        if let Ok(mut s) = inflight_downloads().lock() {
            s.remove(&self.0);
        }
    }
}

pub fn config_dir() -> PathBuf {
    let base = env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(base).join("ym-rs")
}

pub fn cache_dir() -> PathBuf {
    let base = env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    let d = PathBuf::from(base).join("ym-rs").join("cache");
    let _ = fs::create_dir_all(&d);
    d
}

fn token_file() -> PathBuf {
    config_dir().join("token.txt")
}

pub fn load_token() -> Result<String, String> {
    if let Ok(t) = env::var("YM_TOKEN") {
        if !t.trim().is_empty() {
            return Ok(t.trim().to_string());
        }
    }
    fs::read_to_string(token_file())
        .map(|s| s.trim().to_string())
        .map_err(|_| "токен не найден: запусти `ym_rs login <token>` или задай YM_TOKEN".to_string())
}

pub fn save_token(token: &str) -> Result<(), String> {
    let dir = config_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    fs::write(token_file(), token.trim()).map_err(|e| e.to_string())
}

pub fn fmt_time(ms: u64) -> String {
    let mut buf = [0u8; 16];
    fmt_time_buf(ms, &mut buf).to_string()
}

/// Formats `ms` as `m:ss` into a caller-owned buffer, without allocating.
/// Returns a `&str` that borrows from `buf`.
pub fn fmt_time_buf(ms: u64, buf: &mut [u8; 16]) -> &str {
    let secs = ms / 1000;
    let mins = secs / 60;
    let sec = (secs % 60) as u8;
    let mut tmp = [0u8; 20];
    let mut n = 0usize;
    if mins == 0 {
        tmp[0] = b'0';
        n = 1;
    } else {
        let mut v = mins;
        while v > 0 {
            tmp[n] = b'0' + (v % 10) as u8;
            v /= 10;
            n += 1;
        }
        tmp[..n].reverse();
    }
    let mut len = n;
    buf[..len].copy_from_slice(&tmp[..n]);
    buf[len] = b':';
    len += 1;
    buf[len] = b'0' + sec / 10;
    len += 1;
    buf[len] = b'0' + sec % 10;
    len += 1;
    // SAFETY: only ASCII digits and ':' were written.
    unsafe { std::str::from_utf8_unchecked(&buf[..len]) }
}

/// Writes a non-negative integer into `buf` without allocating.
pub fn fmt_usize_buf(n: usize, buf: &mut [u8; 24]) -> &str {
    let mut v = n;
    let mut start = buf.len();
    loop {
        start -= 1;
        buf[start] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    // SAFETY: only ASCII digits were written.
    unsafe { std::str::from_utf8_unchecked(&buf[start..]) }
}

/// Download the track stream into the cache (if not cached yet) and return the local file path.
/// A cached file is trusted only if its `.size` sidecar matches its actual length
/// (older builds could leave truncated files in the cache when the connection dropped).
pub fn prepare_track(token: &str, track: &api::Track) -> Result<String, String> {
    // Fast path: a fully cached file is returned with zero network round-trips.
    if let Some(p) = cached_track_path(&track.id) {
        return Ok(p);
    }
    // Another thread (prefetch or play) is already downloading this track:
    // wait for it instead of downloading the same file twice.
    let _guard = loop {
        if let Ok(mut s) = inflight_downloads().lock() {
            if s.insert(track.id.clone()) {
                break InflightGuard(track.id.clone());
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
        if let Some(p) = cached_track_path(&track.id) {
            return Ok(p);
        }
    };
    if let Some(p) = cached_track_path(&track.id) {
        return Ok(p);
    }
    let url = api::stream_url(token, &track.id)?;
    let file = cache_dir().join(format!("{}.mp3", track.id));
    let sidecar = cache_dir().join(format!("{}.size", track.id));
    let path = file.to_string_lossy().to_string();
    let cached_ok = match (fs::metadata(&file), fs::read_to_string(&sidecar)) {
        (Ok(m), Ok(s)) => s.trim().parse::<u64>().ok() == Some(m.len()) && m.len() > 0,
        _ => false,
    };
    if !cached_ok {
        let _ = fs::remove_file(&file);
        let _ = fs::remove_file(&sidecar);
        let n = winhttp::download(&url, &[("User-Agent", "Yandex-Music-API")], &path, 60000)?;
        let _ = fs::write(&sidecar, n.to_string());
    }
    Ok(path)
}

/// Path to a fully cached mp3 for the track, if present and valid.
/// Used to start playback instantly without any network round-trip.
pub fn cached_track_path(track_id: &str) -> Option<String> {
    let file = cache_dir().join(format!("{track_id}.mp3"));
    let sidecar = cache_dir().join(format!("{track_id}.size"));
    let ok = match (fs::metadata(&file), fs::read_to_string(&sidecar)) {
        (Ok(m), Ok(s)) => s.trim().parse::<u64>().ok() == Some(m.len()) && m.len() > 0,
        _ => false,
    };
    if ok {
        Some(file.to_string_lossy().to_string())
    } else {
        None
    }
}

/// Download the track stream into the cache and start playback. Returns the local file path.
pub fn start_track(token: &str, track: &api::Track) -> Result<String, String> {
    let path = prepare_track(token, track)?;
    mci::play_file(&path)?;
    Ok(path)
}

fn volume_file() -> PathBuf {
    config_dir().join("volume.txt")
}

/// Local cache of liked tracks (order + metadata), so the likes playlist
/// opens instantly and only new tracks are fetched from the network.
pub fn likes_cache_file() -> PathBuf {
    profile_file("liked_tracks.json")
}

/// Tracks already offered by «Моя волна» (persisted across sessions).
pub fn wave_seen_file() -> PathBuf {
    profile_file("wave_seen.json")
}

pub fn load_volume() -> u16 {
    fs::read_to_string(volume_file())
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(70)
        .min(100)
}

pub fn save_volume(v: u16) -> u16 {
    let v = v.min(100);
    let dir = config_dir();
    let _ = fs::create_dir_all(&dir);
    let _ = fs::write(volume_file(), v.to_string());
    v
}

// ---------------------------------------------------------------------------
// mp3 cache accounting (spec 5.6 «Настройки»: usage, «Очистить кеш», LRU-лимит)
// ---------------------------------------------------------------------------

/// (total bytes, number of tracks) of cached `.mp3` files in `dir`.
pub fn cache_stats_in(dir: &std::path::Path) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut count = 0usize;
    if let Ok(rd) = fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("mp3") {
                continue;
            }
            if let Ok(m) = fs::metadata(&p) {
                bytes += m.len();
                count += 1;
            }
        }
    }
    (bytes, count)
}

pub fn cache_stats() -> (u64, usize) {
    cache_stats_in(&cache_dir())
}

fn remove_cached_entry(dir: &std::path::Path, path: &std::path::Path) -> u64 {
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if fs::remove_file(path).is_ok() {
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            let _ = fs::remove_file(dir.join(format!("{stem}.size")));
        }
        size
    } else {
        0
    }
}

/// Deletes the least recently modified `.mp3` (+ `.size` sidecar) files in `dir`
/// until the total size fits `limit_bytes`. Ids in `keep` are never removed.
/// Returns the number of bytes freed.
pub fn enforce_cache_in(dir: &std::path::Path, limit_bytes: u64, keep: &HashSet<String>) -> u64 {
    let mut total = 0u64;
    let mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf, String)> = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("mp3") {
                continue;
            }
            let Ok(m) = fs::metadata(&p) else { continue };
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            let mtime = m.modified().unwrap_or(std::time::UNIX_EPOCH);
            total += m.len();
            if !keep.contains(&stem) {
                files.push((mtime, m.len(), p, stem));
            }
        }
    }
    if total <= limit_bytes {
        return 0;
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut freed = 0u64;
    for (_, size, path, _) in files {
        if total <= limit_bytes {
            break;
        }
        let removed = remove_cached_entry(dir, &path);
        if removed > 0 {
            total = total.saturating_sub(size);
            freed += removed;
        }
    }
    freed
}

/// Removes every cached `.mp3` in `dir` except the ids in `keep`.
/// Returns the number of bytes freed.
pub fn clear_cache_in(dir: &std::path::Path, keep: &HashSet<String>) -> u64 {
    let mut freed = 0u64;
    if let Ok(rd) = fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if (ext == "mp3" || ext == "size") && keep.contains(stem) {
                continue;
            }
            if ext == "mp3" {
                freed += remove_cached_entry(dir, &p);
            } else if ext == "size" {
                let _ = fs::remove_file(&p);
            }
        }
    }
    freed
}

pub fn enforce_cache_limit(limit_mb: u64, keep: &HashSet<String>) -> u64 {
    enforce_cache_in(&cache_dir(), limit_mb.saturating_mul(1024 * 1024), keep)
}

pub fn clear_cache(keep: &HashSet<String>) -> u64 {
    clear_cache_in(&cache_dir(), keep)
}

/// Per-thread heap allocation counter for unit tests (enabled only in test
/// builds of the library; integration tests link the normal library).
#[cfg(test)]
mod alloc_counter {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local! {
        static ALLOCS: Cell<usize> = const { Cell::new(0) };
    }

    pub struct CountingAlloc;

    unsafe impl GlobalAlloc for CountingAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let p = System.alloc(layout);
            if !p.is_null() {
                let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
            }
            p
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            System.dealloc(ptr, layout);
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let p = System.alloc_zeroed(layout);
            if !p.is_null() {
                let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
            }
            p
        }
    }

    #[global_allocator]
    static GLOBAL: CountingAlloc = CountingAlloc;

    pub fn reset_alloc_count() {
        let _ = ALLOCS.try_with(|c| c.set(0));
    }

    pub fn alloc_count() -> usize {
        ALLOCS.try_with(|c| c.get()).unwrap_or(0)
    }
}

#[cfg(test)]
pub use alloc_counter::{alloc_count, reset_alloc_count};

#[cfg(test)]
mod profile_tests {
    use super::*;
    use std::ffi::OsString;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvRestore {
        appdata: Option<OsString>,
        profile: &'static str,
    }

    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.appdata {
                Some(v) => env::set_var("APPDATA", v),
                None => env::remove_var("APPDATA"),
            }
            set_active_profile(self.profile);
        }
    }

    #[test]
    fn profile_file_depends_on_active_profile() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = active_profile();
        set_active_profile(PROFILE_YANDEX);
        let y = profile_file("liked_tracks.json");
        set_active_profile(PROFILE_SPOTIFY);
        let s = profile_file("liked_tracks.json");
        set_active_profile(prev);
        let ys = y.to_string_lossy().replace('\\', "/");
        let ss = s.to_string_lossy().replace('\\', "/");
        assert_ne!(ys, ss);
        assert!(ys.ends_with("profiles/yandex/liked_tracks.json"), "{ys}");
        assert!(ss.ends_with("profiles/spotify/liked_tracks.json"), "{ss}");
    }

    #[test]
    fn migrate_profiles_moves_legacy_and_never_overwrites() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = active_profile();
        let _restore = EnvRestore { appdata: env::var_os("APPDATA"), profile: prev };
        let root = env::temp_dir().join(format!("ymrs-migrate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("ym-rs")).unwrap();
        env::set_var("APPDATA", &root);
        let legacy = root.join("ym-rs");
        for name in PROFILE_FILES {
            fs::write(legacy.join(name), format!("legacy-{name}")).unwrap();
        }
        // Pre-existing yandex file must win; unrelated flat files stay untouched.
        fs::create_dir_all(root.join("ym-rs").join("profiles").join("yandex")).unwrap();
        fs::write(root.join("ym-rs").join("profiles").join("yandex").join("liked_tracks.json"), "fresh").unwrap();
        fs::write(legacy.join("keep.txt"), "keep").unwrap();
        migrate_profiles();
        let yandex = root.join("ym-rs").join("profiles").join("yandex");
        let spotify = root.join("ym-rs").join("profiles").join("spotify");
        assert!(yandex.is_dir() && spotify.is_dir());
        assert!(!legacy.join("mixes.json").exists());
        assert_eq!(fs::read_to_string(yandex.join("mixes.json")).unwrap(), "legacy-mixes.json");
        for name in PROFILE_FILES {
            if *name == "liked_tracks.json" {
                continue;
            }
            assert!(yandex.join(name).is_file(), "moved {name}");
        }
        assert_eq!(fs::read_to_string(yandex.join("liked_tracks.json")).unwrap(), "fresh");
        assert_eq!(fs::read_to_string(legacy.join("liked_tracks.json")).unwrap(), "legacy-liked_tracks.json");
        assert!(legacy.join("keep.txt").is_file());
        // Second call is a no-op and does not overwrite profile data.
        fs::write(yandex.join("mixes.json"), "edited").unwrap();
        migrate_profiles();
        assert_eq!(fs::read_to_string(yandex.join("mixes.json")).unwrap(), "edited");
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ymrs-libcache-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(dir: &std::path::Path, id: &str, bytes: usize) {
        fs::write(dir.join(format!("{id}.mp3")), vec![7u8; bytes]).unwrap();
        fs::write(dir.join(format!("{id}.size")), bytes.to_string()).unwrap();
    }

    #[test]
    fn cache_stats_counts_mp3_only() {
        let d = tmp("stats");
        put(&d, "a", 100);
        put(&d, "b", 50);
        fs::write(d.join("note.txt"), "x").unwrap();
        assert_eq!(cache_stats_in(&d), (150, 2));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn enforce_cache_removes_oldest_and_keeps_protected() {
        let d = tmp("enforce");
        put(&d, "old", 1000);
        put(&d, "mid", 1000);
        put(&d, "new", 1000);
        // Make mtimes strictly ordered: old < mid < new.
        let now = std::time::SystemTime::now();
        let set = |id: &str, secs_ago: u64| {
            let t = now - std::time::Duration::from_secs(secs_ago);
            let f = fs::OpenOptions::new().write(true).open(d.join(format!("{id}.mp3"))).unwrap();
            f.set_modified(t).unwrap();
        };
        set("old", 300);
        set("mid", 200);
        set("new", 100);
        // Limit 2200: must remove 800 bytes → only "old" goes.
        let keep: HashSet<String> = HashSet::new();
        let freed = enforce_cache_in(&d, 2200, &keep);
        assert_eq!(freed, 1000);
        assert!(!d.join("old.mp3").exists() && !d.join("old.size").exists());
        assert!(d.join("mid.mp3").exists() && d.join("new.mp3").exists());
        // Limit 500 with "new" protected: mid is removed, new survives over the limit.
        let mut keep = HashSet::new();
        keep.insert("new".to_string());
        let freed = enforce_cache_in(&d, 500, &keep);
        assert_eq!(freed, 1000);
        assert!(!d.join("mid.mp3").exists());
        assert!(d.join("new.mp3").exists());
        // Nothing to do when already under the limit.
        assert_eq!(enforce_cache_in(&d, 10_000, &keep), 0);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn clear_cache_keeps_protected_ids() {
        let d = tmp("clear");
        put(&d, "a", 100);
        put(&d, "b", 200);
        fs::write(d.join("stray.size"), "1").unwrap();
        let mut keep = HashSet::new();
        keep.insert("a".to_string());
        let freed = clear_cache_in(&d, &keep);
        assert_eq!(freed, 200);
        assert!(d.join("a.mp3").exists() && d.join("a.size").exists());
        assert!(!d.join("b.mp3").exists() && !d.join("b.size").exists());
        assert!(!d.join("stray.size").exists());
        assert_eq!(cache_stats_in(&d), (100, 1));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn fmt_helpers_do_not_allocate() {
        let mut tbuf = [0u8; 16];
        let mut nbuf = [0u8; 24];
        // Warm up any lazy std/thread-local state first.
        let _ = fmt_time_buf(3_599_000, &mut tbuf);
        let _ = fmt_usize_buf(12345, &mut nbuf);
        reset_alloc_count();
        assert_eq!(fmt_time_buf(0, &mut tbuf), "0:00");
        assert_eq!(fmt_time_buf(59_000, &mut tbuf), "0:59");
        assert_eq!(fmt_time_buf(3_599_000, &mut tbuf), "59:59");
        assert_eq!(fmt_time_buf(3_600_000, &mut tbuf), "60:00");
        assert_eq!(fmt_usize_buf(0, &mut nbuf), "0");
        assert_eq!(fmt_usize_buf(1043, &mut nbuf), "1043");
        assert_eq!(alloc_count(), 0, "fmt helpers must not allocate");
    }
}
