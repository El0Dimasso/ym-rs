//! Ignored micro-benchmark for GDI+ primitives (backbuffer DDB vs DIB section).
//! Run with:
//!   cargo test --release --test draw_bench -- --ignored --nocapture --test-threads=1
use std::ffi::c_void;
use std::time::Instant;

use ym_rs::ui::draw::{free_surface, render_surface, Font, G, TextFlags};
use ym_rs::ui::Rect;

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

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn CreateCompatibleBitmap(hdc: *mut c_void, w: i32, h: i32) -> *mut c_void;
    fn CreateDIBSection(
        hdc: *mut c_void,
        bmi: *const BitmapInfoHeader,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn SelectObject(dc: *mut c_void, obj: *mut c_void) -> *mut c_void;
    fn DeleteObject(obj: *mut c_void) -> i32;
    fn DeleteDC(dc: *mut c_void) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn GetDC(hwnd: *mut c_void) -> *mut c_void;
    fn ReleaseDC(hwnd: *mut c_void, dc: *mut c_void) -> i32;
}

struct Buf {
    dc: *mut c_void,
    bmp: *mut c_void,
    old: *mut c_void,
    bits: *mut c_void,
}

impl Drop for Buf {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

fn make_ddb(w: i32, h: i32) -> Buf {
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        ReleaseDC(std::ptr::null_mut(), screen);
        let old = SelectObject(dc, bmp);
        Buf { dc, bmp, old, bits: std::ptr::null_mut() }
    }
}

fn make_dib(w: i32, h: i32) -> Buf {
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmi = BitmapInfoHeader {
            bi_size: 40,
            bi_width: w,
            bi_height: -h,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            bi_size_image: 0,
            bi_x_pels: 0,
            bi_y_pels: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(screen, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
        ReleaseDC(std::ptr::null_mut(), screen);
        let old = SelectObject(dc, bmp);
        Buf { dc, bmp, old, bits }
    }
}

fn time<F: FnMut()>(name: &str, n: u32, mut f: F) {
    // warmup
    for _ in 0..3 {
        f();
    }
    let t = Instant::now();
    for _ in 0..n {
        f();
    }
    let us = t.elapsed().as_secs_f64() * 1e6 / n as f64;
    println!("{name:45} {us:9.1} us/call");
}

fn run(label: &str, dc: *mut c_void) {
    let g = G::from_hdc(dc);
    if !g.is_valid() {
        println!("{label}: invalid G");
        return;
    }
    let big = render_surface(1200, 84, |sg| sg.fill_rect(Rect::new(0, 0, 1200, 84), 0xFF151518));
    let small = render_surface(160, 20, |sg| sg.fill_rect(Rect::new(0, 0, 160, 20), 0x80FFAA00));
    let icon = render_surface(16, 16, |sg| sg.fill_rect(Rect::new(2, 2, 12, 12), 0xFFFFFFFF));
    let cover = render_surface(84, 84, |sg| sg.fill_rect(Rect::new(0, 0, 84, 84), 0xFF3366CC));
    let font = Font::new(13.0, false);
    let font_big = Font::new(24.0, true);

    println!("--- {label} ---");
    time("fill_rect 1000x600", 30, || g.fill_rect(Rect::new(0, 0, 1000, 600), 0xFF0E0E10));
    time("fill_round 200x40 r8", 100, || g.fill_round(Rect::new(10, 10, 200, 40), 8.0, 0xFF1E1E23));
    time("fill_round 44x44 r22", 100, || g.fill_round(Rect::new(10, 10, 44, 44), 22.0, 0xFFFF8A8A));
    time("fill_ellipse 44x44", 100, || g.fill_ellipse(Rect::new(10, 10, 44, 44), 0xFFFF8A8A));
    time("fill_gradient 1000x600 v", 10, || g.fill_gradient(Rect::new(0, 0, 1000, 600), 0.0, 0xFF1A1A1E, 0xFF0E0E10, true));
    time("draw_surface 1200x84", 50, || g.draw_surface(big, Rect::new(0, 600, 1200, 84)));
    time("draw_surface 160x20", 200, || g.draw_surface(small, Rect::new(100, 100, 160, 20)));
    time("draw_surface 16x16", 200, || g.draw_surface(icon, Rect::new(100, 100, 16, 16)));
    time("draw_surface 84x84 (cover surf)", 100, || g.draw_surface(cover, Rect::new(20, 300, 84, 84)));
    time("text cached 160x20 (sub, regular)", 200, || g.text("Исполнитель — название", &font, Rect::new(100, 100, 160, 20), 0xFFAEAEB9, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS));
    time("text cached 400x32 (title, bold)", 200, || g.text("Очень длинное название песни", &font_big, Rect::new(100, 100, 400, 32), 0xFFFFFFFF, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS));
    time("text cached 160x20 again", 200, || g.text("Исполнитель — название", &font, Rect::new(100, 100, 160, 20), 0xFFAEAEB9, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS));

    free_surface(big);
    free_surface(small);
    free_surface(icon);
    free_surface(cover);
}

#[test]
#[ignore]
fn draw_bench() {
    for (label, dib) in [("DDB (CreateCompatibleBitmap)", false), ("DIB 32bpp", true)] {
        let b = if dib { make_dib(1280, 800) } else { make_ddb(1280, 800) };
        run(label, b.dc);
    }
}
