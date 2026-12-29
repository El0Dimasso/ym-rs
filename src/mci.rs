//! Audio playback through Windows MCI (winmm.dll). No extra dependencies.
//!
//! All MCI calls are serialized by a mutex, so two threads can never interleave
//! close/open/play and end up with overlapping playback.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Mutex;

#[link(name = "winmm")]
extern "system" {
    fn mciSendStringW(cmd: *const u16, ret: *mut u16, ret_len: u32, hwnd: *mut c_void) -> u32;
    fn mciGetErrorStringW(code: u32, buf: *mut u16, len: u32) -> i32;
}

const ALIAS: &str = "ymrs";

static MCI_LOCK: Mutex<()> = Mutex::new(());
static VOLUME: AtomicU16 = AtomicU16::new(70); // percent, 0..100

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn send_raw(cmd: &str) -> Result<String, String> {
    let cmd_w = wide(cmd);
    let mut ret = vec![0u16; 256];
    let code = unsafe { mciSendStringW(cmd_w.as_ptr(), ret.as_mut_ptr(), 255, std::ptr::null_mut()) };
    if code != 0 {
        let mut buf = vec![0u16; 256];
        unsafe { mciGetErrorStringW(code, buf.as_mut_ptr(), 255) };
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        return Err(format!(
            "MCI {} ({})",
            String::from_utf16_lossy(&buf[..end]),
            code
        ));
    }
    let end = ret.iter().position(|&c| c == 0).unwrap_or(ret.len());
    Ok(String::from_utf16_lossy(&ret[..end]))
}

fn apply_volume_raw() {
    let v = VOLUME.load(Ordering::Relaxed).min(100) * 10; // 0..1000, MCI scale
    let _ = send_raw(&format!("setaudio {ALIAS} volume to {v}"));
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    MCI_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Set volume (percent 0..100). Applied to the playing track immediately.
pub fn set_volume(percent: u16) {
    VOLUME.store(percent.min(100), Ordering::Relaxed);
    let _g = lock();
    apply_volume_raw();
}

/// Open a local audio file and start playing it. Stops anything that was playing.
pub fn play_file(path: &str) -> Result<(), String> {
    let _g = lock();
    let _ = send_raw(&format!("close {ALIAS}"));
    send_raw(&format!("open \"{}\" type mpegvideo alias {ALIAS}", path))?;
    apply_volume_raw();
    send_raw(&format!("play {ALIAS}"))?;
    Ok(())
}

#[allow(dead_code)]
pub fn pause() -> Result<(), String> {
    let _g = lock();
    send_raw(&format!("pause {ALIAS}")).map(|_| ())
}

#[allow(dead_code)]
pub fn resume() -> Result<(), String> {
    let _g = lock();
    send_raw(&format!("resume {ALIAS}")).map(|_| ())
}

/// Jump to `ms` milliseconds inside the current track.
/// MCI stops the device on `seek`, so we resume it from the new position.
pub fn seek_to(ms: u64) -> Result<(), String> {
    let _g = lock();
    send_raw(&format!("seek {ALIAS} to {ms}"))?;
    send_raw(&format!("play {ALIAS}")).map(|_| ())
}

/// Stop playback and release the device. Safe to call when nothing is playing.
pub fn stop() -> Result<(), String> {
    let _g = lock();
    let _ = send_raw(&format!("stop {ALIAS}"));
    let _ = send_raw(&format!("close {ALIAS}"));
    Ok(())
}

/// "playing", "paused", "stopped", ... empty when nothing is open.
pub fn mode() -> String {
    let _g = lock();
    send_raw(&format!("status {ALIAS} mode")).unwrap_or_default()
}

pub fn length_ms() -> u64 {
    let _g = lock();
    send_raw(&format!("status {ALIAS} length"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

pub fn position_ms() -> u64 {
    let _g = lock();
    send_raw(&format!("status {ALIAS} position"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}
