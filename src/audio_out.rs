//! Собственный звуковой тракт: Media Foundation SourceReader → наш DSP
//! (`audio_fx::FxEngine`) → WASAPI shared-mode рендер.
//!
//! Зачем свой тракт: MFPlay/MCI не позволяют вставить обработку между
//! декодером и устройством. Здесь декодер читает поток в кольцевой буфер,
//! рендер-поток забирает кадры, прогоняет через эквалайзер/эффекты и пишет
//! в WASAPI. При любой ошибке инициализации `FxPlayer::new` возвращает Err,
//! и `workers.rs` тихо откатывается на MFPlay/MCI.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::audio_fx::{FxEngine, FxSettings};

type Hr = i32;

const RPC_E_CHANGED_MODE: Hr = 0x8001_0106u32 as i32;
const COINIT_MULTITHREADED: u32 = 0;
const CLSCTX_ALL: u32 = 0x17;
const MF_VERSION: u32 = 0x0002_0070;

// --- GUIDs -----------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xA956_64D2,
    data2: 0x9614,
    data3: 0x4F35,
    data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};
const IID_IAUDIO_CLIENT: Guid = Guid {
    data1: 0x1CB9_AD4C,
    data2: 0xDBFA,
    data3: 0x4C32,
    data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
};
const IID_IAUDIO_RENDER_CLIENT: Guid = Guid {
    data1: 0xF294_ACFC,
    data2: 0x3146,
    data3: 0x4483,
    data4: [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2],
};
const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xBCDE_0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};

const MF_MT_MAJOR_TYPE: Guid = Guid {
    data1: 0x48EB_A18E,
    data2: 0xF8C9,
    data3: 0x4687,
    data4: [0xBF, 0x11, 0x0A, 0x74, 0xC9, 0xF9, 0x6A, 0x8F],
};
const MFMEDIATYPE_AUDIO: Guid = Guid {
    data1: 0x7364_7561,
    data2: 0,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};
const MF_MT_SUBTYPE: Guid = Guid {
    data1: 0xF7E3_4C9A,
    data2: 0x42E8,
    data3: 0x4714,
    data4: [0xB7, 0x4B, 0xCB, 0x29, 0xD7, 0x2C, 0x35, 0xE5],
};
const MFAUDIO_FLOAT: Guid = Guid {
    data1: 3,
    data2: 0,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};
const MFAUDIO_PCM: Guid = Guid {
    data1: 1,
    data2: 0,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};
const MF_MT_AUDIO_NUM_CHANNELS: Guid = Guid {
    data1: 0x37E4_8BF5,
    data2: 0x645E,
    data3: 0x4C5B,
    data4: [0x89, 0xDE, 0xAD, 0xA9, 0xE2, 0x9B, 0x69, 0x6A],
};
const MF_MT_AUDIO_SAMPLES_PER_SECOND: Guid = Guid {
    data1: 0x5FAE_EAE7,
    data2: 0x0290,
    data3: 0x4C31,
    data4: [0x9E, 0x8A, 0xC5, 0x34, 0xF6, 0x8D, 0x9D, 0xBA],
};
const MF_MT_AUDIO_BITS_PER_SAMPLE: Guid = Guid {
    data1: 0xF2DE_B57F,
    data2: 0x40FA,
    data3: 0x4764,
    data4: [0xAA, 0x33, 0xED, 0x4F, 0x2D, 0x1F, 0xF6, 0x69],
};
const MF_PD_DURATION: Guid = Guid {
    data1: 0x6C64_6E61,
    data2: 0x6749,
    data3: 0x4878,
    data4: [0x9B, 0x85, 0xB5, 0x8B, 0x70, 0xC7, 0x8D, 0xAE],
};

const MF_SOURCE_READER_FIRST_AUDIO_STREAM: u32 = 0xFFFF_FFFD;
const MF_SOURCE_READER_MEDIASOURCE: u32 = 0xFFFF_FFFF;
const MF_SOURCE_READERF_ENDOFSTREAM: u32 = 0x0000_0002;
const VT_I8: u16 = 20;
const VT_UI8: u16 = 21;

// --- WASAPI constants ------------------------------------------------------

const AUDCLNT_SHAREMODE_SHARED: i32 = 0;
const AUDCLNT_STREAMFLAGS_EVENTCALLBACK: u32 = 0x0004_0000;
const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;

const SAMPLE_RATE: u32 = 48_000;
/// Ёмкость кольца: 2 секунды стерео f32 (2 канала × 48000 × 2 с).
const RING_CAP_F32: usize = SAMPLE_RATE as usize * 2 * 2;
/// Сколько накопить перед стартом, чтобы не щёлкать на недоборе (200 мс).
const PREBUFFER_FRAMES: usize = (SAMPLE_RATE as usize * 200) / 1000;

// --- WinAPI ----------------------------------------------------------------

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> Hr;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const Guid,
        outer: *mut c_void,
        clsctx: u32,
        riid: *const Guid,
        out: *mut *mut c_void,
    ) -> Hr;
    fn CoTaskMemFree(pv: *mut c_void);
    fn PropVariantClear(pv: *mut PropVariant) -> Hr;
}

extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
    fn CreateEventW(
        attrs: *mut c_void,
        manual_reset: i32,
        initial_state: i32,
        name: *const u16,
    ) -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hex_hr(hr: Hr) -> String {
    format!("0x{:08X}", hr as u32)
}

unsafe fn vtable_slot(obj: *mut c_void, index: usize) -> *const c_void {
    let vtbl = *(obj as *const *const *const c_void);
    *vtbl.add(index)
}

unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(vtable_slot(obj, 2));
        f(obj);
    }
}

struct ComGuard {
    active: bool,
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.active {
            unsafe { CoUninitialize() };
        }
    }
}

// --- URL helper ------------------------------------------------------------

/// Превращает локальный путь в file:// URL; http(s):// и file:// проходят
/// как есть. Кодируются пробелы, кириллица и служебные символы (кроме `/` и `:`).
pub fn url_from_path(path: &str) -> String {
    if path.starts_with("http://")
        || path.starts_with("https://")
        || path.starts_with("file://")
    {
        return path.to_string();
    }
    let normalized = path.replace('\\', "/");
    let (prefix, rest) = if let Some(unc) = normalized.strip_prefix("//") {
        ("file://", unc)
    } else {
        ("file:///", normalized.trim_start_matches('/'))
    };
    let mut out = String::with_capacity(prefix.len() + rest.len() * 2);
    out.push_str(prefix);
    for &b in rest.as_bytes() {
        let keep = b.is_ascii_alphanumeric() || matches!(b, b'/' | b':' | b'-' | b'.' | b'_' | b'~');
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

// --- Media Foundation SourceReader -----------------------------------------

type MfStartupFn = unsafe extern "system" fn(u32, u32) -> Hr;
type MfShutdownFn = unsafe extern "system" fn() -> Hr;
type MfCreateMediaTypeFn = unsafe extern "system" fn(*mut *mut c_void) -> Hr;
type MfCreateReaderFromUrlFn =
    unsafe extern "system" fn(*const u16, *mut c_void, *mut *mut c_void) -> Hr;

struct MfSession {
    shutdown: Option<MfShutdownFn>,
    com: ComGuard,
}

impl MfSession {
    unsafe fn init() -> Result<Self, String> {
        let hr = CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED);
        if hr < 0 && hr != RPC_E_CHANGED_MODE {
            return Err(format!("FX: COM не инициализирован ({})", hex_hr(hr)));
        }
        let com = ComGuard { active: hr >= 0 };
        let plat_name = wide("mfplat.dll");
        let plat = LoadLibraryW(plat_name.as_ptr());
        if plat.is_null() {
            return Err("FX: mfplat.dll не найдена".into());
        }
        let startup_ptr = GetProcAddress(plat, b"MFStartup\0".as_ptr());
        if startup_ptr.is_null() {
            return Err("FX: MFStartup не найдена".into());
        }
        let startup: MfStartupFn = std::mem::transmute(startup_ptr);
        let hr = startup(MF_VERSION, 0);
        if hr < 0 {
            return Err(format!("FX: MFStartup ({})", hex_hr(hr)));
        }
        let shutdown_ptr = GetProcAddress(plat, b"MFShutdown\0".as_ptr());
        let shutdown = if shutdown_ptr.is_null() {
            None
        } else {
            Some(std::mem::transmute::<*const c_void, MfShutdownFn>(shutdown_ptr))
        };
        Ok(MfSession { shutdown, com })
    }
}

impl Drop for MfSession {
    fn drop(&mut self) {
        if let Some(f) = self.shutdown {
            unsafe { f() };
        }
        let _ = self.com;
    }
}

#[repr(C)]
struct PropVariant {
    vt: u16,
    _r: [u16; 3],
    data: [u64; 2],
}

impl Default for PropVariant {
    fn default() -> Self {
        PropVariant { vt: 0, _r: [0; 3], data: [0; 2] }
    }
}

#[derive(Clone, Copy)]
struct DecFmt {
    channels: usize,
    float: bool,
    bits: u16,
}

#[derive(Clone, Copy)]
struct OutFmt {
    channels: usize,
    rate: u32,
    float: bool,
    bits: u16,
}

struct ReaderHandle {
    ptr: *mut c_void,
    fmt: DecFmt,
    len_ms: u64,
}

impl Drop for ReaderHandle {
    fn drop(&mut self) {
        unsafe { com_release(self.ptr) };
    }
}

unsafe fn open_reader(url: &str, mf: &MfSession) -> Result<ReaderHandle, String> {
    let plat_name = wide("mfplat.dll");
    let plat = LoadLibraryW(plat_name.as_ptr());
    if plat.is_null() {
        return Err("FX: mfplat.dll не найдена".into());
    }
    let rw_name = wide("mfreadwrite.dll");
    let rw = LoadLibraryW(rw_name.as_ptr());
    if rw.is_null() {
        return Err("FX: mfreadwrite.dll не найдена".into());
    }
    let create_mt_ptr = GetProcAddress(plat, b"MFCreateMediaType\0".as_ptr());
    let create_reader_ptr = GetProcAddress(rw, b"MFCreateSourceReaderFromURL\0".as_ptr());
    if create_mt_ptr.is_null() || create_reader_ptr.is_null() {
        return Err("FX: функции SourceReader не найдены".into());
    }
    let _ = mf;
    let create_mt: MfCreateMediaTypeFn = std::mem::transmute(create_mt_ptr);
    let create_reader: MfCreateReaderFromUrlFn = std::mem::transmute(create_reader_ptr);

    let mut reader: *mut c_void = ptr::null_mut();
    let url_w = wide(url);
    let hr = create_reader(url_w.as_ptr(), ptr::null_mut(), &mut reader);
    if hr < 0 || reader.is_null() {
        return Err(format!("FX: SourceReader не открыт ({})", hex_hr(hr)));
    }

    let mut configured = false;
    let mut fmt = DecFmt { channels: 2, float: true, bits: 32 };
    let mut last_hr = -1i32;
    for subtype in [MFAUDIO_FLOAT, MFAUDIO_PCM] {
        let mut mt: *mut c_void = ptr::null_mut();
        let hr = create_mt(&mut mt);
        if hr < 0 || mt.is_null() {
            com_release(reader);
            return Err(format!("FX: MFCreateMediaType ({})", hex_hr(hr)));
        }
        let mt_set_guid: unsafe extern "system" fn(*mut c_void, *const Guid, *const Guid) -> Hr =
            std::mem::transmute(vtable_slot(mt, 24));
        let mt_set_u32: unsafe extern "system" fn(*mut c_void, *const Guid, u32) -> Hr =
            std::mem::transmute(vtable_slot(mt, 21));
        mt_set_guid(mt, &MF_MT_MAJOR_TYPE, &MFMEDIATYPE_AUDIO);
        mt_set_guid(mt, &MF_MT_SUBTYPE, &subtype);
        mt_set_u32(mt, &MF_MT_AUDIO_NUM_CHANNELS, 2);
        mt_set_u32(mt, &MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE);
        if subtype == MFAUDIO_PCM {
            mt_set_u32(mt, &MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
        } else {
            mt_set_u32(mt, &MF_MT_AUDIO_BITS_PER_SAMPLE, 32);
        }
        let set_type: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut c_void) -> Hr =
            std::mem::transmute(vtable_slot(reader, 7));
        let hr = set_type(reader, MF_SOURCE_READER_FIRST_AUDIO_STREAM, ptr::null_mut(), mt as *mut c_void);
        com_release(mt);
        last_hr = hr;
        if hr >= 0 {
            configured = true;
            break;
        }
    }
    if !configured {
        com_release(reader);
        return Err(format!("FX: SetCurrentMediaType ({})", hex_hr(last_hr)));
    }

    let mut cur: *mut c_void = ptr::null_mut();
    let get_type: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hr =
        std::mem::transmute(vtable_slot(reader, 6));
    let hr = get_type(reader, MF_SOURCE_READER_FIRST_AUDIO_STREAM, &mut cur);
    if hr < 0 || cur.is_null() {
        com_release(reader);
        return Err(format!("FX: GetCurrentMediaType ({})", hex_hr(hr)));
    }
    let mt_get_guid: unsafe extern "system" fn(*mut c_void, *const Guid, *mut Guid) -> Hr =
        std::mem::transmute(vtable_slot(cur, 10));
    let mt_get_u32: unsafe extern "system" fn(*mut c_void, *const Guid, *mut u32) -> Hr =
        std::mem::transmute(vtable_slot(cur, 7));
    let mut sub = Guid { data1: 0, data2: 0, data3: 0, data4: [0; 8] };
    let mut ch: u32 = 2;
    let mut bits: u32 = 0;
    mt_get_guid(cur, &MF_MT_SUBTYPE, &mut sub);
    mt_get_u32(cur, &MF_MT_AUDIO_NUM_CHANNELS, &mut ch);
    mt_get_u32(cur, &MF_MT_AUDIO_BITS_PER_SAMPLE, &mut bits);
    com_release(cur);
    let float = sub.data1 == MFAUDIO_FLOAT.data1;
    if sub.data1 != MFAUDIO_FLOAT.data1 && sub.data1 != MFAUDIO_PCM.data1 {
        com_release(reader);
        return Err(format!("FX: неподдерживаемый формат декодера (subtype {:08X})", sub.data1));
    }
    if ch == 0 || (float && bits != 0 && bits != 32) || (!float && bits != 16) {
        com_release(reader);
        return Err(format!(
            "FX: неподдерживаемый формат декодера (float={float} bits={bits} ch={ch})"
        ));
    }
    fmt.channels = ch as usize;
    fmt.float = float;
    fmt.bits = if float { 32 } else { 16 };

    let len_ms = query_reader_duration(reader);
    Ok(ReaderHandle { ptr: reader, fmt, len_ms })
}

/// Asks the SourceReader media source for `MF_PD_DURATION` (100 ns units).
/// Remote streams often omit this attribute, in which case the caller falls
/// back to the catalog track duration (and the decoder measures it at EOF).
unsafe fn query_reader_duration(reader: *mut c_void) -> u64 {
    let get_attr: unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut PropVariant) -> Hr =
        std::mem::transmute(vtable_slot(reader, 12));
    let mut pv = PropVariant::default();
    let hr = get_attr(reader, MF_SOURCE_READER_MEDIASOURCE, &MF_PD_DURATION, &mut pv);
    let mut ms = 0u64;
    if hr >= 0 && (pv.vt == VT_UI8 || pv.vt == VT_I8) {
        ms = pv.data[0] / 10_000;
    }
    PropVariantClear(&mut pv);
    ms
}

const GUID_NULL: Guid = Guid { data1: 0, data2: 0, data3: 0, data4: [0; 8] };

unsafe fn set_reader_position(reader: *mut c_void, ms: u64) -> Hr {
    let pv = PropVariant { vt: VT_I8, _r: [0; 3], data: [ms.saturating_mul(10_000), 0] };
    let set_pos: unsafe extern "system" fn(*mut c_void, *const Guid, *const PropVariant) -> Hr =
        std::mem::transmute(vtable_slot(reader, 8));
    set_pos(reader, &GUID_NULL, &pv)
}

/// Конвертирует сырые байты буфера декодера в interleaved stereo f32.
fn convert_pcm(bytes: &[u8], fmt: DecFmt) -> Vec<f32> {
    let channels = fmt.channels.max(1);
    let bps = if fmt.float { 4 } else { (fmt.bits as usize / 8).max(1) };
    let frame_bytes = channels * bps;
    if frame_bytes == 0 {
        return Vec::new();
    }
    let frames = bytes.len() / frame_bytes;
    let mut out = Vec::with_capacity(frames * 2);
    for f in 0..frames {
        let base = f * frame_bytes;
        let mut vals = [0.0f32; 2];
        for (c, slot) in vals.iter_mut().enumerate() {
            if c >= channels {
                break;
            }
            let off = base + c * bps;
            let v = if fmt.float {
                f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
            } else if fmt.bits == 16 {
                let raw = i16::from_le_bytes([bytes[off], bytes[off + 1]]);
                raw as f32 / 32768.0
            } else if fmt.bits == 24 {
                let raw = (bytes[off] as i32)
                    | ((bytes[off + 1] as i32) << 8)
                    | ((bytes[off + 2] as i32) << 16);
                let signed = (raw << 8) >> 8;
                signed as f32 / 8_388_608.0
            } else {
                let raw = i32::from_le_bytes([
                    bytes[off],
                    bytes[off + 1],
                    bytes[off + 2],
                    bytes[off + 3],
                ]);
                raw as f32 / 2_147_483_648.0
            };
            *slot = v;
        }
        if channels == 1 {
            out.push(vals[0]);
            out.push(vals[0]);
        } else {
            out.push(vals[0]);
            out.push(vals[1]);
        }
    }
    out
}

unsafe fn sample_to_stereo(sample: *mut c_void, fmt: DecFmt) -> Result<Vec<f32>, String> {
    let to_buf: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr =
        std::mem::transmute(vtable_slot(sample, 41));
    let mut buf: *mut c_void = ptr::null_mut();
    let hr = to_buf(sample, &mut buf);
    if hr < 0 || buf.is_null() {
        return Err(format!("FX: ConvertToContiguousBuffer ({})", hex_hr(hr)));
    }
    let lock: unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> Hr =
        std::mem::transmute(vtable_slot(buf, 3));
    let unlock: unsafe extern "system" fn(*mut c_void) -> Hr =
        std::mem::transmute(vtable_slot(buf, 4));
    let get_len: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hr =
        std::mem::transmute(vtable_slot(buf, 5));
    let mut ptr_data: *mut u8 = ptr::null_mut();
    let mut max_len: u32 = 0;
    let mut cur_len: u32 = 0;
    let hr = lock(buf, &mut ptr_data, &mut max_len, &mut cur_len);
    if hr < 0 || ptr_data.is_null() {
        com_release(buf);
        return Err(format!("FX: IMFMediaBuffer::Lock ({})", hex_hr(hr)));
    }
    if cur_len == 0 {
        let _ = get_len(buf, &mut cur_len);
    }
    let len = cur_len.min(max_len) as usize;
    let bytes = std::slice::from_raw_parts(ptr_data, len);
    let out = convert_pcm(bytes, fmt);
    unlock(buf);
    com_release(buf);
    Ok(out)
}

// --- Shared state ----------------------------------------------------------

struct RingState {
    data: VecDeque<f32>,
    eof: bool,
    len_ms: u64,
    #[allow(dead_code)]
    epoch: u64,
}

struct Shared {
    ring: Mutex<RingState>,
    cv: Condvar,
    paused: AtomicBool,
    stop: AtomicBool,
    seek_gen: AtomicU64,
    base_pos_ms: AtomicU64,
    position_ms: AtomicU64,
    duration_ms: AtomicU64,
    volume: AtomicU16,
    fx: Mutex<FxSettings>,
    fx_version: AtomicU64,
    mode: Mutex<String>,
    error: Mutex<Option<String>>,
    has_error: AtomicBool,
}

impl Shared {
    fn new(fx: FxSettings, volume: u16) -> Self {
        Shared {
            ring: Mutex::new(RingState {
                data: VecDeque::with_capacity(RING_CAP_F32),
                eof: false,
                len_ms: 0,
                epoch: 0,
            }),
            cv: Condvar::new(),
            paused: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            seek_gen: AtomicU64::new(0),
            base_pos_ms: AtomicU64::new(0),
            position_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(0),
            volume: AtomicU16::new(volume.min(100)),
            fx: Mutex::new(fx),
            fx_version: AtomicU64::new(1),
            mode: Mutex::new("loading".to_string()),
            error: Mutex::new(None),
            has_error: AtomicBool::new(false),
        }
    }

    fn set_mode(&self, next: &str) {
        if let Ok(mut m) = self.mode.lock() {
            if m.as_str() != next {
                *m = next.to_string();
            }
        }
    }

    fn set_error(&self, msg: String) {
        if let Ok(mut e) = self.error.lock() {
            if e.is_none() {
                *e = Some(msg.clone());
            }
        }
        self.has_error.store(true, Ordering::SeqCst);
        if let Ok(mut m) = self.mode.lock() {
            *m = format!("error: {msg}");
        }
    }

    fn clear_ring(&self) {
        if let Ok(mut r) = self.ring.lock() {
            r.data.clear();
            r.eof = false;
            r.epoch = r.epoch.wrapping_add(1);
        }
        self.cv.notify_all();
    }
}

// --- Decoder thread --------------------------------------------------------

enum DecCmd {
    Seek(u64),
    Stop,
}

enum PushOutcome {
    Done,
    Seek(u64),
    Stop,
}

fn decode_thread(
    shared: Arc<Shared>,
    url: String,
    rx: Receiver<DecCmd>,
    ready: Sender<Result<(), String>>,
) {
    unsafe {
        let mf = match MfSession::init() {
            Ok(m) => m,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        let reader = match open_reader(&url, &mf) {
            Ok(r) => r,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        {
            let mut r = shared.ring.lock().unwrap_or_else(|e| e.into_inner());
            r.len_ms = reader.len_ms;
            shared.duration_ms.store(reader.len_ms, Ordering::SeqCst);
        }
        if ready.send(Ok(())).is_err() {
            return;
        }
        let fmt = reader.fmt;
        let reader_ptr = reader.ptr;
        let read_sample: unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            *mut u32,
            *mut u32,
            *mut i64,
            *mut *mut c_void,
        ) -> Hr = std::mem::transmute(vtable_slot(reader_ptr, 9));

        let mut decoded_frames: u64 = 0;
        let mut seeked = false;
        let mut eof_idle = false;
        loop {
            if shared.stop.load(Ordering::SeqCst) {
                break;
            }
            let mut stop = false;
            loop {
                match rx.try_recv() {
                    Ok(DecCmd::Stop) => {
                        stop = true;
                        break;
                    }
                    Ok(DecCmd::Seek(ms)) => {
                        let hr = set_reader_position(reader_ptr, ms);
                        decoded_frames = 0;
                        seeked = true;
                        if hr < 0 {
                            shared.set_error(format!("поиск позиции ({})", hex_hr(hr)));
                            stop = true;
                            break;
                        }
                        shared.clear_ring();
                        eof_idle = false;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        stop = true;
                        break;
                    }
                }
            }
            if stop {
                break;
            }
            if eof_idle {
                match rx.recv_timeout(Duration::from_millis(150)) {
                    Ok(DecCmd::Stop) => break,
                    Ok(DecCmd::Seek(ms)) => {
                        let hr = set_reader_position(reader_ptr, ms);
                        decoded_frames = 0;
                        seeked = true;
                        if hr < 0 {
                            shared.set_error(format!("поиск позиции ({})", hex_hr(hr)));
                            break;
                        }
                        shared.clear_ring();
                        eof_idle = false;
                        continue;
                    }
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }

            let mut idx: u32 = 0;
            let mut flags: u32 = 0;
            let mut ts: i64 = 0;
            let mut sample: *mut c_void = ptr::null_mut();
            let hr = read_sample(
                reader_ptr,
                MF_SOURCE_READER_FIRST_AUDIO_STREAM,
                0,
                &mut idx,
                &mut flags,
                &mut ts,
                &mut sample,
            );
            if hr < 0 {
                shared.set_error(format!("чтение потока ({})", hex_hr(hr)));
                break;
            }
            if !sample.is_null() {
                let converted = sample_to_stereo(sample, fmt);
                com_release(sample);
                let samples = match converted {
                    Ok(v) => v,
                    Err(e) => {
                        shared.set_error(e);
                        break;
                    }
                };
                if !samples.is_empty() {
                    let nfr = (samples.len() / 2) as u64;
                    decoded_frames += nfr;
                    match push_samples(&shared, &rx, reader_ptr, &samples) {
                        PushOutcome::Done => {}
                        PushOutcome::Stop => break,
                        PushOutcome::Seek(ms) => {
                            let hr = set_reader_position(reader_ptr, ms);
                            decoded_frames = 0;
                            seeked = true;
                            if hr < 0 {
                                shared.set_error(format!("поиск позиции ({})", hex_hr(hr)));
                                break;
                            }
                            eof_idle = false;
                            continue;
                        }
                    }
                }
            } else if flags & MF_SOURCE_READERF_ENDOFSTREAM == 0 {
                thread::sleep(Duration::from_millis(2));
            }

            if flags & MF_SOURCE_READERF_ENDOFSTREAM != 0 {
                let len = {
                    let mut r = shared.ring.lock().unwrap_or_else(|e| e.into_inner());
                    // After a seek decoded_frames counts only the tail, so it
                    // can't be used as the track duration. Remote streams often
                    // lack MF_PD_DURATION; the UI already falls back to the
                    // catalog duration for those.
                    if r.len_ms == 0 && !seeked {
                        r.len_ms = decoded_frames * 1000 / SAMPLE_RATE as u64;
                    }
                    r.eof = true;
                    r.len_ms
                };
                shared.duration_ms.store(len, Ordering::SeqCst);
                shared.cv.notify_all();
                eof_idle = true;
            }
        }
        drop(reader);
        let _ = &mf;
        let _ = &url;
    }
}

/// Кладёт stereo f32 в кольцо, следя за командами и не переполняя буфер.
fn push_samples(
    shared: &Arc<Shared>,
    rx: &Receiver<DecCmd>,
    reader: *mut c_void,
    samples: &[f32],
) -> PushOutcome {
    let mut pos = 0usize;
    while pos < samples.len() {
        let mut ring = shared.ring.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match rx.try_recv() {
                Ok(DecCmd::Stop) => return PushOutcome::Stop,
                Ok(DecCmd::Seek(ms)) => {
                    ring.data.clear();
                    ring.eof = false;
                    ring.epoch = ring.epoch.wrapping_add(1);
                    shared.cv.notify_all();
                    let _ = reader;
                    return PushOutcome::Seek(ms);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return PushOutcome::Stop,
            }
        }
        if shared.stop.load(Ordering::SeqCst) {
            return PushOutcome::Stop;
        }
        let free = RING_CAP_F32.saturating_sub(ring.data.len());
        if free >= 2 {
            let take = free.min(samples.len() - pos) & !1;
            if take == 0 {
                break;
            }
            ring.data.extend(samples[pos..pos + take].iter().copied());
            pos += take;
            shared.cv.notify_all();
            if pos >= samples.len() {
                return PushOutcome::Done;
            }
            // Кольцо заполнилось до конца сэмпла — отпускаем блокировку и
            // ждём, пока рендер освободит место под остаток, а не теряем его.
            continue;
        }
        let (g, _) = shared
            .cv
            .wait_timeout(ring, Duration::from_millis(20))
            .unwrap_or_else(|e| e.into_inner());
        ring = g;
    }
    PushOutcome::Done
}

// --- WASAPI render thread --------------------------------------------------

#[repr(C, packed(2))]
#[derive(Clone, Copy)]
struct WaveFormatEx {
    format_tag: u16,
    channels: u16,
    samples_per_sec: u32,
    avg_bytes_per_sec: u32,
    block_align: u16,
    bits_per_sample: u16,
    cb_size: u16,
}

struct RenderDev {
    client: *mut c_void,
    render: *mut c_void,
    event: *mut c_void,
    buffer_frames: u32,
    fmt: OutFmt,
}

impl Drop for RenderDev {
    fn drop(&mut self) {
        unsafe {
            if !self.client.is_null() {
                let stop: unsafe extern "system" fn(*mut c_void) -> Hr =
                    std::mem::transmute(vtable_slot(self.client, 11));
                stop(self.client);
            }
            com_release(self.render);
            com_release(self.client);
            if !self.event.is_null() {
                CloseHandle(self.event);
            }
        }
    }
}

/// Безопасный разбор формата: возвращает (float, channels, rate, bits, block_align).
fn parse_wave_format_ptr(p: *const u8) -> Result<(bool, usize, u32, u16, usize), String> {
    unsafe {
        if p.is_null() {
            return Err("пустой WAVEFORMATEX".into());
        }
        let tag = ptr::read_unaligned(p as *const u16);
        let channels = ptr::read_unaligned(p.add(2) as *const u16) as usize;
        let rate = ptr::read_unaligned(p.add(4) as *const u32);
        let block_align = ptr::read_unaligned(p.add(12) as *const u16) as usize;
        let bits = ptr::read_unaligned(p.add(14) as *const u16);
        let cb = ptr::read_unaligned(p.add(16) as *const u16) as usize;
        if channels == 0 || rate == 0 {
            return Err("некорректный формат устройства".into());
        }
        let mut float = tag == 3;
        if tag == 0xFFFE && cb >= 22 {
            let sub = ptr::read_unaligned(p.add(24) as *const Guid);
            float = sub.data1 == 3;
        }
        Ok((float, channels, rate, bits, block_align.max(channels * (bits as usize / 8))))
    }
}

unsafe fn init_render_device() -> Result<RenderDev, String> {
    let mut enumerator: *mut c_void = ptr::null_mut();
    let hr = CoCreateInstance(
        &CLSID_MM_DEVICE_ENUMERATOR,
        ptr::null_mut(),
        CLSCTX_ALL,
        &IID_IMM_DEVICE_ENUMERATOR,
        &mut enumerator,
    );
    if hr < 0 || enumerator.is_null() {
        return Err(format!("WASAPI: нет доступа к устройствам ({})", hex_hr(hr)));
    }
    let get_default: unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> Hr =
        std::mem::transmute(vtable_slot(enumerator, 4));
    let mut device: *mut c_void = ptr::null_mut();
    let hr = get_default(enumerator, 0, 0, &mut device);
    com_release(enumerator);
    if hr < 0 || device.is_null() {
        return Err(format!("WASAPI: нет устройства вывода ({})", hex_hr(hr)));
    }
    let activate: unsafe extern "system" fn(
        *mut c_void,
        *const Guid,
        u32,
        *mut c_void,
        *mut *mut c_void,
    ) -> Hr = std::mem::transmute(vtable_slot(device, 3));
    let mut client: *mut c_void = ptr::null_mut();
    let hr = activate(device, &IID_IAUDIO_CLIENT, CLSCTX_ALL, ptr::null_mut(), &mut client);
    com_release(device);
    if hr < 0 || client.is_null() {
        return Err(format!("WASAPI: IAudioClient ({})", hex_hr(hr)));
    }

    let get_mix: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr =
        std::mem::transmute(vtable_slot(client, 8));
    let mut mix: *mut c_void = ptr::null_mut();
    let hr = get_mix(client, &mut mix);
    if hr < 0 || mix.is_null() {
        com_release(client);
        return Err(format!("WASAPI: GetMixFormat ({})", hex_hr(hr)));
    }
    let parsed = parse_wave_format_ptr(mix as *const u8);
    let mix_cb = ptr::read_unaligned((mix as *const u8).add(16) as *const u16) as usize;
    let mix_len = 18 + mix_cb;
    let mix_bytes = std::slice::from_raw_parts(mix as *const u8, mix_len).to_vec();
    CoTaskMemFree(mix);
    let (mix_float, mix_ch, mix_rate, mix_bits, _mix_block) = match parsed {
        Ok(v) => v,
        Err(e) => {
            com_release(client);
            return Err(format!("WASAPI: {e}"));
        }
    };

    let event = CreateEventW(ptr::null_mut(), 0, 0, ptr::null());
    if event.is_null() {
        com_release(client);
        return Err("WASAPI: CreateEventW не удалось".into());
    }

    let chosen: Vec<u8>;
    let out_fmt: OutFmt;
    let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
    // В общем режиме рендер обычно уже float32/48к; иначе пробуем включить
    // AUTOCONVERTPCM и отдавать наш 48к float32 стерео.
    if mix_float && mix_bits == 32 && mix_rate == SAMPLE_RATE && mix_ch >= 1 {
        chosen = mix_bytes;
        out_fmt = OutFmt {
            channels: mix_ch,
            rate: SAMPLE_RATE,
            float: true,
            bits: 32,
        };
    } else {
        let wf = WaveFormatEx {
            format_tag: 3,
            channels: 2,
            samples_per_sec: SAMPLE_RATE,
            avg_bytes_per_sec: SAMPLE_RATE * 2 * 4,
            block_align: 8,
            bits_per_sample: 32,
            cb_size: 0,
        };
        chosen = std::slice::from_raw_parts(&wf as *const WaveFormatEx as *const u8, 18).to_vec();
        out_fmt = OutFmt { channels: 2, rate: SAMPLE_RATE, float: true, bits: 32 };
        flags |= AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    }
    let init: unsafe extern "system" fn(*mut c_void, i32, u32, i64, i64, *const c_void, *const Guid) -> Hr =
        std::mem::transmute(vtable_slot(client, 3));
    let hr = init(
        client,
        AUDCLNT_SHAREMODE_SHARED,
        flags,
        1_000_000,
        0,
        chosen.as_ptr() as *const c_void,
        ptr::null(),
    );
    if hr < 0 {
        CloseHandle(event);
        com_release(client);
        return Err(format!(
            "WASAPI: Initialize ({}, mix {} Гц {} каналов {} бит)",
            hex_hr(hr), mix_rate, mix_ch, mix_bits
        ));
    }
    let set_event: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hr =
        std::mem::transmute(vtable_slot(client, 13));
    let hr = set_event(client, event);
    if hr < 0 {
        CloseHandle(event);
        com_release(client);
        return Err(format!("WASAPI: SetEventHandle ({})", hex_hr(hr)));
    }
    let mut render: *mut c_void = ptr::null_mut();
    let get_service: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hr =
        std::mem::transmute(vtable_slot(client, 14));
    let hr = get_service(client, &IID_IAUDIO_RENDER_CLIENT, &mut render);
    if hr < 0 || render.is_null() {
        CloseHandle(event);
        com_release(client);
        return Err(format!("WASAPI: IAudioRenderClient ({})", hex_hr(hr)));
    }
    let get_bufsize: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hr =
        std::mem::transmute(vtable_slot(client, 4));
    let mut buffer_frames: u32 = 0;
    let hr = get_bufsize(client, &mut buffer_frames);
    if hr < 0 || buffer_frames == 0 {
        com_release(render);
        CloseHandle(event);
        com_release(client);
        return Err(format!("WASAPI: GetBufferSize ({})", hex_hr(hr)));
    }
    let start: unsafe extern "system" fn(*mut c_void) -> Hr =
        std::mem::transmute(vtable_slot(client, 10));
    let hr = start(client);
    if hr < 0 {
        com_release(render);
        CloseHandle(event);
        com_release(client);
        return Err(format!("WASAPI: Start ({})", hex_hr(hr)));
    }
    Ok(RenderDev { client, render, event, buffer_frames, fmt: out_fmt })
}

/// Пишет обработанные stereo f32 в буфер устройства в его формате.
fn write_device(ptr_out: *mut u8, frames: usize, fmt: &OutFmt, samples: &[f32]) {
    let ch = fmt.channels.max(1);
    let bps = (fmt.bits as usize / 8).max(1);
    let block = ch * bps;
    let buf = unsafe { std::slice::from_raw_parts_mut(ptr_out, frames * block) };
    for f in 0..frames {
        let l = samples.get(f * 2).copied().unwrap_or(0.0);
        let r = samples.get(f * 2 + 1).copied().unwrap_or(0.0);
        for c in 0..ch {
            let v = if ch == 1 {
                (l + r) * 0.5
            } else if c == 0 {
                l
            } else if c == 1 {
                r
            } else {
                0.0
            };
            let off = f * block + c * bps;
            if fmt.float && fmt.bits == 32 {
                buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
            } else if fmt.bits == 16 {
                let s = (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                buf[off..off + 2].copy_from_slice(&s.to_le_bytes());
            } else if fmt.bits == 24 {
                let s = (v.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                let b = s.to_le_bytes();
                buf[off..off + 3].copy_from_slice(&b[..3]);
            } else {
                let s = (v.clamp(-1.0, 1.0) * 2_147_483_647.0).round() as i32;
                buf[off..off + 4].copy_from_slice(&s.to_le_bytes());
            }
        }
    }
}

fn render_loop(shared: Arc<Shared>, dev: RenderDev) {
    unsafe {
        let get_padding: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hr =
            std::mem::transmute(vtable_slot(dev.client, 6));
        let get_buffer: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> Hr =
            std::mem::transmute(vtable_slot(dev.render, 3));
        let release_buffer: unsafe extern "system" fn(*mut c_void, u32, u32) -> Hr =
            std::mem::transmute(vtable_slot(dev.render, 4));
        let mut engine = FxEngine::new(dev.fmt.rate as f32);
        let mut fx_seen = 0u64;
        let mut last_fx_version = shared.fx_version.load(Ordering::SeqCst);
        if let Ok(fx) = shared.fx.lock() {
            engine.set_settings(&fx);
            fx_seen = last_fx_version;
        }
        let _ = &mut last_fx_version;
        let mut tmp = vec![0.0f32; dev.buffer_frames as usize * 2];
        let silence = vec![0.0f32; dev.buffer_frames as usize * 2];
        let mut gen_seen = shared.seek_gen.load(Ordering::SeqCst);
        let mut base_pos = shared.base_pos_ms.load(Ordering::SeqCst);
        let mut played_frames: u64 = 0;
        let mut prebuffered = false;
        let mut drain_since: Option<Instant> = None;
        let mut local_mode: &'static str = "loading";
        shared.set_mode(local_mode);

        loop {
            if shared.stop.load(Ordering::SeqCst) {
                break;
            }
            if shared.has_error.load(Ordering::SeqCst) {
                break;
            }
            let wait = WaitForSingleObject(dev.event, 20);
            let _ = wait;
            let gen = shared.seek_gen.load(Ordering::SeqCst);
            if gen != gen_seen {
                gen_seen = gen;
                base_pos = shared.base_pos_ms.load(Ordering::SeqCst);
                played_frames = 0;
                prebuffered = false;
                drain_since = None;
                engine.reset();
                local_mode = "loading";
                shared.position_ms.store(base_pos, Ordering::SeqCst);
            }
            let fx_ver = shared.fx_version.load(Ordering::SeqCst);
            if fx_ver != fx_seen {
                if let Ok(fx) = shared.fx.lock() {
                    engine.set_settings(&fx);
                }
                fx_seen = fx_ver;
            }
            let mut pad: u32 = 0;
            let hr = get_padding(dev.client, &mut pad);
            if hr < 0 {
                shared.set_error(format!("WASAPI GetCurrentPadding ({})", hex_hr(hr)));
                break;
            }
            let frames = dev.buffer_frames.saturating_sub(pad) as usize;
            if frames == 0 {
                continue;
            }
            let mut ptr_out: *mut u8 = ptr::null_mut();
            let hr = get_buffer(dev.render, frames as u32, &mut ptr_out);
            if hr < 0 || ptr_out.is_null() {
                shared.set_error(format!("WASAPI GetBuffer ({})", hex_hr(hr)));
                break;
            }
            let paused = shared.paused.load(Ordering::SeqCst);
            if paused {
                // На паузе всегда тишина, состояние DSP замирает.
                write_device(ptr_out, frames, &dev.fmt, &silence[..frames * 2]);
                release_buffer(dev.render, frames as u32, 0);
                if local_mode != "paused" {
                    local_mode = "paused";
                    shared.set_mode(local_mode);
                }
                continue;
            }

            if !prebuffered {
                let (avail, eof) = {
                    let r = shared.ring.lock().unwrap_or_else(|e| e.into_inner());
                    (r.data.len() / 2, r.eof)
                };
                if avail >= PREBUFFER_FRAMES || (eof && avail > 0) {
                    prebuffered = true;
                } else if eof && avail == 0 {
                    // Пустой трек/ошибка до старта: завершаемся.
                    write_device(ptr_out, frames, &dev.fmt, &silence[..frames * 2]);
                    release_buffer(dev.render, frames as u32, 0);
                    local_mode = "stopped";
                    shared.set_mode(local_mode);
                    break;
                } else {
                    write_device(ptr_out, frames, &dev.fmt, &silence[..frames * 2]);
                    release_buffer(dev.render, frames as u32, 0);
                    if local_mode != "loading" {
                        local_mode = "loading";
                        shared.set_mode(local_mode);
                    }
                    continue;
                }
            }

            if let Some(since) = drain_since {
                write_device(ptr_out, frames, &dev.fmt, &silence[..frames * 2]);
                release_buffer(dev.render, frames as u32, 0);
                if since.elapsed() >= Duration::from_millis(90) {
                    break;
                }
                continue;
            }

            let (live, eof_now) = {
                let mut r = shared.ring.lock().unwrap_or_else(|e| e.into_inner());
                let avail = r.data.len() / 2;
                let live = avail.min(frames);
                for v in tmp.iter_mut().take(frames * 2) {
                    *v = 0.0;
                }
                for i in 0..live * 2 {
                    tmp[i] = r.data.pop_front().unwrap_or(0.0);
                }
                (live, r.eof)
            };
            if live == 0 && eof_now {
                let len = shared.duration_ms.load(Ordering::SeqCst);
                let pos = if len > 0 {
                    len
                } else {
                    base_pos + played_frames * 1000 / SAMPLE_RATE as u64
                };
                shared.position_ms.store(pos, Ordering::SeqCst);
                local_mode = "stopped";
                shared.set_mode(local_mode);
                drain_since = Some(Instant::now());
                write_device(ptr_out, frames, &dev.fmt, &silence[..frames * 2]);
                release_buffer(dev.render, frames as u32, 0);
                continue;
            }
            let volume = shared.volume.load(Ordering::SeqCst).min(100);
            engine.process(&mut tmp[..frames * 2], volume);
            write_device(ptr_out, frames, &dev.fmt, &tmp);
            release_buffer(dev.render, frames as u32, 0);
            played_frames += live as u64;
            let pos = base_pos + played_frames * 1000 / SAMPLE_RATE as u64;
            let len = shared.duration_ms.load(Ordering::SeqCst);
            let pos = if len > 0 { pos.min(len) } else { pos };
            shared.position_ms.store(pos, Ordering::SeqCst);
            if live > 0 {
                if local_mode != "playing" {
                    local_mode = "playing";
                    shared.set_mode(local_mode);
                }
            } else if !eof_now && local_mode != "loading" {
                local_mode = "loading";
                shared.set_mode(local_mode);
            }
        }
        shared.cv.notify_all();
        drop(dev);
    }
}

fn render_thread(shared: Arc<Shared>, ready: Sender<Result<(), String>>) {
    unsafe {
        let hr = CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED);
        if hr < 0 && hr != RPC_E_CHANGED_MODE {
            let _ = ready.send(Err(format!("WASAPI: COM не инициализирован ({})", hex_hr(hr))));
            return;
        }
        let _com = ComGuard { active: hr >= 0 };
        let dev = match init_render_device() {
            Ok(d) => d,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        if ready.send(Ok(())).is_err() {
            return;
        }
        render_loop(shared, dev);
    }
}

// --- Public player ---------------------------------------------------------

pub struct FxPlayer {
    shared: Arc<Shared>,
    dec_tx: Mutex<Sender<DecCmd>>,
    decode: Mutex<Option<JoinHandle<()>>>,
    render: Mutex<Option<JoinHandle<()>>>,
    stopped: AtomicBool,
}

impl FxPlayer {
    /// url: http(s)://… или file:///… (см. `url_from_path`).
    pub fn new(url: &str, fx: FxSettings, volume: u16) -> Result<FxPlayer, String> {
        let shared = Arc::new(Shared::new(fx, volume));
        let (dec_tx, dec_rx) = mpsc::channel::<DecCmd>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let (ready_rtx, ready_rrx) = mpsc::channel::<Result<(), String>>();
        let url_owned = url.to_string();
        let sh_dec = shared.clone();
        let dec_handle = thread::Builder::new()
            .name("ymrs-fx-decode".into())
            .spawn(move || decode_thread(sh_dec, url_owned, dec_rx, ready_tx))
            .map_err(|e| format!("FX: поток декодера: {e}"))?;
        let init_res = match ready_rx.recv_timeout(Duration::from_secs(15)) {
            Ok(r) => r,
            Err(_) => Err("FX: декодер не ответил вовремя".to_string()),
        };
        if let Err(e) = init_res {
            shared.stop.store(true, Ordering::SeqCst);
            let _ = dec_tx.send(DecCmd::Stop);
            shared.cv.notify_all();
            let _ = dec_handle.join();
            return Err(e);
        }
        let sh_ren = shared.clone();
        let render_handle = match thread::Builder::new()
            .name("ymrs-fx-render".into())
            .spawn(move || render_thread(sh_ren, ready_rtx))
        {
            Ok(h) => h,
            Err(e) => {
                shared.stop.store(true, Ordering::SeqCst);
                let _ = dec_tx.send(DecCmd::Stop);
                shared.cv.notify_all();
                let _ = dec_handle.join();
                return Err(format!("FX: поток рендера: {e}"));
            }
        };
        let r_init = match ready_rrx.recv_timeout(Duration::from_secs(5)) {
            Ok(r) => r,
            Err(_) => Err("FX: рендер не ответил вовремя".to_string()),
        };
        if let Err(e) = r_init {
            shared.stop.store(true, Ordering::SeqCst);
            let _ = dec_tx.send(DecCmd::Stop);
            shared.cv.notify_all();
            let _ = dec_handle.join();
            let _ = render_handle.join();
            return Err(e);
        }
        Ok(FxPlayer {
            shared,
            dec_tx: Mutex::new(dec_tx),
            decode: Mutex::new(Some(dec_handle)),
            render: Mutex::new(Some(render_handle)),
            stopped: AtomicBool::new(false),
        })
    }

    pub fn play(&self) -> Result<(), String> {
        self.shared.paused.store(false, Ordering::SeqCst);
        Ok(())
    }

    pub fn pause(&self) -> Result<(), String> {
        self.shared.paused.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn resume(&self) -> Result<(), String> {
        self.shared.paused.store(false, Ordering::SeqCst);
        Ok(())
    }

    /// Останавливает потоки (идемпотентно).
    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.paused.store(false, Ordering::SeqCst);
        if let Ok(tx) = self.dec_tx.lock() {
            let _ = tx.send(DecCmd::Stop);
        }
        self.shared.cv.notify_all();
        if let Ok(mut h) = self.render.lock() {
            if let Some(handle) = h.take() {
                let _ = handle.join();
            }
        }
        if let Ok(mut h) = self.decode.lock() {
            if let Some(handle) = h.take() {
                let _ = handle.join();
            }
        }
    }

    pub fn set_volume(&self, v: u16) {
        self.shared.volume.store(v.min(100), Ordering::SeqCst);
    }

    pub fn set_fx(&self, fx: FxSettings) {
        if let Ok(mut cur) = self.shared.fx.lock() {
            *cur = fx;
        }
        self.shared.fx_version.fetch_add(1, Ordering::SeqCst);
    }

    pub fn seek_ms(&self, ms: u64) -> Result<(), String> {
        let tx = self.dec_tx.lock().map_err(|_| "FX: канал декодера закрыт".to_string())?;
        self.shared.base_pos_ms.store(ms, Ordering::SeqCst);
        self.shared.position_ms.store(ms, Ordering::SeqCst);
        self.shared.seek_gen.fetch_add(1, Ordering::SeqCst);
        self.shared.clear_ring();
        tx.send(DecCmd::Seek(ms)).map_err(|_| "FX: декодер остановлен".to_string())
    }

    pub fn position_ms(&self) -> u64 {
        self.shared.position_ms.load(Ordering::SeqCst)
    }

    pub fn duration_ms(&self) -> u64 {
        self.shared.duration_ms.load(Ordering::SeqCst)
    }

    pub fn mode(&self) -> String {
        self.shared.mode.lock().map(|m| m.clone()).unwrap_or_else(|_| "error: mode".into())
    }

    pub fn shutdown(self) {
        self.stop();
    }
}

impl Drop for FxPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_from_path_encodes_spaces_and_cyrillic() {
        assert_eq!(
            url_from_path(r"C:\Music\My Track.mp3"),
            "file:///C:/Music/My%20Track.mp3"
        );
        assert_eq!(
            url_from_path(r"D:\Песни\трек №1.mp3"),
            "file:///D:/%D0%9F%D0%B5%D1%81%D0%BD%D0%B8/%D1%82%D1%80%D0%B5%D0%BA%20%E2%84%961.mp3"
        );
        assert_eq!(url_from_path("https://example.com/a.mp3"), "https://example.com/a.mp3");
        assert_eq!(url_from_path("file:///C:/a.mp3"), "file:///C:/a.mp3");
    }

    #[test]
    fn convert_pcm16_stereo_to_f32() {
        let fmt = DecFmt { channels: 2, float: false, bits: 16 };
        let bytes = [0x00, 0x40, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x40]; // L=0.5 R=-0.5, L=0 R=0.5
        let out = convert_pcm(&bytes, fmt);
        assert_eq!(out.len(), 4);
        assert!((out[0] - 0.5).abs() < 1e-4);
        assert!((out[1] + 0.5).abs() < 1e-4);
        assert!(out[2].abs() < 1e-6);
        assert!((out[3] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn convert_float_mono_duplicates_channel() {
        let fmt = DecFmt { channels: 1, float: true, bits: 32 };
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0.25f32.to_le_bytes());
        bytes.extend_from_slice(&(-0.75f32).to_le_bytes());
        let out = convert_pcm(&bytes, fmt);
        assert_eq!(out, vec![0.25, 0.25, -0.75, -0.75]);
    }

    #[test]
    fn write_device_float_and_pcm16() {
        let fmt = OutFmt { channels: 2, rate: 48000, float: true, bits: 32 };
        let samples = [0.5f32, -0.5, 0.0, 1.0];
        let mut buf = vec![0u8; 16];
        write_device(buf.as_mut_ptr(), 2, &fmt, &samples);
        let v: Vec<f32> = (0..4)
            .map(|i| f32::from_le_bytes(buf[i * 4..i * 4 + 4].try_into().unwrap()))
            .collect();
        assert_eq!(v, samples);

        let fmt16 = OutFmt { channels: 2, rate: 48000, float: false, bits: 16 };
        let mut buf16 = vec![0u8; 8];
        write_device(buf16.as_mut_ptr(), 2, &fmt16, &samples);
        let l0 = i16::from_le_bytes([buf16[0], buf16[1]]);
        assert!((l0 as i32 - 16384).abs() <= 1);
    }

    #[test]
    fn parse_wave_format_float_and_extensible() {
        let mut wf = Vec::new();
        wf.extend_from_slice(&3u16.to_le_bytes());
        wf.extend_from_slice(&2u16.to_le_bytes());
        wf.extend_from_slice(&48000u32.to_le_bytes());
        wf.extend_from_slice(&(48000u32 * 8).to_le_bytes());
        wf.extend_from_slice(&8u16.to_le_bytes());
        wf.extend_from_slice(&32u16.to_le_bytes());
        wf.extend_from_slice(&0u16.to_le_bytes());
        let (float, ch, rate, bits, block) = parse_wave_format_ptr(wf.as_ptr()).unwrap();
        assert!(float && ch == 2 && rate == 48000 && bits == 32 && block == 8);

        // WAVEFORMATEXTENSIBLE с PCM16.
        let mut ext = Vec::new();
        ext.extend_from_slice(&0xFFFEu16.to_le_bytes());
        ext.extend_from_slice(&2u16.to_le_bytes());
        ext.extend_from_slice(&44100u32.to_le_bytes());
        ext.extend_from_slice(&(44100u32 * 4).to_le_bytes());
        ext.extend_from_slice(&4u16.to_le_bytes());
        ext.extend_from_slice(&16u16.to_le_bytes());
        ext.extend_from_slice(&22u16.to_le_bytes());
        ext.extend_from_slice(&16u16.to_le_bytes());
        ext.extend_from_slice(&3u32.to_le_bytes());
        let mut sub = MFAUDIO_PCM;
        sub.data1 = 1;
        let sub_bytes = unsafe { std::slice::from_raw_parts(&sub as *const Guid as *const u8, 16) };
        ext.extend_from_slice(sub_bytes);
        let (float, ch, rate, bits, block) = parse_wave_format_ptr(ext.as_ptr()).unwrap();
        assert!(!float && ch == 2 && rate == 44100 && bits == 16 && block == 4);
    }
}
