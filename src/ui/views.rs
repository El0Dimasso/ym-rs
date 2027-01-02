//! Painting of the app chrome (sidebar, top bar, player) and screen placeholders.

use crate::api;
use super::anim;
use super::draw::{self, Font, G, TextFlags};
use crate::rewards;
use super::icons::{self, Icon};
use super::input;
use super::sound_page;
use super::theme::{self, s};
use super::tonearm_fx;
use super::viz;
use super::widgets::{self, Hit, HoverGroup, Layout};
use super::{now_ms, App, Rect, TextFocus, View, COL_TAB_ALBUMS, COL_TAB_ARTISTS, COL_TAB_OVERVIEW, COL_TAB_TRACKS};

fn sf(px: i32, dpi: u32) -> f32 {
    (px as f64 * dpi as f64 / 96.0) as f32
}

/// «1 трек», «2 трека», «5 треков», «11 треков», «21 трек».
fn tracks_word(n: usize) -> String {
    let d = n % 100;
    let w = if (11..=14).contains(&d) {
        "треков"
    } else {
        match n % 10 {
            1 => "трек",
            2..=4 => "трека",
            _ => "треков",
        }
    };
    format!("{n} {w}")
}

/// Подписи треков, которые подобрало радио-продолжение («Моя волна»).
const RADIO_BADGE: &str = "Моя волна";
const RADIO_SEP: &str = "Дальше — сгенерировано «Моей волной»";

/// Screen-space rectangle of a playing track row's equalizer, remembered while
/// painting so 60 fps ticks can redraw just that patch of the back buffer.
#[derive(Clone, Copy, Debug)]
pub struct EqMark {
    pub row: Rect,
    pub clip: Rect,
}

/// Paints a whole frame and rebuilds `app.hits`.
pub fn paint(app: &mut App, g: &G) {
    app.hits.clear();
    app.eq_marks.clear();
    let l = app.current_layout();
    let perf = app.perf;
    let t0 = if perf { Some(std::time::Instant::now()) } else { None };
    if perf {
        super::draw::prof_reset();
    }
    let vinyl_overlay = app.vinyl_open || app.vinyl_t > 0.001;
    if !vinyl_overlay {
        g.fill_rect(Rect::new(0, 0, app.width, app.height), theme::BG);
    }
    if app.login.is_some() {
        let dpi = app.dpi;
        paint_login(app, g, dpi);
        return;
    }
    if vinyl_overlay {
        paint_vinyl_overlay(app, g, &l);
        if app.tonearm_catalog_open || app.tonearm_catalog_t > 0.001 {
            paint_tonearm_catalog(app, g);
        }
        if perf {
            super::perf_log(
                app,
                &format!("  vinyl paint={}{}", (std::time::Instant::now() - t0.unwrap_or_else(std::time::Instant::now)).as_micros(), super::draw::prof_report()),
            );
        }
        return;
    }
    if g.is_valid() {
        paint_sidebar(app, g, &l);
        let t1 = if perf { Some(std::time::Instant::now()) } else { None };
        paint_topbar(app, g, &l);
        let t2 = if perf { Some(std::time::Instant::now()) } else { None };
        paint_content(app, g, &l);
        let t3 = if perf { Some(std::time::Instant::now()) } else { None };
        paint_player(app, g, &l);
        let t4 = if perf { Some(std::time::Instant::now()) } else { None };
        if queue_overlay_visible(app) {
            paint_queue_panel(app, g, &l);
        }
        if app.update.modal() {
            paint_update_overlay(app, g);
        }
        let t5 = if perf { Some(std::time::Instant::now()) } else { None };
        if perf {
            let (t0, t1, t2, t3, t4, t5) = (t0.unwrap(), t1.unwrap(), t2.unwrap(), t3.unwrap(), t4.unwrap(), t5.unwrap());
            super::perf_log(
                app,
                &format!(
                    "  {:?} side={} top={} content={} player={} queue={} net={}{}",
                    app.view,
                    (t1 - t0).as_micros(),
                    (t2 - t1).as_micros(),
                    (t3 - t2).as_micros(),
                    (t4 - t3).as_micros(),
                    (t5 - t4).as_micros(),
                    (t5 - t0).as_micros(),
                    super::draw::prof_report()
                ),
            );
        }
    }
}

/// Queue is a local overlay inside content: it must be repainted both in full
/// frames and in partial content repaints while visible.
pub(crate) fn queue_overlay_shown(open: bool, t: f32) -> bool {
    open || t > 0.001
}

fn queue_overlay_visible(app: &App) -> bool {
    queue_overlay_shown(app.queue_open, app.queue_t)
}

/// Repaints only the scrollable content area into the existing back buffer
/// (smooth-scroll frames), keeping sidebar, top bar and player pixels and hits.
pub fn paint_content_only(app: &mut App, g: &G, l: &Layout) {
    app.hits.retain_outside(l.content);
    g.clip(l.content);
    paint_content(app, g, l);
    if queue_overlay_visible(app) {
        paint_queue_panel(app, g, l);
    }
    g.reset_clip();
}

/// Part of the sidebar actually visible above the player bar.
pub fn sidebar_visible_rect(l: &Layout) -> Rect {
    let sb = l.sidebar;
    Rect::new(sb.x, sb.y, sb.w, (l.player.y - sb.y).clamp(0, sb.h))
}

/// Repaints only the sidebar and top bar (hover fades on navigation chrome)
/// without touching content or player pixels in the back buffer.
pub fn paint_chrome_only(app: &mut App, g: &G, l: &Layout) {
    app.hits
        .retain(|h| !(widgets::is_sidebar_hit(h) || widgets::is_topbar_hit(h)));
    let sb = sidebar_visible_rect(l);
    g.clip(sb);
    paint_sidebar(app, g, l);
    g.reset_clip();
    g.clip(l.topbar);
    paint_topbar(app, g, l);
    g.reset_clip();
}

/// Content area plus player bar: scroll frames while something is playing, so
/// the equalizer bars in the player keep animating.
pub fn paint_content_and_player(app: &mut App, g: &G, l: &Layout) {
    paint_content_only(app, g, l);
    paint_player_only(app, g, l.player, l);
}

/// Repaints only the player bar into the existing back buffer and keeps the
/// non-player hit zones (used for animation ticks instead of a full frame).
pub fn paint_player_only(app: &mut App, g: &G, player_rect: Rect, l: &Layout) {
    app.hits.retain(|h| !widgets::is_player_hit(h));
    g.clip(player_rect);
    paint_player(app, g, l);
    g.reset_clip();
}

/// Three equalizer bars centred in `area`, up to `max_h` pixels tall.
/// Bars follow the real sound captured from the default playback device
/// (WASAPI loopback); a synthetic wave is used only when loopback is missing.
fn eq_bars(g: &G, area: Rect, dpi: u32, now: u128, max_h: i32, color: u32) {
    // The loopback thread stamps updates with its own monotonic clock; using
    // the wall-clock `now` here always failed the freshness check.
    let live = crate::audio_eq::bands(crate::audio_eq::now_ms());
    let now = now as u64;
    let bw = s(3, dpi).max(2);
    let gap = s(2, dpi);
    let total = bw * 3 + gap * 2;
    let x0 = area.x + (area.w - total) / 2;
    let base = area.y + (area.h + max_h) / 2;
    let min_h = s(3, dpi).max(2);
    for i in 0..3 {
        let level = match live {
            Some(b) => b[i].clamp(0.0, 1.0),
            None => anim::eq_bar(now, i as u32),
        };
        // Ease so tiny energy still gives a visible wobble and peaks reach max_h.
        let shaped = (level.sqrt() * 1.04).clamp(0.0, 1.0);
        let h = ((shaped * max_h as f32) as i32).max(min_h);
        g.fill_round(Rect::new(x0 + i as i32 * (bw + gap), base - h, bw, h), bw as f32 / 2.0, color);
    }
}

/// Decoded cover image for `cover_uri` drawn into `r` clipped to a rounded
/// rect of `radius_px` device pixels. Returns false when the image is not
/// available yet (the caller draws a placeholder).
struct CoverSurfaces {
    /// (uri, w, h, radius bits, pre-rendered surface) in least-recently-used order.
    entries: Vec<(String, i32, i32, u32, *mut std::ffi::c_void)>,
}

thread_local! {
    static COVER_SURFACES: std::cell::RefCell<CoverSurfaces> =
        std::cell::RefCell::new(CoverSurfaces { entries: Vec::new() });
}

const COVER_SURFACE_CAP: usize = 96;

/// Circular cover label pixels (premultiplied ARGB) for the vinyl overlay;
/// rendered once per track and then rotated in software every frame.
struct VinylLabel {
    uri: String,
    px: i32,
    pixels: Vec<u32>,
}

thread_local! {
    static VINYL_LABEL: std::cell::RefCell<Option<VinylLabel>> =
        std::cell::RefCell::new(None);
    static VINYL_ROT: std::cell::RefCell<Vec<u32>> = std::cell::RefCell::new(Vec::new());
    static VINYL_ROT_KEY: std::cell::RefCell<Option<(String, i32, i32, u32)>> =
        std::cell::RefCell::new(None);
}

/// Same clockwise rotation as [`rotate_label`], specialised for the disc
/// relief: only pixels inside the visible circle are sampled (about 22% fewer
/// than the whole square), the hot loop uses unchecked interior loads and the
/// square buffer is reused between frames. The circle `radius` is in pixels.
fn rotate_label_disc(src: &[u32], dim: i32, radius: f32, dst: &mut Vec<u32>, deg: f32) {
    let d = dim.max(0) as usize;
    let len = d * d;
    if dst.len() != len {
        dst.clear();
        dst.resize(len, 0);
    }
    if d == 0 || src.len() < len {
        dst.fill(0);
        return;
    }
    let (sin, cos) = (deg as f64).to_radians().sin_cos();
    let c = dim as f64 * 0.5;
    let du = (cos * 65536.0).round() as i32;
    let dv = (-sin * 65536.0).round() as i32;
    let r_lim = (radius as f64 + 1.0).min(c);
    let r2 = r_lim * r_lim;
    for y in 0..d {
        let dy = y as f64 + 0.5 - c;
        let dy2 = dy * dy;
        if dy2 >= r2 {
            continue;
        }
        let hw = (r2 - dy2).sqrt();
        let x0 = ((c - hw - 0.5).ceil() as i32).clamp(0, dim) as usize;
        let x1 = ((c + hw - 0.5).floor() as i32).clamp(0, dim) as usize;
        if x0 >= x1 {
            continue;
        }
        let dx0 = x0 as f64 + 0.5 - c;
        let mut u = ((dx0 * cos + dy * sin + c - 0.5) * 65536.0).round() as i32;
        let mut v = ((-dx0 * sin + dy * cos + c - 0.5) * 65536.0).round() as i32;
        let row = y * d;
        for x in x0..x1 {
            let xi = (u >> 16) as i32;
            let yi = (v >> 16) as i32;
            let out = if xi >= 0 && yi >= 0 && xi + 1 < dim && yi + 1 < dim {
                let fx = ((u >> 8) & 0xFF) as u32;
                let fy = ((v >> 8) & 0xFF) as u32;
                let r0 = yi as usize * d + xi as usize;
                unsafe {
                    let p00 = *src.get_unchecked(r0);
                    let p10 = *src.get_unchecked(r0 + 1);
                    let p01 = *src.get_unchecked(r0 + d);
                    let p11 = *src.get_unchecked(r0 + d + 1);
                    let top = lerp_argb8(p00, p10, fx);
                    let bot = lerp_argb8(p01, p11, fx);
                    lerp_argb8(top, bot, fy)
                }
            } else {
                0
            };
            unsafe {
                *dst.get_unchecked_mut(row + x) = out;
            }
            u += du;
            v += dv;
        }
    }
}

/// Fixed-point 8-bit bilinear interpolation of two packed premultiplied ARGB
/// pixels (w in 0..=256), done on two 16-bit lane pairs for speed.
#[inline(always)]
fn lerp_argb8(a: u32, b: u32, w: u32) -> u32 {
    let iw = 256 - w;
    let al = a & 0x00FF00FF;
    let bl = b & 0x00FF00FF;
    let ah = (a >> 8) & 0x00FF00FF;
    let bh = (b >> 8) & 0x00FF00FF;
    let lo = (((al * iw) + (bl * w)) >> 8) & 0x00FF00FF;
    let hi = (((ah * iw) + (bh * w)) >> 8) & 0x00FF00FF;
    lo | (hi << 8)
}

/// Rotates the label circle by `deg` degrees (clockwise, as GDI+) into `dst`
/// using fixed-point bilinear filtering of premultiplied ARGB pixels.
fn rotate_label(src: &[u32], sw: i32, sh: i32, dst: &mut Vec<u32>, dw: i32, dh: i32, deg: f32) {
    let w = dw.max(0) as usize;
    let h = dh.max(0) as usize;
    dst.resize(w * h, 0);
    if sw <= 0 || sh <= 0 || w == 0 || h == 0 || src.len() < (sw as usize) * (sh as usize) {
        dst.fill(0);
        return;
    }
    let (sin, cos) = (deg as f64).to_radians().sin_cos();
    let scx = sw as f64 * 0.5;
    let scy = sh as f64 * 0.5;
    let dcx = dw as f64 * 0.5;
    let dcy = dh as f64 * 0.5;
    let kx = sw as f64 / dw as f64;
    let ky = sh as f64 / dh as f64;
    let swu = sw as usize;
    let du = (cos / kx * 65536.0).round() as i64;
    let dv = (-sin / ky * 65536.0).round() as i64;
    let dx0 = 0.5 - dcx;
    for y in 0..h {
        let dy = y as f64 + 0.5 - dcy;
        let mut u = (((dx0 * cos + dy * sin) / kx + scx - 0.5) * 65536.0).round() as i64;
        let mut v = (((-dx0 * sin + dy * cos) / ky + scy - 0.5) * 65536.0).round() as i64;
        let row = y * w;
        for x in 0..w {
            let xi = (u >> 16) as i32;
            let yi = (v >> 16) as i32;
            let fx = ((u >> 8) & 0xFF) as u32;
            let fy = ((v >> 8) & 0xFF) as u32;
            if xi >= 0 && yi >= 0 && xi + 1 < sw && yi + 1 < sh {
                let r0 = yi as usize * swu + xi as usize;
                let r1 = r0 + swu;
                let top = lerp_argb8(src[r0], src[r0 + 1], fx);
                let bot = lerp_argb8(src[r1], src[r1 + 1], fx);
                dst[row + x] = lerp_argb8(top, bot, fy);
            } else {
                let pix = |xx: i32, yy: i32| -> u32 {
                    if xx < 0 || yy < 0 || xx >= sw || yy >= sh {
                        0
                    } else {
                        src[yy as usize * swu + xx as usize]
                    }
                };
                let top = lerp_argb8(pix(xi, yi), pix(xi + 1, yi), fx);
                let bot = lerp_argb8(pix(xi, yi + 1), pix(xi + 1, yi + 1), fx);
                dst[row + x] = lerp_argb8(top, bot, fy);
            }
            u += du;
            v += dv;
        }
    }
}

/// Cached static vinyl artwork (soft shadow + procedural relief with butterfly
/// sheen, grooves, track gaps, label shadow, seam and rim bevel) keyed by the
/// centre, radius and DPI. Regenerating ~270k pixels every frame would be
/// wasteful; after the opening animation settles the surface is a cache hit.
struct VinylDiscSurface {
    key: (i32, i32, i32, u32),
    relief: std::sync::Arc<Vec<u32>>,
    half: i32,
    shadow: std::sync::Arc<Vec<u32>>,
    shadow_half: i32,
}

/// Rotated copy of the relief for one (surface, angle) pair: while the angle
/// does not change (paused, hover-only repaints) the rotation is reused.
struct VinylDiscRot {
    key: (i32, i32, i32, u32),
    pixels: Vec<u32>,
}

thread_local! {
    static VINYL_DISC: std::cell::RefCell<Option<VinylDiscSurface>> =
        std::cell::RefCell::new(None);
    static VINYL_DISC_ROT: std::cell::RefCell<Option<VinylDiscRot>> =
        std::cell::RefCell::new(None);
}

/// Smooth 0..1 ramp on `[e0, e1]` (e0 < e1).
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Brightness (r, g, b; may exceed 255 before packing) of the record at the
/// point `(x, y)` relative to the disc centre, disc radius `r`. `rr = d / r`:
///  • 0..0.62 is covered by the label; 0.62..0.652 carries the label's soft
///    cast shadow; 0.652..0.962 is the grooved playing area split into four
///    tracks by quiet gaps; 0.955..1.0 is the smooth run-out and rim;
///  • anisotropic sheen: two opposite lobes along the −135° ↔ +45° axis
///    (cos²(θ − φ) = (x + y)² / (2d²), so no atan2 is needed) plus a narrow
///    hot glint on the same axis, both fading out over run-out and run-in;
///  • grooves: dense fine rings (spacing ≥ 2 px, slight phase wobble) plus a
///    slower modulation, lit by a wider lobe of the same sheen axis;
///  • seam + bevel rim: the rim catches light on the top-left side.
fn vinyl_disc_color(x: f32, y: f32, r: f32) -> (f32, f32, f32) {
    use std::f32::consts::TAU;
    let d = (x * x + y * y).sqrt();
    let rr = d / r;
    // cos(θ − φ) for φ = −135°: −(x + y) / (√2 · d); lobe = cos²(θ − φ).
    let ca = if d > 1e-4 { -(x + y) * std::f32::consts::FRAC_1_SQRT_2 / d } else { 0.0 };
    let lobe = ca * ca;
    let wedge = lobe * lobe; // lobe²
    let hot = {
        let l2 = wedge * wedge; // lobe⁴
        let l4 = l2 * l2;       // lobe⁸
        let l8 = l4 * l4;       // lobe¹⁶
        l8 * l2                 // lobe²⁰
    };
    let sheen_rad = smoothstep(0.40, 0.58, rr) * (1.0 - smoothstep(0.90, 0.985, rr));
    // Black vinyl, slightly lifted in the playing area.
    let lift = smoothstep(0.62, 0.80, rr) * (1.0 - smoothstep(0.90, 1.0, rr));
    let (mut cr, mut cg, mut cb) = (11.0 + 4.0 * lift, 11.0 + 4.0 * lift, 14.0 + 5.0 * lift);
    // Butterfly sheen + narrow glint.
    let sh = wedge * sheen_rad;
    cr += 62.0 * sh;
    cg += 68.0 * sh;
    cb += 82.0 * sh;
    let ht = hot * sheen_rad;
    cr += 96.0 * ht;
    cg += 102.0 * ht;
    cb += 116.0 * ht;
    // Grooved playing area: rings modulated per track, 4 quiet gaps.
    if rr > 0.652 && rr < 0.962 {
        let zone = smoothstep(0.658, 0.672, rr) * (1.0 - smoothstep(0.944, 0.956, rr));
        let gaps = [(0.712f32, 0.722f32), (0.781, 0.790), (0.847, 0.855), (0.904, 0.910)];
        let mut gap = 0.0f32;
        for &(a, b) in gaps.iter() {
            gap = gap.max(
                smoothstep(a - 0.0035, a + 0.0015, rr) * (1.0 - smoothstep(b - 0.0015, b + 0.0035, rr)),
            );
        }
        let env = zone * (1.0 - 0.90 * gap);
        if env > 0.002 {
            let track_amp = if rr >= 0.722 && rr < 0.790 {
                0.84
            } else if rr >= 0.790 && rr < 0.855 {
                1.10
            } else if rr >= 0.855 && rr < 0.910 {
                0.90
            } else if rr >= 0.910 {
                1.04
            } else {
                1.0
            };
            let spacing = (r / 128.0).max(2.0);
            let wob = 0.38 * (rr * 29.0).sin() + 0.18 * (rr * 71.0 + 1.1).sin();
            let ring = (TAU * d / spacing + wob).sin();
            let ring_slow = (TAU * d / (spacing * 2.7) + 1.3 + 0.4 * (rr * 17.0).sin()).sin();
            let groove = env * track_amp * (0.60 * ring + 0.40 * ring_slow);
            let gl = groove * (0.35 + 0.65 * lobe);
            if gl > 0.0 {
                cr += 120.0 * gl;
                cg += 128.0 * gl;
                cb += 148.0 * gl;
            } else {
                let k = 1.0 - 0.42 * (-gl);
                cr *= k;
                cg *= k;
                cb *= k;
            }
        }
    }
    // Soft shadow cast by the raised centre label.
    if rr > 0.60 && rr < 0.652 {
        let k = 0.55 + 0.45 * smoothstep(0.620, 0.652, rr);
        cr *= k;
        cg *= k;
        cb *= k;
    }
    // Dark seam before the rim + light-catching bevel on the rim itself.
    let seam = smoothstep(0.970, 0.977, rr) * (1.0 - smoothstep(0.979, 0.986, rr));
    let rim = smoothstep(0.981, 0.991, rr);
    let rim_k = rim * (0.12 + 0.33 * (0.5 + 0.5 * ca));
    let seam_k = 1.0 - 0.5 * seam;
    (
        cr * seam_k + 140.0 * rim_k,
        cg * seam_k + 148.0 * rim_k,
        cb * seam_k + 170.0 * rim_k,
    )
}

/// Procedural record artwork as premultiplied ARGB (0xAARRGGBB) pixels of a
/// `2·half × 2·half` square with the disc centred in it, plus `half`.
/// Relief only (no drop shadow): the shadow stays still while the record spins.
/// Includes an anti-aliased disc edge (alpha ramp over `r − d + 0.5`) and ±0.9 dither.
fn vinyl_disc_pixels(r: f32, dpi: u32) -> (Vec<u32>, i32) {
    let _ = dpi;
    let half = r.ceil() as i32 + 1;
    let dim = half * 2;
    let mut pixels = vec![0u32; (dim * dim) as usize];
    for iy in 0..dim {
        for ix in 0..dim {
            let x = ix as f32 + 0.5 - half as f32;
            let y = iy as f32 + 0.5 - half as f32;
            let d = (x * x + y * y).sqrt();
            if d > r + 1.5 {
                continue;
            }
            let idx = (iy * dim + ix) as usize;
            let (mut cr, mut cg, mut cb) = vinyl_disc_color(x, y, r);
            // Deterministic ±0.9 dither hides banding in the dark gradients.
            let mut hsh = (ix as u32).wrapping_mul(374_761_393) ^ (iy as u32).wrapping_mul(668_265_263);
            hsh = (hsh ^ (hsh >> 13)).wrapping_mul(1_274_126_177);
            let n = ((hsh >> 24) & 0xFF) as f32 / 255.0 - 0.5;
            cr += n * 1.8;
            cg += n * 1.8;
            cb += n * 1.8;
            let disc_a = (r - d + 0.5).clamp(0.0, 1.0);
            let a8 = (disc_a * 255.0).round().clamp(0.0, 255.0) as u32;
            let r8 = (cr * disc_a).round().clamp(0.0, 255.0) as u32;
            let g8 = (cg * disc_a).round().clamp(0.0, 255.0) as u32;
            let b8 = (cb * disc_a).round().clamp(0.0, 255.0) as u32;
            pixels[idx] = (a8 << 24) | (r8 << 16) | (g8 << 8) | b8;
        }
    }
    (pixels, half)
}

/// Soft static drop shadow under the record: premultiplied black only, offset
/// by s(4)/s(10) px, blur max(0.06·r, s(8)), alpha 0.52 in the core. Blitted
/// unrotated, so the record relief can spin above it.
fn vinyl_shadow_pixels(r: f32, dpi: u32) -> (Vec<u32>, i32) {
    let ox = s(4, dpi) as f32;
    let oy = s(10, dpi) as f32;
    let blur = (r * 0.06).max(s(8, dpi) as f32);
    let pad = (oy + blur + 4.0).ceil() as i32;
    let half = r.ceil() as i32 + pad;
    let dim = half * 2;
    let mut pixels = vec![0u32; (dim * dim) as usize];
    for iy in 0..dim {
        for ix in 0..dim {
            let x = ix as f32 + 0.5 - half as f32;
            let y = iy as f32 + 0.5 - half as f32;
            let ds = ((x - ox) * (x - ox) + (y - oy) * (y - oy)).sqrt();
            if ds > r + blur + 1.0 {
                continue;
            }
            let sh_a = 0.52 * (1.0 - smoothstep(r - blur, r + blur, ds));
            let a = (sh_a * 255.0).round().clamp(0.0, 255.0) as u32;
            if a > 0 {
                pixels[(iy * dim + ix) as usize] = a << 24;
            }
        }
    }
    (pixels, half)
}

/// Cached record artwork: relief and static shadow for the given centre/radius.
/// Cached per centre/radius/DPI because regenerating ~270k pixels every frame
/// would be wasteful.
fn vinyl_disc_surface(
    cx: i32,
    cy: i32,
    r_disc: f32,
    dpi: u32,
) -> (
    std::sync::Arc<Vec<u32>>,
    i32,
    std::sync::Arc<Vec<u32>>,
    i32,
) {
    let rq = (r_disc * 100.0).round() as i32;
    let key = (cx, cy, rq, dpi);
    let hit = VINYL_DISC.with(|c| {
        c.borrow().as_ref().and_then(|v| {
            if v.key == key {
                Some((v.relief.clone(), v.half, v.shadow.clone(), v.shadow_half))
            } else {
                None
            }
        })
    });
    if let Some(hit) = hit {
        return hit;
    }
    let r = rq as f32 / 100.0;
    let (relief, half) = vinyl_disc_pixels(r, dpi);
    let (shadow, shadow_half) = vinyl_shadow_pixels(r, dpi);
    let relief = std::sync::Arc::new(relief);
    let shadow = std::sync::Arc::new(shadow);
    VINYL_DISC.with(|c| {
        *c.borrow_mut() = Some(VinylDiscSurface {
            key,
            relief: relief.clone(),
            half,
            shadow: shadow.clone(),
            shadow_half,
        });
    });
    (relief, half, shadow, shadow_half)
}

/// Pre-scaled, rounded cover bitmaps keyed by (uri, w, h, radius). A cache
/// miss renders the cover once; subsequent frames blit it 1:1.
fn cover_surface(uri: &str, image: *mut std::ffi::c_void, w: i32, h: i32, radius: f32) -> *mut std::ffi::c_void {
    let rbits = radius.to_bits();
    COVER_SURFACES.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(pos) = c.entries.iter().position(|e| e.0 == uri && e.1 == w && e.2 == h && e.3 == rbits) {
            let e = c.entries.remove(pos);
            let s = e.4;
            c.entries.push(e);
            return s;
        }
        let surface = super::draw::render_cover_surface(image, w, h, radius);
        if surface.is_null() {
            return surface;
        }
        c.entries.push((uri.to_string(), w, h, rbits, surface));
        while c.entries.len() > COVER_SURFACE_CAP {
            let old = c.entries.remove(0);
            super::draw::free_surface(old.4);
        }
        surface
    })
}

fn draw_cover(app: &mut App, g: &G, r: Rect, radius_px: f32, cover_uri: &str) -> bool {
    if cover_uri.trim().is_empty() || r.w <= 0 || r.h <= 0 {
        return false;
    }
    let Some(h) = app.cover(cover_uri, r.w.max(r.h)) else {
        return false;
    };
    let h = h as *mut std::ffi::c_void;
    let surface = cover_surface(cover_uri, h, r.w, r.h, radius_px);
    if surface.is_null() {
        g.draw_image_round(h, r, radius_px);
    } else {
        g.draw_surface(surface, r);
    }
    true
}

fn card_cover_uri(card: &api::Card) -> &str {
    match card {
        api::Card::Playlist(p) => &p.cover_uri,
        api::Card::Album(a) => &a.cover_uri,
        api::Card::Artist(a) => &a.cover_uri,
        api::Card::Track(t) => &t.cover_uri,
    }
}

#[allow(clippy::too_many_arguments)]
fn nav_item(
    app: &mut App,
    g: &G,
    r: Rect,
    icon: Option<(Icon, u32)>,
    cover: Option<&str>,
    label: &str,
    active: bool,
    hit: Hit,
    dpi: u32,
    f: &Font,
) {
    let amt = app.hover_amt(&hit);
    let hovered = amt > 0.0;
    let pressed = app.pressed.as_ref() == Some(&hit);
    let radius = s(7, dpi) as f32;
    if pressed {
        g.fill_round(r, radius, theme::CARD_HOVER);
    } else if active {
        g.fill_round(r, radius, theme::ROW_ACTIVE);
    } else if hovered {
        g.fill_round(r, radius, theme::mix(theme::PANEL, theme::CARD, amt));
    }
    if active {
        g.fill_round(Rect::new(r.x, r.y + s(8, dpi), s(3, dpi), r.h - s(16, dpi)), s(2, dpi) as f32, theme::ACCENT);
    }
    let text_color = if active { theme::TEXT } else { theme::mix(theme::TEXT_DIM, theme::TEXT, amt) };
    let mut tx = r.x + s(14, dpi);
    if let Some((ic, col)) = icon {
        let isz = s(16, dpi);
        let ir = Rect::new(r.x + s(12, dpi), r.y + (r.h - isz) / 2, isz, isz);
        icons::draw_cached(g, ic, ir, col);
        tx = ir.right() + s(10, dpi);
    } else if let Some(uri) = cover {
        let csz = s(22, dpi);
        let cr = Rect::new(r.x + s(10, dpi), r.y + (r.h - csz) / 2, csz, csz);
        let crad = s(5, dpi) as f32;
        if !draw_cover(app, g, cr, crad, uri) {
            g.fill_round(cr, crad, if active || hovered { theme::CARD_HOVER } else { theme::CARD });
            icons::draw_cached(g, Icon::Note, cr.inset(s(5, dpi)), if active { theme::ACCENT } else { theme::TEXT_DIM });
        }
        tx = cr.right() + s(9, dpi);
    }
    let tr = Rect::new(tx, r.y, (r.right() - s(10, dpi) - tx).max(0), r.h);
    g.text(label, f, tr, text_color, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    app.hits.add(r, hit);
}

/// Строка списка сайдбара с коллажем из обложек (закреплённый микс).
#[allow(clippy::too_many_arguments)]
fn nav_item_collage(app: &mut App, g: &G, r: Rect, tracks: &[api::Track], label: &str, active: bool, hit: Hit, dpi: u32, f: &Font) {
    let amt = app.hover_amt(&hit);
    let hovered = amt > 0.0;
    let pressed = app.pressed.as_ref() == Some(&hit);
    let radius = s(7, dpi) as f32;
    if pressed {
        g.fill_round(r, radius, theme::CARD_HOVER);
    } else if active {
        g.fill_round(r, radius, theme::ROW_ACTIVE);
    } else if hovered {
        g.fill_round(r, radius, theme::mix(theme::PANEL, theme::CARD, amt));
    }
    if active {
        g.fill_round(Rect::new(r.x, r.y + s(8, dpi), s(3, dpi), r.h - s(16, dpi)), s(2, dpi) as f32, theme::ACCENT);
    }
    let text_color = if active { theme::TEXT } else { theme::mix(theme::TEXT_DIM, theme::TEXT, amt) };
    let csz = s(22, dpi);
    let cr = Rect::new(r.x + s(10, dpi), r.y + (r.h - csz) / 2, csz, csz);
    paint_mix_collage(app, g, cr, dpi, tracks);
    let tx = cr.right() + s(9, dpi);
    g.text(label, f, Rect::new(tx, r.y, (r.right() - s(10, dpi) - tx).max(0), r.h), text_color, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    app.hits.add(r, hit);
}

/// Метаданные закреплённого плейлиста для панели: из известных данных приложения
/// или заглушка «Плейлист» (если плейлист ещё не подгружен).
fn pinned_playlist_meta(app: &App, p: &crate::store::PinnedPlaylist) -> api::Playlist {
    app.find_playlist_meta(&p.uid, p.kind).unwrap_or_else(|| api::Playlist {
        uid: p.uid.clone(),
        kind: p.kind,
        title: "Плейлист".to_string(),
        ..Default::default()
    })
}

/// Gradient placeholder cover for Spotify playlists/artists (no cover URLs in Web API).
fn paint_sp_cover(g: &G, r: Rect, rad: f32, key: &str, dpi: u32, active: bool) {
    const PALETTE: [u32; 5] = [0xFF3F8F6B, 0xFF7A4BC2, 0xFFC2543F, 0xFF3F6FC2, 0xFFB08A3E];
    let h = key.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let c1 = PALETTE[(h as usize) % PALETTE.len()];
    let c2 = theme::mix(c1, 0xFF101014, 0.55);
    g.fill_gradient(r, rad, c1, c2, false);
    let isz = (r.w.min(r.h) * 36 / 100).max(s(10, dpi));
    icons::draw_cached(
        g,
        Icon::Note,
        Rect::new(r.x + (r.w - isz) / 2, r.y + (r.h - isz) / 2, isz, isz),
        if active { theme::ON_ACCENT } else { 0xCCFFFFFF },
    );
}

fn paint_sidebar_toggle(app: &mut App, g: &G, toggle: Rect, dpi: u32, collapsed: bool, vis: f32) {
    let amt = app.hover_amt(&Hit::SidebarToggle);
    let vis = vis.clamp(0.0, 1.0);
    if vis > 0.004 {
        let bg_vis = theme::mix(theme::PANEL, theme::mix(theme::PANEL, theme::CARD, (0.85 + 0.15 * amt).min(1.0)), vis);
        g.fill_round(toggle, s(8, dpi) as f32, bg_vis);
        let cx = toggle.x + toggle.w / 2;
        let cy = toggle.y + toggle.h / 2;
        let dx = s(3, dpi);
        let dy = s(5, dpi);
        let col = theme::mix(bg_vis, theme::mix(theme::TEXT_DIM, theme::TEXT, amt), vis);
        let lw = s(2, dpi) as f32;
        if collapsed {
            // Шеврон вправо «›».
            g.draw_line(cx - dx, cy - dy, cx + dx, cy, col, lw);
            g.draw_line(cx + dx, cy, cx - dx, cy + dy, col, lw);
        } else {
            // Шеврон влево «‹».
            g.draw_line(cx + dx, cy - dy, cx - dx, cy, col, lw);
            g.draw_line(cx - dx, cy, cx + dx, cy + dy, col, lw);
        }
    }
    app.hits.add(toggle, Hit::SidebarToggle);
}

fn paint_sidebar(app: &mut App, g: &G, l: &Layout) {
    let dpi = app.dpi;
    let sb = l.sidebar;
    g.fill_rect(sb, theme::PANEL);
    g.fill_rect(Rect::new(sb.right() - 1, sb.y, 1, sb.h), theme::BORDER);
    // Зона наведения на панель добавляется первой, чтобы все элементы были поверх.
    add_hit(app, sb, sb, Hit::SidebarZone);

    let cur = app.view.clone();
    let toggle_vis = app.sidebar_toggle_visibility();
    let collapsed = app.sidebar_visual < (widgets::SIDEBAR_W + widgets::SIDEBAR_W_COLLAPSED) as f32 / 2.0;
    // Нижние элементы панели не должны уходить под плеер.
    let sb_bottom = l.player.y.max(sb.y);

    if collapsed {
        let isz = s(20, dpi);
        let item = s(44, dpi);
        let step = s(52, dpi);
        let cx = sb.x + (sb.w - item) / 2;
        let mut y = sb.y + s(46, dpi);
        let cur_ref = &cur;
        let defs: [(Icon, Hit, bool); 4] = [
            (Icon::Note, Hit::SidebarHome, *cur_ref == View::Home),
            (Icon::Search, Hit::SidebarSearch, *cur_ref == View::Search),
            (Icon::Queue, Hit::SidebarCollection, *cur_ref == View::Collection),
            (Icon::Shuffle, Hit::SidebarWave, *cur_ref == View::Wave),
        ];
        for (ic, hit, active) in defs {
            let r = Rect::new(cx, y, item, item);
            let amt = app.hover_amt(&hit);
            let pressed = app.pressed.as_ref() == Some(&hit);
            if pressed {
                g.fill_round(r, s(12, dpi) as f32, theme::CARD_HOVER);
            } else if active {
                g.fill_round(r, s(12, dpi) as f32, theme::ROW_ACTIVE);
            } else if amt > 0.0 {
                g.fill_round(r, s(12, dpi) as f32, theme::mix(theme::PANEL, theme::CARD, amt));
            }
            if active {
                g.fill_round(Rect::new(r.x + s(1, dpi), r.y + s(10, dpi), s(3, dpi), r.h - s(20, dpi)), s(2, dpi) as f32, theme::ACCENT);
            }
            let col = if active { theme::ACCENT } else { theme::mix(theme::TEXT_DIM, theme::TEXT, amt) };
            icons::draw_cached(g, ic, Rect::new(r.x + (r.w - isz) / 2, r.y + (r.h - isz) / 2, isz, isz), col);
            app.hits.add(r, hit);
            y += step;
        }
        let div_w = s(28, dpi);
        g.fill_rect(Rect::new(sb.x + (sb.w - div_w) / 2, y + s(2, dpi), div_w, 1), theme::BORDER);
        y += s(12, dpi);

        let bottom_limit = sb_bottom - s(102, dpi);
        let sp_active = crate::is_spotify_profile();
        let pinned = app.settings.pinned_playlists.clone();
        let pinned_sp = app.settings.pinned_spotify.clone();
        let pinned_mixes = app.settings.pinned_mixes.clone();
        let pinned_radios = app.settings.pinned_radios.clone();
        let csz = s(44, dpi);
        let cstep = s(52, dpi);
        let ccx = sb.x + (sb.w - csz) / 2;
        if sp_active {
            for (pi, id) in pinned_sp.iter().enumerate() {
                if y + csz > bottom_limit {
                    break;
                }
                let Some(pl) = app.sp.playlists.iter().find(|p| p.id == *id).cloned() else { continue };
                let sp_idx = app.sp.playlists.iter().position(|p| p.id == *id).unwrap_or(0);
                let active = cur == View::SpPlaylist && app.sp_playlist_idx == sp_idx;
                let hit = Hit::SidebarSpPlaylist(pi);
                let amt = app.hover_amt(&hit);
                let r = Rect::new(ccx, y, csz, csz);
                let rad = s(10, dpi) as f32;
                paint_sp_cover(g, r, rad, &pl.id, dpi, active);
                if amt > 0.0 && !active {
                    g.stroke_round(r, rad, theme::CARD_HOVER, s(1, dpi) as f32);
                }
                if active {
                    g.stroke_round(r, rad, theme::ACCENT, s(2, dpi) as f32);
                }
                app.hits.add(r, hit);
                y += cstep;
            }
        } else {
            for (pi, p) in pinned.iter().enumerate() {
                if y + csz > bottom_limit {
                    break;
                }
                let active = matches!(&cur, View::Playlist { owner_uid, kind: k } if *owner_uid == p.uid && *k == p.kind);
                let hit = Hit::SidebarPlaylist(pi);
                let amt = app.hover_amt(&hit);
                let r = Rect::new(ccx, y, csz, csz);
                let rad = s(10, dpi) as f32;
                let meta = pinned_playlist_meta(app, &p);
                if !draw_cover(app, g, r, rad, &meta.cover_uri) {
                    g.fill_round(r, rad, if amt > 0.0 { theme::mix(theme::CARD, theme::CARD_HOVER, amt) } else { theme::CARD });
                    icons::draw_cached(g, Icon::Note, r.inset(s(12, dpi)), if active { theme::ACCENT } else { theme::TEXT_DIM });
                }
                if active {
                    g.stroke_round(r, rad, theme::ACCENT, s(2, dpi) as f32);
                }
                app.hits.add(r, hit);
                y += cstep;
            }
            for (pi, id) in pinned_mixes.iter().enumerate() {
                let Some(m) = app.mixes.iter().find(|m| &m.id == id).cloned() else { continue };
                if y + csz > bottom_limit {
                    break;
                }
                let r = Rect::new(ccx, y, csz, csz);
                let rad = s(10, dpi) as f32;
                let hit = Hit::SidebarMix(pi);
                let amt = app.hover_amt(&hit);
                if amt > 0.0 {
                    g.fill_round(r, rad, theme::mix(theme::PANEL, theme::CARD, amt));
                }
                paint_mix_collage(app, g, r.inset(s(2, dpi)), dpi, &m.tracks);
                if cur == View::Mix(id.clone()) {
                    g.stroke_round(r, rad, theme::ACCENT, s(2, dpi).max(1) as f32);
                }
                app.hits.add(r, hit);
                y += cstep;
            }
            for (ri, id) in pinned_radios.iter().enumerate() {
                let Some(radio) = app.saved_radios.iter().find(|r| &r.seed.id == id).cloned() else { continue };
                if y + csz > bottom_limit {
                    break;
                }
                let r = Rect::new(ccx, y, csz, csz);
                let rad = s(10, dpi) as f32;
                let hit = Hit::SidebarRadio(ri);
                let amt = app.hover_amt(&hit);
                if amt > 0.0 {
                    g.fill_round(r, rad, theme::mix(theme::PANEL, theme::CARD, amt));
                }
                if !draw_cover(app, g, r, rad, &radio.seed.cover_uri) {
                    g.fill_round(r, rad, theme::CARD);
                    icons::draw_cached(g, Icon::Shuffle, r.inset(s(12, dpi)), theme::TEXT_DIM);
                }
                if cur == View::Radio(id.clone()) {
                    g.stroke_round(r, rad, theme::ACCENT, s(2, dpi).max(1) as f32);
                }
                app.hits.add(r, hit);
                y += cstep;
            }
        }

        // Переключатель профилей: одна компактная кнопка над настройками.
        let pr = Rect::new(cx, sb_bottom - s(98, dpi), item, s(36, dpi));
        let amt_pr = app.hover_amt(&Hit::ProfileSwitch(if sp_active { 0 } else { 1 }));
        let pr_active = if sp_active { 1 } else { 0 };
        g.fill_round(pr, s(10, dpi) as f32, if amt_pr > 0.0 { theme::mix(theme::CARD, theme::CARD_HOVER, amt_pr) } else { theme::CARD });
        if sp_active {
            g.stroke_round(pr, s(10, dpi) as f32, theme::ACCENT, s(1, dpi) as f32);
        }
        let f_pr = Font::new(sf(11, dpi), true);
        g.text(if pr_active == 1 { "S" } else { "Я" }, &f_pr, Rect::new(pr.x, pr.y, pr.w, pr.h), if sp_active { theme::ACCENT } else { theme::TEXT_DIM }, TextFlags::CENTER | TextFlags::VCENTER);
        if sp_active && crate::spotify::is_connected() {
            g.fill_round(Rect::new(pr.right() - s(12, dpi), pr.y + s(5, dpi), s(7, dpi), s(7, dpi)), s(4, dpi) as f32, theme::SUCCESS);
        }
        app.hits.add(pr, Hit::ProfileSwitch(if sp_active { 0 } else { 1 }));

        // Настройки — шестерёнка внизу по центру.
        let sr = Rect::new(cx, sb_bottom - s(52, dpi), item, item);
        let s_active = cur == View::Settings;
        let amt = app.hover_amt(&Hit::SidebarSettings);
        let pressed = app.pressed.as_ref() == Some(&Hit::SidebarSettings);
        if pressed {
            g.fill_round(sr, s(12, dpi) as f32, theme::CARD_HOVER);
        } else if s_active {
            g.fill_round(sr, s(12, dpi) as f32, theme::ROW_ACTIVE);
        } else if amt > 0.0 {
            g.fill_round(sr, s(12, dpi) as f32, theme::mix(theme::PANEL, theme::CARD, amt));
        }
        let scol = if s_active { theme::ACCENT } else { theme::mix(theme::TEXT_DIM, theme::TEXT, amt) };
        icons::draw_cached(g, Icon::Settings, Rect::new(sr.x + (sr.w - isz) / 2, sr.y + (sr.h - isz) / 2, isz, isz), scol);
        app.hits.add(sr, Hit::SidebarSettings);
    } else {
        let pad = s(16, dpi);
        let logo_icon = s(26, dpi);
        let toggle = widgets::sidebar_toggle_rect(sb, false, dpi);
        icons::draw_logo(g, Rect::new(sb.x + pad, sb.y + s(13, dpi), logo_icon, logo_icon), theme::LOGO_BG, theme::LOGO_SUN);
        // Узкий жирный логотип помещается до кнопки сворачивания.
        let f_logo = Font::new(sf(14, dpi), true);
        let logo_tx = sb.x + pad + logo_icon + s(8, dpi);
        let logo_w = (toggle.x - s(4, dpi) - logo_tx).max(s(40, dpi));
        g.text(
            "YandexMusic(Rust)",
            &f_logo,
            Rect::new(logo_tx, sb.y + s(11, dpi), logo_w, s(30, dpi)),
            theme::TEXT,
            TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
        );

        let f_item = Font::new(sf(13, dpi), false);
        let x = sb.x + s(8, dpi);
        let w = sb.w - s(16, dpi);
        let item_h = s(36, dpi);
        let step = s(38, dpi);
        let y0 = sb.y + s(54, dpi);
        let defs: [(&str, Icon, Hit, bool); 4] = [
            ("Главное", Icon::Note, Hit::SidebarHome, cur == View::Home),
            ("Поиск", Icon::Search, Hit::SidebarSearch, cur == View::Search),
            ("Коллекция", Icon::Queue, Hit::SidebarCollection, cur == View::Collection),
            ("Моя волна", Icon::Shuffle, Hit::SidebarWave, cur == View::Wave),
        ];
        for (i, (label, ic, hit, active)) in defs.into_iter().enumerate() {
            let r = Rect::new(x, y0 + i as i32 * step, w, item_h);
            let col = if active { theme::ACCENT } else { theme::TEXT_DIM };
            nav_item(app, g, r, Some((ic, col)), None, label, active, hit, dpi, &f_item);
        }

        let mut y = y0 + 4 * step + s(6, dpi);
        g.fill_rect(Rect::new(x + s(8, dpi), y, w - s(16, dpi), 1), theme::BORDER);
        y += s(12, dpi);

        let limit = sb_bottom - s(98, dpi);
        let sp_active = crate::is_spotify_profile();
        let pinned = app.settings.pinned_playlists.clone();
        let pinned_sp = app.settings.pinned_spotify.clone();
        let pinned_mixes = app.settings.pinned_mixes.clone();
        let pinned_radios = app.settings.pinned_radios.clone();
        if sp_active {
            if pinned_sp.is_empty() {
                let f_hint = Font::new(sf(10, dpi), false);
                let hw = w - s(16, dpi);
                g.text("ПКМ по плейлисту →", &f_hint, Rect::new(x + s(8, dpi), y, hw, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
                y += s(16, dpi);
                g.text("«Закрепить на панели»", &f_hint, Rect::new(x + s(8, dpi), y, hw, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            } else {
                let f_sec = Font::new(sf(10, dpi), true);
                g.text("ЗАКРЕПЛЕНО В SPOTIFY", &f_sec, Rect::new(x + s(10, dpi), y, w - s(20, dpi), s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
                y += s(20, dpi);
                let f_pl = Font::new(sf(12, dpi), false);
                let pl_h = s(30, dpi);
                for (pi, id) in pinned_sp.iter().enumerate() {
                    if y + pl_h > limit {
                        break;
                    }
                    let Some(pl) = app.sp.playlists.iter().find(|p| p.id == *id).cloned() else { continue };
                    let sp_idx = app.sp.playlists.iter().position(|p| p.id == *id).unwrap_or(0);
                    let active = cur == View::SpPlaylist && app.sp_playlist_idx == sp_idx;
                    let hit = Hit::SidebarSpPlaylist(pi);
                    let r = Rect::new(x, y, w, pl_h);
                    let name = if pl.name.is_empty() { "Плейлист Spotify".to_string() } else { pl.name.clone() };
                    nav_item(app, g, r, None, Some(""), &name, active, hit, dpi, &f_pl);
                    y += pl_h;
                }
            }
        } else if pinned.is_empty() && pinned_mixes.is_empty() && pinned_radios.is_empty() {
            let f_hint = Font::new(sf(10, dpi), false);
            let hw = w - s(16, dpi);
            g.text("ПКМ по плейлисту →", &f_hint, Rect::new(x + s(8, dpi), y, hw, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            y += s(16, dpi);
            g.text("«Закрепить на панели»", &f_hint, Rect::new(x + s(8, dpi), y, hw, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        } else {
            let f_sec = Font::new(sf(10, dpi), true);
            g.text("ЗАКРЕПЛЁННОЕ", &f_sec, Rect::new(x + s(10, dpi), y, w - s(20, dpi), s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            y += s(20, dpi);
            let f_pl = Font::new(sf(12, dpi), false);
            let pl_h = s(30, dpi);
            for (pi, p) in pinned.iter().enumerate() {
                if y + pl_h > limit {
                    break;
                }
                let meta = pinned_playlist_meta(app, p);
                let active = matches!(&cur, View::Playlist { owner_uid, kind: k } if *owner_uid == p.uid && *k == p.kind);
                let hit = Hit::SidebarPlaylist(pi);
                let r = Rect::new(x, y, w, pl_h);
                let cover = meta.cover_uri.clone();
                nav_item(app, g, r, None, Some(&cover), &meta.title, active, hit, dpi, &f_pl);
                y += pl_h;
            }
            for (pi, id) in pinned_mixes.iter().enumerate() {
                let Some(m) = app.mixes.iter().find(|m| &m.id == id).cloned() else { continue };
                if y + pl_h > limit {
                    break;
                }
                let r = Rect::new(x, y, w, pl_h);
                nav_item_collage(app, g, r, &m.tracks, &m.title, cur == View::Mix(id.clone()), Hit::SidebarMix(pi), dpi, &f_pl);
                y += pl_h;
            }
            for (ri, id) in pinned_radios.iter().enumerate() {
                let Some(radio) = app.saved_radios.iter().find(|r| &r.seed.id == id).cloned() else { continue };
                if y + pl_h > limit {
                    break;
                }
                let r = Rect::new(x, y, w, pl_h);
                let label = crate::radios::list_title(&radio);
                nav_item(app, g, r, None, Some(radio.seed.cover_uri.as_str()), &label, cur == View::Radio(id.clone()), Hit::SidebarRadio(ri), dpi, &f_pl);
                y += pl_h;
            }
        }

        // Переключатель профилей над настройками: две пилюли «Яндекс» / «Spotify».
        let pr_y = sb_bottom - s(84, dpi);
        let gap_p = s(4, dpi);
        let pill_w = (w - gap_p) / 2;
        let pill_h = s(28, dpi);
        let f_p = Font::new(sf(10, dpi), true);
        for (i, label) in ["Яндекс", "Spotify"].iter().enumerate() {
            let r = Rect::new(x + i as i32 * (pill_w + gap_p), pr_y, pill_w, pill_h);
            let hit = Hit::ProfileSwitch(i);
            let active = (i == 1) == sp_active;
            let amt = app.hover_amt(&hit);
            let bg = if active {
                theme::ACCENT
            } else if amt > 0.0 {
                theme::mix(theme::CARD, theme::CARD_HOVER, amt)
            } else {
                theme::CARD
            };
            g.fill_round(r, pill_h as f32 / 2.0, bg);
            if !active {
                g.stroke_round(r, pill_h as f32 / 2.0, theme::BORDER, 1.0);
            }
            let col = if active { theme::ON_ACCENT } else { theme::mix(theme::TEXT_DIM, theme::TEXT, amt) };
            let mut tx = r.x + s(8, dpi);
            if i == 1 && crate::spotify::is_connected() {
                let dot = s(7, dpi);
                g.fill_round(Rect::new(r.x + s(8, dpi), r.y + (r.h - dot) / 2, dot, dot), dot as f32 / 2.0, if active { theme::ON_ACCENT } else { theme::SUCCESS });
                tx += dot + s(4, dpi);
            }
            g.text(label, &f_p, Rect::new(tx, r.y, (r.right() - s(6, dpi) - tx).max(0), r.h), col, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            app.hits.add(r, hit);
        }

        let sr = Rect::new(x, sb_bottom - s(44, dpi), w, item_h);
        let s_active = cur == View::Settings;
        let scol = if s_active { theme::ACCENT } else { theme::TEXT_DIM };
        nav_item(app, g, sr, Some((Icon::Settings, scol)), None, "Настройки", s_active, Hit::SidebarSettings, dpi, &f_item);
    }

    let toggle = widgets::sidebar_toggle_rect(sb, collapsed, dpi);
    paint_sidebar_toggle(app, g, toggle, dpi, collapsed, toggle_vis);
}

fn paint_topbar(app: &mut App, g: &G, l: &Layout) {
    let dpi = app.dpi;
    let tb = l.topbar;
    g.fill_rect(tb, theme::BG);
    g.fill_rect(Rect::new(tb.x, tb.bottom() - 1, tb.w, 1), theme::BORDER);

    let back_enabled = app.nav.can_back();
    let fwd_enabled = app.nav.can_forward();
    let arrows: [(Rect, Hit, bool, Icon); 2] = [(l.back, Hit::Back, back_enabled, Icon::Back), (l.fwd, Hit::Forward, fwd_enabled, Icon::Forward)];
    for (r, hit, enabled, ic) in arrows {
        let amt = if enabled { app.hover_amt(&hit) } else { 0.0 };
        let pressed = enabled && app.pressed.as_ref() == Some(&hit);
        if pressed {
            g.fill_round(r, s(7, dpi) as f32, theme::CARD_HOVER);
        } else if amt > 0.0 {
            g.fill_round(r, s(7, dpi) as f32, theme::mix(theme::BG, theme::CARD, amt));
        }
        let col = if enabled { theme::mix(theme::TEXT_DIM, theme::TEXT, amt.max(0.35)) } else { theme::TEXT_DIM };
        icons::draw_cached(g, ic, r.inset(s(6, dpi)), col);
        if enabled {
            app.hits.add(r, hit);
        }
    }

    let sp = l.search_edit;
    let f_search = Font::new(sf(15, dpi), false);
    let search_focused = app.text_focus == TextFocus::Search;
    input::paint_field(
        g,
        sp,
        &app.search_field,
        &f_search,
        &input::FieldLook {
            placeholder: "Поиск: треки, альбомы, исполнители…",
            secret: false,
            focused: search_focused,
            radius: s(8, dpi) as f32,
            caret_visible: app.caret_on(),
            pad: s(38, dpi),
            dpi,
        },
    );
    let isz = s(16, dpi);
    icons::draw_cached(g, Icon::Search, Rect::new(sp.x + s(12, dpi), sp.y + (sp.h - isz) / 2, isz, isz), theme::TEXT_DIM);
    app.hits.add(sp, Hit::SearchFocus);

    let gear_amt = app.hover_amt(&Hit::Gear);
    let gear_press = app.pressed.as_ref() == Some(&Hit::Gear);
    if gear_press {
        g.fill_round(l.gear, s(7, dpi) as f32, theme::CARD_HOVER);
    } else if gear_amt > 0.0 {
        g.fill_round(l.gear, s(7, dpi) as f32, theme::mix(theme::BG, theme::CARD, gear_amt));
    }
    icons::draw_cached(g, Icon::Settings, l.gear.inset(s(7, dpi)), theme::mix(theme::TEXT_DIM, theme::TEXT, gear_amt));
    app.hits.add(l.gear, Hit::Gear);
}

fn paint_content(app: &mut App, g: &G, l: &Layout) {
    app.eq_marks.clear();
    app.scroll_info = None;
    let base = l.content;
    g.fill_rect(base, theme::BG);
    let dpi = app.dpi;
    // The view-change slide shifts the content down a few pixels and eases up.
    let slide = app.view_slide_px();
    let c = Rect::new(base.x, base.y + slide, base.w, (base.h - slide).max(0));
    if slide > 0 {
        g.clip(c);
    }
    match app.view.clone() {
        View::Home => paint_home(app, g, c, dpi),
        View::Settings => paint_settings(app, g, c, dpi),
        View::Search => paint_search(app, g, c, dpi),
        View::Wave => paint_wave(app, g, c, dpi),
        View::Collection => paint_collection(app, g, c, dpi),
        View::Playlist { owner_uid, kind } => paint_playlist(app, g, c, dpi, &owner_uid, kind),
        View::Mix(id) => paint_mix(app, g, c, dpi, &id),
        View::Radio(id) => paint_radio(app, g, c, dpi, &id),
        View::Album(id) => paint_album(app, g, c, dpi, &id),
        View::Artist(id) => paint_artist(app, g, c, dpi, &id),
        View::SpPlaylist => paint_sp_playlist(app, g, c, dpi),
        View::Lyrics => paint_lyrics(app, g, c, dpi),
        View::YearReview => paint_year_review(app, g, c, dpi),
    }
    paint_scrollbar(app, g, l, dpi);
    if slide > 0 {
        g.reset_clip();
    }
}

fn paint_header(g: &G, c: Rect, dpi: u32, title: &str, subtitle: &str) {
    let f_title = Font::new(sf(24, dpi), true);
    let f_sub = Font::new(sf(12, dpi), false);
    g.text(title, &f_title, Rect::new(c.x + s(24, dpi), c.y + s(18, dpi), c.w - s(48, dpi), s(32, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    if !subtitle.is_empty() {
        g.text(subtitle, &f_sub, Rect::new(c.x + s(24, dpi), c.y + s(52, dpi), c.w - s(48, dpi), s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
}

/// Filled pill button with an optional leading icon.
#[allow(clippy::too_many_arguments)]
fn button(app: &mut App, g: &G, r: Rect, label: &str, ic: Option<Icon>, hit: Hit, primary: bool, dpi: u32) {
    let clip = app.current_layout().content;
    button_clipped(app, g, r, label, ic, hit, primary, dpi, clip);
}

/// Same as `button`, but registers the hit zone only inside `clip`.
#[allow(clippy::too_many_arguments)]
fn button_clipped(app: &mut App, g: &G, r: Rect, label: &str, ic: Option<Icon>, hit: Hit, primary: bool, dpi: u32, clip: Rect) {
    let amt = app.hover_amt(&hit);
    let pressed = app.pressed.as_ref() == Some(&hit);
    let (bg, fg) = if primary {
        let bg = if pressed { theme::ACCENT_PRESSED } else { theme::mix(theme::ACCENT, theme::ACCENT_HOVER, amt) };
        (bg, theme::ON_ACCENT)
    } else if pressed {
        (theme::CARD_HOVER, theme::TEXT)
    } else {
        (theme::mix(theme::CARD, theme::CARD_HOVER, amt), theme::TEXT)
    };
    g.fill_round(r, s(8, dpi) as f32, bg);
    let f = Font::new(sf(12, dpi), true);
    match ic {
        Some(i) => {
            let isz = s(11, dpi);
            icons::draw_cached(g, i, Rect::new(r.x + s(12, dpi), r.y + (r.h - isz) / 2, isz, isz), fg);
            let tx = r.x + s(12 + 11 + 5, dpi);
            g.text(label, &f, Rect::new(tx, r.y, (r.right() - s(8, dpi) - tx).max(0), r.h), fg, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        }
        None => g.text(label, &f, r, fg, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS),
    }
    add_hit(app, r, clip, hit);
}

fn login_alpha(argb: u32, a: f32) -> u32 {
    let alpha = ((argb >> 24) as f32 * a.clamp(0.0, 1.0)).round() as u32;
    (alpha << 24) | (argb & 0x00FF_FFFF)
}

/// Button of the sign-in overlay: full-window hit clipping (the card may
/// overlap the sidebar/top bar/player bands on small windows).
fn login_button(app: &mut App, g: &G, r: Rect, label: &str, hit: Hit, primary: bool, dpi: u32) {
    let full = Rect::new(0, 0, app.width, app.height);
    button_clipped(app, g, r, label, None, hit, primary, dpi, full);
}

/// Full-window Yandex sign-in overlay (OAuth device flow).
fn paint_login(app: &mut App, g: &G, dpi: u32) {
    let state = match &app.login {
        Some(s) => s.clone(),
        None => return,
    };
    let w = app.width.max(1);
    let h = app.height.max(1);
    let now = std::time::Instant::now();
    let full = Rect::new(0, 0, w, h);
    let switching = state.switching;
    let natural_h = match &state.phase {
        super::login::LoginPhase::Idle => if switching { s(344, dpi) } else { s(286, dpi) },
        super::login::LoginPhase::Requesting => if switching { s(290, dpi) } else { s(238, dpi) },
        super::login::LoginPhase::Waiting { .. } => if switching { s(472, dpi) } else { s(400, dpi) },
        super::login::LoginPhase::Error(_) => if switching { s(384, dpi) } else { s(328, dpi) },
    };
    let cw = s(580, dpi).min((w - s(32, dpi)).max(s(300, dpi)));
    let ch = natural_h.min((h - s(24, dpi)).max(s(240, dpi)));
    let x = (w - cw) / 2;
    let y = ((h - ch) / 2).max(s(12, dpi));
    let card = Rect::new(x, y, cw, ch);
    let pad = s(36, dpi).min(cw / 12);
    let ix = x + pad;
    let iw = cw - pad * 2;
    let bottom = y + ch - s(28, dpi);
    let top = y + s(28, dpi) + s(42, dpi) + s(26, dpi);
    let f_title = Font::new(sf(23, dpi), true);
    let f_body = Font::new(sf(13, dpi), false);
    let f_small = Font::new(sf(11, dpi), false);
    let f_bold = Font::new(sf(12, dpi), true);

    // Soft tinted backdrop and the card.
    g.fill_rect(full, theme::BG);
    g.fill_gradient(full, 0.0, theme::mix(theme::BG, theme::ACCENT, 0.07), theme::BG, true);
    g.fill_round(card, s(20, dpi) as f32, theme::PANEL);
    g.stroke_round(card, s(20, dpi) as f32, theme::BORDER, 1.0);

    // Logo + heading.
    let logo = s(42, dpi);
    icons::draw_logo(g, Rect::new(ix, y + s(28, dpi), logo, logo), theme::LOGO_BG, theme::LOGO_SUN);
    g.text(
        "Вход в Яндекс Музыку",
        &f_title,
        Rect::new(ix + logo + s(14, dpi), y + s(28, dpi), (iw - logo - s(14, dpi)).max(0), logo),
        theme::TEXT,
        TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
    );

    if switching {
        let cancel = Rect::new(ix, bottom - s(36, dpi), iw, s(36, dpi));
        let cancel_draw = matches!(
            state.phase,
            super::login::LoginPhase::Idle
                | super::login::LoginPhase::Requesting
                | super::login::LoginPhase::Error(_)
        );
        if cancel_draw {
            login_button(app, g, cancel, "Отмена", Hit::LoginCancel, false, dpi);
        }
    }

    match &state.phase {
        super::login::LoginPhase::Idle => {
            g.text(
                "Войдите в аккаунт Яндекса, чтобы слушать свою музыку, плейлисты и «Мою волну». Пароль вводится только на сайте Яндекса — приложение его не видит.",
                &f_body,
                Rect::new(ix, top, iw, s(76, dpi)),
                theme::TEXT_DIM,
                TextFlags::LEFT | TextFlags::WRAP,
            );
            if switching {
                let line = match &app.account {
                    Some(a) if !a.login.is_empty() => format!("Сейчас выполнен вход: {} (uid {}).", a.login, app.uid),
                    _ if !app.uid.is_empty() => format!("Сейчас выполнен вход: uid {}.", app.uid),
                    _ => "Сейчас выполнен вход в сохранённый профиль.".to_string(),
                };
                g.text(&line, &f_small, Rect::new(ix, top + s(84, dpi), iw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            }
            let primary = Rect::new(ix, bottom - s(36, dpi) - s(8, dpi) - s(44, dpi), iw, s(44, dpi));
            login_button(app, g, primary, "Войти через Яндекс", Hit::LoginAction, true, dpi);
        }
        super::login::LoginPhase::Requesting => {
            let t = now.duration_since(state.started_at).as_secs_f32();
            let cx = w / 2;
            let cy = top + s(46, dpi);
            let radius = s(18, dpi) as f32;
            let dot = s(6, dpi).max(4);
            for i in 0..8 {
                let ang = (i as f32 / 8.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                let fade = (t * 1.8 - i as f32 / 8.0).rem_euclid(1.0);
                let col = login_alpha(theme::ACCENT, 0.12 + 0.88 * (1.0 - fade));
                let px = cx + (ang.cos() * radius) as i32;
                let py = cy + (ang.sin() * radius) as i32;
                g.fill_round(Rect::new(px - dot / 2, py - dot / 2, dot, dot), dot as f32 / 2.0, col);
            }
            let f = Font::new(sf(14, dpi), false);
            g.text("Получаем код для входа…", &f, Rect::new(ix, top + s(84, dpi), iw, s(24, dpi)), theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER);
        }
        super::login::LoginPhase::Waiting { code, expires_at } => {
            let left = expires_at.saturating_duration_since(now).as_secs();
            g.text("Код для входа", &f_small, Rect::new(ix, top, iw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
            let timer = format!("действует ещё {:02}:{:02}", left / 60, left % 60);
            g.text(&timer, &f_small, Rect::new(ix, top, iw, s(18, dpi)), theme::TEXT_DIM, TextFlags::RIGHT | TextFlags::VCENTER);
            let box_ = Rect::new(ix, top + s(24, dpi), iw, s(74, dpi));
            g.fill_round(box_, s(14, dpi) as f32, theme::CARD);
            g.stroke_round(box_, s(14, dpi) as f32, theme::mix(theme::BORDER, theme::ACCENT, 0.55), 1.0);
            let f_code = Font::new(sf(32, dpi), true);
            // Show the code exactly as the server issued it (Yandex uses
            // lowercase; changing the case makes the confirmation page reject it).
            let shown = code.user_code.as_str();
            g.text(&shown, &f_code, box_, theme::TEXT, TextFlags::CENTER | TextFlags::VCENTER);
            g.text(
                "Откройте страницу в браузере и введите этот код. Можно открыть её на телефоне или другом компьютере, где вы уже вошли в Яндекс.",
                &f_body,
                Rect::new(ix, top + s(106, dpi), iw, s(44, dpi)),
                theme::TEXT_DIM,
                TextFlags::LEFT | TextFlags::WRAP,
            );
            let page = Rect::new(ix, top + s(152, dpi), iw, s(22, dpi));
            g.text(&format!("Страница: {}", code.verification_url), &f_bold, page, theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            let row_y = top + s(184, dpi);
            let bw = ((iw - s(10, dpi)) as f32 * 0.58) as i32;
            let open = Rect::new(ix, row_y, bw, s(44, dpi));
            let copy = Rect::new(ix + bw + s(10, dpi), row_y, iw - bw - s(10, dpi), s(44, dpi));
            login_button(app, g, open, "Открыть страницу", Hit::LoginOpenUrl, true, dpi);
            let copied = state.copied_recently(now);
            let link_copied = state.link_copied_recently(now);
            login_button(app, g, copy, if copied { "Код скопирован ✓" } else { "Скопировать код" }, Hit::LoginCopy, false, dpi);
            let hint = if copied {
                "Код в буфере обмена — вставьте его на странице Яндекса."
            } else if link_copied {
                "Ссылка скопирована — откройте её в браузере вручную."
            } else {
                "Страница откроется в браузере по умолчанию."
            };
            g.text(hint, &f_small, Rect::new(ix, row_y + s(54, dpi), iw, s(16, dpi)), if copied || link_copied { theme::ACCENT } else { theme::TEXT_DIM }, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            if switching {
                let cancel = Rect::new(ix, bottom - s(36, dpi), iw, s(36, dpi));
                login_button(app, g, cancel, "Отмена", Hit::LoginCancel, false, dpi);
            }
        }
        super::login::LoginPhase::Error(msg) => {
            let box_ = Rect::new(ix, top, iw, s(116, dpi));
            g.fill_round(box_, s(12, dpi) as f32, theme::CARD);
            g.stroke_round(box_, s(12, dpi) as f32, theme::BORDER, 1.0);
            let f_err = Font::new(sf(12, dpi), false);
            g.text(msg, &f_err, Rect::new(box_.x + s(16, dpi), box_.y + s(12, dpi), (box_.w - s(32, dpi)).max(0), (box_.h - s(24, dpi)).max(0)), theme::TEXT, TextFlags::LEFT | TextFlags::WRAP);
            let primary = Rect::new(ix, top + s(132, dpi), iw, s(44, dpi));
            login_button(app, g, primary, "Попробовать снова", Hit::LoginAction, true, dpi);
            g.text("Проверьте подключение к интернету и попробуйте ещё раз.", &f_small, Rect::new(ix, top + s(186, dpi), iw, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        }
    }
}

// ---------------------------------------------------------------------------
// Data screens of plan B: Home shelves, Search, Collection tabs, Album, Artist.
// ---------------------------------------------------------------------------

fn clamp_scroll(app: &mut App, area: Rect, content_h: i32) {
    let view_h = area.h;
    let max_scroll = (content_h - view_h).max(0);
    let y = app.nav.scroll.clamp(0, max_scroll);
    if y != app.nav.scroll {
        app.nav.set_scroll(y);
    }
    app.scroll_info = if content_h > view_h && view_h > 0 {
        Some(widgets::ScrollInfo { area, total: content_h, view: view_h })
    } else {
        None
    };
}

/// Если все `true` идут одним непрерывным хвостом в конце списка —
/// вернуть позицию первого из них. Иначе None (например, при перемешивании,
/// где треки волны перемешаны с исходными, — разделитель не рисуем).
#[cfg(test)]
fn radio_tail_start(flags: &[bool]) -> Option<usize> {
    let first = flags.iter().position(|&f| f)?;
    if flags[first..].iter().all(|&f| f) {
        Some(first)
    } else {
        None
    }
}

/// Ширина пилюли-бейджа «Моя волна» при данном DPI.
fn radio_badge_width(g: &G, dpi: u32) -> i32 {
    let f = Font::new(sf(9, dpi), true);
    g.measure_text(RADIO_BADGE, &f).0.ceil() as i32 + s(14, dpi)
}

/// Пилюля-бейдж «Моя волна»: правый край `right_x`, центр по вертикали `cy`.
fn paint_radio_badge(g: &G, right_x: i32, cy: i32, dpi: u32) {
    let f = Font::new(sf(9, dpi), true);
    let (tw, _) = g.measure_text(RADIO_BADGE, &f);
    let bw = tw.ceil() as i32 + s(14, dpi);
    let bh = s(18, dpi);
    let r = Rect::new(right_x - bw, cy - bh / 2, bw, bh);
    g.fill_round(r, bh as f32 / 2.0, theme::mix(theme::PANEL, theme::ACCENT, 0.18));
    g.text(RADIO_BADGE, &f, r, theme::ACCENT, TextFlags::CENTER | TextFlags::VCENTER);
}

/// Дорожка и ползунок вертикальной полосы прокрутки. c — прямоугольник
/// области контента (полоса прижата к её правому краю). None, если
/// прокручивать нечего.
pub(crate) fn scrollbar_rects(c: Rect, info: widgets::ScrollInfo, scroll: i32, dpi: u32) -> Option<(Rect, Rect)> {
    if info.total <= info.view || info.view <= 0 {
        return None;
    }
    let w = s(6, dpi).max(3);
    let top = info.area.y.max(c.y) + s(4, dpi);
    let bottom = info.area.bottom().min(c.bottom()) - s(4, dpi);
    let track = Rect::new(c.right() - s(12, dpi), top, w, (bottom - top).max(s(24, dpi)));
    let view_ratio = info.view as f32 / info.total as f32;
    let thumb_h = ((track.h as f32) * view_ratio).round() as i32;
    let thumb_h = thumb_h.clamp(s(28, dpi), track.h);
    let denom = (info.total - info.view) as f32;
    let frac = if denom > 0.0 { (scroll as f32 / denom).clamp(0.0, 1.0) } else { 0.0 };
    let thumb_y = track.y + ((track.h - thumb_h) as f32 * frac).round() as i32;
    Some((track, Rect::new(track.x, thumb_y, track.w, thumb_h)))
}

/// Новое значение scroll при перетаскивании ползунка: y — курсор,
/// grab_dy — на сколько px курсор ниже верхнего края ползунка при захвате.
pub(crate) fn scrollbar_drag_scroll(y: i32, grab_dy: i32, track: Rect, thumb_h: i32, total: i32, view: i32) -> i32 {
    let free = (track.h - thumb_h).max(1) as f32;
    let frac = ((y - grab_dy - track.y) as f32 / free).clamp(0.0, 1.0);
    (frac * (total - view).max(0) as f32).round() as i32
}

fn paint_scrollbar(app: &mut App, g: &G, l: &Layout, dpi: u32) {
    let Some(info) = app.scroll_info else { return };
    let Some((track, thumb)) = scrollbar_rects(l.content, info, app.scroll_px(), dpi) else { return };
    g.fill_round(track, track.w as f32 / 2.0, 0x1FFFFFFF);
    let mut amt = app.hover_amt(&Hit::ScrollbarThumb);
    if app.scrollbar_drag.is_some() {
        amt = 1.0;
    }
    let color = theme::mix(0x59FFFFFF, 0xD9FFFFFF, amt);
    g.fill_round(thumb, thumb.w as f32 / 2.0, color);
    app.hits.add(thumb, Hit::ScrollbarThumb);
}

fn clip_rect(r: Rect, c: Rect) -> Option<Rect> {
    let x0 = r.x.max(c.x);
    let y0 = r.y.max(c.y);
    let x1 = r.right().min(c.right());
    let y1 = r.bottom().min(c.bottom());
    if x1 > x0 && y1 > y0 {
        Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
    } else {
        None
    }
}

/// Adds a hit only for the part of `r` visible inside `clip`, so scrolled
/// content never steals clicks from the top bar.
fn add_hit(app: &mut App, r: Rect, clip: Rect, hit: Hit) {
    if let Some(v) = clip_rect(r, clip) {
        app.hits.add(v, hit);
    }
}

/// Как `add_hit`, но зона входит в общую ховер-группу родителя.
fn add_hit_grouped(app: &mut App, r: Rect, clip: Rect, hit: Hit, group: HoverGroup) {
    if let Some(v) = clip_rect(r, clip) {
        app.hits.add_grouped(v, hit, group);
    }
}

fn message(g: &G, x: i32, y: i32, w: i32, dpi: u32, text: &str, color: u32) {
    let f = Font::new(sf(13, dpi), false);
    g.text(text, &f, Rect::new(x, y, w.max(0), s(24, dpi)), color, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
}

/// Vertical text block under a card cover: title (2 lines) + subtitle.
const CARD_TEXT_H: i32 = 4 + 34 + 2 + 16;

fn card_h(dpi: u32) -> i32 {
    s(widgets::CARD + CARD_TEXT_H, dpi)
}

fn shelf_block_h(dpi: u32) -> i32 {
    s(24 + 6 + widgets::CARD + CARD_TEXT_H + 20, dpi)
}

fn grid_step_y(dpi: u32) -> i32 {
    s(widgets::CARD + CARD_TEXT_H + 16, dpi)
}

struct CardInfo {
    title: String,
    sub: String,
    round: bool,
    track: bool,
}

fn card_info(card: &api::Card) -> CardInfo {
    match card {
        api::Card::Playlist(p) => CardInfo {
            title: p.title.clone(),
            sub: if p.owner_login.is_empty() { "Плейлист".to_string() } else { p.owner_login.clone() },
            round: false,
            track: false,
        },
        api::Card::Album(a) => CardInfo {
            title: a.title.clone(),
            sub: if a.artists.is_empty() { "Альбом".to_string() } else { a.artists.clone() },
            round: false,
            track: false,
        },
        api::Card::Artist(a) => CardInfo { title: a.name.clone(), sub: "Исполнитель".to_string(), round: true, track: false },
        api::Card::Track(t) => CardInfo { title: t.title.clone(), sub: t.artist.clone(), round: false, track: true },
    }
}

/// Rough advance width of one character in em units (GDI+ DrawString does
/// not clip vertically to its layout rect, so wrapped titles are cut by hand).
fn char_em(c: char) -> f32 {
    match c {
        ' ' | '.' | ',' | ':' | ';' | '!' | '\'' | '|' | 'i' | 'l' | 'I' | 'j' | '(' | ')' | '[' | ']' => 0.32,
        'm' | 'w' | 'M' | 'W' | 'Ж' | 'Ш' | 'Щ' | 'Ю' | 'Ы' | 'Ф' | 'ж' | 'ш' | 'щ' | 'ю' | 'ы' | 'ф' => 0.88,
        '-' | '_' | '/' | '\\' => 0.42,
        c if c.is_uppercase() => 0.68,
        c if c.is_ascii() => 0.56,
        _ => 0.62,
    }
}

/// Fits `title` into at most two lines of `width` px at a font size of
/// `font_px` px. When the text has to be cut, an ellipsis ends the second line.
fn fit_two_lines(title: &str, width: i32, font_px: f32) -> String {
    let max_w = (width as f32).max(1.0);
    let em = font_px.max(1.0);
    let pw = |s: &str| -> f32 { s.chars().map(char_em).sum::<f32>() * em };
    let mut lines: Vec<String> = vec![String::new()];
    let mut clipped = false;
    for raw in title.split_whitespace() {
        let mut word = raw.to_string();
        loop {
            let idx = lines.len() - 1;
            let cand = if lines[idx].is_empty() { word.clone() } else { format!("{} {}", lines[idx], word) };
            if pw(&cand) <= max_w {
                lines[idx] = cand;
                break;
            }
            if !lines[idx].is_empty() {
                if lines.len() == 2 {
                    clipped = true;
                    break;
                }
                lines.push(String::new());
                continue;
            }
            // The word alone is wider than a whole line: hard-break it.
            let mut cut = word.chars().next().map(|c| c.len_utf8()).unwrap_or(0);
            let mut acc = 0.0f32;
            for (bi, ch) in word.char_indices() {
                let wch = char_em(ch) * em;
                if acc + wch > max_w && bi > 0 {
                    cut = bi;
                    break;
                }
                acc += wch;
                cut = bi + ch.len_utf8();
            }
            let rest = word[cut..].trim_start().to_string();
            lines[idx] = word[..cut].to_string();
            word = rest;
            if word.is_empty() {
                break;
            }
            if lines.len() == 2 {
                clipped = true;
                break;
            }
            lines.push(String::new());
        }
        if clipped {
            break;
        }
    }
    if clipped {
        let ell_w = pw("…");
        if let Some(last) = lines.last_mut() {
            let mut t = last.trim_end().to_string();
            while !t.is_empty() && pw(&t) + ell_w > max_w {
                t.pop();
            }
            t = t.trim_end().to_string();
            t.push('…');
            *last = t;
        }
    }
    let out: Vec<String> = lines.into_iter().filter(|l| !l.is_empty()).collect();
    if out.is_empty() {
        String::new()
    } else {
        out.join("\n")
    }
}

/// Cover image (or note placeholder while it loads) + title + subtitle.
#[allow(clippy::too_many_arguments)]
fn card_visual(
    app: &mut App,
    g: &G,
    r: Rect,
    dpi: u32,
    title: &str,
    sub: &str,
    cover_uri: &str,
    round: bool,
    hover: f32,
    pressed: bool,
) {
    let h = if pressed { 1.0 } else { hover.clamp(0.0, 1.0) };
    if h > 0.0 {
        g.fill_round(r, s(10, dpi) as f32, theme::mix(theme::BG, theme::CARD, h));
    }
    let sz = s(widgets::CARD, dpi);
    let cover = Rect::new(r.x, r.y, sz, sz);
    let radius = if round { sz as f32 / 2.0 } else { s(10, dpi) as f32 };
    if !draw_cover(app, g, cover, radius, cover_uri) {
        g.fill_round(cover, radius, theme::mix(theme::CARD, theme::CARD_HOVER, h));
        let inset = if round { s(32, dpi) } else { s(38, dpi) };
        icons::draw_cached(g, Icon::Note, cover.inset(inset), theme::mix(theme::TEXT_DIM, theme::ACCENT, h));
    }
    let f_t = Font::new(sf(11, dpi), false);
    let f_s = Font::new(sf(10, dpi), false);
    let ty = r.y + sz + s(4, dpi);
    let fitted = fit_two_lines(title, sz - s(4, dpi), sf(11, dpi));
    g.text(&fitted, &f_t, Rect::new(r.x, ty, sz, s(34, dpi)), theme::TEXT, TextFlags::CENTER | TextFlags::ELLIPSIS);
    g.text(sub, &f_s, Rect::new(r.x, ty + s(36, dpi), sz, s(16, dpi)), theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
}

/// Tab pill. Active pills use the accent color, others a card background.
#[allow(clippy::too_many_arguments)]
fn pill(app: &mut App, g: &G, r: Rect, label: &str, active: bool, hit: Hit, dpi: u32, clip: Rect) {
    let amt = app.hover_amt(&hit);
    let pressed = app.pressed.as_ref() == Some(&hit);
    let (bg, fg) = if active {
        (if pressed { theme::ACCENT_PRESSED } else { theme::mix(theme::ACCENT, theme::ACCENT_HOVER, amt) }, theme::ON_ACCENT)
    } else if pressed {
        (theme::CARD_HOVER, theme::TEXT)
    } else {
        (theme::mix(theme::CARD, theme::CARD_HOVER, amt), theme::mix(theme::TEXT_DIM, theme::TEXT, amt))
    };
    g.fill_round(r, r.h as f32 / 2.0, bg);
    let f = Font::new(sf(11, dpi), active);
    g.text(label, &f, r, fg, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    add_hit(app, r, clip, hit);
}

/// Section title with an optional «Показать все» pill (switches the search tab).
#[allow(clippy::too_many_arguments)]
fn section_header(app: &mut App, g: &G, clip: Rect, dpi: u32, x: i32, y: i32, w: i32, title: &str, show_all: Option<usize>) {
    let f_h = Font::new(sf(14, dpi), true);
    let pill_w = s(92, dpi);
    let tw = if show_all.is_some() { (w - pill_w - s(8, dpi)).max(0) } else { w };
    g.text(title, &f_h, Rect::new(x, y, tw, s(24, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    if let Some(tab) = show_all {
        let r = Rect::new(x + w - pill_w, y + s(1, dpi), pill_w, s(22, dpi));
        let hit = Hit::SearchShowAll(tab);
        let amt = app.hover_amt(&hit);
        g.fill_round(r, s(11, dpi) as f32, theme::mix(theme::CARD, theme::CARD_HOVER, amt));
        let f = Font::new(sf(10, dpi), false);
        g.text("Показать все", &f, r, theme::mix(theme::TEXT_DIM, theme::TEXT, amt), TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        add_hit(app, r, clip, hit);
    }
}

#[allow(clippy::too_many_arguments)]
fn icon_button_clipped(app: &mut App, g: &G, r: Rect, ic: Icon, hit: Hit, color: u32, dpi: u32, clip: Rect) {
    let amt = app.hover_amt(&hit);
    let pressed = app.pressed.as_ref() == Some(&hit);
    if pressed {
        g.fill_round(r, s(7, dpi) as f32, theme::CARD_HOVER);
    } else if amt > 0.0 {
        g.fill_round(r, s(7, dpi) as f32, theme::mix(theme::BG, theme::CARD, amt));
    }
    let icol = if pressed { theme::TEXT } else { theme::mix(color, theme::TEXT, amt) };
    icons::draw_cached(g, ic, r.inset(s(6, dpi)), icol);
    add_hit(app, r, clip, hit);
}

/// One shelf of the Home screen: title, pager arrows when items overflow,
/// and up to `shelf_capacity` cards. `sy` is the screen y of the title.
#[allow(clippy::too_many_arguments)]
fn paint_shelf(app: &mut App, g: &G, clip: Rect, dpi: u32, idx: usize, shelf: &api::Shelf, sy: i32) {
    let block_h = shelf_block_h(dpi);
    if sy + block_h <= clip.y || sy >= clip.bottom() {
        return;
    }
    let x = clip.x + s(widgets::CONTENT_PAD, dpi);
    let row_w = (clip.w - 2 * s(widgets::CONTENT_PAD, dpi)).max(0);
    let f_h = Font::new(sf(15, dpi), true);
    let arrow = s(24, dpi);
    let cap = widgets::shelf_capacity(clip.w, dpi);
    let max_off = shelf.items.len().saturating_sub(cap);
    let off = app.shelf_off.get(idx).copied().unwrap_or(0).min(max_off);
    let text_w = if max_off > 0 { row_w - (arrow * 2 + s(8, dpi)) } else { row_w };
    g.text(&shelf.title, &f_h, Rect::new(x, sy, text_w.max(0), s(24, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    if max_off > 0 {
        let ay = sy + s(1, dpi);
        if off > 0 {
            let r = Rect::new(x + row_w - arrow * 2 - s(6, dpi), ay, arrow, arrow);
            icon_button_clipped(app, g, r, Icon::Back, Hit::ShelfArrow { shelf: idx, dir: -1 }, theme::TEXT_DIM, dpi, clip);
        }
        if off < max_off {
            let r = Rect::new(x + row_w - arrow, ay, arrow, arrow);
            icon_button_clipped(app, g, r, Icon::Forward, Hit::ShelfArrow { shelf: idx, dir: 1 }, theme::TEXT_DIM, dpi, clip);
        }
    }
    let y = sy + s(30, dpi);
    let end = shelf.items.len().min(off + cap);
    for item in off..end {
        let col = (item - off) as i32;
        let r = Rect::new(x + col * s(widgets::CARD_STEP, dpi), y, s(widgets::CARD, dpi), card_h(dpi));
        let hit = Hit::Card { shelf: idx, item };
        let group = HoverGroup::Card { shelf: idx, item };
        let info = card_info(&shelf.items[item]);
        let hover = app.hover_amt_group(&hit);
        let pressed = app.pressed.as_ref() == Some(&hit);
        card_visual(app, g, r, dpi, &info.title, &info.sub, card_cover_uri(&shelf.items[item]), info.round, hover, pressed);
        add_hit_grouped(app, r, clip, hit, group);
        if info.track {
            // Play badge on track cards: starts the shelf from this track.
            let bs = s(28, dpi);
            let br = Rect::new(r.right() - bs - s(6, dpi), r.y + s(widgets::CARD, dpi) - bs - s(6, dpi), bs, bs);
            let phit = Hit::CardPlay { shelf: idx, item };
            let ph = app.hover_amt(&phit);
            let pp = app.pressed.as_ref() == Some(&phit);
            let bg = if pp { theme::ACCENT_PRESSED } else { theme::mix(theme::ACCENT, theme::ACCENT_HOVER, ph) };
            g.fill_round(br, bs as f32 / 2.0, bg);
            icons::draw_cached(g, Icon::Play, br.inset(s(8, dpi)), theme::ON_ACCENT);
            add_hit_grouped(app, br, clip, phit, group);
        }
    }
}

fn draw_grid_card(app: &mut App, g: &G, r: Rect, dpi: u32, card: &api::Card, hit: Hit, clip: Rect) {
    let info = card_info(card);
    let hover = app.hover_amt(&hit);
    let pressed = app.pressed.as_ref() == Some(&hit);
    card_visual(app, g, r, dpi, &info.title, &info.sub, card_cover_uri(card), info.round, hover, pressed);
    add_hit(app, r, clip, hit);
}

/// Grid of cards starting at `y0` (already scrolled). Returns the height used.
#[allow(clippy::too_many_arguments)]
fn paint_grid(app: &mut App, g: &G, clip: Rect, dpi: u32, y0: i32, section: usize, cards: &[(usize, api::Card)]) -> i32 {
    if cards.is_empty() {
        return 0;
    }
    let x0 = clip.x + s(widgets::CONTENT_PAD, dpi);
    let cols = widgets::grid_cols(clip.w, dpi).max(1);
    let step_x = s(widgets::CARD_STEP, dpi);
    let step_y = grid_step_y(dpi);
    let h = card_h(dpi);
    let rows = widgets::grid_rows(cards.len(), cols) as i32;
    for (n, (idx, card)) in cards.iter().enumerate() {
        let col = (n % cols) as i32;
        let row = (n / cols) as i32;
        let r = Rect::new(x0 + col * step_x, y0 + row * step_y, s(widgets::CARD, dpi), h);
        if r.bottom() <= clip.y || r.y >= clip.bottom() {
            continue;
        }
        draw_grid_card(app, g, r, dpi, card, Hit::GridCard { section, index: *idx }, clip);
    }
    rows * step_y
}

/// Scrollable grid area; shows `empty_text` when there are no cards.
#[allow(clippy::too_many_arguments)]
fn paint_card_grid_area(app: &mut App, g: &G, area: Rect, dpi: u32, section: usize, cards: &[(usize, api::Card)], empty_text: &str) {
    if cards.is_empty() {
        message(g, area.x + s(24, dpi), area.y + s(16, dpi), (area.w - s(48, dpi)).max(0), dpi, empty_text, theme::TEXT_DIM);
        return;
    }
    let cols = widgets::grid_cols(area.w, dpi).max(1);
    let total = widgets::grid_rows(cards.len(), cols) as i32 * grid_step_y(dpi) + s(8, dpi);
    clamp_scroll(app, area, total);
    let scroll = app.scroll_px();
    g.clip(area);
    paint_grid(app, g, area, dpi, area.y + s(4, dpi) - scroll, section, cards);
    g.reset_clip();
}

const MIXES_SHELF_TOP: i32 = 236;
const MIXES_SHELF_H: i32 = 248;
const MIX_CARD_H: i32 = 198;

/// Height of the «Мои миксы» shelf block (header + one row of cards + gap).
fn mixes_shelf_height(dpi: u32) -> i32 {
    s(MIXES_SHELF_H, dpi)
}

fn mix_accent_text(argb: u32) -> u32 {
    let r = (argb >> 16) & 0xFF;
    let g = (argb >> 8) & 0xFF;
    let b = argb & 0xFF;
    let luma = 299 * r + 587 * g + 114 * b;
    if luma > 150 * 1000 { 0xFF1B1B1F } else { 0xFFFFFFFF }
}

/// Paints a 2×2 collage of up to four distinct covers over `r` (rounded
/// `radius`). Used by mix cards (160 dp) and the mix screen cover (132 dp).
fn paint_mix_collage(app: &mut App, g: &G, r: Rect, dpi: u32, plays: &[api::Track]) {
    let radius = s(12, dpi) as f32;
    g.fill_round(r, radius, theme::CARD);
    let mut uris: Vec<&str> = Vec::new();
    for t in plays {
        let u = t.cover_uri.trim();
        if u.is_empty() || uris.iter().any(|x| *x == u) {
            continue;
        }
        uris.push(u);
        if uris.len() == 4 {
            break;
        }
    }
    if uris.is_empty() {
        icons::draw_cached(g, Icon::Note, r.inset(s(34, dpi)), theme::TEXT_DIM);
        return;
    }
    let gap = s(6, dpi).max(1);
    let tile = ((r.w - gap) / 2).max(1);
    let tile_h = ((r.h - gap) / 2).max(1);
    let rad = s(8, dpi) as f32;
    let spots = [
        Rect::new(r.x, r.y, tile, tile_h),
        Rect::new(r.x + tile + gap, r.y, tile, tile_h),
        Rect::new(r.x, r.y + tile_h + gap, tile, tile_h),
        Rect::new(r.x + tile + gap, r.y + tile_h + gap, tile, tile_h),
    ];
    for (i, tr) in spots.iter().enumerate() {
        let drew = uris
            .get(i)
            .map(|u| draw_cover(app, g, *tr, rad, u))
            .unwrap_or(false);
        if !drew {
            g.fill_round(*tr, rad, theme::CARD_HOVER);
            if i < uris.len() {
                icons::draw_cached(g, Icon::Note, tr.inset(s(16, dpi)), theme::TEXT_DIM);
            }
        }
    }
}

/// Home shelf «Мои миксы»: header with the «ПОДЖАНРЫ» pill, «Пересобрать»
/// button, pager arrows, and up to `app.mix_capacity()` collage cards.
/// Returns nothing: the shelf block has a fixed height (`mixes_shelf_height`).
fn paint_mixes_shelf(app: &mut App, g: &G, c: Rect, dpi: u32, sy: i32) {
    let x0 = c.x + s(widgets::CONTENT_PAD, dpi);
    let row_w = (c.w - 2 * s(widgets::CONTENT_PAD, dpi)).max(0);
    if row_w <= 0 || sy + mixes_shelf_height(dpi) <= c.y || sy >= c.bottom() {
        return;
    }
    let f_h = Font::new(sf(15, dpi), true);
    let title = "Мои миксы";
    let title_w = ((title.chars().count() as f32) * sf(15, dpi) * 0.62).ceil() as i32;
    g.text(title, &f_h, Rect::new(x0, sy, title_w.max(s(40, dpi)), s(24, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);

    // «ПОДЖАНРЫ» pill right after the heading.
    let pill_w = s(86, dpi);
    let pill_h = s(18, dpi);
    let pr = Rect::new(x0 + title_w.max(s(40, dpi)) + s(10, dpi), sy + (s(24, dpi) - pill_h) / 2, pill_w, pill_h);
    g.fill_round(pr, pill_h as f32 / 2.0, theme::mix(theme::CARD, theme::ACCENT, 0.28));
    let f_pill = Font::new(sf(9, dpi), true);
    g.text("ПОДЖАНРЫ", &f_pill, pr, theme::TEXT, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);

    let cap = app.mix_capacity();
    let max_off = app.mixes.len().saturating_sub(cap);
    let off = app.mixes_scroll.min(max_off);
    let arrow = s(24, dpi);
    let arrows_w = if max_off > 0 { arrow * 2 + s(8, dpi) } else { 0 };
    let ref_w = s(118, dpi);
    let ref_h = s(24, dpi);
    let ref_r = Rect::new(x0 + row_w - arrows_w - ref_w, sy, ref_w, ref_h);
    let refresh_hit = Hit::MixesRefresh;
    if app.mixes_building {
        g.fill_round(ref_r, s(8, dpi) as f32, theme::CARD);
        let f = Font::new(sf(11, dpi), false);
        g.text("Собираю…", &f, ref_r, theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    } else {
        let amt = app.hover_amt(&refresh_hit);
        let pressed = app.pressed.as_ref() == Some(&refresh_hit);
        let bg = if pressed { theme::CARD_HOVER } else { theme::mix(theme::CARD, theme::CARD_HOVER, amt) };
        g.fill_round(ref_r, s(8, dpi) as f32, bg);
        let f = Font::new(sf(11, dpi), true);
        g.text("Пересобрать", &f, ref_r, theme::mix(theme::TEXT_DIM, theme::TEXT, amt), TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        add_hit(app, ref_r, c, refresh_hit);
    }
    if max_off > 0 {
        let ay = sy;
        if off > 0 {
            let r = Rect::new(x0 + row_w - arrows_w, ay, arrow, arrow);
            icon_button_clipped(app, g, r, Icon::Back, Hit::MixArrow(-1), theme::TEXT_DIM, dpi, c);
        }
        if off < max_off {
            let r = Rect::new(x0 + row_w - arrow, ay, arrow, arrow);
            icon_button_clipped(app, g, r, Icon::Forward, Hit::MixArrow(1), theme::TEXT_DIM, dpi, c);
        }
    }

    let cy = sy + s(30, dpi);
    let card_w = s(widgets::MIX_CARD, dpi);
    let step = s(widgets::MIX_CARD_STEP, dpi);
    let end = app.mixes.len().min(off + cap);
    let row_clip = Rect::new(x0, cy, row_w, s(MIX_CARD_H, dpi));
    if row_clip.bottom() <= c.y || row_clip.y >= c.bottom() {
        return;
    }
    let row_draw_clip = Rect::new(row_clip.x, row_clip.y.max(c.y), row_clip.w, (row_clip.bottom().min(c.bottom()) - row_clip.y.max(c.y)).max(0));
    let clip_state = g.save_state();
    g.clip(row_draw_clip);
    for idx in off..end {
        let col = (idx - off) as i32;
        let card = Rect::new(x0 + col * step, cy, card_w, s(MIX_CARD_H, dpi));
        let Some(mix) = app.mixes.get(idx).cloned() else { continue };
        let hit = Hit::MixCard(idx);
        let group = HoverGroup::MixCard(idx);
        let hover = app.hover_amt_group(&hit);
        if hover > 0.0 {
            g.fill_round(card, s(12, dpi) as f32, theme::mix(theme::BG, theme::CARD, hover));
        }
        let cover = Rect::new(card.x, card.y, card_w, s(widgets::MIX_CARD, dpi));
        // Card zone goes first so the hover Play button added below is on top.
        add_hit_grouped(app, card, c, hit, group);
        paint_mix_collage(app, g, cover, dpi, &mix.tracks);

        // Sub-genre accent badge (top-left) + stripe along the lower edge.
        let accent = mix.accent | 0xFF00_0000;
        let bw = s(74, dpi);
        let bh = s(18, dpi);
        let badge = Rect::new(cover.x + s(8, dpi), cover.y + s(8, dpi), bw, bh);
        g.fill_round(badge, bh as f32 / 2.0, accent);
        let f_badge = Font::new(sf(9, dpi), true);
        g.text("ПОДЖАНР", &f_badge, badge, mix_accent_text(accent), TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        let stripe = Rect::new(cover.x + s(12, dpi), cover.bottom() - s(6, dpi), (cover.w - s(24, dpi)).max(0), s(4, dpi));
        g.fill_round(stripe, s(2, dpi) as f32, accent);

        // Play button appears on hover in the lower-right corner of the cover.
        let bs = s(40, dpi);
        let br = Rect::new(cover.right() - bs - s(8, dpi), cover.bottom() - bs - s(12, dpi), bs, bs);
        let phit = Hit::MixPlay(idx);
        if hover > 0.01 || app.hover_amt(&phit) > 0.01 || app.pressed.as_ref() == Some(&phit) {
            let ph = app.hover_amt(&phit);
            let pp = app.pressed.as_ref() == Some(&phit);
            let bg = if pp { theme::ACCENT_PRESSED } else { theme::mix(theme::ACCENT, theme::ACCENT_HOVER, ph) };
            g.fill_round(br, bs as f32 / 2.0, bg);
            icons::draw_cached(g, Icon::Play, br.inset(s(12, dpi)), theme::ON_ACCENT);
        }
        add_hit_grouped(app, br, c, phit, group);

        let f_t = Font::new(sf(13, dpi), true);
        let f_s = Font::new(sf(11, dpi), false);
        let tw = card.w;
        g.text(&mix.title, &f_t, Rect::new(card.x, cover.bottom() + s(4, dpi), tw, s(18, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        g.text(&mix.subtitle, &f_s, Rect::new(card.x, cover.bottom() + s(22, dpi), tw, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
    g.restore_state(clip_state);
}

fn paint_home(app: &mut App, g: &G, c: Rect, dpi: u32) {
    if crate::is_spotify_profile() {
        paint_home_spotify(app, g, c, dpi);
        return;
    }
    let login = app.account.as_ref().map(|a| a.login.clone()).unwrap_or_default();
    let title = if login.is_empty() {
        "Добро пожаловать".to_string()
    } else {
        super::greeting(super::local_hour(), &login)
    };
    let n_shelves = app.home_shelf_count();
    let has_mixes = !app.mixes.is_empty();
    let mixes_placeholder = !has_mixes && app.mixes_building;
    let mix_h = if has_mixes {
        mixes_shelf_height(dpi)
    } else if mixes_placeholder {
        s(60, dpi)
    } else {
        0
    };
    let start = s(MIXES_SHELF_TOP, dpi) + mix_h;
    let body_h = if n_shelves > 0 { n_shelves as i32 * shelf_block_h(dpi) } else { s(64, dpi) };
    let total_h = start + body_h + s(12, dpi);
    clamp_scroll(app, Rect::new(c.x, c.y, c.w, c.h), total_h);
    let scroll = app.scroll_px();
    let wc = Rect::new(c.x, c.y - scroll, c.w, c.h);

    g.clip(c);
    paint_header(g, wc, dpi, &title, "Подборки, новинки и продолжение");

    let x = wc.x + s(24, dpi);
    let y = wc.y + s(90, dpi);
    let hero_w = s(300, dpi);
    let hero_h = s(124, dpi);
    let gap = s(16, dpi);
    let right_limit = wc.right() - s(24, dpi);

    // Hero 1: Моя волна.
    let w1 = hero_w.min((right_limit - x).max(0));
    if w1 > s(80, dpi) {
        let r1 = Rect::new(x, y, w1, hero_h);
        paint_hero(
            app,
            g,
            r1,
            c,
            dpi,
            "Моя волна ∞",
            "Персональное радио или по настроению",
            "Слушать",
            Hit::HeroWave,
            Some(Hit::HeroPlay(0)),
            Some(("Создать волну…", Hit::VibeCreate)),
        );
    }
    // Hero 2: Мне нравится.
    let x2 = x + hero_w + gap;
    let w2 = hero_w.min((right_limit - x2).max(0));
    if w2 > s(80, dpi) {
        let n = if app.liked_loaded { app.liked.len() } else { app.snapshot.liked_count as usize };
        let sub = tracks_word(n);
        let r2 = Rect::new(x2, y, w2, hero_h);
        paint_hero(app, g, r2, c, dpi, "Мне нравится", &sub, "Слушать", Hit::HeroLiked, Some(Hit::HeroPlay(1)), None);
    }

    // «Мои миксы»: personal sub-genre mixes between the heroes and Yandex shelves.
    let mix_y = wc.y + s(MIXES_SHELF_TOP, dpi);
    if has_mixes {
        paint_mixes_shelf(app, g, c, dpi, mix_y);
    } else if mixes_placeholder {
        if mix_y + s(60, dpi) > c.y && mix_y < c.bottom() {
            let panel = Rect::new(x, mix_y, (right_limit - x).max(0), s(48, dpi));
            g.fill_round(panel, s(10, dpi) as f32, theme::CARD);
            let f_s = Font::new(sf(12, dpi), false);
            g.text("Собираю миксы по твоим поджанрам…", &f_s, panel, theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        }
    }

    let sy0 = wc.y + start;
    if n_shelves == 0 {
        if sy0 + s(64, dpi) > c.y && sy0 < c.bottom() {
            let panel = Rect::new(x, sy0, (right_limit - x).max(0), s(56, dpi));
            g.fill_round(panel, s(10, dpi) as f32, theme::CARD);
            let f_s = Font::new(sf(12, dpi), false);
            let msg = if app.home_error.is_some() {
                "Нет сети — полки не загружены"
            } else if app.home_loading || app.home_feed_loading {
                "Загрузка…"
            } else {
                "Пока нет полок"
            };
            g.text(msg, &f_s, panel, theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        }
    } else {
        let block = shelf_block_h(dpi);
        for idx in 0..n_shelves {
            let Some(shelf) = app.home_shelf(idx).cloned() else { continue };
            paint_shelf(app, g, c, dpi, idx, &shelf, sy0 + idx as i32 * block);
        }
    }
    g.reset_clip();
}

#[allow(clippy::too_many_arguments)]
fn paint_hero(app: &mut App, g: &G, r: Rect, clip: Rect, dpi: u32, title: &str, sub: &str, action: &str, hit: Hit, play_hit: Option<Hit>, extra: Option<(&str, Hit)>) {
    if r.bottom() <= clip.y || r.y >= clip.bottom() {
        return;
    }
    let hover = app.hover_amt_group(&hit);
    let radius = s(14, dpi) as f32;
    g.fill_round(r, radius, theme::mix(theme::CARD, theme::CARD_HOVER, hover));
    let f_t = Font::new(sf(18, dpi), true);
    let f_s = Font::new(sf(12, dpi), false);
    g.text(title, &f_t, Rect::new(r.x + s(18, dpi), r.y + s(12, dpi), r.w - s(36, dpi), s(24, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    g.text(sub, &f_s, Rect::new(r.x + s(18, dpi), r.y + s(36, dpi), r.w - s(36, dpi), s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    // Action pill inside the card; the rest of the card is the click target.
    let f_a = Font::new(sf(12, dpi), true);
    let ar = Rect::new(r.x + s(18, dpi), r.bottom() - s(40, dpi), s(104, dpi).min(r.w - s(36, dpi)), s(28, dpi));
    let ph = play_hit.as_ref().map(|h| app.hover_amt(h)).unwrap_or(0.0);
    let pp = play_hit.as_ref().map(|h| app.pressed.as_ref() == Some(h)).unwrap_or(false);
    let bg = if pp { theme::ACCENT_PRESSED } else { theme::mix(theme::ACCENT, theme::ACCENT_HOVER, ph) };
    g.fill_round(ar, s(7, dpi) as f32, bg);
    let isz = s(10, dpi);
    icons::draw_cached(g, Icon::Play, Rect::new(ar.x + s(12, dpi), ar.y + (ar.h - isz) / 2, isz, isz), theme::ON_ACCENT);
    g.text(action, &f_a, Rect::new(ar.x + s(12 + 10 + 5, dpi), ar.y, ar.w - s(30, dpi), ar.h), theme::ON_ACCENT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let group = hit.hover_group().unwrap_or(HoverGroup::HeroWave);
    add_hit_grouped(app, r, clip, hit, group);
    if let Some(ph_hit) = play_hit {
        add_hit_grouped(app, ar, clip, ph_hit, group);
    }
    if let Some((label, ehit)) = extra {
        let ew = s(138, dpi).min(r.right() - s(18, dpi) - (ar.right() + s(8, dpi)));
        if ew > s(40, dpi) {
            let er = Rect::new(ar.right() + s(8, dpi), ar.y, ew, ar.h);
            let eh = app.hover_amt(&ehit);
            let ep = app.pressed.as_ref() == Some(&ehit);
            let ebg = if ep { theme::CARD_HOVER } else { theme::mix(theme::PANEL, theme::CARD_HOVER, eh) };
            let efg = if ep { theme::TEXT } else { theme::mix(theme::TEXT_DIM, theme::TEXT, eh) };
            g.fill_round(er, s(7, dpi) as f32, ebg);
            g.text(label, &f_a, er, efg, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            add_hit_grouped(app, er, clip, ehit, group);
        }
    }
}

fn paint_search(app: &mut App, g: &G, c: Rect, dpi: u32) {
    let x = c.x + s(24, dpi);
    let w_all = (c.w - s(48, dpi)).max(0);
    if app.search_query.is_empty() {
        paint_header(g, c, dpi, "Поиск", "Треки, альбомы, исполнители и плейлисты");
        let mut y = c.y + s(88, dpi);
        let f_h = Font::new(sf(14, dpi), true);
        g.text("История поиска", &f_h, Rect::new(x, y, w_all, s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        y += s(30, dpi);
        let history = app.search_history.clone();
        if history.is_empty() {
            message(g, x, y, w_all, dpi, "Введите запрос…", theme::TEXT_DIM);
        } else {
            let f = Font::new(sf(12, dpi), false);
            let row_h = s(36, dpi);
            for (i, q) in history.iter().enumerate() {
                let r = Rect::new(x, y + i as i32 * row_h, w_all, row_h);
                if r.y + row_h > c.bottom() - s(8, dpi) {
                    break;
                }
                let hit = Hit::SearchHistory(i);
                let amt = app.hover_amt(&hit);
                if amt > 0.0 {
                    g.fill_round(r, s(8, dpi) as f32, theme::mix(theme::BG, theme::CARD, amt));
                }
                let isz = s(14, dpi);
                let col = theme::mix(theme::TEXT_DIM, theme::TEXT, amt);
                icons::draw_cached(g, Icon::Search, Rect::new(r.x + s(10, dpi), r.y + (row_h - isz) / 2, isz, isz), col);
                g.text(q, &f, Rect::new(r.x + s(34, dpi), r.y, (r.w - s(44, dpi)).max(0), row_h), col, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
                add_hit(app, r, c, hit);
            }
        }
        return;
    }

    let pill_y = c.y + s(14, dpi);
    let pill_h = s(28, dpi);
    let defs = [("Все", 60), ("Треки", 72), ("Альбомы", 88), ("Исполнители", 118), ("Плейлисты", 102)];
    let mut px = x;
    let tab = app.search_tab.min(4);
    for (i, (label, w)) in defs.iter().enumerate() {
        let r = Rect::new(px, pill_y, s(*w, dpi), pill_h);
        pill(app, g, r, label, tab == i, Hit::SearchTab(i), dpi, c);
        px = r.right() + s(8, dpi);
    }
    let top = pill_y + pill_h + s(10, dpi);
    let area = Rect::new(c.x, top, c.w, (c.bottom() - top).max(0));
    if area.h <= s(24, dpi) {
        return;
    }
    if let Some(e) = app.search_error.clone() {
        message(g, x, area.y + s(16, dpi), w_all, dpi, &format!("Ошибка поиска: {e}"), theme::ERROR);
        return;
    }
    let Some(res) = app.search_results.clone() else {
        let msg = if app.search_loading { "Ищем…" } else { "Введите запрос…" };
        message(g, x, area.y + s(16, dpi), w_all, dpi, msg, theme::TEXT_DIM);
        return;
    };
    match tab {
        1 => {
            if res.tracks.is_empty() {
                message(g, x, area.y + s(16, dpi), w_all, dpi, "Ничего не найдено", theme::TEXT_DIM);
            } else {
                paint_rows(app, g, c, dpi, top);
            }
        }
        2 | 3 | 4 => {
            let cards: Vec<(usize, api::Card)> = match tab {
                2 => res.albums.iter().enumerate().map(|(i, a)| (i, api::Card::Album(a.clone()))).collect(),
                3 => res.artists.iter().enumerate().map(|(i, a)| (i, api::Card::Artist(a.clone()))).collect(),
                _ => res.playlists.iter().enumerate().map(|(i, p)| (i, api::Card::Playlist(p.clone()))).collect(),
            };
            paint_card_grid_area(app, g, area, dpi, tab - 1, &cards, "Ничего не найдено");
        }
        _ => paint_search_all(app, g, area, dpi, &res),
    }
}

fn paint_search_all(app: &mut App, g: &G, area: Rect, dpi: u32, res: &api::SearchResults) {
    let empty = res.best.is_none() && res.tracks.is_empty() && res.albums.is_empty() && res.artists.is_empty() && res.playlists.is_empty();
    if empty {
        message(g, area.x + s(24, dpi), area.y + s(16, dpi), (area.w - s(48, dpi)).max(0), dpi, "Ничего не найдено", theme::TEXT_DIM);
        return;
    }
    let x0 = area.x + s(widgets::CONTENT_PAD, dpi);
    let w0 = (area.w - 2 * s(widgets::CONTENT_PAD, dpi)).max(0);
    let header_h = s(28, dpi);
    let gap = s(16, dpi);
    let card_area_h = card_h(dpi) + gap;
    let row_h = s(56, dpi);
    let tracks_shown = res.tracks.len().min(4);

    let mut total = s(4, dpi);
    if res.best.is_some() {
        total += header_h + card_area_h;
    }
    if tracks_shown > 0 {
        total += header_h + tracks_shown as i32 * row_h + gap;
    }
    for non_empty in [!res.albums.is_empty(), !res.artists.is_empty(), !res.playlists.is_empty()] {
        if non_empty {
            total += header_h + card_area_h;
        }
    }
    total += s(8, dpi);

    clamp_scroll(app, area, total);
    let scroll = app.scroll_px();
    let step_x = s(widgets::CARD_STEP, dpi);
    let ch = card_h(dpi);
    g.clip(area);
    let mut y = area.y + s(4, dpi) - scroll;

    if let Some(best) = &res.best {
        section_header(app, g, area, dpi, x0, y, w0, "Лучший результат", None);
        y += header_h;
        let r = Rect::new(x0, y, s(widgets::CARD, dpi), ch);
        if r.bottom() > area.y && r.y < area.bottom() {
            draw_grid_card(app, g, r, dpi, best, Hit::GridCard { section: 0, index: 0 }, area);
        }
        y += card_area_h;
    }
    if tracks_shown > 0 {
        section_header(app, g, area, dpi, x0, y, w0, "Треки", if res.tracks.len() > 4 { Some(1) } else { None });
        y += header_h;
        y += paint_track_list(app, g, area, dpi, area.x + s(12, dpi), (area.w - s(24, dpi)).max(0), y, &res.tracks[..tracks_shown], 0);
        y += gap;
    }

    let sections: [(&str, usize, usize, bool, Vec<(usize, api::Card)>); 3] = [
        (
            "Альбомы",
            2,
            1,
            res.albums.len() > 4,
            res.albums.iter().take(4).enumerate().map(|(i, a)| (i, api::Card::Album(a.clone()))).collect(),
        ),
        (
            "Исполнители",
            3,
            2,
            res.artists.len() > 4,
            res.artists.iter().take(4).enumerate().map(|(i, a)| (i, api::Card::Artist(a.clone()))).collect(),
        ),
        (
            "Плейлисты",
            4,
            3,
            res.playlists.len() > 4,
            res.playlists.iter().take(4).enumerate().map(|(i, p)| (i, api::Card::Playlist(p.clone()))).collect(),
        ),
    ];
    for (title, tab, section, more, cards) in sections {
        if cards.is_empty() {
            continue;
        }
        section_header(app, g, area, dpi, x0, y, w0, title, if more { Some(tab) } else { None });
        y += header_h;
        for (i, card) in &cards {
            let r = Rect::new(x0 + *i as i32 * step_x, y, s(widgets::CARD, dpi), ch);
            if r.y < area.bottom() && r.bottom() > area.y {
                draw_grid_card(app, g, r, dpi, card, Hit::GridCard { section, index: *i }, area);
            }
        }
        y += card_area_h;
    }
    g.reset_clip();
}

fn paint_collection(app: &mut App, g: &G, c: Rect, dpi: u32) {
    if crate::is_spotify_profile() {
        paint_collection_spotify(app, g, c, dpi);
        return;
    }
    let x = c.x + s(24, dpi);
    let tab = app.collection_tab.min(3);
    let n = if app.liked_loaded { app.liked.len() } else { app.snapshot.liked_count as usize };
    let subtitle = match tab {
        COL_TAB_OVERVIEW => "Мне нравится и ваши плейлисты".to_string(),
        COL_TAB_TRACKS => {
            if n == 0 {
                "Мне нравится · Пока пусто".to_string()
            } else {
                format!("Мне нравится · {}", tracks_word(n))
            }
        }
        COL_TAB_ALBUMS => "Альбомы, которым вы поставили лайк".to_string(),
        _ => "Любимые исполнители".to_string(),
    };
    paint_header(g, c, dpi, "Коллекция", &subtitle);

    let pill_y = c.y + s(80, dpi);
    let pill_h = s(28, dpi);
    let defs = [("Обзор", 72), ("Треки", 68), ("Альбомы", 84), ("Исполнители", 116)];
    let mut px = x;
    for (i, (label, w)) in defs.iter().enumerate() {
        let r = Rect::new(px, pill_y, s(*w, dpi), pill_h);
        pill(app, g, r, label, tab == i, Hit::CollectionTab(i), dpi, c);
        px = r.right() + s(8, dpi);
    }
    if tab == COL_TAB_TRACKS {
        let bh = s(30, dpi);
        let by = pill_y - s(1, dpi);
        let bw1 = s(112, dpi);
        let bw2 = s(132, dpi);
        let r2 = Rect::new(c.right() - s(24, dpi) - bw2, by, bw2, bh);
        let r1 = Rect::new(r2.x - s(10, dpi) - bw1, by, bw1, bh);
        if r1.x > px + s(8, dpi) {
            button(app, g, r1, "Слушать", Some(Icon::Play), Hit::PlayAll, true, dpi);
            button(app, g, r2, "Перемешать", None, Hit::ShuffleAll, false, dpi);
        }
    }
    let top = pill_y + pill_h + s(10, dpi);
    let area = Rect::new(c.x, top, c.w, (c.bottom() - top).max(0));
    if area.h <= 0 {
        return;
    }
    if tab == COL_TAB_TRACKS {
        paint_rows(app, g, c, dpi, top);
        return;
    }
    if tab != COL_TAB_OVERVIEW {
        let cards: Option<Vec<(usize, api::Card)>> = match tab {
            COL_TAB_ALBUMS => app.col_albums.as_ref().map(|v| v.iter().enumerate().map(|(i, a)| (i, api::Card::Album(a.clone()))).collect()),
            COL_TAB_ARTISTS => app.col_artists.as_ref().map(|v| v.iter().enumerate().map(|(i, a)| (i, api::Card::Artist(a.clone()))).collect()),
            _ => None,
        };
        let Some(cards) = cards else {
            let (msg, col) = match &app.col_error {
                Some(e) => (format!("Ошибка: {e}"), theme::ERROR),
                None => ("Загрузка…".to_string(), theme::TEXT_DIM),
            };
            message(g, x, area.y + s(16, dpi), (c.w - s(48, dpi)).max(0), dpi, &msg, col);
            return;
        };
        paint_card_grid_area(app, g, area, dpi, tab, &cards, "Пока пусто");
        return;
    }

    // Вкладка «Обзор»: карточка «Мне нравится» и сетка всех плейлистов.
    let liked_cards: Option<Vec<(usize, api::Card)>> = app
        .col_playlists
        .as_ref()
        .map(|v| v.iter().enumerate().map(|(i, p)| (i, api::Card::Playlist(p.clone()))).collect());
    let cols = widgets::grid_cols(area.w, dpi).max(1);
    let liked_h = s(96, dpi);
    let sec_gap = s(16, dpi);
    let sec_h = s(24, dpi);
    let grid_gap = s(8, dpi);
    let grid_top_off = liked_h + sec_gap + sec_h + grid_gap;
    let grid_h = match &liked_cards {
        Some(v) if !v.is_empty() => widgets::grid_rows(v.len(), cols) as i32 * grid_step_y(dpi),
        _ => 0,
    };
    let total = grid_top_off + if grid_h > 0 { grid_h + s(12, dpi) } else { s(56, dpi) };
    clamp_scroll(app, area, total);
    let scroll = app.scroll_px();
    let top_y = area.y - scroll;
    let pad = s(24, dpi);
    let card_w = (area.w - pad * 2).max(0);
    let liked_rect = Rect::new(area.x + pad, top_y, card_w, liked_h);

    g.clip(area);
    // Карточка «Мне нравится».
    g.fill_gradient(liked_rect, s(14, dpi) as f32, theme::ACCENT, theme::mix(theme::ACCENT, theme::CARD, 0.45), false);
    add_hit(app, liked_rect, area, Hit::CollectionLiked);
    let cov = s(64, dpi);
    let cov_r = Rect::new(liked_rect.x + s(16, dpi), liked_rect.y + (liked_h - cov) / 2, cov, cov);
    g.fill_round(cov_r, s(12, dpi) as f32, theme::mix(theme::ACCENT, 0xFFFFFFFF, 0.18));
    icons::draw_cached(g, Icon::Heart(true), cov_r.inset(s(16, dpi)), theme::ON_ACCENT);
    let tx = cov_r.right() + s(16, dpi);
    let f_title = Font::new(sf(18, dpi), true);
    let f_sub = Font::new(sf(12, dpi), false);
    let text_w = (liked_rect.right() - s(250, dpi) - tx).max(s(120, dpi));
    g.text("Мне нравится", &f_title, Rect::new(tx, liked_rect.y + s(22, dpi), text_w, s(26, dpi)), theme::ON_ACCENT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let sub = if n == 0 { "Пока пусто".to_string() } else { tracks_word(n) };
    g.text(&sub, &f_sub, Rect::new(tx, liked_rect.y + s(50, dpi), text_w, s(18, dpi)), theme::mix(theme::ON_ACCENT, theme::ACCENT, 0.15), TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);

    let bh = s(30, dpi);
    let bw1 = s(112, dpi);
    let bw2 = s(132, dpi);
    let by = liked_rect.y + (liked_h - bh) / 2;
    let r2 = Rect::new(liked_rect.right() - s(16, dpi) - bw2, by, bw2, bh);
    let r1 = Rect::new(r2.x - s(10, dpi) - bw1, by, bw1, bh);
    if r1.x > tx + s(40, dpi) || card_w >= s(560, dpi) {
        button_clipped(app, g, r1, "Слушать", Some(Icon::Play), Hit::PlayAll, true, dpi, area);
        button_clipped(app, g, r2, "Перемешать", None, Hit::ShuffleAll, false, dpi, area);
    }

    // Заголовок секции «Плейлисты» и сетка карточек.
    let x0 = area.x + s(widgets::CONTENT_PAD, dpi);
    let sec_y = liked_rect.bottom() + sec_gap;
    let f_sec = Font::new(sf(14, dpi), true);
    g.text("Плейлисты", &f_sec, Rect::new(x0, sec_y, (area.right() - pad - x0).max(0), sec_h), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let grid_top = sec_y + sec_h + grid_gap;
    match &liked_cards {
        Some(cards) if cards.is_empty() => {
            message(g, x0, grid_top + s(8, dpi), (area.w - s(48, dpi)).max(0), dpi, "Плейлистов пока нет", theme::TEXT_DIM);
        }
        Some(cards) => {
            paint_grid(app, g, area, dpi, grid_top, 0, cards);
        }
        None => {
            let (msg, col) = match &app.col_error {
                Some(e) => (format!("Ошибка: {e}"), theme::ERROR),
                None => ("Загрузка…".to_string(), theme::TEXT_DIM),
            };
            message(g, x0, grid_top + s(8, dpi), (area.w - s(48, dpi)).max(0), dpi, &msg, col);
        }
    }
    g.reset_clip();
}

fn paint_album(app: &mut App, g: &G, c: Rect, dpi: u32, id: &str) {
    let x = c.x + s(24, dpi);
    let y = c.y + s(18, dpi);
    let cover = s(168, dpi);
    let cr = Rect::new(x, y, cover, cover);
    let cov_radius = s(12, dpi) as f32;
    g.fill_round(cr, cov_radius, theme::CARD);

    let tx = cr.right() + s(18, dpi);
    let tw = (c.right() - s(24, dpi) - tx).max(0);
    let data = app.album_data.as_ref().filter(|(a, _)| a.id == id).cloned();
    let drew = data.as_ref().map(|(a, _)| draw_cover(app, g, cr, cov_radius, &a.cover_uri)).unwrap_or(false);
    if !drew {
        icons::draw_cached(g, Icon::Note, cr.inset(s(52, dpi)), theme::TEXT_DIM);
    }
    let Some((album, tracks)) = data else {
        let (msg, col) = match &app.album_error {
            Some(e) => (format!("Не удалось загрузить альбом: {e}"), theme::ERROR),
            None => ("Загрузка…".to_string(), theme::TEXT_DIM),
        };
        message(g, tx, y + s(20, dpi), tw, dpi, &msg, col);
        return;
    };
    if tw <= 0 {
        return;
    }

    let f_title = Font::new(sf(22, dpi), true);
    let title_fit = fit_two_lines(&album.title, tw, sf(22, dpi));
    let two_lines = title_fit.contains('\n');
    g.text(&title_fit, &f_title, Rect::new(tx, y, tw, s(56, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::ELLIPSIS);
    let dy = if two_lines { s(26, dpi) } else { 0 };

    let link = Hit::ArtistLink(std::sync::Arc::from(album.artist_id.as_str()));
    let lh = if album.artist_id.is_empty() { 0.0 } else { app.hover_amt(&link) };
    let artists = if album.artists.is_empty() { "Исполнитель неизвестен".to_string() } else { album.artists.clone() };
    let ar = Rect::new(tx, y + s(58, dpi) + dy, tw, s(18, dpi));
    let f_artist = Font::new(sf(12, dpi), !album.artist_id.is_empty());
    let artist_col = if album.artist_id.is_empty() { theme::TEXT_DIM } else { theme::mix(theme::TEXT, theme::ACCENT, lh) };
    g.text(&artists, &f_artist, ar, artist_col, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    if !album.artist_id.is_empty() {
        app.hits.add(ar, link);
    }
    let count = (album.track_count as usize).max(tracks.len());
    let meta = if album.year > 0 { format!("{} · {}", album.year, tracks_word(count)) } else { tracks_word(count) };
    let f_meta = Font::new(sf(11, dpi), false);
    g.text(&meta, &f_meta, Rect::new(tx, y + s(80, dpi) + dy, tw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);

    let bh = s(30, dpi);
    let by = cr.bottom() - bh;
    let r1 = Rect::new(tx, by, s(112, dpi).min(tw), bh);
    button(app, g, r1, "Слушать", Some(Icon::Play), Hit::AlbumPlay, true, dpi);
    let r2x = r1.right() + s(10, dpi);
    let w2 = s(124, dpi).min((tx + tw - r2x).max(0));
    if w2 > s(60, dpi) {
        button(app, g, Rect::new(r2x, by, w2, bh), "Перемешать", None, Hit::AlbumShuffle, false, dpi);
    }
    paint_rows(app, g, c, dpi, cr.bottom() + s(14, dpi));
}

fn paint_artist(app: &mut App, g: &G, c: Rect, dpi: u32, id: &str) {
    let x = c.x + s(24, dpi);
    let y = c.y + s(16, dpi);
    let cover = s(140, dpi);
    let cr = Rect::new(x, y, cover, cover);
    let cov_radius = cover as f32 / 2.0;
    g.fill_round(cr, cov_radius, theme::CARD);
    let tx = cr.right() + s(18, dpi);
    let tw = (c.right() - s(24, dpi) - tx).max(0);
    let page = app.artist_data.as_ref().filter(|p| p.artist.id == id).cloned();
    let drew = page.as_ref().map(|p| draw_cover(app, g, cr, cov_radius, &p.artist.cover_uri)).unwrap_or(false);
    if !drew {
        icons::draw_cached(g, Icon::Note, cr.inset(s(44, dpi)), theme::TEXT_DIM);
    }
    let Some(page) = page else {
        let (msg, col) = match &app.artist_error {
            Some(e) => (format!("Не удалось загрузить исполнителя: {e}"), theme::ERROR),
            None => ("Загрузка…".to_string(), theme::TEXT_DIM),
        };
        message(g, tx, y + s(20, dpi), tw, dpi, &msg, col);
        return;
    };
    if tw <= 0 {
        return;
    }

    let f_title = Font::new(sf(24, dpi), true);
    g.text(&page.artist.name, &f_title, Rect::new(tx, y + s(4, dpi), tw, s(34, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let genres = page.artist.genres.join(", ");
    if !genres.is_empty() {
        let f_sub = Font::new(sf(12, dpi), false);
        g.text(&genres, &f_sub, Rect::new(tx, y + s(42, dpi), tw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
    let bh = s(30, dpi);
    let by = cr.bottom() - bh;
    let r1 = Rect::new(tx, by, s(112, dpi).min(tw), bh);
    button(app, g, r1, "Слушать", Some(Icon::Play), Hit::ArtistPlay, true, dpi);
    let r2x = r1.right() + s(10, dpi);
    let w2 = s(124, dpi).min((tx + tw - r2x).max(0));
    if w2 > s(60, dpi) {
        button(app, g, Rect::new(r2x, by, w2, bh), "Перемешать", None, Hit::ArtistShuffle, false, dpi);
    }

    let top = cr.bottom() + s(12, dpi);
    let area = Rect::new(c.x, top, c.w, (c.bottom() - top).max(0));
    if area.h <= s(24, dpi) {
        return;
    }
    let x0 = area.x + s(widgets::CONTENT_PAD, dpi);
    let w0 = (area.w - 2 * s(widgets::CONTENT_PAD, dpi)).max(0);
    let header_h = s(28, dpi);
    let gap = s(16, dpi);
    let top_tracks = page.tracks.len().min(10);
    let albums: Vec<(usize, api::Card)> = page.albums.iter().take(20).enumerate().map(|(i, a)| (i, api::Card::Album(a.clone()))).collect();
    let similar: Vec<(usize, api::Card)> = page.similar.iter().take(12).enumerate().map(|(i, a)| (i, api::Card::Artist(a.clone()))).collect();
    let cols = widgets::grid_cols(area.w, dpi).max(1);
    let tracks_h = if top_tracks > 0 { header_h + top_tracks as i32 * s(56, dpi) + gap } else { 0 };
    let albums_h = if albums.is_empty() { 0 } else { header_h + widgets::grid_rows(albums.len(), cols) as i32 * grid_step_y(dpi) + gap };
    let similar_h = if similar.is_empty() { 0 } else { header_h + widgets::grid_rows(similar.len(), cols) as i32 * grid_step_y(dpi) + gap };
    if tracks_h + albums_h + similar_h == 0 {
        message(g, x, area.y + s(16, dpi), (c.w - s(48, dpi)).max(0), dpi, "Пока пусто", theme::TEXT_DIM);
        return;
    }
    let total = s(4, dpi) + tracks_h + albums_h + similar_h + s(8, dpi);
    clamp_scroll(app, area, total);
    let scroll = app.scroll_px();
    g.clip(area);
    let mut wy = area.y + s(4, dpi) - scroll;
    if top_tracks > 0 {
        section_header(app, g, area, dpi, x0, wy, w0, "Популярные треки", None);
        wy += header_h;
        wy += paint_track_list(app, g, area, dpi, area.x + s(12, dpi), (area.w - s(24, dpi)).max(0), wy, &page.tracks[..top_tracks], 0);
        wy += gap;
    }
    if !albums.is_empty() {
        section_header(app, g, area, dpi, x0, wy, w0, "Альбомы", None);
        wy += header_h;
        wy += paint_grid(app, g, area, dpi, wy, 3, &albums) + gap;
    }
    if !similar.is_empty() {
        section_header(app, g, area, dpi, x0, wy, w0, "Похожие исполнители", None);
        wy += header_h;
        paint_grid(app, g, area, dpi, wy, 4, &similar);
    }
    g.reset_clip();
}

fn paint_wave(app: &mut App, g: &G, c: Rect, dpi: u32) {
    let by = super::wave_buttons_top(c, dpi);
    let bh = s(30, dpi);
    if app.vibe_prompt.is_none() {
        if let Some(tw) = app.track_wave.clone() {
            let sub = if tw.artist.trim().is_empty() {
                format!("По треку: «{}»", tw.title)
            } else {
                format!("По треку: {} — {}", tw.artist, tw.title)
            };
            paint_header(g, c, dpi, "Моя волна по треку", &sub);
            let r1 = Rect::new(c.x + s(24, dpi), by, s(112, dpi), bh);
            button(app, g, r1, "Слушать", Some(Icon::Play), Hit::PlayAll, true, dpi);
            let r2 = Rect::new(r1.right() + s(10, dpi), by, s(150, dpi), bh);
            button(app, g, r2, "Обновить волну", None, Hit::WaveRefresh, false, dpi);
            let r3 = Rect::new(r2.right() + s(10, dpi), by, s(132, dpi), bh);
            button(app, g, r3, "Встряхнуть", Some(Icon::Shuffle), Hit::WaveShake, false, dpi);
            let r4 = Rect::new(r3.right() + s(10, dpi), by, s(122, dpi), bh);
            button(app, g, r4, "Моя волна", None, Hit::WavePersonal, false, dpi);
        } else {
            paint_header(g, c, dpi, "Моя волна ∞", "Персональное радио");
            let r1 = Rect::new(c.x + s(24, dpi), by, s(112, dpi), bh);
            button(app, g, r1, "Слушать", Some(Icon::Play), Hit::PlayAll, true, dpi);
            let r2 = Rect::new(r1.right() + s(10, dpi), by, s(150, dpi), bh);
            button(app, g, r2, "Обновить волну", None, Hit::WaveRefresh, false, dpi);
            let r3 = Rect::new(r2.right() + s(10, dpi), by, s(132, dpi), bh);
            button(app, g, r3, "Встряхнуть", Some(Icon::Shuffle), Hit::WaveShake, false, dpi);
        }
    } else {
        let title = if app.vibe_title.is_empty() {
            "Волна по настроению".to_string()
        } else {
            app.vibe_title.clone()
        };
        let labels: Vec<&str> = app
            .vibe_stations
            .iter()
            .map(|id| {
                crate::wave_plan::station_catalog()
                    .iter()
                    .find(|(sid, _)| sid == id)
                    .map(|(_, label)| *label)
                    .unwrap_or(id.as_str())
            })
            .collect();
        let prompt = app.vibe_prompt.clone().unwrap_or_default();
        let mood_part = app
            .vibe_mood
            .as_deref()
            .map(crate::wave_plan::mood_label)
            .filter(|l| !l.is_empty())
            .map(|l| format!(" · настроение: {l}"))
            .unwrap_or_default();
        let sub = if labels.is_empty() {
            format!("По настроению: {prompt}{mood_part}")
        } else {
            format!("По настроению: {prompt}{mood_part} · станции: {}", labels.join(", "))
        };
        paint_header(g, c, dpi, &title, &sub);
        let r1 = Rect::new(c.x + s(24, dpi), by, s(112, dpi), bh);
        button(app, g, r1, "Слушать", Some(Icon::Play), Hit::PlayAll, true, dpi);
        let r2 = Rect::new(r1.right() + s(10, dpi), by, s(112, dpi), bh);
        button(app, g, r2, "Обновить", None, Hit::WaveRefresh, false, dpi);
        let r3 = Rect::new(r2.right() + s(10, dpi), by, s(132, dpi), bh);
        button(app, g, r3, "Встряхнуть", Some(Icon::Shuffle), Hit::WaveShake, false, dpi);
        let r4 = Rect::new(r3.right() + s(10, dpi), by, s(168, dpi), bh);
        button(app, g, r4, "Изменить настроение…", None, Hit::VibeEdit, false, dpi);
        let r5 = Rect::new(r4.right() + s(10, dpi), by, s(122, dpi), bh);
        button(app, g, r5, "Моя волна", None, Hit::WavePersonal, false, dpi);
    }
    let lay = widgets::vibe_layout(c, dpi, by);
    paint_vibe_inline(app, g, c, dpi, &lay);
    let mut top = if app.vibe_panel_open { lay.rows_top_open } else { lay.rows_top_closed };
    if !app.vibe_panel_open {
        if let Some(msg) = app.vibe_panel_msg.clone() {
            let ready = super::ai_wave_ready(&app.settings.ai_wave);
            let x = c.x + s(24, dpi);
            let mr = Rect::new(x, top, (c.right() - s(24, dpi) - x).max(1), s(18, dpi));
            let f = Font::new(sf(11, dpi), !ready);
            g.text(
                &msg,
                &f,
                mr,
                if ready { theme::ERROR } else { theme::ACCENT },
                TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
            );
            if !ready {
                add_hit(app, mr, c, Hit::VibeOpenSettings);
            }
            top += s(24, dpi);
        }
    }
    if app.vibe_prompt.is_some() {
        let x = c.x + s(24, dpi);
        let w = (c.w - s(48, dpi)).max(1);
        let mut shown = false;
        if app.vibe_planning {
            message(g, x, top, w, dpi, "ИИ подбирает станции под настроение…", theme::TEXT_DIM);
            top += s(22, dpi);
            shown = true;
        } else if let Some(st) = &app.vibe_status {
            message(g, x, top, w, dpi, st, theme::ACCENT);
            top += s(22, dpi);
            shown = true;
        }
        if let Some(note) = &app.vibe_note {
            message(g, x, top, w, dpi, note, theme::TEXT_DIM);
            top += s(22, dpi);
            shown = true;
        }
        if shown {
            top += s(6, dpi);
        }
    }
    let has_radios = !app.saved_radios.is_empty();
    if !has_radios {
        paint_rows(app, g, c, dpi, top);
        return;
    }
    let n = app.rows.len();
    let row_h = s(56, dpi);
    let sep_h = if wave_rows_have_sep(app) { s(24, dpi) } else { 0 };
    let base_rows = if n == 0 { s(56, dpi) } else { n as i32 * row_h + sep_h };
    let gap = s(16, dpi);
    let sec_head = s(24, dpi);
    let sec_bottom = s(18, dpi);
    let section_h = sec_head + app.saved_radios.len() as i32 * row_h + sec_bottom;
    let extra_h = gap + section_h;
    paint_rows_ext(app, g, c, dpi, top, extra_h);
    let list = Rect::new(c.x + s(12, dpi), top, (c.w - s(24, dpi)).max(0), (c.bottom() - top).max(0));
    let total = base_rows + extra_h;
    clamp_scroll(app, list, total);
    let scroll = app.scroll_px();
    let footer_top = top + base_rows + gap - scroll;
    let y0 = footer_top + sec_head;
    if y0 + app.saved_radios.len() as i32 * row_h > list.y && footer_top < list.bottom() {
        g.clip(list);
        if footer_top + sec_head > list.y {
            let f_sec = Font::new(sf(10, dpi), true);
            g.text(
                "МОИ РАДИО",
                &f_sec,
                Rect::new(list.x + s(8, dpi), footer_top, list.w - s(16, dpi), sec_head),
                theme::TEXT_DIM,
                TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
            );
        }
        let radios = app.saved_radios.clone();
        let f_title = Font::new(sf(13, dpi), true);
        let f_sub = Font::new(sf(11, dpi), false);
        for (idx, radio) in radios.iter().enumerate() {
            let y = y0 + idx as i32 * row_h;
            if y >= list.bottom() {
                break;
            }
            if y + row_h <= list.y {
                continue;
            }
            let r = Rect::new(list.x, y, list.w, row_h);
            let hit = Hit::RadioRow(idx);
            let amt = app.hover_amt(&hit);
            if amt > 0.0 {
                g.fill_round(Rect::new(r.x + s(4, dpi), r.y + s(2, dpi), r.w - s(8, dpi), r.h - s(4, dpi)), s(8, dpi) as f32, theme::mix(theme::BG, theme::CARD, amt));
            }
            let cs = s(38, dpi);
            let cr = Rect::new(r.x + s(18, dpi), r.y + (r.h - cs) / 2, cs, cs);
            let crad = s(6, dpi) as f32;
            if !draw_cover(app, g, cr, crad, &radio.seed.cover_uri) {
                g.fill_round(cr, crad, theme::CARD);
                icons::draw_cached(g, Icon::Shuffle, cr.inset(s(10, dpi)), theme::TEXT_DIM);
            }
            let tx = cr.right() + s(12, dpi);
            let tw = (r.right() - s(12, dpi) - tx).max(0);
            let label = crate::radios::list_title(radio);
            g.text(&label, &f_title, Rect::new(tx, r.y + s(7, dpi), tw, s(20, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            let sub = tracks_word(radio.tracks.len());
            g.text(&sub, &f_sub, Rect::new(tx, r.y + s(28, dpi), tw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            add_hit(app, r, list, hit);
        }
        g.reset_clip();
    }
}

/// Есть ли в текущем списке «Моей волны» разделитель радио-хвоста.
fn wave_rows_have_sep(app: &App) -> bool {
    let n = app.rows.len();
    if n == 0 || app.queue_ctx.as_ref() != Some(&app.view) {
        return false;
    }
    let Some(q) = app.queue.as_ref() else { return false };
    if q.items.len() < n || !q.items.iter().zip(app.rows.iter()).all(|(a, b)| a.id == b.id) {
        return false;
    }
    let mut p = n;
    while p > 0 && q.is_radio_item(p - 1) {
        p -= 1;
    }
    p > 0 && p < n
}

/// Collapsible «Подобрать станции с помощью ИИ» strip and its expanded panel:
/// accent headline, framed native multiline input, preset tabs, the submit
/// button and one row of gradient preset cards paged by the up/down arrows.
fn paint_vibe_inline(app: &mut App, g: &G, c: Rect, dpi: u32, lay: &widgets::VibeLayout) {
    let open = app.vibe_panel_open;
    let tab = lay.tab;
    let th = Hit::VibeToggle;
    let amt = app.hover_amt(&th);
    g.fill_round(tab, s(10, dpi) as f32, theme::mix(theme::CARD, theme::CARD_HOVER, amt));
    g.stroke_round(
        tab,
        s(10, dpi) as f32,
        if open { theme::ACCENT } else { theme::BORDER },
        s(1, dpi) as f32,
    );
    let isz = s(16, dpi);
    let icon_r = Rect::new(tab.x + s(12, dpi), tab.y + (tab.h - isz) / 2, isz, isz);
    icons::draw_cached(g, Icon::Note, icon_r, theme::ACCENT);
    let f_tab = Font::new(sf(12, dpi), true);
    g.text(
        widgets::VIBE_TAB_LABEL,
        &f_tab,
        Rect::new(icon_r.right() + s(8, dpi), tab.y, (tab.w - s(52, dpi)).max(0), tab.h),
        theme::TEXT,
        TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
    );
    let cx = tab.right() - s(18, dpi);
    let cy = tab.y + tab.h / 2;
    let k = s(4, dpi).max(3);
    let chevron = if open {
        [(cx - k, cy + k / 2), (cx + k, cy + k / 2), (cx, cy - k)]
    } else {
        [(cx - k, cy - k / 2), (cx + k, cy - k / 2), (cx, cy + k)]
    };
    g.fill_poly(&chevron, theme::TEXT_DIM);
    add_hit(app, tab, c, th);
    if !open {
        return;
    }
    let p = lay.panel;
    g.fill_round(p, s(12, dpi) as f32, theme::CARD);
    g.stroke_round(p, s(12, dpi) as f32, theme::BORDER, s(1, dpi) as f32);
    let f_head = Font::new(sf(14, dpi), true);
    g.text(
        widgets::VIBE_HEADLINE,
        &f_head,
        lay.headline,
        theme::ACCENT,
        TextFlags::LEFT | TextFlags::VCENTER | TextFlags::WRAP,
    );
    // Frame for the native multiline EDIT (the control itself is a child window).
    g.fill_round(lay.edit_frame, s(8, dpi) as f32, theme::PANEL);
    g.stroke_round(lay.edit_frame, s(8, dpi) as f32, theme::BORDER, s(1, dpi) as f32);
    let f_hint = Font::new(sf(10, dpi), false);
    if let Some(msg) = &app.vibe_panel_msg {
        g.text(msg, &f_hint, lay.hint, theme::ERROR, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    } else {
        g.text(
            "Enter — подобрать, Shift+Enter — новая строка",
            &f_hint,
            lay.hint,
            theme::TEXT_DIM,
            TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
        );
    }
    let f_pill = Font::new(sf(11, dpi), false);
    for (i, tr) in lay.tabs.iter().enumerate() {
        let h = Hit::VibeTab(i);
        let ta = app.hover_amt(&h);
        let active = app.vibe_tab == i;
        let bg = if active { theme::ACCENT } else { theme::mix(theme::PANEL, theme::CARD_HOVER, ta) };
        let fg = if active { theme::ON_ACCENT } else { theme::mix(theme::TEXT_DIM, theme::TEXT, ta) };
        g.fill_round(*tr, tr.h as f32 / 2.0, bg);
        g.text(widgets::VIBE_TABS[i], &f_pill, *tr, fg, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        add_hit(app, *tr, p, h);
    }
    button_clipped(app, g, lay.submit, "Подобрать волну", Some(Icon::Play), Hit::VibeSubmit, true, dpi, p);
    let tab_idx = app.vibe_tab.min(widgets::VIBE_TABS.len() - 1);
    let presets = widgets::VIBE_PRESETS[tab_idx];
    let cols = widgets::VIBE_CARD_COLS;
    let rows = (presets.len() + cols - 1) / cols;
    let scroll = app.vibe_scroll.min(rows.saturating_sub(1));
    let cv = lay.cards;
    let gap = s(8, dpi);
    let cw = ((cv.w - gap * (cols as i32 - 1)) / cols as i32).max(1);
    let card_h = cv.h;
    g.clip(cv);
    for (i, preset) in presets.iter().enumerate() {
        if !preset_on_page(i, scroll, cols) {
            continue;
        }
        let col = (i % cols) as i32;
        let r = Rect::new(cv.x + col * (cw + gap), cv.y, cw, card_h);
        let h = Hit::VibePreset(i);
        let amt = app.hover_amt(&h);
        let (c1, c2) = preset_palette(tab_idx, i);
        g.fill_gradient(r, s(10, dpi) as f32, c1, c2, true);
        if amt > 0.01 {
            let overlay = ((((amt * 0.18).min(1.0)) * 255.0) as u32) << 24 | 0x00FF_FFFF;
            g.fill_round(r, s(10, dpi) as f32, overlay);
        }
        let f_cap = Font::new(sf(9, dpi), false);
        g.text(
            widgets::VIBE_TABS[tab_idx],
            &f_cap,
            Rect::new(r.x + s(12, dpi), r.y + s(7, dpi), (r.w - s(24, dpi)).max(0), s(14, dpi)),
            0xCCFF_FFFF,
            TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
        );
        let f_name = Font::new(sf(12, dpi), true);
        g.text(
            preset.title,
            &f_name,
            Rect::new(r.x + s(12, dpi), r.y + s(27, dpi), (r.w - s(42, dpi)).max(0), s(24, dpi)),
            theme::TEXT,
            TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
        );
        let px = r.x + r.w - s(22, dpi);
        let py = r.y + s(40, dpi);
        let k = s(5, dpi).max(4);
        g.fill_poly(&[(px - k / 2, py - k), (px - k / 2, py + k), (px + k, py)], theme::TEXT);
        add_hit(app, r, cv, h);
    }
    g.reset_clip();
    let can_up = scroll > 0;
    let can_down = scroll + 1 < rows;
    for (rect, up, enabled, hit) in [
        (lay.arrow_up, true, can_up, Hit::VibeArrow(-1)),
        (lay.arrow_down, false, can_down, Hit::VibeArrow(1)),
    ] {
        let amt = if enabled { app.hover_amt(&hit) } else { 0.0 };
        g.fill_round(rect, s(8, dpi) as f32, theme::mix(theme::PANEL, theme::CARD_HOVER, amt));
        let cx = rect.x + rect.w / 2;
        let cy = rect.y + rect.h / 2;
        let k = s(4, dpi).max(3);
        let tri = if up {
            [(cx - k, cy + k / 2), (cx + k, cy + k / 2), (cx, cy - k)]
        } else {
            [(cx - k, cy - k / 2), (cx + k, cy - k / 2), (cx, cy + k)]
        };
        g.fill_poly(&tri, if enabled { theme::mix(theme::TEXT_DIM, theme::TEXT, amt) } else { 0x55AE_AEB9 });
        if enabled {
            add_hit(app, rect, p, hit);
        }
    }
}

/// True when preset `idx` belongs to the single visible row `scroll`.
fn preset_on_page(idx: usize, scroll: usize, cols: usize) -> bool {
    cols > 0 && idx / cols == scroll
}

/// Gradient pair of the preset card at `idx` on `tab`.
fn preset_palette(tab: usize, idx: usize) -> (u32, u32) {
    widgets::VIBE_PALETTES[(tab * 2 + idx) % widgets::VIBE_PALETTES.len()]
}

/// Screen of one personal mix (`View::Mix`): 2×2 collage cover, title,
/// sub-genre subtitle, «Слушать» / «Перемешать» and the ordinary track list.
/// The mix only feeds `app.rows` (`refresh_rows`) — wave state is untouched.
fn sp_section_title(g: &G, x: i32, y: i32, dpi: u32, title: &str) {
    let f = Font::new(sf(14, dpi), true);
    g.text(title, &f, Rect::new(x, y, s(600, dpi), s(24, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
}

fn sp_grid_cols(w: i32, dpi: u32) -> i32 {
    widgets::grid_cols(w, dpi).max(1) as i32
}

fn sp_grid_total(n: usize, cols: i32, dpi: u32) -> i32 {
    if n == 0 {
        return s(36, dpi);
    }
    let rows = ((n + cols as usize - 1) / cols as usize) as i32;
    rows * grid_step_y(dpi) + s(8, dpi)
}

#[allow(clippy::too_many_arguments)]
fn paint_sp_card(app: &mut App, g: &G, r: Rect, clip: Rect, dpi: u32, key: &str, title: &str, sub: &str, hit: Option<Hit>) {
    let amt = hit.as_ref().map(|h| app.hover_amt(h)).unwrap_or(0.0);
    let rad = s(10, dpi) as f32;
    let cov = Rect::new(r.x, r.y, r.w, r.w);
    g.fill_round(cov, rad, theme::mix(theme::CARD, theme::CARD_HOVER, amt));
    paint_sp_cover(g, cov, rad, key, dpi, false);
    if amt > 0.01 {
        g.stroke_round(cov, rad, theme::mix(theme::CARD, theme::ACCENT, amt * 0.55), s(1, dpi) as f32 * (1.0 + 0.5 * amt));
    }
    let f_t = Font::new(sf(11, dpi), true);
    let f_s = Font::new(sf(10, dpi), false);
    let tx = r.x + s(2, dpi);
    let tw = (r.w - s(4, dpi)).max(0);
    g.text(title, &f_t, Rect::new(tx, r.y + r.w + s(6, dpi), tw, s(16, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    g.text(sub, &f_s, Rect::new(tx, r.y + r.w + s(22, dpi), tw, s(14, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    if let Some(hit) = hit {
        add_hit(app, Rect::new(r.x, r.y, r.w, r.w + s(44, dpi)), clip, hit);
    }
}

fn paint_home_spotify(app: &mut App, g: &G, c: Rect, dpi: u32) {
    if app.sp_client_rect.is_some() {
        app.sp_client_rect = None;
    }
    let connected = crate::spotify::is_connected();
    let client_id = app.sp_status.clone();
    let importing = app.sp_importing.clone();
    let import_error = app.sp_import_error.clone();
    let liked_total = app.sp_liked_total.max(app.sp.liked.len());
    let sp_status = app.sp.status.clone();
    let cols = sp_grid_cols(c.w, dpi);
    let playlists = app.sp.playlists.clone();
    let mut artists = app.sp.top_artists.clone();
    artists.truncate(12);
    let recent = app.sp.recent.clone();
    let albums = app.sp.albums.clone();
    let matches: Vec<Option<api::Track>> = recent
        .iter()
        .map(|t| app.sp.match_cache.get(&t.id).and_then(|m| m.yandex.clone()))
        .collect();
    let has_mixes = !app.mixes.is_empty();
    let auth_pending = app.sp_auth_pending;
    let focused_field = matches!(app.text_focus, super::TextFocus::SpotifyClient);
    let caret_on = app.caret_on();

    if !connected {
        let total = s(90 + 340 + 24, dpi);
        clamp_scroll(app, c, total);
        let scroll = app.scroll_px();
        g.clip(c);
        let top = c.y - scroll;
        paint_header(g, Rect::new(c.x, top, c.w, c.h), dpi, "Spotify", "Подключите Spotify, чтобы импортировать свою библиотеку в Яндекс Музыку");
        let x = c.x + s(24, dpi);
        let w = (c.w - s(48, dpi)).max(0);
        let card = Rect::new(x, top + s(90, dpi), w, s(340, dpi));
        if card.bottom() > c.y && card.y < c.bottom() {
            g.fill_round(card, s(12, dpi) as f32, theme::CARD);
            let f_t = Font::new(sf(16, dpi), true);
            let f_b = Font::new(sf(12, dpi), false);
            let f_s = Font::new(sf(10, dpi), false);
            g.text("Вход через Spotify", &f_t, Rect::new(card.x + s(18, dpi), card.y + s(14, dpi), (card.w - s(36, dpi)).max(0), s(24, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
            let steps = [
                "1. Откройте developer.spotify.com/dashboard → Create app.",
                "2. Добавьте Redirect URI: http://127.0.0.1:8888/callback",
                "3. User Management: добавьте свой аккаунт, нужен Spotify Premium.",
                "4. Скопируйте Client ID приложения (Client Secret не нужен).",
            ];
            for (i, line) in steps.iter().enumerate() {
                g.text(line, &f_b, Rect::new(card.x + s(18, dpi), card.y + s(44 + i as i32 * 22, dpi), (card.w - s(36, dpi)).max(0), s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            }
            g.text("Client ID приложения", &f_s, Rect::new(card.x + s(18, dpi), card.y + s(142, dpi), (card.w - s(36, dpi)).max(0), s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
            let fw = (card.w - s(36, dpi)).min(s(460, dpi)).max(s(160, dpi));
            let field = Rect::new(card.x + s(18, dpi), card.y + s(162, dpi), fw, s(40, dpi));
            input::paint_field(
                g,
                field,
                &app.spotify_client_field,
                &Font::new(sf(12, dpi), false),
                &input::FieldLook {
                    placeholder: "Client ID приложения Spotify",
                    secret: false,
                    focused: focused_field,
                    radius: s(8, dpi) as f32,
                    caret_visible: focused_field && caret_on,
                    pad: s(10, dpi),
                    dpi,
                },
            );
            add_hit(app, field, c, Hit::SpClientField);
            if field.bottom() > c.y && field.y < c.bottom() {
                app.sp_client_rect = Some(field);
            }
            let label = if auth_pending { "Ожидаем вход…" } else { "Войти через Spotify" };
            let br = Rect::new(card.x + s(18, dpi), card.y + s(216, dpi), s(220, dpi), s(34, dpi));
            let client_ready = !app.spotify_client_field.text.trim().is_empty() && !auth_pending;
            if client_ready {
                button_clipped(app, g, br, label, None, Hit::SpLogin, true, dpi, c);
            } else {
                // Кнопка входа неактивна, пока не указан Client ID.
                g.fill_round(br, s(8, dpi) as f32, theme::CARD);
                let f_b = Font::new(sf(12, dpi), true);
                g.text(label, &f_b, br, theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            }
            let note = import_error.clone().or(client_id.clone()).unwrap_or_default();
            if !note.is_empty() {
                g.text(&note, &f_b, Rect::new(card.x + s(18, dpi), card.y + s(262, dpi), (card.w - s(36, dpi)).max(0), s(56, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            }
        }
        g.reset_clip();
        return;
    }

    let hero_h = s(94, dpi);
    let sec_h = s(30, dpi);
    let mut total = s(90, dpi) + s(40, dpi) + hero_h + s(16, dpi);
    if has_mixes {
        total += mixes_shelf_height(dpi);
    }
    total += sec_h + sp_grid_total(playlists.len(), cols, dpi) + s(8, dpi);
    total += sec_h + sp_grid_total(artists.len(), cols, dpi) + s(8, dpi);
    if !recent.is_empty() {
        total += sec_h + recent.len() as i32 * s(34, dpi) + s(8, dpi);
    }
    if !albums.is_empty() {
        total += sec_h + sp_grid_total(albums.len(), cols, dpi) + s(8, dpi);
    }
    total += s(24, dpi);
    clamp_scroll(app, c, total);
    let scroll = app.scroll_px();
    let top = c.y - scroll;
    g.clip(c);
    paint_header(g, Rect::new(c.x, top, c.w, c.h), dpi, "Spotify", "Ваша библиотека Spotify, подобранная в Яндекс Музыке");
    let x = c.x + s(24, dpi);
    let w = (c.w - s(48, dpi)).max(0);
    let mut y = top + s(90, dpi);

    // Controls: re-import and sync status.
    let importing_now = importing.is_some();
    let imported = sp_status.is_some();
    let btn_label = if importing_now {
        "Импортируем…"
    } else if imported {
        "Обновить импорт"
    } else {
        "Импортировать библиотеку"
    };
    let btn_r = Rect::new(x, y, s(200, dpi), s(32, dpi));
    if importing_now {
        // Во время импорта кнопка неактивна, прогресс идёт в строке статуса.
        g.fill_round(btn_r, s(8, dpi) as f32, theme::CARD);
        let f_b = Font::new(sf(12, dpi), true);
        g.text(btn_label, &f_b, btn_r, theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    } else {
        button_clipped(app, g, btn_r, btn_label, None, Hit::SpImport, false, dpi, c);
    }
    let status_line = if let Some((msg, cur, total)) = &importing {
        format!("{msg} {cur}/{total}")
    } else if let Some(err) = &import_error {
        err.clone()
    } else if let Some(st) = &sp_status {
        format!("Найдено в Яндекс Музыке: {} из {} лайков · {} плейлистов", st.liked_matched, st.liked_total, st.playlists)
    } else if let Some(auth) = &app.sp.auth {
        let who = if auth.display_name.is_empty() { auth.user_id.clone() } else { auth.display_name.clone() };
        format!("Библиотека Spotify не импортирована · {who}")
    } else if !client_id.clone().unwrap_or_default().is_empty() {
        client_id.clone().unwrap_or_default()
    } else {
        String::new()
    };
    if !status_line.is_empty() {
        let f_s = Font::new(sf(11, dpi), false);
        let sx = x + s(196, dpi);
        g.text(&status_line, &f_s, Rect::new(sx, y, (x + w - sx).max(0), s(32, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
    y += s(40, dpi);

    // Hero: Spotify liked tracks.
    let hero = Rect::new(x, y, w, hero_h);
    if hero.bottom() > c.y && hero.y < c.bottom() {
        let c1 = theme::mix(theme::CARD, 0xFF1DB954, 0.38);
        let c2 = theme::mix(theme::CARD, 0x000000, 0.25);
        g.fill_gradient(hero, s(12, dpi) as f32, c1, c2, false);
        add_hit(app, hero, c, Hit::CollectionLiked);
        let hs = s(48, dpi);
        let hr = Rect::new(hero.x + s(18, dpi), hero.y + (hero.h - hs) / 2, hs, hs);
        g.fill_round(hr, s(10, dpi) as f32, 0x331DB954);
        icons::draw_cached(g, Icon::Heart(true), hr.inset(s(11, dpi)), 0xFF1DB954);
        let f_t = Font::new(sf(16, dpi), true);
        let f_s = Font::new(sf(11, dpi), false);
        let tx = hr.right() + s(16, dpi);
        let tw = (hero.right() - s(16, dpi) - tx).max(0);
        g.text("Мне нравится · Spotify", &f_t, Rect::new(tx, hero.y + s(10, dpi), tw, s(24, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        let matched = sp_status.as_ref().map(|s| s.liked_matched).unwrap_or(0);
        let hero_sub = format!("{} треков в Spotify · доступно {} в Яндекс Музыке", liked_total, matched.min(liked_total));
        g.text(&hero_sub, &f_s, Rect::new(tx, hero.y + s(34, dpi), tw, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        let by = hero.y + s(54, dpi);
        button_clipped(app, g, Rect::new(tx, by, s(112, dpi), s(30, dpi)), "Слушать", Some(Icon::Play), Hit::SpLikedPlay, true, dpi, c);
        let rx = tx + s(120, dpi);
        if rx + s(100, dpi) <= hero.right() {
            button_clipped(app, g, Rect::new(rx, by, s(128, dpi), s(30, dpi)), "Перемешать", Some(Icon::Shuffle), Hit::SpLikedShuffle, false, dpi, c);
        }
    }
    y += hero_h + s(16, dpi);

    if has_mixes {
        paint_mixes_shelf(app, g, c, dpi, y);
        y += mixes_shelf_height(dpi);
    }

    // Playlists grid.
    sp_section_title(g, x, y, dpi, "Плейлисты Spotify");
    y += sec_h;
    if playlists.is_empty() {
        message(g, x, y + s(4, dpi), w, dpi, "Плейлистов пока нет — нажмите «Обновить импорт»", theme::TEXT_DIM);
        y += s(36, dpi);
    } else {
        for (i, pl) in playlists.iter().enumerate() {
            let col = (i % cols as usize) as i32;
            let row = (i / cols as usize) as i32;
            let r = Rect::new(x + col * s(widgets::CARD_STEP, dpi), y + row * grid_step_y(dpi), s(widgets::CARD, dpi), card_h(dpi));
            if r.bottom() <= c.y || r.y >= c.bottom() {
                continue;
            }
            let sub = format!("Плейлист · {}", tracks_word(pl.total as usize));
            paint_sp_card(app, g, r, c, dpi, &pl.id, &pl.name, &sub, Some(Hit::SpPlaylistCard(i)));
        }
        y += sp_grid_total(playlists.len(), cols, dpi) + s(8, dpi);
    }

    // Top artists.
    sp_section_title(g, x, y, dpi, "Любимые исполнители");
    y += sec_h;
    if artists.is_empty() {
        message(g, x, y + s(4, dpi), w, dpi, "Исполнители появятся после импорта", theme::TEXT_DIM);
        y += s(36, dpi);
    } else {
        for (i, ar) in artists.iter().enumerate() {
            let col = (i % cols as usize) as i32;
            let row = (i / cols as usize) as i32;
            let r = Rect::new(x + col * s(widgets::CARD_STEP, dpi), y + row * grid_step_y(dpi), s(widgets::CARD, dpi), card_h(dpi));
            if r.bottom() <= c.y || r.y >= c.bottom() {
                continue;
            }
            let sub = ar.genres.first().cloned().unwrap_or_else(|| "Исполнитель".to_string());
            paint_sp_card(app, g, r, c, dpi, &ar.id, &ar.name, &sub, Some(Hit::SpArtist(i)));
        }
        y += sp_grid_total(artists.len(), cols, dpi) + s(8, dpi);
    }

    // Recently played (resolved to Yandex tracks).
    if !recent.is_empty() {
        sp_section_title(g, x, y, dpi, "Недавно слушали");
        y += sec_h;
        let f_t = Font::new(sf(12, dpi), true);
        let f_s = Font::new(sf(10, dpi), false);
        for (i, (st, mt)) in recent.iter().zip(matches.iter()).enumerate() {
            let row = Rect::new(x, y + i as i32 * s(34, dpi), w, s(32, dpi));
            if row.bottom() <= c.y || row.y >= c.bottom() {
                continue;
            }
            let ha = app.hover_amt(&Hit::SpRecentPlay(i));
            if mt.is_some() {
                g.fill_round(row, s(7, dpi) as f32, theme::mix(theme::CARD, theme::CARD_HOVER, ha));
                add_hit(app, row, c, Hit::SpRecentPlay(i));
            }
            let col = if mt.is_some() { theme::TEXT } else { theme::TEXT_DIM };
            g.text(&st.name, &f_t, Rect::new(row.x + s(10, dpi), row.y, (row.w * 55 / 100).max(0), row.h), col, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            let sub = if mt.is_some() { st.artist_names() } else { format!("{} · нет в Яндекс Музыке", st.artist_names()) };
            g.text(&sub, &f_s, Rect::new(row.x + row.w * 56 / 100, row.y, (row.w * 43 / 100 - s(10, dpi)).max(0), row.h), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        }
        y += recent.len() as i32 * s(34, dpi) + s(8, dpi);
    }

    // Saved albums grid (display only).
    if !albums.is_empty() {
        sp_section_title(g, x, y, dpi, "Сохранённые альбомы");
        y += sec_h;
        for (i, al) in albums.iter().enumerate() {
            let col = (i % cols as usize) as i32;
            let row = (i / cols as usize) as i32;
            let r = Rect::new(x + col * s(widgets::CARD_STEP, dpi), y + row * grid_step_y(dpi), s(widgets::CARD, dpi), card_h(dpi));
            if r.bottom() <= c.y || r.y >= c.bottom() {
                continue;
            }
            let sub = al.artists.join(", ");
            paint_sp_card(app, g, r, c, dpi, &al.id, &al.name, &sub, None);
        }
        y += sp_grid_total(albums.len(), cols, dpi) + s(8, dpi);
    }
    let _ = (y, albums.len());
    g.reset_clip();
}

fn paint_collection_spotify(app: &mut App, g: &G, c: Rect, dpi: u32) {
    let x = c.x + s(24, dpi);
    let w = (c.w - s(48, dpi)).max(0);
    let tab = app.collection_tab.min(3);
    let liked_total = app.sp_liked_total.max(app.sp.liked.len()).max(if app.liked_loaded { app.liked.len() } else { 0 });
    let n = if app.liked_loaded { app.liked.len() } else { liked_total };
    let subtitle = match tab {
        1 => if n == 0 { "Треки, которым вы сказали «Мне нравится» в Spotify".to_string() } else { format!("Треки из Spotify · найдено в Яндексе: {}", tracks_word(n)) },
        2 => "Любимые исполнители из вашего профиля Spotify".to_string(),
        3 => "Ваши плейлисты из Spotify".to_string(),
        _ => "Обзор вашей библиотеки Spotify".to_string(),
    };
    paint_header(g, c, dpi, "Коллекция", &subtitle);
    let labels = ["Обзор", "Треки", "Исполнители", "Плейлисты"];
    let widths = [72, 68, 116, 96];
    let pill_y = c.y + s(80, dpi);
    let mut px = x;
    for (i, (label, pw)) in labels.iter().zip(widths.iter()).enumerate() {
        let r = Rect::new(px, pill_y, s(*pw, dpi), s(30, dpi));
        let hit = Hit::CollectionTab(i);
        let active = tab == i;
        let amt = app.hover_amt(&hit);
        let bg = if active { theme::ACCENT } else { theme::mix(theme::CARD, theme::CARD_HOVER, amt) };
        let fg = if active { theme::ON_ACCENT } else { theme::TEXT };
        g.fill_round(r, s(15, dpi) as f32, bg);
        let f = Font::new(sf(11, dpi), active);
        g.text(label, &f, r, fg, TextFlags::CENTER | TextFlags::VCENTER);
        add_hit(app, r, c, hit);
        px += r.w + s(8, dpi);
    }
    let area = Rect::new(c.x, c.y + s(122, dpi), c.w, (c.h - s(122, dpi)).max(0));
    if area.h <= 0 {
        return;
    }
    if tab == 1 {
        paint_rows(app, g, area, dpi, area.y + s(4, dpi));
        return;
    }
    let cols = sp_grid_cols(area.w, dpi);
    let gridded_playlists = app.sp.playlists.clone();
    let gridded_artists = app.sp_artists();
    let total = match tab {
        2 => sp_grid_total(gridded_artists.len(), cols, dpi) + s(12, dpi),
        3 => sp_grid_total(gridded_playlists.len(), cols, dpi) + s(12, dpi),
        _ => s(112, dpi) + s(16, dpi) + s(30, dpi) + sp_grid_total(gridded_playlists.len(), cols, dpi) + s(16, dpi),
    };
    clamp_scroll(app, area, total);
    let scroll = app.scroll_px();
    let mut y = area.y - scroll;
    g.clip(area);
    if tab == 0 {
        let hero = Rect::new(x, y, w, s(112, dpi));
        if hero.bottom() > area.y && hero.y < area.bottom() {
            let c1 = theme::mix(theme::CARD, 0xFF1DB954, 0.35);
            let c2 = theme::mix(theme::CARD, theme::ACCENT, 0.22);
            g.fill_gradient(hero, s(12, dpi) as f32, c1, c2, false);
            add_hit(app, hero, area, Hit::CollectionLiked);
            let hs = s(56, dpi);
            let hr = Rect::new(hero.x + s(18, dpi), hero.y + s(18, dpi), hs, hs);
            g.fill_round(hr, s(10, dpi) as f32, 0x331DB954);
            icons::draw_cached(g, Icon::Heart(true), hr.inset(s(13, dpi)), 0xFF1DB954);
            let f_t = Font::new(sf(16, dpi), true);
            let f_s = Font::new(sf(11, dpi), false);
            let tx = hr.right() + s(16, dpi);
            let tw = (hero.right() - s(16, dpi) - tx).max(0);
            g.text("Мне нравится · Spotify", &f_t, Rect::new(tx, hero.y + s(12, dpi), tw, s(24, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            let sub = format!("Найдено в Яндекс Музыке: {} из {}", n, liked_total);
            g.text(&sub, &f_s, Rect::new(tx, hero.y + s(38, dpi), tw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            let by = hero.y + s(66, dpi);
            let play_r = Rect::new(tx, by, s(112, dpi), s(30, dpi));
            let shuffle_r = Rect::new(tx + s(120, dpi), by, s(128, dpi), s(30, dpi));
            button_clipped(app, g, play_r, "Слушать", Some(Icon::Play), Hit::SpLikedPlay, true, dpi, area);
            button_clipped(app, g, shuffle_r, "Перемешать", Some(Icon::Shuffle), Hit::SpLikedShuffle, false, dpi, area);
        }
        y += s(112, dpi) + s(16, dpi);
        sp_section_title(g, x, y, dpi, "Плейлисты Spotify");
        y += s(30, dpi);
        if gridded_playlists.is_empty() {
            message(g, x, y + s(4, dpi), w, dpi, "Плейлистов пока нет — обновите импорт на главной", theme::TEXT_DIM);
        } else {
            for (i, pl) in gridded_playlists.iter().enumerate() {
                let col = (i % cols as usize) as i32;
                let row = (i / cols as usize) as i32;
                let r = Rect::new(x + col * s(widgets::CARD_STEP, dpi), y + row * grid_step_y(dpi), s(widgets::CARD, dpi), card_h(dpi));
                if r.bottom() <= area.y || r.y >= area.bottom() {
                    continue;
                }
                let sub = format!("Плейлист · {}", tracks_word(pl.total as usize));
                paint_sp_card(app, g, r, area, dpi, &pl.id, &pl.name, &sub, Some(Hit::SpPlaylistCard(i)));
            }
        }
    } else if tab == 2 {
        if gridded_artists.is_empty() {
            message(g, x, y + s(4, dpi), w, dpi, "Исполнителей пока нет — обновите импорт на главной", theme::TEXT_DIM);
        } else {
            for (i, ar) in gridded_artists.iter().enumerate() {
                let col = (i % cols as usize) as i32;
                let row = (i / cols as usize) as i32;
                let r = Rect::new(x + col * s(widgets::CARD_STEP, dpi), y + row * grid_step_y(dpi), s(widgets::CARD, dpi), card_h(dpi));
                if r.bottom() <= area.y || r.y >= area.bottom() {
                    continue;
                }
                let sub = ar.genres.first().cloned().unwrap_or_else(|| "Исполнитель".to_string());
                paint_sp_card(app, g, r, area, dpi, &ar.id, &ar.name, &sub, Some(Hit::SpArtist(i)));
            }
        }
    } else if gridded_playlists.is_empty() {
        message(g, x, y + s(4, dpi), w, dpi, "Плейлистов пока нет — обновите импорт на главной", theme::TEXT_DIM);
    } else {
        for (i, pl) in gridded_playlists.iter().enumerate() {
            let col = (i % cols as usize) as i32;
            let row = (i / cols as usize) as i32;
            let r = Rect::new(x + col * s(widgets::CARD_STEP, dpi), y + row * grid_step_y(dpi), s(widgets::CARD, dpi), card_h(dpi));
            if r.bottom() <= area.y || r.y >= area.bottom() {
                continue;
            }
            let sub = format!("Плейлист · {}", tracks_word(pl.total as usize));
            paint_sp_card(app, g, r, area, dpi, &pl.id, &pl.name, &sub, Some(Hit::SpPlaylistCard(i)));
        }
    }
    g.reset_clip();
}

fn paint_sp_playlist(app: &mut App, g: &G, c: Rect, dpi: u32) {
    let title = if app.sp_view_title.is_empty() { "Плейлист Spotify".to_string() } else { app.sp_view_title.clone() };
    let sub = app.sp_view_sub.clone();
    let source = app.sp_view_source.clone();
    let rows_here = app.rows_source.as_ref() == Some(&View::SpPlaylist);
    let mut pcount = if rows_here { app.rows.len() } else { app.sp_view_tracks.len() };
    if pcount == 0 {
        pcount = app.sp_view_tracks.len();
    }
    let cover = s(132, dpi);
    let x = c.x + s(24, dpi);
    let y = c.y + s(20, dpi);
    let cr = Rect::new(x, y, cover, cover);
    paint_sp_cover(g, cr, s(10, dpi) as f32, &source, dpi, false);
    let tx = cr.right() + s(20, dpi);
    let tw = (c.right() - s(24, dpi) - tx).max(0);
    let f_title = Font::new(sf(26, dpi), true);
    let f_sub = Font::new(sf(12, dpi), false);
    g.text(&title, &f_title, Rect::new(tx, y + s(2, dpi), tw, s(34, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let line1 = if sub.is_empty() { format!("Плейлист Spotify · {}", tracks_word(pcount)) } else { sub.clone() };
    g.text(&line1, &f_sub, Rect::new(tx, y + s(38, dpi), tw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let bh = s(30, dpi);
    let by = cr.bottom() - bh - s(2, dpi);
    let r1 = Rect::new(tx, by, s(112, dpi).min(tw), bh);
    button_clipped(app, g, r1, "Слушать", Some(Icon::Play), Hit::SpViewPlay, true, dpi, c);
    let r2x = r1.right() + s(10, dpi);
    let w2 = s(124, dpi).min((tx + tw - r2x).max(0));
    if w2 > s(60, dpi) {
        let r2 = Rect::new(r2x, by, w2, bh);
        button_clipped(app, g, r2, "Перемешать", Some(Icon::Shuffle), Hit::SpViewShuffle, false, dpi, c);
    }
    let rows_top = cr.bottom() + s(14, dpi);
    let empty_tracks = app.sp_view_tracks.is_empty();
    let loading = app.loading;
    if empty_tracks && !loading {
        message(g, c.x + s(24, dpi), rows_top + s(8, dpi), (c.w - s(48, dpi)).max(0), dpi, "Ни один трек плейлиста не найден в Яндекс Музыке", theme::TEXT_DIM);
        return;
    }
    if app.rows.is_empty() && !empty_tracks {
        app.rows = app.sp_view_tracks.clone();
        app.rows_source = Some(View::SpPlaylist);
    }
    paint_rows(app, g, c, dpi, rows_top);
}

fn paint_mix(app: &mut App, g: &G, c: Rect, dpi: u32, id: &str) {
    let view = View::Mix(id.to_string());
    let found = app.mixes.iter().find(|m| m.id == id).cloned();
    let rows_here = app.rows_source.as_ref() == Some(&view);
    let (title, mut pcount, subtitle, tracks) = match &found {
        Some(m) => (m.title.clone(), m.tracks.len(), m.subtitle.clone(), m.tracks.clone()),
        None => ("Микс".to_string(), 0, String::new(), Vec::new()),
    };
    if rows_here && !app.rows.is_empty() {
        pcount = app.rows.len();
    }
    let cover = s(132, dpi);
    let x = c.x + s(24, dpi);
    let y = c.y + s(20, dpi);
    let cr = Rect::new(x, y, cover, cover);
    paint_mix_collage(app, g, cr, dpi, &tracks);

    let tx = cr.right() + s(20, dpi);
    let tw = (c.right() - s(24, dpi) - tx).max(0);
    let f_title = Font::new(sf(26, dpi), true);
    let f_sub = Font::new(sf(12, dpi), false);
    g.text(&title, &f_title, Rect::new(tx, y + s(2, dpi), tw, s(34, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let sub = if pcount == 0 {
        "Миксы по поджанрам · Пока пусто".to_string()
    } else {
        format!("Миксы по поджанрам · {}", tracks_word(pcount))
    };
    g.text(&sub, &f_sub, Rect::new(tx, y + s(38, dpi), tw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    if !subtitle.is_empty() {
        g.text(&subtitle, &f_sub, Rect::new(tx, y + s(58, dpi), tw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
    let (pin_hint, pin_col) = if app.is_mix_pinned(id) {
        ("Закреплён на панели", theme::ACCENT)
    } else {
        ("ПКМ по странице — закрепить на панели", theme::TEXT_DIM)
    };
    g.text(pin_hint, &f_sub, Rect::new(tx, y + s(78, dpi), tw, s(18, dpi)), pin_col, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);

    let bh = s(30, dpi);
    let by = cr.bottom() - bh - s(2, dpi);
    let r1 = Rect::new(tx, by, s(112, dpi).min(tw), bh);
    button(app, g, r1, "Слушать", Some(Icon::Play), Hit::PlayAll, true, dpi);
    let r2x = r1.right() + s(10, dpi);
    let w2 = s(124, dpi).min((tx + tw - r2x).max(0));
    if w2 > s(60, dpi) {
        let r2 = Rect::new(r2x, by, w2, bh);
        button(app, g, r2, "Перемешать", None, Hit::ShuffleAll, false, dpi);
    }
    paint_rows(app, g, c, dpi, cr.bottom() + s(14, dpi));
}

fn paint_radio(app: &mut App, g: &G, c: Rect, dpi: u32, seed_id: &str) {
    let view = View::Radio(seed_id.to_string());
    let radio = app.saved_radios.iter().find(|r| r.seed.id == seed_id).cloned();
    let rows_here = app.rows_source.as_ref() == Some(&view);
    let (title, cover_uri, artist, mut pcount, updated_ms, hint) = match &radio {
        Some(r) => (r.seed.title.clone(), r.seed.cover_uri.clone(), r.seed.artist.clone(), r.tracks.len(), r.updated_ms, false),
        None => ("Радио".to_string(), String::new(), String::new(), 0, 0, true),
    };
    if rows_here && !app.rows.is_empty() {
        pcount = app.rows.len();
    }
    let cover = s(132, dpi);
    let x = c.x + s(24, dpi);
    let y = c.y + s(20, dpi);
    let cr = Rect::new(x, y, cover, cover);
    let cov_radius = s(10, dpi) as f32;
    g.fill_round(cr, cov_radius, theme::CARD);
    if hint || !draw_cover(app, g, cr, cov_radius, &cover_uri) {
        g.fill_round(cr, cov_radius, theme::CARD);
        icons::draw_cached(g, Icon::Shuffle, cr.inset(s(38, dpi)), theme::TEXT_DIM);
    }
    let tx = cr.right() + s(20, dpi);
    let tw = (c.right() - s(24, dpi) - tx).max(0);
    let f_title = Font::new(sf(26, dpi), true);
    let f_sub = Font::new(sf(12, dpi), false);
    g.text(&title, &f_title, Rect::new(tx, y + s(2, dpi), tw, s(34, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let mut sub = "Радио по треку".to_string();
    if !artist.trim().is_empty() {
        sub.push_str(" · ");
        sub.push_str(&artist);
    }
    sub.push_str(" · ");
    sub.push_str(&tracks_word(pcount));
    if updated_ms > 0 {
        sub.push_str(" · Обновлено ");
        sub.push_str(&crate::weekly::fmt_day(updated_ms));
    }
    g.text(&sub, &f_sub, Rect::new(tx, y + s(38, dpi), tw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let (pin_hint, pin_col) = if app.is_radio_pinned(seed_id) {
        ("Закреплён на панели", theme::ACCENT)
    } else {
        ("ПКМ по странице — закрепить на панели", theme::TEXT_DIM)
    };
    g.text(pin_hint, &f_sub, Rect::new(tx, y + s(58, dpi), tw, s(18, dpi)), pin_col, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);

    let bh = s(30, dpi);
    let by = cr.bottom() - bh - s(2, dpi);
    let r1 = Rect::new(tx, by, s(112, dpi).min(tw), bh);
    button(app, g, r1, "Слушать", Some(Icon::Play), Hit::PlayAll, true, dpi);
    let r2x = r1.right() + s(10, dpi);
    let w2 = s(124, dpi).min((tx + tw - r2x).max(0));
    if w2 > s(60, dpi) {
        let r2 = Rect::new(r2x, by, w2, bh);
        button(app, g, r2, "Перемешать", None, Hit::ShuffleAll, false, dpi);
    }
    paint_rows(app, g, c, dpi, cr.bottom() + s(14, dpi));
}

fn paint_playlist(app: &mut App, g: &G, c: Rect, dpi: u32, owner_uid: &str, kind: u64) {
    let view = View::Playlist { owner_uid: owner_uid.to_string(), kind };
    let found = app
        .playlist_meta
        .as_ref()
        .filter(|p| p.uid == owner_uid && p.kind == kind)
        .cloned()
        .or_else(|| app.playlists.iter().find(|p| p.uid == owner_uid && p.kind == kind).cloned());
    let rows_here = app.rows_source.as_ref() == Some(&view);
    let (title, mut pcount) = match &found {
        Some(p) => (p.title.clone(), p.count as usize),
        None => ("Плейлист".to_string(), 0),
    };
    if pcount == 0 && rows_here {
        pcount = app.rows.len();
    }
    let cover = s(132, dpi);
    let x = c.x + s(24, dpi);
    let y = c.y + s(20, dpi);
    let cr = Rect::new(x, y, cover, cover);
    let cov_radius = s(10, dpi) as f32;
    g.fill_round(cr, cov_radius, theme::CARD);
    let drew = found.as_ref().map(|p| draw_cover(app, g, cr, cov_radius, &p.cover_uri)).unwrap_or(false);
    if !drew {
        icons::draw_cached(g, Icon::Note, cr.inset(s(38, dpi)), theme::TEXT_DIM);
    }

    let tx = cr.right() + s(20, dpi);
    let tw = (c.right() - s(24, dpi) - tx).max(0);
    let f_title = Font::new(sf(26, dpi), true);
    let f_sub = Font::new(sf(12, dpi), false);
    g.text(&title, &f_title, Rect::new(tx, y + s(2, dpi), tw, s(34, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let sub = if pcount == 0 { "Плейлист · Пока пусто".to_string() } else { format!("Плейлист · {}", tracks_word(pcount)) };
    g.text(&sub, &f_sub, Rect::new(tx, y + s(38, dpi), tw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let weekly_ms: Option<u64> = app.weekly.as_ref().and_then(|f| {
        crate::weekly::find_playlist(f, owner_uid, kind).map(|_| f.updated_ms)
    });
    if let Some(ms) = weekly_ms {
        let line = if ms > 0 { format!("Обновлено {}", crate::weekly::fmt_day(ms)) } else { "Обновлено —".to_string() };
        g.text(&line, &f_sub, Rect::new(tx, y + s(58, dpi), tw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
    let (pin_hint, pin_col) = if app.is_playlist_pinned(owner_uid, kind) {
        ("Закреплён на панели", theme::ACCENT)
    } else {
        ("ПКМ по странице — закрепить на панели", theme::TEXT_DIM)
    };
    let pin_y = if weekly_ms.is_some() { y + s(76, dpi) } else { y + s(58, dpi) };
    g.text(pin_hint, &f_sub, Rect::new(tx, pin_y, tw, s(18, dpi)), pin_col, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);

    let bh = s(30, dpi);
    let by = cr.bottom() - bh - s(2, dpi);
    let r1 = Rect::new(tx, by, s(112, dpi).min(tw), bh);
    button(app, g, r1, "Слушать", Some(Icon::Play), Hit::PlayAll, true, dpi);
    let r2x = r1.right() + s(10, dpi);
    let w2 = s(124, dpi).min((tx + tw - r2x).max(0));
    if w2 > s(60, dpi) {
        let r2 = Rect::new(r2x, by, w2, bh);
        button(app, g, r2, "Перемешать", None, Hit::ShuffleAll, false, dpi);
    }
    paint_rows(app, g, c, dpi, cr.bottom() + s(14, dpi));
}

/// Index of the row that is currently playing from the current view's queue.
fn playing_row(app: &App) -> Option<usize> {
    if app.queue_ctx.as_ref() == Some(&app.view) {
        app.playing_item.filter(|&i| app.want_playing && app.queue.as_ref().and_then(|q| q.current_item_index()) == Some(i))
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArtistHitKind {
    Row,
    Player,
}

fn artist_is_hovered(app: &App, id: &str, kind: ArtistHitKind) -> bool {
    if id.is_empty() {
        return false;
    }
    match (kind, app.hover.as_ref()) {
        (ArtistHitKind::Row, Some(Hit::ArtistLink(h))) => &**h == id,
        (ArtistHitKind::Player, Some(Hit::PlayerArtist(h))) => &**h == id,
        _ => false,
    }
}

fn push_artist_hit(app: &mut App, r: Rect, clip: Rect, id: &str, kind: ArtistHitKind, group: Option<HoverGroup>) {
    if id.is_empty() {
        return;
    }
    let arc = app.intern_artist(id);
    let hit = match kind {
        ArtistHitKind::Row => Hit::ArtistLink(arc),
        ArtistHitKind::Player => Hit::PlayerArtist(arc),
    };
    match group {
        Some(grp) => add_hit_grouped(app, r, clip, hit, grp),
        None => add_hit(app, r, clip, hit),
    }
}

/// Строка исполнителей под названием трека или в плеере.
/// Один артист рисуется обычным текстом (хит — только по ширине текста);
/// несколько — отдельными кликабельными плашками, чтобы можно было открыть
/// второго/третьего исполнителя.
#[allow(clippy::too_many_arguments)]
fn paint_artist_line(
    app: &mut App,
    g: &G,
    dpi: u32,
    area: Rect,
    clip: Rect,
    font: &Font,
    t: &api::Track,
    prefix: Option<&str>,
    group: Option<HoverGroup>,
    kind: ArtistHitKind,
    base_col: u32,
) {
    if area.w <= 0 || area.h <= 0 {
        return;
    }
    let mut x = area.x;
    if let Some(p) = prefix {
        if !p.is_empty() {
            let (pw, _) = g.measure_text(p, font);
            let pw = (pw.ceil() as i32).min(area.w);
            g.text(p, font, Rect::new(area.x, area.y, pw, area.h), base_col, TextFlags::LEFT | TextFlags::VCENTER);
            x += pw + s(4, dpi);
        }
    }
    let avail = (area.right() - x).max(0);
    if avail <= 0 {
        return;
    }
    let count = if t.artists.is_empty() {
        usize::from(!t.artist.trim().is_empty())
    } else {
        t.artists.len()
    };
    if count <= 1 {
        let (name, id) = if let Some(a) = t.artists.first() {
            (a.name.as_str(), a.id.as_str())
        } else {
            (t.artist.as_str(), t.artist_id.as_str())
        };
        if name.is_empty() {
            return;
        }
        let hovered = artist_is_hovered(app, id, kind);
        g.text(
            name,
            font,
            Rect::new(x, area.y, avail, area.h),
            if hovered { theme::TEXT } else { base_col },
            TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
        );
        if !id.is_empty() {
            let (mw, _) = g.measure_text(name, font);
            let w = ((mw.ceil() as i32) + s(2, dpi)).clamp(1, avail);
            push_artist_hit(app, Rect::new(x, area.y, w, area.h), clip, id, kind, group);
        }
        return;
    }
    let chip_h = area.h.min(s(18, dpi)).max(s(12, dpi));
    let cy = area.y + (area.h - chip_h) / 2;
    let pad = s(7, dpi);
    let gap = s(4, dpi);
    let mut drew_any = false;
    for a in &t.artists {
        let name = a.name.trim();
        if name.is_empty() {
            continue;
        }
        let remaining = area.right() - x;
        if remaining <= gap {
            break;
        }
        let (mw, _) = g.measure_text(name, font);
        let ideal = (mw.ceil() as i32) + pad * 2;
        let chip_w = if drew_any { ideal.min(remaining) } else { ideal.max(s(24, dpi)).min(remaining) };
        if chip_w <= s(10, dpi) {
            break;
        }
        let chip = Rect::new(x, cy, chip_w, chip_h);
        let hovered = artist_is_hovered(app, &a.id, kind);
        let rad = chip_h as f32 / 2.0;
        g.fill_round(chip, rad, if hovered { theme::CARD_HOVER } else { theme::CARD });
        if hovered {
            g.stroke_round(chip, rad, theme::ACCENT, 1.0);
        }
        let tr = Rect::new(chip.x + pad, chip.y, (chip.w - pad * 2).max(0), chip.h);
        g.text(
            name,
            font,
            tr,
            if hovered { theme::TEXT } else { base_col },
            TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
        );
        if !a.id.is_empty() {
            push_artist_hit(app, chip, clip, &a.id, kind, group);
        }
        drew_any = true;
        x += chip_w + gap;
        if chip_w >= remaining {
            break;
        }
    }
}

/// One track row: number, title, artist, duration. Hit is clipped to `hit_clip`.
#[allow(clippy::too_many_arguments)]
fn paint_track_row(app: &mut App, g: &G, r: Rect, dpi: u32, index: usize, t: &api::Track, is_playing: bool, hit_clip: Rect, is_radio: bool) {
    let hit = Hit::TrackRow { index };
    let group = HoverGroup::TrackRow(index);
    let amt = app.hover_amt_group(&hit);
    if is_playing || amt > 0.0 {
        let bg = if is_playing { theme::ROW_ACTIVE } else { theme::mix(theme::BG, theme::CARD, amt) };
        g.fill_round(Rect::new(r.x + s(4, dpi), r.y + s(2, dpi), r.w - s(8, dpi), r.h - s(4, dpi)), s(8, dpi) as f32, bg);
    }
    let f_num = Font::new(sf(11, dpi), false);
    let f_title = Font::new(sf(13, dpi), true);
    let f_sub = Font::new(sf(11, dpi), false);
    let num_w = s(30, dpi);
    let dur_w = s(56, dpi);
    let nx = r.x + s(8, dpi);
    if is_playing && app.audio_playing && !app.paused {
        let eq_area = Rect::new(nx, r.y, num_w, r.h);
        eq_bars(g, eq_area, dpi, now_ms(), s(14, dpi), theme::ACCENT);
        if let Some(vis) = clip_rect(eq_area, hit_clip) {
            app.eq_marks.push(EqMark { row: r, clip: vis });
        }
    } else {
        let num_col = if is_playing { theme::ACCENT } else { theme::TEXT_DIM };
        let mut nbuf = [0u8; 24];
        let ns = crate::fmt_usize_buf(index + 1, &mut nbuf);
        g.text(ns, &f_num, Rect::new(nx, r.y, num_w, r.h), num_col, TextFlags::RIGHT | TextFlags::VCENTER);
    }
    // Album cover thumbnail between the number and the title.
    let cs = s(38, dpi);
    let cr = Rect::new(nx + num_w + s(10, dpi), r.y + (r.h - cs) / 2, cs, cs);
    let crad = s(6, dpi) as f32;
    if !draw_cover(app, g, cr, crad, &t.cover_uri) {
        g.fill_round(cr, crad, theme::CARD);
        icons::draw_cached(g, Icon::Note, cr.inset(s(11, dpi)), theme::TEXT_DIM);
    }
    let tx = cr.right() + s(12, dpi);
    let dur_x = r.right() - s(10, dpi) - dur_w;
    // Слот под сердечко слева от длительности: резервируем место, чтобы
    // название не прыгало при наведении.
    let like_slot = s(30, dpi);
    let lr = s(26, dpi);
    let like_rect = Rect::new(dur_x - like_slot + (like_slot - lr) / 2, r.y + (r.h - lr) / 2, lr, lr);
    let text_right = dur_x - like_slot - s(6, dpi);
    let badge_w = if is_radio { radio_badge_width(g, dpi) } else { 0 };
    let badge_gap = if is_radio { s(6, dpi) } else { 0 };
    let tw = (text_right - tx - badge_w - badge_gap).max(0);
    let title_col = if is_playing { theme::ACCENT } else { theme::TEXT };
    g.text(&t.title, &f_title, Rect::new(tx, r.y + s(7, dpi), tw, s(20, dpi)), title_col, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let mut dbuf = [0u8; 16];
    let dur = if t.duration_ms > 0 { crate::fmt_time_buf(t.duration_ms, &mut dbuf) } else { "" };
    g.text(dur, &f_sub, Rect::new(dur_x, r.y, dur_w, r.h), theme::TEXT_DIM, TextFlags::RIGHT | TextFlags::VCENTER);
    if is_radio {
        paint_radio_badge(g, text_right, r.y + r.h / 2, dpi);
    }
    add_hit_grouped(app, r, hit_clip, hit, group);
    add_hit_grouped(app, cr, hit_clip, Hit::TrackCover { index }, group);
    let artist_rect = Rect::new(tx, r.y + s(28, dpi), tw, s(18, dpi));
    paint_artist_line(
        app,
        g,
        dpi,
        artist_rect,
        hit_clip,
        &f_sub,
        t,
        None,
        Some(group),
        ArtistHitKind::Row,
        theme::TEXT_DIM,
    );
    // Сердечко как в Яндекс Музыке: появляется при наведении на строку,
    // у лайкнутых видно всегда; клик только по самой кнопке.
    let liked_now = app.liked.contains(&t.id);
    let like_hit = Hit::TrackLike { index };
    // Показываем сердечко сразу при входе курсора в строку (не ждём кадров
    // затухания), чтобы хит зоны успели появиться к первому клику.
    let row_hovered = app.hover_target.as_ref() == Some(&super::HoverTarget::Group(group));
    if liked_now || amt > 0.001 || row_hovered {
        let heart_hovered = app.hover.as_ref() == Some(&like_hit);
        let pressed = app.pressed.as_ref() == Some(&like_hit);
        if heart_hovered || pressed {
            g.fill_round(like_rect, s(7, dpi) as f32, if pressed { theme::CARD_HOVER } else { theme::PANEL });
        }
        let heart_col = if liked_now {
            if heart_hovered { theme::ACCENT_HOVER } else { theme::ACCENT }
        } else if heart_hovered {
            theme::TEXT
        } else {
            theme::LIKE_OFF
        };
        icons::draw_cached(g, Icon::Heart(liked_now), like_rect.inset(s(4, dpi)), heart_col);
        add_hit_grouped(app, like_rect, hit_clip, like_hit, group);
    }
}

/// Redraws only the equalizer patches of the playing row(s) into the existing
/// back buffer (60 fps animation), without touching hit zones or other pixels.
pub fn paint_eq_marks(app: &mut App, g: &G, marks: &[EqMark]) {
    let dpi = app.dpi;
    let now = now_ms();
    for m in marks {
        g.clip(m.clip);
        let r = m.row;
        let row_bg = Rect::new(r.x + s(4, dpi), r.y + s(2, dpi), r.w - s(8, dpi), r.h - s(4, dpi));
        g.fill_round(row_bg, s(8, dpi) as f32, theme::ROW_ACTIVE);
        let eq_area = Rect::new(r.x + s(8, dpi), r.y, s(30, dpi), r.h);
        eq_bars(g, eq_area, dpi, now, s(14, dpi), theme::ACCENT);
        g.reset_clip();
    }
}

/// Track list painted in scrolled world coordinates (no viewport math here:
/// the caller sets the clip and scroll). Hits use `base + i` row indices.
#[allow(clippy::too_many_arguments)]
fn paint_track_list(app: &mut App, g: &G, clip: Rect, dpi: u32, x: i32, w: i32, y: i32, tracks: &[api::Track], base: usize) -> i32 {
    let row_h = s(56, dpi);
    let playing = playing_row(app);
    let mut yy = y;
    for (i, t) in tracks.iter().enumerate() {
        let r = Rect::new(x, yy, w, row_h);
        if r.bottom() > clip.y && r.y < clip.bottom() {
            paint_track_row(app, g, r, dpi, base + i, t, playing == Some(base + i), clip, false);
        }
        yy += row_h;
    }
    yy - y
}

/// Paints the scrollable track list of the current screen between `top` and
/// the bottom of the content area. Adds `Hit::TrackRow` for visible rows only.
fn paint_rows(app: &mut App, g: &G, c: Rect, dpi: u32, top: i32) {
    paint_rows_ext(app, g, c, dpi, top, 0);
}

/// Like `paint_rows`, but reserves `extra_h` px below the track list for a
/// footer painted by the caller (e.g. saved radios on the Wave page).
fn paint_rows_ext(app: &mut App, g: &G, c: Rect, dpi: u32, top: i32, extra_h: i32) {
    let list = Rect::new(c.x + s(12, dpi), top, (c.w - s(24, dpi)).max(0), (c.bottom() - top).max(0));
    if list.h <= 0 || list.w <= 0 {
        return;
    }
    let row_h = s(56, dpi);
    let n = app.rows.len();
    // Radio marks apply only when `app.rows` is a prefix of the queue for the
    // same screen; otherwise every row is a regular track. Computed on the fly
    // instead of allocating a Vec<bool> per frame.
    let queue_matches = app.queue_ctx.as_ref() == Some(&app.view)
        && app.queue.as_ref().is_some_and(|q| {
            q.items.len() >= n && q.items.iter().zip(app.rows.iter()).all(|(a, b)| a.id == b.id)
        });
    let mut sep = None;
    if queue_matches {
        if let Some(q) = app.queue.as_ref() {
            let mut p = n;
            while p > 0 && q.is_radio_item(p - 1) {
                p -= 1;
            }
            if p > 0 && p < n {
                sep = Some(p);
            }
        }
    }
    let sep_h = if sep.is_some() { s(24, dpi) } else { 0 };
    let total = n as i32 * row_h + sep_h + extra_h.max(0);
    clamp_scroll(app, list, total);
    let scroll = app.scroll_px();

    if n == 0 {
        let f = Font::new(sf(13, dpi), false);
        let msg = if app.loading { "Загрузка…" } else { "Здесь пока пусто" };
        g.text(msg, &f, Rect::new(list.x, list.y + s(36, dpi), list.w, s(24, dpi)), theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        return;
    }

    let playing = playing_row(app);
    let row_top = |i: usize| -> i32 {
        i as i32 * row_h + if sep.is_some_and(|p| i >= p) { sep_h } else { 0 }
    };
    // Move the rows out while painting so every row is borrowed instead of
    // cloned (api::Track owns several Strings).
    let rows = std::mem::take(&mut app.rows);
    g.clip(list);
    if let Some(p) = sep {
        let sy = list.y + p as i32 * row_h - scroll;
        if sy + sep_h > list.y && sy < list.bottom() {
            let f_sep = Font::new(sf(10, dpi), true);
            g.text(RADIO_SEP, &f_sep, Rect::new(list.x + s(8, dpi), sy, list.w - s(16, dpi), sep_h), theme::ACCENT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        }
    }
    for idx in 0..n {
        let y = list.y + row_top(idx) - scroll;
        if y >= list.bottom() {
            break;
        }
        if y + row_h <= list.y {
            continue;
        }
        let r = Rect::new(list.x, y, list.w, row_h);
        let is_radio = queue_matches && app.queue.as_ref().is_some_and(|q| q.is_radio_item(idx));
        paint_track_row(app, g, r, dpi, idx, &rows[idx], playing == Some(idx), list, is_radio);
    }
    g.reset_clip();
    app.rows = rows;
}

// ---------------------------------------------------------------------------
// Plan C: queue panel, settings, lyrics, year review.
// ---------------------------------------------------------------------------

fn fmt_minutes(ms: u64) -> String {
    let mins = ms / 60_000;
    let h = mins / 60;
    let m = mins % 60;
    if h > 0 {
        format!("{h} ч {m} мин")
    } else {
        format!("{m} мин")
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// Tonearm base relative to the disc centre, in disc radii.
const VINYL_PIVOT: (f32, f32) = (0.96, -1.02);
/// Parked arm angle (degrees, pointing right off the disc).
const VINYL_PARKED_DEG: f32 = 66.0;
/// Stylus arc around the tonearm pivot: constant radius 0.80 disc radii,
/// angles in screen degrees (0° = +x, 90° = down). The start sits on the
/// outer groove (0.939·r from the disc centre), the end on the label edge
/// (0.645·r); the old straight chord pulled the arm in to 0.7777·r mid-way
/// (−2.8 %), the arc keeps |q − pivot| = 0.80·r along the whole travel.
const VINYL_ARM_R: f32 = 0.80;
const VINYL_ARM_START_DEG: f32 = 93.4039;
const VINYL_ARM_END_DEG: f32 = 120.5708;

/// Disc radius for the fully opened vinyl overlay at this window size.
fn vinyl_target_radius(w: i32, h: i32, dpi: u32) -> f32 {
    let min_dim = w.min(h) as f32;
    (min_dim * 0.27).max(s(70, dpi) as f32).min(s(310, dpi) as f32)
}

/// Tonearm pivot in device pixels for the record centred at `(cx, cy)`.
fn vinyl_arm_pivot(cx: f32, cy: f32, r_disc: f32) -> (f32, f32) {
    (cx + r_disc * VINYL_PIVOT.0, cy + r_disc * VINYL_PIVOT.1)
}

/// Point on the stylus arc around `pivot` for `progress` 0..1.
fn vinyl_arc_point(pivot: (f32, f32), r_disc: f32, progress: f32) -> (f32, f32) {
    let p = progress.clamp(0.0, 1.0);
    let a = VINYL_ARM_START_DEG.to_radians()
        + (VINYL_ARM_END_DEG - VINYL_ARM_START_DEG).to_radians() * p;
    let l = VINYL_ARM_R * r_disc;
    (pivot.0 + l * a.cos(), pivot.1 + l * a.sin())
}

/// Start/end of the stylus arc in device pixels and the stylus point for
/// `progress` 0..1. All three points lie on the circle of radius
/// `VINYL_ARM_R · r_disc` around the pivot, so the arm never stretches.
fn vinyl_stylus_arc(cx: f32, cy: f32, r_disc: f32, progress: f32) -> ((f32, f32), (f32, f32), (f32, f32)) {
    let pivot = vinyl_arm_pivot(cx, cy, r_disc);
    (
        vinyl_arc_point(pivot, r_disc, 0.0),
        vinyl_arc_point(pivot, r_disc, 1.0),
        vinyl_arc_point(pivot, r_disc, progress),
    )
}

/// Ribbon polygon following the stylus arc (thickness `width` px) between
/// progress `from` and `to`. Round end caps are drawn as circles at `from`
/// and `to`; 96 steps for the whole sweep keeps the bend smooth.
fn vinyl_arc_strip(cx: f32, cy: f32, r_disc: f32, from: f32, to: f32, width: f32) -> Vec<(i32, i32)> {
    let pivot = vinyl_arm_pivot(cx, cy, r_disc);
    let a0 = VINYL_ARM_START_DEG.to_radians();
    let span = (VINYL_ARM_END_DEG - VINYL_ARM_START_DEG).to_radians();
    let l = VINYL_ARM_R * r_disc;
    let hw = width * 0.5;
    let from = from.clamp(0.0, 1.0);
    let to = to.clamp(0.0, 1.0);
    let steps = (((to - from).abs() * 96.0).ceil() as usize).max(2);
    let mut outer = Vec::with_capacity(steps + 1);
    let mut inner = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let p = from + (to - from) * i as f32 / steps as f32;
        let a = a0 + span * p;
        let (sn, cs) = (a.sin(), a.cos());
        outer.push(((pivot.0 + (l + hw) * cs).round() as i32, (pivot.1 + (l + hw) * sn).round() as i32));
        inner.push(((pivot.0 + (l - hw) * cs).round() as i32, (pivot.1 + (l - hw) * sn).round() as i32));
    }
    let mut pts = outer;
    inner.reverse();
    pts.extend_from_slice(&inner);
    pts
}

/// Angle of the cursor around the tonearm pivot (radians, 0° = +x, 90° = down)
/// for the fully opened vinyl overlay (disc at 0.58w / 0.50h, radius
/// `vinyl_target_radius`). Drag handling only runs while the overlay is open
/// (an active drag resets `vinyl_t` to 1), so the target geometry is exact.
pub fn vinyl_arm_pointer_angle(w: i32, h: i32, dpi: u32, x: i32, y: i32) -> f32 {
    let r = vinyl_target_radius(w, h, dpi);
    let pivot = vinyl_arm_pivot(w as f32 * 0.58, h as f32 * 0.50, r);
    (y as f32 - pivot.1).atan2(x as f32 - pivot.0)
}

/// Progress while dragging the stylus: the arm rotates around the pivot and
/// follows the cursor's angle 1:1 along the arc. `start_ang` is the cursor
/// angle around the pivot at press time, `start_prog` the progress then.
pub fn vinyl_drag_progress(w: i32, h: i32, dpi: u32, start_ang: f32, start_prog: f32, x: i32, y: i32) -> f32 {
    let cur = vinyl_arm_pointer_angle(w, h, dpi, x, y);
    let mut d = cur - start_ang;
    // Keep the delta in (−π, π] so crossing the ±π seam never jumps.
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    } else if d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    let sweep = (VINYL_ARM_END_DEG - VINYL_ARM_START_DEG).to_radians();
    (start_prog + d / sweep).clamp(0.0, 1.0)
}

/// Blends the alpha channel of `argb` with `f` in 0..1.
fn alpha_scale(argb: u32, f: f32) -> u32 {
    let a = (((argb >> 24) & 0xFF) as f32 * f.clamp(0.0, 1.0)).round() as u32;
    (argb & 0x00FF_FFFF) | (a.min(255) << 24)
}

/// Colours of a tonearm skin-switch arrow button: (fill, outline, chevron).
/// `hov` blends idle → hover; `vis` fades the whole button in/out.
fn arrow_colors(hov: f32, vis: f32) -> (u32, u32, u32) {
    let hov = hov.clamp(0.0, 1.0);
    let vis = vis.clamp(0.0, 1.0);
    let bg = theme::mix(
        alpha_scale(0xFF1B1C22, 0.88 * vis),
        alpha_scale(theme::CARD_HOVER, 0.96 * vis),
        hov,
    );
    let ring = theme::mix(
        alpha_scale(0x66FFFFFF, 0.55 * vis),
        alpha_scale(theme::ACCENT, 0.95 * vis),
        hov,
    );
    let chev = theme::mix(
        alpha_scale(0xFFF2F2F4, vis),
        alpha_scale(theme::ACCENT, 0.95 * vis),
        hov,
    );
    (bg, ring, chev)
}

/// Full-window "vinyl record" overlay: the clicked cover grows into a black
/// disc with grooves, spins with the music and gets a tonearm resting on it.
/// Scaled tonearm sprite (premultiplied ARGB) at the current overlay size.
struct TonearmSprite {
    skin: usize,
    w: i32,
    h: i32,
    pixels: Vec<u32>,
}

/// Rotated tonearm sprite cached per skin, quantised angle (0.25°) and pivot.
struct TonearmRot {
    key: (i32, i32, i32, i32, i32, i32),
    pixels: Vec<u32>,
    w: i32,
    h: i32,
    ox: i32,
    oy: i32,
}

thread_local! {
    static TONEARM_SPRITE: std::cell::RefCell<Option<TonearmSprite>> =
        std::cell::RefCell::new(None);
    static TONEARM_ROT: std::cell::RefCell<Vec<TonearmRot>> =
        std::cell::RefCell::new(Vec::new());
}

const TONEARM_ROT_CACHE: usize = 12;

/// Software-rotates a premultiplied ARGB sprite around `(pvx, pvy)` (canvas
/// pixels) by `deg` degrees clockwise using fixed-point bilinear filtering.
/// Returns the rotated pixels and their offset from the pivot inside the
/// bounding box `(pixels, w, h, ox, oy)`.
fn rotate_tonearm(
    src: &[u32],
    sw: i32,
    sh: i32,
    pvx: f32,
    pvy: f32,
    deg: f32,
) -> Option<(Vec<u32>, i32, i32, i32, i32)> {
    if sw <= 0 || sh <= 0 || src.len() < (sw as usize) * (sh as usize) {
        return None;
    }
    let (sin, cos) = (deg as f64).to_radians().sin_cos();
    let corners = [
        (-pvx as f64, -pvy as f64),
        (sw as f64 - pvx as f64, -pvy as f64),
        (-pvx as f64, sh as f64 - pvy as f64),
        (sw as f64 - pvx as f64, sh as f64 - pvy as f64),
    ];
    let (mut minx, mut maxx, mut miny, mut maxy) =
        (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for (x, y) in corners {
        let rx = x * cos - y * sin;
        let ry = x * sin + y * cos;
        minx = minx.min(rx);
        maxx = maxx.max(rx);
        miny = miny.min(ry);
        maxy = maxy.max(ry);
    }
    let x0 = minx.floor() as i32 - 1;
    let y0 = miny.floor() as i32 - 1;
    let bw = (maxx.ceil() as i32 + 1 - x0).max(1);
    let bh = (maxy.ceil() as i32 + 1 - y0).max(1);
    let w = bw as usize;
    let h = bh as usize;
    let mut dst = vec![0u32; w * h];
    let swu = sw as usize;
    let du = (cos * 65536.0).round() as i64;
    let dv = (-sin * 65536.0).round() as i64;
    let x0c = x0 as f64 + 0.5;
    for yy in 0..h {
        let oy = (y0 + yy as i32) as f64 + 0.5;
        let mut u = ((x0c * cos + oy * sin + pvx as f64 - 0.5) * 65536.0).round() as i64;
        let mut v = ((-x0c * sin + oy * cos + pvy as f64 - 0.5) * 65536.0).round() as i64;
        let row = yy * w;
        for xx in 0..w {
            let xi = (u >> 16) as i32;
            let yi = (v >> 16) as i32;
            let fx = ((u >> 8) & 0xFF) as u32;
            let fy = ((v >> 8) & 0xFF) as u32;
            let pix = |px: i32, py: i32| -> u32 {
                if px < 0 || py < 0 || px >= sw || py >= sh {
                    0
                } else {
                    src[py as usize * swu + px as usize]
                }
            };
            let top = lerp_argb8(pix(xi, yi), pix(xi + 1, yi), fx);
            let bot = lerp_argb8(pix(xi, yi + 1), pix(xi + 1, yi + 1), fx);
            dst[row + xx] = lerp_argb8(top, bot, fy);
            u += du;
            v += dv;
        }
    }
    Some((dst, bw, bh, x0, y0))
}

/// Draws the embedded tonearm skin `skin_idx` at `(pivot, ang, arm_len)`. The
/// sprite is first downscaled once per skin/overlay size (GDI+ bicubic), then
/// rotated in software and cached per skin and 0.25° — rotating the PNG through
/// GDI+ every frame cost ~15–18 ms, while cached rotation + AlphaBlend is cheap.
/// Returns false if the PNG could not be decoded.
fn paint_vinyl_tonearm(g: &G, skin_idx: usize, pivot: (f32, f32), ang: f32, arm_len: f32) -> bool {
    let skins = &super::draw::TONEARM_SKINS;
    let skin_i = skin_idx.min(skins.len() - 1);
    let skin = &skins[skin_i];
    let Some(bmp) = super::draw::tonearm_bitmap(skin_i) else {
        return false;
    };
    let k = arm_len / skin.arm_len;
    let dx = (-skin.pivot.0 * k).round() as i32;
    let dy = (-skin.pivot.1 * k).round() as i32;
    let dw = (skin.w * k).ceil() as i32;
    let dh = (skin.h * k).ceil() as i32;
    if dw <= 0 || dh <= 0 {
        return false;
    }
    let pvx = (-dx) as f32;
    let pvy = (-dy) as f32;
    let deg = ang.to_degrees() - skin.alpha0_deg;
    let ang_q = (deg * 4.0).round() as i32;
    let key = (skin_i as i32, dw, dh, ang_q, pvx.round() as i32, pvy.round() as i32);
    let px = pivot.0.round() as i32;
    let py = pivot.1.round() as i32;
    TONEARM_ROT.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(r) = cache.iter().find(|r| r.key == key) {
            g.blit_argb(&r.pixels, r.w, r.h, px + r.ox, py + r.oy);
            return true;
        }
        let rotated = TONEARM_SPRITE.with(|cell| {
            let mut scaled = cell.borrow_mut();
            let stale = scaled
                .as_ref()
                .map(|s| s.skin != skin_i || s.w != dw || s.h != dh)
                .unwrap_or(true);
            if stale {
                let pixels = super::draw::render_argb(dw, dh, |sg| {
                    sg.draw_image_round(
                        bmp as *mut std::ffi::c_void,
                        Rect::new(0, 0, dw, dh),
                        0.0,
                    );
                });
                if pixels.iter().all(|&p| p == 0) {
                    return None;
                }
                *scaled = Some(TonearmSprite { skin: skin_i, w: dw, h: dh, pixels });
            }
            let s = scaled.as_ref()?;
            rotate_tonearm(&s.pixels, dw, dh, pvx, pvy, ang_q as f32 / 4.0)
        });
        let Some((pixels, bw, bh, ox, oy)) = rotated else {
            return false;
        };
        g.blit_argb(&pixels, bw, bh, px + ox, py + oy);
        if cache.len() >= TONEARM_ROT_CACHE {
            cache.remove(0);
        }
        cache.push(TonearmRot { key, pixels, w: bw, h: bh, ox, oy });
        true
    })
}

/// Procedural tonearm kept as a fallback only if the embedded PNG sprite
/// fails to decode; normally `paint_vinyl_overlay` draws `tonearm.png`.
fn paint_vinyl_arm_fallback(g: &G, dpi: u32, r_disc: f32, pivot: (f32, f32), ang: f32, arm_len: f32) {
    let dir = (ang.cos(), ang.sin());
    let perp = (-dir.1, dir.0);
    let tipx = pivot.0 + dir.0 * arm_len;
    let tipy = pivot.1 + dir.1 * arm_len;
    let arm_w = (r_disc * 0.048).max(3.0);

    // Base plate + pivot.
    let base_r = (r_disc * 0.115).max(8.0);
    let base = Rect::new(
        (pivot.0 - base_r).round() as i32,
        (pivot.1 - base_r + s(3, dpi) as f32).round() as i32,
        (base_r * 2.0) as i32,
        (base_r * 2.0) as i32,
    );
    g.fill_ellipse(Rect::new(base.x + s(3, dpi), base.y + s(4, dpi), base.w, base.h), 0x55000000);
    g.fill_ellipse(base, 0xFF23242A);
    g.stroke_ellipse(
        Rect::new(base.x - s(2, dpi), base.y - s(2, dpi), base.w + s(4, dpi), base.h + s(4, dpi)),
        0x55FFFFFF,
        (r_disc * 0.014).max(1.2),
    );
    let pivot_inner = (r_disc * 0.052).max(4.0);
    g.fill_ellipse(
        Rect::new((pivot.0 - pivot_inner).round() as i32, (pivot.1 - pivot_inner).round() as i32, (pivot_inner * 2.0) as i32, (pivot_inner * 2.0) as i32),
        theme::ACCENT,
    );

    // Cartridge head, seat and pointed needle: the tip is the moving marker
    // on the seek line (it replaces the old round stylus dot).
    let needle_len = r_disc * 0.068;
    let needle_base = (tipx - dir.0 * needle_len, tipy - dir.1 * needle_len);
    let hl = r_disc * 0.082;
    let hw = r_disc * 0.058;
    let mid = (needle_base.0 - dir.0 * hl, needle_base.1 - dir.1 * hl);
    let quad = |cx0: f32, cy0: f32, l: f32, ww: f32| -> Vec<(i32, i32)> {
        [
            (cx0 - dir.0 * l - perp.0 * ww, cy0 - dir.1 * l - perp.1 * ww),
            (cx0 + dir.0 * l - perp.0 * ww, cy0 + dir.1 * l - perp.1 * ww),
            (cx0 + dir.0 * l + perp.0 * ww, cy0 + dir.1 * l + perp.1 * ww),
            (cx0 - dir.0 * l + perp.0 * ww, cy0 - dir.1 * l + perp.1 * ww),
        ]
        .iter()
        .map(|(x, y)| (x.round() as i32, y.round() as i32))
        .collect()
    };
    // Arm shadow, dark core and light metal highlight (to the cartridge).
    g.draw_line(pivot.0 as i32 + s(2, dpi), pivot.1 as i32 + s(4, dpi), mid.0 as i32 + s(2, dpi), mid.1 as i32 + s(4, dpi), 0x44000000, arm_w * 1.1);
    g.draw_line(pivot.0 as i32, pivot.1 as i32, mid.0 as i32, mid.1 as i32, 0xFF2B2C33, arm_w * 1.05);
    g.draw_line(pivot.0 as i32, pivot.1 as i32, mid.0 as i32, mid.1 as i32, 0xFFD7D9E0, arm_w * 0.52);
    g.fill_poly(&quad(mid.0 + 1.5, mid.1 + 3.0, hl * 1.12, hw * 1.15), 0x66000000);
    g.fill_poly(&quad(mid.0, mid.1, hl, hw), 0xFF2D2E36);
    g.fill_poly(&quad(mid.0, mid.1, hl * 0.78, hw * 0.66), 0xFFC9CCD4);
    // Needle: dark underlay for contrast, bright metallic cone ending at tip.
    let nb_half = (r_disc * 0.024).max(2.2);
    let tri = |b: (f32, f32), hh: f32, ax: f32, ay: f32| -> Vec<(i32, i32)> {
        vec![
            ((b.0 - perp.0 * hh).round() as i32, (b.1 - perp.1 * hh).round() as i32),
            ((b.0 + perp.0 * hh).round() as i32, (b.1 + perp.1 * hh).round() as i32),
            (ax.round() as i32, ay.round() as i32),
        ]
    };
    g.fill_poly(
        &tri(
            (needle_base.0 - dir.0 * 1.5, needle_base.1 - dir.1 * 1.5),
            nb_half + 1.4,
            tipx + dir.0 * 1.2,
            tipy + dir.1 * 1.2,
        ),
        0xAA000000,
    );
    g.fill_poly(&tri(needle_base, nb_half, tipx, tipy), 0xFFECEEF3);
    // Small accent band at the cartridge nose.
    let nose = (needle_base.0 - dir.0 * 1.0, needle_base.1 - dir.1 * 1.0);
    g.draw_line(
        (nose.0 - perp.0 * hw * 0.62).round() as i32,
        (nose.1 - perp.1 * hw * 0.62).round() as i32,
        (nose.0 + perp.0 * hw * 0.62).round() as i32,
        (nose.1 + perp.1 * hw * 0.62).round() as i32,
        alpha_scale(theme::ACCENT, 0.9),
        (r_disc * 0.02).max(2.0),
    );
}

fn paint_vinyl_overlay(app: &mut App, g: &G, l: &Layout) {
    let dpi = app.dpi;
    let w = app.width;
    let h = app.height;
    let _ = l;
    if !g.is_valid() || w <= 0 || h <= 0 {
        return;
    }
    let t = app.vinyl_t.clamp(0.0, 1.0);
    let te = ease_out_cubic(t);
    // Dark backdrop behind the record; clicking anywhere closes it. GDI
    // FillRect is much faster than alpha-blending a full-window rect in GDI+.
    g.fill_gdi(Rect::new(0, 0, w, h), theme::BG);
    app.hits.add(Rect::new(0, 0, w, h), Hit::VinylClose);

    // Кнопка «Скины» у верхнего края: зона наведения + выезжающая плашка.
    if app.vinyl_open && !app.tonearm_catalog_open {
        app.hits.add(Rect::new(0, 0, w, s(64, dpi)), Hit::VinylSkinsZone);
        let bw = s(132, dpi);
        let bh = s(34, dpi);
        let skins_vis = anim::hover_amount(
            app.vinyl_skins_ui,
            app.vinyl_skins_ui_since.map(|t| t.elapsed().as_secs_f32() * 1000.0),
        ) * te;
        let btn = Rect::new(
            (w - bw) / 2,
            s(10, dpi) - ((1.0 - skins_vis) * s(28, dpi) as f32).round() as i32,
            bw,
            bh,
        );
        app.hits.add(btn, Hit::VinylSkinsBtn);
        if skins_vis > 0.01 {
            let hov = app.hover_amt(&Hit::VinylSkinsBtn);
            let bg = alpha_scale(theme::mix(theme::CARD, theme::CARD_HOVER, hov), 0.92 * skins_vis);
            let fg = alpha_scale(theme::TEXT, skins_vis);
            let line = (s(1, dpi) as f32).max(1.0);
            g.fill_round(btn, bh as f32 / 2.0, bg);
            g.stroke_round(btn, bh as f32 / 2.0, alpha_scale(theme::BORDER, skins_vis), line);
            let f_btn = Font::new(sf(11, dpi), true);
            g.text("Скины", &f_btn, btn, fg, TextFlags::CENTER | TextFlags::VCENTER);
        }
    }

    // Target geometry: large record slightly right of centre, leaving room for
    // the track info on the left.
    let min_dim = w.min(h) as f32;
    let r_target = (min_dim * 0.27).max(s(70, dpi) as f32).min(s(310, dpi) as f32);
    let cx_t = w as f32 * 0.58;
    let cy_t = h as f32 * 0.50;
    let src = app.vinyl_src;
    let scx = src.x as f32 + src.w as f32 / 2.0;
    let scy = src.y as f32 + src.h as f32 / 2.0;
    let sr = (src.w.max(src.h) as f32 * 0.5).max(14.0);
    let cx = scx + (cx_t - scx) * te;
    let cy = scy + (cy_t - scy) * te;
    let r_cover = sr + (r_target * 0.62 - sr) * te;
    let r_disc = r_cover / 0.62;

    // Audio-reactive visualizer behind the record: shares the app-wide
    // smoothed/auto-normalized driver and follows the player-place settings.
    if te > 0.05 {
        let drive = app.viz;
        let st = viz::resolve_style(viz::VizPlace::Player, &app.settings.viz_player.style);
        let gain = viz::strength(app.settings.viz_player.strength);
        viz::paint_vinyl_viz(g, cx, cy, r_disc, w, h, dpi, te, &drive, st, gain);
    }

    let circle = |radius: f32| -> Rect {
        let d = (radius * 2.0).round().max(2.0) as i32;
        Rect::new((cx - radius).round() as i32, (cy - radius).round() as i32, d, d)
    };

    // Record artwork: procedural premultiplied ARGB pixels. The soft drop
    // shadow is static; the relief (sheen, grooves, gaps, label shadow, seam,
    // rim bevel) is rotated in software by `app.vinyl_angle` — the same angle
    // as the cover label — so the whole record spins as one piece.
    let (rcx, rcy) = (cx.round() as i32, cy.round() as i32);
    let (relief, half, shadow, shadow_half) = vinyl_disc_surface(rcx, rcy, r_disc, dpi);
    let dim = half * 2;
    let (x, y) = (rcx - half, rcy - half);
    let sh_dim = shadow_half * 2;
    g.blit_argb(&shadow, sh_dim, sh_dim, rcx - shadow_half, rcy - shadow_half);
    let angle = app.vinyl_angle;
    VINYL_DISC_ROT.with(|rot_cell| {
        let mut rot = rot_cell.borrow_mut();
        let key = (x, y, dim, angle.to_bits());
        let need = rot.as_ref().map(|r| r.key != key).unwrap_or(true);
        if need {
            let mut buf = rot.take().map(|r| r.pixels).unwrap_or_default();
            rotate_label_disc(&relief, dim, half as f32, &mut buf, angle);
            *rot = Some(VinylDiscRot { key, pixels: buf });
        }
        if let Some(r) = rot.as_ref() {
            g.blit_argb(&r.pixels, dim, dim, x, y);
        }
    });

    // Spinning cover label: the circular cover bitmap is rendered once per
    // track, rotated in software and alpha-blended with GDI each frame (GDI+
    // rotated resampling cost 12–17 ms per frame, far too slow for 60 fps).
    let track = app.current_track();
    let uri = track.as_ref().map(|t| t.cover_uri.clone()).unwrap_or_default();
    let label_px = (r_target * 0.62 * 2.0).round().max(2.0) as i32;
    let mut drew = false;
    if !uri.trim().is_empty() {
        if let Some(himg) = app.cover(&uri, label_px) {
            let himg = himg as *mut std::ffi::c_void;
            let rad = r_cover.round().max(1.0) as i32;
            let dim = rad * 2;
            let angle = app.vinyl_angle;
            drew = VINYL_ROT.with(|rot_cell| {
                let mut rot = rot_cell.borrow_mut();
                let pos = VINYL_LABEL.with(|lab_cell| {
                    let mut lab = lab_cell.borrow_mut();
                    let need = lab
                        .as_ref()
                        .map(|l| l.uri != uri || l.px != label_px)
                        .unwrap_or(true);
                    if need {
                        let pixels = super::draw::render_argb(label_px, label_px, |g| {
                            g.draw_image_round(
                                himg,
                                Rect::new(0, 0, label_px, label_px),
                                label_px as f32 / 2.0,
                            );
                        });
                        *lab = Some(VinylLabel { uri: uri.clone(), px: label_px, pixels });
                    }
                    lab.as_ref().map(|l| {
                        let key = (uri.clone(), label_px, dim, angle.to_bits());
                        let changed = VINYL_ROT_KEY.with(|k| k.borrow().as_ref() != Some(&key));
                        if changed {
                            rotate_label(&l.pixels, l.px, l.px, &mut rot, dim, dim, angle);
                            VINYL_ROT_KEY.with(|k| *k.borrow_mut() = Some(key));
                        }
                        ((cx - rad as f32).round() as i32, (cy - rad as f32).round() as i32)
                    })
                });
                if let Some((x, y)) = pos {
                    g.blit_argb(&rot, dim, dim, x, y);
                    true
                } else {
                    false
                }
            });
        }
    }
    if !drew {
        g.fill_ellipse(circle(r_cover), theme::CARD_HOVER);
        let isz = (r_cover * 0.6).round().max(4.0) as i32;
        icons::draw_cached(
            g,
            Icon::Note,
            Rect::new((cx - isz as f32 / 2.0) as i32, (cy - isz as f32 / 2.0) as i32, isz, isz),
            theme::TEXT_DIM,
        );
    }
    // Centre spindle hole.
    let hole = circle((r_disc * 0.034).max(1.5));
    g.fill_ellipse(hole, 0xFF0B0B0D);
    g.stroke_ellipse(hole, 0x66FFFFFF, (r_disc * 0.012).max(1.0));

    // Tonearm: pivot above-right of the record. Parked off the disc it points
    // right; when playback starts it swings onto the record. The stylus runs
    // along an arc of constant radius 0.80·r_disc around the pivot from the
    // outer groove to the label edge; the seek ribbon is drawn under the arm
    // and the needle itself is the moving marker.
    let arm = app.vinyl_arm.clamp(0.0, 1.0);
    let pivot = vinyl_arm_pivot(cx, cy, r_disc);
    let (q0, q1, q) = vinyl_stylus_arc(cx, cy, r_disc, app.vinyl_progress);
    let parked = VINYL_PARKED_DEG.to_radians();
    let target_ang = (q.1 - pivot.1).atan2(q.0 - pivot.0);
    let ang = parked + (target_ang - parked) * arm;
    // Constant arm length: the stylus travels along the arc around the pivot.
    let arm_len = VINYL_ARM_R * r_disc;

    // Skin arrows sit beside the middle of the arm; the hover zone covers the
    // whole arm (tail, pivot, tip) plus both arrows, registered before the
    // seek line so dragging the needle keeps priority.
    let dir = (ang.cos(), ang.sin());
    let arm_mid = (pivot.0 + dir.0 * arm_len * 0.45, pivot.1 + dir.1 * arm_len * 0.45);
    let btn_r = s(17, dpi).clamp(15, 22) as f32;
    let gap = btn_r + s(18, dpi) as f32;
    let prev_c = (arm_mid.0 - gap, arm_mid.1);
    let next_c = (arm_mid.0 + gap, arm_mid.1);
    let arrow_half = (btn_r + s(5, dpi) as f32).round() as i32;
    let arrow_rect = |c: (f32, f32)| -> Rect {
        Rect::new(
            c.0.round() as i32 - arrow_half,
            c.1.round() as i32 - arrow_half,
            arrow_half * 2,
            arrow_half * 2,
        )
    };
    let prev_hit = arrow_rect(prev_c);
    let next_hit = arrow_rect(next_c);
    if app.vinyl_open && !app.tonearm_catalog_open {
        let tail = (pivot.0 - dir.0 * arm_len * 0.55, pivot.1 - dir.1 * arm_len * 0.55);
        let tip = (pivot.0 + dir.0 * arm_len, pivot.1 + dir.1 * arm_len);
        let pad = (r_disc * 0.12).max(s(26, dpi) as f32);
        let xs = [pivot.0, tail.0, tip.0];
        let ys = [pivot.1, tail.1, tip.1];
        let minx = xs.iter().cloned().fold(f32::INFINITY, f32::min) - pad;
        let maxx = xs.iter().cloned().fold(f32::NEG_INFINITY, f32::max) + pad;
        let miny = ys.iter().cloned().fold(f32::INFINITY, f32::min) - pad;
        let maxy = ys.iter().cloned().fold(f32::NEG_INFINITY, f32::max) + pad;
        let ux0 = minx.min(prev_hit.x.min(next_hit.x) as f32);
        let uy0 = miny.min(prev_hit.y.min(next_hit.y) as f32);
        let ux1 = maxx.max(prev_hit.right().max(next_hit.right()) as f32);
        let uy1 = maxy.max(prev_hit.bottom().max(next_hit.bottom()) as f32);
        app.hits.add(
            Rect::new(
                ux0.round() as i32,
                uy0.round() as i32,
                (ux1 - ux0).round() as i32,
                (uy1 - uy0).round() as i32,
            ),
            Hit::VinylArmZone,
        );
    }

    // Seek arc under the tonearm: dark track from outer groove to the cover
    // edge, accent fill up to the needle and a soft time readout below it.
    let bar_a = 0.4 + 0.6 * arm;
    let bar_w = (r_disc * 0.036).max(s(4, dpi) as f32);
    let cap_r = (((bar_w / 2.0).ceil()) as i32).max(2);
    let track_col = alpha_scale(0xFF34353F, bar_a);
    let accent_col = alpha_scale(theme::ACCENT, bar_a);
    let dot = |p: (f32, f32), col: u32, radius: i32| {
        g.fill_ellipse(
            Rect::new(
                p.0.round() as i32 - radius,
                p.1.round() as i32 - radius,
                radius * 2,
                radius * 2,
            ),
            col,
        );
    };
    // Soft shadow ribbon + round shadow caps.
    g.fill_poly(&vinyl_arc_strip(cx, cy, r_disc, 0.0, 1.0, bar_w + 2.0), 0x55000000);
    dot(q0, 0x55000000, cap_r + 1);
    dot(q1, 0x55000000, cap_r + 1);
    // Dark track to the label edge, accent fill up to the needle.
    g.fill_poly(&vinyl_arc_strip(cx, cy, r_disc, 0.0, 1.0, bar_w), track_col);
    dot(q1, track_col, cap_r);
    if app.vinyl_progress > 0.001 {
        g.fill_poly(&vinyl_arc_strip(cx, cy, r_disc, 0.0, app.vinyl_progress, bar_w), accent_col);
        dot(q, accent_col, cap_r);
    }
    dot(q0, accent_col, cap_r);
    if let Some(len_ms) = Some(app.length_ms).filter(|&v| v > 0) {
        let pos_ms = if app.vinyl_drag.is_some() {
            (app.vinyl_progress.clamp(0.0, 1.0) * len_ms as f32).round() as u64
        } else {
            app.display_position_ms().min(len_ms)
        };
        let f_time = Font::new(sf(12, dpi), true);
        let label = format!("{} / {}", crate::fmt_time(pos_ms), crate::fmt_time(len_ms));
        let lw = s(130, dpi);
        let lx = ((q0.0 + q1.0) * 0.5 - lw as f32 * 0.5).round() as i32;
        let ly = (q0.1.max(q1.1) + r_disc * 0.105).round() as i32;
        g.text(
            &label,
            &f_time,
            Rect::new(lx, ly, lw, s(20, dpi)),
            alpha_scale(0xFFF2F2F4, bar_a),
            TextFlags::CENTER | TextFlags::VCENTER,
        );
        // Generous drag zone around the seek arc and the needle/cartridge.
        // The arc lies within 90°..180° around the pivot, so its bbox equals
        // the bbox of its endpoints q0/q1.
        let pad = r_disc * 0.12;
        let hx0 = q1.0.min(q0.0) - pad;
        let hx1 = q1.0.max(q0.0) + pad;
        let hy0 = q0.1.min(q1.1) - r_disc * 0.23;
        let hy1 = q0.1.max(q1.1) + r_disc * 0.19;
        app.hits.add(
            Rect::new(
                hx0.round() as i32,
                hy0.round() as i32,
                (hx1 - hx0).round() as i32,
                (hy1 - hy0).round() as i32,
            ),
            Hit::VinylArm,
        );
    }

    // Tonearm: embedded PNG of the selected skin (pivot/alpha0/arm_len come
    // from the skin table). Scaling by the actual arm length keeps the tip
    // exactly on the seek line at arm = 1 and lets it ride the arc while the
    // arm swings in/out. Software rotation + cache keeps the overlay cheap.
    let skin_idx = app.display_tonearm_index();
    if !paint_vinyl_tonearm(g, skin_idx, pivot, ang, arm_len) {
        paint_vinyl_arm_fallback(g, dpi, r_disc, pivot, ang, arm_len);
    }
    // Живые эффекты поверх трубы тонарма и до стрелок переключения трека.
    let fx_tip = (pivot.0 + dir.0 * arm_len * 0.92, pivot.1 + dir.1 * arm_len * 0.92);
    let fx_geom = tonearm_fx::FxGeom {
        cx,
        cy,
        r_disc,
        pivot,
        ang,
        arm_len,
        arm_mid,
        tip: fx_tip,
        w,
        h,
    };
    let fx_drive = app.viz;
    tonearm_fx::paint(g, draw::TONEARM_SKINS[skin_idx].id, &fx_geom, &fx_drive, dpi);
    // Skin arrows: hit zones stay active while the overlay is open; visually
    // they fade in while the cursor is in the tonearm/arrow zone.
    if app.vinyl_open && !app.tonearm_catalog_open {
        app.hits.add(prev_hit, Hit::VinylArmPrev);
        app.hits.add(next_hit, Hit::VinylArmNext);
    }
    let arm_ui_ms = app.vinyl_arm_ui_since.map(|t| t.elapsed().as_secs_f32() * 1000.0);
    let arrows_vis = if app.vinyl_open && !app.tonearm_catalog_open {
        anim::hover_amount(app.vinyl_arm_ui, arm_ui_ms) * te
    } else {
        0.0
    };
    if arrows_vis > 0.01 {
        let hov_prev = app.hover_amt(&Hit::VinylArmPrev);
        let hov_next = app.hover_amt(&Hit::VinylArmNext);
        let stroke_w = (1.3 * s(1, dpi) as f32).max(1.0);
        let chev_w = (2.0 * s(1, dpi) as f32).clamp(1.6, 2.6);
        let dx = s(3, dpi) as f32;
        let dy = s(6, dpi) as f32;
        let draw_arrow = |c: (f32, f32), hov: f32, left: bool| {
            let d = (btn_r * 2.0).round() as i32;
            let cr = Rect::new(
                c.0.round() as i32 - d / 2,
                c.1.round() as i32 - d / 2,
                d,
                d,
            );
            let (bg, ring, col) = arrow_colors(hov, arrows_vis);
            g.fill_ellipse(cr, bg);
            g.stroke_ellipse(cr, ring, stroke_w);
            let cy_i = c.1.round() as i32;
            let sgn = if left { 1.0 } else { -1.0 };
            let outer_x = (c.0 + dx * sgn).round() as i32;
            let vertex_x = (c.0 - dx * sgn).round() as i32;
            let top_y = (c.1 - dy).round() as i32;
            let bot_y = (c.1 + dy).round() as i32;
            g.draw_line(outer_x, top_y, vertex_x, cy_i, col, chev_w);
            g.draw_line(vertex_x, cy_i, outer_x, bot_y, col, chev_w);
            // Round caps and join without new FFI: small filled circles at the
            // three chevron points (radius = half of the stroke width).
            let cap_d = chev_w.round().max(2.0) as i32;
            let cap_r = cap_d / 2;
            for (px, py) in [(outer_x, top_y), (vertex_x, cy_i), (outer_x, bot_y)] {
                g.fill_ellipse(Rect::new(px - cap_r, py - cap_r, cap_d, cap_d), col);
            }
        };
        draw_arrow(prev_c, hov_prev, true);
        draw_arrow(next_c, hov_next, false);
    }

    // Track info on the left (fades in with the zoom).
    let info_a = ((te - 0.25) / 0.75).clamp(0.0, 1.0);
    let info_x = (w as f32 * 0.055).round() as i32;
    let info_w = (cx - r_disc - info_x as f32 - s(30, dpi) as f32).max(0.0) as i32;
    if info_w > s(120, dpi) && info_a > 0.01 {
        let fade = |argb: u32| -> u32 {
            let base_a = (argb >> 24) & 0xFF;
            let a = ((base_a as f32) * info_a).round() as u32;
            (argb & 0x00FF_FFFF) | (a << 24)
        };
        let y = (cy - r_disc * 0.42).round() as i32;
        let f_label = Font::new(sf(11, dpi), true);
        g.text("СЕЙЧАС ИГРАЕТ", &f_label, Rect::new(info_x, y, info_w, s(16, dpi)), fade(theme::ACCENT), TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        if let Some(tr) = &track {
            let f_title = Font::new(sf(28, dpi), true);
            let title_r = Rect::new(info_x, y + s(24, dpi), info_w, s(110, dpi));
            g.text(&tr.title, &f_title, title_r, fade(theme::TEXT), TextFlags::LEFT | TextFlags::WRAP | TextFlags::ELLIPSIS);
            let f_artist = Font::new(sf(17, dpi), false);
            let artist_r = Rect::new(info_x, title_r.bottom() + s(8, dpi), info_w, s(24, dpi));
            g.text(&tr.artist, &f_artist, artist_r, fade(theme::TEXT_DIM), TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            let f_hint = Font::new(sf(12, dpi), false);
            let hint_r = Rect::new(info_x, h - s(54, dpi), info_w, s(20, dpi));
            g.text("Нажмите на обложку или Esc, чтобы вернуться", &f_hint, hint_r, fade(theme::TEXT_DIM), TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        }
    }

}

// ---------------------------------------------------------------------------
// Layered mini player (WS_EX_LAYERED + UpdateLayeredWindow, per-pixel alpha)
// ---------------------------------------------------------------------------

/// Cached layers and sprites for the layered mini player window. Rebuilt only
/// when the track, cover bucket, size, DPI or hover/play/like state changes;
/// every 60 fps frame is just a few memcpy / bilinear-blend passes.
pub struct MiniCache {
    shadow_key: Option<(i32, i32, u32, u16)>,
    shadow: Vec<u32>,
    disc_shadow_key: Option<(i32, u32)>,
    disc_shadow: Vec<u32>,
    disc_shadow_half: i32,
    disc_key: Option<(i32, u32, String, usize)>,
    disc: Vec<u32>,
    disc_dim: i32,
    disc_half: i32,
    sleeve_key: Option<(i32, u32, String, usize)>,
    sleeve: Vec<u32>,
    ui_key: Option<(i32, u32, String, String, bool)>,
    ui: Vec<u32>,
    sprites: [Option<MiniSprite>; 4],
    badge_key: Option<(String, u32, u16)>,
    badge: Vec<u32>,
    badge_w: i32,
    badge_h: i32,
    frame: Vec<u32>,
    /// Premultiplied ARGB ячейки мини-визуализатора (билинейная выборка).
    viz_lut: Vec<u32>,
}

const VIZ_LUT_N: usize = 96;

struct MiniSprite {
    key: Option<(i32, u32, u32)>,
    px: Vec<u32>,
}

impl Default for MiniCache {
    fn default() -> Self {
        MiniCache {
            shadow_key: None,
            shadow: Vec::new(),
            disc_shadow_key: None,
            disc_shadow: Vec::new(),
            disc_shadow_half: 0,
            disc_key: None,
            disc: Vec::new(),
            disc_dim: 0,
            disc_half: 0,
            sleeve_key: None,
            sleeve: Vec::new(),
            ui_key: None,
            ui: Vec::new(),
            sprites: [None, None, None, None],
            badge_key: None,
            badge: Vec::new(),
            badge_w: 0,
            badge_h: 0,
            frame: Vec::new(),
            viz_lut: vec![0u32; VIZ_LUT_N * VIZ_LUT_N],
        }
    }
}

/// Билинейная интерполяция четырёх premultiplied ARGB ячеек LUT.
#[inline]
fn bilerp_argb(p00: u32, p01: u32, p10: u32, p11: u32, tx: f32, ty: f32) -> u32 {
    let w00 = (1.0 - tx) * (1.0 - ty);
    let w01 = tx * (1.0 - ty);
    let w10 = (1.0 - tx) * ty;
    let w11 = tx * ty;
    let mix = |shift: u32| -> u32 {
        let v = ((p00 >> shift) & 0xFF) as f32 * w00
            + ((p01 >> shift) & 0xFF) as f32 * w01
            + ((p10 >> shift) & 0xFF) as f32 * w10
            + ((p11 >> shift) & 0xFF) as f32 * w11;
        v.round().clamp(0.0, 255.0) as u32
    };
    (mix(24) << 24) | (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

/// Source-over of premultiplied ARGB `src` onto premultiplied `dst`.
#[inline]
fn blend_over(dst: &mut u32, src: u32) {
    let sa = src >> 24;
    if sa == 0 {
        return;
    }
    if sa == 255 {
        *dst = src;
        return;
    }
    let inv = 255 - sa;
    let d = *dst;
    let da = d >> 24;
    let dr = (d >> 16) & 0xFF;
    let dg = (d >> 8) & 0xFF;
    let db = d & 0xFF;
    let sr = (src >> 16) & 0xFF;
    let sg = (src >> 8) & 0xFF;
    let sb = src & 0xFF;
    let oa = (sa + (da * inv + 127) / 255).min(255);
    let or = (sr + (dr * inv + 127) / 255).min(255);
    let og = (sg + (dg * inv + 127) / 255).min(255);
    let ob = (sb + (db * inv + 127) / 255).min(255);
    *dst = (oa << 24) | (or << 16) | (og << 8) | ob;
}

/// Source-over blit of a premultiplied ARGB layer into `frame`.
fn overlay_layer(frame: &mut [u32], dw: i32, dh: i32, layer: &[u32], lw: i32, lh: i32, ox: i32, oy: i32) {
    if lw <= 0 || lh <= 0 || layer.len() < (lw as usize) * (lh as usize) {
        return;
    }
    for ly in 0..lh {
        let dy = oy + ly;
        if dy < 0 || dy >= dh {
            continue;
        }
        for lx in 0..lw {
            let dx = ox + lx;
            if dx < 0 || dx >= dw {
                continue;
            }
            let sp = layer[(ly * lw + lx) as usize];
            if sp != 0 {
                blend_over(&mut frame[(dy * dw + dx) as usize], sp);
            }
        }
    }
}

/// Soft bilinear rotation of a premultiplied ARGB layer around its centre
/// (clockwise for positive `angle_deg`, like GDI+), composited onto `dst` at
/// `(cx, cy)`. `dst` is `dw × dh` premultiplied pixels.
pub fn rotate_layer_bilinear(
    src: &[u32],
    sw: i32,
    sh: i32,
    cx: f32,
    cy: f32,
    angle_deg: f32,
    dst: &mut [u32],
    dw: i32,
    dh: i32,
) {
    if sw <= 0 || sh <= 0 || dw <= 0 || dh <= 0 || dst.len() < (dw as usize) * (dh as usize) {
        return;
    }
    if src.len() < (sw as usize) * (sh as usize) {
        return;
    }
    let (sin, cos) = (angle_deg as f64).to_radians().sin_cos();
    let scx = sw as f64 * 0.5;
    let scy = sh as f64 * 0.5;
    let cx = cx as f64;
    let cy = cy as f64;
    let half_w = scx + 1.0;
    let half_h = scy + 1.0;
    let x0 = ((cx - half_w).floor() as i32).max(0);
    let x1 = ((cx + half_w).ceil() as i32).min(dw);
    let y0 = ((cy - half_h).floor() as i32).max(0);
    let y1 = ((cy + half_h).ceil() as i32).min(dh);
    let swu = sw as usize;
    let shu = sh as usize;
    let sample = |xx: i32, yy: i32| -> u32 {
        if xx < 0 || yy < 0 || xx >= sw || yy >= sh {
            0
        } else {
            src[yy as usize * swu + xx as usize]
        }
    };
    for y in y0..y1 {
        let dy = y as f64 + 0.5 - cy;
        // Индексы пикселей — центры в (i + 0.5); вычитаем 0.5, чтобы
        // билинейная выборка не размывала слой на полпикселя.
        let mut sx = scx - 0.5 + (x0 as f64 + 0.5 - cx) * cos + dy * sin;
        let mut sy = scy - 0.5 - (x0 as f64 + 0.5 - cx) * sin + dy * cos;
        for x in x0..x1 {
            let ix = sx.floor() as i32;
            let iy = sy.floor() as i32;
            let p = if ix >= 0 && iy >= 0 && ix + 1 < sw && iy + 1 < sh {
                let r0 = iy as usize * swu + ix as usize;
                let p00 = src[r0];
                let p10 = src[r0 + 1];
                let p01 = src[r0 + swu];
                let p11 = src[r0 + swu + 1];
                // Most of the disc layer is transparent (outside the record,
                // soft corners): skip those pixels before bilinear blending.
                if (p00 | p10 | p01 | p11) >> 24 == 0 {
                    0
                } else {
                    let fx = (((sx - ix as f64) * 256.0).round() as i32).clamp(0, 256) as u32;
                    let fy = (((sy - iy as f64) * 256.0).round() as i32).clamp(0, 256) as u32;
                    let top = lerp_argb8(p00, p10, fx);
                    let bot = lerp_argb8(p01, p11, fx);
                    lerp_argb8(top, bot, fy)
                }
            } else if ix + 1 < 0 || iy + 1 < 0 || ix > sw || iy > sh {
                0
            } else {
                let fx = (((sx - ix as f64) * 256.0).round() as i32).clamp(0, 256) as u32;
                let fy = (((sy - iy as f64) * 256.0).round() as i32).clamp(0, 256) as u32;
                let top = lerp_argb8(sample(ix, iy), sample(ix + 1, iy), fx);
                let bot = lerp_argb8(sample(ix, iy + 1), sample(ix + 1, iy + 1), fx);
                lerp_argb8(top, bot, fy)
            };
            if p != 0 {
                blend_over(&mut dst[y as usize * dw as usize + x as usize], p);
            }
            sx += cos;
            sy -= sin;
        }
    }
    let _ = shu;
}

#[inline]
fn in_rounded_rect(lx: f32, ly: f32, w: f32, h: f32, r: f32) -> bool {
    if lx < 0.0 || ly < 0.0 || lx >= w || ly >= h {
        return false;
    }
    let r = r.min(w * 0.5).min(h * 0.5);
    let (cx, cy) = if lx < r && ly < r {
        (r, r)
    } else if lx > w - r && ly < r {
        (w - r, r)
    } else if lx < r && ly > h - r {
        (r, h - r)
    } else if lx > w - r && ly > h - r {
        (w - r, h - r)
    } else {
        return true;
    };
    let dx = lx - cx;
    let dy = ly - cy;
    dx * dx + dy * dy <= r * r
}

fn sd_round_rect(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hx = (w * 0.5 - r).max(0.0);
    let hy = (h * 0.5 - r).max(0.0);
    let qx = (px - cx).abs() - hx;
    let qy = (py - cy).abs() - hy;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Static shadow layer for the mini player: soft blurred rounded sleeve shadow
/// only, premultiplied black; the record shadow moves with the record and is
/// blitted separately.
fn mini_shadow_layer(w: i32, h: i32, dpi: u32, l: &widgets::MiniLayout) -> Vec<u32> {
    let mut px = vec![0u32; (w * h) as usize];
    let sr = l.sleeve;
    let rad = s(10, dpi) as f32;
    let sx = (sr.x + s(3, dpi)) as f32;
    let sy = (sr.y + s(6, dpi)) as f32;
    let bw = sr.w as f32;
    let bh = sr.h as f32;
    let blur = s(10, dpi) as f32;
    let x0 = ((sx - blur).floor() as i32).max(0);
    let y0 = ((sy - blur).floor() as i32).max(0);
    let x1 = ((sx + bw + blur).ceil() as i32).min(w);
    let y1 = ((sy + bh + blur).ceil() as i32).min(h);
    for y in y0..y1 {
        for x in x0..x1 {
            let sd = sd_round_rect(x as f32 + 0.5, y as f32 + 0.5, sx, sy, bw, bh, rad);
            let a = (0x77 as f32 * (1.0 - smoothstep(-blur * 0.25, blur, sd))).round() as u32;
            if a > 0 {
                blend_over(&mut px[(y * w + x) as usize], a << 24);
            }
        }
    }
    px
}

/// One-time sleeve layer (cover clipped to a rounded square, placeholder or
/// border) rendered through GDI+ for crisp downscale from the 400/700/1000
/// CDN bucket.
fn mini_sleeve_render(sz: i32, dpi: u32, rad: f32, handle_cover: usize) -> Vec<u32> {
    let one = (dpi as f32 / 96.0).max(1.0);
    super::draw::render_argb(sz, sz, |g| {
        let full = Rect::new(0, 0, sz, sz);
        if handle_cover != 0 {
            g.draw_image_round(handle_cover as *mut std::ffi::c_void, full, rad);
        } else {
            g.fill_round(full, rad, theme::CARD_HOVER);
            let isz = ((sz as f32) * 0.28).round() as i32;
            icons::draw_cached(
                g,
                Icon::Note,
                Rect::new((sz - isz) / 2, (sz - isz) / 2, isz, isz),
                theme::TEXT_DIM,
            );
        }
        g.stroke_round(full, rad, 0x40FFFFFF, one);
    })
}

fn mini_button_render(d: i32, dpi: u32, kind: u8, hover: bool, flag: bool, scale: f32) -> Vec<u32> {
    let one = (dpi as f32 / 96.0).max(1.0);
    super::draw::render_argb(d, d, |g| {
        let r = Rect::new(0, 0, d, d);
        match kind {
            0 => {
                g.fill_ellipse(r, if hover { 0xE62E2F39 } else { 0xCC1B1C22 });
                g.stroke_ellipse(r, 0x44FFFFFF, one);
                let inset = (d as f32 * 9.0 / 40.0).round() as i32;
                icons::draw_cached(g, Icon::Next, r.inset(inset), theme::TEXT);
            }
            1 => {
                g.fill_ellipse(r, if hover { theme::ACCENT_HOVER } else { theme::ACCENT });
                g.stroke_ellipse(r, 0x55FFFFFF, one);
                let inset = (d as f32 * 10.0 / 46.0).round() as i32;
                icons::draw_cached(g, if flag { Icon::Pause } else { Icon::Play }, r.inset(inset), theme::ON_ACCENT);
            }
            2 => {
                g.fill_ellipse(r, if hover { 0xE62E2F39 } else { 0xCC1B1C22 });
                g.stroke_ellipse(r, if flag { 0x88FF8A8A } else { 0x44FFFFFF }, one);
                let inset = (d as f32 * 9.0 / 40.0).round() as i32;
                let base = r.inset(inset);
                // Пульс лайка масштабирует только сердце вокруг центра кнопки.
                let scale = scale.clamp(1.0, 1.3);
                let (iw, ih) = (
                    ((base.w as f32 * scale).round() as i32).max(1),
                    ((base.h as f32 * scale).round() as i32).max(1),
                );
                let icon_rect = Rect::new(
                    base.x + (base.w - iw) / 2,
                    base.y + (base.h - ih) / 2,
                    iw,
                    ih,
                );
                icons::draw_cached(
                    g,
                    Icon::Heart(flag),
                    icon_rect,
                    if flag { theme::ACCENT } else { theme::TEXT },
                );
            }
            _ => {
                g.fill_ellipse(r, if hover { 0xAA000000 } else { 0x66000000 });
                let inset = (d as f32 * 6.0 / 26.0).round() as i32;
                icons::draw_cached(g, Icon::Close, r.inset(inset), theme::TEXT);
            }
        }
    })
}

fn ensure_mini_sprite(
    slot: &mut Option<MiniSprite>,
    d: i32,
    dpi: u32,
    kind: u8,
    hover: bool,
    flag: bool,
    scale: f32,
) {
    // Масштаб пульса квантуем до 0.01 и кладём в ключ кэша: спрайт
    // перерисовывается только когда сердце реально меняет размер.
    let pulse_q = if kind == 2 {
        ((scale.clamp(1.0, 1.3) - 1.0) * 100.0).round() as u32
    } else {
        0
    };
    let flags = (hover as u32) | ((flag as u32) << 1) | (pulse_q << 2);
    let key = (d, dpi, flags);
    let need = match slot {
        Some(sp) => sp.key != Some(key) || sp.px.len() != (d as usize) * (d as usize),
        None => true,
    };
    if need {
        let px = mini_button_render(d, dpi, kind, hover, flag, scale);
        *slot = Some(MiniSprite { key: Some(key), px });
    }
}

#[repr(C)]
struct MiniRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn GetWindowRect(hwnd: *mut std::ffi::c_void, r: *mut MiniRect) -> i32;
    fn SetWindowPos(
        hwnd: *mut std::ffi::c_void,
        after: *mut std::ffi::c_void,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
}

/// Renders one frame of the layered mini player and pushes it to `hwnd` with
/// `UpdateLayeredWindow` (per-pixel alpha). Called on every 60 fps tick.
pub fn present_mini(app: &mut App, hwnd: *mut std::ffi::c_void) {
    if hwnd.is_null() {
        return;
    }
    let dpi = app.dpi;
    let size_px = app.settings.mini_size;
    let l = widgets::mini_layout(dpi, size_px);
    let (w, h) = (l.w, l.h);
    if w <= 2 || h <= 2 {
        return;
    }
    app.mini_hits.clear();
    app.mini_hits.push((l.close, widgets::MiniHit::Close));
    app.mini_hits.push((l.next, widgets::MiniHit::Next));
    app.mini_hits.push((l.play, widgets::MiniHit::PlayPause));
    app.mini_hits.push((l.like, widgets::MiniHit::Like));

    let track = app.current_track();
    let cover_uri = track.as_ref().map(|t| t.cover_uri.clone()).unwrap_or_default();
    let title = track.as_ref().map(|t| t.title.clone()).unwrap_or_default();
    let artist = track.as_ref().map(|t| t.artist.clone()).unwrap_or_default();
    let liked_now = track.as_ref().map(|t| app.liked.contains(&t.id)).unwrap_or(false);
    let active_play = app.want_playing && !app.paused;
    let hover = app.mini_hover;
    let slide = app.mini_slide.clamp(0.0, 1.0);
    let angle = app.mini_angle;
    let drive = app.viz;
    let viz_style = viz::resolve_style(viz::VizPlace::Mini, &app.settings.viz_mini.style);
    let viz_gain = viz::strength(app.settings.viz_mini.strength);
    let preview = app.mini_preview;
    let like_scale = track
        .as_ref()
        .and_then(|t| app.like_pulse.as_ref().filter(|(id, _)| id == &t.id))
        .map(|(_, at)| anim::like_pulse_scale(at.elapsed().as_secs_f32() * 1000.0))
        .unwrap_or(1.0);

    let sr = l.sleeve;
    let sz = sr.w;
    let rad_s = s(10, dpi) as f32;
    let r = l.disc_r as f32;
    let r_label = ((r * 0.36).round() as i32).max(2);
    let has_cover = !cover_uri.trim().is_empty();
    let handle_cover = if has_cover {
        app.cover_hq(&cover_uri, sz).unwrap_or(0)
    } else {
        0
    };
    let handle_label = if has_cover {
        app.cover_hq(&cover_uri, r_label * 2).unwrap_or(0)
    } else {
        0
    };

    let cache = &mut app.mini_cache;

    // 1a. Static sleeve shadow.
    let shadow_key = (w, h, dpi, size_px);
    if cache.shadow_key != Some(shadow_key) {
        cache.shadow = mini_shadow_layer(w, h, dpi, &l);
        cache.shadow_key = Some(shadow_key);
    }
    // 1b. Record shadow: cached separately, moves together with the record.
    let dsh_key = (l.disc_r, dpi);
    if cache.disc_shadow_key != Some(dsh_key) {
        let (sp, half) = vinyl_shadow_pixels(r, dpi);
        cache.disc_shadow = sp;
        cache.disc_shadow_half = half;
        cache.disc_shadow_key = Some(dsh_key);
    }

    // 2. Record layer: procedural relief + rotating label (GDI+ into PARGB).
    let disc_key = (l.disc_r, dpi, cover_uri.clone(), handle_label);
    if cache.disc_key.as_ref() != Some(&disc_key) {
        let (mut pixels, half) = vinyl_disc_pixels(r, dpi);
        let dim = half * 2;
        super::draw::with_argb_surface(&mut pixels, dim, dim, |g| {
            let lr = Rect::new(half - r_label, half - r_label, r_label * 2, r_label * 2);
            if handle_label != 0 {
                g.draw_image_round(handle_label as *mut std::ffi::c_void, lr, r_label as f32);
            } else {
                g.fill_ellipse(lr, theme::CARD_HOVER);
                let isz = ((r_label as f32) * 1.1).round() as i32;
                icons::draw_cached(
                    g,
                    Icon::Note,
                    Rect::new(half - isz / 2, half - isz / 2, isz, isz),
                    theme::TEXT_DIM,
                );
            }
            let rr = r_label + 1;
            g.stroke_ellipse(
                Rect::new(half - rr, half - rr, rr * 2, rr * 2),
                0x55000000,
                (1.5 * dpi as f32 / 96.0).max(1.0),
            );
            let spr = (r * 0.032).max(2.0);
            let sd = (spr * 2.0).round() as i32;
            g.fill_ellipse(Rect::new(half - sd / 2, half - sd / 2, sd, sd), 0xFF0B0B0D);
        });
        cache.disc = pixels;
        cache.disc_dim = dim;
        cache.disc_half = half;
        cache.disc_key = Some(disc_key);
    }

    // 3. Crisp sleeve layer.
    let sleeve_key = (sz, dpi, cover_uri.clone(), handle_cover);
    if cache.sleeve_key.as_ref() != Some(&sleeve_key) {
        cache.sleeve = mini_sleeve_render(sz, dpi, rad_s, handle_cover);
        cache.sleeve_key = Some(sleeve_key);
    }

    // 4. Text strip layer.
    let ui_key = (sz, dpi, title.clone(), artist.clone(), track.is_none());
    if cache.ui_key.as_ref() != Some(&ui_key) {
        cache.ui = super::draw::render_argb(sz, sz, |g| {
            let strip = Rect::new(
                s(10, dpi),
                sz - s(54, dpi),
                (sz - s(20, dpi)).max(0),
                s(44, dpi),
            );
            g.fill_round(strip, s(8, dpi) as f32, 0xB3000000);
            if let Some(t) = &track {
                let f_t = Font::new(sf(13, dpi), true);
                let f_a = Font::new(sf(11, dpi), false);
                let tx = strip.x + s(9, dpi);
                let tw = (strip.w - s(18, dpi)).max(0);
                g.text(
                    &t.title,
                    &f_t,
                    Rect::new(tx, strip.y + s(4, dpi), tw, s(19, dpi)),
                    theme::TEXT,
                    TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
                );
                g.text(
                    &t.artist,
                    &f_a,
                    Rect::new(tx, strip.y + s(22, dpi), tw, s(16, dpi)),
                    0xFFD0D0D8,
                    TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
                );
            } else {
                let f_t = Font::new(sf(12, dpi), false);
                g.text(
                    "Ничего не играет",
                    &f_t,
                    strip,
                    theme::TEXT_DIM,
                    TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS,
                );
            }
        });
        cache.ui_key = Some(ui_key);
    }

    // 5. Button sprites (rebuilt only when hover / play / like changes).
    let hovered = |hit: widgets::MiniHit| hover == Some(hit);
    ensure_mini_sprite(&mut cache.sprites[0], l.next.w, dpi, 0, hovered(widgets::MiniHit::Next), false, 1.0);
    ensure_mini_sprite(&mut cache.sprites[1], l.play.w, dpi, 1, hovered(widgets::MiniHit::PlayPause), active_play, 1.0);
    ensure_mini_sprite(&mut cache.sprites[2], l.like.w, dpi, 2, hovered(widgets::MiniHit::Like), liked_now, like_scale);
    ensure_mini_sprite(&mut cache.sprites[3], l.close.w, dpi, 3, hovered(widgets::MiniHit::Close), false, 1.0);

    // 6. Size badge for the Settings preview.
    if preview {
        let l96 = widgets::mini_layout(96, size_px);
        let text = format!("{} × {}", l96.w, l96.h);
        let key = (text.clone(), dpi, size_px);
        if cache.badge_key.as_ref() != Some(&key) {
            let fpx = sf(11, dpi);
            let mut tw = 0.0f32;
            for ch in text.chars() {
                tw += match ch {
                    '0'..='9' => 0.62,
                    ' ' => 0.30,
                    '×' => 0.72,
                    _ => 0.58,
                } * fpx;
            }
            let pad_x = s(8, dpi);
            let bw = (tw.ceil() as i32 + pad_x * 2).max(s(24, dpi));
            let bh = (sf(11, dpi) * 1.5).ceil() as i32 + s(4, dpi) * 2;
            cache.badge = super::draw::render_argb(bw, bh, |g| {
                let r = Rect::new(0, 0, bw, bh);
                g.fill_round(r, bh as f32 / 2.0, 0xE6151518);
                let f = Font::new(sf(11, dpi), true);
                g.text(&text, &f, r, 0xFFFFFFFF, TextFlags::CENTER | TextFlags::VCENTER);
                g.stroke_round(r, bh as f32 / 2.0, 0x40FFFFFF, 1.0);
            });
            cache.badge_w = bw;
            cache.badge_h = bh;
            cache.badge_key = Some(key);
        }
    }

    // 7. Assemble the frame bottom-up: sleeve shadow → record shadow (moves
    //    with the record) → disc → sleeve → visualizer → text strip → buttons
    //    → size badge. The frame buffer is reused so a 60 fps tick does not
    //    allocate the whole window every time.
    let disc_cx = l.disc_cx_in as f32 + (l.disc_cx - l.disc_cx_in) as f32 * slide;
    cache.frame.clear();
    cache.frame.extend_from_slice(&cache.shadow);
    let sh_dim = cache.disc_shadow_half * 2;
    if sh_dim > 0 && cache.disc_shadow.len() >= (sh_dim as usize) * (sh_dim as usize) {
        overlay_layer(
            &mut cache.frame,
            w,
            h,
            &cache.disc_shadow,
            sh_dim,
            sh_dim,
            disc_cx.round() as i32 - cache.disc_shadow_half,
            l.disc_cy - cache.disc_shadow_half,
        );
    }
    rotate_layer_bilinear(
        &cache.disc,
        cache.disc_dim,
        cache.disc_dim,
        disc_cx,
        l.disc_cy as f32,
        angle,
        &mut cache.frame,
        w,
        h,
    );
    overlay_layer(&mut cache.frame, w, h, &cache.sleeve, sz, sz, sr.x, sr.y);
    if drive.active && sz > 0 {
        // Expensive per-pixel trigonometry is evaluated once on a 96×96 grid
        // (premultiplied ARGB with a soft warm/cool tint); the pixel loop
        // samples it bilinearly so there is no blockiness at 2–3 px cells.
        let sz_f = sz as f32;
        let n_f = VIZ_LUT_N as f32;
        viz::mini_visualizer_lut_into(sz_f, &drive, viz_style, viz_gain, VIZ_LUT_N, &mut cache.viz_lut);
        let lut = &cache.viz_lut;
        let n_i = VIZ_LUT_N as i32;
        for yy in 0..sz {
            let row_y = yy as f32 + 0.5;
            let full_row = row_y >= rad_s && row_y <= sz_f - rad_s;
            let fy = (row_y / sz_f) * n_f - 0.5;
            let y0 = fy.floor() as i32;
            let ty = (fy - y0 as f32).clamp(0.0, 1.0);
            let y0c = y0.clamp(0, n_i - 1) as usize;
            let y1c = (y0 + 1).clamp(0, n_i - 1) as usize;
            let r0 = y0c * VIZ_LUT_N;
            let r1 = y1c * VIZ_LUT_N;
            for xx in 0..sz {
                if !full_row && !in_rounded_rect(xx as f32 + 0.5, row_y, sz_f, sz_f, rad_s) {
                    continue;
                }
                let fx = ((xx as f32 + 0.5) / sz_f) * n_f - 0.5;
                let x0 = fx.floor() as i32;
                let tx = (fx - x0 as f32).clamp(0.0, 1.0);
                let x0c = x0.clamp(0, n_i - 1) as usize;
                let x1c = (x0 + 1).clamp(0, n_i - 1) as usize;
                let p00 = lut[r0 + x0c];
                let p01 = lut[r0 + x1c];
                let p10 = lut[r1 + x0c];
                let p11 = lut[r1 + x1c];
                let src = bilerp_argb(p00, p01, p10, p11, tx, ty);
                if src >= 0x0100_0000 {
                    blend_over(&mut cache.frame[((sr.y + yy) * w + sr.x + xx) as usize], src);
                }
            }
        }
    }
    overlay_layer(&mut cache.frame, w, h, &cache.ui, sz, sz, sr.x, sr.y);
    for (idx, rect) in [(0usize, l.next), (1, l.play), (2, l.like), (3, l.close)] {
        if let Some(sp) = &cache.sprites[idx] {
            overlay_layer(&mut cache.frame, w, h, &sp.px, rect.w, rect.h, rect.x, rect.y);
        }
    }
    if preview && cache.badge_key.is_some() {
        let bx = w - s(8, dpi) - cache.badge_w;
        let by = s(6, dpi);
        overlay_layer(&mut cache.frame, w, h, &cache.badge, cache.badge_w, cache.badge_h, bx, by);
    }

    let mut wr = MiniRect { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe {
        GetWindowRect(hwnd, &mut wr);
    }
    if wr.right - wr.left != w || wr.bottom - wr.top != h {
        unsafe {
            // SWP_NOZORDER = 0x0004, SWP_NOACTIVATE = 0x0010.
            SetWindowPos(hwnd, std::ptr::null_mut(), wr.left, wr.top, w, h, 0x0004 | 0x0010);
        }
    }
    super::draw::present_layered(hwnd, &cache.frame, w, h, wr.left, wr.top);
}

fn paint_queue_panel(app: &mut App, g: &G, l: &Layout) {
    // Take the queue while painting so rows and order are borrowed without
    // cloning; the queue is restored even on early return.
    let queue = app.queue.take();
    paint_queue_panel_with(app, g, l, queue.as_ref());
    app.queue = queue;
}

fn paint_queue_panel_with(
    app: &mut App,
    g: &G,
    l: &Layout,
    queue: Option<&crate::player::Queue>,
) {
    let dpi = app.dpi;
    let c = l.content;
    let w = s(368, dpi).min(c.w - s(24, dpi));
    // Slide-in from the right edge: t = 0 hidden, t = 1 docked.
    let dx = anim::panel_dx(app.queue_t, w + s(12, dpi));
    if dx >= w + s(12, dpi) - 1 {
        return;
    }
    let panel = Rect::new(c.right() - w - s(12, dpi) + dx, c.y + s(8, dpi), w, c.h - s(16, dpi));
    g.fill_round(panel, s(14, dpi) as f32, theme::PANEL);
    g.stroke_round(panel, s(14, dpi) as f32, theme::BORDER, 1.0);
    if dx == 0 {
        app.hits.add(panel, Hit::QueuePanel);
    }

    let items = queue.map(|q| q.items.as_slice()).unwrap_or(&[]);
    let order = queue.map(|q| q.order.as_slice()).unwrap_or(&[]);
    let current = queue.and_then(|q| q.current_item_index());
    let cur_pos = queue.and_then(|q| q.current_pos());
    let is_radio_pos = |pos: usize| -> bool {
        queue
            .and_then(|q| order.get(pos).map(|&i| q.is_radio_item(i)))
            .unwrap_or(false)
    };
    let radio_n = queue
        .map(|q| (0..q.items.len()).filter(|&i| q.is_radio_item(i)).count())
        .unwrap_or(0);
    // Tail separator: first radio position when the tail is non-empty and
    // does not cover the whole queue (no Vec<bool> needed).
    let mut sep = None;
    {
        let mut p = order.len();
        while p > 0 && is_radio_pos(p - 1) {
            p -= 1;
        }
        if p > 0 && p < order.len() {
            sep = Some(p);
        }
    }
    let sep_h = if sep.is_some() { s(24, dpi) } else { 0 };
    let f_title = Font::new(sf(14, dpi), true);
    let f_sub = Font::new(sf(11, dpi), false);
    let f_row = Font::new(sf(12, dpi), false);
    g.text("Очередь", &f_title, Rect::new(panel.x + s(16, dpi), panel.y + s(8, dpi), w - s(64, dpi), s(28, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
    let close = Rect::new(panel.right() - s(40, dpi), panel.y + s(9, dpi), s(28, dpi), s(28, dpi));
    icon_button(app, g, close, Icon::Close, Hit::QueueClose, theme::TEXT_DIM, dpi);
    if items.is_empty() || order.is_empty() {
        g.text("Очередь пуста", &f_sub, Rect::new(panel.x + s(16, dpi), panel.y + s(48, dpi), w - s(32, dpi), s(24, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
        return;
    }
    let state = if app.want_playing && !app.paused { "Играет" } else { "Пауза" };
    let mut sub = StackStr::new();
    sub.push_str(state);
    sub.push_str(" · ");
    let mut nbuf = [0u8; 24];
    sub.push_str(crate::fmt_usize_buf(items.len(), &mut nbuf));
    sub.push_str(" тр.");
    if radio_n > 0 {
        sub.push_str(" · +");
        let mut rbuf = [0u8; 24];
        sub.push_str(crate::fmt_usize_buf(radio_n, &mut rbuf));
        sub.push_str(" от «Моей волны»");
    }
    g.text(sub.as_str(), &f_sub, Rect::new(panel.x + s(16, dpi), panel.y + s(34, dpi), w - s(32, dpi), s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);

    let list = Rect::new(panel.x + s(8, dpi), panel.y + s(58, dpi), w - s(16, dpi), panel.h - s(66, dpi));
    let row_h = s(40, dpi);
    let row_top = |pos: usize| -> i32 {
        pos as i32 * row_h + if sep.is_some_and(|p| pos >= p) { sep_h } else { 0 }
    };
    let total = order.len() as i32 * row_h + sep_h;
    let max_scroll = (total - list.h).max(0);
    app.queue_scroll_max = max_scroll;
    // Автоподкрутка только при смене текущего трека (или при открытии панели),
    // чтобы колесо мыши могло пролистать очередь вручную.
    if app.queue_scroll_for != cur_pos {
        if let Some(cp) = cur_pos {
            let y = row_top(cp);
            if y < app.queue_scroll {
                app.queue_scroll = y;
            }
            if y + row_h > app.queue_scroll + list.h {
                app.queue_scroll = y + row_h - list.h;
            }
        }
        app.queue_scroll_for = cur_pos;
    }
    app.queue_scroll = app.queue_scroll.clamp(0, max_scroll);
    g.clip(list);
    if let Some(p) = sep {
        let sy = list.y + p as i32 * row_h - app.queue_scroll;
        if sy + sep_h > list.y && sy < list.bottom() {
            let f_sep = Font::new(sf(10, dpi), true);
            g.text(RADIO_SEP, &f_sep, Rect::new(list.x + s(8, dpi), sy, list.w - s(16, dpi), sep_h), theme::ACCENT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        }
    }
    let badge_w = radio_badge_width(g, dpi);
    for (pos, &item_idx) in order.iter().enumerate() {
        let y = list.y + row_top(pos) - app.queue_scroll;
        if y >= list.bottom() {
            break;
        }
        if y + row_h <= list.y {
            continue;
        }
        let Some(t) = items.get(item_idx) else {
            continue;
        };
        let is_radio = is_radio_pos(pos);
        let r = Rect::new(list.x, y, list.w, row_h);
        let amt = if dx == 0 { app.hover_amt(&Hit::QueueRow { index: item_idx }) } else { 0.0 };
        let is_cur = current == Some(item_idx);
        if is_cur || amt > 0.0 {
            let bg = if is_cur { theme::ROW_ACTIVE } else { theme::mix(theme::PANEL, theme::CARD, amt) };
            g.fill_round(r, s(8, dpi) as f32, bg);
        }
        let cs = s(30, dpi);
        let cr = Rect::new(r.x + s(8, dpi), r.y + (r.h - cs) / 2, cs, cs);
        if !draw_cover(app, g, cr, s(5, dpi) as f32, &t.cover_uri) {
            g.fill_round(cr, s(5, dpi) as f32, theme::CARD);
            icons::draw_cached(g, Icon::Note, cr.inset(s(8, dpi)), theme::TEXT_DIM);
        }
        let tx = cr.right() + s(10, dpi);
        let reserve = if is_radio { badge_w + s(6, dpi) } else { 0 };
        let tw = (r.right() - s(10, dpi) - reserve - tx).max(0);
        let col = if is_cur { theme::ACCENT } else { theme::TEXT };
        g.text(&t.title, &f_row, Rect::new(tx, r.y + s(3, dpi), tw, s(18, dpi)), col, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        g.text(&t.artist, &f_sub, Rect::new(tx, r.y + s(20, dpi), tw, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        if is_radio {
            paint_radio_badge(g, r.right() - s(10, dpi), r.y + r.h / 2, dpi);
        }
        if dx == 0 {
            add_hit(app, r, list, Hit::QueueRow { index: item_idx });
        }
    }
    g.reset_clip();
}

/// Модальный оверлей обновления поверх всего окна (затемнение 0xAA000000).
/// Рисуется только в полном кадре (`paint`), пока `app.update.modal()`.
fn paint_update_overlay(app: &mut App, g: &G) {
    use crate::updater::UpdatePhase;
    let dpi = app.dpi;
    let w = app.width;
    let h = app.height;
    if w <= 0 || h <= 0 {
        return;
    }
    let whole = Rect::new(0, 0, w, h);
    g.fill_rect(whole, 0xAA000000);
    let cw = s(520, dpi).min(w - s(32, dpi)).max(s(300, dpi));
    let ch = s(330, dpi).min(h - s(32, dpi)).max(s(240, dpi));
    let card = Rect::new((w - cw) / 2, (h - ch) / 2, cw, ch);
    g.fill_round(card, s(18, dpi) as f32, theme::CARD);
    g.stroke_round(card, s(18, dpi) as f32, theme::BORDER, 1.0);
    let pad = s(22, dpi);
    let f_title = Font::new(sf(18, dpi), true);
    let f_text = Font::new(sf(12, dpi), false);
    let f_small = Font::new(sf(10, dpi), false);
    let phase = app.update.phase;
    let info = app.update.info.clone();
    let version = info.as_ref().map(|i| i.version.clone()).unwrap_or_default();
    let title = match phase {
        UpdatePhase::Available => "Доступно обновление",
        UpdatePhase::Downloading => "Загрузка обновления",
        UpdatePhase::Ready => "Обновление готово",
        UpdatePhase::Error => "Не удалось обновить",
        UpdatePhase::Idle => "Обновления",
    };
    let title_col = if phase == UpdatePhase::Error { theme::ERROR } else { theme::TEXT };
    g.text(
        title,
        &f_title,
        Rect::new(card.x + pad, card.y + s(20, dpi), card.w - 2 * pad, s(28, dpi)),
        title_col,
        TextFlags::CENTER | TextFlags::VCENTER,
    );
    let subtitle = match phase {
        UpdatePhase::Available => format!("ym-rs {version} · у вас {}", crate::updater::CURRENT_VERSION),
        UpdatePhase::Downloading => format!("ym-rs {version} · скачиваем с GitHub Releases"),
        UpdatePhase::Ready => format!("ym-rs {version} скачана и проверена"),
        UpdatePhase::Error => "Проверьте подключение к интернету и попробуйте ещё раз".to_string(),
        UpdatePhase::Idle => String::new(),
    };
    if !subtitle.is_empty() {
        g.text(
            &subtitle,
            &f_text,
            Rect::new(card.x + pad, card.y + s(50, dpi), card.w - 2 * pad, s(18, dpi)),
            theme::TEXT_DIM,
            TextFlags::CENTER | TextFlags::VCENTER,
        );
    }
    let has_skip = matches!(phase, UpdatePhase::Available);
    let reserve_bottom = if has_skip { s(96, dpi) } else { s(72, dpi) };
    let body = Rect::new(
        card.x + pad,
        card.y + s(86, dpi),
        card.w - 2 * pad,
        (ch - s(86, dpi) - reserve_bottom).max(s(40, dpi)),
    );
    match phase {
        UpdatePhase::Available | UpdatePhase::Ready | UpdatePhase::Error => {
            let text = match phase {
                UpdatePhase::Available => {
                    let notes = info
                        .as_ref()
                        .map(|i| i.notes.trim().replace('\r', ""))
                        .unwrap_or_default();
                    if notes.is_empty() {
                        "Новая версия уже опубликована на GitHub. Нажмите «Обновить» — файл скачается и проверится автоматически.".to_string()
                    } else if notes.chars().count() > 700 {
                        notes.chars().take(700).collect::<String>() + "…"
                    } else {
                        notes
                    }
                }
                UpdatePhase::Ready => "Перезапустите приложение, чтобы перейти на новую версию. Если выбрать «При следующем запуске», обновление установится само при следующем открытии ym-rs.".to_string(),
                _ => app
                    .update
                    .error
                    .clone()
                    .unwrap_or_else(|| "Не удалось скачать обновление.".to_string()),
            };
            let col = if phase == UpdatePhase::Error { theme::TEXT } else { theme::TEXT_DIM };
            if !text.trim().is_empty() {
                g.text(text.trim(), &f_text, body, col, TextFlags::LEFT | TextFlags::WRAP);
            }
        }
        UpdatePhase::Downloading => {
            let done = app.update.done;
            let total = app.update.total;
            let frac = if total > 0 {
                (done as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let track = Rect::new(body.x, body.y + s(14, dpi), body.w, s(10, dpi));
            g.fill_round(track, s(5, dpi) as f32, theme::CARD_HOVER);
            let fill_w = ((body.w as f32) * frac).round() as i32;
            if fill_w > 0 {
                g.fill_round(
                    Rect::new(track.x, track.y, fill_w.max(s(6, dpi)), track.h),
                    s(5, dpi) as f32,
                    theme::ACCENT,
                );
            }
            let line = if total > 0 {
                format!(
                    "{:.1} / {:.1} МБ · {}%",
                    done as f64 / 1_048_576.0,
                    total as f64 / 1_048_576.0,
                    (frac * 100.0).round() as i32
                )
            } else {
                format!("{:.1} МБ скачано", done as f64 / 1_048_576.0)
            };
            g.text(
                &line,
                &f_small,
                Rect::new(body.x, track.bottom() + s(8, dpi), body.w, s(16, dpi)),
                theme::TEXT_DIM,
                TextFlags::CENTER | TextFlags::VCENTER,
            );
            g.text(
                "После загрузки файл проверится по SHA-256 из SHA256SUMS.txt.",
                &f_small,
                Rect::new(body.x, track.bottom() + s(28, dpi), body.w, s(16, dpi)),
                theme::TEXT_DIM,
                TextFlags::CENTER | TextFlags::VCENTER,
            );
        }
        UpdatePhase::Idle => {}
    }
    // Кнопки внизу карточки.
    let bh = s(34, dpi);
    let gap = s(8, dpi);
    let right = card.right() - pad;
    let primary_w = s(190, dpi);
    let secondary_w = s(180, dpi);
    let skip_h = if has_skip { s(22, dpi) } else { 0 };
    let by = card.bottom() - pad - bh - skip_h;
    match phase {
        UpdatePhase::Available => {
            let r_primary = Rect::new(right - primary_w, by, primary_w, bh);
            let r_later = Rect::new(r_primary.x - gap - secondary_w, by, secondary_w, bh);
            button_clipped(app, g, r_later, "Позже", None, Hit::UpdateLater, false, dpi, whole);
            button_clipped(app, g, r_primary, "Обновить", None, Hit::UpdateInstall, true, dpi, whole);
            // Строка «Пропустить эту версию».
            let fy = card.bottom() - pad - skip_h + s(2, dpi);
            let skip_rect = Rect::new(card.x + pad, fy, card.w - 2 * pad, skip_h);
            let amt = app.hover_amt(&Hit::UpdateSkip);
            let col = theme::mix(theme::TEXT_DIM, theme::TEXT, amt);
            g.text("Пропустить эту версию", &f_small, skip_rect, col, TextFlags::CENTER | TextFlags::VCENTER);
            add_hit(app, skip_rect, whole, Hit::UpdateSkip);
        }
        UpdatePhase::Downloading => {
            let r_hide = Rect::new(right - s(140, dpi), by, s(140, dpi), bh);
            button_clipped(app, g, r_hide, "Скрыть", None, Hit::UpdateLater, false, dpi, whole);
        }
        UpdatePhase::Ready => {
            let restart_w = s(190, dpi);
            let next_w = s(200, dpi);
            let r_restart = Rect::new(right - restart_w, by, restart_w, bh);
            let r_next = Rect::new(r_restart.x - gap - next_w, by, next_w, bh);
            button_clipped(app, g, r_next, "При следующем запуске", None, Hit::UpdateNextLaunch, false, dpi, whole);
            button_clipped(app, g, r_restart, "Перезапустить сейчас", None, Hit::UpdateRestart, true, dpi, whole);
        }
        UpdatePhase::Error => {
            let retry_w = s(120, dpi);
            let page_w = s(190, dpi);
            let later_w = s(100, dpi);
            let r_retry = Rect::new(right - retry_w, by, retry_w, bh);
            button_clipped(app, g, r_retry, "Повторить", None, Hit::UpdateRetry, true, dpi, whole);
            let has_page = info.as_ref().map(|i| !i.html_url.is_empty()).unwrap_or(false);
            if has_page {
                let r_page = Rect::new(r_retry.x - gap - page_w, by, page_w, bh);
                button_clipped(app, g, r_page, "Открыть страницу релиза", None, Hit::UpdateOpenPage, false, dpi, whole);
                let r_later = Rect::new(r_page.x - gap - later_w, by, later_w, bh);
                button_clipped(app, g, r_later, "Позже", None, Hit::UpdateLater, false, dpi, whole);
            } else {
                let r_later = Rect::new(r_retry.x - gap - later_w, by, later_w, bh);
                button_clipped(app, g, r_later, "Позже", None, Hit::UpdateLater, false, dpi, whole);
            }
        }
        UpdatePhase::Idle => {}
    }
}

fn paint_settings(app: &mut App, g: &G, c: Rect, dpi: u32) {
    let account = match &app.account {
        Some(a) if !a.login.is_empty() => format!("Аккаунт: {} (uid {})", a.login, app.uid),
        _ if !app.uid.is_empty() => format!("Аккаунт: uid {}", app.uid),
        _ => "Вход не выполнен".to_string(),
    };
    let ab = widgets::settings_account_button(c, dpi);
    let hw = (ab.x - c.x - s(36, dpi)).max(s(160, dpi));
    let fh_title = Font::new(sf(24, dpi), true);
    let fh_sub = Font::new(sf(12, dpi), false);
    g.text("Настройки", &fh_title, Rect::new(c.x + s(24, dpi), c.y + s(18, dpi), hw, s(32, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    g.text(&account, &fh_sub, Rect::new(c.x + s(24, dpi), c.y + s(52, dpi), hw, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let has_account = !app.uid.is_empty() && !app.token.trim().is_empty();
    let acc_label = if has_account { "Сменить аккаунт" } else { "Войти через Яндекс" };
    button(app, g, ab, acc_label, None, Hit::SettingsLogin, false, dpi);
    let area = widgets::settings_area(c, dpi);
    let base = widgets::settings_layout(c, dpi, 0);
    clamp_scroll(app, area, base.total_h);
    let lay = widgets::settings_layout(c, dpi, app.scroll_px());
    let f_title = Font::new(sf(14, dpi), true);
    let f_text = Font::new(sf(11, dpi), false);
    let f_small = Font::new(sf(10, dpi), false);
    let f_head = Font::new(sf(11, dpi), true);
    let pad = s(16, dpi);
    let tw = s(120, dpi);

    g.clip(area);
    let onscreen = |r: Rect| r.bottom() >= area.y && r.y <= area.bottom();

    // Group headings.
    for (k, hr) in lay.headers.iter().enumerate() {
        g.text(
            widgets::SETTINGS_GROUP_HEADERS[k],
            &f_head,
            *hr,
            theme::TEXT_DIM,
            TextFlags::LEFT | TextFlags::VCENTER,
        );
    }

    // 1. ОФОРМЛЕНИЕ: mini player card.
    let mc = lay.mini;
    let line_h = s(4, dpi).max(2);
    if onscreen(mc) {
    g.fill_round(mc, s(12, dpi) as f32, theme::CARD);
    // Заголовок — ширина с запасом под кнопку справа.
    let title_w = (mc.w - pad * 2 - s(224, dpi)).max(0);
    g.text("Мини-плеер", &f_title, Rect::new(mc.x + pad, mc.y + s(8, dpi), title_w, s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
    let on = app.settings.mini_auto_on_minimize;
    button_clipped(
        app,
        g,
        lay.mini_toggle,
        if on { "При сворачивании: вкл" } else { "При сворачивании: выкл" },
        None,
        Hit::SettingsMiniAutoToggle,
        on,
        dpi,
        area,
    );
    g.text("Размер окна. Наведите на ползунок — мини-плеер покажет себя в этом размере.", &f_text, Rect::new(mc.x + pad, mc.y + s(38, dpi), mc.w - pad * 2, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let tr = lay.mini_track;
    let span = (widgets::MINI_SIZE_MAX - widgets::MINI_SIZE_MIN) as f32;
    let frac = ((app.settings.mini_size.saturating_sub(widgets::MINI_SIZE_MIN)) as f32 / span).clamp(0.0, 1.0);
    let tx0 = tr.x + s(2, dpi);
    let tx1 = tr.right() - s(2, dpi);
    let cy = tr.y + tr.h / 2;
    g.fill_round(Rect::new(tx0, cy - line_h / 2, (tx1 - tx0).max(0), line_h), line_h as f32 / 2.0, 0x33FFFFFF);
    let hx = tx0 + ((tx1 - tx0) as f32 * frac).round() as i32;
    if hx > tx0 {
        g.fill_round(Rect::new(tx0, cy - line_h / 2, hx - tx0, line_h), line_h as f32 / 2.0, theme::ACCENT);
    }
    let amt = app.hover_amt(&Hit::MiniSizeSlider).max(if app.mini_size_drag { 1.0 } else { 0.0 });
    let hr = (s(8, dpi) as f32 * (1.0 + 0.125 * amt)).round() as i32;
    g.fill_ellipse(Rect::new(hx - hr, cy - hr, hr * 2, hr * 2), theme::mix(theme::ACCENT, theme::ACCENT_HOVER, amt));
    let l96 = widgets::mini_layout(96, app.settings.mini_size);
    let val = format!("{} × {}", l96.w, l96.h);
    g.text(&val, &f_text, Rect::new(mc.x + mc.w - pad - s(88, dpi), mc.y + s(86, dpi), s(88, dpi), s(32, dpi)), theme::TEXT, TextFlags::RIGHT | TextFlags::VCENTER);
    add_hit(app, tr, area, Hit::MiniSizeSlider);
    }

    // Visualizer cards: mini, player, bar.
    for pi in 0..3 {
        let p = viz::VizPlace::from_index(pi);
        let vc = lay.viz[pi];
    if onscreen(vc) {
        g.fill_round(vc, s(12, dpi) as f32, theme::CARD);
        g.text(p.title(), &f_title, Rect::new(vc.x + pad, vc.y + s(8, dpi), vc.w - pad * 2, s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
        g.text(p.hint(), &f_text, Rect::new(vc.x + pad, vc.y + s(30, dpi), vc.w - pad * 2, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        let (raw_style, strength) = match pi {
            0 => (app.settings.viz_mini.style.as_str(), app.settings.viz_mini.strength),
            1 => (app.settings.viz_player.style.as_str(), app.settings.viz_player.strength),
            _ => (app.settings.viz_bar.style.as_str(), app.settings.viz_bar.strength),
        };
        let active_style = viz::resolve_style(p, raw_style);
        g.text("Стиль", &f_text, Rect::new(vc.x + pad, vc.y + s(54, dpi), s(48, dpi), s(30, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
        for si in 0..p.styles().len() {
            let def = &p.styles()[si];
            let r = lay.viz_styles[pi][si];
            let hit = Hit::VizStyle { place: pi as u8, style: si as u8 };
            let active = active_style == def.id;
            let bg = if active { theme::ACCENT } else { theme::mix(theme::PANEL, theme::CARD_HOVER, app.hover_amt(&hit)) };
            let fg = if active { theme::ON_ACCENT } else { theme::TEXT };
            g.fill_round(r, s(8, dpi) as f32, bg);
            g.text(def.title, &f_text, r, fg, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            add_hit(app, r, area, hit);
        }
        g.text("Сила", &f_text, Rect::new(vc.x + pad, vc.y + s(94, dpi), s(48, dpi), s(30, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
        let strk = lay.viz_tracks[pi];
        let level = strength.clamp(viz::STRENGTH_MIN, viz::STRENGTH_MAX);
        let sfrac = (level as f32) / 200.0;
        let sx0 = strk.x + s(2, dpi);
        let sx1 = strk.right() - s(2, dpi);
        let smid = sx0 + (sx1 - sx0) / 2;
        let scy = strk.y + strk.h / 2;
        g.fill_round(Rect::new(sx0, scy - line_h / 2, (sx1 - sx0).max(0), line_h), line_h as f32 / 2.0, 0x33FFFFFF);
        let tick_w = s(2, dpi).max(2);
        g.fill_round(
            Rect::new(smid - tick_w / 2, scy - line_h / 2 - s(4, dpi), tick_w, line_h + s(8, dpi)),
            s(1, dpi) as f32,
            0x99FFFFFF,
        );
        let shx = smid + ((sx1 - sx0) as f32 * sfrac).round() as i32;
        if shx > smid {
            g.fill_round(Rect::new(smid, scy - line_h / 2, shx - smid, line_h), line_h as f32 / 2.0, theme::ACCENT);
        } else if shx < smid {
            let muted = (0x99 << 24) | (theme::ACCENT & 0x00FF_FFFF);
            g.fill_round(Rect::new(shx, scy - line_h / 2, smid - shx, line_h), line_h as f32 / 2.0, muted);
        }
        let shit = Hit::VizStrength(pi as u8);
        let samt = app.hover_amt(&shit).max(if app.viz_strength_drag == Some(pi) { 1.0 } else { 0.0 });
        let shr = (s(8, dpi) as f32 * (1.0 + 0.125 * samt)).round() as i32;
        g.fill_ellipse(Rect::new(shx - shr, scy - shr, shr * 2, shr * 2), theme::mix(theme::ACCENT, theme::ACCENT_HOVER, samt));
        let sval = viz::strength_label(level);
        g.text(&sval, &f_text, Rect::new(vc.right() - pad - s(64, dpi), vc.y + s(94, dpi), s(64, dpi), s(30, dpi)), theme::TEXT, TextFlags::RIGHT | TextFlags::VCENTER);
        add_hit(app, strk, area, shit);
    }
    }

    // 1b. ОФОРМЛЕНИЕ: задержка визуализатора (синхронизация с музыкой).
    let dc = lay.viz_delay;
    if onscreen(dc) {
    g.fill_round(dc, s(12, dpi) as f32, theme::CARD);
    g.text("Задержка визуализатора", &f_title, Rect::new(dc.x + pad, dc.y + s(8, dpi), dc.w - pad * 2, s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
    g.text("Если визуализатор опережает музыку — увеличьте, отстаёт — уменьшите.", &f_text, Rect::new(dc.x + pad, dc.y + s(30, dpi), dc.w - pad * 2, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let dtr = lay.viz_delay_track;
    let dmax = crate::audio_eq::DELAY_MAX_MS as f32;
    let dfrac = (app.settings.viz_delay_ms.min(crate::audio_eq::DELAY_MAX_MS) as f32 / dmax).clamp(0.0, 1.0);
    let dx0 = dtr.x + s(2, dpi);
    let dx1 = dtr.right() - s(2, dpi);
    let dcy = dtr.y + dtr.h / 2;
    g.fill_round(Rect::new(dx0, dcy - line_h / 2, (dx1 - dx0).max(0), line_h), line_h as f32 / 2.0, 0x33FFFFFF);
    let dhx = dx0 + ((dx1 - dx0) as f32 * dfrac).round() as i32;
    if dhx > dx0 {
        g.fill_round(Rect::new(dx0, dcy - line_h / 2, dhx - dx0, line_h), line_h as f32 / 2.0, theme::ACCENT);
    }
    let damt = app.hover_amt(&Hit::VizDelaySlider).max(if app.viz_delay_drag { 1.0 } else { 0.0 });
    let dhr = (s(8, dpi) as f32 * (1.0 + 0.125 * damt)).round() as i32;
    g.fill_ellipse(Rect::new(dhx - dhr, dcy - dhr, dhr * 2, dhr * 2), theme::mix(theme::ACCENT, theme::ACCENT_HOVER, damt));
    let dval = format!("{} мс", app.settings.viz_delay_ms.min(crate::audio_eq::DELAY_MAX_MS));
    g.text(&dval, &f_text, Rect::new(dc.right() - pad - s(72, dpi), dc.y + s(52, dpi), s(72, dpi), s(32, dpi)), theme::TEXT, TextFlags::RIGHT | TextFlags::VCENTER);
    add_hit(app, dtr, area, Hit::VizDelaySlider);
    }

    // 1c. ОФОРМЛЕНИЕ: тонармы (базовые и награды).
    let tc = lay.tonearms;
    if onscreen(tc) {
        let rp = app.rewards_progress();
        let n = draw::TONEARM_SKINS.len();
        let unlocked_cnt = (0..n).filter(|&i| rewards::is_skin_unlocked(draw::TONEARM_SKINS[i].id, &app.rewards, &rp)).count();
        let equipped = app.display_tonearm_index();
        g.text("Тонармы", &f_title, Rect::new(tc.x + pad, tc.y + s(8, dpi), tc.w - pad * 2, s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
        g.text(&format!("Открыто {} из {}", unlocked_cnt, n), &f_text, Rect::new(tc.x + pad, tc.y + s(8, dpi), tc.w - pad * 2, s(22, dpi)), theme::TEXT_DIM, TextFlags::RIGHT | TextFlags::VCENTER);
        g.text("Открываются за прослушивание и активность. Нажмите на открытый тонарм, чтобы выбрать его.", &f_text, Rect::new(tc.x + pad, tc.y + s(30, dpi), tc.w - pad * 2, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        for i in 0..n {
            let cell = lay.tonearm_cards[i];
            if !onscreen(cell) {
                continue;
            }
            let skin = &draw::TONEARM_SKINS[i];
            let hit = Hit::TonearmCard(i as u8);
            let unlocked = rewards::is_skin_unlocked(skin.id, &app.rewards, &rp);
            let hov = app.hover_amt(&hit);
            let bg = theme::mix(theme::PANEL, theme::CARD_HOVER, if unlocked { hov } else { hov * 0.4 });
            g.fill_round(cell, s(10, dpi) as f32, bg);
            // Мини-спрайт: 100dp в высоту, ширина по пропорции (768×1920 → 40dp).
            let sh = s(100, dpi);
            let sw = ((sh as f32) * (skin.w / skin.h)).round() as i32;
            let spr = Rect::new(cell.x + (cell.w - sw) / 2, cell.y + s(8, dpi), sw, sh);
            if let Some(bmp) = draw::tonearm_bitmap(i) {
                g.draw_image_round(bmp as *mut std::ffi::c_void, spr, 0.0);
            }
            if !unlocked {
                g.fill_rect(spr, 0xAA000000);
            }
            let fg_name = if unlocked { theme::TEXT } else { theme::TEXT_DIM };
            g.text(skin.title, &f_text, Rect::new(cell.x + s(2, dpi), cell.y + s(112, dpi), cell.w - s(4, dpi), s(16, dpi)), fg_name, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            let (hint, prog) = tonearm_card_texts(skin.id, &rp);
            g.text(&hint, &f_small, Rect::new(cell.x + s(4, dpi), cell.y + s(130, dpi), cell.w - s(8, dpi), s(24, dpi)), theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::WRAP);
            let (status, scol) = if !unlocked {
                (prog, theme::TEXT_DIM)
            } else if equipped == i {
                ("На проигрывателе".to_string(), theme::ACCENT)
            } else {
                ("Открыт".to_string(), theme::TEXT)
            };
            g.text(&status, &f_small, Rect::new(cell.x + s(4, dpi), cell.y + s(154, dpi), cell.w - s(8, dpi), s(18, dpi)), scol, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
            if equipped == i {
                g.stroke_round(cell, s(10, dpi) as f32, theme::ACCENT, s(2, dpi).max(1) as f32);
            }
            add_hit(app, cell, area, hit);
        }
    }

    // 1d. ОФОРМЛЕНИЕ: снежок (1 декабря — 28 февраля).
    let sn = lay.snow;
    if onscreen(sn) {
        g.fill_round(sn, s(12, dpi) as f32, theme::CARD);
        let sn_text_w = (sn.w - s(160, dpi)).max(0);
        g.text(
            "Снежок",
            &f_title,
            Rect::new(sn.x + pad, sn.y + s(8, dpi), sn_text_w, s(22, dpi)),
            theme::TEXT,
            TextFlags::LEFT | TextFlags::VCENTER,
        );
        let hint = if app.snow_season {
            "Идёт с 1 декабря по 28 февраля. Можно выключить."
        } else {
            "Появляется сам с 1 декабря по 28 февраля."
        };
        g.text(
            hint,
            &f_text,
            Rect::new(sn.x + pad, sn.y + s(30, dpi), sn_text_w, s(16, dpi)),
            theme::TEXT_DIM,
            TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
        );
        let on = app.settings.snow;
        button_clipped(
            app,
            g,
            lay.snow_toggle,
            if on { "Снег: вкл" } else { "Снег: выкл" },
            None,
            Hit::SettingsSnowToggle,
            on,
            dpi,
            area,
        );
    }

    // 2. ЗВУК: карточка с вкладками и ползунками собственного тракта.
    let sc = lay.sound;
    if onscreen(sc) {
        sound_page::paint_sound_card(app, g, sc, dpi);
    }

    // 3. ОКНО И СИСТЕМА: tray and Discord Rich Presence.
    let tc = lay.tray;
    if onscreen(tc) {
    g.fill_round(tc, s(12, dpi) as f32, theme::CARD);
    let tray_text_w = (tc.w - s(280, dpi)).max(0);
    g.text("Окно и Discord", &f_title, Rect::new(tc.x + pad, tc.y + s(8, dpi), tray_text_w, s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
    g.text("Крестик прячет окно в трей. Discord показывает друзьям, что вы слушаете.", &f_text, Rect::new(tc.x + pad, tc.y + s(30, dpi), tray_text_w, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let on = app.settings.close_to_tray;
    button_clipped(app, g, lay.tray_toggle, if on { "В трей: вкл" } else { "В трей: выкл" }, None, Hit::SettingsTrayToggle, on, dpi, area);
    let on = app.settings.discord_rpc;
    button_clipped(app, g, lay.discord_toggle, if on { "Discord: вкл" } else { "Discord: выкл" }, None, Hit::SettingsDiscordToggle, on, dpi, area);
    }

    // 3. ХРАНИЛИЩЕ: cover cache limit.
    let cc = lay.cache;
    if onscreen(cc) {
    g.fill_round(cc, s(12, dpi) as f32, theme::CARD);
    g.text("Кэш обложек", &f_title, Rect::new(cc.x + pad, cc.y + s(10, dpi), cc.w - pad * 2, s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
    let info = format!("Занято: {} · лимит {} МБ", super::fmt_bytes(app.cache_bytes), app.settings.cache_limit_mb);
    g.text(&info, &f_text, Rect::new(cc.x + pad, cc.y + s(32, dpi), cc.w - pad * 2, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
    let by = cc.y + s(58, dpi);
    let mut bx = cc.x + pad;
    for mb in [1024u64, 3072, 6144, 12288] {
        let label = format!("{} ГБ", mb / 1024);
        let bw = s(64, dpi);
        let active = app.settings.cache_limit_mb == mb;
        let hit = Hit::SettingsLimit(mb as u32);
        let r = Rect::new(bx, by, bw, s(30, dpi));
        let amt = app.hover_amt(&hit);
        let bg = if active { theme::ACCENT } else { theme::mix(theme::PANEL, theme::CARD_HOVER, amt) };
        let fg = if active { theme::ON_ACCENT } else { theme::TEXT };
        g.fill_round(r, s(8, dpi) as f32, bg);
        g.text(&label, &f_text, r, fg, TextFlags::CENTER | TextFlags::VCENTER);
        add_hit(app, r, area, hit);
        bx += bw + s(8, dpi);
    }
    let cw = s(132, dpi);
    let cr = Rect::new(cc.x + cc.w - cw - pad, by, cw, s(30, dpi));
    button_clipped(app, g, cr, "Очистить кэш", None, Hit::SettingsClearCache, false, dpi, area);
    if let Some(msg) = &app.cache_msg {
        g.text(msg, &f_text, Rect::new(cc.x + pad, cc.y + s(94, dpi), cc.w - pad * 2, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
    }

    // 4. ИИ-ВОЛНА: toggle and three native inputs (frames drawn here, EDITs on top).
    let ac = lay.ai;
    if onscreen(ac) {
    g.fill_round(ac, s(12, dpi) as f32, theme::CARD);
    g.text("ИИ-волна", &f_title, Rect::new(ac.x + pad, ac.y + s(8, dpi), ac.w - s(170, dpi), s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
    let atr = Rect::new(ac.x + ac.w - tw - pad, ac.y + s(6, dpi), tw, s(30, dpi));
    let on = app.settings.ai_wave.enabled;
    button_clipped(app, g, atr, if on { "ИИ: вкл" } else { "ИИ: выкл" }, None, Hit::SettingsAiToggle, on, dpi, area);
    g.text("OpenAI-совместимый сервер (chat/completions). Ключ хранится локально в settings.json.", &f_text, Rect::new(ac.x + pad, ac.y + s(32, dpi), ac.w - pad * 2, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    const LABELS: [&str; 3] = ["Адрес API", "Модель", "API-ключ"];
    const PLACEHOLDERS: [&str; 3] = ["https://api.deepseek.com", "например: deepseek-flash", "sk-…"];
    let f_field = Font::new(sf(13, dpi), false);
    for (i, frame) in lay.ai_edits.iter().enumerate() {
        g.text(LABELS[i], &f_text, Rect::new(ac.x + pad, frame.y, s(100, dpi), frame.h), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
        let focused = app.text_focus == TextFocus::Ai(super::ai_field_id(i));
        input::paint_field(
            g,
            *frame,
            &app.ai_fields[i],
            &f_field,
            &input::FieldLook {
                placeholder: PLACEHOLDERS[i],
                secret: i == 2,
                focused,
                radius: s(6, dpi) as f32,
                caret_visible: app.caret_on(),
                pad: s(8, dpi),
                dpi,
            },
        );
    }
    let ai = &app.settings.ai_wave;
    let hint = if ai.endpoint.is_empty() || ai.model.is_empty() {
        "Сервер не настроен — волна подбирается по правилам.".to_string()
    } else if ai.api_key.is_empty() {
        format!("Сервер: {} · модель: {} · без ключа", ai.endpoint, ai.model)
    } else {
        format!("Сервер: {} · модель: {} · ключ сохранён", ai.endpoint, ai.model)
    };
    g.text(&hint, &f_text, Rect::new(ac.x + pad, ac.y + s(160, dpi), ac.w - pad * 2, s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }

    // 4a. ПЕРЕНОС МУЗЫКИ: ссылка на библиотеку/плейлист другого аккаунта.
    let ic = lay.import;
    if onscreen(ic) {
        g.fill_round(ic, s(12, dpi) as f32, theme::CARD);
        g.text("Перенос музыки", &f_title, Rect::new(ic.x + pad, ic.y + s(8, dpi), ic.w - pad * 2, s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
        g.text("Ссылка на библиотеку или плейлист Яндекс Музыки — лайки и треки добавятся в текущий аккаунт.", &f_text, Rect::new(ic.x + pad, ic.y + s(32, dpi), ic.w - pad * 2, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        let f_imp = Font::new(sf(13, dpi), false);
        input::paint_field(
            g,
            lay.import_edit,
            &app.import_field,
            &f_imp,
            &input::FieldLook {
                placeholder: "https://music.yandex.ru/users/логин/playlists",
                secret: false,
                focused: app.text_focus == TextFocus::Import,
                radius: s(6, dpi) as f32,
                caret_visible: app.caret_on(),
                pad: s(8, dpi),
                dpi,
            },
        );
        let busy = app.import_ui.busy;
        if busy {
            let r = lay.import_btn;
            g.fill_round(r, s(8, dpi) as f32, theme::mix(theme::CARD, theme::CARD_HOVER, 0.5));
            g.text("Переношу…", &f_text, r, theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER);
        } else {
            button_clipped(app, g, lay.import_btn, "Перенести", None, Hit::ImportStart, true, dpi, area);
        }
        let body = Rect::new(ic.x + pad, ic.y + s(96, dpi), ic.w - pad * 2, s(124, dpi));
        if let Some(err) = &app.import_ui.error {
            g.text(err, &f_text, body, theme::ERROR, TextFlags::LEFT | TextFlags::WRAP);
        } else if busy {
            let msg = if app.import_ui.progress.is_empty() { "Переношу…" } else { app.import_ui.progress.as_str() };
            g.text(msg, &f_text, Rect::new(body.x, body.y, body.w, s(40, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::WRAP);
            g.text("Не закрывайте окно, пока перенос не закончится.", &f_text, Rect::new(body.x, body.y + s(44, dpi), body.w, s(20, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        } else if let Some(sum) = &app.import_ui.summary {
            let txt = crate::importer::format_summary(sum);
            g.text(&txt, &f_text, body, theme::TEXT, TextFlags::LEFT | TextFlags::WRAP);
        } else if crate::is_spotify_profile() {
            g.text("Перенос доступен только в профиле Яндекс Музыки.", &f_text, body, theme::TEXT_DIM, TextFlags::LEFT | TextFlags::WRAP);
        } else if app.token.is_empty() {
            g.text("Сначала войдите в аккаунт (кнопка «Аккаунт» ниже) — перенос идёт в текущий аккаунт.", &f_text, body, theme::TEXT_DIM, TextFlags::LEFT | TextFlags::WRAP);
        } else {
            g.text("Ссылки: music.yandex.ru/users/логин, …/users/логин/playlists — вся библиотека, …/playlists/id — один плейлист. Повторный перенос не создаёт дублей.", &f_text, body, theme::TEXT_DIM, TextFlags::LEFT | TextFlags::WRAP);
        }
    }

    // 5a. СТАТИСТИКА: карточка «Обновления» (как в Riff: логотип, версия, кнопка).
    let uc = lay.update;
    if onscreen(uc) {
        g.fill_round(uc, s(12, dpi) as f32, theme::CARD);
        let logo = s(34, dpi);
        icons::draw_logo(
            g,
            Rect::new(uc.x + pad, uc.y + s(10, dpi), logo, logo),
            theme::LOGO_BG,
            theme::LOGO_SUN,
        );
        let tx = uc.x + pad + logo + s(10, dpi);
        let tw2 = (lay.update_toggle.x - tx - s(12, dpi)).max(s(80, dpi));
        g.text("ym-rs", &f_title, Rect::new(tx, uc.y + s(5, dpi), tw2, s(20, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
        let ver = format!("Версия {}", env!("CARGO_PKG_VERSION"));
        g.text(&ver, &f_text, Rect::new(tx, uc.y + s(24, dpi), tw2, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
        let (status, scol) = match app.update.status.as_deref() {
            Some(st) if !st.is_empty() => {
                let col = if st.starts_with("Не удалось") { theme::ERROR } else { theme::TEXT_DIM };
                (st.to_string(), col)
            }
            _ if app.update.checking => ("Проверяю обновления…".to_string(), theme::TEXT_DIM),
            _ => ("Проверка раз в сутки · GitHub Releases".to_string(), theme::TEXT_DIM),
        };
        g.text(&status, &f_small, Rect::new(tx, uc.y + s(42, dpi), tw2, s(16, dpi)), scol, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        let auto_on = app.settings.update_check_enabled;
        button_clipped(app, g, lay.update_toggle, if auto_on { "Авто: вкл" } else { "Авто: выкл" }, None, Hit::SettingsUpdateToggle, auto_on, dpi, area);
        if app.update.checking {
            let r = lay.update_btn;
            g.fill_round(r, s(8, dpi) as f32, theme::mix(theme::CARD, theme::CARD_HOVER, 0.5));
            g.text("Проверяю…", &f_text, r, theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER);
        } else {
            button_clipped(app, g, lay.update_btn, "Проверить обновления", None, Hit::UpdateCheck, true, dpi, area);
        }
    }

    // 5. СТАТИСТИКА: year review.
    let yc = lay.year;
    if onscreen(yc) {
    g.fill_round(yc, s(12, dpi) as f32, theme::CARD);
    g.text("Итоги года", &f_title, Rect::new(yc.x + pad, yc.y + s(8, dpi), yc.w - s(190, dpi), s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
    g.text("Прослушивания по годам, топ-треки, любимые исполнители и открытка.", &f_text, Rect::new(yc.x + pad, yc.y + s(30, dpi), yc.w - s(190, dpi), s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    let yr = Rect::new(yc.x + yc.w - s(150, dpi) - pad, yc.y + s(18, dpi), s(150, dpi), s(30, dpi));
    button_clipped(app, g, yr, "Открыть итоги", None, Hit::SettingsYearReview, false, dpi, area);
    }

    // About line.
    let about = format!(
        "YandexMusic(Rust) v{} · Rust + Win32/GDI+ · данные: {}",
        env!("CARGO_PKG_VERSION"),
        crate::config_dir().display()
    );
    g.text(&about, &f_small, Rect::new(lay.about.x, lay.about.y, lay.about.w, lay.about.h), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);

    g.reset_clip();
}

fn paint_lyrics(app: &mut App, g: &G, c: Rect, dpi: u32) {
    let cur = app.current_track();
    let (title, sub) = match (&app.lyrics_track, &cur) {
        (Some(t), _) => (t.title.clone(), t.artist.clone()),
        (None, Some(t)) => (t.title.clone(), t.artist.clone()),
        _ => ("Текст песни".to_string(), String::new()),
    };
    paint_header(g, c, dpi, &title, &sub);
    let f = Font::new(sf(13, dpi), false);
    let area = Rect::new(c.x + s(40, dpi), c.y + s(92, dpi), c.w - s(80, dpi), c.h - s(104, dpi));
    if app.lyrics_loading && app.lyrics_text.is_none() && app.lyrics_error.is_none() {
        g.text("Загружаем текст…", &f, area, theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER);
        return;
    }
    if let Some(err) = &app.lyrics_error {
        g.text(&format!("Не удалось получить текст: {err}"), &f, area, theme::ERROR, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::WRAP);
        return;
    }
    match app.lyrics_text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(text) => g.text(text, &f, area, theme::TEXT, TextFlags::LEFT | TextFlags::WRAP),
        None => g.text("Включите трек, чтобы увидеть текст песни", &f, area, theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER),
    }
}

fn paint_year_review(app: &mut App, g: &G, c: Rect, dpi: u32) {
    let year = app.current_year();
    paint_header(g, c, dpi, "Итоги года", &format!("{year}: часы, треки и любимые исполнители"));
    let x = c.x + s(24, dpi);
    let w = c.w - s(48, dpi);
    let y = c.y + s(86, dpi);
    let sum = app.year_summary();
    if !sum.has_data {
        let f = Font::new(sf(13, dpi), false);
        g.text("За этот год пока нет данных о прослушивании. Слушайте музыку — итоги появятся здесь.", &f, Rect::new(x, y + s(40, dpi), w, s(48, dpi)), theme::TEXT_DIM, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::WRAP);
        return;
    }
    let f_num = Font::new(sf(24, dpi), true);
    let f_lab = Font::new(sf(11, dpi), false);
    let f_title = Font::new(sf(14, dpi), true);
    let f_text = Font::new(sf(12, dpi), false);
    let tile_w = (w - s(12, dpi) * 3) / 4;
    let tile_h = s(76, dpi);
    let tiles: [(String, &str); 4] = [
        (fmt_minutes(sum.total_ms), "прослушано"),
        (sum.tracks_played.to_string(), "прослушиваний"),
        (sum.unique_tracks.to_string(), "уникальных треков"),
        (sum.artists.to_string(), "исполнителей"),
    ];
    for (i, (val, lab)) in tiles.iter().enumerate() {
        let r = Rect::new(x + i as i32 * (tile_w + s(12, dpi)), y, tile_w, tile_h);
        g.fill_round(r, s(12, dpi) as f32, theme::CARD);
        g.text(val, &f_num, Rect::new(r.x + s(14, dpi), r.y + s(8, dpi), tile_w - s(28, dpi), s(34, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        g.text(lab, &f_lab, Rect::new(r.x + s(14, dpi), r.y + s(44, dpi), tile_w - s(28, dpi), s(18, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
    let mut yy = y + tile_h + s(12, dpi);
    let col_w = (w - s(16, dpi)) / 2;
    let card_h = s(188, dpi);
    let left = Rect::new(x, yy, col_w, card_h);
    g.fill_round(left, s(12, dpi) as f32, theme::CARD);
    g.text("Любимые исполнители", &f_title, Rect::new(left.x + s(16, dpi), left.y + s(8, dpi), col_w - s(32, dpi), s(24, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
    for (i, (name, st)) in sum.top_artists.iter().take(6).enumerate() {
        let line = format!("{}. {} — {}", i + 1, name, fmt_minutes(st.ms));
        g.text(&line, &f_text, Rect::new(left.x + s(16, dpi), left.y + s(36, dpi) + i as i32 * s(24, dpi), col_w - s(32, dpi), s(20, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
    let right = Rect::new(x + col_w + s(16, dpi), yy, col_w, card_h);
    g.fill_round(right, s(12, dpi) as f32, theme::CARD);
    g.text("Топ треков", &f_title, Rect::new(right.x + s(16, dpi), right.y + s(8, dpi), col_w - s(32, dpi), s(24, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
    for (i, (_, t)) in sum.top_tracks.iter().take(6).enumerate() {
        let name = if t.title.is_empty() { "Без названия".to_string() } else { t.title.clone() };
        let line = format!("{}. {} — {}", i + 1, name, t.artist);
        g.text(&line, &f_text, Rect::new(right.x + s(16, dpi), right.y + s(36, dpi) + i as i32 * s(24, dpi), col_w - s(32, dpi), s(20, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
    yy += card_h + s(12, dpi);
    let mut facts: Vec<String> = Vec::new();
    if let Some((d, ms)) = &sum.best_day {
        facts.push(format!("Лучший день: {d} ({})", fmt_minutes(*ms)));
    }
    if sum.streak_days > 0 {
        facts.push(format!("Серия: {} дн. подряд", sum.streak_days));
    }
    if let Some((h, _)) = sum.fav_hour {
        facts.push(format!("Любимый час: {h:02}:00"));
    }
    if let Some(f) = &sum.first {
        facts.push(format!("Первое прослушивание: {} — {}", f.title, f.artist));
    }
    if let Some(l) = &sum.last {
        facts.push(format!("Последнее прослушивание: {} — {}", l.title, l.artist));
    }
    let facts_h = s(16 + 22 + 3 * 22 + 8, dpi);
    let fr = Rect::new(x, yy, w, facts_h);
    g.fill_round(fr, s(12, dpi) as f32, theme::CARD);
    g.text("Детали", &f_title, Rect::new(fr.x + s(16, dpi), fr.y + s(8, dpi), w - s(32, dpi), s(22, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER);
    for (i, fact) in facts.iter().take(3).enumerate() {
        g.text(fact, &f_text, Rect::new(fr.x + s(16, dpi), fr.y + s(34, dpi) + i as i32 * s(22, dpi), w - s(32, dpi), s(20, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
    let by = fr.bottom() + s(12, dpi);
    let br = Rect::new(x, by, s(190, dpi), s(34, dpi));
    if by + s(34, dpi) <= c.bottom() {
        button(app, g, br, "Сохранить открытку", None, Hit::YearShare, true, dpi);
    }
    if let Some(msg) = &app.postcard_msg {
        g.text(msg, &f_text, Rect::new(br.right() + s(12, dpi), by, (x + w - br.right() - s(12, dpi)).max(0), s(34, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
}

fn icon_button(app: &mut App, g: &G, r: Rect, ic: Icon, hit: Hit, color: u32, dpi: u32) {
    icon_button_scaled(app, g, r, ic, hit, color, dpi, 1.0);
}

/// Как `icon_button`, но с масштабом иконки вокруг её центра (пульс сердца).
fn icon_button_scaled(
    app: &mut App,
    g: &G,
    r: Rect,
    ic: Icon,
    hit: Hit,
    color: u32,
    dpi: u32,
    scale: f32,
) {
    let amt = app.hover_amt(&hit);
    let pressed = app.pressed.as_ref() == Some(&hit);
    if pressed {
        g.fill_round(r, s(7, dpi) as f32, theme::CARD_HOVER);
    } else if amt > 0.0 {
        g.fill_round(r, s(7, dpi) as f32, theme::mix(theme::PANEL, theme::CARD, amt));
    }
    let icol = if pressed { theme::TEXT } else { theme::mix(color, theme::TEXT, amt) };
    let base = r.inset(s(6, dpi));
    let scale = scale.clamp(1.0, 1.3);
    let icon_rect = if (scale - 1.0).abs() < 1e-4 {
        base
    } else {
        let iw = ((base.w as f32 * scale).round() as i32).max(1);
        let ih = ((base.h as f32 * scale).round() as i32).max(1);
        Rect::new(base.x + (base.w - iw) / 2, base.y + (base.h - ih) / 2, iw, ih)
    };
    icons::draw_cached(g, ic, icon_rect, icol);
    app.hits.add(r, hit);
}

struct StackStr {
    buf: [u8; 192],
    len: usize,
}

impl StackStr {
    fn new() -> Self {
        Self { buf: [0; 192], len: 0 }
    }
    fn push_str(&mut self, s: &str) {
        if self.len + s.len() <= self.buf.len() {
            self.buf[self.len..self.len + s.len()].copy_from_slice(s.as_bytes());
            self.len += s.len();
        }
    }
    fn as_str(&self) -> &str {
        // SAFETY: push_str copies valid UTF-8 and only advances by whole strings.
        unsafe { std::str::from_utf8_unchecked(&self.buf[..self.len]) }
    }
}

struct PlayerStaticCache {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    dpi: u32,
    track_id: String,
    cover_uri: String,
    img_ptr: usize,
    cover_ptr: usize,
    surface: usize,
}

thread_local! {
    static PLAYER_STATIC: std::cell::RefCell<Option<PlayerStaticCache>> = const { std::cell::RefCell::new(None) };
}

/// Offscreen static layer of the player bar: background, border, cover and
/// rounded placeholder. Rebuilt only when geometry or cover changes; dynamic
/// parts (waveform, labels, equalizer, icons, seek, volume) are painted on top.
fn player_static(
    app: &mut App,
    p: Rect,
    cover: Rect,
    dpi: u32,
    cur: Option<&api::Track>,
    prad: f32,
) -> usize {
    let track_id = cur.map(|t| t.id.as_str()).unwrap_or("");
    let cover_uri = cur.map(|t| t.cover_uri.as_str()).unwrap_or("");
    let (img_ptr, surf_ptr) = if cover_uri.trim().is_empty() {
        (0usize, 0usize)
    } else if let Some(h) = app.cover(cover_uri, cover.w.max(cover.h)) {
        let h = h as *mut std::ffi::c_void;
        let s = cover_surface(cover_uri, h, cover.w, cover.h, prad);
        (h as usize, s as usize)
    } else {
        (0usize, 0usize)
    };
    PLAYER_STATIC.with(|cell| {
        let mut c = cell.borrow_mut();
        if let Some(st) = c.as_ref() {
            if st.x == p.x
                && st.y == p.y
                && st.w == p.w
                && st.h == p.h
                && st.dpi == dpi
                && st.img_ptr == img_ptr
                && st.cover_ptr == surf_ptr
                && st.track_id == track_id
                && st.cover_uri == cover_uri
                && st.surface != 0
            {
                return st.surface;
            }
        }
        if let Some(old) = c.take() {
            if old.surface != 0 {
                super::draw::free_surface(old.surface as *mut std::ffi::c_void);
            }
        }
        let img = img_ptr as *mut std::ffi::c_void;
        let cov = surf_ptr as *mut std::ffi::c_void;
        let surf = super::draw::render_surface(p.w, p.h, |sg| {
            sg.fill_rect(Rect::new(0, 0, p.w, p.h), theme::PANEL);
            sg.fill_rect(Rect::new(0, 0, p.w, 1), theme::BORDER);
            let lc = Rect::new(cover.x - p.x, cover.y - p.y, cover.w, cover.h);
            sg.fill_round(lc, prad, theme::CARD);
            if !cov.is_null() {
                sg.draw_surface(cov, lc);
            } else if !img.is_null() {
                sg.draw_image_round(img, lc, prad);
            } else {
                icons::draw_cached(sg, Icon::Note, lc.inset(s(14, dpi)), theme::TEXT_DIM);
            }
        });
        let surface = surf as usize;
        c.replace(PlayerStaticCache {
            x: p.x,
            y: p.y,
            w: p.w,
            h: p.h,
            dpi,
            track_id: track_id.to_string(),
            cover_uri: cover_uri.to_string(),
            img_ptr,
            cover_ptr: surf_ptr,
            surface,
        });
        surface
    })
}

fn paint_player(app: &mut App, g: &G, l: &Layout) {
    let dpi = app.dpi;
    let p = l.player;
    // Take the queue out for the duration of the frame: all reads borrow the
    // local value, while `app` stays free for hits, caches and hover state.
    let queue = app.queue.take();
    let cur = queue.as_ref().and_then(|q| q.current());
    let cur_is_radio = queue
        .as_ref()
        .and_then(|q| q.current_item_index().map(|i| q.is_radio_item(i)))
        .unwrap_or(false);
    let prad = s(8, dpi) as f32;
    let static_surf = player_static(app, p, l.player_cover, dpi, cur, prad);
    if static_surf != 0 {
        g.draw_surface(static_surf as *mut std::ffi::c_void, p);
    } else {
        g.fill_rect(p, theme::PANEL);
        g.fill_rect(Rect::new(p.x, p.y, p.w, 1), theme::BORDER);
        g.fill_round(l.player_cover, prad, theme::CARD);
        icons::draw_cached(g, Icon::Note, l.player_cover.inset(s(14, dpi)), theme::TEXT_DIM);
    }
    app.hits.add(l.player_cover, Hit::VinylOpen);

    // Track info from the live queue.
    let info_x = l.player_cover.right() + s(12, dpi);
    let info_w = (l.player_like.x - s(10, dpi) - info_x).max(0);
    let f_title = Font::new(sf(13, dpi), true);
    let f_sub = Font::new(sf(11, dpi), false);
    let title = cur.map(|t| t.title.as_str()).unwrap_or("Ничего не играет");
    let show_status = !app.status_text.is_empty();
    let sub_col = if show_status && app.status_text.starts_with("Ошибка") { theme::ERROR } else { theme::TEXT_DIM };
    let playing_now = app.audio_playing && !app.paused;
    // Translucent audio-reactive line wave as the player bar background:
    // drawn behind the track text and controls, in front of the cover.
    let wave_area = Rect::new(
        info_x,
        p.y + s(5, dpi),
        (p.right() - s(8, dpi) - info_x).max(0),
        (p.h - s(10, dpi)).max(0),
    );
    let vp = &app.settings.viz_bar;
    viz::paint_bar_viz(
        g,
        wave_area,
        dpi,
        &app.viz,
        viz::resolve_style(viz::VizPlace::Bar, &vp.style),
        viz::strength(vp.strength),
        playing_now,
    );
    let eq_w = if playing_now { s(22, dpi) } else { 0 };
    g.text(title, &f_title, Rect::new(info_x, p.y + s(18, dpi), (info_w - eq_w).max(0), s(20, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    if playing_now {
        eq_bars(g, Rect::new(info_x + info_w - s(20, dpi), p.y + s(18, dpi), s(20, dpi), s(20, dpi)), dpi, now_ms(), s(12, dpi), theme::ACCENT);
    }
    let sub_rect = Rect::new(info_x, p.y + s(38, dpi), info_w, s(18, dpi));
    if show_status {
        g.text(app.status_text.as_str(), &f_sub, sub_rect, sub_col, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    } else if let Some(t) = cur {
        let prefix = if cur_is_radio { Some("Моя волна · ") } else { None };
        // Подпись исполнителей: один артист — кликабельный текст, несколько —
        // отдельные плашки, каждая ведёт на своего исполнителя.
        paint_artist_line(
            app,
            g,
            dpi,
            sub_rect,
            p,
            &f_sub,
            t,
            prefix,
            None,
            ArtistHitKind::Player,
            theme::TEXT_DIM,
        );
    } else {
        g.text("YandexMusic(Rust)", &f_sub, sub_rect, theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }

    let liked_now = cur.map(|t| app.liked.contains(&t.id)).unwrap_or(false);
    let like_col = if liked_now { theme::ACCENT } else { theme::LIKE_OFF };
    let like_scale = cur
        .and_then(|t| app.like_pulse.as_ref().filter(|(id, _)| id == &t.id))
        .map(|(_, at)| anim::like_pulse_scale(at.elapsed().as_secs_f32() * 1000.0))
        .unwrap_or(1.0);
    icon_button_scaled(app, g, l.player_like, Icon::Heart(liked_now), Hit::Like, like_col, dpi, like_scale);
    // «Не нравится» — только для волны: убирает трек из волны и включает следующий.
    let wave_now = queue.as_ref().map(|q| q.is_wave()).unwrap_or(false)
        && cur.is_some()
        && !crate::is_spotify_profile();
    if wave_now {
        icon_button(app, g, l.player_dislike, Icon::ThumbDown, Hit::Dislike, theme::TEXT_DIM, dpi);
    }
    let shuffle_on = queue.as_ref().map(|q| q.shuffle).unwrap_or(false);
    let shuf_col = if shuffle_on { theme::ACCENT } else { theme::TEXT_DIM };
    icon_button(app, g, l.player_shuffle, Icon::Shuffle, Hit::Shuffle, shuf_col, dpi);
    icon_button(app, g, l.player_prev, Icon::Prev, Hit::Prev, theme::TEXT, dpi);
    icon_button(app, g, l.player_next, Icon::Next, Hit::Next, theme::TEXT, dpi);
    let rep = queue.as_ref().map(|q| q.repeat).unwrap_or(crate::player::Repeat::Off);
    let (rep_icon, rep_col) = match rep {
        crate::player::Repeat::Off => (Icon::RepeatOff, theme::TEXT_DIM),
        crate::player::Repeat::All => (Icon::RepeatAll, theme::ACCENT),
        crate::player::Repeat::One => (Icon::RepeatOne, theme::ACCENT),
    };
    icon_button(app, g, l.player_repeat, rep_icon, Hit::Repeat, rep_col, dpi);
    let queue_col = if app.queue_open { theme::ACCENT } else { theme::TEXT_DIM };
    icon_button(app, g, l.player_queue, Icon::Queue, Hit::QueueBtn, queue_col, dpi);
    let mini_col = if app.mini_open { theme::ACCENT } else { theme::TEXT_DIM };
    icon_button(app, g, l.player_mini, Icon::Mini, Hit::MiniToggle, mini_col, dpi);
    // Lyrics button is only active when the current track has lyrics available.
    let lyrics_ok = cur.map(|t| t.lyrics_available).unwrap_or(false);
    if lyrics_ok {
        let lyric_col = if app.view == View::Lyrics { theme::ACCENT } else { theme::TEXT_DIM };
        icon_button(app, g, l.player_lyrics, Icon::Lyrics, Hit::LyricsBtn, lyric_col, dpi);
    } else {
        icons::draw_cached(g, Icon::Lyrics, l.player_lyrics.inset(s(6, dpi)), theme::BORDER);
    }

    // Play/pause button: accent circle.
    let pr = l.player_play;
    let ph = app.hover_amt(&Hit::PlayPause);
    let pp = app.pressed.as_ref() == Some(&Hit::PlayPause);
    let bg = if pp { theme::ACCENT_PRESSED } else { theme::mix(theme::ACCENT, theme::ACCENT_HOVER, ph) };
    g.fill_round(pr, (pr.w / 2) as f32, bg);
    let playing_icon = if app.want_playing && !app.paused { Icon::Pause } else { Icon::Play };
    icons::draw_cached(g, playing_icon, pr.inset(s(12, dpi)), theme::ON_ACCENT);
    app.hits.add(pr, Hit::PlayPause);

    let th = s(4, dpi).max(2);

    // Seek bar.
    let sk = l.player_seek;
    let tr = Rect::new(sk.x, sk.y + (sk.h - th) / 2, sk.w, th);
    g.fill_round(tr, th as f32 / 2.0, theme::CARD);
    let disp_pos = app.display_position_ms();
    let frac = if app.length_ms > 0 { (disp_pos as f64 / app.length_ms as f64).clamp(0.0, 1.0) } else { 0.0 };
    let fw = (tr.w as f64 * frac) as i32;
    if fw > 0 {
        g.fill_round(Rect::new(tr.x, tr.y, fw.max(th), th), th as f32 / 2.0, theme::ACCENT);
        let kr = s(5, dpi);
        g.fill_round(Rect::new(tr.x + fw - kr, tr.y + th / 2 - kr, kr * 2, kr * 2), kr as f32, theme::ACCENT);
    }
    let mut pos_buf = [0u8; 16];
    let mut len_buf = [0u8; 16];
    let pos_txt = crate::fmt_time_buf(disp_pos, &mut pos_buf);
    let len_txt = crate::fmt_time_buf(app.length_ms, &mut len_buf);
    g.text(pos_txt, &f_sub, Rect::new(p.x + s(14, dpi), sk.y, s(38, dpi), sk.h), theme::TEXT_DIM, TextFlags::RIGHT | TextFlags::VCENTER);
    g.text(len_txt, &f_sub, Rect::new(sk.right() + s(4, dpi), sk.y, s(44, dpi), sk.h), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER);
    app.hits.add(sk, Hit::SeekBar);

    // Volume.
    let vh = l.player_vol;
    let visz = s(24, dpi);
    icons::draw_cached(g, Icon::Volume, Rect::new(vh.x - s(30, dpi), vh.y + (vh.h - visz) / 2, visz, visz), theme::TEXT_DIM);
    let bar = Rect::new(vh.x, vh.y + (vh.h - th) / 2, vh.w, th);
    g.fill_round(bar, th as f32 / 2.0, theme::CARD);
    let vw = (vh.w as f64 * (app.volume.min(100) as f64 / 100.0)) as i32;
    if vw > 0 {
        g.fill_round(Rect::new(bar.x, bar.y, vw.max(th), th), th as f32 / 2.0, theme::TEXT);
    }
    app.hits.add(vh, Hit::VolumeBar);
    app.queue = queue;
}

/// (условие, прогресс/подсказка) для карточки тонарма-награды.
fn tonearm_card_texts(id: &str, p: &rewards::RewardProgress) -> (String, String) {
    let hours = |ms: u64| format!("{:.1}", ms as f64 / 3_600_000.0).replace('.', ",");
    match id {
        "crystal" => ("200 часов прослушивания".into(), format!("{} / 200 ч", hours(p.total_hours_ms))),
        "gold" => ("150 часов прослушивания".into(), format!("{} / 150 ч", hours(p.total_hours_ms))),
        "woodbrass" => ("100 часов прослушивания".into(), format!("{} / 100 ч", hours(p.total_hours_ms))),
        "moon" => ("Ночью, 23:00–03:00 · 3 ч".into(), format!("{} / 3 ч", hours(p.night_ms))),
        "space" => ("Ночью, 23:00–03:00 · 10 ч".into(), format!("{} / 10 ч", hours(p.night_ms))),
        "carbon" => ("Трек в стиле рок или фонк".into(), if p.rock_heard || p.phonk_heard { "Открыт".into() } else { "Ждём такой трек".into() }),
        "sakura" => ("20 марта — 10 апреля (Токио)".into(), if p.sakura_ever { "Открыт".into() } else if p.sakura_active { "Цветение идёт — включите трек".into() } else { "Ждём весну".into() }),
        "neon" => ("Все стили визуализатора".into(), format!("{} / {}", p.viz_tried.min(p.viz_total), p.viz_total)),
        "steampunk" => ("15 запусков ИИ-волны".into(), format!("{} / {}", p.vibe_runs, rewards::VIBE_RUNS_STEAMPUNK)),
        "newyear" => ("1 декабря — 14 января".into(), if p.newyear_active { "Доступен сейчас".into() } else { "Ждём декабрь".into() }),
        _ => (String::new(), String::new()),
    }
}

/// Модальный каталог тонармов поверх оверлея вертушки: сетка 5×3, закрытые
/// затемнены и с замком, при наведении на закрытую — подсказка с условием.
fn paint_tonearm_catalog(app: &mut App, g: &G) {
    let dpi = app.dpi;
    let w = app.width;
    let h = app.height;
    if !g.is_valid() || w <= 0 || h <= 0 {
        return;
    }
    let t = app.tonearm_catalog_t.clamp(0.0, 1.0);
    let te = ease_out_cubic(t);
    g.fill_rect(Rect::new(0, 0, w, h), alpha_scale(0xFF000000, 0.62 * te));
    app.hits.add(Rect::new(0, 0, w, h), Hit::CatalogBackdrop);

    let rp = app.rewards_progress();
    let n = draw::TONEARM_SKINS.len();
    let cols = 5usize;
    let rows = (n + cols - 1) / cols;
    let pad = s(14, dpi);
    let gap = s(8, dpi);
    let head_h = s(54, dpi);
    let pw = (w - s(48, dpi)).min(s(920, dpi));
    let ph = (h - s(24, dpi)).min(s(600, dpi));
    let px = (w - pw) / 2;
    let py = (h - ph) / 2 + ((1.0 - te) * s(18, dpi) as f32).round() as i32;
    let panel = Rect::new(px, py, pw, ph);
    g.fill_round(panel, s(16, dpi) as f32, theme::PANEL);
    let line = (s(1, dpi) as f32).max(1.0);
    g.stroke_round(panel, s(16, dpi) as f32, theme::BORDER, line);
    app.hits.add(panel, Hit::CatalogPanel);

    let f_title = Font::new(sf(15, dpi), true);
    let f_text = Font::new(sf(11, dpi), false);
    let f_small = Font::new(sf(10, dpi), false);
    let f_tip = Font::new(sf(11, dpi), true);
    let f_tip2 = Font::new(sf(10, dpi), false);

    let unlocked_cnt = (0..n)
        .filter(|&i| rewards::is_skin_unlocked(draw::TONEARM_SKINS[i].id, &app.rewards, &rp))
        .count();
    g.text("Скины тонармов", &f_title, Rect::new(panel.x + pad + s(4, dpi), panel.y + s(12, dpi), pw - pad * 2 - s(96, dpi), s(26, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    g.text(&format!("Открыто {} из {}", unlocked_cnt, n), &f_text, Rect::new(panel.x + pad, panel.y + s(14, dpi), pw - pad * 2 - s(48, dpi), s(22, dpi)), theme::TEXT_DIM, TextFlags::RIGHT | TextFlags::VCENTER);
    let close_r = Rect::new(panel.right() - pad - s(30, dpi), panel.y + s(10, dpi), s(30, dpi), s(30, dpi));
    let chov = app.hover_amt(&Hit::CatalogClose);
    if chov > 0.01 {
        g.fill_round(close_r, s(15, dpi) as f32, theme::mix(theme::PANEL, theme::CARD_HOVER, chov));
    }
    icons::draw_cached(g, Icon::Close, Rect::new(close_r.x + s(8, dpi), close_r.y + s(8, dpi), s(14, dpi), s(14, dpi)), theme::TEXT);
    app.hits.add(close_r, Hit::CatalogClose);

    let cell_w = (pw - pad * 2 - gap * (cols as i32 - 1)) / cols as i32;
    let cell_h = ((ph - head_h - pad - gap * (rows as i32 - 1)) / rows as i32).max(1);
    let equipped = app.display_tonearm_index();
    let mut hovered_locked: Option<usize> = None;
    let mut cells: Vec<Rect> = Vec::with_capacity(n);
    for i in 0..n {
        let col = (i % cols) as i32;
        let row = (i / cols) as i32;
        let cell = Rect::new(
            panel.x + pad + col * (cell_w + gap),
            panel.y + head_h + row * (cell_h + gap),
            cell_w,
            cell_h,
        );
        cells.push(cell);
        let skin = &draw::TONEARM_SKINS[i];
        let hit = Hit::CatalogCard(i as u8);
        let unlocked = rewards::is_skin_unlocked(skin.id, &app.rewards, &rp);
        let hov = app.hover_amt(&hit);
        g.fill_round(cell, s(10, dpi) as f32, theme::mix(theme::CARD, theme::CARD_HOVER, hov));
        if equipped == i && unlocked {
            g.stroke_round(cell, s(10, dpi) as f32, theme::ACCENT, s(2, dpi).max(1) as f32);
        }
        let sh = (cell_h - s(86, dpi)).clamp(s(40, dpi), s(86, dpi));
        let sw = ((sh as f32) * (skin.w / skin.h)).round() as i32;
        let spr = Rect::new(cell.x + (cell.w - sw) / 2, cell.y + s(6, dpi), sw, sh);
        if let Some(bmp) = draw::tonearm_bitmap(i) {
            g.draw_image_round(bmp as *mut std::ffi::c_void, spr, 0.0);
        }
        g.text(skin.title, &f_text, Rect::new(cell.x + s(3, dpi), cell.bottom() - s(58, dpi), cell.w - s(6, dpi), s(16, dpi)), theme::TEXT, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        let status = if !unlocked {
            "Закрыт".to_string()
        } else if equipped == i {
            "На проигрывателе".to_string()
        } else {
            "Открыт".to_string()
        };
        let scol = if unlocked && equipped == i { theme::ACCENT } else { theme::TEXT_DIM };
        g.text(&status, &f_small, Rect::new(cell.x + s(3, dpi), cell.bottom() - s(40, dpi), cell.w - s(6, dpi), s(14, dpi)), scol, TextFlags::CENTER | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        if !unlocked {
            // Затемняем карточку целиком и рисуем замок поверх спрайта.
            g.fill_round(cell, s(10, dpi) as f32, 0x99000000);
            draw_lock(g, (cell.x + cell.w / 2, spr.y + spr.h as i32 / 2), dpi, 0xE6FFFFFF);
            if hov > 0.05 {
                hovered_locked = Some(i);
            }
        }
        app.hits.add(cell, hit);
    }

    // Подсказка для закрытого тонарма под курсором: условие и прогресс.
    if let Some(i) = hovered_locked {
        let skin = &draw::TONEARM_SKINS[i];
        let (cond, prog) = tonearm_tooltip_texts(skin.id, &rp);
        let tw = s(300, dpi).min(pw - pad * 2);
        let th = s(66, dpi);
        let cell = cells[i];
        let tx = cell.x.clamp(panel.x + pad, (panel.right() - pad - tw).max(panel.x + pad));
        let mut ty = cell.bottom() + s(6, dpi);
        if ty + th > panel.bottom() - pad {
            ty = cell.y - s(6, dpi) - th;
        }
        ty = ty.clamp(panel.y + head_h, (panel.bottom() - pad - th).max(panel.y + head_h));
        let tip = Rect::new(tx, ty, tw, th);
        g.fill_round(tip, s(10, dpi) as f32, theme::CARD_HOVER);
        g.stroke_round(tip, s(10, dpi) as f32, theme::ACCENT, line);
        let tpad = s(10, dpi);
        g.text(&format!("{} — условие открытия", skin.title), &f_tip, Rect::new(tip.x + tpad, tip.y + s(8, dpi), tw - tpad * 2, s(16, dpi)), theme::TEXT, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        g.text(&cond, &f_tip2, Rect::new(tip.x + tpad, tip.y + s(26, dpi), tw - tpad * 2, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
        g.text(&prog, &f_tip2, Rect::new(tip.x + tpad, tip.y + s(42, dpi), tw - tpad * 2, s(16, dpi)), theme::TEXT_DIM, TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS);
    }
}

/// Замок из примитивов GDI+: дужка + корпус + замочная скважина.
fn draw_lock(g: &G, center: (i32, i32), dpi: u32, argb: u32) {
    let (cx, cy) = center;
    let bw = s(18, dpi);
    let bh = s(14, dpi);
    let sw = s(12, dpi);
    let shackle = Rect::new(cx - sw / 2, cy - bh / 2 - s(9, dpi), sw, bh);
    g.stroke_round(shackle, sw as f32 / 2.0, argb, s(2, dpi).max(1) as f32);
    g.fill_round(Rect::new(cx - bw / 2, cy - bh / 2, bw, bh), s(3, dpi) as f32, argb);
    let kh = s(3, dpi).max(2);
    g.fill_ellipse(Rect::new(cx - kh / 2, cy - s(1, dpi), kh, kh), 0x99000000);
}

/// (условие, «Сейчас: …») для подсказки закрытого тонарма.
fn tonearm_tooltip_texts(id: &str, p: &rewards::RewardProgress) -> (String, String) {
    let h = |ms: u64| format!("{:.1}", ms as f64 / 3_600_000.0).replace('.', ",");
    match id {
        "crystal" => ("Слушайте музыку: 200 часов".into(), format!("Сейчас: {} ч из 200 ч", h(p.total_hours_ms))),
        "gold" => ("Слушайте музыку: 150 часов".into(), format!("Сейчас: {} ч из 150 ч", h(p.total_hours_ms))),
        "woodbrass" => ("Слушайте музыку: 100 часов".into(), format!("Сейчас: {} ч из 100 ч", h(p.total_hours_ms))),
        "moon" => ("Слушайте ночью с 23:00 до 03:00 — 3 часа".into(), format!("Сейчас: {} ч из 3 ч", h(p.night_ms))),
        "space" => ("Слушайте ночью с 23:00 до 03:00 — 10 часов".into(), format!("Сейчас: {} ч из 10 ч", h(p.night_ms))),
        "carbon" => ("Прослушайте трек в стиле рок или фонк".into(), if p.rock_heard || p.phonk_heard { "Сейчас: уже слышали".into() } else { "Сейчас: пока не встречался".into() }),
        "sakura" => ("Слушайте музыку 20 марта — 10 апреля (Токио)".into(), if p.sakura_active { "Сейчас: цветение идёт — включите любой трек".into() } else { "Сейчас: вне окна цветения".into() }),
        "neon" => ("Попробуйте все стили визуализатора".into(), format!("Сейчас: {} из {}", p.viz_tried.min(p.viz_total), p.viz_total)),
        "steampunk" => ("Запустите ИИ-волну 15 раз".into(), format!("Сейчас: {} из {}", p.vibe_runs, rewards::VIBE_RUNS_STEAMPUNK)),
        "newyear" => ("Открывается всем с 1 декабря по 14 января".into(), if p.newyear_active { "Сейчас: доступен".into() } else { "Сейчас: вне новогоднего окна".into() }),
        _ => (String::new(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn max_line_em(line: &str) -> f32 {
        line.chars().map(char_em).sum()
    }

    #[test]
    fn fit_two_lines_keeps_short_titles() {
        assert_eq!(fit_two_lines("Discovery", 120, 12.0), "Discovery");
        assert!(!fit_two_lines("TRON: Legacy - The Complete Edition", 120, 12.0).contains('…'));
    }

    #[test]
    fn fit_two_lines_truncates_overflow_with_ellipsis() {
        let title = "Get Lucky (Daft Punk & Pharrell Williams & Nile Rodgers)";
        let out = fit_two_lines(title, 120, 12.0);
        let lines: Vec<&str> = out.split('\n').collect();
        assert_eq!(lines.len(), 2, "{out:?}");
        assert!(lines[1].ends_with('…'), "{out:?}");
        let max = 120.0 / 12.0;
        assert!(max_line_em(lines[0]) <= max, "{out:?}");
        assert!(max_line_em(lines[1]) <= max, "{out:?}");
    }

    #[test]
    fn fit_two_lines_hard_breaks_single_long_word() {
        let out = fit_two_lines("Supercalifragilisticexpialidocious", 60, 12.0);
        let lines: Vec<&str> = out.split('\n').collect();
        assert_eq!(lines.len(), 2, "{out:?}");
        assert!(lines[1].ends_with('…'), "{out:?}");
        let max = 60.0 / 12.0;
        assert!(max_line_em(lines[0]) <= max, "{out:?}");
        assert!(max_line_em(lines[1]) <= max, "{out:?}");
    }

    #[test]
    fn radio_tail_start_detects_only_clean_tail() {
        assert_eq!(radio_tail_start(&[]), None);
        assert_eq!(radio_tail_start(&[false, false]), None);
        assert_eq!(radio_tail_start(&[false, true]), Some(1));
        assert_eq!(radio_tail_start(&[false, true, true]), Some(1));
        assert_eq!(radio_tail_start(&[true, true]), Some(0));
        assert_eq!(radio_tail_start(&[true, false, true]), None);
        assert_eq!(radio_tail_start(&[false, true, false]), None);
    }

    #[test]
    fn vibe_presets_page_by_rows() {
        // 9 presets in 3 columns → 3 rows: 0..2, 3..5, 6..8.
        assert!(preset_on_page(0, 0, 3));
        assert!(preset_on_page(2, 0, 3));
        assert!(!preset_on_page(3, 0, 3));
        assert!(preset_on_page(5, 1, 3));
        assert!(!preset_on_page(5, 0, 3));
        assert!(preset_on_page(8, 2, 3));
        assert!(!preset_on_page(0, 0, 0));
        assert_eq!(preset_palette(0, 0), widgets::VIBE_PALETTES[0]);
        assert_eq!(preset_palette(1, 0), widgets::VIBE_PALETTES[2]);
        assert_eq!(preset_palette(3, 8), widgets::VIBE_PALETTES[(6 + 8) % widgets::VIBE_PALETTES.len()]);
    }

    #[test]
    fn stylus_arc_runs_from_outer_groove_to_label_edge() {
        let r = 250.0f32;
        let (cx, cy) = (800.0, 450.0);
        let (q0, q1, start) = vinyl_stylus_arc(cx, cy, r, 0.0);
        let (_, _, mid) = vinyl_stylus_arc(cx, cy, r, 0.5);
        let (_, _, end) = vinyl_stylus_arc(cx, cy, r, 1.0);
        assert!((start.0 - q0.0).abs() < 1e-3 && (start.1 - q0.1).abs() < 1e-3);
        assert!((end.0 - q1.0).abs() < 1e-3 && (end.1 - q1.1).abs() < 1e-3);
        // The arc moves toward the label: x decreases, y decreases slightly
        // (the needle rises toward the upper-left label edge).
        assert!(q1.0 < q0.0 && q1.1 < q0.1);
        assert!(end.0 < mid.0 && mid.0 < start.0, "x must decrease");
        assert!(start.1 > mid.1 && mid.1 > end.1, "y must decrease");
        // Start sits on the outer half of the record, end just outside the cover.
        let r0 = ((start.0 - cx).powi(2) + (start.1 - cy).powi(2)).sqrt() / r;
        let r1 = ((end.0 - cx).powi(2) + (end.1 - cy).powi(2)).sqrt() / r;
        assert!(r0 > 0.90 && r0 < 0.96, "start radius {r0}");
        assert!(r1 > 0.62 && r1 < 0.68, "end radius {r1}");
        // Constant arm radius around the pivot; angle grows monotonically.
        let pivot = vinyl_arm_pivot(cx, cy, r);
        let mut prev = f32::NEG_INFINITY;
        let mut first = 0.0f32;
        let mut last = 0.0f32;
        for i in 0..=20 {
            let (_, _, q) = vinyl_stylus_arc(cx, cy, r, i as f32 / 20.0);
            let len = ((q.0 - pivot.0).powi(2) + (q.1 - pivot.1).powi(2)).sqrt();
            assert!((len - VINYL_ARM_R * r).abs() <= 0.005 * r, "arm length {len} at {i}");
            let ang = (q.1 - pivot.1).atan2(q.0 - pivot.0).to_degrees();
            assert!(ang > prev, "angle must grow at {i}: {ang} <= {prev}");
            if i == 0 {
                first = ang;
            }
            if i == 20 {
                last = ang;
            }
            prev = ang;
        }
        assert!((first - VINYL_ARM_START_DEG).abs() < 0.01, "start angle {first}");
        assert!((last - VINYL_ARM_END_DEG).abs() < 0.01, "end angle {last}");
    }

    #[test]
    fn stylus_arc_arm_length_is_constant() {
        for dpi in [96u32, 120, 144] {
            let w = 1475 * dpi as i32 / 120;
            let h = 950 * dpi as i32 / 120;
            let r = vinyl_target_radius(w, h, dpi);
            let pivot = vinyl_arm_pivot(w as f32 * 0.58, h as f32 * 0.50, r);
            for p in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                let q = vinyl_arc_point(pivot, r, p);
                let len = ((q.0 - pivot.0).powi(2) + (q.1 - pivot.1).powi(2)).sqrt();
                assert!((len - 0.80 * r).abs() < 0.01, "dpi {dpi} p {p}: arm length {len} vs {}", 0.80 * r);
            }
            let q0 = vinyl_arc_point(pivot, r, 0.0);
            let q1 = vinyl_arc_point(pivot, r, 1.0);
            let a0 = (q0.1 - pivot.1).atan2(q0.0 - pivot.0);
            let a1 = (q1.1 - pivot.1).atan2(q1.0 - pivot.0);
            let sweep = (a1 - a0).to_degrees();
            assert!((sweep - 27.1669).abs() < 0.01, "dpi {dpi}: sweep {sweep}");
        }
    }

    #[test]
    fn tonearm_sprite_tip_lands_on_seek_line() {
        let (cx, cy, r) = (800.0f32, 450.0, 180.0f32);
        let pivot = (cx + r * VINYL_PIVOT.0, cy + r * VINYL_PIVOT.1);
        let skins = &super::super::draw::TONEARM_SKINS;
        for skin in skins.iter() {
            let a0 = skin.alpha0_deg.to_radians();
            let tip_local = (
                skin.pivot.0 + skin.arm_len * a0.cos(),
                skin.pivot.1 + skin.arm_len * a0.sin(),
            );
            let local = (tip_local.0 - skin.pivot.0, tip_local.1 - skin.pivot.1);
            assert!((local.0.hypot(local.1) - skin.arm_len).abs() < 0.02, "{} arm_len", skin.id);
            for i in 0..=10 {
                let (_, _, q) = vinyl_stylus_arc(cx, cy, r, i as f32 / 10.0);
                let arm_len = VINYL_ARM_R * r;
                let k = arm_len / skin.arm_len;
                let ang = (q.1 - pivot.1).atan2(q.0 - pivot.0);
                let deg = ang.to_degrees() - skin.alpha0_deg;
                let (c, sn) = (deg.to_radians().cos(), deg.to_radians().sin());
                let (x, y) = (local.0 * k, local.1 * k);
                let tip = (pivot.0 + x * c - y * sn, pivot.1 + x * sn + y * c);
                assert!(
                    (tip.0 - q.0).abs() < 0.01 && (tip.1 - q.1).abs() < 0.01,
                    "{} step {i}: {tip:?} vs {q:?}",
                    skin.id
                );
            }
            // Parked arm (66°) points right-down, outside the disc.
            let arm_len = VINYL_ARM_R * r;
            let k = arm_len / skin.arm_len;
            let deg = VINYL_PARKED_DEG - skin.alpha0_deg;
            let (c, sn) = (deg.to_radians().cos(), deg.to_radians().sin());
            let (x, y) = (local.0 * k, local.1 * k);
            let tip = (pivot.0 + x * c - y * sn, pivot.1 + x * sn + y * c);
            assert!(tip.0 > pivot.0 && tip.1 > pivot.1, "{} parked arm should point right-down", skin.id);
            assert!((tip.0 - cx).hypot(tip.1 - cy) > r, "{} parked stylus must clear the disc", skin.id);
        }
        assert!((skins[0].alpha0_deg - 91.575).abs() < 1e-6);
        assert!((skins[1].alpha0_deg - 91.575).abs() < 1e-6);
        assert!((skins[2].alpha0_deg - 90.0).abs() < 1e-6);
        let photo = &skins[2];
        let tip_x = photo.pivot.0 + photo.arm_len * photo.alpha0_deg.to_radians().cos();
        let tip_y = photo.pivot.1 + photo.arm_len * photo.alpha0_deg.to_radians().sin();
        assert!((tip_x - 201.0).abs() < 0.05 && (tip_y - 998.67).abs() < 0.05, "photo tip {tip_x} {tip_y}");
    }

    #[test]
    fn vinyl_drag_progress_follows_cursor_angle_around_pivot() {
        let (w, h, dpi) = (1475, 950, 96u32);
        let r = vinyl_target_radius(w, h, dpi);
        let pivot = vinyl_arm_pivot(w as f32 * 0.58, h as f32 * 0.50, r);
        let a = vinyl_arc_point(pivot, r, 0.3);
        let start_ang = vinyl_arm_pointer_angle(w, h, dpi, a.0.round() as i32, a.1.round() as i32);
        let b = vinyl_arc_point(pivot, r, 0.7);
        let p = vinyl_drag_progress(
            w, h, dpi, start_ang, 0.3, b.0.round() as i32, b.1.round() as i32,
        );
        assert!((p - 0.7).abs() < 0.02, "drag progress {p}");
        // Points outside the arc clamp to the ends of the sweep.
        let far = 200.0f32;
        let hi = pivot.0 + far * 170.0f32.to_radians().cos();
        let hi_y = pivot.1 + far * 170.0f32.to_radians().sin();
        let p_hi = vinyl_drag_progress(w, h, dpi, start_ang, 0.3, hi.round() as i32, hi_y.round() as i32);
        assert_eq!(p_hi, 1.0);
        let lo = pivot.0 + far * 10.0f32.to_radians().cos();
        let lo_y = pivot.1 + far * 10.0f32.to_radians().sin();
        let p_lo = vinyl_drag_progress(w, h, dpi, start_ang, 0.3, lo.round() as i32, lo_y.round() as i32);
        assert_eq!(p_lo, 0.0);
    }

    fn disc_lum(c: (f32, f32, f32)) -> f32 {
        0.2126 * c.0 + 0.7152 * c.1 + 0.0722 * c.2
    }

    #[test]
    fn vinyl_disc_color_sheen_grooves_and_gap() {
        let r = 200.0f32;
        let on_ray = |rr: f32, deg: f32| -> f32 {
            let d = rr * r;
            let a = deg.to_radians();
            disc_lum(vinyl_disc_color(d * a.cos(), d * a.sin(), r))
        };
        let sheen = on_ray(0.78, -135.0);
        let plain = on_ray(0.78, 0.0);
        assert!(sheen > plain + 20.0, "sheen {sheen} vs plain {plain}");
        let mut gmin = f32::INFINITY;
        let mut gmax = f32::NEG_INFINITY;
        let mut d = 0.73 * r;
        while d <= 0.775 * r {
            let l = on_ray(d / r, -135.0);
            gmin = gmin.min(l);
            gmax = gmax.max(l);
            d += 1.0;
        }
        assert!(gmax - gmin > 20.0, "groove contrast {gmax} - {gmin}");
        let mut gap_min = f32::INFINITY;
        let mut gap_max = f32::NEG_INFINITY;
        let mut d = 0.714 * r;
        while d <= 0.720 * r {
            let l = on_ray(d / r, 0.0);
            gap_min = gap_min.min(l);
            gap_max = gap_max.max(l);
            d += 1.0;
        }
        assert!(gap_max - gap_min < 4.0, "gap contrast {gap_max} - {gap_min}");
        let rim_lit = on_ray(0.995, -135.0);
        let rim_dark = on_ray(0.995, 45.0);
        assert!(rim_lit > rim_dark + 15.0, "rim bevel {rim_lit} vs {rim_dark}");
    }

    #[test]
    fn vinyl_disc_pixels_relief_has_no_shadow_and_transparent_corners() {
        let (r, dpi) = (200.0f32, 96u32);
        let relief = vinyl_disc_pixels(r, dpi);
        let (pixels, half) = (relief.0.as_slice(), relief.1);
        assert_eq!(half, 201);
        let dim = half * 2;
        assert_eq!(dim, 402);
        assert_eq!(pixels[0], 0);
        let center = pixels[(half * dim + half) as usize];
        assert_eq!(center >> 24, 255);
        assert_ne!(center & 0x00FF_FFFF, 0);
        let far_x = half + 200;
        assert_eq!(pixels[(half * dim + far_x) as usize], 0);
        assert_eq!(pixels[(dim * dim - 1) as usize], 0);
        let diag = (r * std::f32::consts::FRAC_1_SQRT_2) as i32;
        let ix = half + diag + 6;
        let iy = half + diag + 6;
        assert_eq!(pixels[(iy * dim + ix) as usize], 0);
        let inside = pixels[(half * dim + half + 199) as usize];
        assert_eq!(inside >> 24, 255);
    }

    #[test]
    fn vinyl_shadow_pixels_is_offset_soft_black_only() {
        let (r, dpi) = (200.0f32, 96u32);
        let (pixels, half) = vinyl_shadow_pixels(r, dpi);
        assert_eq!(half, 226);
        let dim = half * 2;
        assert_eq!(dim, 452);
        let center = pixels[(half * dim + half) as usize];
        assert_eq!(center >> 24, 133);
        assert_eq!(center & 0x00FF_FFFF, 0);
        let on_axis = pixels[(half * dim + half + 150) as usize];
        assert_eq!(on_axis >> 24, 133);
        let d200 = pixels[(half * dim + half + 200) as usize];
        let a = d200 >> 24;
        assert!((20..120).contains(&a), "shadow alpha at 200 px: {a}");
        let d220 = pixels[(half * dim + half + 220) as usize];
        assert_eq!(d220, 0);
        assert_eq!(pixels[0], 0);
    }

    #[test]
    fn rotate_relief_quarter_turn_moves_feature_clockwise_and_identity_at_zero() {
        let d = 64i32;
        let c = 32i32;
        let mut src = vec![0u32; (d * d) as usize];
        for y in c..=c + 1 {
            for x in c + 12..=c + 13 {
                src[(y * d + x) as usize] = 0xFFFF_FFFF;
            }
        }
        let mut dst = Vec::new();
        rotate_label(&src, d, d, &mut dst, d, d, 0.0);
        assert_eq!(dst, src);
        rotate_label(&src, d, d, &mut dst, d, d, 90.0);
        let mut sx = 0.0f64;
        let mut sy = 0.0f64;
        let mut sw = 0.0f64;
        for y in 0..d {
            for x in 0..d {
                let a = (dst[(y * d + x) as usize] >> 24) as f64;
                if a > 0.0 {
                    sx += x as f64 * a;
                    sy += y as f64 * a;
                    sw += a;
                }
            }
        }
        let p = (sx / sw, sy / sw);
        // The block right of the centre lands below it (clockwise); the half
        // pixel offset is the bilinear sampling convention of rotate_label.
        assert!((p.0 - (c as f64 - 1.5)).abs() <= 1.0, "rotated x {}", p.0);
        assert!((p.1 - (c as f64 + 12.5)).abs() <= 1.0, "rotated y {}", p.1);
    }

    #[test]
    fn arrow_colors_idle_hover_and_fade() {
        // Idle @vis=1: fill #1B1C22 @ 0.88, ring #FFFFFF @ 0.22, chevron #F2F2F4.
        let (bg, ring, chev) = arrow_colors(0.0, 1.0);
        assert_eq!(bg, alpha_scale(0xFF1B1C22, 0.88));
        assert_eq!(ring, alpha_scale(0x66FFFFFF, 0.55));
        assert_eq!(chev, 0xFFF2F2F4);
        // Hover @vis=1: fill CARD_HOVER @ 0.96, ring & chevron ACCENT @ 0.95.
        let (bg, ring, chev) = arrow_colors(1.0, 1.0);
        assert_eq!(bg, alpha_scale(theme::CARD_HOVER, 0.96));
        assert_eq!(ring, alpha_scale(theme::ACCENT, 0.95));
        assert_eq!(chev, alpha_scale(theme::ACCENT, 0.95));
        // Fade scales the alpha linearly.
        let (bg_half, ring_half, chev_half) = arrow_colors(0.0, 0.5);
        assert_eq!(bg_half, alpha_scale(0xFF1B1C22, 0.44));
        assert_eq!(ring_half, alpha_scale(0x66FFFFFF, 0.275));
        assert_eq!(chev_half, alpha_scale(0xFFF2F2F4, 0.5));
        // Mid-hover sits between idle and hover on the red channel of ACCENT.
        let (_, ring_mid, _) = arrow_colors(0.5, 1.0);
        let a = ((ring_mid >> 24) & 0xFF) as i32;
        let r = ((ring_mid >> 16) & 0xFF) as i32;
        let ring_idle = alpha_scale(0x66FFFFFF, 0.55);
        let ring_hov = alpha_scale(theme::ACCENT, 0.95);
        let (ai, ri) = (((ring_idle >> 24) & 0xFF) as i32, ((ring_idle >> 16) & 0xFF) as i32);
        let (ah, rh) = (((ring_hov >> 24) & 0xFF) as i32, ((ring_hov >> 16) & 0xFF) as i32);
        assert!((a - (ai + ah) / 2).abs() <= 1);
        assert!((r - (ri + rh) / 2).abs() <= 1);
    }

    #[test]
    fn tonearm_skin_index_and_cycle() {
        use super::super::draw;
        assert_eq!(draw::tonearm_skin_index("chrome"), 0);
        assert_eq!(draw::tonearm_skin_index("classic"), 1);
        assert_eq!(draw::tonearm_skin_index("photo"), 2);
        assert_eq!(draw::tonearm_skin_index(""), 0);
        assert_eq!(draw::tonearm_skin_index("bogus"), 0);
        let n = draw::TONEARM_SKINS.len() as i32;
        assert!(n >= 13);
        assert_eq!(draw::TONEARM_SKINS[0].id, "chrome");
        assert_eq!(draw::TONEARM_SKINS[1].id, "classic");
        assert_eq!(draw::TONEARM_SKINS[2].id, "photo");
        let mut cur = 0i32;
        let mut seq = Vec::new();
        for k in 0..n {
            cur = (cur + 1).rem_euclid(n);
            assert_eq!(draw::TONEARM_SKINS[cur as usize].id, draw::TONEARM_SKINS[(k as usize + 1) % n as usize].id);
            seq.push(draw::TONEARM_SKINS[cur as usize].id);
        }
        assert_eq!(seq[0], "classic");
        assert_eq!(seq[1], "photo");
        let mut cur = 0i32;
        for k in 0..n {
            cur = (cur - 1).rem_euclid(n);
            let expect = (n - 1 - k).rem_euclid(n) as usize;
            assert_eq!(draw::TONEARM_SKINS[cur as usize].id, draw::TONEARM_SKINS[expect].id);
        }
    }

    #[test]
    fn every_vibe_tab_pages_through_several_rows() {
        for (t, presets) in widgets::VIBE_PRESETS.iter().enumerate() {
            assert!(!presets.is_empty(), "tab {t} has no presets");
            let rows = (presets.len() + widgets::VIBE_CARD_COLS - 1) / widgets::VIBE_CARD_COLS;
            assert!(rows >= 2, "tab {t} needs at least two rows to page");
            for p in presets.iter() {
                assert!(!p.title.is_empty() && !p.prompt.is_empty(), "empty preset in tab {t}");
            }
        }
    }

    #[test]
    fn rotate_layer_bilinear_keeps_center_and_alpha() {
        let mut src = vec![0u32; 16];
        src[2 * 4 + 2] = 0xFFFF_FFFF;
        let mut dst = vec![0u32; 64];
        rotate_layer_bilinear(&src, 4, 4, 4.0, 4.0, 90.0, &mut dst, 8, 8);
        // Pixel (2,2) of a 4×4 layer sits 0.5 px below-right of the centre;
        // after 90° clockwise it lands 0.5 px below-left: (3,4) on an 8×8 frame.
        let p = dst[4 * 8 + 3];
        assert!(p >> 24 >= 250, "rotated opaque pixel must keep alpha: {p:08X}");
        assert!(p & 0x00FF_00FF > 0);
        for p in &dst {
            let c = *p >> 24;
            assert!(c == 0 || c >= 250, "no stray alpha in empty corners: {p:08X}");
        }
        assert_eq!(dst[0] >> 24, 0);
        assert_eq!(dst[63] >> 24, 0);
        assert_eq!(dst[7 * 8] >> 24, 0);
        // Empty source stays fully transparent at any angle.
        let src0 = vec![0u32; 16];
        let mut dst0 = vec![0u32; 64];
        rotate_layer_bilinear(&src0, 4, 4, 4.0, 4.0, 33.0, &mut dst0, 8, 8);
        assert!(dst0.iter().all(|p| *p == 0));
    }

    #[test]
    fn mini_frame_corners_are_transparent() {
        let l = widgets::mini_layout(96, 236);
        let (w, h) = (l.w, l.h);
        let shadow = mini_shadow_layer(w, h, 96, &l);
        assert_eq!(shadow[0] >> 24, 0, "top-left window corner must be transparent");
        assert_eq!(shadow[(w * h - 1) as usize] >> 24, 0, "bottom-right corner must be transparent");
        assert!(shadow.iter().any(|p| { let a = *p >> 24; a > 0 && a < 255 }), "shadows must have soft alpha");
        let sleeve = mini_sleeve_render(l.sleeve.w, 96, 10.0, 0);
        assert_eq!(sleeve[0] >> 24, 0, "rounded sleeve layer corner must be transparent");
        let mut frame = shadow;
        overlay_layer(&mut frame, w, h, &sleeve, l.sleeve.w, l.sleeve.h, l.sleeve.x, l.sleeve.y);
        let cx = l.sleeve.x + l.sleeve.w / 2;
        let cy = l.sleeve.y + l.sleeve.h / 2;
        assert_eq!(frame[(cy * w + cx) as usize] >> 24, 255, "sleeve centre must be opaque");
    }

    #[test]
    fn mini_disc_shadow_moves_with_record_and_fits_window() {
        for dpi in [96u32, 120, 144] {
            for px in [150u16, 236, 420] {
                let l = widgets::mini_layout(dpi, px);
                let (sp, half) = vinyl_shadow_pixels(l.disc_r as f32, dpi);
                let dim = half * 2;
                let mut rightmost = i32::MIN;
                let mut bottommost = i32::MIN;
                for y in 0..dim {
                    for x in 0..dim {
                        if sp[(y * dim + x) as usize] >> 24 > 0 {
                            rightmost = rightmost.max(x);
                            bottommost = bottommost.max(y);
                        }
                    }
                }
                assert!(rightmost > i32::MIN, "shadow has no visible pixels");
                let edge_right = l.disc_cx + rightmost - half;
                assert!(edge_right > l.sleeve.right(), "shadow must reach past the sleeve at dpi {dpi}, px {px}");
                assert!(edge_right < l.w, "shadow clipped at right edge at dpi {dpi}, px {px}: {edge_right} vs {}", l.w);
                let edge_bottom = l.disc_cy + bottommost - half;
                assert!(edge_bottom < l.h, "shadow clipped at bottom at dpi {dpi}, px {px}: {edge_bottom} vs {}", l.h);
                let rest_right = l.disc_cx_in + (rightmost - half);
                assert!(rest_right <= l.w, "rest shadow escapes window at dpi {dpi}, px {px}");
            }
        }
    }

    #[test]
    fn scrollbar_rects_hidden_when_content_fits() {
        let c = Rect::new(0, 100, 1000, 600);
        let fit = widgets::ScrollInfo { area: Rect::new(10, 100, 980, 500), total: 500, view: 500 };
        assert!(scrollbar_rects(c, fit, 0, 96).is_none());
        let short = widgets::ScrollInfo { area: Rect::new(10, 100, 980, 500), total: 400, view: 500 };
        assert!(scrollbar_rects(c, short, 0, 96).is_none());
        let none = widgets::ScrollInfo { area: Rect::new(10, 100, 980, 500), total: 900, view: 0 };
        assert!(scrollbar_rects(c, none, 0, 96).is_none());
    }

    #[test]
    fn scrollbar_thumb_tracks_scroll_and_stays_in_track() {
        let c = Rect::new(0, 100, 1000, 600);
        let info = widgets::ScrollInfo { area: Rect::new(10, 100, 980, 500), total: 1000, view: 500 };
        let (track, top) = scrollbar_rects(c, info, 0, 96).expect("scrollable");
        assert!(track.x >= c.x && track.right() <= c.right(), "track escapes content: {track:?}");
        assert!(top.y >= track.y && top.bottom() <= track.bottom(), "thumb escapes track");
        assert_eq!(top.y, track.y, "at scroll 0 thumb sits at the top");
        let (_, bottom) = scrollbar_rects(c, info, 500, 96).expect("scrollable");
        assert_eq!(bottom.bottom(), track.bottom(), "at max scroll thumb reaches the bottom");
        let (_, past) = scrollbar_rects(c, info, 9999, 96).expect("scrollable");
        assert_eq!(past.y, bottom.y, "scroll past max clamps the thumb");
        let (_, neg) = scrollbar_rects(c, info, -50, 96).expect("scrollable");
        assert_eq!(neg.y, top.y, "negative scroll clamps the thumb");
        // Thin thumb for very tall content keeps the minimum height.
        let huge = widgets::ScrollInfo { area: info.area, total: 100_000, view: 500 };
        let (track_h, thumb) = scrollbar_rects(c, huge, 0, 96).expect("scrollable");
        assert!(thumb.h >= 28, "thumb too thin: {thumb:?}");
        assert!(thumb.h <= track_h.h);
    }

    #[test]
    fn scrollbar_drag_scroll_maps_cursor_to_range() {
        let track = Rect::new(988, 104, 6, 492);
        let thumb_h = 246;
        assert_eq!(scrollbar_drag_scroll(track.y, 0, track, thumb_h, 1000, 500), 0);
        assert_eq!(scrollbar_drag_scroll(track.y + 10, 10, track, thumb_h, 1000, 500), 0);
        assert_eq!(scrollbar_drag_scroll(track.bottom(), thumb_h, track, thumb_h, 1000, 500), 500);
        let mid = scrollbar_drag_scroll(track.y + thumb_h, 0, track, thumb_h, 1000, 500);
        assert_eq!(mid, 500, "cursor at middle position maps to half the range");
        let mid2 = scrollbar_drag_scroll(track.y + 123, 0, track, thumb_h, 1000, 500);
        assert!((240..=260).contains(&mid2), "middle-ish cursor: {mid2}");
        assert_eq!(scrollbar_drag_scroll(-500, 0, track, thumb_h, 1000, 500), 0);
        assert_eq!(scrollbar_drag_scroll(5000, 0, track, thumb_h, 1000, 500), 500);
    }

    #[test]
    fn queue_overlay_visible_when_open_or_animating() {
        assert!(queue_overlay_shown(true, 0.0));
        assert!(queue_overlay_shown(false, 0.5));
        assert!(queue_overlay_shown(false, 0.0011));
        assert!(!queue_overlay_shown(false, 0.0));
        assert!(!queue_overlay_shown(false, 0.001));
    }

    #[test]
    fn tonearm_card_and_tooltip_texts_show_progress() {
        let p = rewards::RewardProgress {
            total_hours_ms: 100 * 3_600_000,
            night_ms: 3 * 3_600_000,
            rock_heard: false,
            phonk_heard: false,
            sakura_ever: false,
            sakura_active: true,
            newyear_active: true,
            viz_tried: 3,
            viz_total: 10,
            vibe_runs: 4,
        };
        for skin in draw::TONEARM_SKINS.iter() {
            let (cond, prog) = tonearm_card_texts(skin.id, &p);
            let (tcond, tprog) = tonearm_tooltip_texts(skin.id, &p);
            if skin.id == "chrome" || skin.id == "classic" || skin.id == "photo" {
                assert!(cond.is_empty() && prog.is_empty());
                assert!(tcond.is_empty() && tprog.is_empty());
            } else {
                assert!(!cond.is_empty(), "no card condition for {}", skin.id);
                assert!(!tcond.is_empty(), "no tooltip condition for {}", skin.id);
                assert!(!prog.is_empty() && !tprog.is_empty(), "no progress for {}", skin.id);
            }
        }
        assert_eq!(tonearm_card_texts("woodbrass", &p).1, "100,0 / 100 ч");
        assert_eq!(tonearm_card_texts("moon", &p).1, "3,0 / 3 ч");
        assert_eq!(tonearm_card_texts("neon", &p).1, "3 / 10");
        assert_eq!(tonearm_card_texts("steampunk", &p).1, "4 / 15");
        assert_eq!(tonearm_card_texts("newyear", &p).1, "Доступен сейчас");
        assert_eq!(tonearm_card_texts("sakura", &p).1, "Цветение идёт — включите трек");
        assert_eq!(tonearm_card_texts("carbon", &p).1, "Ждём такой трек");
        assert!(tonearm_tooltip_texts("sakura", &p).1.contains("цветение идёт"));
        let unlocked_p = rewards::RewardProgress { rock_heard: true, sakura_ever: true, ..p };
        assert_eq!(tonearm_card_texts("carbon", &unlocked_p).1, "Открыт");
        assert_eq!(tonearm_card_texts("sakura", &unlocked_p).1, "Открыт");
    }
}
