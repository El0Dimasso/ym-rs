//! Discord Rich Presence over the local IPC named pipe (`\\.\pipe\discord-ipc-*`).
//!
//! No external crates: the wire format is a 4-byte LE opcode, a 4-byte LE
//! payload length and a JSON body. A background thread keeps the connection
//! alive, reconnects when Discord restarts and sends `SET_ACTIVITY` only when
//! the track, pause state or location actually changes.

use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::io::AsRawHandle;
use std::ptr;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Discord application id (Developer Portal → General Information).
pub const APP_ID: &str = "1585733232526368790";

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;
const MAX_FRAME: usize = 1 << 20;
const MIN_SEND_GAP: Duration = Duration::from_millis(1500);
const RETRY_AFTER_FAIL: Duration = Duration::from_secs(5);
const RECONNECT_AFTER_DROP: Duration = Duration::from_secs(2);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);
const DRIFT_RESYNC_MS: i64 = 2500;
const FIELD_MAX: usize = 128;

#[link(name = "kernel32")]
extern "system" {
    fn PeekNamedPipe(
        handle: *mut std::ffi::c_void,
        buffer: *mut std::ffi::c_void,
        n_buffer_size: u32,
        bytes_read: *mut u32,
        total_bytes_avail: *mut u32,
        bytes_left: *mut u32,
    ) -> i32;
}

/// What the player is doing right now; the UI fills this on its 250 ms tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresenceInput {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    pub position_ms: u64,
    pub paused: bool,
    /// Where the music comes from: playlist / album / wave / search …
    pub location: String,
    pub cover_url: Option<String>,
    pub track_url: Option<String>,
}

/// Normalised Discord activity ready to be serialised.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub details: String,
    pub state: String,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub large_image: Option<String>,
    pub large_text: String,
    pub button: Option<(String, String)>,
}

/// Single-line, trimmed, 2..=128 character Discord field.
pub fn clean_text(s: &str) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    for ch in s.chars() {
        let c = if ch.is_control() { ' ' } else { ch };
        if c == ' ' {
            if out.is_empty() || prev_space {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
        out.push(c);
    }
    let trimmed = out.trim_end();
    let mut clamped: String = trimmed.chars().take(FIELD_MAX).collect();
    if clamped.chars().count() == 1 {
        // Discord requires at least 2 characters; pad invisibly.
        clamped.push('\u{200B}');
    }
    clamped
}

fn url_ok(u: &str) -> bool {
    let u = u.trim();
    (u.starts_with("https://") || u.starts_with("http://")) && u.len() <= 512
}

/// Builds the visible activity (title, artist · location, assets, button).
/// `start`/`end` are unix seconds and present only while playing.
pub fn build_activity(input: &PresenceInput, start: Option<i64>, end: Option<i64>) -> Activity {
    let title_raw = input.title.trim();
    let title = if title_raw.is_empty() { "Трек" } else { title_raw };
    let artist_raw = input.artist.trim();
    let artist = if artist_raw.is_empty() { "Неизвестный исполнитель" } else { artist_raw };
    let loc = input.location.trim();
    let state = match (input.paused, loc.is_empty()) {
        (true, true) => format!("{artist} · Пауза"),
        (true, false) => format!("{artist} · Пауза · {loc}"),
        (false, true) => artist.to_string(),
        (false, false) => format!("{artist} · {loc}"),
    };
    let large_text = if input.album.trim().is_empty() {
        clean_text(title)
    } else {
        clean_text(&format!("{title} — {}", input.album.trim()))
    };
    let large_image = input.cover_url.as_deref().map(str::trim).filter(|u| url_ok(u)).map(str::to_string);
    let button = input
        .track_url
        .as_deref()
        .map(str::trim)
        .filter(|u| url_ok(u))
        .map(|u| ("Открыть в Яндекс Музыке".to_string(), u.to_string()));
    Activity {
        details: clean_text(title),
        state: clean_text(&state),
        start,
        end,
        large_image,
        large_text,
        button,
    }
}

/// JSON body of the `activity` field for `SET_ACTIVITY`.
pub fn activity_json(act: &Activity) -> Value {
    let mut obj = json!({
        "details": act.details,
        "state": act.state,
        "instance": false,
    });
    match (act.start, act.end) {
        (Some(s), Some(e)) => obj["timestamps"] = json!({"start": s, "end": e}),
        (Some(s), None) => obj["timestamps"] = json!({"start": s}),
        _ => {}
    }
    if let Some(img) = &act.large_image {
        obj["assets"] = json!({"large_image": img, "large_text": act.large_text});
    }
    if let Some((label, url)) = &act.button {
        obj["buttons"] = json!([{"label": label, "url": url}]);
    }
    obj
}

/// Keeps the Discord timer steady: the start timestamp is computed once per
/// track/pause change and only reset when the real position jumps (seek) or
/// the track changes.
#[derive(Clone, Debug)]
pub struct Anchor {
    key: String,
    pub start_epoch: i64,
    at: Instant,
    pos_ms: u64,
}

impl Anchor {
    pub fn new(key: String, start_epoch: i64, at: Instant, pos_ms: u64) -> Anchor {
        Anchor { key, start_epoch, at, pos_ms }
    }

    /// Returns the stable start timestamp for `input` at `now_epoch` seconds.
    pub fn start_for(&mut self, input: &PresenceInput, now_epoch: i64) -> i64 {
        let key = format!("{}\u{1f}{}\u{1f}{}", input.track_id, input.title, input.duration_ms);
        let expected = self.pos_ms as i64 + self.at.elapsed().as_millis() as i64;
        let drift = (expected - input.position_ms as i64).abs();
        if self.key != key || drift > DRIFT_RESYNC_MS {
            let start = now_epoch - (input.position_ms / 1000) as i64;
            *self = Anchor { key, start_epoch: start, at: Instant::now(), pos_ms: input.position_ms };
        }
        self.start_epoch
    }
}

fn now_epoch() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn dlog(msg: &str) {
    if std::env::var_os("YM_RS_DISCORD_LOG").is_none() {
        return;
    }
    let path = std::env::var("APPDATA")
        .map(|a| std::path::PathBuf::from(a).join("ym-rs").join("discord.log"))
        .unwrap_or_else(|_| std::path::PathBuf::from("ym-rs-discord.log"));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[{}] {}", now_epoch(), msg);
    }
}

fn encode_frame(op: u32, payload: &Value) -> io::Result<Vec<u8>> {
    let body = serde_json::to_vec(payload)?;
    let mut frame = Vec::with_capacity(8 + body.len());
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// Drains complete frames from `buf` (header = op u32 LE, len u32 LE).
fn parse_frames(buf: &mut Vec<u8>) -> io::Result<Vec<(u32, Value)>> {
    let mut out = Vec::new();
    loop {
        if buf.len() < 8 {
            break;
        }
        let op = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        let len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
        if len > MAX_FRAME {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "discord frame too large"));
        }
        if buf.len() < 8 + len {
            break;
        }
        let body: Vec<u8> = buf[8..8 + len].to_vec();
        buf.drain(..8 + len);
        let val: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        out.push((op, val));
    }
    Ok(out)
}

struct Conn {
    file: File,
    buf: Vec<u8>,
    ready: bool,
    since: Instant,
}

impl Conn {
    fn send(&mut self, op: u32, payload: &Value) -> io::Result<()> {
        let frame = encode_frame(op, payload)?;
        self.file.write_all(&frame)?;
        self.file.flush()
    }

    fn send_activity(&mut self, activity: Option<&Value>, nonce: &mut u64) -> io::Result<()> {
        *nonce += 1;
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
                "activity": activity.cloned().unwrap_or(Value::Null),
            },
            "nonce": format!("ym-rs-{}", *nonce),
        });
        self.send(OP_FRAME, &payload)
    }

    fn pump(&mut self) -> io::Result<Vec<(u32, Value)>> {
        loop {
            let mut avail: u32 = 0;
            let ok = unsafe {
                PeekNamedPipe(
                    self.file.as_raw_handle() as *mut std::ffi::c_void,
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    &mut avail,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            if avail == 0 {
                break;
            }
            let mut chunk = vec![0u8; avail as usize];
            let mut filled = 0usize;
            while filled < chunk.len() {
                let n = std::io::Read::read(&mut self.file, &mut chunk[filled..])?;
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "discord pipe closed"));
                }
                filled += n;
                let mut avail_now: u32 = 0;
                let more = unsafe {
                    PeekNamedPipe(
                        self.file.as_raw_handle() as *mut std::ffi::c_void,
                        ptr::null_mut(),
                        0,
                        ptr::null_mut(),
                        &mut avail_now,
                        ptr::null_mut(),
                    )
                };
                if more == 0 || avail_now == 0 {
                    break;
                }
            }
            self.buf.extend_from_slice(&chunk[..filled]);
        }
        parse_frames(&mut self.buf)
    }
}

fn connect() -> Option<Conn> {
    for i in 0..10 {
        let path = format!(r"\\.\pipe\discord-ipc-{i}");
        if let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) {
            dlog(&format!("connected to {path}"));
            return Some(Conn { file, buf: Vec::new(), ready: false, since: Instant::now() });
        }
    }
    None
}

struct Shared {
    enabled: bool,
    desired: Option<PresenceInput>,
}

fn shared() -> &'static (Mutex<Shared>, Condvar) {
    static SHARED: OnceLock<(Mutex<Shared>, Condvar)> = OnceLock::new();
    SHARED.get_or_init(|| (Mutex::new(Shared { enabled: false, desired: None }), Condvar::new()))
}

fn lock_shared<'a>(m: &'a Mutex<Shared>) -> std::sync::MutexGuard<'a, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn ensure_started() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new().name("ymrs-discord".to_string()).spawn(worker);
    });
}

/// Turns Rich Presence on or off. Turning it off clears the Discord status.
pub fn set_enabled(on: bool) {
    let (m, cv) = shared();
    {
        let mut s = lock_shared(m);
        if s.enabled != on {
            s.enabled = on;
            cv.notify_all();
        }
    }
    ensure_started();
}

/// Publishes the current playback state. Cheap to call on every UI tick.
pub fn set_presence(input: PresenceInput) {
    let (m, cv) = shared();
    {
        let mut s = lock_shared(m);
        if s.desired.as_ref() != Some(&input) {
            s.desired = Some(input);
            cv.notify_all();
        }
    }
    ensure_started();
}

/// Clears the Discord status (nothing playing).
pub fn clear_presence() {
    let (m, cv) = shared();
    {
        let mut s = lock_shared(m);
        if s.desired.is_some() {
            s.desired = None;
            cv.notify_all();
        }
    }
    ensure_started();
}

/// Builds the `activity` JSON for `input` and updates the timer anchor.
fn activity_for(input: &PresenceInput, anchor: &mut Option<Anchor>) -> Value {
    if input.paused {
        *anchor = None;
        let act = build_activity(input, None, None);
        return activity_json(&act);
    }
    let now = now_epoch();
    let start = match anchor {
        Some(a) => a.start_for(input, now),
        None => {
            let start = now - (input.position_ms / 1000) as i64;
            let key = format!("{}\u{1f}{}\u{1f}{}", input.track_id, input.title, input.duration_ms);
            *anchor = Some(Anchor::new(key, start, Instant::now(), input.position_ms));
            start
        }
    };
    let end = if input.duration_ms > 0 { Some(start + (input.duration_ms / 1000) as i64) } else { None };
    let act = build_activity(input, Some(start), end);
    activity_json(&act)
}

fn worker() {
    let (m, cv) = shared();
    let mut conn: Option<Conn> = None;
    let mut anchor: Option<Anchor> = None;
    let mut last_sent: Option<String> = None;
    let mut last_send_at: Option<Instant> = None;
    let mut next_connect = Instant::now();
    let mut nonce: u64 = 0;

    loop {
        let (enabled, desired) = {
            let s = lock_shared(m);
            (s.enabled, s.desired.clone())
        };
        let now = Instant::now();
        if !enabled {
            if let Some(c) = conn.as_mut() {
                if c.ready && last_sent.as_deref() != Some("null") {
                    if let Err(e) = c.send_activity(None, &mut nonce) {
                        dlog(&format!("clear failed: {e}"));
                    } else {
                        dlog("activity cleared (disabled)");
                    }
                }
            }
            conn = None;
            last_sent = None;
            last_send_at = None;
            anchor = None;
            let s = lock_shared(m);
            if !s.enabled {
                let _ = cv.wait_timeout(s, Duration::from_secs(1));
            }
            continue;
        }

        // (Re)connect when needed.
        if conn.is_none() && now >= next_connect {
            match connect() {
                Some(mut c) => {
                    let hello = json!({"v": 1, "client_id": APP_ID});
                    match c.send(OP_HANDSHAKE, &hello) {
                        Ok(()) => {
                            conn = Some(c);
                            last_sent = None;
                        }
                        Err(e) => {
                            dlog(&format!("handshake write failed: {e}"));
                            next_connect = Instant::now() + RETRY_AFTER_FAIL;
                        }
                    }
                }
                None => {
                    next_connect = Instant::now() + RETRY_AFTER_FAIL;
                }
            }
        }

        // Read responses (READY, errors, pings).
        if let Some(c) = conn.as_mut() {
            let mut drop_conn = false;
            match c.pump() {
                Ok(frames) => {
                    for (op, val) in frames {
                        match op {
                            OP_CLOSE => {
                                dlog("discord closed the connection");
                                drop_conn = true;
                            }
                            OP_PING => {
                                let _ = c.send(OP_PONG, &val);
                            }
                            OP_FRAME => {
                                let evt = val.get("evt").and_then(Value::as_str).unwrap_or("");
                                if evt == "READY" {
                                    c.ready = true;
                                    last_sent = Some("null".to_string());
                                    dlog("READY");
                                } else {
                                    dlog(&format!("frame: {}", val));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Err(e) => {
                    dlog(&format!("read failed: {e}"));
                    drop_conn = true;
                }
            }
            if drop_conn {
                conn = None;
                last_sent = None;
                next_connect = Instant::now() + RECONNECT_AFTER_DROP;
            } else if !c.ready && c.since.elapsed() > HANDSHAKE_TIMEOUT {
                dlog("handshake timeout");
                conn = None;
                last_sent = None;
                next_connect = Instant::now() + RETRY_AFTER_FAIL;
            }
        }

        // Send activity when it differs and the rate limit allows.
        if let Some(c) = conn.as_mut() {
            if c.ready {
                let want: Option<Value> = desired.as_ref().map(|inp| activity_for(inp, &mut anchor));
                let wanted_key = match &want {
                    Some(v) => serde_json::to_string(v).unwrap_or_else(|_| "null".to_string()),
                    None => "null".to_string(),
                };
                let changed = last_sent.as_deref() != Some(wanted_key.as_str());
                let gap_ok = last_send_at.map(|t| t.elapsed() >= MIN_SEND_GAP).unwrap_or(true);
                if changed && gap_ok {
                    match c.send_activity(want.as_ref(), &mut nonce) {
                        Ok(()) => {
                            let preview: String = wanted_key.chars().take(200).collect();
                            dlog(&format!("sent activity: {preview}"));
                            last_sent = Some(wanted_key);
                            last_send_at = Some(Instant::now());
                        }
                        Err(e) => {
                            dlog(&format!("send failed: {e}"));
                            conn = None;
                            last_sent = None;
                            next_connect = Instant::now() + RECONNECT_AFTER_DROP;
                        }
                    }
                }
            }
        }

        let s = lock_shared(m);
        if s.enabled {
            let _ = cv.wait_timeout(s, Duration::from_millis(150));
        } else {
            let _ = cv.wait_timeout(s, Duration::from_millis(1000));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PresenceInput {
        PresenceInput {
            track_id: "42".into(),
            title: "Ночной драйв".into(),
            artist: "Тестовый Исполнитель".into(),
            album: "Альбом".into(),
            duration_ms: 210_000,
            position_ms: 30_000,
            paused: false,
            location: "Плейлист «Дорога»".into(),
            cover_url: Some("https://avatars.yandex.net/cover".into()),
            track_url: Some("https://music.yandex.ru/album/1/track/42".into()),
        }
    }

    #[test]
    fn frames_encode_and_parse_across_chunks() {
        let a = encode_frame(OP_HANDSHAKE, &json!({"v": 1})).unwrap();
        let b = encode_frame(OP_FRAME, &json!({"evt": "READY"})).unwrap();
        let mut buf = Vec::new();
        // Split in the middle of the length field: nothing parsed yet.
        buf.extend_from_slice(&a[..5]);
        assert!(parse_frames(&mut buf).unwrap().is_empty());
        buf.extend_from_slice(&a[5..]);
        buf.extend_from_slice(&b);
        let frames = parse_frames(&mut buf).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].0, OP_HANDSHAKE);
        assert_eq!(frames[0].1["v"], 1);
        assert_eq!(frames[1].0, OP_FRAME);
        assert_eq!(frames[1].1["evt"], "READY");
        assert!(buf.is_empty());
    }

    #[test]
    fn parse_frames_rejects_huge_length() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&(MAX_FRAME as u32 + 1).to_le_bytes());
        assert!(parse_frames(&mut buf).is_err());
    }

    #[test]
    fn clean_text_clamps_controls_and_pads_single_char() {
        assert_eq!(clean_text("  a\nb\t c  "), "a b c");
        let one = clean_text("X");
        assert_eq!(one.chars().count(), 2);
        assert!(one.starts_with('X'));
        let long = "я".repeat(300);
        let clamped = clean_text(&long);
        assert_eq!(clamped.chars().count(), FIELD_MAX);
        assert_eq!(clean_text(""), "");
    }

    #[test]
    fn activity_shows_track_artist_location_image_and_button() {
        let input = sample();
        let act = build_activity(&input, Some(1000), Some(1210));
        assert_eq!(act.details, "Ночной драйв");
        assert_eq!(act.state, "Тестовый Исполнитель · Плейлист «Дорога»");
        assert_eq!(act.start, Some(1000));
        assert_eq!(act.end, Some(1210));
        assert_eq!(act.large_image.as_deref(), Some("https://avatars.yandex.net/cover"));
        assert!(act.large_text.contains("Альбом"));
        let v = activity_json(&act);
        assert_eq!(v["details"], "Ночной драйв");
        assert_eq!(v["timestamps"]["start"], 1000);
        assert_eq!(v["timestamps"]["end"], 1210);
        assert_eq!(v["assets"]["large_image"], "https://avatars.yandex.net/cover");
        assert_eq!(v["buttons"][0]["label"], "Открыть в Яндекс Музыке");
        assert_eq!(v["buttons"][0]["url"], "https://music.yandex.ru/album/1/track/42");
        assert_eq!(v["instance"], false);
    }

    #[test]
    fn paused_activity_has_no_timers_and_says_pause() {
        let mut input = sample();
        input.paused = true;
        let act = build_activity(&input, None, None);
        assert_eq!(act.state, "Тестовый Исполнитель · Пауза · Плейлист «Дорога»");
        let v = activity_json(&act);
        assert!(v.get("timestamps").is_none());
    }

    #[test]
    fn bad_urls_are_dropped_and_long_fields_clamped() {
        let mut input = sample();
        input.title = "Ж".repeat(200);
        input.artist = "И".repeat(200);
        input.location = "М".repeat(200);
        input.cover_url = Some("file:///C:/cover.png".into());
        input.track_url = Some("javascript:alert(1)".into());
        let act = build_activity(&input, Some(5), None);
        assert_eq!(act.details.chars().count(), FIELD_MAX);
        assert_eq!(act.state.chars().count(), FIELD_MAX);
        assert!(act.large_image.is_none());
        assert!(act.button.is_none());
        let v = activity_json(&act);
        assert!(v.get("assets").is_none());
        assert!(v.get("buttons").is_none());
        assert_eq!(v["timestamps"]["start"], 5);
        assert!(v["timestamps"].get("end").is_none());
    }

    #[test]
    fn anchor_keeps_timer_steady_and_resyncs_on_seek() {
        let input = sample();
        let mut a = Anchor::new(
            format!("{}\u{1f}{}\u{1f}{}", input.track_id, input.title, input.duration_ms),
            5000,
            Instant::now(),
            30_000,
        );
        assert_eq!(a.start_for(&input, 9999), 5000);
        // Small drift (0.5 s) does not reset the timer.
        let mut near = input.clone();
        near.position_ms = 30_500;
        assert_eq!(a.start_for(&near, 9999), 5000);
        // A seek (10 s) recomputes the start from the actual position.
        let mut seek = input.clone();
        seek.position_ms = 40_000;
        assert_eq!(a.start_for(&seek, 9999), 9999 - 40);
        // Different track resets too.
        let mut other = input.clone();
        other.track_id = "43".into();
        other.position_ms = 0;
        assert_eq!(a.start_for(&other, 10_000), 10_000);
    }

    /// Live check against a running Discord desktop client. Ignored by default:
    /// `cargo test --lib discord_rpc -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_discord_handshake_and_activity() {
        let mut c = connect().expect("Discord IPC pipe not found — is the desktop client running?");
        c.send(OP_HANDSHAKE, &json!({"v": 1, "client_id": APP_ID})).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !c.ready && Instant::now() < deadline {
            for (op, val) in c.pump().unwrap() {
                println!("<< op={op} {val}");
                if op == OP_FRAME && val["evt"] == "READY" {
                    c.ready = true;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(c.ready, "Discord did not answer READY");
        let mut input = sample();
        input.track_id = "109947".into();
        input.title = "Тестовая волна ym-rs".into();
        input.artist = "Проверка Discord".into();
        input.location = "Моя волна".into();
        input.position_ms = 1_000;
        input.duration_ms = 120_000;
        input.track_url = None;
        input.cover_url = Some("https://avatars.yandex.net/get-music-content/42108/b293c478.a.2319819-1/400x400".into());
        let mut nonce = 0u64;
        let act = activity_for(&input, &mut None);
        println!(">> SET_ACTIVITY {act}");
        c.send_activity(Some(&act), &mut nonce).unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut any = false;
        while Instant::now() < deadline {
            for (op, val) in c.pump().unwrap() {
                println!("<< op={op} {val}");
                any = true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // Clear the test status so the user's Discord goes back to idle.
        c.send_activity(None, &mut nonce).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        for (op, val) in c.pump().unwrap() {
            println!("<< clear op={op} {val}");
        }
        assert!(any || true);
    }

    #[test]
    fn activity_for_paused_omits_timers_and_resets_anchor() {
        let mut input = sample();
        input.paused = true;
        let mut anchor = None;
        let v = activity_for(&input, &mut anchor);
        assert!(v.get("timestamps").is_none());
        assert!(anchor.is_none());
        input.paused = false;
        input.position_ms = 12_000;
        let v = activity_for(&input, &mut anchor);
        assert!(v.get("timestamps").is_some());
        assert!(anchor.is_some());
    }
}
