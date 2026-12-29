//! Progressive audio streaming through Media Foundation's MFPlay (`mfplay.dll`).
//!
//! Unlike MCI (which needs the whole MP3 file on disk before playback starts),
//! MFPlay opens the HTTPS stream directly and starts playing after a small
//! initial buffer. The DLL is loaded dynamically so the app still starts when
//! MFPlay is unavailable (callers fall back to the MCI path on error).
//!
//! MFPlay is COM/STA based: the player object must be created on a thread that
//! called `CoInitializeEx(COINIT_APARTMENTTHREADED)` and its event callback is
//! delivered through that thread's message queue, so `pump_events()` has to be
//! called regularly on the same thread (the audio worker does this).

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::OnceLock;

type Hr = i32;

const S_OK: Hr = 0;
const E_NOINTERFACE: Hr = -2_147_467_262; // 0x80004002
const RPC_E_CHANGED_MODE: Hr = -2_147_417_850; // 0x80010106
const COINIT_APARTMENTTHREADED: u32 = 0x2;
const MF_VERSION: u32 = 0x0002_0070;
const PM_REMOVE: u32 = 0x0001;

pub(crate) const STATE_EMPTY: i32 = 0;
pub(crate) const STATE_STOPPED: i32 = 1;
pub(crate) const STATE_PLAYING: i32 = 2;
pub(crate) const STATE_PAUSED: i32 = 3;

// MFP_EVENT_TYPE values we care about.
const EVENT_MEDIAITEM_SET: u32 = 6;
const EVENT_ERROR: u32 = 10;
const EVENT_PLAYBACK_ENDED: u32 = 11;

// VT_I8 / VT_UI8: MFPlay reports positions and durations in 100 ns units.
const VT_I8: u16 = 20;
const VT_UI8: u16 = 21;

const IID_IUNKNOWN: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];
const IID_IMFP_MEDIA_PLAYER_CALLBACK: [u8; 16] = [
    0x1C, 0x04, 0xC5, 0x51, 0x9F, 0x57, 0x9A, 0x4F, 0xBA, 0x1E, 0xA6, 0x69, 0x34, 0xC1, 0xC2, 0xB2,
];

#[repr(C)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
    private: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    // Same signature as the other dynamic-loading helper in the crate.
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> Hr;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn format_hr(hr: Hr) -> String {
    format!("0x{:08X}", hr as u32)
}

// ---------------------------------------------------------------------------
// Callback object (lives for the whole process; refcount never frees it)
// ---------------------------------------------------------------------------

#[repr(C)]
struct Callback {
    vtbl: *const usize,
    refs: AtomicU32,
}

#[repr(C)]
struct EventHeader {
    event_type: u32,
    hr: Hr,
    player: *mut c_void,
    state: u32,
    media_item: *mut c_void,
}

static ITEM_SET: AtomicBool = AtomicBool::new(false);
static ENDED: AtomicBool = AtomicBool::new(false);
static ERROR_HR: AtomicI32 = AtomicI32::new(0);

unsafe extern "system" fn cb_query_interface(
    this: *mut c_void,
    riid: *const u8,
    out: *mut *mut c_void,
) -> Hr {
    if riid.is_null() || out.is_null() {
        return E_NOINTERFACE;
    }
    let mut guid = [0u8; 16];
    ptr::copy_nonoverlapping(riid, guid.as_mut_ptr(), 16);
    if guid == IID_IUNKNOWN || guid == IID_IMFP_MEDIA_PLAYER_CALLBACK {
        let cb = this as *mut Callback;
        (*cb).refs.fetch_add(1, Ordering::SeqCst);
        *out = this;
        S_OK
    } else {
        E_NOINTERFACE
    }
}

unsafe extern "system" fn cb_add_ref(this: *mut c_void) -> u32 {
    let cb = this as *mut Callback;
    (*cb).refs.fetch_add(1, Ordering::SeqCst) + 1
}

unsafe extern "system" fn cb_release(this: *mut c_void) -> u32 {
    let cb = this as *mut Callback;
    let prev = (*cb).refs.fetch_sub(1, Ordering::SeqCst);
    prev.saturating_sub(1)
}

unsafe extern "system" fn cb_event(this: *mut c_void, event: *const EventHeader) {
    let _ = this;
    if event.is_null() {
        return;
    }
    let h = &*event;
    match h.event_type {
        EVENT_MEDIAITEM_SET => ITEM_SET.store(true, Ordering::SeqCst),
        EVENT_PLAYBACK_ENDED => ENDED.store(true, Ordering::SeqCst),
        EVENT_ERROR => {
            let hr = if h.hr < 0 { h.hr } else { -1 };
            ERROR_HR.store(hr, Ordering::SeqCst);
        }
        _ => {}
    }
}

static CALLBACK: OnceLock<usize> = OnceLock::new();

fn callback() -> *mut c_void {
    let addr = *CALLBACK.get_or_init(|| {
        let table: Box<[usize; 4]> = Box::new([
            cb_query_interface as *const () as usize,
            cb_add_ref as *const () as usize,
            cb_release as *const () as usize,
            cb_event as *const () as usize,
        ]);
        let vtbl = Box::leak(table) as *const [usize; 4] as *const usize;
        let obj = Box::new(Callback { vtbl, refs: AtomicU32::new(1) });
        Box::leak(obj) as *mut Callback as usize
    });
    addr as *mut c_void
}

// ---------------------------------------------------------------------------
// API initialization (mfplat + mfplay)
// ---------------------------------------------------------------------------

type CreateFn = unsafe extern "system" fn(
    *const u16,
    i32,
    u32,
    *mut c_void,
    *mut c_void,
    *mut *mut c_void,
) -> Hr;
type StartupFn = unsafe extern "system" fn(u32, u32) -> Hr;
type PeekFn = unsafe extern "system" fn(*mut Msg, *mut c_void, u32, u32, u32) -> i32;
type TranslateFn = unsafe extern "system" fn(*const Msg) -> i32;
type DispatchFn = unsafe extern "system" fn(*const Msg) -> isize;

#[derive(Clone, Copy)]
struct Api {
    create: CreateFn,
    /// Kept alive so MFStartup stays initialized for the process lifetime.
    #[allow(dead_code)]
    startup: StartupFn,
    // Loaded through GetProcAddress so we do not clash with the main UI's
    // user32 imports (which use their own MSG layout declaration).
    peek: PeekFn,
    translate: TranslateFn,
    dispatch: DispatchFn,
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

fn api() -> Result<Api, String> {
    let r = API.get_or_init(|| {
        let hr = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED) };
        if hr < 0 && hr != RPC_E_CHANGED_MODE {
            return Err(format!("COM не инициализирован ({})", format_hr(hr)));
        }
        let plat_name = wide("mfplat.dll");
        let plat = unsafe { LoadLibraryW(plat_name.as_ptr()) };
        if plat.is_null() {
            return Err("mfplat.dll не найдена".to_string());
        }
        let startup_ptr = unsafe { GetProcAddress(plat, b"MFStartup\0".as_ptr()) };
        if startup_ptr.is_null() {
            return Err("MFStartup не найдена".to_string());
        }
        let startup: StartupFn = unsafe { std::mem::transmute(startup_ptr) };
        let hr = unsafe { startup(MF_VERSION, 0) };
        if hr < 0 {
            return Err(format!("MFStartup не запустилась ({})", format_hr(hr)));
        }
        let play_name = wide("mfplay.dll");
        let play_dll = unsafe { LoadLibraryW(play_name.as_ptr()) };
        if play_dll.is_null() {
            return Err("mfplay.dll не найдена".to_string());
        }
        let create_ptr = unsafe { GetProcAddress(play_dll, b"MFPCreateMediaPlayer\0".as_ptr()) };
        if create_ptr.is_null() {
            return Err("MFPCreateMediaPlayer не найдена".to_string());
        }
        let create: CreateFn = unsafe { std::mem::transmute(create_ptr) };
        let user_name = wide("user32.dll");
        let user = unsafe { LoadLibraryW(user_name.as_ptr()) };
        if user.is_null() {
            return Err("user32.dll не найдена".to_string());
        }
        let peek_ptr = unsafe { GetProcAddress(user, b"PeekMessageW\0".as_ptr()) };
        let translate_ptr = unsafe { GetProcAddress(user, b"TranslateMessage\0".as_ptr()) };
        let dispatch_ptr = unsafe { GetProcAddress(user, b"DispatchMessageW\0".as_ptr()) };
        if peek_ptr.is_null() || translate_ptr.is_null() || dispatch_ptr.is_null() {
            return Err("очередь сообщений user32 недоступна".to_string());
        }
        let peek: PeekFn = unsafe { std::mem::transmute(peek_ptr) };
        let translate: TranslateFn = unsafe { std::mem::transmute(translate_ptr) };
        let dispatch: DispatchFn = unsafe { std::mem::transmute(dispatch_ptr) };
        Ok(Api { create, startup, peek, translate, dispatch })
    });
    match r {
        Ok(a) => Ok(*a),
        Err(e) => Err(e.clone()),
    }
}

/// Pumps the STA message queue for the thread that owns the player.
pub fn pump_events() {
    let Ok(api) = api() else {
        return;
    };
    let mut msg: Msg = unsafe { std::mem::zeroed() };
    for _ in 0..256 {
        let has = unsafe { (api.peek)(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) };
        if has == 0 {
            break;
        }
        unsafe {
            (api.translate)(&msg);
            (api.dispatch)(&msg);
        }
    }
}

/// Converts a PROPVARIANT buffer holding a 100 ns time value into milliseconds.
/// `allow_zero` distinguishes a valid zero position from a missing duration.
fn pv_ms(pv: &[u8; 32], allow_zero: bool) -> Option<u64> {
    let vt = u16::from_le_bytes([pv[0], pv[1]]);
    if vt != VT_I8 && vt != VT_UI8 {
        return None;
    }
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&pv[8..16]);
    let v = i64::from_le_bytes(raw);
    if v < 0 || (!allow_zero && v == 0) {
        return None;
    }
    Some(v as u64 / 10_000)
}

fn seek_prop(ms: u64) -> [u8; 32] {
    let mut pv = [0u8; 32];
    pv[0..2].copy_from_slice(&VT_I8.to_le_bytes());
    let ticks = (ms as i64).saturating_mul(10_000);
    pv[8..16].copy_from_slice(&ticks.to_le_bytes());
    pv
}

/// A single MFPlay session streaming one URL. Must be used on the thread where
/// `pump_events()` runs.
pub struct MfPlayer {
    ptr: *mut c_void,
}

impl MfPlayer {
    /// Opens `url` and starts playback as soon as the first buffer arrives.
    pub fn new(url: &str) -> Result<MfPlayer, String> {
        let api = api()?;
        ITEM_SET.store(false, Ordering::SeqCst);
        ENDED.store(false, Ordering::SeqCst);
        ERROR_HR.store(0, Ordering::SeqCst);
        let w = wide(url);
        let mut raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            (api.create)(w.as_ptr(), 1, 0, callback(), ptr::null_mut(), &mut raw)
        };
        if hr < 0 || raw.is_null() {
            return Err(format!("поток не открылся ({})", format_hr(hr)));
        }
        Ok(MfPlayer { ptr: raw })
    }

    unsafe fn vtbl(&self) -> *const usize {
        if self.ptr.is_null() {
            return ptr::null();
        }
        let vtable = *(self.ptr as *const *const usize);
        vtable
    }

    fn call0(&self, index: usize) -> Hr {
        if self.ptr.is_null() {
            return -1;
        }
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> Hr =
                std::mem::transmute(*self.vtbl().add(index));
            f(self.ptr)
        }
    }

    pub fn play(&self) -> Result<(), String> {
        let hr = self.call0(3);
        if hr < 0 { Err(format!("MFPlay play ({})", format_hr(hr))) } else { Ok(()) }
    }

    pub fn pause(&self) -> Result<(), String> {
        let hr = self.call0(4);
        if hr < 0 { Err(format!("MFPlay pause ({})", format_hr(hr))) } else { Ok(()) }
    }

    #[allow(dead_code)]
    pub fn stop(&self) -> Result<(), String> {
        let hr = self.call0(5);
        if hr < 0 { Err(format!("MFPlay stop ({})", format_hr(hr))) } else { Ok(()) }
    }

    pub fn set_volume(&self, percent: u16) {
        if self.ptr.is_null() {
            return;
        }
        let v = (percent.min(100) as f32) / 100.0;
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, f32) -> Hr =
                std::mem::transmute(*self.vtbl().add(20));
            let _ = f(self.ptr, v);
        }
    }

    pub fn state(&self) -> i32 {
        if self.ptr.is_null() {
            return STATE_EMPTY;
        }
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr =
                std::mem::transmute(*self.vtbl().add(13));
            let mut st: i32 = STATE_EMPTY;
            let hr = f(self.ptr, &mut st);
            if hr < 0 { STATE_EMPTY } else { st }
        }
    }

    pub fn position_ms(&self) -> Option<u64> {
        if self.ptr.is_null() {
            return None;
        }
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const u8, *mut [u8; 32]) -> Hr =
                std::mem::transmute(*self.vtbl().add(8));
            let guid = [0u8; 16];
            let mut pv = [0u8; 32];
            let hr = f(self.ptr, guid.as_ptr(), &mut pv);
            if hr < 0 { None } else { pv_ms(&pv, true) }
        }
    }

    pub fn duration_ms(&self) -> Option<u64> {
        if self.ptr.is_null() {
            return None;
        }
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const u8, *mut [u8; 32]) -> Hr =
                std::mem::transmute(*self.vtbl().add(9));
            let guid = [0u8; 16];
            let mut pv = [0u8; 32];
            let hr = f(self.ptr, guid.as_ptr(), &mut pv);
            if hr < 0 { None } else { pv_ms(&pv, false) }
        }
    }

    pub fn set_position_ms(&self, ms: u64) -> Result<(), String> {
        if self.ptr.is_null() {
            return Err("MFPlay закрыт".to_string());
        }
        let pv = seek_prop(ms);
        let guid = [0u8; 16];
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const u8, *const [u8; 32]) -> Hr =
                std::mem::transmute(*self.vtbl().add(7));
            f(self.ptr, guid.as_ptr(), &pv)
        };
        if hr < 0 { Err(format!("MFPlay seek ({})", format_hr(hr))) } else { Ok(()) }
    }

    pub fn clear_ended(&self) {
        ENDED.store(false, Ordering::SeqCst);
    }

    pub fn ended(&self) -> bool {
        ENDED.load(Ordering::SeqCst)
    }

    pub fn error_hr(&self) -> Hr {
        ERROR_HR.load(Ordering::SeqCst)
    }

    /// Stops playback and releases the COM object. Idempotent.
    pub fn shutdown(&mut self) {
        if self.ptr.is_null() {
            return;
        }
        unsafe {
            let _ = self.call0(38);
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(*self.vtbl().add(2));
            release(self.ptr);
        }
        self.ptr = ptr::null_mut();
    }
}

impl Drop for MfPlayer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pv_i64(vt: u16, v: i64) -> [u8; 32] {
        let mut pv = [0u8; 32];
        pv[0..2].copy_from_slice(&vt.to_le_bytes());
        pv[8..16].copy_from_slice(&v.to_le_bytes());
        pv
    }

    #[test]
    fn pv_ms_reads_100ns_units() {
        assert_eq!(pv_ms(&pv_i64(VT_UI8, 1_279_210_000), false), Some(127_921));
        assert_eq!(pv_ms(&pv_i64(VT_I8, 5_000_000), true), Some(500));
        assert_eq!(pv_ms(&pv_i64(VT_UI8, 0), true), Some(0));
        assert_eq!(pv_ms(&pv_i64(VT_UI8, 0), false), None);
        assert_eq!(pv_ms(&pv_i64(0, 123), true), None);
        assert_eq!(pv_ms(&pv_i64(VT_I8, -5_000_000), true), None);
    }

    #[test]
    fn seek_prop_is_vt_i8_in_ticks() {
        let pv = seek_prop(1500);
        assert_eq!(u16::from_le_bytes([pv[0], pv[1]]), VT_I8);
        assert_eq!(i64::from_le_bytes(pv[8..16].try_into().unwrap()), 15_000_000);
    }

    #[test]
    fn format_hr_is_zero_padded_hex() {
        assert_eq!(format_hr(0), "0x00000000");
        assert_eq!(format_hr(-2_147_467_262), "0x80004002");
    }
}
