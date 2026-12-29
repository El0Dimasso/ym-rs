//! Audio-reactive visualizer shared by the three places of the app:
//! the mini player sleeve, the full-screen vinyl player and the bottom bar.
//!
//! One `VizAuto` driver per app (ticked at 60 fps in `App::anim_tick`)
//! auto-normalizes the raw WASAPI loopback spectrum so even quiet music
//! visibly moves the shapes. Each place has its own style and strength
//! settings (see `VizPlace`).

use super::draw::G;
use super::theme::{self, s};
use super::Rect;
use std::f32::consts::TAU;

pub const BANDS: usize = 24;
pub const STRENGTH_DEFAULT: u8 = 60;
pub const STRENGTH_STEP: u8 = 5;

#[derive(Clone, Copy, Debug)]
pub struct VizDrive {
    pub spec: [f32; BANDS],
    pub energy: f32,
    pub pulse: f32,
    pub t: f32,
    pub active: bool,
}

impl Default for VizDrive {
    fn default() -> Self {
        Self {
            spec: [0.0; BANDS],
            energy: 0.0,
            pulse: 0.0,
            t: 0.0,
            active: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct VizAuto {
    peak: [f32; BANDS],
    low_peak: f32,
    drive: VizDrive,
}

impl Default for VizAuto {
    fn default() -> Self {
        Self {
            peak: [0.10; BANDS],
            low_peak: 0.10,
            drive: VizDrive::default(),
        }
    }
}

impl VizAuto {
    /// Called on every animation tick (16 ms). `raw` is the raw loopback
    /// spectrum (`None` while paused/silent/no loopback).
    pub fn tick(&mut self, dt_ms: f32, raw: Option<[f32; BANDS]>, now_ms: u64) -> VizDrive {
        let dt = dt_ms.clamp(0.0, 100.0);
        let raw_spec = raw.unwrap_or([0.0; BANDS]);
        let dt_s = dt / 1000.0;
        let mut target = [0.0f32; BANDS];
        for i in 0..BANDS {
            // Auto-normalization: each band rises to its recent peak (the
            // peak falls at 0.60/s, floor 0.08), so even quiet music drives
            // the shapes to full scale while loud passages release quickly.
            self.peak[i] = raw_spec[i].max(self.peak[i] - 0.60 * dt_s).max(0.08);
            target[i] = (raw_spec[i] / self.peak[i]).clamp(0.0, 1.0).powf(0.85);
        }
        let bass_raw = raw_spec[0..6].iter().sum::<f32>() / 6.0;
        self.low_peak = bass_raw.max(self.low_peak - 0.50 * dt_s).max(0.08);
        let e_target = (bass_raw / self.low_peak).clamp(0.0, 1.0).powf(0.85);
        let d = &mut self.drive;
        let k_att = 1.0 - (-dt / 14.0).exp();
        let k_rel = 1.0 - (-dt / 48.0).exp();
        let mut any = false;
        for i in 0..BANDS {
            let k = if target[i] > d.spec[i] { k_att } else { k_rel };
            d.spec[i] += (target[i] - d.spec[i]) * k;
            if d.spec[i] > 0.010 {
                any = true;
            }
        }
        let ke_att = 1.0 - (-dt / 24.0).exp();
        let ke_rel = 1.0 - (-dt / 85.0).exp();
        let prev = d.energy;
        d.energy += (e_target - d.energy) * if e_target > d.energy { ke_att } else { ke_rel };
        let onset = ((d.energy - prev).max(0.0) * 5.0).min(1.0);
        d.pulse = (d.pulse * 0.70 + onset).min(1.0);
        d.t = (now_ms as f64 / 1000.0) as f32;
        d.active = any || d.energy > 0.010;
        if !d.active {
            for v in d.spec.iter_mut() {
                *v = 0.0;
            }
            d.energy = 0.0;
            d.pulse = 0.0;
        }
        *d
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VizPlace {
    Mini = 0,
    Player = 1,
    Bar = 2,
}

#[derive(Clone, Copy, Debug)]
pub struct VizStyleDef {
    pub id: &'static str,
    pub title: &'static str,
}

pub const MINI_STYLES: [VizStyleDef; 3] = [
    VizStyleDef { id: "rays", title: "Лучи" },
    VizStyleDef { id: "rings", title: "Круги" },
    VizStyleDef { id: "bars", title: "Столбики" },
];
pub const PLAYER_STYLES: [VizStyleDef; 3] = [
    VizStyleDef { id: "wave", title: "Волна" },
    VizStyleDef { id: "bars", title: "Столбики" },
    VizStyleDef { id: "radial", title: "Ореол" },
];
pub const BAR_STYLES: [VizStyleDef; 3] = [
    VizStyleDef { id: "wave", title: "Волна" },
    VizStyleDef { id: "bars", title: "Столбики" },
    VizStyleDef { id: "mirror", title: "Зеркало" },
];

impl VizPlace {
    pub const ALL: [VizPlace; 3] = [VizPlace::Mini, VizPlace::Player, VizPlace::Bar];
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn from_index(i: usize) -> VizPlace {
        match i {
            0 => VizPlace::Mini,
            1 => VizPlace::Player,
            _ => VizPlace::Bar,
        }
    }
    pub fn styles(self) -> &'static [VizStyleDef] {
        match self {
            VizPlace::Mini => &MINI_STYLES,
            VizPlace::Player => &PLAYER_STYLES,
            VizPlace::Bar => &BAR_STYLES,
        }
    }
    pub fn default_style(self) -> &'static str {
        self.styles()[0].id
    }
    pub fn title(self) -> &'static str {
        match self {
            VizPlace::Mini => "Визуализатор: окно с обложкой и пластинкой",
            VizPlace::Player => "Визуализатор: проигрыватель",
            VizPlace::Bar => "Визуализатор: строка проигрывания",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            VizPlace::Mini => "Белый визуализатор поверх обложки мини-плеера — под текстом и кнопками.",
            VizPlace::Player => "Рисуется за пластинкой на весь экран проигрывателя: снизу или вокруг диска.",
            VizPlace::Bar => "Фон нижней панели: за названием трека и кнопками, справа от обложки.",
        }
    }
}

/// Style from settings → a valid id for this place (unknown → place default).
pub fn resolve_style(place: VizPlace, id: &str) -> &'static str {
    place
        .styles()
        .iter()
        .find(|s| s.id == id)
        .map(|s| s.id)
        .unwrap_or_else(|| place.default_style())
}

/// 0% → 0.25, 60% → 1.0, 100% → 1.5.
pub fn strength(pct: u8) -> f32 {
    0.25 + 1.25 * (pct.min(100) as f32 / 100.0)
}

fn h_fac(gain: f32) -> f32 {
    (0.55 + 0.45 * gain).clamp(0.55, 1.25)
}

fn a_fac(gain: f32) -> f32 {
    (0.60 + 0.40 * gain).clamp(0.60, 1.25)
}

fn smooth01(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Band at `theta` (radians around the circle), interpolating 24 bands.
pub fn band_at(spec: &[f32; BANDS], theta: f32) -> f32 {
    let frac = theta.rem_euclid(TAU) / TAU * BANDS as f32;
    let i0 = (frac.floor() as usize) % BANDS;
    let i1 = (i0 + 1) % BANDS;
    let f = frac.fract();
    spec[i0] * (1.0 - f) + spec[i1] * f
}

/// Mirrored layout "bass in the center": t01 = 0..1 left to right, 0.5 is
/// the center (bass), edges are highs.
pub fn mirror_band(spec: &[f32; BANDS], t01: f32) -> f32 {
    let band = (2.0 * t01.clamp(0.0, 1.0) - 1.0).abs() * (BANDS - 1) as f32;
    let i0 = (band.floor() as usize).min(BANDS - 1);
    let i1 = (i0 + 1).min(BANDS - 1);
    let f = band - band.floor();
    spec[i0] + (spec[i1] - spec[i0]) * f
}

/// Alpha (0..255) of the white visualizer in a pixel of the mini player
/// sleeve cover. `dx`, `dy` are the pixel offset from the cover center in
/// pixels, `sz` is the cover side length.
pub fn mini_visualizer_alpha(
    dx: f32,
    dy: f32,
    sz: f32,
    drive: &VizDrive,
    style: &str,
    gain: f32,
) -> f32 {
    if !drive.active {
        return 0.0;
    }
    let d = dx.hypot(dy);
    let theta = dy.atan2(dx);
    let t = drive.t;
    let spec = &drive.spec;
    let energy = drive.energy;
    let pulse = drive.pulse;
    let mut a = 0.0f32;
    match style {
        "rings" => {
            for i in 0..4usize {
                let ki = i as f32;
                let start = i * 6;
                let e = spec[start..start + 6].iter().sum::<f32>() / 6.0;
                let mut ri = sz * (0.265 + 0.058 * ki) * (1.0 + (0.04 + 0.03 * ki) * gain * (e - 0.25));
                ri = ri.min(0.485 * sz);
                let sigma = (sz * (0.010 + 0.008 * e * ki) * (0.8 + 0.2 * gain)).max(1.5);
                let mut alpha = (90.0 + 150.0 * e) * a_fac(gain) * (1.0 + 0.35 * pulse);
                if i == 3 {
                    alpha *= 0.35 + 0.65 * band_at(spec, theta).clamp(0.0, 1.0);
                }
                a += alpha * (-(d - ri) * (d - ri) / (2.0 * sigma * sigma)).exp();
            }
            if d < 0.32 * sz {
                let kg = (1.0 - d / (0.32 * sz)).max(0.0);
                a += (0.10 + 0.16 * energy) * 255.0 * gain * kg * kg;
            }
        }
        "bars" => {
            let px = dx + sz * 0.5;
            let py = dy + sz * 0.5;
            let left = 0.10 * sz;
            let right = 0.90 * sz;
            if px < left || px >= right {
                return 0.0;
            }
            let colw = (right - left) / 16.0;
            let col = ((px - left) / colw).floor().clamp(0.0, 15.0) as usize;
            let v = spec[(col * 23 + 7) / 15];
            let hmax = sz
                * (0.06 + 0.46 * h_fac(gain) * v.powf(0.85) * (1.0 + 0.10 * pulse));
            let dist = sz - py;
            if dist < 0.0 || dist >= hmax {
                return 0.0;
            }
            let rel = px - left - col as f32 * colw;
            let edge_x = smooth01(rel.min((col as f32 + 1.0) * colw - (px - left)) / 1.5);
            let fade_top = smooth01((hmax - dist) / 2.5);
            a += (120.0 + 120.0 * v) * a_fac(gain) * edge_x * fade_top;
        }
        _ => {
            let base_r = 0.24 * sz;
            let max_r = 0.47 * sz;
            if d < base_r * 1.2 {
                let kg = (1.0 - d / (base_r * 1.2)).max(0.0);
                a += (0.06 + 0.20 * energy + 0.10 * pulse) * 255.0 * gain * kg * kg;
            }
            let v = band_at(spec, theta);
            let len = sz
                * (0.035 + 0.135 * v.max(0.0).powf(0.85))
                * h_fac(gain)
                * (1.0 + 0.08 * pulse);
            let end = base_r + len;
            if d >= base_r && d <= end {
                let edge = smooth01((end - d) / 1.5);
                a += (115.0 + 140.0 * v) * a_fac(gain) * edge;
            }
            let speed = 0.45 + 0.25 * gain;
            let inner = base_r * 1.08;
            let outer = max_r * 0.98;
            let sigma = (sz * 0.011).max(1.6);
            for i in 0..3 {
                let p = (t * speed + i as f32 / 3.0).fract();
                let ri = inner + (outer - inner) * p;
                let ai = (85.0 + 70.0 * gain) * (1.0 - p).powf(1.3) * (0.35 + 0.65 * energy);
                a += ai * (-(d - ri) * (d - ri) / (2.0 * sigma * sigma)).exp();
            }
        }
    }
    a.clamp(0.0, 255.0)
}

/// Full-screen player visualizer drawn behind the vinyl record.
pub fn paint_vinyl_viz(
    g: &G,
    cx: f32,
    cy: f32,
    r_disc: f32,
    w: i32,
    h: i32,
    dpi: u32,
    te: f32,
    drive: &VizDrive,
    style: &str,
    gain: f32,
) {
    let base = theme::ACCENT & 0x00FF_FFFF;
    let base_y = h - s(2, dpi);
    let top = (cy.round() as i32).min(base_y - 1).max(0);
    let cap = (base_y - top).max(1);
    match style {
        "bars" => {
            let total = ((w as f32 * 0.5).round() as i32).max(BANDS as i32);
            let slot = (total / BANDS as i32).max(2);
            let gap = s(2, dpi).max(1).min(slot - 1);
            let bw = (slot - gap).max(1);
            let x_start = cx.round() as i32 - total / 2;
            for i in 0..BANDS {
                let v = drive.spec[i];
                let hgt = ((0.04 + 0.80 * (v * h_fac(gain)).min(1.25).powf(0.9) * 0.8) * cap as f32)
                    .round()
                    .clamp(2.0, cap as f32) as i32;
                let r = Rect::new(x_start + i as i32 * slot, base_y - hgt, bw, hgt);
                let alpha = (te * (60.0 + 120.0 * v) * a_fac(gain)).round().clamp(0.0, 210.0) as u32;
                g.fill_round(r, (bw as f32 * 0.35).min(3.0), (alpha << 24) | base);
            }
        }
        "radial" => {
            let r0 = r_disc * 1.06;
            for i in 0..72 {
                let th = i as f32 / 72.0 * TAU;
                let v = band_at(&drive.spec, th);
                let r1 = r0 + r_disc * (0.04 + 0.20 * gain * v.powf(0.9));
                let alpha = (te * (70.0 + 150.0 * v) * a_fac(gain)).round().clamp(0.0, 235.0) as u32;
                g.draw_line(
                    (cx + th.cos() * r0).round() as i32,
                    (cy + th.sin() * r0).round() as i32,
                    (cx + th.cos() * r1).round() as i32,
                    (cy + th.sin() * r1).round() as i32,
                    (alpha << 24) | base,
                    (s(2, dpi) as f32).max(1.0),
                );
            }
            let d2 = (r0 * 2.0).round() as i32;
            g.stroke_ellipse(
                Rect::new((cx - r0).round() as i32, (cy - r0).round() as i32, d2, d2),
                (((te * 46.0) as u32) << 24) | base,
                1.0,
            );
        }
        _ => {
            let wave_w = ((w as f32 * 0.5).round() as i32).max(1);
            let spacing = s(9, dpi).max(3);
            let lw = (s(2, dpi) - 1).max(1);
            let n = (wave_w / spacing).clamp(8, 220) as usize;
            let total_w = (n as i32 - 1) * spacing;
            let x0 = cx.round() as i32 - total_w / 2;
            let alpha = (te * 104.0 * a_fac(gain)).round().clamp(0.0, 200.0) as u32;
            let mut rects: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(n);
            for i in 0..n {
                let t01 = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.5 };
                let env = 0.62 + 0.38 * (std::f32::consts::PI * t01).sin().clamp(0.0, 1.0).powf(0.35);
                let v = mirror_band(&drive.spec, t01);
                let hgt = ((0.03 + 0.97 * (v * env).powf(0.85) * h_fac(gain)) * cap as f32)
                    .round()
                    .max(2.0) as i32;
                rects.push((x0 as f32 + i as f32 * spacing as f32, (base_y - hgt) as f32, lw as f32, hgt as f32));
            }
            let st = g.save_state();
            g.clip(Rect::new(x0, top, total_w + lw, cap));
            g.fill_rects(&rects, (alpha << 24) | base);
            g.restore_state(st);
        }
    }
}

/// Geometry (x, y, w, h) of the bottom-bar visualizer rectangles. Pure so it
/// can be tested without a graphics context.
pub fn bar_rects(
    area: Rect,
    drive: &VizDrive,
    style: &str,
    gain: f32,
    playing: bool,
    dpi: u32,
) -> Vec<(f32, f32, f32, f32)> {
    let mut rects = Vec::new();
    bar_rects_into(area, drive, style, gain, playing, dpi, &mut rects);
    rects
}

/// Same geometry as `bar_rects`, but fills a caller-owned buffer. The hot
/// player path reuses a thread-local Vec, so a 60 fps frame does no heap
/// allocation for the visualizer.
pub fn bar_rects_into(
    area: Rect,
    drive: &VizDrive,
    style: &str,
    gain: f32,
    playing: bool,
    dpi: u32,
    rects: &mut Vec<(f32, f32, f32, f32)>,
) {
    let _ = playing;
    rects.clear();
    if area.w <= 0 || area.h <= 0 {
        return;
    }
    let cap = area.h;
    let base_y = area.y + area.h;
    match style {
        "bars" => {
            const COLS: usize = 48;
            let slot = area.w as f32 / COLS as f32;
            let gap = (slot * 0.34).max(1.0);
            let bw = (slot - gap).max(1.0);
            for i in 0..COLS {
                let idx = (i * (BANDS - 1) + 23) / 47;
                let v = drive.spec[idx.min(BANDS - 1)];
                let hgt = (cap as f32 * (0.05 + 0.80 * (v * h_fac(gain)).min(1.25).powf(0.9)))
                    .round()
                    .max(2.0) as i32;
                let x = area.x as f32 + i as f32 * slot + gap * 0.5;
                rects.push((x, (base_y - hgt) as f32, bw, hgt as f32));
            }
        }
        "mirror" => {
            let spacing = s(10, dpi).max(3);
            let lw = (s(2, dpi) - 1).max(1);
            let n = (area.w / spacing).clamp(8, 220) as usize;
            let total_w = (n as i32 - 1) * spacing;
            let x0 = area.x + (area.w - total_w) / 2;
            let mid = area.y + area.h / 2;
            let half_cap = area.h as f32 * 0.5;
            for i in 0..n {
                let t01 = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.5 };
                let env = 0.75 + 0.25 * (std::f32::consts::PI * t01).sin().clamp(0.0, 1.0).powf(0.4);
                let v = mirror_band(&drive.spec, t01);
                let half = ((0.05 + 0.95 * (v * env).clamp(0.0, 1.0).powf(0.8) * h_fac(gain)) * half_cap)
                    .round()
                    .max(1.0);
                rects.push((x0 as f32 + i as f32 * spacing as f32, mid as f32 - half, lw as f32, 2.0 * half));
            }
        }
        _ => {
            let spacing = s(7, dpi).max(3);
            let lw = (dpi as i32 / 96).max(1);
            let n = (area.w / spacing).clamp(8, 220) as usize;
            let total_w = (n as i32 - 1) * spacing;
            let x0 = area.x + (area.w - total_w) / 2;
            for i in 0..n {
                let t01 = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.5 };
                let v = mirror_band(&drive.spec, t01);
                let env = 0.62 + 0.38 * (std::f32::consts::PI * t01).sin().clamp(0.0, 1.0).powf(0.35);
                let shaped = (v * env).clamp(0.0, 1.0).powf(0.72);
                let hgt = ((0.035 + 0.965 * shaped * h_fac(gain)) * cap as f32).round().max(2.0) as i32;
                rects.push((x0 as f32 + i as f32 * spacing as f32, (base_y - hgt) as f32, lw as f32, hgt as f32));
            }
        }
    }
}

/// Bottom bar visualizer (behind the track text and controls).
pub fn paint_bar_viz(
    g: &G,
    area: Rect,
    dpi: u32,
    drive: &VizDrive,
    style: &str,
    gain: f32,
    playing: bool,
) {
    if area.w <= 0 || area.h <= 0 {
        return;
    }
    thread_local! {
        static RECT_BUF: std::cell::RefCell<Vec<(f32, f32, f32, f32)>> =
            std::cell::RefCell::new(Vec::with_capacity(240));
    }
    RECT_BUF.with(|buf| {
        let mut rects = buf.borrow_mut();
        bar_rects_into(area, drive, style, gain, playing, dpi, &mut rects);
        if rects.is_empty() {
            return;
        }
        let base = theme::ACCENT & 0x00FF_FFFF;
        let a_scale = if playing { 1.0 } else { 0.4 };
        let base_alpha = match style {
            "bars" => 88.0,
            _ => 76.0,
        };
        let alpha = (base_alpha * a_fac(gain) * a_scale).round().clamp(0.0, 210.0) as u32;
        let st = g.save_state();
        g.clip(area);
        g.fill_rects(&rects, (alpha << 24) | base);
        g.restore_state(st);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active_drive(level: f32) -> VizDrive {
        let mut spec = [0.0f32; BANDS];
        for (i, v) in spec.iter_mut().enumerate() {
            *v = (level + 0.18 * ((i as f32) * 0.6).sin()).clamp(0.0, 1.0);
        }
        VizDrive { spec, energy: 0.65, pulse: 0.4, t: 0.37, active: true }
    }

    #[test]
    fn strength_maps_percent_to_gain() {
        assert!((strength(0) - 0.25).abs() < 1e-6);
        assert!((strength(60) - 1.0).abs() < 1e-6);
        assert!((strength(100) - 1.5).abs() < 1e-6);
        assert!((strength(250) - 1.5).abs() < 1e-6);
    }

    #[test]
    fn styles_defaults_are_valid_and_distinct() {
        for place in VizPlace::ALL {
            let styles = place.styles();
            assert_eq!(styles.len(), 3);
            for (i, a) in styles.iter().enumerate() {
                assert_eq!(resolve_style(place, a.id), a.id);
                for b in &styles[i + 1..] {
                    assert_ne!(a.id, b.id, "duplicate style id for {place:?}");
                }
                assert!(!a.title.is_empty());
            }
            assert_eq!(resolve_style(place, "bogus"), styles[0].id);
            assert_eq!(place.default_style(), styles[0].id);
        }
        // A style from another place is not valid here.
        assert_eq!(resolve_style(VizPlace::Mini, "wave"), "rays");
        assert_eq!(resolve_style(VizPlace::Player, "rays"), "wave");
        assert_eq!(resolve_style(VizPlace::Bar, "radial"), "wave");
    }

    #[test]
    fn band_at_wraps_and_interpolates() {
        let mut spec = [0.0f32; BANDS];
        spec[0] = 1.0;
        spec[1] = 0.5;
        assert!((band_at(&spec, 0.0) - 1.0).abs() < 1e-5);
        let step = TAU / BANDS as f32;
        assert!((band_at(&spec, step * 0.5) - 0.75).abs() < 1e-5);
        assert!((band_at(&spec, TAU) - 1.0).abs() < 1e-5, "TAU must wrap back to band 0");
        // Half a step below zero wraps between band 23 (0) and band 0 (0.75 is
        // the midpoint only when band 23 matches; here it is 0, so 0.5).
        assert!((band_at(&spec, -step * 0.5) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn mirror_band_centers_bass() {
        let mut spec = [0.0f32; BANDS];
        spec[0] = 1.0;
        spec[BANDS - 1] = 0.2;
        assert!((mirror_band(&spec, 0.5) - 1.0).abs() < 1e-5);
        assert!((mirror_band(&spec, 0.0) - 0.2).abs() < 1e-5);
        assert!((mirror_band(&spec, 1.0) - 0.2).abs() < 1e-5);
    }

    #[test]
    fn auto_normalises_quiet_and_loud_spectrum() {
        // Quiet music: raw levels are only 0.25, yet the driver reaches full scale.
        let mut quiet = VizAuto::default();
        let raw_quiet = Some([0.25f32; BANDS]);
        let mut d = VizDrive::default();
        for i in 0..30 {
            d = quiet.tick(16.0, raw_quiet, 1_000 + i * 16);
        }
        assert!(d.active);
        assert!(d.spec[0] > 0.7, "quiet spectrum must be normalised, got {}", d.spec[0]);
        assert!(d.energy > 0.7);
        // Loud music normalises as well.
        let mut loud = VizAuto::default();
        let raw_loud = Some([0.7f32; BANDS]);
        let mut dl = VizDrive::default();
        for i in 0..30 {
            dl = loud.tick(16.0, raw_loud, 1_000 + i * 16);
        }
        assert!(dl.active && dl.spec[0] > 0.7, "loud spec {}", dl.spec[0]);
        // Silence decays to inactive and zero.
        let mut dd = dl;
        for i in 0..40 {
            dd = loud.tick(16.0, None, 2_000 + i * 16);
        }
        assert!(!dd.active, "must fade out without sound");
        assert!(dd.spec.iter().all(|v| *v == 0.0));
        assert_eq!(dd.energy, 0.0);
    }

    #[test]
    fn quiet_spectrum_still_reaches_full_scale() {
        for &raw in &[0.25f32, 0.7] {
            let mut auto = VizAuto::default();
            let mut d = VizDrive::default();
            for i in 0..30 {
                d = auto.tick(16.0, Some([raw; BANDS]), 1_000 + i * 16);
            }
            assert!(d.active, "raw {raw} must be active");
            assert!(d.spec[0] > 0.7, "raw {raw} normalised spec {}", d.spec[0]);
        }
    }

    #[test]
    fn loud_then_silence_decays_quickly() {
        let mut auto = VizAuto::default();
        let mut d = VizDrive::default();
        for i in 0..10 {
            d = auto.tick(16.0, Some([0.8; BANDS]), 1_000 + i * 16);
        }
        assert!(d.active);
        for i in 0..25 {
            d = auto.tick(16.0, Some([0.0; BANDS]), 2_000 + i * 16);
        }
        assert!(!d.active, "must fade to inactive within ~0.4 s, energy {}", d.energy);
        assert!(d.spec.iter().all(|v| *v < 0.05), "spec did not decay: {:?}", d.spec);
    }

    #[test]
    fn peak_decays_so_next_quiet_part_is_visible() {
        let mut auto = VizAuto::default();
        let mut d = VizDrive::default();
        for i in 0..10 {
            d = auto.tick(16.0, Some([0.9; BANDS]), 1_000 + i * 16);
        }
        for i in 0..20 {
            d = auto.tick(16.0, Some([0.25; BANDS]), 2_000 + i * 16);
        }
        assert!(d.spec[0] > 0.35, "quiet passage after loud one is hidden: {}", d.spec[0]);
    }

    #[test]
    fn pulse_grows_on_onset() {
        let mut auto = VizAuto::default();
        auto.tick(16.0, None, 1_000);
        // Let the pulse from the first sound decay on a steady quiet bed.
        for i in 0..20 {
            auto.tick(16.0, Some([0.05; BANDS]), 1_016 + i * 16);
        }
        let d1 = auto.tick(16.0, Some([0.05; BANDS]), 1_500);
        let p1 = d1.pulse;
        let mut raw = [0.0f32; BANDS];
        raw[0..6].fill(0.9);
        let d2 = auto.tick(16.0, Some(raw), 1_516);
        assert!(d2.pulse > p1, "bass attack must raise pulse: {} vs {}", d2.pulse, p1);
        assert!(d2.pulse > 0.5, "strong onset gives a clear pulse: {}", d2.pulse);
    }

    #[test]
    fn mini_visualizer_does_not_move_without_sound() {
        let drive = VizDrive::default();
        for style in ["rays", "rings", "bars"] {
            for i in 0..48 {
                let dx = -110.0 + (i % 12) as f32 * 20.0;
                let dy = -110.0 + (i / 12) as f32 * 20.0;
                assert_eq!(mini_visualizer_alpha(dx, dy, 236.0, &drive, style, 1.0), 0.0);
            }
        }
    }

    #[test]
    fn mini_visualizer_strength_changes_alpha() {
        let drive = active_drive(0.45);
        for style in ["rays", "rings", "bars"] {
            let mut low = 0.0f32;
            let mut high = 0.0f32;
            for yy in (-110..=110).step_by(5) {
                for xx in (-110..=110).step_by(5) {
                    let dx = xx as f32;
                    let dy = yy as f32;
                    low += mini_visualizer_alpha(dx, dy, 236.0, &drive, style, strength(0));
                    high += mini_visualizer_alpha(dx, dy, 236.0, &drive, style, strength(100));
                }
            }
            assert!(high > low * 1.15, "{style}: strength 100% ({high}) must be visibly stronger than 0% ({low})");
        }
    }

    #[test]
    fn mini_styles_differ() {
        let drive = active_drive(0.5);
        let grid = |style: &str| -> Vec<i32> {
            let mut out = Vec::new();
            for yy in (-100..=100).step_by(8) {
                for xx in (-100..=100).step_by(8) {
                    out.push(
                        mini_visualizer_alpha(xx as f32, yy as f32, 236.0, &drive, style, 1.0).round() as i32,
                    );
                }
            }
            out
        };
        let rays = grid("rays");
        let rings = grid("rings");
        let bars = grid("bars");
        assert_ne!(rays, rings);
        assert_ne!(rays, bars);
        assert_ne!(rings, bars);
        assert!(rays.iter().any(|v| *v > 0));
        assert!(rings.iter().any(|v| *v > 0));
        assert!(bars.iter().any(|v| *v > 0));
    }

    #[test]
    fn bar_viz_rects_grow_with_strength() {
        let drive = active_drive(0.5);
        let area = Rect::new(300, 700, 600, 40);
        let total = |rects: &[(f32, f32, f32, f32)]| rects.iter().map(|r| r.3).sum::<f32>();
        let mut shapes = Vec::new();
        for style in ["wave", "bars", "mirror"] {
            let low = bar_rects(area, &drive, style, strength(0), true, 96);
            let high = bar_rects(area, &drive, style, strength(100), true, 96);
            assert!(!low.is_empty());
            assert_eq!(low.len(), high.len());
            assert!(
                total(&high) > total(&low) * 1.1,
                "{style}: strength must increase heights: {} vs {}",
                total(&high),
                total(&low)
            );
            let first = (high[0].0.round() as i32, high[0].2.round() as i32);
            shapes.push((style, high.len(), first));
        }
        assert_ne!(shapes[0].1, shapes[1].1, "wave has thin lines, bars has 48 columns");
        assert_ne!(shapes[0].1, shapes[2].1, "wave vs mirror sample counts differ");
        assert_eq!(shapes[1].1, 48);
        // Zero area yields nothing.
        assert!(bar_rects(Rect::new(0, 0, 0, 10), &drive, "wave", 1.0, true, 96).is_empty());
    }

    #[test]
    fn bar_rects_into_does_not_allocate() {
        let drive = active_drive(0.6);
        let area = Rect::new(300, 700, 600, 40);
        let mut out = Vec::with_capacity(512);
        for style in ["wave", "bars", "mirror"] {
            bar_rects_into(area, &drive, style, 1.0, true, 96, &mut out);
            let cap = out.capacity();
            crate::reset_alloc_count();
            for _ in 0..4 {
                bar_rects_into(area, &drive, style, 1.0, true, 96, &mut out);
            }
            let n = crate::alloc_count();
            assert_eq!(n, 0, "bar_rects_into({style}) allocated {n} times");
            assert!(out.capacity() <= cap);
        }
    }

    #[test]
    #[ignore]
    fn perf_bar_rects() {
        let drive = active_drive(0.6);
        let area = Rect::new(300, 700, 600, 40);
        let mut out = Vec::with_capacity(512);
        bar_rects_into(area, &drive, "wave", 1.0, true, 96, &mut out);
        let t = std::time::Instant::now();
        const N: u32 = 1000;
        for _ in 0..N {
            bar_rects_into(area, &drive, "wave", 1.0, true, 96, &mut out);
        }
        let us = t.elapsed().as_secs_f64() * 1e6 / N as f64;
        println!("bench_bar_rects: {us:.2} us/call ({} rects)", out.len());
        assert!(us < 200.0, "bar_rects_into regressed: {us:.2} us");
    }
}
