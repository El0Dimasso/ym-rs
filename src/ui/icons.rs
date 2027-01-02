//! Vector icons drawn with GDI+ primitives.

use super::draw::G;
use super::Rect;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Play,
    Pause,
    Next,
    Prev,
    Shuffle,
    RepeatAll,
    RepeatOne,
    RepeatOff,
    Heart(bool),
    ThumbDown,
    Volume,
    Queue,
    Lyrics,
    Mini,
    Search,
    Back,
    Forward,
    Settings,
    Note,
    Close,
}

fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(x.round() as i32, y.round() as i32, w.round().max(1.0) as i32, h.round().max(1.0) as i32)
}

fn lw(w: f32) -> f32 {
    (w * 0.10).max(1.5)
}

fn arrow_head(g: &G, tip_x: f32, tip_y: f32, dx: f32, dy: f32, size: f32, argb: u32) {
    let len = (dx * dx + dy * dy).sqrt().max(0.0001);
    let (ux, uy) = (dx / len, dy / len);
    let (px, py) = (-uy, ux);
    let bx = tip_x - ux * size;
    let by = tip_y - uy * size;
    let half = size * 0.55;
    g.fill_poly(
        &[
            (tip_x.round() as i32, tip_y.round() as i32),
            ((bx + px * half).round() as i32, (by + py * half).round() as i32),
            ((bx - px * half).round() as i32, (by - py * half).round() as i32),
        ],
        argb,
    );
}

/// Contour of the red burst from `ym.ico` (its 256×256 frame, traced into a
/// 55-point polygon in icon-frame coordinates, tolerance 1.2 px). Kept as a
/// vector outline so the sidebar logo stays crisp at any size and DPI instead
/// of blitting the bitmap.
const LOGO_BURST: [(f32, f32); 55] = [
    (143.0, 22.0), (146.0, 22.0), (167.0, 67.0), (169.0, 66.0), (185.0, 37.0),
    (187.0, 38.0), (184.0, 68.0), (185.0, 76.0), (214.0, 62.0), (216.0, 64.0),
    (196.0, 92.0), (229.0, 98.0), (232.0, 102.0), (201.0, 109.0), (200.0, 111.0),
    (234.0, 136.0), (234.0, 138.0), (231.0, 139.0), (206.0, 129.0), (197.0, 126.0),
    (195.0, 127.0), (222.0, 176.0), (221.0, 180.0), (188.0, 143.0), (185.0, 140.0),
    (183.0, 141.0), (193.0, 208.0), (193.0, 211.0), (190.0, 214.0), (168.0, 147.0),
    (165.0, 144.0), (128.0, 233.0), (122.0, 234.0), (142.0, 139.0), (140.0, 138.0),
    (41.0, 192.0), (39.0, 187.0), (122.0, 118.0), (28.0, 108.0), (22.0, 107.0),
    (22.0, 102.0), (118.0, 94.0), (118.0, 91.0), (52.0, 55.0), (50.0, 52.0),
    (54.0, 50.0), (131.0, 76.0), (132.0, 74.0), (127.0, 70.0), (92.0, 26.0),
    (96.0, 25.0), (99.0, 27.0), (148.0, 66.0), (149.0, 64.0), (147.0, 61.0),
];

/// Contour of the classic "thumb down" hand in a 24×24 grid (адаптировано из
/// MDI `thumb-down`, Pictogrammers, Apache-2.0; см. THIRD_PARTY_NOTICES.md).
/// Контур заранее разбит на отрезки, чтобы рисовать силуэт без аллокаций.
const THUMB_DOWN_HAND: [(f32, f32); 39] = [
    (6.000, 3.000), (5.795, 3.010), (5.596, 3.040), (5.405, 3.089),
    (5.221, 3.156), (5.046, 3.240), (4.881, 3.340), (4.728, 3.455),
    (4.586, 3.584), (4.457, 3.726), (4.343, 3.880), (4.243, 4.045),
    (4.160, 4.220), (1.140, 11.270), (1.000, 12.000), (1.000, 14.000),
    (1.030, 14.347), (1.121, 14.684), (1.268, 15.000), (1.468, 15.286),
    (1.714, 15.532), (2.000, 15.732), (2.316, 15.879), (2.653, 15.970),
    (3.000, 16.000), (9.310, 16.000), (8.770, 21.940), (9.830, 23.000),
    (16.410, 16.410), (17.000, 15.000), (17.000, 5.000), (16.970, 4.653),
    (16.879, 4.316), (16.732, 4.000), (16.532, 3.714), (16.286, 3.468),
    (16.000, 3.268), (15.684, 3.121), (15.347, 3.030),
];
const THUMB_DOWN_CUFF: [(f32, f32); 4] = [
    (19.000, 15.000), (23.000, 15.000), (23.000, 3.000), (19.000, 3.000),
];

/// App logo: the rounded-square tile (`bg`: black on the dark theme, white for
/// a light theme) with the red burst from `ym.ico` (`sun`) at the icon's
/// original geometry, drawn as an anti-aliased vector polygon.
pub fn draw_logo(g: &G, rect: Rect, bg: u32, sun: u32) {
    if rect.w <= 0 || rect.h <= 0 {
        return;
    }
    let size = rect.w.min(rect.h);
    let tile = Rect::new(rect.x, rect.y + ((rect.h - size) as f32 / 2.0).round() as i32, size, size);
    // The icon's white tile has ~73 px corners at 256 px (squircle-like).
    g.fill_round(tile, size as f32 * 0.285, bg);
    let k = size as f32 / 256.0;
    let pts: Vec<(i32, i32)> = LOGO_BURST
        .iter()
        .map(|(x, y)| ((tile.x as f32 + x * k).round() as i32, (tile.y as f32 + y * k).round() as i32))
        .collect();
    g.fill_poly(&pts, sun);
}

// Draws `icon` scaled into `rect` in a single colour.
thread_local! {
    // Pre-rasterised 32bpp PARGB icon sprites, keyed by (icon, w, h, colour).
    static ICON_CACHE: RefCell<HashMap<(Icon, i32, i32, u32), usize>> =
        RefCell::new(HashMap::new());
}

const ICON_CACHE_CAP: usize = 256;

/// Draws icon scaled into rect in a single colour, reusing a cached
/// premultiplied sprite when the size is icon-sized (<= 64 px). Large
/// drawings (logos and the like) fall back to the vector path.
pub fn draw_cached(g: &G, icon: Icon, rect: Rect, argb: u32) {
    if rect.w <= 0 || rect.h <= 0 {
        return;
    }
    if rect.w > 64 || rect.h > 64 {
        draw(g, icon, rect, argb);
        return;
    }
    let key = (icon, rect.w, rect.h, argb);
    let surface = ICON_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(&s) = c.get(&key) {
            return s as *mut std::ffi::c_void;
        }
        if c.len() >= ICON_CACHE_CAP {
            for &old in c.values() {
                super::draw::free_surface(old as *mut std::ffi::c_void);
            }
            c.clear();
        }
        let local = Rect::new(0, 0, rect.w, rect.h);
        let surf = super::draw::render_surface(rect.w, rect.h, |sg| draw(sg, icon, local, argb));
        if surf.is_null() {
            return std::ptr::null_mut();
        }
        c.insert(key, surf as usize);
        surf
    });
    if surface.is_null() {
        draw(g, icon, rect, argb);
    } else {
        g.draw_surface(surface, rect);
    }
}

pub fn draw(g: &G, icon: Icon, rect: Rect, argb: u32) {
    let (x, y, w, h) = (rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let stroke = lw(w.min(h));
    match icon {
        Icon::Play => {
            g.fill_poly(
                &[
                    ((x + 0.30 * w).round() as i32, (y + 0.16 * h).round() as i32),
                    ((x + 0.84 * w).round() as i32, cy.round() as i32),
                    ((x + 0.30 * w).round() as i32, (y + 0.84 * h).round() as i32),
                ],
                argb,
            );
        }
        Icon::Pause => {
            let bw = w * 0.22;
            let bh = h * 0.64;
            g.fill_round(r(x + 0.21 * w, y + 0.18 * h, bw, bh), bw * 0.3, argb);
            g.fill_round(r(x + 0.57 * w, y + 0.18 * h, bw, bh), bw * 0.3, argb);
        }
        Icon::Next => {
            g.fill_poly(
                &[
                    ((x + 0.18 * w).round() as i32, (y + 0.20 * h).round() as i32),
                    ((x + 0.68 * w).round() as i32, cy.round() as i32),
                    ((x + 0.18 * w).round() as i32, (y + 0.80 * h).round() as i32),
                ],
                argb,
            );
            g.fill_round(r(x + 0.74 * w, y + 0.20 * h, 0.13 * w, 0.60 * h), 1.5, argb);
        }
        Icon::Prev => {
            g.fill_round(r(x + 0.13 * w, y + 0.20 * h, 0.13 * w, 0.60 * h), 1.5, argb);
            g.fill_poly(
                &[
                    ((x + 0.82 * w).round() as i32, (y + 0.20 * h).round() as i32),
                    ((x + 0.32 * w).round() as i32, cy.round() as i32),
                    ((x + 0.82 * w).round() as i32, (y + 0.80 * h).round() as i32),
                ],
                argb,
            );
        }
        Icon::Shuffle => {
            g.draw_line((x + 0.10 * w).round() as i32, (y + 0.24 * h).round() as i32, (x + 0.74 * w).round() as i32, (y + 0.76 * h).round() as i32, argb, stroke);
            g.draw_line((x + 0.10 * w).round() as i32, (y + 0.76 * h).round() as i32, (x + 0.74 * w).round() as i32, (y + 0.24 * h).round() as i32, argb, stroke);
            let hs = 0.30 * w.min(h);
            arrow_head(g, x + 0.90 * w, y + 0.76 * h, 0.66 * w, 0.52 * h, hs, argb);
            arrow_head(g, x + 0.90 * w, y + 0.24 * h, 0.66 * w, -0.52 * h, hs, argb);
        }
        Icon::RepeatAll | Icon::RepeatOne | Icon::RepeatOff => {
            let inset = 0.22 * w.min(h);
            let rr = r(x + inset, y + inset, w - 2.0 * inset, h - 2.0 * inset);
            g.stroke_round(rr, (0.22 * w.min(h)).max(2.0), argb, stroke);
            arrow_head(g, x + 0.86 * w, y + 0.26 * h, 1.0, 0.0, 0.24 * w.min(h), argb);
            if let Icon::RepeatOne = icon {
                g.fill_round(r(cx - 0.05 * w, y + 0.38 * h, 0.10 * w, 0.28 * h), 1.0, argb);
                g.draw_line((cx - 0.05 * w).round() as i32, (y + 0.38 * h).round() as i32, (cx - 0.13 * w).round() as i32, (y + 0.45 * h).round() as i32, argb, stroke);
            }
            if let Icon::RepeatOff = icon {
                g.draw_line((x + 0.18 * w).round() as i32, (y + 0.18 * h).round() as i32, (x + 0.82 * w).round() as i32, (y + 0.82 * h).round() as i32, argb, stroke);
            }
        }
        Icon::Heart(_) => {
            let rad = 0.215 * w.min(h);
            let hx1 = x + 0.32 * w;
            let hx2 = x + 0.68 * w;
            let hy = y + 0.36 * h;
            g.fill_round(r(hx1 - rad, hy - rad, rad * 2.0, rad * 2.0), rad, argb);
            g.fill_round(r(hx2 - rad, hy - rad, rad * 2.0, rad * 2.0), rad, argb);
            let spread = rad * 1.04;
            g.fill_poly(
                &[
                    ((hx1 - spread).round() as i32, (hy + 0.02 * h).round() as i32),
                    ((hx2 + spread).round() as i32, (hy + 0.02 * h).round() as i32),
                    (cx.round() as i32, (y + 0.90 * h).round() as i32),
                ],
                argb,
            );
        }
        Icon::ThumbDown => {
            // Классический силуэт «большой палец вниз» (MDI thumb-down):
            // кулак с высунутым вниз пальцем слева и отдельная манжета справа.
            // Координаты контура заданы в сетке 24×24 и укладываются в
            // центральные 88%×80% иконки, чтобы не липнуть к краям кнопки.
            let map = |p: (f32, f32)| -> (f32, f32) {
                (
                    x + (0.06 + (p.0 - 1.0) * 0.04) * w,
                    y + (0.10 + (p.1 - 3.0) * 0.04) * h,
                )
            };
            let mut hand = [(0.0f32, 0.0f32); THUMB_DOWN_HAND.len()];
            for (dst, &p) in hand.iter_mut().zip(THUMB_DOWN_HAND.iter()) {
                *dst = map(p);
            }
            g.fill_poly_f(&hand, argb);
            let mut cuff = [(0.0f32, 0.0f32); THUMB_DOWN_CUFF.len()];
            for (dst, &p) in cuff.iter_mut().zip(THUMB_DOWN_CUFF.iter()) {
                *dst = map(p);
            }
            g.fill_poly_f(&cuff, argb);
        }
        Icon::Volume => {
            g.fill_poly(
                &[
                    ((x + 0.10 * w).round() as i32, (y + 0.38 * h).round() as i32),
                    ((x + 0.30 * w).round() as i32, (y + 0.38 * h).round() as i32),
                    ((x + 0.54 * w).round() as i32, (y + 0.18 * h).round() as i32),
                    ((x + 0.54 * w).round() as i32, (y + 0.82 * h).round() as i32),
                    ((x + 0.30 * w).round() as i32, (y + 0.62 * h).round() as i32),
                    ((x + 0.10 * w).round() as i32, (y + 0.62 * h).round() as i32),
                ],
                argb,
            );
            let sw = stroke * 0.9;
            g.draw_line((x + 0.66 * w).round() as i32, (y + 0.36 * h).round() as i32, (x + 0.78 * w).round() as i32, cy.round() as i32, argb, sw);
            g.draw_line((x + 0.78 * w).round() as i32, cy.round() as i32, (x + 0.66 * w).round() as i32, (y + 0.64 * h).round() as i32, argb, sw);
            g.draw_line((x + 0.80 * w).round() as i32, (y + 0.24 * h).round() as i32, (x + 0.94 * w).round() as i32, cy.round() as i32, argb, sw);
            g.draw_line((x + 0.94 * w).round() as i32, cy.round() as i32, (x + 0.80 * w).round() as i32, (y + 0.76 * h).round() as i32, argb, sw);
        }
        Icon::Queue => {
            let sw = stroke * 0.95;
            for (i, frac) in [0.28f32, 0.5, 0.72].iter().enumerate() {
                let right = if i == 2 { 0.62 } else { 0.84 };
                g.draw_line((x + 0.16 * w).round() as i32, (y + frac * h).round() as i32, (x + right * w).round() as i32, (y + frac * h).round() as i32, argb, sw);
            }
        }
        Icon::Lyrics => {
            let bw = 0.74 * w;
            let bh = 0.62 * h;
            g.stroke_round(r(cx - bw / 2.0, y + 0.16 * h, bw, bh), 0.16 * w.min(h), argb, stroke * 0.85);
            let sw = stroke * 0.8;
            g.draw_line((x + 0.30 * w).round() as i32, (y + 0.38 * h).round() as i32, (x + 0.70 * w).round() as i32, (y + 0.38 * h).round() as i32, argb, sw);
            g.draw_line((x + 0.30 * w).round() as i32, (y + 0.56 * h).round() as i32, (x + 0.56 * w).round() as i32, (y + 0.56 * h).round() as i32, argb, sw);
        }
        Icon::Mini => {
            // Small overlay window: outlined frame with a filled bottom bar.
            let bw = 0.80 * w;
            let bh = 0.64 * h;
            let frame = r(cx - bw / 2.0, y + 0.18 * h, bw, bh);
            g.stroke_round(frame, 0.16 * w.min(h), argb, stroke * 0.85);
            g.fill_round(r(frame.x as f32 + 0.13 * bw, frame.y as f32 + 0.56 * bh, 0.74 * bw, 0.26 * bh), 1.5, argb);
        }
        Icon::Search => {
            let d = 0.56 * w.min(h);
            g.stroke_round(r(x + 0.14 * w, y + 0.14 * h, d, d), d / 2.0, argb, stroke);
            g.draw_line((x + 0.60 * w).round() as i32, (y + 0.60 * h).round() as i32, (x + 0.86 * w).round() as i32, (y + 0.86 * h).round() as i32, argb, stroke);
        }
        Icon::Back => {
            let sw = stroke * 1.05;
            g.draw_line((x + 0.62 * w).round() as i32, (y + 0.20 * h).round() as i32, (x + 0.34 * w).round() as i32, cy.round() as i32, argb, sw);
            g.draw_line((x + 0.34 * w).round() as i32, cy.round() as i32, (x + 0.62 * w).round() as i32, (y + 0.80 * h).round() as i32, argb, sw);
        }
        Icon::Forward => {
            let sw = stroke * 1.05;
            g.draw_line((x + 0.38 * w).round() as i32, (y + 0.20 * h).round() as i32, (x + 0.66 * w).round() as i32, cy.round() as i32, argb, sw);
            g.draw_line((x + 0.66 * w).round() as i32, cy.round() as i32, (x + 0.38 * w).round() as i32, (y + 0.80 * h).round() as i32, argb, sw);
        }
        Icon::Settings => {
            let ring = 0.56 * w.min(h);
            g.stroke_round(r(cx - ring / 2.0, cy - ring / 2.0, ring, ring), ring / 2.0, argb, stroke);
            let dot = 0.16 * w.min(h);
            g.fill_round(r(cx - dot / 2.0, cy - dot / 2.0, dot, dot), dot / 2.0, argb);
            let orbit = 0.42 * w.min(h);
            let tooth = 0.15 * w.min(h);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::PI / 4.0 + 0.39;
                let tx = cx + a.cos() * orbit;
                let ty = cy + a.sin() * orbit;
                g.fill_round(r(tx - tooth / 2.0, ty - tooth / 2.0, tooth, tooth), tooth * 0.35, argb);
            }
        }
        Icon::Note => {
            let m = w.min(h);
            let hw = 0.30 * m;
            let hh = 0.24 * m;
            let hx = x + 0.20 * w;
            let hy = y + 0.68 * h;
            g.fill_round(r(hx, hy, hw, hh), hh / 2.0, argb);
            let sw = stroke * 1.1;
            let sx = hx + hw - sw * 0.45;
            g.draw_line(sx.round() as i32, (hy + hh * 0.35).round() as i32, sx.round() as i32, (y + 0.16 * h).round() as i32, argb, sw);
            g.draw_line(sx.round() as i32, (y + 0.16 * h).round() as i32, (x + 0.82 * w).round() as i32, (y + 0.30 * h).round() as i32, argb, sw);
        }
        Icon::Close => {
            let sw = stroke * 1.05;
            g.draw_line((x + 0.24 * w).round() as i32, (y + 0.24 * h).round() as i32, (x + 0.76 * w).round() as i32, (y + 0.76 * h).round() as i32, argb, sw);
            g.draw_line((x + 0.76 * w).round() as i32, (y + 0.24 * h).round() as i32, (x + 0.24 * w).round() as i32, (y + 0.76 * h).round() as i32, argb, sw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw;

    fn alpha_at(px: &[u32], w: i32, x: i32, y: i32) -> u32 {
        px[(y * w + x) as usize] >> 24
    }

    #[test]
    fn thumb_down_has_cuff_gap_and_downward_thumb() {
        let (w, h) = (40, 40);
        let px = draw::render_argb(w, h, |g| {
            draw(g, Icon::ThumbDown, Rect::new(0, 0, w, h), 0xFFFF_FFFF)
        });
        let opaque = px.iter().filter(|&&p| p >> 24 > 128).count();
        assert!(
            (200..900).contains(&opaque),
            "unexpected filled area: {opaque}"
        );
        // Row through the palm: hand and cuff are separated by a transparent gap.
        let row: Vec<bool> = (0..w).map(|x| alpha_at(&px, w, x, 12) > 128).collect();
        let runs = usize::from(row[0]) + row.windows(2).filter(|p| !p[0] && p[1]).count();
        assert_eq!(runs, 2, "cuff must be detached from the hand: {row:?}");
        // The thumb sticks down below the palm, so the lower part is narrower.
        let palm = row.iter().filter(|&&b| b).count();
        let tip: Vec<bool> = (0..w).map(|x| alpha_at(&px, w, x, 32) > 128).collect();
        let tip_w = tip.iter().filter(|&&b| b).count();
        assert!(
            tip_w >= 3 && tip_w * 3 < palm,
            "thumb tip {tip_w} vs palm {palm}"
        );
        // All corners stay empty.
        for &(x, y) in &[(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_eq!(alpha_at(&px, w, x, y), 0);
        }
    }
}
