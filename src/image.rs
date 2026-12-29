//! Cover images: CDN URL sizing, a one-thread download/transcode worker
//! (JPEG -> PNG cache on disk) and the UI-side LRU cache of decoded bitmaps.
//!
//! Disk cache: `%LOCALAPPDATA%\ym-rs\covers\<fnv1a64(cover_uri)>_<size>.png`.
//! Memory cache: `CoverCache` keeps at most `MAX_ENTRIES` decoded GDI+ bitmaps
//! or `MAX_BYTES` (estimated as size*size*4 per image), evicting the least
//! recently used ones.

use crate::net::WorkerPool;
use crate::ui::draw;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// Cover sizes the Yandex CDN actually serves; any other `%%` substitution
/// (64, 120, 150, ...) answers 404 for at least some cover types.
pub const SIZES: [u32; 7] = [50, 100, 200, 300, 400, 700, 1000];
pub const MAX_ENTRIES: usize = 96;
pub const MAX_BYTES: usize = 24 * 1024 * 1024;
const MAX_DOWNLOAD_BYTES: usize = 10 * 1024 * 1024;
const TIMEOUT_MS: i32 = 8000;

/// Smallest CDN bucket that covers `device_px` (clamped to the largest).
pub fn pick_size(device_px: i32) -> u32 {
    let want = device_px.max(1) as u32;
    SIZES.iter().copied().find(|s| *s >= want).unwrap_or(SIZES[SIZES.len() - 1])
}

/// `https` URL for a cover URI with `%%` replaced by the chosen size.
/// URIs without `%%` are returned as-is (only the scheme is normalized).
pub fn cover_url(cover_uri: &str, size: u32) -> Option<String> {
    let u = cover_uri.trim();
    if u.is_empty() {
        return None;
    }
    let base = if let Some(rest) = u.strip_prefix("https://") {
        format!("https://{rest}")
    } else if let Some(rest) = u.strip_prefix("http://") {
        format!("https://{rest}")
    } else {
        format!("https://{u}")
    };
    if base.contains("%%") {
        Some(base.replace("%%", &format!("{size}x{size}")))
    } else {
        Some(base)
    }
}

fn fnv1a64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Stable cache key for a cover URI at a size bucket.
pub fn cache_key(cover_uri: &str, size: u32) -> String {
    format!("{:016x}_{size}", fnv1a64(cover_uri.trim()))
}

/// `%LOCALAPPDATA%\ym-rs\covers`.
pub fn covers_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("ym-rs").join("covers")
}

/// Disk cache path for a key returned by `cache_key`.
pub fn cache_path(key: &str) -> PathBuf {
    covers_dir().join(format!("{key}.png"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImgCmd {
    pub key: String,
    pub cover_uri: String,
    pub size: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImgEvent {
    pub key: String,
    pub ok: bool,
}

fn offline() -> bool {
    matches!(std::env::var("YM_RS_OFFLINE").ok().as_deref(), Some("1"))
}

/// Fetches one cover over WinHTTP and stores it as PNG in the disk cache.
/// Returns true when the cache file exists afterwards (already cached or
/// freshly written).
pub fn fetch_to_cache(cmd: &ImgCmd) -> bool {
    let path = cache_path(&cmd.key);
    if path.is_file() {
        return true;
    }
    if offline() {
        return false;
    }
    let Some(url) = cover_url(&cmd.cover_uri, cmd.size) else {
        return false;
    };
    let dir = covers_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let resp = match crate::winhttp::get(&url, &[("User-Agent", "Yandex-Music-API")], TIMEOUT_MS) {
        Ok(r) => r,
        Err(_) => return false,
    };
    if resp.status != 200 || resp.body.is_empty() || resp.body.len() > MAX_DOWNLOAD_BYTES {
        return false;
    }
    let src = dir.join(format!("{}.src", cmd.key));
    let tmp = dir.join(format!("{}.png.tmp", cmd.key));
    let _ = std::fs::remove_file(&src);
    let _ = std::fs::remove_file(&tmp);
    if std::fs::write(&src, &resp.body).is_err() {
        return false;
    }
    let res = draw::convert_image_to_png(&src, &tmp);
    let _ = std::fs::remove_file(&src);
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    let _ = std::fs::remove_file(&path);
    match std::fs::rename(&tmp, &path) {
        Ok(()) => true,
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
            false
        }
    }
}

/// Starts the single cover worker thread; `sink` receives one event per job.
pub fn start(sink: Arc<dyn Fn(ImgEvent) + Send + Sync>) -> WorkerPool<ImgCmd> {
    WorkerPool::new(
        1,
        Arc::new(move |cmd: ImgCmd| {
            let ok = fetch_to_cache(&cmd);
            sink(ImgEvent { key: cmd.key, ok });
        }),
    )
}

struct Entry {
    key: String,
    #[allow(dead_code)]
    size: u32,
    ptr: usize,
    bytes: usize,
    last_used: u64,
}

/// UI-thread LRU cache of decoded cover bitmaps (GDI+ handles).
pub struct CoverCache {
    entries: Vec<Entry>,
    map: HashMap<String, usize>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    tick: u64,
}

impl Default for CoverCache {
    fn default() -> Self {
        CoverCache::new()
    }
}

impl CoverCache {
    pub fn new() -> CoverCache {
        CoverCache {
            entries: Vec::new(),
            map: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            tick: 0,
        }
    }

    /// Returns a decoded bitmap handle for the cover. First call loads it from
    /// the disk cache or queues a download (returning None until ready).
    pub fn get(&mut self, cover_uri: &str, size: u32, tx: &WorkerPool<ImgCmd>) -> Option<usize> {
        let u = cover_uri.trim();
        if u.is_empty() || size == 0 {
            return None;
        }
        let key = cache_key(u, size);
        if self.touch(&key) {
            return Some(self.entries[self.map[&key]].ptr);
        }
        if self.failed.contains(&key) || self.pending.contains(&key) {
            return None;
        }
        let path = cache_path(&key);
        if path.is_file() {
            if let Some(ptr) = draw::load_cover(&path) {
                let bytes = (size as usize) * (size as usize) * 4;
                self.insert(key, size, ptr, bytes);
                return Some(ptr);
            }
            // Corrupt cache file: drop it and fetch again.
            let _ = std::fs::remove_file(&path);
        }
        self.pending.insert(key.clone());
        tx.submit(ImgCmd { key, cover_uri: u.to_string(), size });
        None
    }

    /// Records a worker result; returns true when the UI should repaint.
    pub fn finish(&mut self, key: &str, ok: bool) -> bool {
        let was_pending = self.pending.remove(key);
        if !ok {
            self.failed.insert(key.to_string());
        }
        was_pending
    }

    /// True when `cover_uri` permanently failed (cleared on restart).
    pub fn is_failed(&self, cover_uri: &str, size: u32) -> bool {
        self.failed.contains(&cache_key(cover_uri, size))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn touch(&mut self, key: &str) -> bool {
        if let Some(&idx) = self.map.get(key) {
            self.tick += 1;
            let tick = self.tick;
            self.entries[idx].last_used = tick;
            true
        } else {
            false
        }
    }

    fn insert(&mut self, key: String, size: u32, ptr: usize, bytes: usize) {
        self.tick += 1;
        let tick = self.tick;
        self.entries.push(Entry { key, size, ptr, bytes, last_used: tick });
        self.reindex();
        self.evict();
    }

    fn reindex(&mut self) {
        self.map.clear();
        for (i, e) in self.entries.iter().enumerate() {
            self.map.insert(e.key.clone(), i);
        }
    }

    fn evict(&mut self) {
        loop {
            if self.entries.len() <= 1 {
                break;
            }
            let total: usize = self.entries.iter().map(|e| e.bytes).sum();
            if self.entries.len() <= MAX_ENTRIES && total <= MAX_BYTES {
                break;
            }
            let Some((idx, _)) = self.entries.iter().enumerate().min_by_key(|(_, e)| e.last_used) else {
                break;
            };
            let e = self.entries.remove(idx);
            draw::dispose_bitmap(e.ptr);
            self.reindex();
        }
    }
}

impl Drop for CoverCache {
    fn drop(&mut self) {
        for e in self.entries.drain(..) {
            draw::dispose_bitmap(e.ptr);
        }
        self.map.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct OfflineGuard;
    impl OfflineGuard {
        fn on() -> OfflineGuard {
            std::env::set_var("YM_RS_OFFLINE", "1");
            OfflineGuard
        }
    }
    impl Drop for OfflineGuard {
        fn drop(&mut self) {
            std::env::remove_var("YM_RS_OFFLINE");
        }
    }

    #[test]
    fn pick_size_uses_cdn_buckets() {
        assert_eq!(pick_size(1), 50);
        assert_eq!(pick_size(50), 50);
        assert_eq!(pick_size(51), 100);
        assert_eq!(pick_size(150), 200);
        assert_eq!(pick_size(210), 300);
        assert_eq!(pick_size(350), 400);
        assert_eq!(pick_size(500), 700);
        assert_eq!(pick_size(900), 1000);
        assert_eq!(pick_size(5000), 1000);
    }

    #[test]
    fn cover_url_substitutes_size_and_scheme() {
        let uri = "avatars.yandex.net/get-music-content/42108/b293c478.a.2319819-1/%%";
        assert_eq!(
            cover_url(uri, 200).as_deref(),
            Some("https://avatars.yandex.net/get-music-content/42108/b293c478.a.2319819-1/200x200")
        );
        let pl = "avatars.yandex.net/get-music-user-playlist/27701/sm9mbrJDootdus/%%?1730453320815";
        assert_eq!(
            cover_url(pl, 50).as_deref(),
            Some("https://avatars.yandex.net/get-music-user-playlist/27701/sm9mbrJDootdus/50x50?1730453320815")
        );
        assert_eq!(cover_url("http://example.com/a.png", 100).as_deref(), Some("https://example.com/a.png"));
        assert_eq!(cover_url("https://example.com/a.png", 100).as_deref(), Some("https://example.com/a.png"));
        assert_eq!(cover_url("   ", 100), None);
        assert_eq!(cover_url("", 100), None);
    }

    #[test]
    fn cache_key_is_stable_and_size_dependent() {
        let uri = "avatars.yandex.net/x/%%";
        let a = cache_key(uri, 100);
        assert_eq!(a, cache_key(uri, 100));
        assert_ne!(a, cache_key(uri, 200));
        assert_ne!(a, cache_key("avatars.yandex.net/y/%%", 100));
        assert!(a.ends_with("_100"));
        // FNV-1a 64 of the empty string is the offset basis.
        assert_eq!(fnv1a64(""), 0xcbf29ce484222325);
        assert_eq!(fnv1a64("a"), 0xaf63dc4c8601ec8c);
    }

    #[test]
    fn offline_fetch_reports_failure_unless_cached() {
        let _g = OfflineGuard::on();
        let key = format!("offline_test_{}", std::process::id());
        let cmd = ImgCmd { key: key.clone(), cover_uri: "avatars.yandex.net/x/%%".into(), size: 50 };
        let path = cache_path(&key);
        let _ = std::fs::remove_file(&path);
        assert!(!fetch_to_cache(&cmd), "offline without a cache file must fail");
        assert!(!path.exists());
        std::fs::create_dir_all(covers_dir()).unwrap();
        std::fs::write(&path, b"cached").unwrap();
        assert!(fetch_to_cache(&cmd), "existing cache file is served offline");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn worker_emits_failure_event_offline() {
        let _g = OfflineGuard::on();
        let got: Arc<Mutex<Vec<ImgEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let sink_got = got.clone();
        {
            let pool = start(Arc::new(move |ev: ImgEvent| sink_got.lock().unwrap().push(ev)));
            let key = format!("worker_test_{}", std::process::id());
            let path = cache_path(&key);
            let _ = std::fs::remove_file(&path);
            pool.submit(ImgCmd { key: key.clone(), cover_uri: "avatars.yandex.net/x/%%".into(), size: 100 });
            // Pool drop joins the worker, so the event is in `got` afterwards.
        }
        let events = got.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert!(!events[0].ok);
        assert!(events[0].key.starts_with("worker_test_"));
    }

    #[test]
    fn lru_evicts_oldest_entry_beyond_entry_limit() {
        let mut c = CoverCache::new();
        for i in 0..MAX_ENTRIES + 5 {
            c.insert(format!("k{i}"), 50, 0, 100);
        }
        assert_eq!(c.len(), MAX_ENTRIES);
        assert!(!c.map.contains_key("k0"));
        assert!(!c.map.contains_key("k4"));
        assert!(c.map.contains_key(&format!("k{}", MAX_ENTRIES + 4)));
    }

    #[test]
    fn lru_touch_protects_entry_and_byte_budget_evicts() {
        let mut c = CoverCache::new();
        // A single entry that fills the byte budget, then two tiny ones.
        c.insert("big".into(), 400, 0, MAX_BYTES);
        c.insert("a".into(), 50, 0, 100);
        assert!(!c.map.contains_key("big"), "byte budget must evict the oldest entry");
        assert_eq!(c.len(), 1);
        // Fill the budget with tiny entries, protect "a" by touching it, then
        // add one more: "b" is now the least recently used and must go.
        c.insert("b".into(), 50, 0, 100);
        c.tick += 1;
        assert!(c.touch("a"), "touch finds cached entries");
        c.insert("c".into(), 50, 0, MAX_BYTES - 100);
        assert!(c.map.contains_key("a"), "touched entry survives eviction");
        assert!(!c.map.contains_key("b"), "least recently used entry is evicted");
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn finish_clears_pending_and_remembers_failures() {
        let mut c = CoverCache::new();
        c.pending.insert("k1".into());
        assert!(c.finish("k1", true));
        assert!(!c.pending.contains("k1"));
        assert!(!c.failed.contains("k1"));
        assert!(!c.finish("k1", true), "second finish for the same key is a no-op");
        c.pending.insert("k2".into());
        assert!(c.finish("k2", false));
        assert!(c.failed.contains("k2"));
        assert!(c.is_failed("avatars.yandex.net/x/%%", 50) == false);
    }
}
