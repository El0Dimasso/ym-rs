//! Thin GDI+ flat-API wrappers: graphics context, fonts, shapes and text.

#![allow(non_snake_case)]

use crate::ui::Rect;
use std::ffi::c_void;
use std::sync::Once;

type Status = i32;

#[repr(C)]
struct StartupInput {
    version: u32,
    callback: *mut c_void,
    suppress_bg: i32,
    suppress_codecs: i32,
}

#[repr(C)]
struct StartupOutput {
    hook: *mut c_void,
    unhook: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

macro_rules! gdip_imports {
    ($(fn $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {
        mod raw {
            use super::*;
            use std::sync::OnceLock;

            #[link(name = "kernel32")]
            extern "system" {
                fn LoadLibraryW(name: *const u16) -> *mut c_void;
                fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
            }

            static MODULE: OnceLock<usize> = OnceLock::new();

            pub fn init() -> *mut c_void {
                let h = *MODULE.get_or_init(|| unsafe {
                    let name: Vec<u16> = "gdiplus.dll".encode_utf16().chain(std::iter::once(0)).collect();
                    LoadLibraryW(name.as_ptr()) as usize
                });
                h as *mut c_void
            }

            unsafe fn proc(name: &'static [u8]) -> *const c_void {
                let h = init();
                if h.is_null() {
                    return std::ptr::null();
                }
                GetProcAddress(h, name.as_ptr())
            }

            $(
                #[allow(non_snake_case)]
                pub unsafe fn $name($($arg: $ty),*) -> $ret {
                    // Resolve each GDI+ entry point once per process: GetProcAddress
                    // on every call was a measurable part of hover repaint cost.
                    static P: OnceLock<usize> = OnceLock::new();
                    let p = *P.get_or_init(|| proc(concat!(stringify!($name), "\0").as_bytes()) as usize);
                    if p == 0 {
                        return -1;
                    }
                    let f: unsafe extern "system" fn($($ty),*) -> $ret = std::mem::transmute(p);
                    f($($arg),*)
                }
            )*
        }
    };
}

// gdiplus.dll is loaded at runtime: the GNU toolchain here has no gdiplus import library.
gdip_imports! {
    fn GdiplusStartup(token: *mut usize, input: *const StartupInput, output: *mut StartupOutput) -> Status;
    fn GdipCreateFromHDC(hdc: *mut c_void, graphics: *mut *mut c_void) -> Status;
    fn GdipDeleteGraphics(graphics: *mut c_void) -> Status;
    fn GdipSetSmoothingMode(graphics: *mut c_void, mode: i32) -> Status;
    fn GdipSetTextRenderingHint(graphics: *mut c_void, hint: i32) -> Status;
    fn GdipCreateSolidFill(argb: u32, brush: *mut *mut c_void) -> Status;
    fn GdipDeleteBrush(brush: *mut c_void) -> Status;
    fn GdipFillRectangle(graphics: *mut c_void, brush: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> Status;
    fn GdipFillRectangles(graphics: *mut c_void, brush: *mut c_void, rects: *const RectF, count: i32) -> Status;
    fn GdipCreatePath(fill_mode: i32, path: *mut *mut c_void) -> Status;
    fn GdipAddPathLine(path: *mut c_void, x1: f32, y1: f32, x2: f32, y2: f32) -> Status;
    fn GdipAddPathArc(path: *mut c_void, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> Status;
    fn GdipFillEllipse(graphics: *mut c_void, brush: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> Status;
    fn GdipDrawEllipse(graphics: *mut c_void, pen: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> Status;
    fn GdipTranslateWorldTransform(graphics: *mut c_void, dx: f32, dy: f32, order: i32) -> Status;
    fn GdipRotateWorldTransform(graphics: *mut c_void, angle: f32, order: i32) -> Status;
    fn GdipClosePathFigure(path: *mut c_void) -> Status;
    fn GdipDeletePath(path: *mut c_void) -> Status;
    fn GdipFillPath(graphics: *mut c_void, brush: *mut c_void, path: *mut c_void) -> Status;
    fn GdipDrawPath(graphics: *mut c_void, pen: *mut c_void, path: *mut c_void) -> Status;
    fn GdipDrawLine(graphics: *mut c_void, pen: *mut c_void, x1: f32, y1: f32, x2: f32, y2: f32) -> Status;
    fn GdipCreatePen1(argb: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> Status;
    fn GdipDeletePen(pen: *mut c_void) -> Status;
    fn GdipSetPenStartCap(pen: *mut c_void, cap: i32) -> Status;
    fn GdipSetPenEndCap(pen: *mut c_void, cap: i32) -> Status;
    fn GdipSetPenLineJoin(pen: *mut c_void, join: i32) -> Status;
    fn GdipCreateLineBrushFromRect(rect: *const RectF, c1: u32, c2: u32, mode: i32, wrap: i32, brush: *mut *mut c_void) -> Status;
    fn GdipCreateFontFamilyFromName(name: *const u16, collection: *mut c_void, family: *mut *mut c_void) -> Status;
    fn GdipNewPrivateFontCollection(collection: *mut *mut c_void) -> Status;
    fn GdipPrivateAddFontFile(collection: *mut c_void, filename: *const u16) -> Status;
    fn GdipGetFontCollectionFamilyCount(collection: *mut c_void, count: *mut i32) -> Status;
    fn GdipGetFontCollectionFamilyList(collection: *mut c_void, num_sought: i32, families: *mut *mut c_void, found: *mut i32) -> Status;
    fn GdipGetGenericFontFamilySansSerif(family: *mut *mut c_void) -> Status;
    fn GdipCreateFont(family: *mut c_void, em_size: f32, style: i32, unit: i32, font: *mut *mut c_void) -> Status;
    fn GdipCreateStringFormat(attrs: i32, language: u16, format: *mut *mut c_void) -> Status;
    fn GdipSetStringFormatAlign(format: *mut c_void, align: i32) -> Status;
    fn GdipSetStringFormatLineAlign(format: *mut c_void, align: i32) -> Status;
    fn GdipSetStringFormatTrimming(format: *mut c_void, trimming: i32) -> Status;
    fn GdipSetStringFormatFlags(format: *mut c_void, flags: i32) -> Status;
    fn GdipDrawString(graphics: *mut c_void, string: *const u16, length: i32, font: *mut c_void, layout: *const RectF, format: *mut c_void, brush: *mut c_void) -> Status;
    fn GdipMeasureString(graphics: *mut c_void, string: *const u16, length: i32, font: *mut c_void, layout: *const RectF, format: *mut c_void, bounding_box: *mut RectF, codepoints_fitted: *mut i32, lines_filled: *mut i32) -> Status;
    fn GdipSetClipRect(graphics: *mut c_void, x: f32, y: f32, w: f32, h: f32, combine_mode: i32) -> Status;
    fn GdipResetClip(graphics: *mut c_void) -> Status;
    fn GdipDrawImageRectI(graphics: *mut c_void, image: *mut c_void, x: i32, y: i32, w: i32, h: i32) -> Status;
    fn GdipDisposeImage(image: *mut c_void) -> Status;
    fn GdipCreateBitmapFromFile(filename: *const u16, bitmap: *mut *mut c_void) -> Status;
    fn GdipCreateBitmapFromStream(stream: *mut c_void, bitmap: *mut *mut c_void) -> Status;
    fn GdipSaveImageToFile(image: *mut c_void, filename: *const u16, clsid: *const u8, params: *mut c_void) -> Status;
    fn GdipGetImageEncodersSize(num: *mut u32, size: *mut u32) -> Status;
    fn GdipGetImageEncoders(num: u32, size: u32, encoders: *mut u8) -> Status;
    fn GdipSaveGraphics(graphics: *mut c_void, state: *mut u32) -> Status;
    fn GdipRestoreGraphics(graphics: *mut c_void, state: u32) -> Status;
    fn GdipSetClipPath(graphics: *mut c_void, path: *mut c_void, combine: i32) -> Status;
    fn GdipSetInterpolationMode(graphics: *mut c_void, mode: i32) -> Status;
    fn GdipSetSolidFillColor(brush: *mut c_void, argb: u32) -> Status;
    fn GdipCreateBitmapFromScan0(width: i32, height: i32, stride: i32, format: i32, scan0: *mut u8, bitmap: *mut *mut c_void) -> Status;
    fn GdipGetImageGraphicsContext(image: *mut c_void, graphics: *mut *mut c_void) -> Status;
    fn GdipGraphicsClear(graphics: *mut c_void, color: u32) -> Status;
    fn GdipFlush(graphics: *mut c_void, intent: i32) -> Status;
}
/// Initializes GDI+ once per process.
pub fn startup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let input = StartupInput { version: 1, callback: std::ptr::null_mut(), suppress_bg: 0, suppress_codecs: 0 };
        let mut token: usize = 0;
        let mut output = StartupOutput { hook: std::ptr::null_mut(), unhook: std::ptr::null_mut() };
        raw::GdiplusStartup(&mut token, &input, &mut output);
    });
}

/// Handle to a cached GDI+ font. Fonts are cached per (size, bold) on the UI
/// thread and live until the process exits: creating and deleting a font on
/// every text call was burning CPU during hover repaints.
pub struct Font(*mut c_void);

thread_local! {
    static FONT_CACHE: std::cell::RefCell<std::collections::HashMap<(u32, bool), usize>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

// Lightweight per-thread paint profiler (enabled by `YM_RS_PERF=1`).
const PROF_TEXT: usize = 0;
const PROF_IMAGE: usize = 1;
const PROF_FILLROUND: usize = 2;
const PROF_FILLRECT: usize = 3;
const PROF_STROKE: usize = 4;
const PROF_GRAD: usize = 5;
const PROF_SURFACE: usize = 6;
const PROF_ROT: usize = 7;
const PROF_ELLIPSE: usize = 8;
const PROF_LINE: usize = 9;
const PROF_POLY: usize = 10;
const PROF_CATS: usize = 11;

thread_local! {
    static PROF: std::cell::RefCell<[(u64, u32); PROF_CATS]> =
        std::cell::RefCell::new([(0, 0); PROF_CATS]);
    static PROF_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Starts a timed section only when the per-thread profiler is armed.
/// With `YM_RS_PERF` off this is a single branch and no clock read.
fn prof_start() -> Option<std::time::Instant> {
    if PROF_ON.with(|on| on.get()) {
        Some(std::time::Instant::now())
    } else {
        None
    }
}

fn prof_add(cat: usize, t: Option<std::time::Instant>) {
    let Some(t) = t else { return };
    let us = t.elapsed().as_micros() as u64;
    PROF.with(|p| {
        let mut p = p.borrow_mut();
        p[cat].0 += us;
        p[cat].1 += 1;
    });
}

pub fn prof_reset() {
    PROF.with(|p| *p.borrow_mut() = [(0, 0); PROF_CATS]);
    PROF_ON.with(|on| on.set(true));
}

pub fn prof_report() -> String {
    PROF.with(|p| {
        let p = p.borrow();
        let names = ["txt", "img", "rnd", "rect", "strk", "grad", "surf", "rot", "ell", "ln", "poly"];
        let mut out = String::new();
        for (i, name) in names.iter().enumerate() {
            if p[i].1 > 0 {
                out.push_str(&format!(" {name}={}us/{}", p[i].0, p[i].1));
            }
        }
        out
    })
}

/// Описание скина тонарма: PNG и метрики спрайта в пикселях PNG.
pub struct TonearmSkin {
    pub id: &'static str,
    pub title: &'static str,
    pub png: &'static [u8],
    pub w: f32,
    pub h: f32,
    pub pivot: (f32, f32),
    pub arm_len: f32,
    pub alpha0_deg: f32,
}

/// Порядок скинов = порядок переключения стрелками. id должны совпадать с теми,
/// что проверяет store.rs (tonearm_skin).
pub const TONEARM_SKINS: [TonearmSkin; 13] = [
    TonearmSkin { id: "chrome",    title: "Хром",          png: include_bytes!("../../assets/vinyl/tonearm.png"),            w: 384.0, h: 960.0,  pivot: (192.0, 168.0), arm_len: 698.666, alpha0_deg: 91.575 },
    TonearmSkin { id: "classic",   title: "Классик",       png: include_bytes!("../../assets/vinyl/tonearm-classic.png"),    w: 384.0, h: 960.0,  pivot: (192.0, 168.0), arm_len: 698.666, alpha0_deg: 91.575 },
    TonearmSkin { id: "photo",     title: "Фото",          png: include_bytes!("../../assets/vinyl/tonearm-photo.png"),      w: 432.0, h: 1301.0, pivot: (201.0, 300.0), arm_len: 698.666, alpha0_deg: 90.0 },
    TonearmSkin { id: "crystal",   title: "Хрусталь",      png: include_bytes!("../../assets/vinyl/tonearm-crystal.png"),    w: 768.0, h: 1920.0, pivot: (384.0, 336.0), arm_len: 1397.333, alpha0_deg: 91.575 },
    TonearmSkin { id: "gold",      title: "Золото",        png: include_bytes!("../../assets/vinyl/tonearm-gold.png"),       w: 768.0, h: 1920.0, pivot: (384.0, 336.0), arm_len: 1397.333, alpha0_deg: 91.575 },
    TonearmSkin { id: "woodbrass", title: "Орех и латунь", png: include_bytes!("../../assets/vinyl/tonearm-woodbrass.png"),  w: 768.0, h: 1920.0, pivot: (384.0, 336.0), arm_len: 1397.333, alpha0_deg: 91.575 },
    TonearmSkin { id: "neon",      title: "Неон",          png: include_bytes!("../../assets/vinyl/tonearm-neon.png"),       w: 768.0, h: 1920.0, pivot: (384.0, 336.0), arm_len: 1397.333, alpha0_deg: 91.575 },
    TonearmSkin { id: "newyear",   title: "Новогодний",    png: include_bytes!("../../assets/vinyl/tonearm-newyear.png"),    w: 768.0, h: 1920.0, pivot: (384.0, 336.0), arm_len: 1397.333, alpha0_deg: 91.575 },
    TonearmSkin { id: "moon",      title: "Лунное серебро", png: include_bytes!("../../assets/vinyl/tonearm-moon.png"),     w: 768.0, h: 1920.0, pivot: (384.0, 336.0), arm_len: 1397.333, alpha0_deg: 91.575 },
    TonearmSkin { id: "sakura",    title: "Сакура",        png: include_bytes!("../../assets/vinyl/tonearm-sakura.png"),     w: 768.0, h: 1920.0, pivot: (384.0, 336.0), arm_len: 1397.333, alpha0_deg: 91.575 },
    TonearmSkin { id: "steampunk", title: "Стимпанк",      png: include_bytes!("../../assets/vinyl/tonearm-steampunk.png"),  w: 768.0, h: 1920.0, pivot: (384.0, 336.0), arm_len: 1397.333, alpha0_deg: 91.575 },
    TonearmSkin { id: "space",     title: "Комета",        png: include_bytes!("../../assets/vinyl/tonearm-space.png"),      w: 768.0, h: 1920.0, pivot: (384.0, 336.0), arm_len: 1397.333, alpha0_deg: 91.575 },
    TonearmSkin { id: "carbon",    title: "Карбон",        png: include_bytes!("../../assets/vinyl/tonearm-carbon.png"),     w: 768.0, h: 1920.0, pivot: (384.0, 336.0), arm_len: 1397.333, alpha0_deg: 91.575 },
];

/// Индекс скина по id; неизвестный/пустой id → 0 (chrome).
pub fn tonearm_skin_index(id: &str) -> usize {
    TONEARM_SKINS.iter().position(|s| s.id == id).unwrap_or(0)
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

/// `SHCreateMemStream` from `shlwapi.dll`, resolved at runtime because the
/// GNU toolchain here ships no shlwapi import library. Returns an `IStream*`.
unsafe fn sh_create_mem_stream(init: *const u8, size: u32) -> *mut c_void {
    static P: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let p = *P.get_or_init(|| {
        let name: Vec<u16> = "shlwapi.dll".encode_utf16().chain(std::iter::once(0)).collect();
        let h = LoadLibraryW(name.as_ptr());
        if h.is_null() {
            return 0;
        }
        GetProcAddress(h, b"SHCreateMemStream\0".as_ptr()) as usize
    });
    if p == 0 {
        return std::ptr::null_mut();
    }
    let f: unsafe extern "system" fn(*const u8, u32) -> *mut c_void = std::mem::transmute(p);
    f(init, size)
}

/// Decodes the embedded PNG of tonearm skin `skin` once into a GDI+ bitmap
/// (via an in-memory `IStream`, no temp files). Неизвестный индекс или ошибка
/// декодирования → None, тогда оверлей рисует процедурный запасной тонарм.
/// The bitmap lives until the process exits.
pub fn tonearm_bitmap(skin: usize) -> Option<usize> {
    static BMPS: [std::sync::OnceLock<usize>; TONEARM_SKINS.len()] =
        [const { std::sync::OnceLock::new() }; TONEARM_SKINS.len()];
    let def = TONEARM_SKINS.get(skin)?;
    let handle = *BMPS[skin].get_or_init(|| {
        startup();
        unsafe {
            let stream = sh_create_mem_stream(def.png.as_ptr(), def.png.len() as u32);
            if stream.is_null() {
                return 0;
            }
            let mut bmp: *mut c_void = std::ptr::null_mut();
            let status = raw::GdipCreateBitmapFromStream(stream, &mut bmp);
            // IUnknown::Release (vtable slot 2) on the temporary stream.
            let vtbl = *(stream as *const *const *const c_void);
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(*vtbl.add(2));
            release(stream);
            if status != 0 || bmp.is_null() {
                0
            } else {
                bmp as usize
            }
        }
    });
    if handle == 0 {
        None
    } else {
        Some(handle)
    }
}

/// Rubik (SIL OFL 1.1) is embedded in three static weights. Using Regular,
/// SemiBold and Bold instead of a single Black face keeps apertures open at
/// small sizes: in Black the lowercase «с» reads like «о».
pub const UI_FONT_REGULAR_BYTES: &[u8] =
    include_bytes!("../../assets/fonts/Rubik-Regular.ttf");
pub const UI_FONT_SEMIBOLD_BYTES: &[u8] =
    include_bytes!("../../assets/fonts/Rubik-SemiBold.ttf");
pub const UI_FONT_BOLD_BYTES: &[u8] = include_bytes!("../../assets/fonts/Rubik-Bold.ttf");

#[derive(Clone, Copy)]
enum UiFace {
    Regular,
    SemiBold,
    Bold,
}

impl UiFace {
    /// Body text is Regular; small emphasised text is SemiBold; larger bold
    /// headings use Bold. SemiBold/Bold stay legible where Black closed «с».
    fn for_font(px: f32, bold: bool) -> UiFace {
        if !bold {
            UiFace::Regular
        } else if px >= 20.0 {
            UiFace::Bold
        } else {
            UiFace::SemiBold
        }
    }

    fn assets(self) -> (&'static [u8], &'static str, &'static str) {
        match self {
            UiFace::Regular => (UI_FONT_REGULAR_BYTES, "Rubik-Regular.ttf", "Rubik"),
            UiFace::SemiBold => (
                UI_FONT_SEMIBOLD_BYTES,
                "Rubik-SemiBold.ttf",
                "Rubik SemiBold",
            ),
            UiFace::Bold => (UI_FONT_BOLD_BYTES, "Rubik-Bold.ttf", "Rubik"),
        }
    }
}

fn font_dir() -> std::path::PathBuf {
    match std::env::var_os("LOCALAPPDATA") {
        Some(v) if !v.is_empty() => std::path::PathBuf::from(v).join("ym-rs").join("fonts"),
        _ => std::env::temp_dir().join("ym-rs-fonts"),
    }
}

/// Writes one embedded TTF next to the app data and returns its path. GDI+
/// can only load private font collections from a file path.
fn ensure_font_file(file_name: &str, bytes: &[u8]) -> Option<std::path::PathBuf> {
    let dir = font_dir();
    let path = dir.join(file_name);
    let same = std::fs::metadata(&path)
        .map(|m| m.len() == bytes.len() as u64)
        .unwrap_or(false);
    if !same {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&path, bytes);
    }
    if path.exists() {
        Some(path)
    } else {
        None
    }
}

/// Writes the embedded Regular TTF (used by native EDIT controls) and returns
/// its path.
pub fn ensure_ui_font_file() -> Option<std::path::PathBuf> {
    ensure_font_file("Rubik-Regular.ttf", UI_FONT_REGULAR_BYTES)
}

/// Resolves one Rubik face from its own private collection. Each weight lives
/// in a separate collection because GDI+ only understands Regular/Bold styles
/// and would otherwise merge or miss the static SemiBold/Bold instances.
fn init_font_family(bytes: &'static [u8], file_name: &str, fallback: &str) -> usize {
    unsafe {
        let mut collection: *mut c_void = std::ptr::null_mut();
        if raw::GdipNewPrivateFontCollection(&mut collection) == 0 && !collection.is_null() {
            if let Some(path) = ensure_font_file(file_name, bytes) {
                let w: Vec<u16> = path
                    .to_string_lossy()
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                raw::GdipPrivateAddFontFile(collection, w.as_ptr());
                let mut count = 0i32;
                raw::GdipGetFontCollectionFamilyCount(collection, &mut count);
                if count > 0 {
                    let mut families: Vec<*mut c_void> = vec![std::ptr::null_mut(); count as usize];
                    let mut found = 0i32;
                    raw::GdipGetFontCollectionFamilyList(
                        collection,
                        count,
                        families.as_mut_ptr(),
                        &mut found,
                    );
                    if found > 0 && !families[0].is_null() {
                        return families[0] as usize;
                    }
                }
            }
        }
        // Fallbacks: family by name, then generic sans-serif.
        let name: Vec<u16> = fallback.encode_utf16().chain(std::iter::once(0)).collect();
        let mut family: *mut c_void = std::ptr::null_mut();
        if raw::GdipCreateFontFamilyFromName(name.as_ptr(), std::ptr::null_mut(), &mut family) != 0
            || family.is_null()
        {
            family = std::ptr::null_mut();
            raw::GdipGetGenericFontFamilySansSerif(&mut family);
        }
        family as usize
    }
}

/// Families are resolved once per process: resolving them on every `Font::new`
/// took tens of ms per call and blew the first-paint budget. Collections and
/// families live for the whole process (GDI+ is never shut down).
fn font_family(face: UiFace) -> *mut c_void {
    use std::sync::OnceLock;
    let (bytes, file_name, fallback) = face.assets();
    match face {
        UiFace::Regular => {
            static FAMILY: OnceLock<usize> = OnceLock::new();
            *FAMILY.get_or_init(|| init_font_family(bytes, file_name, fallback)) as *mut c_void
        }
        UiFace::SemiBold => {
            static FAMILY: OnceLock<usize> = OnceLock::new();
            *FAMILY.get_or_init(|| init_font_family(bytes, file_name, fallback)) as *mut c_void
        }
        UiFace::Bold => {
            static FAMILY: OnceLock<usize> = OnceLock::new();
            *FAMILY.get_or_init(|| init_font_family(bytes, file_name, fallback)) as *mut c_void
        }
    }
}

impl Font {
    pub fn new(px: f32, bold: bool) -> Font {
        let key = (px.to_bits(), bold);
        FONT_CACHE.with(|cache| {
            if let Some(&h) = cache.borrow().get(&key) {
                return Font(h as *mut c_void);
            }
            let h = unsafe {
                let family = font_family(UiFace::for_font(px, bold));
                let mut font: *mut c_void = std::ptr::null_mut();
                if !family.is_null() {
                    // Unit: 2 = UnitPixel; each face is loaded as its own family,
                    // so style stays Regular.
                    raw::GdipCreateFont(family, px, 0, 2, &mut font);
                }
                font as usize
            };
            cache.borrow_mut().insert(key, h);
            Font(h as *mut c_void)
        })
    }

    /// Raw GDI+ handle (used by tests to verify the cache).
    #[cfg(test)]
    pub(crate) fn handle(&self) -> *mut c_void {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextFlags(pub u32);

impl TextFlags {
    pub const LEFT: TextFlags = TextFlags(0);
    pub const CENTER: TextFlags = TextFlags(1);
    pub const RIGHT: TextFlags = TextFlags(2);
    pub const VCENTER: TextFlags = TextFlags(4);
    pub const ELLIPSIS: TextFlags = TextFlags(8);
    pub const WRAP: TextFlags = TextFlags(16);
}

impl std::ops::BitOr for TextFlags {
    type Output = TextFlags;
    fn bitor(self, rhs: TextFlags) -> TextFlags {
        TextFlags(self.0 | rhs.0)
    }
}

thread_local! {
    static FORMAT_CACHE: std::cell::RefCell<std::collections::HashMap<(i32, i32, i32, i32), usize>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Cached GDI+ `StringFormat` for a (align, valign, trimming, flags) tuple.
/// The set of combinations is tiny and fixed, so formats are never deleted.
fn string_format(align: i32, valign: i32, trimming: i32, fflags: i32) -> *mut c_void {
    let key = (align, valign, trimming, fflags);
    FORMAT_CACHE.with(|cache| {
        if let Some(&h) = cache.borrow().get(&key) {
            return h as *mut c_void;
        }
        let h = unsafe {
            let mut fmt: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreateStringFormat(0, 0, &mut fmt) == 0 && !fmt.is_null() {
                raw::GdipSetStringFormatAlign(fmt, align);
                if valign != 0 {
                    raw::GdipSetStringFormatLineAlign(fmt, valign);
                }
                if trimming != 0 {
                    raw::GdipSetStringFormatTrimming(fmt, trimming);
                }
                raw::GdipSetStringFormatFlags(fmt, fflags);
            }
            fmt as usize
        };
        cache.borrow_mut().insert(key, h);
        h as *mut c_void
    })
}

struct Path(*mut c_void);

impl Path {
    unsafe fn round(r: RectF, radius: f32) -> Path {
        let mut p: *mut c_void = std::ptr::null_mut();
        // FillModeWinding = 1.
        raw::GdipCreatePath(1, &mut p);
        let rad = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        if rad <= 0.0 {
            raw::GdipAddPathLine(p, r.x, r.y, r.x + r.w, r.y);
            raw::GdipAddPathLine(p, r.x + r.w, r.y, r.x + r.w, r.y + r.h);
            raw::GdipAddPathLine(p, r.x + r.w, r.y + r.h, r.x, r.y + r.h);
            raw::GdipAddPathLine(p, r.x, r.y + r.h, r.x, r.y);
            raw::GdipClosePathFigure(p);
        } else {
            let d = rad * 2.0;
            raw::GdipAddPathArc(p, r.x, r.y, d, d, 180.0, 90.0);
            raw::GdipAddPathArc(p, r.x + r.w - d, r.y, d, d, 270.0, 90.0);
            raw::GdipAddPathArc(p, r.x + r.w - d, r.y + r.h - d, d, d, 0.0, 90.0);
            raw::GdipAddPathArc(p, r.x, r.y + r.h - d, d, d, 90.0, 90.0);
            raw::GdipClosePathFigure(p);
        }
        Path(p)
    }
}

impl Drop for Path {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                raw::GdipDeletePath(self.0);
            }
        }
    }
}

type TextKey = (usize, i32, i32, u32, u32);
const TEXT_SURF_CAP: usize = 768;
thread_local! {
    static TEXT_SURF_CACHE: std::cell::RefCell<std::collections::HashMap<TextKey, std::collections::HashMap<String, usize>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    static TEXT_SURF_TOTAL: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Graphics context bound to a device context (e.g. a memory DC in WM_PAINT).
/// The first field is the GDI+ `Graphics*`, the second the underlying HDC
/// (used by fast GDI blits such as `AlphaBlend` for the rotating vinyl label).
pub struct G(*mut c_void, *mut c_void);

impl G {
    pub fn from_hdc(hdc: *mut c_void) -> G {
        let mut g: *mut c_void = std::ptr::null_mut();
        startup();
        unsafe {
            raw::GdipCreateFromHDC(hdc, &mut g);
            if !g.is_null() {
                // SmoothingModeAntiAlias = 4, TextRenderingHintClearTypeGridFit = 5.
                raw::GdipSetSmoothingMode(g, 4);
                raw::GdipSetTextRenderingHint(g, 5);
            }
        }
        G(g, hdc)
    }

    pub fn is_valid(&self) -> bool {
        !self.0.is_null()
    }

    /// Clips all subsequent drawing to `r` (CombineModeReplace = 0).
    pub fn clip(&self, r: Rect) {
        if self.0.is_null() {
            return;
        }
        unsafe {
            raw::GdipSetClipRect(self.0, r.x as f32, r.y as f32, r.w.max(0) as f32, r.h.max(0) as f32, 0);
        }
    }

    pub fn reset_clip(&self) {
        if self.0.is_null() {
            return;
        }
        unsafe {
            raw::GdipResetClip(self.0);
        }
    }

    pub fn fill_rect(&self, r: Rect, argb: u32) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut b: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreateSolidFill(argb, &mut b) == 0 {
                // Axis-aligned fills are drawn without anti-aliasing: GDI+ AA compositing
                // on a fresh (alpha=0) DIB darkens edge pixels and leaves alpha at 0.
                raw::GdipSetSmoothingMode(self.0, 0);
                raw::GdipFillRectangle(self.0, b, r.x as f32, r.y as f32, r.w as f32, r.h as f32);
                raw::GdipSetSmoothingMode(self.0, 4);
                raw::GdipDeleteBrush(b);
            }
        }
        prof_add(PROF_FILLRECT, t);
    }

    /// Draws many solid rectangles sharing one colour/alpha with a single
    /// GDI+ brush — used by the audio-reactive line-wave visualizer, where a
    /// hundred thin bars are repainted every frame.
    pub fn fill_rects(&self, rects: &[(f32, f32, f32, f32)], argb: u32) {
        if rects.is_empty() || self.0.is_null() {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut b: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreateSolidFill(argb, &mut b) == 0 {
                raw::GdipSetSmoothingMode(self.0, 0);
                // One batched GDI+ call instead of a hundred per-bar calls.
                // `(f32, f32, f32, f32)` has the same C layout as GpRectF.
                raw::GdipFillRectangles(self.0, b, rects.as_ptr() as *const RectF, rects.len() as i32);
                raw::GdipSetSmoothingMode(self.0, 4);
                raw::GdipDeleteBrush(b);
            }
        }
        prof_add(PROF_FILLRECT, t);
    }

    /// Fills the whole graphics surface opaquely (fast path over GDI+
    /// alpha-blending a full-window rectangle with `fill_rect`).
    pub fn clear(&self, argb: u32) {
        if self.0.is_null() {
            return;
        }
        let t = prof_start();
        unsafe {
            raw::GdipGraphicsClear(self.0, argb);
        }
        prof_add(PROF_FILLRECT, t);
    }

    pub fn fill_round(&self, r: Rect, radius: f32, argb: u32) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        if radius <= 0.0 {
            self.fill_rect(r, argb);
            return;
        }
        let t = prof_start();
        unsafe {
            let mut b: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreateSolidFill(argb, &mut b) != 0 {
                return;
            }
            let path = Path::round(RectF { x: r.x as f32, y: r.y as f32, w: r.w as f32, h: r.h as f32 }, radius);
            raw::GdipFillPath(self.0, b, path.0);
            raw::GdipDeleteBrush(b);
        }
        prof_add(PROF_FILLROUND, t);
    }

    /// Filled polygon; points are in device pixels.
    pub fn fill_poly(&self, pts: &[(i32, i32)], argb: u32) {
        if pts.len() < 3 {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut b: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreateSolidFill(argb, &mut b) != 0 {
                return;
            }
            let mut p: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreatePath(1, &mut p) != 0 {
                raw::GdipDeleteBrush(b);
                return;
            }
            for i in 0..pts.len() {
                let a = pts[i];
                let c = pts[(i + 1) % pts.len()];
                raw::GdipAddPathLine(p, a.0 as f32, a.1 as f32, c.0 as f32, c.1 as f32);
            }
            raw::GdipClosePathFigure(p);
            raw::GdipFillPath(self.0, b, p);
            raw::GdipDeletePath(p);
            raw::GdipDeleteBrush(b);
        }
        prof_add(PROF_POLY, t);
    }

    /// Filled ellipse inscribed into `r`.
    pub fn fill_ellipse(&self, r: Rect, argb: u32) {
        if r.w <= 0 || r.h <= 0 || self.0.is_null() {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut b: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreateSolidFill(argb, &mut b) == 0 {
                raw::GdipFillEllipse(self.0, b, r.x as f32, r.y as f32, r.w as f32, r.h as f32);
                raw::GdipDeleteBrush(b);
            }
        }
        prof_add(PROF_ELLIPSE, t);
    }

    /// Ellipse outline centred on the ellipse inscribed into `r`.
    pub fn stroke_ellipse(&self, r: Rect, argb: u32, width: f32) {
        if r.w <= 0 || r.h <= 0 || width <= 0.0 || self.0.is_null() {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut pen: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreatePen1(argb, width, 2, &mut pen) == 0 {
                raw::GdipDrawEllipse(self.0, pen, r.x as f32, r.y as f32, r.w as f32, r.h as f32);
                raw::GdipDeletePen(pen);
            }
        }
        prof_add(PROF_ELLIPSE, t);
    }

    /// Saves/restores the full GDI+ graphics state (clip, world transform, smoothing).
    pub fn save_state(&self) -> u32 {
        let mut st = 0u32;
        unsafe {
            raw::GdipSaveGraphics(self.0, &mut st);
        }
        st
    }

    pub fn restore_state(&self, state: u32) {
        unsafe {
            raw::GdipRestoreGraphics(self.0, state);
        }
    }

    /// Prepends a translation to the current world transform (GDI+ default
    /// `MatrixOrderPrepend = 0`), so a following `rotate` spins around it.
    pub fn translate(&self, dx: f32, dy: f32) {
        unsafe {
            raw::GdipTranslateWorldTransform(self.0, dx, dy, 0);
        }
    }

    /// Prepends a clockwise rotation (degrees) to the current world transform.
    pub fn rotate(&self, deg: f32) {
        unsafe {
            raw::GdipRotateWorldTransform(self.0, deg, 0);
        }
    }

    pub fn stroke_round(&self, r: Rect, radius: f32, argb: u32, width: f32) {
        if r.w <= 0 || r.h <= 0 || width <= 0.0 {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut pen: *mut c_void = std::ptr::null_mut();
            // UnitPixel = 2.
            if raw::GdipCreatePen1(argb, width, 2, &mut pen) != 0 {
                return;
            }
            let inset = width / 2.0;
            let rf = RectF {
                x: r.x as f32 + inset,
                y: r.y as f32 + inset,
                w: r.w as f32 - width,
                h: r.h as f32 - width,
            };
            let path = Path::round(rf, (radius - inset).max(0.0));
            raw::GdipDrawPath(self.0, pen, path.0);
            raw::GdipDeletePen(pen);
        }
        prof_add(PROF_STROKE, t);
    }

    pub fn fill_gradient(&self, r: Rect, radius: f32, c1: u32, c2: u32, vertical: bool) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let t = prof_start();
        unsafe {
            let rf = RectF { x: r.x as f32, y: r.y as f32, w: r.w as f32, h: r.h as f32 };
            // LinearGradientMode: Horizontal = 0, Vertical = 1; WrapModeTileFlipXY = 3.
            let mode = if vertical { 1 } else { 0 };
            let mut b: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreateLineBrushFromRect(&rf, c1, c2, mode, 3, &mut b) != 0 {
                return;
            }
            if radius <= 0.0 {
                raw::GdipSetSmoothingMode(self.0, 0);
                raw::GdipFillRectangle(self.0, b, rf.x, rf.y, rf.w, rf.h);
                raw::GdipSetSmoothingMode(self.0, 4);
            } else {
                let path = Path::round(rf, radius);
                raw::GdipFillPath(self.0, b, path.0);
            }
            raw::GdipDeleteBrush(b);
        }
        prof_add(PROF_GRAD, t);
    }

    /// Draws a decoded GDI+ bitmap scaled into `dst` and clipped to a rounded
    /// rectangle of `radius` device pixels (0 = plain rect). The caller's clip
    /// stays in force: GDI+ saves and restores the full graphics state.
    pub fn draw_image_round(&self, image: *mut c_void, dst: Rect, radius: f32) {
        if self.0.is_null() || image.is_null() || dst.w <= 0 || dst.h <= 0 {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut state: u32 = 0;
            if raw::GdipSaveGraphics(self.0, &mut state) != 0 {
                return;
            }
            if radius > 0.0 {
                let path = Path::round(
                    RectF { x: dst.x as f32, y: dst.y as f32, w: dst.w as f32, h: dst.h as f32 },
                    radius,
                );
                // CombineModeIntersect = 1: keep the viewport clip set by the caller.
                raw::GdipSetClipPath(self.0, path.0, 1);
            }
            // InterpolationModeHighQualityBicubic = 7.
            raw::GdipSetInterpolationMode(self.0, 7);
            raw::GdipDrawImageRectI(self.0, image, dst.x, dst.y, dst.w, dst.h);
            raw::GdipRestoreGraphics(self.0, state);
        }
        prof_add(PROF_IMAGE, t);
    }

    /// Draws a pre-masked surface (with its own alpha channel) into `dst`
    /// using fast bilinear sampling. Used for the spinning vinyl label where a
    /// per-frame clip path + bicubic resample was far too slow for 60 fps.
    pub fn draw_image_bilinear(&self, image: *mut c_void, dst: Rect) {
        if self.0.is_null() || image.is_null() || dst.w <= 0 || dst.h <= 0 {
            return;
        }
        let t = prof_start();
        unsafe {
            // InterpolationModeBilinear = 3.
            raw::GdipSetInterpolationMode(self.0, 3);
            raw::GdipDrawImageRectI(self.0, image, dst.x, dst.y, dst.w, dst.h);
        }
        prof_add(PROF_ROT, t);
    }

    pub fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, argb: u32, width: f32) {
        let t = prof_start();
        unsafe {
            let mut pen: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreatePen1(argb, width.max(0.5), 2, &mut pen) != 0 {
                return;
            }
            raw::GdipDrawLine(self.0, pen, x1 as f32, y1 as f32, x2 as f32, y2 as f32);
            raw::GdipDeletePen(pen);
        }
        prof_add(PROF_LINE, t);
    }

    /// Залитый эллипс с произвольным центром и полуосями (AA включён).
    pub fn fill_ellipse_f(&self, cx: f32, cy: f32, rx: f32, ry: f32, argb: u32) {
        if self.0.is_null() || rx <= 0.0 || ry <= 0.0 {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut b: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreateSolidFill(argb, &mut b) == 0 && !b.is_null() {
                raw::GdipFillEllipse(self.0, b, cx - rx, cy - ry, rx * 2.0, ry * 2.0);
                raw::GdipDeleteBrush(b);
            }
        }
        prof_add(PROF_ELLIPSE, t);
    }

    /// Контур эллипса (AA).
    pub fn stroke_ellipse_f(&self, cx: f32, cy: f32, rx: f32, ry: f32, argb: u32, width: f32) {
        if self.0.is_null() || rx <= 0.0 || ry <= 0.0 {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut pen: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreatePen1(argb, width.max(0.5), 2 /*UnitPixel*/, &mut pen) == 0 && !pen.is_null() {
                raw::GdipDrawEllipse(self.0, pen, cx - rx, cy - ry, rx * 2.0, ry * 2.0);
                raw::GdipDeletePen(pen);
            }
        }
        prof_add(PROF_ELLIPSE, t);
    }

    /// Отрезок с круглыми концами (AA).
    pub fn draw_line_f(&self, x1: f32, y1: f32, x2: f32, y2: f32, argb: u32, width: f32) {
        if self.0.is_null() {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut pen: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreatePen1(argb, width.max(0.5), 2, &mut pen) == 0 && !pen.is_null() {
                raw::GdipSetPenStartCap(pen, 2 /*LineCapRound*/);
                raw::GdipSetPenEndCap(pen, 2);
                raw::GdipDrawLine(self.0, pen, x1, y1, x2, y2);
                raw::GdipDeletePen(pen);
            }
        }
        prof_add(PROF_LINE, t);
    }

    /// Заливка произвольного float-полигона (AA, FillModeWinding = 1).
    pub fn fill_poly_f(&self, pts: &[(f32, f32)], argb: u32) {
        if self.0.is_null() || pts.len() < 3 {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut p: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreatePath(1, &mut p) != 0 || p.is_null() {
                return;
            }
            for w in pts.windows(2) {
                raw::GdipAddPathLine(p, w[0].0, w[0].1, w[1].0, w[1].1);
            }
            let (a, b) = (pts[pts.len() - 1], pts[0]);
            raw::GdipAddPathLine(p, a.0, a.1, b.0, b.1);
            raw::GdipClosePathFigure(p);
            let mut br: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreateSolidFill(argb, &mut br) == 0 && !br.is_null() {
                raw::GdipFillPath(self.0, br, p);
                raw::GdipDeleteBrush(br);
            }
            raw::GdipDeletePath(p);
        }
        prof_add(PROF_POLY, t);
    }

    /// Радиальное свечение: 6 концентрических `fill_ellipse_f` с убывающими
    /// радиусом и альфой. `rgb` — 0xRRGGBB, `alpha` — 0..1 (вершинная яркость).
    pub fn draw_glow(&self, cx: f32, cy: f32, radius: f32, rgb: u32, alpha: f32) {
        if radius <= 0.5 || alpha <= 0.004 {
            return;
        }
        const K: [f32; 6] = [1.0, 0.82, 0.64, 0.46, 0.30, 0.16];
        const W: [f32; 6] = [0.22, 0.18, 0.14, 0.10, 0.07, 0.04];
        for i in 0..6 {
            let r = radius * K[i];
            let a = (alpha * W[i] * 255.0).round().clamp(0.0, 255.0) as u32;
            if a >= 1 {
                self.fill_ellipse_f(cx, cy, r, r, (a << 24) | (rgb & 0x00FF_FFFF));
            }
        }
    }

    /// Скруглённый прямоугольник с float-координатами (AA).
    pub fn fill_round_f(&self, x: f32, y: f32, w: f32, h: f32, r: f32, argb: u32) {
        if self.0.is_null() || w <= 0.0 || h <= 0.0 {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut b: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreateSolidFill(argb, &mut b) == 0 && !b.is_null() {
                let path = Path::round(RectF { x, y, w, h }, r);
                raw::GdipFillPath(self.0, b, path.0);
                raw::GdipDeleteBrush(b);
            }
        }
        prof_add(PROF_FILLROUND, t);
    }

    /// Ломаная/контур по float-точкам с круглыми концами и стыками (AA).
    pub fn stroke_polyline_f(&self, pts: &[(f32, f32)], argb: u32, width: f32, closed: bool) {
        if self.0.is_null() || pts.len() < 2 {
            return;
        }
        let t = prof_start();
        unsafe {
            let mut p: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreatePath(0 /*FillModeAlternate*/, &mut p) != 0 || p.is_null() {
                return;
            }
            for w in pts.windows(2) {
                raw::GdipAddPathLine(p, w[0].0, w[0].1, w[1].0, w[1].1);
            }
            if closed {
                let (a, b) = (pts[pts.len() - 1], pts[0]);
                raw::GdipAddPathLine(p, a.0, a.1, b.0, b.1);
                raw::GdipClosePathFigure(p);
            }
            let mut pen: *mut c_void = std::ptr::null_mut();
            if raw::GdipCreatePen1(argb, width.max(0.5), 2 /*UnitPixel*/, &mut pen) == 0 && !pen.is_null() {
                raw::GdipSetPenStartCap(pen, 2 /*LineCapRound*/);
                raw::GdipSetPenEndCap(pen, 2);
                raw::GdipSetPenLineJoin(pen, 2 /*LineJoinRound*/);
                raw::GdipDrawPath(self.0, pen, p);
                raw::GdipDeletePen(pen);
            }
            raw::GdipDeletePath(p);
        }
        prof_add(PROF_LINE, t);
    }

    pub fn text(&self, s: &str, font: &Font, r: Rect, argb: u32, flags: TextFlags) {
        if s.is_empty() || r.w <= 0 || r.h <= 0 || font.0.is_null() || self.0.is_null() {
            return;
        }
        // Glyph rasterisation + ClearType blending was one of the most
        // expensive parts of a 60 fps player frame. Render every label once
        // into a small premultiplied surface and blit it on later frames.
        if r.w > 1024 || r.h > 256 {
            self.text_raw(s, font, r, argb, flags);
            return;
        }
        let key = (font.0 as usize, r.w, r.h, argb, flags.0);
        let surface = TEXT_SURF_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if let Some(&surf) = cache.get(&key).and_then(|m| m.get(s)) {
                return surf as *mut c_void;
            }
            if TEXT_SURF_TOTAL.with(|n| n.get()) >= TEXT_SURF_CAP {
                for map in cache.values() {
                    for &old in map.values() {
                        free_surface(old as *mut c_void);
                    }
                }
                cache.clear();
                TEXT_SURF_TOTAL.with(|n| n.set(0));
            }
            let local = Rect::new(0, 0, r.w, r.h);
            let surf = render_surface(r.w, r.h, |sg| sg.text_raw(s, font, local, argb, flags));
            if surf.is_null() {
                return std::ptr::null_mut();
            }
            cache
                .entry(key)
                .or_default()
                .insert(s.to_string(), surf as usize);
            TEXT_SURF_TOTAL.with(|n| n.set(n.get() + 1));
            surf
        });
        if surface.is_null() {
            self.text_raw(s, font, r, argb, flags);
        } else {
            self.draw_surface(surface, Rect::new(r.x, r.y, r.w, r.h));
        }
    }

    fn text_raw(&self, s: &str, font: &Font, r: Rect, argb: u32, flags: TextFlags) {
        if s.is_empty() || r.w <= 0 || r.h <= 0 || font.0.is_null() || self.0.is_null() {
            return;
        }
        let t = prof_start();
        unsafe {
            // StringAlignment: Near = 0, Center = 1, Far = 2.
            let align = if flags.0 & TextFlags::CENTER.0 != 0 {
                1
            } else if flags.0 & TextFlags::RIGHT.0 != 0 {
                2
            } else {
                0
            };
            let valign = if flags.0 & TextFlags::VCENTER.0 != 0 { 1 } else { 0 };
            // StringTrimmingEllipsisCharacter = 3.
            let trimming = if flags.0 & TextFlags::ELLIPSIS.0 != 0 { 3 } else { 0 };
            // StringFormatFlagsNoWrap = 0x1000.
            let mut fflags = 0i32;
            if flags.0 & TextFlags::WRAP.0 == 0 {
                fflags |= 0x1000;
            }
            let fmt = string_format(align, valign, trimming, fflags);
            if fmt.is_null() {
                return;
            }
            let layout = RectF { x: r.x as f32, y: r.y as f32, w: r.w as f32, h: r.h as f32 };
            let brush = text_brush(argb);
            if !brush.is_null() {
                TEXT_WIDE.with(|buf| {
                    let mut buf = buf.borrow_mut();
                    buf.clear();
                    buf.extend(s.encode_utf16());
                    raw::GdipDrawString(self.0, buf.as_ptr(), buf.len() as i32, font.0, &layout, fmt, brush);
                });
            }
        }
        prof_add(PROF_TEXT, t);
    }

    /// Ширина и высота строки в пикселях при отрисовке `font` без переноса.
    pub fn measure_text(&self, s: &str, font: &Font) -> (f32, f32) {
        if s.is_empty() || font.0.is_null() || self.0.is_null() {
            return (0.0, 0.0);
        }
        unsafe {
            let fmt = string_format(0, 0, 0, 0x1000);
            if fmt.is_null() {
                return (0.0, 0.0);
            }
            let layout = RectF { x: 0.0, y: 0.0, w: 4096.0, h: 4096.0 };
            let mut bbox = RectF { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };
            let status = TEXT_WIDE.with(|buf| {
                let mut buf = buf.borrow_mut();
                buf.clear();
                buf.extend(s.encode_utf16());
                raw::GdipMeasureString(
                    self.0,
                    buf.as_ptr(),
                    buf.len() as i32,
                    font.0,
                    &layout,
                    fmt,
                    &mut bbox,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            });
            if status != 0 {
                return (0.0, 0.0);
            }
            (bbox.w.max(0.0), bbox.h.max(0.0))
        }
    }

    /// Blits a pre-rendered 32bpp surface (see render_cover_surface) 1:1.
    /// The caller's clip is respected by GDI+.
    pub fn draw_surface(&self, surface: *mut c_void, dst: Rect) {
        if self.0.is_null() || surface.is_null() || dst.w <= 0 || dst.h <= 0 {
            return;
        }
        let t = prof_start();
        unsafe {
            raw::GdipDrawImageRectI(self.0, surface, dst.x, dst.y, dst.w, dst.h);
        }
        prof_add(PROF_SURFACE, t);
    }
}

thread_local! {
    static TEXT_WIDE: std::cell::RefCell<Vec<u16>> = std::cell::RefCell::new(Vec::with_capacity(256));
    static TEXT_BRUSH: std::cell::Cell<usize> = std::cell::Cell::new(0);
}

/// One reusable solid brush recoloured for every text call.
fn text_brush(argb: u32) -> *mut c_void {
    TEXT_BRUSH.with(|b| {
        let mut h = b.get();
        if h == 0 {
            unsafe {
                let mut brush: *mut c_void = std::ptr::null_mut();
                if raw::GdipCreateSolidFill(argb, &mut brush) != 0 || brush.is_null() {
                    return std::ptr::null_mut();
                }
                h = brush as usize;
                b.set(h);
            }
        }
        unsafe {
            raw::GdipSetSolidFillColor(h as *mut c_void, argb);
        }
        h as *mut c_void
    })
}

/// Scales image into a new w×h 32bpp premultiplied bitmap with rounded
/// corners. Rendering it costs a few ms once; blitting the result 1:1 every
/// frame (G::draw_surface) is almost free, while re-sampling a cover with
/// HighQualityBicubic + clip path on every frame cost ~3–4 ms per cover.
pub fn render_cover_surface(image: *mut c_void, w: i32, h: i32, radius: f32) -> *mut c_void {
    if image.is_null() || w <= 0 || h <= 0 {
        return std::ptr::null_mut();
    }
    unsafe {
        let mut bmp: *mut c_void = std::ptr::null_mut();
        // PixelFormat32bppPARGB = 0x000E200B.
        if raw::GdipCreateBitmapFromScan0(w, h, 0, 0x000E_200B, std::ptr::null_mut(), &mut bmp) != 0
            || bmp.is_null()
        {
            return std::ptr::null_mut();
        }
        let mut g: *mut c_void = std::ptr::null_mut();
        if raw::GdipGetImageGraphicsContext(bmp, &mut g) != 0 || g.is_null() {
            raw::GdipDisposeImage(bmp);
            return std::ptr::null_mut();
        }
        raw::GdipGraphicsClear(g, 0);
        // AntiAlias = 4 keeps the rounded corners smooth.
        raw::GdipSetSmoothingMode(g, 4);
        if radius > 0.0 {
            let path = Path::round(RectF { x: 0.0, y: 0.0, w: w as f32, h: h as f32 }, radius);
            raw::GdipSetClipPath(g, path.0, 1);
        }
        raw::GdipSetInterpolationMode(g, 7);
        raw::GdipDrawImageRectI(g, image, 0, 0, w, h);
        raw::GdipSetInterpolationMode(g, 5);
        raw::GdipFlush(g, 0);
        raw::GdipDeleteGraphics(g);
        bmp
    }
}

/// Frees a surface returned by render_cover_surface or render_surface.
pub fn free_surface(surface: *mut c_void) {
    if !surface.is_null() {
        unsafe {
            raw::GdipDisposeImage(surface);
        }
    }
}

/// Renders arbitrary vector drawing into a new transparent w×h 32bpp
/// premultiplied surface once; blit the result each frame with `draw_surface`.
pub fn render_surface<F: FnOnce(&G)>(w: i32, h: i32, draw_fn: F) -> *mut c_void {
    if w <= 0 || h <= 0 {
        return std::ptr::null_mut();
    }
    startup();
    unsafe {
        let mut bmp: *mut c_void = std::ptr::null_mut();
        if raw::GdipCreateBitmapFromScan0(w, h, 0, 0x000E_200B, std::ptr::null_mut(), &mut bmp) != 0
            || bmp.is_null()
        {
            return std::ptr::null_mut();
        }
        let mut g: *mut c_void = std::ptr::null_mut();
        if raw::GdipGetImageGraphicsContext(bmp, &mut g) != 0 || g.is_null() {
            raw::GdipDisposeImage(bmp);
            return std::ptr::null_mut();
        }
        raw::GdipGraphicsClear(g, 0);
        raw::GdipSetSmoothingMode(g, 4);
        raw::GdipSetTextRenderingHint(g, 5);
        {
            let ctx = G(g, std::ptr::null_mut());
            draw_fn(&ctx);
            raw::GdipFlush(ctx.0, 0);
        }
        bmp
    }
}

/// Like `render_surface`, but returns the raw premultiplied ARGB pixels
/// (`0xAARRGGBB`) so the UI can rotate them in software at 60 fps.
pub fn render_argb<F: FnOnce(&G)>(w: i32, h: i32, draw_fn: F) -> Vec<u32> {
    let mut px = vec![0u32; (w.max(0) as usize) * (h.max(0) as usize)];
    if w <= 0 || h <= 0 {
        return px;
    }
    startup();
    unsafe {
        let mut bmp: *mut c_void = std::ptr::null_mut();
        if raw::GdipCreateBitmapFromScan0(w, h, w * 4, 0x000E_200B, px.as_mut_ptr() as *mut u8, &mut bmp) != 0
            || bmp.is_null()
        {
            return px;
        }
        let mut g: *mut c_void = std::ptr::null_mut();
        if raw::GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
            raw::GdipGraphicsClear(g, 0);
            raw::GdipSetSmoothingMode(g, 4);
            raw::GdipSetTextRenderingHint(g, 5);
            {
                let ctx = G(g, std::ptr::null_mut());
                draw_fn(&ctx);
                raw::GdipFlush(ctx.0, 0);
            }
        }
        raw::GdipDisposeImage(bmp);
    }
    px
}

/// Draws extra vector content on top of an existing premultiplied ARGB buffer
/// (e.g. the vinyl label onto the cached record layer). Unlike `G::fill_gdi`
/// / `G::blit_argb`, GDI+ drawing on an image context does work here.
pub fn with_argb_surface<R>(pixels: &mut [u32], w: i32, h: i32, f: impl FnOnce(&G) -> R) -> Option<R> {
    if w <= 0 || h <= 0 || pixels.len() < (w as usize) * (h as usize) {
        return None;
    }
    startup();
    unsafe {
        let mut bmp: *mut c_void = std::ptr::null_mut();
        if raw::GdipCreateBitmapFromScan0(w, h, w * 4, 0x000E_200B, pixels.as_mut_ptr() as *mut u8, &mut bmp) != 0
            || bmp.is_null()
        {
            return None;
        }
        let mut g: *mut c_void = std::ptr::null_mut();
        let res = if raw::GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
            raw::GdipSetSmoothingMode(g, 4);
            raw::GdipSetTextRenderingHint(g, 5);
            let ctx = G(g, std::ptr::null_mut());
            let r = f(&ctx);
            raw::GdipFlush(ctx.0, 0);
            Some(r)
        } else {
            None
        };
        raw::GdipDisposeImage(bmp);
        res
    }
}

#[repr(C)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_ppm: i32,
    y_ppm: i32,
    clr_used: u32,
    clr_important: u32,
}

#[repr(C)]
struct BlendFunction {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn CreateDIBSection(
        hdc: *mut c_void,
        bmi: *const BitmapInfoHeader,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
    fn DeleteObject(obj: *mut c_void) -> i32;
    fn GdiFlush() -> i32;
    fn CreateSolidBrush(color: u32) -> *mut c_void;
}

#[repr(C)]
struct GdiRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    cx: i32,
    cy: i32,
}

#[link(name = "user32")]
extern "system" {
    fn FillRect(hdc: *mut c_void, rc: *const GdiRect, brush: *mut c_void) -> i32;
    fn UpdateLayeredWindow(
        hwnd: *mut c_void,
        hdc_dst: *mut c_void,
        ppt_dst: *const Point,
        psize: *const Size,
        hdc_src: *mut c_void,
        ppt_src: *const Point,
        cr_key: u32,
        pblend: *const BlendFunction,
        flags: u32,
    ) -> i32;
}

#[link(name = "msimg32")]
extern "system" {
    fn AlphaBlend(
        hdc_dst: *mut c_void,
        x_dst: i32,
        y_dst: i32,
        w_dst: i32,
        h_dst: i32,
        hdc_src: *mut c_void,
        x_src: i32,
        y_src: i32,
        w_src: i32,
        h_src: i32,
        ftn: BlendFunction,
    ) -> i32;
}

struct BlitDib {
    dc: *mut c_void,
    bmp: *mut c_void,
    old: *mut c_void,
    bits: *mut c_void,
    w: i32,
    h: i32,
}

impl Drop for BlitDib {
    fn drop(&mut self) {
        unsafe {
            if !self.dc.is_null() {
                if !self.old.is_null() {
                    SelectObject(self.dc, self.old);
                }
                if !self.bmp.is_null() {
                    DeleteObject(self.bmp);
                }
                DeleteDC(self.dc);
            }
        }
    }
}

thread_local! {
    static BLIT_DIBS: std::cell::RefCell<Vec<BlitDib>> = std::cell::RefCell::new(Vec::new());
}

impl G {
    /// Fills an axis-aligned rect with GDI `FillRect` (opaque colour only).
    /// Much faster than GDI+ for clearing the full window every frame.
    pub fn fill_gdi(&self, r: Rect, argb: u32) {
        if self.1.is_null() || r.w <= 0 || r.h <= 0 {
            return;
        }
        let t = prof_start();
        unsafe {
            // GDI COLORREF is 0x00BBGGRR.
            let cr = ((argb & 0xFF) << 16) | (argb & 0xFF00) | ((argb >> 16) & 0xFF);
            let brush = CreateSolidBrush(cr);
            if !brush.is_null() {
                let rc = GdiRect { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
                FillRect(self.1, &rc, brush);
                DeleteObject(brush);
            }
        }
        prof_add(PROF_FILLRECT, t);
    }

    /// Blits a premultiplied ARGB pixel buffer to `(x, y)` with GDI
    /// `AlphaBlend`. Much faster than GDI+ for the vinyl record and label.
    pub fn blit_argb(&self, pixels: &[u32], w: i32, h: i32, x: i32, y: i32) {
        if self.1.is_null() || w <= 0 || h <= 0 || pixels.len() < (w as usize) * (h as usize) {
            return;
        }
        let t = prof_start();
        BLIT_DIBS.with(|cell| {
            let mut list = cell.borrow_mut();
            let mut idx = list.iter().position(|d| d.w == w && d.h == h);
            if idx.is_none() {
                if list.len() >= 8 {
                    list.remove(0);
                }
                unsafe {
                    let dc = CreateCompatibleDC(std::ptr::null_mut());
                    if dc.is_null() {
                        return;
                    }
                    let bmi = BitmapInfoHeader {
                        size: 40,
                        width: w,
                        height: -h,
                        planes: 1,
                        bit_count: 32,
                        compression: 0,
                        size_image: 0,
                        x_ppm: 0,
                        y_ppm: 0,
                        clr_used: 0,
                        clr_important: 0,
                    };
                    let mut bits: *mut c_void = std::ptr::null_mut();
                    let bmp = CreateDIBSection(dc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
                    if bmp.is_null() || bits.is_null() {
                        DeleteDC(dc);
                        return;
                    }
                    let old = SelectObject(dc, bmp);
                    list.push(BlitDib { dc, bmp, old, bits, w, h });
                    idx = Some(list.len() - 1);
                }
            }
            if let Some(i) = idx {
                let dib = &list[i];
                unsafe {
                    std::ptr::copy_nonoverlapping(pixels.as_ptr(), dib.bits as *mut u32, (w as usize) * (h as usize));
                    GdiFlush();
                    let ftn = BlendFunction {
                        blend_op: 0,
                        blend_flags: 0,
                        source_constant_alpha: 255,
                        alpha_format: 1,
                    };
                    AlphaBlend(self.1, x, y, w, h, dib.dc, 0, 0, w, h, ftn);
                }
            }
        });
        prof_add(PROF_ROT, t);
    }
}

impl Drop for G {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                raw::GdipDeleteGraphics(self.0);
            }
        }
    }
}

/// Copies a premultiplied ARGB frame into a cached 32bpp DIB and pushes it to
/// a `WS_EX_LAYERED` window via `UpdateLayeredWindow` (per-pixel alpha).
pub fn present_layered(hwnd: *mut c_void, pixels: &[u32], w: i32, h: i32, x: i32, y: i32) -> bool {
    if hwnd.is_null() || w <= 0 || h <= 0 || pixels.len() < (w as usize) * (h as usize) {
        return false;
    }
    let mut ok = false;
    BLIT_DIBS.with(|cell| {
        let mut list = cell.borrow_mut();
        let mut idx = list.iter().position(|d| d.w == w && d.h == h);
        if idx.is_none() {
            if list.len() >= 8 {
                list.remove(0);
            }
            unsafe {
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                if dc.is_null() {
                    return;
                }
                let bmi = BitmapInfoHeader {
                    size: 40,
                    width: w,
                    height: -h,
                    planes: 1,
                    bit_count: 32,
                    compression: 0,
                    size_image: 0,
                    x_ppm: 0,
                    y_ppm: 0,
                    clr_used: 0,
                    clr_important: 0,
                };
                let mut bits: *mut c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(dc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
                if bmp.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return;
                }
                let old = SelectObject(dc, bmp);
                list.push(BlitDib { dc, bmp, old, bits, w, h });
                idx = Some(list.len() - 1);
            }
        }
        if let Some(i) = idx {
            let dib = &list[i];
            unsafe {
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), dib.bits as *mut u32, (w as usize) * (h as usize));
                GdiFlush();
                let ftn = BlendFunction {
                    blend_op: 0,
                    blend_flags: 0,
                    source_constant_alpha: 255,
                    alpha_format: 1,
                };
                let pt_dst = Point { x, y };
                let sz = Size { cx: w, cy: h };
                let pt_src = Point { x: 0, y: 0 };
                // ULW_ALPHA = 2, AC_SRC_OVER = 0, AC_SRC_ALPHA = 1.
                ok = UpdateLayeredWindow(
                    hwnd,
                    std::ptr::null_mut(),
                    &pt_dst,
                    &sz,
                    dib.dc,
                    &pt_src,
                    0,
                    &ftn,
                    2,
                ) != 0;
            }
        }
    });
    ok
}

fn wide_path(path: &std::path::Path) -> Vec<u16> {
    path.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect()
}

/// Decodes an image file (PNG, JPEG, ...) into a GDI+ bitmap handle.
/// Free it with `dispose_bitmap`.
pub fn load_cover(path: &std::path::Path) -> Option<usize> {
    startup();
    let wide = wide_path(path);
    unsafe {
        let mut bmp: *mut c_void = std::ptr::null_mut();
        if raw::GdipCreateBitmapFromFile(wide.as_ptr(), &mut bmp) != 0 || bmp.is_null() {
            return None;
        }
        Some(bmp as usize)
    }
}

/// Frees a bitmap handle returned by `load_cover`.
pub fn dispose_bitmap(handle: usize) {
    if handle != 0 {
        unsafe {
            raw::GdipDisposeImage(handle as *mut c_void);
        }
    }
}

/// Draws into an off-screen 32-bit DIB of `w`×`h` pixels and saves the result
/// as a PNG file at `dst` (used by the year-review postcard).
pub fn draw_dib_to_png<F: FnOnce(&G)>(w: i32, h: i32, draw_fn: F, dst: &std::path::Path) -> Result<(), String> {
    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_ppm: i32,
        y_ppm: i32,
        clr_used: u32,
        clr_important: u32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateDIBSection(hdc: *mut c_void, bmi: *const BitmapInfoHeader, usage: u32, bits: *mut *mut c_void, section: *mut c_void, offset: u32) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
        fn DeleteObject(obj: *mut c_void) -> i32;
        fn GdiFlush() -> i32;
    }
    if w <= 0 || h <= 0 {
        return Err("некорректный размер открытки".to_string());
    }
    startup();
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return Err("CreateCompatibleDC failed".to_string());
        }
        let bmi = BitmapInfoHeader {
            size: 40,
            width: w,
            height: -h,
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_ppm: 0,
            y_ppm: 0,
            clr_used: 0,
            clr_important: 0,
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            DeleteDC(dc);
            return Err("CreateDIBSection failed".to_string());
        }
        let old = SelectObject(dc, bmp);
        {
            let g = G::from_hdc(dc);
            draw_fn(&g);
        }
        GdiFlush();
        // Build a bottom-up 32-bit BMP file and re-encode it to PNG via GDI+.
        let stride = (w as usize) * 4;
        let src = std::slice::from_raw_parts(bits as *const u8, stride * h as usize);
        let mut file = Vec::with_capacity(54 + stride * h as usize);
        let data_size = (stride * h as usize) as u32;
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&(54 + data_size).to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        file.extend_from_slice(&54u32.to_le_bytes());
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(&w.to_le_bytes());
        file.extend_from_slice(&h.to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&32u16.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        file.extend_from_slice(&data_size.to_le_bytes());
        file.extend_from_slice(&0i32.to_le_bytes());
        file.extend_from_slice(&0i32.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        for row in (0..h as usize).rev() {
            let line = &src[row * stride..(row + 1) * stride];
            for px in line.chunks_exact(4) {
                file.extend_from_slice(&[px[0], px[1], px[2], 0]);
            }
        }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        let tmp = std::env::temp_dir().join(format!("ym-rs-postcard-{}.bmp", std::process::id()));
        std::fs::write(&tmp, &file).map_err(|e| format!("не удалось записать открытку: {e}"))?;
        let res = if let Some(parent) = dst.parent() {
            let _ = std::fs::create_dir_all(parent);
            convert_image_to_png(&tmp, dst)
        } else {
            convert_image_to_png(&tmp, dst)
        };
        let _ = std::fs::remove_file(&tmp);
        res
    }
}

/// Re-encodes any GDI+-supported image (JPEG/PNG/...) at `src` as a PNG at `dst`.
pub fn convert_image_to_png(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    startup();
    let src_w = wide_path(src);
    let dst_w = wide_path(dst);
    unsafe {
        let mut bmp: *mut c_void = std::ptr::null_mut();
        if raw::GdipCreateBitmapFromFile(src_w.as_ptr(), &mut bmp) != 0 || bmp.is_null() {
            return Err("image decode failed".to_string());
        }
        let res = match png_encoder_clsid() {
            Some(clsid) => {
                let st = raw::GdipSaveImageToFile(bmp, dst_w.as_ptr(), clsid.as_ptr(), std::ptr::null_mut());
                if st == 0 {
                    Ok(())
                } else {
                    Err(format!("png encode failed ({st})"))
                }
            }
            None => Err("png encoder not found".to_string()),
        };
        raw::GdipDisposeImage(bmp);
        res
    }
}

/// CLSID of GDI+'s PNG encoder, read from the runtime codec list.
fn png_encoder_clsid() -> Option<[u8; 16]> {
    unsafe {
        let mut num = 0u32;
        let mut size = 0u32;
        if raw::GdipGetImageEncodersSize(&mut num, &mut size) != 0 || num == 0 || size == 0 {
            return None;
        }
        let mut buf: Vec<u8> = vec![0; size as usize];
        if raw::GdipGetImageEncoders(num, size, buf.as_mut_ptr()) != 0 {
            return None;
        }
        // ImageCodecInfo = CLSID(16) + GUID(16) + 5 pointers + 4 DWORDs + 2 pointers.
        let ps = std::mem::size_of::<usize>();
        let stride = 48 + 7 * ps;
        let want: Vec<u16> = "image/png".encode_utf16().collect();
        for i in 0..num as usize {
            let base = i.checked_mul(stride)?;
            if base + stride > buf.len() {
                break;
            }
            let mime_ptr = std::ptr::read_unaligned(buf.as_ptr().add(base + 32 + 4 * ps) as *const *const u16);
            if mime_ptr.is_null() {
                continue;
            }
            let mut len = 0usize;
            while *mime_ptr.add(len) != 0 {
                len += 1;
            }
            let mime = std::slice::from_raw_parts(mime_ptr, len);
            if mime == want.as_slice() {
                let mut out = [0u8; 16];
                out.copy_from_slice(&buf[base..base + 16]);
                return Some(out);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{theme, Rect};
    use std::ffi::c_void;

    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_ppm: i32,
        y_ppm: i32,
        clr_used: u32,
        clr_important: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateDIBSection(hdc: *mut c_void, bmi: *const BitmapInfoHeader, usage: u32, bits: *mut *mut c_void, section: *mut c_void, offset: u32) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
        fn DeleteObject(obj: *mut c_void) -> i32;
        fn GdiFlush() -> i32;
    }

    struct Dib {
        dc: *mut c_void,
        bmp: *mut c_void,
        old: *mut c_void,
        bits: *mut u8,
        w: i32,
        h: i32,
    }

    impl Dib {
        fn new(w: i32, h: i32) -> Dib {
            unsafe {
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                let bmi = BitmapInfoHeader {
                    size: 40,
                    width: w,
                    height: -h,
                    planes: 1,
                    bit_count: 32,
                    compression: 0,
                    size_image: 0,
                    x_ppm: 0,
                    y_ppm: 0,
                    clr_used: 0,
                    clr_important: 0,
                };
                let mut bits: *mut c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(dc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
                let old = SelectObject(dc, bmp);
                Dib { dc, bmp, old, bits: bits as *mut u8, w, h }
            }
        }
        fn rgb(&self, x: i32, y: i32) -> u32 {
            unsafe {
                let p = self.bits.add(((y * self.w + x) * 4) as usize);
                let b = *p as u32;
                let g = *p.add(1) as u32;
                let r = *p.add(2) as u32;
                (r << 16) | (g << 8) | b
            }
        }
        fn any_diff(&self, x0: i32, bg: u32) -> bool {
            (x0..self.w).any(|x| (0..self.h).any(|y| self.rgb(x, y) != bg))
        }
    }

    impl Drop for Dib {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
                DeleteDC(self.dc);
            }
        }
    }

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn font_new_reuses_cached_handles() {
        let a = Font::new(13.0, false);
        let b = Font::new(13.0, false);
        let bold = Font::new(13.0, true);
        let other = Font::new(14.0, false);
        assert_eq!(a.handle(), b.handle(), "same size+weight must share one GDI+ font");
        assert_ne!(a.handle(), bold.handle());
        assert_ne!(a.handle(), other.handle());
    }

    #[test]
    fn rubik_weights_are_embedded_and_written() {
        assert!(UI_FONT_REGULAR_BYTES.len() > 1000);
        assert!(UI_FONT_SEMIBOLD_BYTES.len() > 1000);
        assert!(UI_FONT_BOLD_BYTES.len() > 1000);
        assert_ne!(UI_FONT_REGULAR_BYTES.len(), UI_FONT_SEMIBOLD_BYTES.len());
        assert_ne!(UI_FONT_SEMIBOLD_BYTES.len(), UI_FONT_BOLD_BYTES.len());
        let regular = ensure_ui_font_file().expect("regular font must be written");
        assert!(regular.exists());
        assert!(regular.ends_with("Rubik-Regular.ttf"));
        // Three distinct faces: regular body, semibold small labels, bold headings.
        let body = Font::new(12.0, false);
        let label = Font::new(12.0, true);
        let heading = Font::new(24.0, true);
        assert!(!body.handle().is_null() && !label.handle().is_null() && !heading.handle().is_null());
        assert_ne!(body.handle(), label.handle());
    }

    #[test]
    fn rounded_rect_and_text_draw_into_dib() {
        let dib = Dib::new(80, 40);
        startup();
        {
            let g = G::from_hdc(dib.dc);
            g.fill_rect(rect(0, 0, 80, 40), theme::BG);
            g.fill_round(rect(4, 4, 32, 32), 8.0, theme::ACCENT);
            let f = Font::new(12.0, false);
            g.text("Привет, мир! 🎵", &f, rect(30, 4, 50, 32), theme::TEXT, TextFlags::ELLIPSIS | TextFlags::VCENTER);
        }
        unsafe {
            GdiFlush();
        }
        assert_eq!(dib.rgb(0, 0), theme::BG & 0xFFFFFF);
        assert_eq!(dib.rgb(20, 20), theme::ACCENT & 0xFFFFFF);
        assert!(dib.any_diff(30, theme::BG & 0xFFFFFF), "text should paint pixels in the right half");
    }

    #[test]
    fn text_draw_handles_long_emoji_and_cjk() {
        let dib = Dib::new(120, 30);
        startup();
        let long = "Очень длинное название 🎵🎶 世界 ".repeat(20);
        {
            let g = G::from_hdc(dib.dc);
            g.fill_rect(rect(0, 0, 120, 30), theme::BG);
            let f = Font::new(12.0, false);
            g.text(&long, &f, rect(0, 0, 120, 30), theme::TEXT, TextFlags::ELLIPSIS);
        }
        unsafe {
            GdiFlush();
        }
        assert!(dib.any_diff(0, theme::BG & 0xFFFFFF), "clipped long text should still paint");
    }

    #[test]
    fn measure_text_reports_width_and_height() {
        let dib = Dib::new(64, 32);
        startup();
        let g = G::from_hdc(dib.dc);
        let f = Font::new(16.0, false);
        assert_eq!(g.measure_text("", &f), (0.0, 0.0));
        let (wa, ha) = g.measure_text("a", &f);
        let (w4, h4) = g.measure_text("aaaa", &f);
        assert!(wa > 0.0 && ha > 0.0, "single char must have a size");
        assert!(w4 > wa, "four letters must be wider than one");
        assert!(h4 > 0.0);
    }

    /// 4x4 24-bit BMP: left half red, right half green (rows bottom-up).
    fn sample_bmp() -> Vec<u8> {
        let pixel_data = 4 * 12u32; // 4 rows * 4 px * 3 bytes (already 4-byte aligned)
        let file_size = 54 + pixel_data;
        let mut b = Vec::new();
        b.extend_from_slice(b"BM");
        b.extend_from_slice(&file_size.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&54u32.to_le_bytes());
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&4i32.to_le_bytes());
        b.extend_from_slice(&4i32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&24u16.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&pixel_data.to_le_bytes());
        b.extend_from_slice(&[0u8; 16]);
        for _ in 0..4 {
            // BGR: red = [0,0,255], green = [0,255,0]
            b.extend_from_slice(&[0, 0, 255, 0, 0, 255, 0, 255, 0, 0, 255, 0]);
        }
        b
    }

    #[test]
    fn png_roundtrip_and_rounded_image_draw() {
        let dir = std::env::temp_dir().join(format!("ymrs_draw_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.bmp");
        let dst = dir.join("out.png");
        std::fs::write(&src, sample_bmp()).unwrap();
        let _ = std::fs::remove_file(&dst);

        convert_image_to_png(&src, &dst).expect("bmp should transcode to png");
        let bytes = std::fs::read(&dst).unwrap();
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']), "output must be a PNG");

        let handle = load_cover(&dst).expect("png should decode");
        let dib = Dib::new(16, 16);
        {
            let g = G::from_hdc(dib.dc);
            g.fill_rect(rect(0, 0, 16, 16), theme::BG);
            // Rounded draw at 2x scale: corners stay background, centre gets red/green.
            g.draw_image_round(handle as *mut c_void, rect(0, 0, 16, 16), 6.0);
        }
        unsafe {
            GdiFlush();
        }
        dispose_bitmap(handle);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(dib.rgb(0, 0), theme::BG & 0xFFFFFF, "rounded corner must stay background");
        let left = dib.rgb(4, 8);
        let right = dib.rgb(11, 8);
        assert!((left >> 16) & 0xFF > 180 && left & 0xFF < 80, "left half should be red, got {left:06x}");
        assert!((right >> 8) & 0xFF > 120 && (right >> 16) & 0xFF < 80, "right half should be green, got {right:06x}");
    }

    #[test]
    fn draw_dib_to_png_writes_a_valid_png() {
        let dir = std::env::temp_dir().join(format!("ymrs_postcard_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dst = dir.join("card.png");
        let _ = std::fs::remove_file(&dst);
        draw_dib_to_png(64, 48, |g| {
            g.fill_rect(rect(0, 0, 64, 48), theme::ACCENT);
            g.fill_round(rect(8, 8, 24, 24), 6.0, theme::BG);
        }, &dst)
        .expect("postcard should be written");
        let bytes = std::fs::read(&dst).unwrap();
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']), "output must be a PNG");
        assert!(bytes.len() > 100);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
