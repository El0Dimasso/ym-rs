//! Слой снега: отдельное прозрачное click-through окно поверх главного.
//! Owned-окно главного окна (родитель в CreateWindowExW): всегда выше владельца,
//! скрывается при сворачивании/скрытии владельца, уничтожается вместе с ним,
//! НЕ topmost над чужими приложениями.

use super::*;

pub const SNOW_CLASS: &str = "ym_rs_snow";
/// Кадр снега ~30 fps (33 мс): медленные снежинки на 60 fps не нуждаются.
pub const SNOW_FRAME_MS: u64 = 33;

const WM_NCHITTEST: u32 = 0x0084;
const WM_MOUSEACTIVATE: u32 = 0x0021;

/// Создаёт скрытое слоёное окно-владельца `owner` (показывается через ShowWindow
/// в `App::snow_step`, когда снег активен).
pub unsafe fn create_snow_window(owner: HWND) -> HWND {
    let hinst = GetModuleHandleW(ptr::null());
    let cls = wide(SNOW_CLASS);
    let title = wide("ym-rs snow");
    // WS_EX_LAYERED (0x80000) | WS_EX_TRANSPARENT (0x20) | WS_EX_TOOLWINDOW (0x80) | WS_EX_NOACTIVATE (0x0800_0000)
    let ex = 0x0808_00A0;
    CreateWindowExW(
        ex,
        cls.as_ptr(),
        title.as_ptr(),
        0x8000_0000, // WS_POPUP; без WS_VISIBLE — окно создаётся скрытым
        0,
        0,
        1,
        1,
        owner, // владелец: owned-окно над главным окном
        ptr::null_mut(),
        hinst,
        ptr::null_mut(),
    )
}

pub unsafe extern "system" fn snow_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            // Слоёное окно обновляется только через UpdateLayeredWindow;
            // BeginPaint нужен лишь чтобы подтвердить перерисовку очереди.
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_NCHITTEST => -1,    // HTTRANSPARENT: клики сквозь снег
        WM_MOUSEACTIVATE => 3, // MA_NOACTIVATE
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Рисует текущий кадр снега в `app.snow_pixels` и отправляет его в слоёное окно
/// (`UpdateLayeredWindow` с per-pixel alpha, заодно двигает окно в (pt.x, pt.y)).
pub fn present_snow(app: &mut App, main_hwnd: HWND) {
    if app.snow_hwnd.is_null() {
        return;
    }
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        if GetClientRect(main_hwnd, &mut rc) == 0 {
            return;
        }
    }
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    if w <= 0 || h <= 0 {
        return;
    }
    let mut pt = POINT { x: 0, y: 0 };
    unsafe {
        ClientToScreen(main_hwnd, &mut pt);
    }
    let scale = app.dpi as f32 / 96.0;
    let (w_dp, h_dp) = (w as f32 / scale, h as f32 / scale);
    if app.snow_w != w || app.snow_h != h {
        app.snow_w = w;
        app.snow_h = h;
        app.snow_pixels.clear();
        app.snow_pixels.resize((w as usize) * (h as usize), 0);
        app.snow.resize(w_dp, h_dp);
    }
    for p in app.snow_pixels.iter_mut() {
        *p = 0; // прозрачный фон
    }
    let t = app.snow.time();
    let snow = &app.snow;
    let pixels = &mut app.snow_pixels;
    let _ = draw::with_argb_surface(pixels, w, h, |g| {
        for f in snow.flakes() {
            // лёгкое мерцание 0.78..1.0
            let tw = 0.78 + 0.22 * (t * f.twinkle_freq + f.phase).sin();
            let a = (f.alpha * tw).clamp(0.0, 1.0);
            let cx = f.x * scale;
            let cy = f.y * scale;
            let r = (f.r * scale).max(0.7);
            // мягкий ореол (холодный белый, ~28 % альфы)
            let hr = r * 1.55;
            let halo = (((a * 0.28 * 255.0).round() as u32) << 24) | 0x00E8_F4FF;
            g.fill_ellipse(
                Rect::new(
                    (cx - hr).round() as i32,
                    (cy - hr).round() as i32,
                    (hr * 2.0).round() as i32,
                    (hr * 2.0).round() as i32,
                ),
                halo,
            );
            // ядро снежинки
            let core = (((a * 255.0).round() as u32) << 24) | 0x00FF_FFFF;
            g.fill_ellipse(
                Rect::new(
                    (cx - r).round() as i32,
                    (cy - r).round() as i32,
                    (r * 2.0).round() as i32,
                    (r * 2.0).round() as i32,
                ),
                core,
            );
        }
    });
    draw::present_layered(app.snow_hwnd, &app.snow_pixels, w, h, pt.x, pt.y);
}
