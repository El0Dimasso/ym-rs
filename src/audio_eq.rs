//! Real-time audio visualizer: captures only the sound rendered by this process
//! through WASAPI process loopback (`VAD\Process_Loopback`), no extra crates,
//! and turns it into three smoothed frequency bands (bass / mids / highs).
//!
//! The UI reads the bands atomically every frame; when process loopback is
//! unavailable `bands()` returns `None` and the painter falls back to a
//! synthetic wave.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::Once;
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

// {1CB9AD4C-DBFA-4c32-B178-C2F568A703B2}
const IID_IAUDIO_CLIENT: Guid = Guid {
    data1: 0x1CB9_AD4C,
    data2: 0xDBFA,
    data3: 0x4C32,
    data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
};
// {C8ADBD64-E71E-48a0-A4DE-185C395CD317}
const IID_IAUDIO_CAPTURE_CLIENT: Guid = Guid {
    data1: 0xC8AD_BD64,
    data2: 0xE71E,
    data3: 0x48A0,
    data4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
};
// {41D949AB-9862-444A-80F6-C261334DA5EB} IActivateAudioInterfaceCompletionHandler
const IID_ACTIVATE_HANDLER: Guid = Guid {
    data1: 0x41D9_49AB,
    data2: 0x9862,
    data3: 0x444A,
    data4: [0x80, 0xF6, 0xC2, 0x61, 0x33, 0x4D, 0xA5, 0xEB],
};
// {00000000-0000-0000-C000-000000000046} IUnknown
const IID_IUNKNOWN: Guid = Guid {
    data1: 0,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};
// {94EA2B94-E9CC-49E0-C0FF-EE64CA8F5B90} IAgileObject
const IID_IAGILE_OBJECT: Guid = Guid {
    data1: 0x94EA_2B94,
    data2: 0xE9CC,
    data3: 0x49E0,
    data4: [0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90],
};
// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {00000003-0000-0010-8000-00aa00389b71}
#[cfg(test)]
const SUBTYPE_IEEE_FLOAT: Guid = Guid {
    data1: 3,
    data2: 0,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

const COINIT_MULTITHREADED: u32 = 0;
const S_OK: i32 = 0;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const AUDCLNT_SHAREMODE_SHARED: i32 = 0;
const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
const AUDCLNT_STREAMFLAGS_EVENTCALLBACK: u32 = 0x0004_0000;
const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;
const VT_BLOB: u16 = 65;
const AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK: u32 = 1;
const PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE: u32 = 0;

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
}

// kernel32: линкуется по умолчанию, отдельный #[link] не нужен.
extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
    fn CreateEventW(attrs: *mut c_void, manual_reset: i32, initial_state: i32, name: *const u16) -> *mut c_void;
    fn SetEvent(event: *mut c_void) -> i32;
    fn ResetEvent(event: *mut c_void) -> i32;
    fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Number of log-spaced bands in the detailed spectrum used by the line-wave
/// visualizer (the three-bar equalizer keeps using `bands()`).
pub const SPECTRUM_BANDS: usize = 24;

/// Задержка визуализатора (мс): компенсирует задержку вывода звука
/// (буфер WASAPI + беспроводная гарнитура). Ползунок в настройках.
pub const DELAY_MIN_MS: u16 = 0;
pub const DELAY_MAX_MS: u16 = 300;
pub const DELAY_STEP_MS: u16 = 10;
pub const DELAY_DEFAULT_MS: u16 = 100;
/// Сколько миллисекунд истории спектра хранить в линии задержки.
const DELAY_KEEP_MS: u64 = 1500;

/// Авто-нормировка уровня (AGC): целевой RMS сигнала, дБ от полной шкалы.
/// Громкая музыка обычно имеет RMS ≈ -14…-18 дБFS — при ней усиление 0 дБ.
pub const AGC_TARGET_DB: f32 = -18.0;
/// Максимальное усиление тихого сигнала, дБ (дальше шум только раздуваем).
pub const AGC_MAX_GAIN_DB: f32 = 36.0;
/// Быстрая атака: сигнал стал громче — сразу опускаем усиление, мс.
pub const AGC_ATTACK_MS: f32 = 40.0;
/// Медленное восстановление: сигнал стал тише — плавно поднимаем усиление, мс.
pub const AGC_RELEASE_MS: f32 = 2000.0;
/// Порог тишины, дБFS: ниже — усиление 0 (шумовой пол не усиливаем).
pub const AGC_GATE_DB: f32 = -70.0;

static BANDS: [AtomicU32; 3] = [
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
];
static SPECTRUM: [AtomicU32; SPECTRUM_BANDS] = [const { AtomicU32::new(0) }; SPECTRUM_BANDS];
static LAST_UPDATE_MS: AtomicU64 = AtomicU64::new(0);
static DELAY_MS: AtomicU32 = AtomicU32::new(DELAY_DEFAULT_MS as u32);
static LIVE: AtomicBool = AtomicBool::new(false);
/// true — анализ спектра не нужен (окно скрыто и мини-плеер не открыт).
static BACKGROUND: AtomicBool = AtomicBool::new(false);
static START: Once = Once::new();

/// Включает/выключает фоновый режим анализатора: в фоне поток ymrs-eq не
/// захватывает звук и не крутит FFT, просыпаясь лишь на короткую проверку.
pub fn set_background(on: bool) {
    BACKGROUND.store(on, Ordering::Relaxed);
    if on {
        LIVE.store(false, Ordering::Relaxed);
    }
}

pub fn background() -> bool {
    BACKGROUND.load(Ordering::Relaxed)
}

/// Текущая задержка визуализатора, мс (0..=DELAY_MAX_MS).
pub fn delay_ms() -> u32 {
    DELAY_MS.load(Ordering::Relaxed)
}

/// Устанавливает задержку визуализатора; значение зажимается в 0..=DELAY_MAX_MS.
pub fn set_delay_ms(ms: u32) {
    DELAY_MS.store(ms.min(DELAY_MAX_MS as u32), Ordering::Relaxed);
}

/// Кольцевая линия задержки спектра: хранит снимки (метка времени, полосы, спектр)
/// и отдаёт тот, что был актуален `delay_ms` назад.
struct SpectrumDelay {
    queue: VecDeque<(u64, [f32; 3], [f32; SPECTRUM_BANDS])>,
}

impl SpectrumDelay {
    fn new() -> Self {
        Self { queue: VecDeque::new() }
    }

    /// Кладёт свежий снимок (ts_ms — монотонное время `now_ms()`);
    /// удаляет записи старше DELAY_KEEP_MS относительно нового снимка.
    fn push(&mut self, ts_ms: u64, bands: [f32; 3], spec: [f32; SPECTRUM_BANDS]) {
        self.queue.push_back((ts_ms, bands, spec));
        while let Some(&(t, _, _)) = self.queue.front() {
            if ts_ms.saturating_sub(t) > DELAY_KEEP_MS {
                self.queue.pop_front();
            } else {
                break;
            }
        }
    }

    /// Самый свежий снимок, который не моложе `delay_ms`: ts <= now_ms - delay_ms.
    /// При delay_ms == 0 — последний снимок. None, пока подходящего снимка нет
    /// (в первые delay_ms после старта захвата).
    fn pick(&self, now_ms: u64, delay_ms: u32) -> Option<([f32; 3], [f32; SPECTRUM_BANDS])> {
        if delay_ms == 0 {
            return self.queue.back().map(|e| (e.1, e.2));
        }
        let cutoff = now_ms.saturating_sub(delay_ms as u64);
        self.queue.iter().rev().find(|e| e.0 <= cutoff).map(|e| (e.1, e.2))
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.queue.len()
    }
}

/// Авто-нормировка громкости для визуализатора: компенсирует тихую
/// громкость приложения в микшере (EarTrumpet и т.п.).
struct AutoGain {
    /// Текущая оценка уровня сигнала (RMS), дБFS.
    env_db: f32,
}

impl AutoGain {
    fn new() -> Self {
        Self { env_db: AGC_TARGET_DB }
    }

    /// `rms_db` — RMS кадра в дБFS, `dt_ms` — шаг времени в мс.
    /// Возвращает линейное усиление (1.0 = без изменений).
    fn update(&mut self, rms_db: f32, dt_ms: f32) -> f32 {
        if rms_db <= AGC_GATE_DB {
            // Тишина: не копим оценку и ничего не усиливаем.
            return 0.0;
        }
        let dt = dt_ms.max(0.1);
        let tau = if rms_db > self.env_db { AGC_ATTACK_MS } else { AGC_RELEASE_MS };
        let k = 1.0 - (-dt / tau).exp();
        self.env_db += (rms_db - self.env_db) * k;
        let gain_db = (AGC_TARGET_DB - self.env_db).clamp(0.0, AGC_MAX_GAIN_DB);
        10f32.powf(gain_db / 20.0)
    }
}

/// Monotonic milliseconds since the first use of the module.
pub fn now_ms() -> u64 {
    use std::sync::OnceLock;
    static BASE: OnceLock<Instant> = OnceLock::new();
    BASE.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Smoothed frequency bands in 0..1 when real loopback data is fresh.
pub fn bands(now: u64) -> Option<[f32; 3]> {
    if !LIVE.load(Ordering::Relaxed) {
        return None;
    }
    let last = LAST_UPDATE_MS.load(Ordering::Relaxed);
    if now.saturating_sub(last) > 500 {
        return None;
    }
    Some([
        f32::from_bits(BANDS[0].load(Ordering::Relaxed)),
        f32::from_bits(BANDS[1].load(Ordering::Relaxed)),
        f32::from_bits(BANDS[2].load(Ordering::Relaxed)),
    ])
}

/// Smoothed log-spaced spectrum (bass → highs) in 0..1 when loopback data is
/// fresh; `None` lets the painter fall back to a synthetic wave.
pub fn spectrum(now: u64) -> Option<[f32; SPECTRUM_BANDS]> {
    if !LIVE.load(Ordering::Relaxed) {
        return None;
    }
    let last = LAST_UPDATE_MS.load(Ordering::Relaxed);
    if now.saturating_sub(last) > 500 {
        return None;
    }
    let mut out = [0.0f32; SPECTRUM_BANDS];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = f32::from_bits(SPECTRUM[i].load(Ordering::Relaxed));
    }
    Some(out)
}

/// Highest recent band value (for diagnostics in `--dump-state`).
pub fn peak() -> f32 {
    let spec = match spectrum(now_ms()) {
        Some(s) => s,
        None => return 0.0,
    };
    spec.iter().cloned().fold(0.0f32, f32::max)
}

/// Starts the loopback capture thread once.
pub fn start() {
    START.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("ymrs-eq".into())
            .spawn(|| loop {
                if background() {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                let ok = unsafe { capture_session() };
                let _ = ok;
                unsafe { CoUninitialize() };
                LIVE.store(false, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(250));
            });
    });
}

unsafe fn vtable_slot(obj: *mut c_void, idx: usize) -> *const c_void {
    let vt = *(obj as *const *const *const c_void);
    *vt.add(idx) as *const c_void
}

unsafe fn release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(vtable_slot(obj, 2));
    f(obj);
}

#[repr(C)]
struct PropVariant {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    cb_size: u32,
    _pad: u32,
    blob: *const u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessLoopbackParams {
    target_process_id: u32,
    process_loopback_mode: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ActivationParams {
    activation_type: u32,
    params: ProcessLoopbackParams,
}

#[repr(C)]
struct ActivateHandler {
    vtbl: *const ActivateHandlerVtbl,
    refs: AtomicU32,
    done: AtomicIsize,         // HANDLE события, которое ждёт поток захвата
    result_hr: AtomicI32,      // HRESULT активации из GetActivateResult
    client: AtomicPtr<c_void>, // IAudioClient*
}

#[repr(C)]
struct ActivateHandlerVtbl {
    query_interface: unsafe extern "system" fn(*mut ActivateHandler, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut ActivateHandler) -> u32,
    release: unsafe extern "system" fn(*mut ActivateHandler) -> u32,
    on_activate_completed: unsafe extern "system" fn(*mut ActivateHandler, *mut c_void) -> i32,
}

unsafe extern "system" fn handler_qi(this: *mut ActivateHandler, riid: *const Guid, ppv: *mut *mut c_void) -> i32 {
    let g = *riid;
    if g == IID_IUNKNOWN || g == IID_ACTIVATE_HANDLER || g == IID_IAGILE_OBJECT {
        // Windows calls Release after a successful QI(IAgileObject) too, so
        // every successful QI must take a reference to stay balanced.
        (*this).refs.fetch_add(1, Ordering::SeqCst);
        *ppv = this as *mut c_void;
        S_OK
    } else {
        *ppv = std::ptr::null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn handler_add_ref(this: *mut ActivateHandler) -> u32 {
    (*this).refs.fetch_add(1, Ordering::SeqCst) + 1
}

unsafe extern "system" fn handler_release(this: *mut ActivateHandler) -> u32 {
    let left = (*this).refs.fetch_sub(1, Ordering::SeqCst) - 1;
    if left == 0 {
        drop(Box::from_raw(this));
    }
    left
}

unsafe extern "system" fn handler_on_activate_completed(this: *mut ActivateHandler, op: *mut c_void) -> i32 {
    let mut hr: i32 = E_POINTER;
    let mut client: *mut c_void = std::ptr::null_mut();
    if !op.is_null() {
        // IActivateAudioInterfaceAsyncOperation, слот 3: GetActivateResult(HRESULT*, IUnknown**).
        let get_result: unsafe extern "system" fn(*mut c_void, *mut i32, *mut *mut c_void) -> i32 =
            std::mem::transmute(vtable_slot(op, 3));
        let hr_call = get_result(op, &mut hr, &mut client);
        if hr_call < 0 {
            hr = hr_call;
        }
        if hr >= 0 && client.is_null() {
            hr = E_POINTER;
        }
    }
    if hr < 0 && !client.is_null() {
        release(client);
        client = std::ptr::null_mut();
    }
    (*this).result_hr.store(hr, Ordering::SeqCst);
    (*this).client.store(client, Ordering::SeqCst);
    let ev = (*this).done.load(Ordering::SeqCst) as *mut c_void;
    if !ev.is_null() {
        SetEvent(ev);
    }
    S_OK
}

static ACTIVATE_HANDLER_VTBL: ActivateHandlerVtbl = ActivateHandlerVtbl {
    query_interface: handler_qi,
    add_ref: handler_add_ref,
    release: handler_release,
    on_activate_completed: handler_on_activate_completed,
};

unsafe fn handler_release_ref(h: *mut ActivateHandler) {
    if !h.is_null() {
        ((*(*h).vtbl).release)(h);
    }
}

/// Активирует IAudioClient для виртуального устройства `VAD\Process_Loopback`,
/// ограниченного деревом процессов текущего процесса (только звук самой Яндекс-Музыки).
unsafe fn activate_process_loopback(event: *mut c_void) -> Result<*mut c_void, String> {
    let mm = LoadLibraryW(wide("mmdevapi.dll").as_ptr());
    if mm.is_null() {
        return Err("mmdevapi.dll not loaded".into());
    }
    let addr = GetProcAddress(mm, b"ActivateAudioInterfaceAsync\0".as_ptr());
    if addr.is_null() {
        return Err("ActivateAudioInterfaceAsync not exported".into());
    }
    let activate: unsafe extern "system" fn(
        *const u16,
        *const Guid,
        *mut PropVariant,
        *mut c_void,
        *mut *mut c_void,
    ) -> i32 = std::mem::transmute(addr);

    let handler = Box::into_raw(Box::new(ActivateHandler {
        vtbl: &ACTIVATE_HANDLER_VTBL,
        refs: AtomicU32::new(1),
        done: AtomicIsize::new(event as isize),
        result_hr: AtomicI32::new(-1),
        client: AtomicPtr::new(std::ptr::null_mut()),
    }));
    let params = ActivationParams {
        activation_type: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        params: ProcessLoopbackParams {
            target_process_id: GetCurrentProcessId(),
            process_loopback_mode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
        },
    };
    let mut pv = PropVariant {
        vt: VT_BLOB,
        r1: 0,
        r2: 0,
        r3: 0,
        cb_size: std::mem::size_of::<ActivationParams>() as u32,
        _pad: 0,
        blob: &params as *const ActivationParams as *const u8,
    };
    let device = wide("VAD\\Process_Loopback");
    let mut op: *mut c_void = std::ptr::null_mut();
    let hr = activate(device.as_ptr(), &IID_IAUDIO_CLIENT, &mut pv, handler as *mut c_void, &mut op);
    if hr < 0 || op.is_null() {
        if !op.is_null() {
            release(op);
        }
        handler_release_ref(handler);
        return Err(format!("ActivateAudioInterfaceAsync hr={hr:#x}"));
    }
    let wait = WaitForSingleObject(event, 5000);
    if wait != 0 {
        // Не освобождаем handler и событие: Windows может завершить активацию позже.
        release(op);
        return Err(format!("process loopback activation timed out ({wait})"));
    }
    let result_hr = (*handler).result_hr.load(Ordering::SeqCst);
    let client = (*handler).client.load(Ordering::SeqCst);
    release(op); // Windows отпускает свою ссылку на handler вместе с операцией
    handler_release_ref(handler); // наша ссылка
    if result_hr < 0 || client.is_null() {
        if !client.is_null() {
            release(client);
        }
        return Err(format!("process loopback GetActivateResult hr={result_hr:#x}"));
    }
    Ok(client)
}

/// Перебирает форматы/флаги для process-loopback клиента. На этом ПК первая же
/// комбинация (PCM 16 бит / 48 кГц / стерео, LOOPBACK|EVENTCALLBACK|AUTOCONVERTPCM|
/// SRC_DEFAULT_QUALITY, буфер 200 мс) проходит с HRESULT = 0.
unsafe fn initialize_process_loopback(client: *mut c_void, event: *mut c_void) -> Result<SampleFormat, String> {
    const LOOP: u32 = AUDCLNT_STREAMFLAGS_LOOPBACK;
    const EV: u32 = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
    const AC: u32 = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
    const SQ: u32 = AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    // (format_tag, bits, rate, flags, buffer_hns)
    let candidates: [(u16, u16, u32, u32, i64); 5] = [
        (1, 16, 48_000, LOOP | EV | AC | SQ, 2_000_000),
        (1, 16, 48_000, LOOP | EV | AC, 2_000_000),
        (1, 16, 48_000, LOOP | AC, 2_000_000),
        (1, 16, 44_100, LOOP | EV | AC, 0),
        (3, 32, 48_000, LOOP | AC, 2_000_000),
    ];
    let init: unsafe extern "system" fn(*mut c_void, i32, u32, i64, i64, *const c_void, *const Guid) -> i32 =
        std::mem::transmute(vtable_slot(client, 3));
    let set_event: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32 =
        std::mem::transmute(vtable_slot(client, 13));
    let mut last_hr = -1i32;
    for &(tag, bits, rate, flags, buffer_hns) in candidates.iter() {
        let wave = WaveFormat {
            format_tag: tag, // 1 = PCM, 3 = IEEE_FLOAT
            channels: 2,
            samples_per_sec: rate,
            avg_bytes_per_sec: rate * 2 * (bits as u32 / 8),
            block_align: 2 * (bits / 8),
            bits_per_sample: bits,
            cb_size: 0,
        };
        let hr = init(
            client,
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            buffer_hns,
            0,
            &wave as *const WaveFormat as *const c_void,
            std::ptr::null(),
        );
        last_hr = hr;
        if hr < 0 {
            continue;
        }
        if flags & EV != 0 {
            let hr_ev = set_event(client, event);
            if hr_ev < 0 {
                last_hr = hr_ev;
                continue;
            }
        }
        return Ok(SampleFormat {
            channels: 2,
            rate,
            float: tag == 3,
        });
    }
    Err(format!("process loopback Initialize failed hr={last_hr:#x}"))
}

#[repr(C, packed(2))]
struct WaveFormat {
    format_tag: u16,
    channels: u16,
    samples_per_sec: u32,
    avg_bytes_per_sec: u32,
    block_align: u16,
    bits_per_sample: u16,
    cb_size: u16,
}

#[derive(Clone, Copy)]
struct SampleFormat {
    channels: usize,
    rate: u32,
    float: bool,
}

#[cfg(test)]
fn read_format(ptr: *const u8) -> Result<SampleFormat, String> {
    unsafe {
        let wf = &*(ptr as *const WaveFormat);
        let mut float = wf.format_tag == 3; // WAVE_FORMAT_IEEE_FLOAT
        if wf.format_tag == 0xFFFE && wf.cb_size >= 22 {
            // WAVEFORMATEXTENSIBLE: SubFormat GUID starts at offset 24.
            let sub = *(ptr.add(24) as *const Guid);
            float = sub.data1 == SUBTYPE_IEEE_FLOAT.data1;
        }
        let supported = (float && wf.bits_per_sample == 32) || (!float && wf.bits_per_sample == 16);
        if !supported || wf.channels == 0 || wf.samples_per_sec == 0 {
            return Err(format!(
                "unsupported mix format: tag={:#x} bits={} ch={}",
                wf.format_tag, wf.bits_per_sample, wf.channels
            ));
        }
        Ok(SampleFormat {
            channels: wf.channels as usize,
            rate: wf.samples_per_sec,
            float,
        })
    }
}

/// One capture session: returns when the stream is lost or has been silent for
/// a long time (then the outer loop reopens it). Captures only this process's
/// audio through WASAPI process loopback; falls back to nothing (no system loopback).
unsafe fn capture_session() -> Result<(), String> {
    CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED);
    let event = CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null());
    if event.is_null() {
        return Err("CreateEventW failed".into());
    }
    let client = match activate_process_loopback(event) {
        Ok(c) => c,
        Err(e) => {
            CloseHandle(event);
            return Err(e);
        }
    };
    let fmt = match initialize_process_loopback(client, event) {
        Ok(f) => f,
        Err(e) => {
            release(client);
            CloseHandle(event);
            return Err(e);
        }
    };
    let mut capture: *mut c_void = std::ptr::null_mut();
    let get_service: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_slot(client, 14));
    let hr = get_service(client, &IID_IAUDIO_CAPTURE_CLIENT, &mut capture);
    if hr < 0 || capture.is_null() {
        release(client);
        CloseHandle(event);
        return Err("GetService capture failed".into());
    }
    let start: unsafe extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(vtable_slot(client, 10));
    let stop: unsafe extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(vtable_slot(client, 11));
    let get_next: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
        std::mem::transmute(vtable_slot(capture, 5));
    let get_buffer: unsafe extern "system" fn(
        *mut c_void,
        *mut *mut u8,
        *mut u32,
        *mut u32,
        *mut u64,
        *mut u64,
    ) -> i32 = std::mem::transmute(vtable_slot(capture, 3));
    let release_buffer: unsafe extern "system" fn(*mut c_void, u32) -> i32 =
        std::mem::transmute(vtable_slot(capture, 4));
    let hr = start(client);
    if hr < 0 {
        release(capture);
        release(client);
        CloseHandle(event);
        return Err(format!("process loopback Start failed hr={hr:#x}"));
    }

    let channels = fmt.channels.min(8);
    let mut ring: Vec<Vec<f32>> = vec![vec![0.0; N_LONG]; channels];
    let mut ring_pos: usize = 0;
    let mut ring_len: usize = 0;
    let mut chan_bufs: Vec<Vec<f32>> = vec![vec![0.0; N_LONG]; channels];
    let mut smoothed = [0.0f32; 3];
    let mut smoothed_spec = [0.0f32; SPECTRUM_BANDS];
    let mut delay_line = SpectrumDelay::new();
    let mut agc = AutoGain::new();
    let mut last_calc = Instant::now()
        .checked_sub(ANALYSIS_PERIOD)
        .unwrap_or_else(Instant::now);
    let mut last_packet = Instant::now();
    let mut next_calc = Instant::now();
    let mut lost = false;
    ResetEvent(event);
    loop {
        if background() {
            break;
        }
        if last_packet.elapsed() > Duration::from_secs(300) {
            // Five minutes without packets (nobody renders audio): reopen the
            // session in case the default endpoint changed.
            break;
        }
        let mut got_any = false;
        for _ in 0..64 {
            let mut frames: u32 = 0;
            let hr = get_next(capture, &mut frames);
            if hr < 0 {
                lost = true;
                break;
            }
            if frames == 0 {
                break;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut nframes: u32 = 0;
            let mut flags: u32 = 0;
            let mut devpos: u64 = 0;
            let mut qpc: u64 = 0;
            let hr = get_buffer(capture, &mut data, &mut nframes, &mut flags, &mut devpos, &mut qpc);
            if hr < 0 {
                lost = true;
                break;
            }
            got_any = true;
            last_packet = Instant::now();
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT != 0 || data.is_null();
            let n = nframes as usize;
            if silent {
                for _ in 0..n {
                    push_frame(&mut ring, &mut ring_pos, &mut ring_len, 0.0);
                }
            } else {
                for i in 0..n {
                    push_frame_from_data(&mut ring, &mut ring_pos, &mut ring_len, data, i, &fmt);
                }
            }
            release_buffer(capture, nframes);
        }
        if lost || background() {
            break;
        }
        // Drain emptied the capture queue; clear the manual-reset event before
        // sleeping so the next packet wakes us immediately.
        ResetEvent(event);
        let now = Instant::now();
        let active = smoothed.iter().any(|&v| v > 0.0005)
            || smoothed_spec.iter().any(|&v| v > 0.0005);
        let due = now >= next_calc;
        if !background() && ((got_any && due) || (due && active)) {
            let dt = now.duration_since(last_calc).as_secs_f32().clamp(0.001, 0.2);
            last_calc = now;
            next_calc = now + ANALYSIS_PERIOD;
            let (targets, spec_targets) = if got_any {
                for ch in 0..channels {
                    let ring_ch = &ring[ch];
                    let dst = &mut chan_bufs[ch];
                    if ring_len >= N_LONG {
                        let split = ring_pos;
                        dst[..N_LONG - split].copy_from_slice(&ring_ch[split..]);
                        dst[N_LONG - split..].copy_from_slice(&ring_ch[..split]);
                    } else {
                        dst.fill(0.0);
                        let start = N_LONG - ring_len;
                        dst[start..].copy_from_slice(&ring_ch[..ring_len]);
                    }
                }
                let mut refs: [&[f32]; 8] = [&[]; 8];
                for ch in 0..channels {
                    refs[ch] = chan_bufs[ch].as_slice();
                }
                let refs = &refs[..channels];
                let rms_db = 20.0 * frames_rms(refs).max(1e-9).log10();
                let gain = agc.update(rms_db, dt * 1000.0);
                analyze_channels(refs, fmt.rate, gain)
            } else {
                ([0.0; 3], [0.0; SPECTRUM_BANDS])
            };
            for b in 0..3 {
                // Fast attack, quick release so the bars jump with transients.
                let tau = if targets[b] > smoothed[b] { 0.012 } else { 0.085 };
                let k = 1.0 - (-dt / tau).exp();
                smoothed[b] = (smoothed[b] + (targets[b] - smoothed[b]) * k).clamp(0.0, 1.0);
            }
            for b in 0..SPECTRUM_BANDS {
                // Sharp attack (~4 ms) and quick release (~40 ms): the line
                // wave snaps to each kick/snare/hat instead of gliding slowly.
                let tau = if spec_targets[b] > smoothed_spec[b] { 0.004 } else { 0.040 };
                let k = 1.0 - (-dt / tau).exp();
                smoothed_spec[b] =
                    (smoothed_spec[b] + (spec_targets[b] - smoothed_spec[b]) * k).clamp(0.0, 1.0);
            }
            let now = now_ms();
            delay_line.push(now, smoothed, smoothed_spec);
            if let Some((b, s)) = delay_line.pick(now, delay_ms()) {
                for i in 0..3 {
                    BANDS[i].store(b[i].to_bits(), Ordering::Relaxed);
                }
                for i in 0..SPECTRUM_BANDS {
                    SPECTRUM[i].store(s[i].to_bits(), Ordering::Relaxed);
                }
                LAST_UPDATE_MS.store(now, Ordering::Relaxed);
                LIVE.store(true, Ordering::Relaxed);
            }
        } else {
            let wait = if got_any || active {
                next_calc
                    .saturating_duration_since(now)
                    .min(Duration::from_millis(50))
            } else {
                Duration::from_millis(200)
            };
            let ms = (wait.as_millis() as u32).max(1);
            let wr = WaitForSingleObject(event, ms);
            if wr == 0 {
                ResetEvent(event);
            }
        }
    }
    stop(client);
    release(capture);
    release(client);
    CloseHandle(event);
    Ok(())
}

/// In-place radix-2 Cooley–Tukey FFT (length must be a power of two).
fn fft_in_place(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    if n < 2 || !n.is_power_of_two() || im.len() != n {
        return;
    }
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (wsin, wcos) = ang.sin_cos();
        let half = len / 2;
        let mut start = 0usize;
        while start < n {
            let (mut wr, mut wi) = (1.0f32, 0.0f32);
            for k in 0..half {
                let (ur, ui) = (re[start + k], im[start + k]);
                let (xr, xi) = (re[start + k + half], im[start + k + half]);
                let vr = xr * wr - xi * wi;
                let vi = xr * wi + xi * wr;
                re[start + k] = ur + vr;
                im[start + k] = ui + vi;
                re[start + k + half] = ur - vr;
                im[start + k + half] = ui - vi;
                let nwr = wr * wcos - wi * wsin;
                wi = wr * wsin + wi * wcos;
                wr = nwr;
            }
            start += len;
        }
        len <<= 1;
    }
}

const ANALYSIS_PERIOD: Duration = Duration::from_millis(16);
const N_LONG: usize = 4096; // ~85 ms at 48 kHz — good bass resolution
const N_SHORT: usize = 2048; // newest half of the long window — crisp highs
const F_LO: f32 = 20.0;
const F_HI_CAP: f32 = 24_000.0;
const SPLIT_HZ: f32 = 260.0;
const TILT_DB_PER_OCT: f32 = 2.0;
const TILT_REF_HZ: f32 = 250.0;
const SPEC_FLOOR_DB: f32 = -58.0;
const SPEC_RANGE_DB: f32 = 46.0;
const GROUP_GAIN_DB: [f32; 3] = [0.0, 2.0, 4.0];
const GROUP_FLOOR_DB: f32 = -54.0;
const GROUP_RANGE_DB: f32 = 44.0;

fn hann_window(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::PI * 2.0 * i as f32 / (n as f32 - 1.0)).cos())
        .collect()
}

fn analysis_windows() -> &'static (Vec<f32>, Vec<f32>) {
    static WINDOWS: std::sync::OnceLock<(Vec<f32>, Vec<f32>)> = std::sync::OnceLock::new();
    WINDOWS.get_or_init(|| (hann_window(N_LONG), hann_window(N_SHORT)))
}

unsafe fn read_channel(data: *const u8, frame: usize, ch: usize, fmt: &SampleFormat) -> f32 {
    let idx = frame * fmt.channels + ch;
    if fmt.float {
        *(data as *const f32).add(idx)
    } else {
        *(data as *const i16).add(idx) as f32 / 32768.0
    }
}

fn push_frame(ring: &mut [Vec<f32>], pos: &mut usize, len: &mut usize, s: f32) {
    let cap = ring[0].len();
    for channel in ring.iter_mut() {
        channel[*pos] = s;
    }
    *pos += 1;
    if *pos >= cap {
        *pos = 0;
    }
    if *len < cap {
        *len += 1;
    }
}

unsafe fn push_frame_from_data(
    ring: &mut [Vec<f32>],
    pos: &mut usize,
    len: &mut usize,
    data: *const u8,
    frame: usize,
    fmt: &SampleFormat,
) {
    let cap = ring[0].len();
    for (ch, channel) in ring.iter_mut().enumerate() {
        channel[*pos] = read_channel(data, frame, ch, fmt);
    }
    *pos += 1;
    if *pos >= cap {
        *pos = 0;
    }
    if *len < cap {
        *len += 1;
    }
}

/// Reusable buffers for the FFT analysis: after warm-up nalyze_channels
/// performs zero heap allocations.
struct AnalyzeScratch {
    re: Vec<f32>,
    im: Vec<f32>,
    power_long: Vec<f32>,
    power_short: Vec<f32>,
}

impl AnalyzeScratch {
    fn new() -> Self {
        Self {
            re: vec![0.0; N_LONG / 2],
            im: vec![0.0; N_LONG / 2],
            power_long: vec![0.0; N_LONG / 2 + 1],
            power_short: vec![0.0; N_SHORT / 2 + 1],
        }
    }
}

thread_local! {
    static SCRATCH: RefCell<AnalyzeScratch> = RefCell::new(AnalyzeScratch::new());
}

/// Sums per-channel FFT power spectra (no mono downmix, so anti-phase stereo
/// keeps its energy) and returns (norm, sw2) for the windowed amplitude.
/// Uses a real-input FFT (half-length complex transform) and reusable scratch
/// buffers: no allocations in the steady state.
fn accumulate_power(
    channels: &[&[f32]],
    n: usize,
    hann: &[f32],
    power: &mut [f32],
    re: &mut [f32],
    im: &mut [f32],
) -> (f32, f32) {
    power.fill(0.0);
    let m = n / 2;
    let re = &mut re[..m];
    let im = &mut im[..m];
    for ch in channels {
        let len = ch.len();
        let pad = n.saturating_sub(len);
        for k in 0..m {
            let i0 = 2 * k;
            let i1 = i0 + 1;
            let s0 = if i0 >= pad {
                let idx = i0 - pad;
                if len >= n { ch[len - n + idx] } else { ch[idx] }
            } else {
                0.0
            };
            let s1 = if i1 >= pad {
                let idx = i1 - pad;
                if len >= n { ch[len - n + idx] } else { ch[idx] }
            } else {
                0.0
            };
            re[k] = s0 * hann[i0];
            im[k] = s1 * hann[i1];
        }
        fft_in_place(&mut *re, &mut *im);
        let (z0r, z0i) = (re[0], im[0]);
        let dc = z0r + z0i;
        let nyq = z0r - z0i;
        power[0] += dc * dc;
        power[m] += nyq * nyq;
        for k in 1..m {
            let j = m - k;
            let (zr, zi) = (re[k], im[k]);
            let (jr, ji) = (re[j], im[j]);
            // Even part: (Z[k] + conj(Z[m-k])) / 2.
            let er = 0.5 * (zr + jr);
            let ei = 0.5 * (zi - ji);
            // Odd part: (Z[k] - conj(Z[m-k])) / (2i).
            let dr = 0.5 * (zr - jr);
            let di = 0.5 * (zi + ji);
            let or = di;
            let oi = -dr;
            let ang = -2.0 * std::f32::consts::PI * k as f32 / n as f32;
            let (s, c) = ang.sin_cos();
            // (c + i·s) · (or + i·oi), where `s` already has the minus sign.
            let xr = er + (c * or - s * oi);
            let xi = ei + (c * oi + s * or);
            power[k] += xr * xr + xi * xi;
        }
    }
    let sw2: f32 = hann.iter().map(|&v| v * v).sum();
    let norm = 2.0 / (n as f32 * sw2).sqrt();
    (norm, sw2)
}

fn band_amplitude(power: &[f32], n: usize, rate: f32, lo: f32, hi: f32, norm: f32) -> f32 {
    let bin_hz = rate / n as f32;
    let max_k = power.len().saturating_sub(1);
    let k0 = ((lo / bin_hz - 0.5).floor().max(1.0) as usize).min(max_k);
    let mut k1 = ((hi / bin_hz + 0.5).ceil().max(1.0) as usize).min(max_k);
    if k1 < k0 {
        k1 = k0;
    }
    let mut p = 0.0f32;
    for k in k0..=k1 {
        let f = k as f32 * bin_hz;
        let a = (f - bin_hz * 0.5).max(lo);
        let z = (f + bin_hz * 0.5).min(hi);
        let w = (z - a).max(0.0) / bin_hz;
        p += power[k] * w;
    }
    norm * p.max(0.0).sqrt()
}

/// Средний RMS всех каналов (0..≈1 для нормализованного сигнала).
fn frames_rms(channels: &[&[f32]]) -> f32 {
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for ch in channels {
        for &x in *ch {
            sum += (x as f64) * (x as f64);
        }
        n += ch.len();
    }
    if n == 0 {
        0.0
    } else {
        (sum / n as f64).sqrt() as f32
    }
}

/// Один проход анализа по каналам захвата. Каждый срез — последние кадры
/// (не короче N_LONG; если короче — дополнить нулями слева). Возвращает
/// (3 широкие полосы, 24 лог-полосы) в 0..1.
fn analyze_channels(
    channels: &[&[f32]],
    rate: u32,
    gain: f32,
) -> ([f32; 3], [f32; SPECTRUM_BANDS]) {
    let mut groups = [0.0f32; 3];
    let mut spec = [0.0f32; SPECTRUM_BANDS];
    if channels.is_empty() || rate == 0 {
        return (groups, spec);
    }
    if gain <= 0.0 {
        return (groups, spec);
    }
    let (hann_long, hann_short) = analysis_windows();
    let rate_f = rate as f32;
    let nyq = rate_f * 0.5;
    let f_hi = (nyq * 0.98).min(F_HI_CAP).max(F_LO * 2.0);
    let ratio = f_hi / F_LO;
    let edges = |b: usize| -> (f32, f32) {
        let lo = F_LO * ratio.powf(b as f32 / SPECTRUM_BANDS as f32);
        let hi = F_LO * ratio.powf((b + 1) as f32 / SPECTRUM_BANDS as f32);
        (lo, hi)
    };
    let split = (0..SPECTRUM_BANDS)
        .find(|&b| {
            let (lo, hi) = edges(b);
            (lo * hi).sqrt() >= SPLIT_HZ
        })
        .unwrap_or(SPECTRUM_BANDS);
    SCRATCH.with(|cell| {
        let mut sc = cell.borrow_mut();
        let AnalyzeScratch { re, im, power_long, power_short } = &mut *sc;
        let (norm_long, _) =
            accumulate_power(channels, N_LONG, hann_long, power_long, re, im);
        let (norm_short, _) =
            accumulate_power(channels, N_SHORT, hann_short, power_short, re, im);
        let mut amps = [0.0f32; SPECTRUM_BANDS];
        for b in 0..SPECTRUM_BANDS {
            let (lo, hi) = edges(b);
            let amp = if b < split {
                band_amplitude(power_long, N_LONG, rate_f, lo, hi, norm_long)
            } else {
                band_amplitude(power_short, N_SHORT, rate_f, lo, hi, norm_short)
            };
            amps[b] = amp;
            let center = (lo * hi).sqrt();
            let tilt = TILT_DB_PER_OCT * (center / TILT_REF_HZ).max(0.03).log2();
            let db = 20.0 * (amp * gain).max(1e-9).log10() + tilt;
            spec[b] = ((db - SPEC_FLOOR_DB) / SPEC_RANGE_DB).clamp(0.0, 1.0);
        }
        for (g, slot) in groups.iter_mut().enumerate() {
            let p: f32 = amps[g * 8..g * 8 + 8].iter().map(|a| a * a).sum();
            let db = 20.0 * (p.sqrt() * gain).max(1e-9).log10() + GROUP_GAIN_DB[g];
            *slot = ((db - GROUP_FLOOR_DB) / GROUP_RANGE_DB).clamp(0.0, 1.0);
        }
    });
    (groups, spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_reads_zero_when_not_live() {
        LIVE.store(false, Ordering::Relaxed);
        assert!(bands(now_ms()).is_none());
    }

    const TEST_RATE: u32 = 48_000;

    fn sine(len: usize, rate: u32, freq: f32, amp: f32) -> Vec<f32> {
        (0..len)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin())
            .collect()
    }

    fn mono(x: &[f32]) -> ([f32; 3], [f32; SPECTRUM_BANDS]) {
        analyze_channels(&[x], TEST_RATE, 1.0)
    }

    fn lcg_unit(state: &mut u64) -> f32 {
        *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let bits = (*state >> 11) as f32 / (1u64 << 53) as f32;
        bits * 2.0 - 1.0
    }

    fn normalize_rms(samples: &mut [f32], rms: f32) {
        let n = samples.len() as f32;
        let cur = (samples.iter().map(|&v| v * v).sum::<f32>() / n).sqrt();
        if cur > 0.0 {
            let k = rms / cur;
            for v in samples.iter_mut() {
                *v *= k;
            }
        }
    }

    fn white_noise(len: usize, seed: u64, rms: f32) -> Vec<f32> {
        let mut state = seed;
        let mut out: Vec<f32> = (0..len).map(|_| lcg_unit(&mut state)).collect();
        normalize_rms(&mut out, rms);
        out
    }

    fn pink_noise(len: usize, seed: u64, rms: f32) -> Vec<f32> {
        let mut state = seed;
        let (mut b0, mut b1, mut b2, mut b3, mut b4, mut b5, mut b6) =
            (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            let white = lcg_unit(&mut state);
            b0 = 0.99886 * b0 + white * 0.0555179;
            b1 = 0.99332 * b1 + white * 0.0750759;
            b2 = 0.96900 * b2 + white * 0.1538520;
            b3 = 0.86650 * b3 + white * 0.3104856;
            b4 = 0.55000 * b4 + white * 0.5329522;
            b5 = -0.7616 * b5 - white * 0.0168980;
            out.push(b0 + b1 + b2 + b3 + b4 + b5 + b6 + white * 0.5362);
            b6 = white * 0.115926;
        }
        normalize_rms(&mut out, rms);
        out
    }

    fn peak_of(spec: &[f32; SPECTRUM_BANDS]) -> (f32, usize) {
        let mut peak = 0.0f32;
        let mut idx = 0usize;
        for (i, &v) in spec.iter().enumerate() {
            if v > peak {
                peak = v;
                idx = i;
            }
        }
        (peak, idx)
    }

    fn count_above(spec: &[f32; SPECTRUM_BANDS], threshold: f32) -> usize {
        spec.iter().filter(|&&v| v > threshold).count()
    }

    #[test]
    fn silence_is_zero() {
        let silent = vec![0.0f32; N_LONG];
        let (g, s) = mono(&silent);
        assert_eq!(g, [0.0; 3]);
        assert!(s.iter().all(|&v| v == 0.0), "{s:?}");
        assert_eq!(analyze_channels(&[], TEST_RATE, 1.0), ([0.0; 3], [0.0; SPECTRUM_BANDS]));
    }

    #[test]
    fn sine_440_loud_and_quiet() {
        let s = mono(&sine(N_LONG, TEST_RATE, 440.0, 0.3)).1;
        let (peak, idx) = peak_of(&s);
        assert!(peak > 0.9, "peak {peak}: {s:?}");
        assert!((8..=13).contains(&idx), "peak band {idx}: {s:?}");
        assert!(count_above(&s, 0.3) <= 2, "smeared: {s:?}");

        let s = mono(&sine(N_LONG, TEST_RATE, 440.0, 0.08)).1;
        let (peak, idx) = peak_of(&s);
        assert!(peak > 0.7, "quiet 440 peak {peak}: {s:?}");
        assert!((8..=13).contains(&idx), "quiet 440 band {idx}: {s:?}");
    }

    #[test]
    fn sine_55_lights_bass_bands() {
        let s = mono(&sine(N_LONG, TEST_RATE, 55.0, 0.08)).1;
        let (peak, idx) = peak_of(&s);
        assert!(peak > 0.45, "peak {peak}: {s:?}");
        assert!((1..=5).contains(&idx), "peak band {idx}: {s:?}");
        let low = s[..6].iter().filter(|&&v| v > 0.3).count();
        assert!((1..=6).contains(&low), "low bands {low}: {s:?}");
    }

    #[test]
    fn sine_mids_and_highs() {
        for &(freq, lo, hi, threshold) in &[
            (3_000.0f32, 15usize, 20usize, 0.8f32),
            (9_500.0, 19, 23, 0.8),
            (15_000.0, 21, 23, 0.8),
        ] {
            let s = mono(&sine(N_LONG, TEST_RATE, freq, 0.08)).1;
            let (peak, idx) = peak_of(&s);
            assert!(peak > threshold, "{freq} Hz peak {peak}: {s:?}");
            assert!(idx >= lo && idx <= hi, "{freq} Hz band {idx}: {s:?}");
        }
        let s = mono(&sine(N_LONG, TEST_RATE, 1_000.0, 0.3)).1;
        let (peak, idx) = peak_of(&s);
        assert!(peak > 0.7, "1 kHz peak {peak}: {s:?}");
        assert_eq!(idx, 13, "1 kHz band: {s:?}");
    }

    #[test]
    fn spectrum_extremes_follow_rate_limit() {
        let s = mono(&sine(N_LONG, TEST_RATE, 20.0, 0.3)).1;
        assert!(s[0] > 0.4, "20 Hz band0 {}: {s:?}", s[0]);
        let s20 = analyze_channels(&[&sine(N_LONG, 44_100, 20_000.0, 0.05)], 44_100, 1.0).1;
        let (peak20, idx20) = peak_of(&s20);
        assert!(peak20 > 0.5 && idx20 == 23, "20 kHz @44.1k peak {peak20} band {idx20}: {s20:?}");
        let s15 = analyze_channels(&[&sine(N_LONG, 32_000, 15_000.0, 0.05)], 32_000, 1.0).1;
        let (peak15, idx15) = peak_of(&s15);
        assert!(peak15 > 0.5 && idx15 == 23, "15 kHz @32k peak {peak15} band {idx15}: {s15:?}");
    }

    #[test]
    fn white_noise_lights_wide_spectrum() {
        let s = mono(&white_noise(N_LONG, 7, 0.08)).1;
        let avg = s.iter().sum::<f32>() / SPECTRUM_BANDS as f32;
        assert!(avg > 0.35, "avg {avg}: {s:?}");
        assert!(count_above(&s, 0.3) >= 12, "bands>0.3 {}: {s:?}", count_above(&s, 0.3));
        assert!(count_above(&s, 0.1) >= 17, "bands>0.1 {}: {s:?}", count_above(&s, 0.1));
        let quiet = mono(&white_noise(N_LONG, 7, 0.02)).1;
        let avg = quiet.iter().sum::<f32>() / SPECTRUM_BANDS as f32;
        assert!(avg > 0.2, "quiet avg {avg}: {quiet:?}");
        assert!(count_above(&quiet, 0.3) >= 1, "quiet noise invisible: {quiet:?}");
    }

    #[test]
    fn pink_noise_fills_every_band() {
        let s = mono(&pink_noise(N_LONG, 11, 0.08)).1;
        let min = s.iter().cloned().fold(f32::MAX, f32::min);
        let avg = s.iter().sum::<f32>() / SPECTRUM_BANDS as f32;
        assert!(min > 0.15, "min {min}: {s:?}");
        assert!(avg > 0.45, "avg {avg}: {s:?}");
        assert!(count_above(&s, 0.3) >= 18, "bands>0.3 {}: {s:?}", count_above(&s, 0.3));
    }

    #[test]
    fn stereo_channels_are_summed_by_power() {
        let left = sine(N_LONG, TEST_RATE, 440.0, 0.2);
        let right: Vec<f32> = left.iter().map(|v| -v).collect();
        let s = analyze_channels(&[&left, &right], TEST_RATE, 1.0).1;
        let (peak, _) = peak_of(&s);
        assert!(peak > 0.9, "anti-phase peak {peak}: {s:?}");
        let s = analyze_channels(&[&left, &left], TEST_RATE, 1.0).1;
        let (peak, _) = peak_of(&s);
        assert!(peak > 0.9, "dual mono peak {peak}: {s:?}");
    }

    #[test]
    fn wide_groups_cover_bass_mids_highs() {
        for &(freq, group) in &[(30.0f32, 0usize), (100.0, 0), (500.0, 1), (4_500.0, 2), (15_000.0, 2)] {
            let g = mono(&sine(N_LONG, TEST_RATE, freq, 0.3)).0;
            assert!(g[group] > 0.7, "{freq} Hz group {group} = {:?}: {g:?}", g[group]);
        }
        let g = mono(&white_noise(N_LONG, 7, 0.05)).0;
        assert!(g.iter().all(|&v| v > 0.2), "white groups {g:?}");
        let g = mono(&pink_noise(N_LONG, 11, 0.05)).0;
        assert!(g.iter().all(|&v| v > 0.3), "pink groups {g:?}");
    }

    #[test]
    fn half_filled_window_reacts_quickly() {
        let mut buf = vec![0.0f32; N_LONG];
        let tail = sine(N_SHORT, TEST_RATE, 1_000.0, 0.3);
        buf[N_SHORT..].copy_from_slice(&tail);
        let s = mono(&buf).1;
        let (peak, _) = peak_of(&s);
        assert!(peak > 0.5, "half window peak {peak}: {s:?}");
    }

    /// Live check: plays a generated 440 Hz tone through the default output
    /// own process and verifies that own-process WASAPI loopback actually
    /// delivers a non-silent spectrum (run with
    /// `cargo test live_loopback -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn live_loopback_captures_playback() {
        #[link(name = "winmm")]
        extern "system" {
            fn PlaySoundW(psz_sound: *const u16, hmod: *mut c_void, fdw_sound: u32) -> i32;
            fn waveOutSetVolume(hwo: *mut c_void, dw_volume: u32) -> u32;
            fn waveOutGetVolume(hwo: *mut c_void, pdw_volume: *mut u32) -> u32;
        }
        const SND_ASYNC: u32 = 0x0001;
        const SND_FILENAME: u32 = 0x0002;
        const SND_LOOP: u32 = 0x0008;
        const SND_NODEFAULT: u32 = 0x0002;
        // Stereo 16-bit PCM, 48 kHz, ~1.5 s of 330 + 880 Hz.
        let rate = 48_000u32;
        let secs = 2u32;
        let n = rate * secs;
        let data_len = n * 2 * 2;
        let mut wav = Vec::with_capacity(44 + data_len as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..n {
            let t = i as f32 / rate as f32;
            // Deliberately very quiet: 4% amplitude, and the wave-out volume
            // is dropped to ~2% while the probe plays, then restored.
            let v = (0.03 * (2.0 * std::f32::consts::PI * 330.0 * t).sin()
                + 0.015 * (2.0 * std::f32::consts::PI * 880.0 * t).sin())
            .clamp(-1.0, 1.0);
            let s = (v * 32767.0) as i16;
            wav.extend_from_slice(&s.to_le_bytes());
            wav.extend_from_slice(&s.to_le_bytes());
        }
        let path = std::env::temp_dir().join("ym-rs-eq-probe.wav");
        std::fs::write(&path, &wav).unwrap();
        let wide: Vec<u16> = path.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        // Never blast the user's speakers: mute-ish wave-out volume (~2%)
        // for the duration of the probe and restore it afterwards.
        let mut old_vol = 0u32;
        let had_vol = unsafe { waveOutGetVolume(std::ptr::null_mut(), &mut old_vol) == 0 };
        let tiny_vol = 0x0400u32 | (0x0400u32 << 16);
        unsafe { waveOutSetVolume(std::ptr::null_mut(), tiny_vol) };
        struct RestoreVol {
            had: bool,
            old: u32,
        }
        impl Drop for RestoreVol {
            fn drop(&mut self) {
                if self.had {
                    unsafe { waveOutSetVolume(std::ptr::null_mut(), self.old) };
                }
            }
        }
        let _restore = RestoreVol { had: had_vol, old: old_vol };
        start();
        let ok = unsafe { PlaySoundW(wide.as_ptr(), std::ptr::null_mut(), SND_FILENAME | SND_ASYNC | SND_LOOP | SND_NODEFAULT) };
        assert!(ok != 0, "PlaySoundW failed to start playback");
        let mut peak = 0.0f32;
        let mut live_seen = false;
        let mut last = [0.0f32; SPECTRUM_BANDS];
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(120));
            if let Some(s) = spectrum(now_ms()) {
                live_seen = true;
                peak = peak.max(s.iter().cloned().fold(0.0f32, f32::max));
                if s != last {
                    last = s;
                }
            }
        }
        unsafe { PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0) };
        println!("live={live_seen} peak={peak:.3} spec={last:?}");
        assert!(live_seen, "own-process loopback thread never reported live data");
        assert!(peak > 0.3, "own-process loopback captured silence while tone was playing: {last:?}");
    }

    #[test]
    fn agc_boosts_quiet_signal_to_target() {
        let mut agc = AutoGain::new();
        let mut gain = 1.0f32;
        for _ in 0..2000 {
            gain = agc.update(-40.0, 8.0);
        }
        let gain_db = 20.0 * gain.log10();
        assert!(
            (20.5..=23.0).contains(&gain_db),
            "quiet -40 dBFS: gain {gain_db:.2} dB, expected ~22 dB"
        );
    }

    #[test]
    fn agc_keeps_loud_signal_unity() {
        let mut agc = AutoGain::new();
        let mut gain = 1.0f32;
        for _ in 0..2000 {
            gain = agc.update(-8.0, 8.0);
        }
        assert!((gain - 1.0).abs() < 1e-3, "loud signal gain {gain}");
    }

    #[test]
    fn agc_attack_tracks_loud_quickly() {
        let mut agc = AutoGain::new();
        for _ in 0..2000 {
            agc.update(-40.0, 8.0);
        }
        let mut gain = 1.0f32;
        for _ in 0..25 {
            gain = agc.update(-8.0, 8.0);
        }
        assert!(gain < 1.15, "gain after loud attack {gain}");
    }

    #[test]
    fn agc_release_is_slow() {
        let mut agc = AutoGain::new();
        for _ in 0..2000 {
            agc.update(-8.0, 8.0);
        }
        let mut gain = 1.0f32;
        for _ in 0..25 {
            gain = agc.update(-40.0, 8.0);
        }
        let gain_db = 20.0 * gain.log10();
        assert!(gain_db < 6.0, "release too fast: {gain_db:.2} dB after 200 ms");
        for _ in 0..1500 {
            gain = agc.update(-40.0, 8.0);
        }
        let gain_db = 20.0 * gain.log10();
        assert!(gain_db > 20.0, "release did not recover: {gain_db:.2} dB after 12 s");
    }

    #[test]
    fn agc_gate_ignores_silence() {
        let mut agc = AutoGain::new();
        assert_eq!(agc.update(-90.0, 8.0), 0.0);
        for _ in 0..100 {
            assert_eq!(agc.update(AGC_GATE_DB - 10.0, 8.0), 0.0);
        }
        let after_silence = agc.update(-40.0, 8.0);
        let mut fresh = AutoGain::new();
        let fresh_gain = fresh.update(-40.0, 8.0);
        assert_eq!(after_silence.to_bits(), fresh_gain.to_bits());
    }

    #[test]
    fn agc_normalizes_quiet_sine() {
        let quiet = sine(N_LONG, TEST_RATE, 440.0, 0.01);
        let loud = sine(N_LONG, TEST_RATE, 440.0, 1.0);
        let window = &quiet[..2048];
        let mut agc = AutoGain::new();
        let mut gain = 1.0f32;
        for _ in 0..2000 {
            let rms_db = 20.0 * frames_rms(&[window]).max(1e-9).log10();
            gain = agc.update(rms_db, 8.0);
        }
        let (quiet_groups, quiet_spec) = analyze_channels(&[&quiet], TEST_RATE, gain);
        let (loud_groups, _) = analyze_channels(&[&loud], TEST_RATE, 1.0);
        let quiet_max = quiet_spec.iter().cloned().fold(0.0f32, f32::max);
        assert!(quiet_max > 0.5, "quiet normalized spectrum too low: {quiet_max}");
        assert!(quiet_groups[1] > 0.4, "quiet normalized mids: {quiet_groups:?}");
        assert!(
            (quiet_groups[1] - loud_groups[1]).abs() <= 0.25,
            "normalized mids {} vs loud {}",
            quiet_groups[1],
            loud_groups[1]
        );
    }

    #[test]
    fn frames_rms_matches_constant_signal() {
        let constant = [0.5f32; 64];
        assert!((frames_rms(&[&constant]) - 0.5).abs() < 1e-6);
        assert_eq!(frames_rms(&[]), 0.0);
        assert_eq!(frames_rms(&[&[]]), 0.0);
        let a = [0.5f32; 4];
        let b = [0.0f32; 2];
        let expected = (1.0f64 / 6.0).sqrt() as f32;
        assert!((frames_rms(&[&a, &b]) - expected).abs() < 1e-6);
    }

    #[test]
    fn process_loopback_struct_layouts_match_win32() {
        assert_eq!(std::mem::size_of::<ProcessLoopbackParams>(), 8);
        assert_eq!(std::mem::size_of::<ActivationParams>(), 12);
        assert_eq!(std::mem::size_of::<PropVariant>(), 24);
        assert_eq!(std::mem::size_of::<WaveFormat>(), 18);
        assert_eq!(std::mem::offset_of!(PropVariant, cb_size), 8);
        assert_eq!(std::mem::offset_of!(PropVariant, blob), 16);
        assert_eq!(std::mem::offset_of!(ActivationParams, params), 4);
    }

    #[test]
    fn format_accepts_float_extensible_and_rejects_odd() {
        #[repr(C)]
        struct Ext {
            base: WaveFormat,
            valid: u16,
            mask: u32,
            sub: Guid,
        }
        let mut ext = Ext {
            base: WaveFormat {
                format_tag: 0xFFFE,
                channels: 2,
                samples_per_sec: 48_000,
                avg_bytes_per_sec: 384_000,
                block_align: 8,
                bits_per_sample: 32,
                cb_size: 22,
            },
            valid: 32,
            mask: 3,
            sub: SUBTYPE_IEEE_FLOAT,
        };
        let f = read_format(&ext as *const Ext as *const u8).unwrap();
        assert!(f.float && f.channels == 2 && f.rate == 48_000);
        ext.base.format_tag = 1; // PCM 32 bit is not supported
        assert!(read_format(&ext as *const Ext as *const u8).is_err());
        ext.base.format_tag = 1;
        ext.base.bits_per_sample = 16;
        assert!(read_format(&ext as *const Ext as *const u8).is_ok());
    }

    fn snap(v: f32) -> ([f32; 3], [f32; SPECTRUM_BANDS]) {
        ([v, v, v], [v; SPECTRUM_BANDS])
    }

    fn filled_delay() -> SpectrumDelay {
        let mut d = SpectrumDelay::new();
        for i in 0..=6u64 {
            let ts = i * 40;
            let v = (i + 1) as f32 / 10.0;
            d.push(ts, snap(v).0, snap(v).1);
        }
        d
    }

    #[test]
    fn delay_pick_zero_returns_newest_snapshot() {
        let d = filled_delay();
        let (b, s) = d.pick(240, 0).expect("snapshot");
        assert!((b[0] - 0.7).abs() < 1e-6);
        assert!((s[0] - 0.7).abs() < 1e-6);
    }

    #[test]
    fn delay_pick_returns_snapshot_older_than_delay() {
        let d = filled_delay();
        let (b, s) = d.pick(240, 100).expect("snapshot 100 ms back");
        assert!((b[0] - 0.4).abs() < 1e-6, "got {}", b[0]);
        assert!((s[0] - 0.4).abs() < 1e-6);
        let (b, _) = d.pick(240, 20).expect("snapshot 20 ms back");
        assert!((b[0] - 0.6).abs() < 1e-6, "got {}", b[0]);
        let (b, _) = d.pick(240, 40).expect("snapshot 40 ms back");
        assert!((b[0] - 0.6).abs() < 1e-6, "got {}", b[0]);
    }

    #[test]
    fn delay_pick_none_until_history_is_old_enough() {
        let mut d = SpectrumDelay::new();
        assert!(d.pick(100, 100).is_none());
        let (b, s) = snap(0.5);
        d.push(150, b, s);
        assert!(d.pick(150, 100).is_none());
        assert!(d.pick(250, 100).is_some());
    }

    #[test]
    fn delay_queue_is_trimmed_to_keep_window() {
        let mut d = SpectrumDelay::new();
        for ts in 0..=3000u64 {
            let v = (ts % 100) as f32 / 100.0;
            let (b, s) = snap(v);
            d.push(ts, b, s);
        }
        assert!(d.pick(3000, 300).is_some());
        assert!(d.len() <= DELAY_KEEP_MS as usize + 1, "len {}", d.len());
        set_delay_ms(9999);
        assert_eq!(delay_ms(), DELAY_MAX_MS as u32);
        set_delay_ms(0);
        assert_eq!(delay_ms(), 0);
        set_delay_ms(DELAY_DEFAULT_MS as u32);
    }

    #[test]
    fn analyze_channels_does_not_allocate() {
        let left = sine(N_LONG, TEST_RATE, 440.0, 0.2);
        let right = sine(N_LONG, TEST_RATE, 880.0, 0.2);
        let _ = analyze_channels(&[&left, &right], TEST_RATE, 1.0);
        crate::reset_alloc_count();
        let out = analyze_channels(&[&left, &right], TEST_RATE, 1.0);
        let n = crate::alloc_count();
        assert_eq!(n, 0, "analyze_channels allocated {n} times");
        assert!(out.0.iter().any(|&v| v > 0.0));
    }

    #[test]
    fn background_flag_roundtrip() {
        set_background(true);
        assert!(background());
        assert!(bands(now_ms()).is_none());
        assert!(spectrum(now_ms()).is_none());
        assert_eq!(bands(0), None);
        assert_eq!(spectrum(0), None);
        set_background(false);
        assert!(!background());
    }

    #[test]
    #[ignore]
    fn perf_analyze_channels() {
        let left = sine(N_LONG, TEST_RATE, 440.0, 0.2);
        let right = sine(N_LONG, TEST_RATE, 880.0, 0.2);
        let _ = analyze_channels(&[&left, &right], TEST_RATE, 1.0);
        let t = std::time::Instant::now();
        const N: u32 = 200;
        for _ in 0..N {
            let _ = analyze_channels(&[&left, &right], TEST_RATE, 1.0);
        }
        let us = t.elapsed().as_secs_f64() * 1e6 / N as f64;
        println!("bench_analyze_channels: {us:.1} us/call (stereo 48k, 4096)");
        assert!(us < 2000.0, "analyze_channels regressed: {us:.1} us");
    }
}
