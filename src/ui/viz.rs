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
pub const STRENGTH_MIN: i16 = -100;
pub const STRENGTH_MAX: i16 = 100;
pub const STRENGTH_DEFAULT: i16 = 0;
pub const STRENGTH_STEP: i16 = 5;

/// Вспомогательные оттенки палитры визуализатора (рядом с мягким ACCENT).
pub(crate) const WARM: u32 = 0xFFFFD2A6;
pub(crate) const COOL: u32 = 0xFF9FB4FF;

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

pub const MINI_STYLES: [VizStyleDef; 6] = [
    VizStyleDef { id: "aurora", title: "Аврора" },
    VizStyleDef { id: "pulse", title: "Пульс" },
    VizStyleDef { id: "bloom", title: "Цветок" },
    VizStyleDef { id: "ring", title: "Кольцо" },
    VizStyleDef { id: "dust", title: "Пыль" },
    VizStyleDef { id: "wave", title: "Волна" },
];
pub const PLAYER_STYLES: [VizStyleDef; 6] = [
    VizStyleDef { id: "aurora", title: "Аврора" },
    VizStyleDef { id: "halo", title: "Гало" },
    VizStyleDef { id: "tunnel", title: "Туннель" },
    VizStyleDef { id: "orbit", title: "Орбита" },
    VizStyleDef { id: "spectrum", title: "Спектр" },
    VizStyleDef { id: "sunburst", title: "Лучи" },
];
pub const BAR_STYLES: [VizStyleDef; 6] = [
    VizStyleDef { id: "ribbon", title: "Лента" },
    VizStyleDef { id: "wave", title: "Волна" },
    VizStyleDef { id: "bars", title: "Столбики" },
    VizStyleDef { id: "mirror", title: "Зеркало" },
    VizStyleDef { id: "blocks", title: "Блоки" },
    VizStyleDef { id: "dots", title: "Точки" },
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

/// −100 % → 0.15, 0 % → 1.0, +100 % → 2.0 (линейно на каждой половине).
pub fn strength(level: i16) -> f32 {
    let l = level.clamp(STRENGTH_MIN, STRENGTH_MAX) as f32 / 100.0;
    if l >= 0.0 { 1.0 + l } else { 1.0 + 0.85 * l }
}

/// Надпись для UI: «0%», «+35%», «-40%» (ASCII-минус, чтобы не зависеть от шрифта).
pub fn strength_label(level: i16) -> String {
    let l = level.clamp(STRENGTH_MIN, STRENGTH_MAX);
    if l == 0 {
        "0%".to_string()
    } else if l > 0 {
        format!("+{l}%")
    } else {
        format!("{l}%")
    }
}

/// Миграция старых настроек: старый pct 0..100 (60 = 1.0) → новый уровень −100..100.
pub fn migrate_strength(old_pct: u8) -> i16 {
    let old = old_pct.min(100) as f32 / 100.0;
    let g = 0.25 + 1.25 * old;
    let lvl = if g >= 1.0 { (g - 1.0) * 100.0 } else { (g - 1.0) / 0.85 * 100.0 };
    (((lvl / 5.0).round() as i16) * 5).clamp(STRENGTH_MIN, STRENGTH_MAX)
}

/// Высота фигур: прямо пропорциональна gain (0.15..2.0).
fn h_fac(gain: f32) -> f32 {
    gain.clamp(0.12, 2.0)
}

/// Яркость: 0.15..2.0 → 0.36..1.5.
fn a_fac(gain: f32) -> f32 {
    (0.25 + 0.75 * gain).clamp(0.15, 1.5)
}

/// Смешать RGB-цвета (альфа отбрасывается).
fn rgb_mix(a: u32, b: u32, t: f32) -> u32 {
    theme::mix(0xFF00_0000 | (a & 0x00FF_FFFF), 0xFF00_0000 | (b & 0x00FF_FFFF), t) & 0x00FF_FFFF
}

/// ARGB из яркости (0..1) и RGB.
fn argb(alpha: f32, rgb: u32) -> u32 {
    ((alpha.clamp(0.0, 1.0) * 255.0).round() as u32) << 24 | (rgb & 0x00FF_FFFF)
}

/// Усреднение полос spec[a..b] (0..1).
fn band_avg(spec: &[f32; BANDS], a: usize, b: usize) -> f32 {
    let a = a.min(BANDS);
    let b = b.min(BANDS).max(a);
    if b == a {
        return 0.0;
    }
    spec[a..b].iter().sum::<f32>() / (b - a) as f32
}

/// Детерминированный хеш 0..1 (для частиц — без rand и состояния).
fn hash01(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x & 0x00FF_FFFF) as f32 / 16_777_215.0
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
        "pulse" => {
            for i in 0..4usize {
                let f = i as f32;
                let breathe = 1.0
                    + (0.10 + 0.05 * f) * gain * (energy - 0.30)
                    + if i % 2 == 0 { 0.02 * pulse } else { -0.02 * pulse };
                let rim = sz * (0.155 + 0.095 * f) * breathe;
                let sigma = (sz * (0.012 + 0.006 * f) * (0.7 + 0.3 * gain.min(1.5))).max(1.5);
                let ai = (95.0 + 120.0 * energy) * (1.0 - 0.16 * f) * a_fac(gain) * (1.0 + 0.30 * pulse);
                a += ai * (-(d - rim) * (d - rim) / (2.0 * sigma * sigma)).exp();
            }
            if d < sz * 0.30 {
                let k = 1.0 - d / (sz * 0.30);
                a += (0.10 + 0.16 * energy + 0.08 * pulse) * 255.0 * gain.min(1.3) * k * k;
            }
        }
        "bloom" => {
            let v = band_at(spec, theta);
            let lobe = (0.5 + 0.5 * (6.0 * theta).cos()).powf(2.6);
            let rmax = sz
                * (0.13
                    + 0.34 * (0.30 + 0.70 * v) * lobe * (0.60 + 0.40 * gain.min(1.6))
                    + 0.03 * pulse);
            if d < rmax {
                let edge = smooth01((rmax - d) / (sz * 0.035));
                let fill = 0.25 + 0.75 * (d / rmax.max(1.0));
                a += (60.0 + 150.0 * v) * a_fac(gain) * edge * (0.35 + 0.65 * fill);
            }
            if d < sz * 0.07 {
                a += 90.0 * energy * (1.0 - d / (sz * 0.07));
            }
        }
        "ring" => {
            const N: usize = 48;
            let r0 = sz * 0.30;
            let slot = TAU / N as f32;
            let ang = theta.rem_euclid(TAU);
            let frac = ang / slot;
            let bi = (frac.floor() as usize) % N;
            let within = frac.fract();
            let bi_spec = (bi * (BANDS - 1) + (N - 1) / 2) / (N - 1);
            let v = spec[bi_spec.min(BANDS - 1)];
            let len = sz * (0.025 + 0.155 * ((v * gain).min(1.6)).powf(0.85) * 0.75);
            if d >= r0 && d <= r0 + len && (within - 0.5).abs() <= 0.31 {
                let t_end = smooth01((r0 + len - d) / (sz * 0.018));
                a += (125.0 + 115.0 * v) * a_fac(gain) * t_end * (1.0 + 0.10 * pulse);
            }
            let rw = (sz * 0.006).max(1.0);
            a += 42.0 * a_fac(gain) * (-(d - r0) * (d - r0) / (2.0 * rw * rw)).exp();
        }
        "dust" => {
            const NP: usize = 20;
            for p in 0..NP {
                let h1 = hash01((p as u32).wrapping_mul(2_654_435_761).wrapping_add(17));
                let h2 = hash01((p as u32).wrapping_mul(40_503).wrapping_add(91));
                let h3 = hash01((p as u32).wrapping_mul(7_919).wrapping_add(5));
                let orb = sz
                    * (0.10 + 0.36 * h2)
                    * (1.0 + 0.10 * gain * (energy - 0.35) * (0.4 + 0.6 * h3));
                let speed = (0.12 + 0.30 * h3) * if p % 2 == 0 { 1.0 } else { -0.55 };
                let ang = h1 * TAU + t * speed;
                let px = orb * ang.cos();
                let py = orb * ang.sin();
                let pad = sz * 0.07;
                if (dx - px).abs() > pad || (dy - py).abs() > pad {
                    continue;
                }
                let twinkle = 0.55 + 0.45 * (t * (1.4 + 2.0 * h3) + p as f32 * 1.9).sin();
                let vb = band_at(spec, ang);
                let sigma = sz * (0.008 + 0.010 * h1) * (0.85 + 0.25 * energy);
                let ddx = dx - px;
                let ddy = dy - py;
                let amp = (70.0 + 170.0 * vb)
                    * twinkle
                    * (0.35 + 0.65 * energy)
                    * a_fac(gain)
                    * (1.0 + 0.35 * pulse);
                a += amp * (-(ddx * ddx + ddy * ddy) / (2.0 * sigma * sigma)).exp();
            }
        }
        "wave" => {
            let xn = dx / sz + 0.5;
            let yn = dy / sz;
            let env = (std::f32::consts::PI * xn).sin().clamp(0.0, 1.0).powf(0.5);
            let v = mirror_band(spec, xn);
            let amp = sz * (0.035 + 0.11 * v * gain.clamp(0.1, 1.8)) * (0.35 + 0.65 * env);
            let ph = t * 2.0 + xn * (14.0 + 18.0 * v) + 1.0;
            let y1 = amp / sz * ph.sin();
            let sigma = 0.014 + 0.006 * v;
            let ed = -(yn - y1) * (yn - y1) / (2.0 * sigma * sigma);
            let ed2 = -(yn + y1) * (yn + y1) / (2.0 * sigma * sigma * 1.6);
            a += (150.0 + 95.0 * v) * a_fac(gain) * ed.exp();
            a += 95.0 * a_fac(gain) * ed2.exp();
        }
        _ => {
            // "aurora" (и любой неизвестный id): 4 световые ленты.
            let xn = dx / sz + 0.5;
            let yn = dy / sz;
            for k in 0..4usize {
                let e = band_avg(spec, k * 6, k * 6 + 6);
                let f = k as f32;
                let x = xn - 0.5;
                let base_y = (f - 1.5) * 0.13;
                let slope = (f - 1.5) * -0.10;
                let amp = 0.050 + 0.030 * e * gain;
                let ph = t * (0.55 + 0.17 * f) + f * 1.7 + xn * (TAU * (0.85 + 0.22 * f)) + slope * 6.0;
                let yk = base_y + slope * x + (e - 0.35) * 0.16 * gain + amp * (ph.sin() + 0.35 * (ph * 2.03 + f).sin());
                let dyk = yn - yk;
                let sigma = 0.020 + 0.020 * e;
                let g = (-(dyk * dyk) / (2.0 * sigma * sigma)).exp();
                let fade_x = smooth01(0.5 - (xn - 0.5).abs() * 1.35 + 0.15);
                let shim = 0.55 + 0.45 * (0.5 + 0.5 * (t * 0.8 + f * 2.1).sin());
                let al = (105.0 + 115.0 * e) * (1.0 + 0.22 * pulse) * a_fac(gain) * (0.55 + 0.45 * f / 3.0);
                a += al * g * fade_x * shim;
            }
            let dn = d / sz;
            a += (0.05 + 0.08 * energy) * 255.0 * gain.min(1.2) * (-dn * dn * 9.0).exp();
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
    if !drive.active {
        return;
    }
    let base = theme::ACCENT & 0x00FF_FFFF;
    let state = g.save_state();
    g.clip(Rect::new(0, 0, w, h));
    let circle = |r: f32| -> Rect {
        let d = (r * 2.0).round().max(2.0) as i32;
        Rect::new((cx - r).round() as i32, (cy - r).round() as i32, d, d)
    };
    let t = drive.t;
    let spec = &drive.spec;
    let energy = drive.energy;
    let pulse = drive.pulse;
    match style {
        "halo" => {
            let r0 = r_disc * 1.08;
            for i in 0..4 {
                let f = i as f32;
                let rr = r0
                    * (1.0 + 0.055 * f)
                    * (1.0 + 0.020 * gain * energy * (0.6 + 0.2 * f) + 0.012 * pulse);
                let al = te * (22.0 + 26.0 * energy) * (1.0 - 0.18 * f);
                g.stroke_ellipse(
                    circle(rr),
                    argb(al * a_fac(gain), rgb_mix(base, WARM, f / 3.0)),
                    s(2, dpi).max(1) as f32,
                );
            }
            let n = 120usize;
            for i in 0..n {
                let th = i as f32 / n as f32 * TAU - std::f32::consts::FRAC_PI_2;
                let v = band_at(spec, th);
                let ra = r0 * (1.0 + 0.010 * energy);
                let rb = ra
                    + r_disc
                        * (0.020
                            + 0.16
                                * (v * gain).clamp(0.0, 1.5).powf(0.9)
                                * (1.0 + 0.06 * pulse));
                let a = te * (46.0 + 165.0 * v) * a_fac(gain);
                let col = if i % 2 == 0 { rgb_mix(base, WARM, 0.35) } else { base };
                let (c, sn) = (th.cos(), th.sin());
                g.draw_line(
                    (cx + c * ra).round() as i32,
                    (cy + sn * ra).round() as i32,
                    (cx + c * rb).round() as i32,
                    (cy + sn * rb).round() as i32,
                    argb(a, col),
                    s(2, dpi).max(1) as f32,
                );
            }
        }
        "tunnel" => {
            let inner = r_disc * 1.12;
            let outer = (w.max(h) as f32) * 0.62;
            let speed = 0.16 + 0.10 * (gain * energy).clamp(0.0, 2.0);
            for i in 0..9 {
                let p = (t * speed + i as f32 / 9.0).fract();
                let rr = inner + (outer - inner) * p * p;
                let al = te * 120.0 * (1.0 - p).powf(1.6) * (0.35 + 0.65 * energy) * a_fac(gain).min(1.2);
                let col = rgb_mix(base, WARM, 1.0 - p);
                g.stroke_ellipse(
                    circle(rr),
                    argb(al, col),
                    s(2, dpi).max(1) as f32 + p * 1.5,
                );
            }
            for i in 0..24 {
                let th = i as f32 / 24.0 * TAU + 0.13;
                let v = band_at(spec, th);
                let p = (t * 0.9 + i as f32 * 0.618).fract();
                let r1 = inner + (outer - inner) * p;
                let len = r_disc * (0.08 + 0.22 * v * gain.clamp(0.2, 1.6)) * p;
                let r2 = (r1 + len).min(outer);
                let a = te * 60.0 * v * (1.0 - p) * a_fac(gain);
                let (c, sn) = (th.cos(), th.sin());
                g.draw_line(
                    (cx + c * r1).round() as i32,
                    (cy + sn * r1).round() as i32,
                    (cx + c * r2).round() as i32,
                    (cy + sn * r2).round() as i32,
                    argb(a, WARM),
                    s(2, dpi).max(1) as f32,
                );
            }
        }
        "orbit" => {
            let squash = 0.52f32;
            for ring in 0..3 {
                let f = ring as f32;
                let r_or = r_disc * (1.42 + 0.42 * f);
                let er = Rect::new(
                    (cx - r_or).round() as i32,
                    (cy - r_or * squash).round() as i32,
                    (r_or * 2.0).round() as i32,
                    (r_or * 2.0 * squash).round() as i32,
                );
                g.stroke_ellipse(
                    er,
                    argb(
                        te * (18.0 + 10.0 * f) * a_fac(gain),
                        rgb_mix(base, COOL, 0.4 + 0.2 * f),
                    ),
                    1.0,
                );
                let n = 10 + ring * 4;
                let w_ang = (0.24 - 0.05 * f) * if ring == 1 { -0.7 } else { 1.0 };
                for j in 0..n {
                    let h = hash01((ring as u32 * 97 + j as u32 * 13 + 7).wrapping_mul(2_654_435_761));
                    let th = h * TAU + t * w_ang * (0.85 + 0.3 * h);
                    let rr = r_or * (1.0 + 0.03 * (energy - 0.3) * gain);
                    let px = cx + rr * th.cos();
                    let py = cy + rr * squash * th.sin();
                    let depth = 0.5 + 0.5 * th.sin();
                    let v = band_at(spec, th);
                    let size = s(2, dpi) as f32
                        * (0.8 + 1.6 * depth)
                        * (0.7 + 0.6 * v * gain.clamp(0.3, 1.5))
                        + pulse * 1.5 * depth;
                    let r = size.round().max(1.0) as i32;
                    let col = rgb_mix(base, WARM, depth);
                    let a = te * (55.0 + 170.0 * v) * (0.45 + 0.55 * depth) * a_fac(gain);
                    g.fill_ellipse(
                        Rect::new(
                            (px - 2.0 * r as f32).round() as i32,
                            (py - 2.0 * r as f32).round() as i32,
                            4 * r,
                            4 * r,
                        ),
                        argb(a * 0.22, col),
                    );
                    g.fill_ellipse(
                        Rect::new(
                            (px - r as f32).round() as i32,
                            (py - r as f32).round() as i32,
                            2 * r,
                            2 * r,
                        ),
                        argb(a, col),
                    );
                }
            }
        }
        "spectrum" => {
            let r0 = r_disc * 1.065;
            let n = 72usize;
            let lw = s(3, dpi).max(2) as f32;
            for i in 0..n {
                let th = i as f32 / n as f32 * TAU - std::f32::consts::FRAC_PI_2;
                let v = band_at(spec, th);
                let len = r_disc
                    * (0.035
                        + 0.26
                            * (v * gain).clamp(0.0, 1.6).powf(0.92)
                            * (1.0 + 0.08 * pulse));
                let rm = r0 + len * 0.55;
                let rt = r0 + len;
                let a1 = te * (90.0 + 150.0 * v) * a_fac(gain);
                let (c, sn) = (th.cos(), th.sin());
                g.draw_line(
                    (cx + c * r0).round() as i32,
                    (cy + sn * r0).round() as i32,
                    (cx + c * rm).round() as i32,
                    (cy + sn * rm).round() as i32,
                    argb(a1 * 0.85, base),
                    lw,
                );
                g.draw_line(
                    (cx + c * rm).round() as i32,
                    (cy + sn * rm).round() as i32,
                    (cx + c * rt).round() as i32,
                    (cy + sn * rt).round() as i32,
                    argb(a1, rgb_mix(base, WARM, 0.75)),
                    s(2, dpi).max(1) as f32,
                );
            }
            g.stroke_ellipse(circle(r0), argb(te * 55.0 * a_fac(gain), base), s(2, dpi).max(1) as f32);
            for i in 0..2 {
                let rr = r0 * (1.16 + 0.10 * i as f32) * (1.0 + 0.025 * gain * energy);
                g.stroke_ellipse(
                    circle(rr),
                    argb(
                        te * (18.0 + 14.0 * energy) * a_fac(gain),
                        rgb_mix(base, WARM, 0.5),
                    ),
                    1.0,
                );
            }
        }
        "sunburst" => {
            let rot = t * 0.06;
            let n = 48usize;
            for i in 0..n {
                let th = i as f32 / n as f32 * TAU + rot;
                let v = band_at(spec, th);
                let r_base = r_disc * (1.10 + 0.02 * (i % 2) as f32);
                let len = r_disc
                    * (0.10
                        + 0.85
                            * (0.12 + 0.88 * v)
                            * (0.35 + 0.65 * gain.min(1.8))
                            * (0.55 + 0.45 * energy));
                let half = (TAU / n as f32) * (0.16 + 0.10 * v);
                let r_tip = r_base + len;
                let p = |r: f32, a: f32| -> (i32, i32) {
                    (
                        (cx + r * a.cos()).round() as i32,
                        (cy + r * a.sin()).round() as i32,
                    )
                };
                let col = if i % 2 == 0 { base } else { rgb_mix(base, WARM, 0.6) };
                let a = te * (18.0 + 58.0 * v) * a_fac(gain) * (0.6 + 0.4 * energy);
                if a >= 2.0 {
                    g.fill_poly(
                        &[p(r_base, th - half), p(r_tip, th), p(r_base, th + half)],
                        argb(a, col),
                    );
                }
            }
            g.stroke_ellipse(
                circle(r_disc * 1.10),
                argb(te * (26.0 + 20.0 * energy) * a_fac(gain), rgb_mix(base, WARM, 0.4)),
                1.5,
            );
        }
        _ => {
            // "aurora": 4 слоя мягких цветных волн-«сияний» до низа окна.
            let n = ((w as f32 / s(28, dpi) as f32).round() as i32).clamp(16, 64) as usize;
            let cols = [COOL, base, WARM, rgb_mix(base, 0xFFFF_FFFF, 0.35)];
            let alphas = [0.10, 0.12, 0.10, 0.08];
            let mut pts: Vec<(i32, i32)> = Vec::with_capacity(n + 2);
            for l in 0..4usize {
                let f = l as f32;
                let e = band_avg(spec, l * 6, l * 6 + 6);
                pts.clear();
                for i in 0..n {
                    let xn = i as f32 / (n - 1) as f32;
                    let ph = t * (0.22 + 0.14 * f) + f * 1.9 + xn * TAU * (0.7 + 0.25 * f);
                    let amp = r_disc
                        * (0.18 + 0.12 * f)
                        * (0.35 + 0.65 * e)
                        * (0.5 + 0.5 * gain.clamp(0.1, 1.8));
                    let y = cy
                        + r_disc * (0.05 + 0.30 * f)
                        + (e - 0.35) * r_disc * 0.25 * gain
                        + amp * ph.sin()
                        + amp * 0.30 * (ph * 2.1 + f).sin();
                    pts.push(((xn * w as f32).round() as i32, y.round() as i32));
                }
                pts.push((w, h));
                pts.push((0, h));
                g.fill_poly(&pts, argb(te * alphas[l] * a_fac(gain), cols[l]));
            }
        }
    }
    g.restore_state(state);
}

/// Замкнутый полигон «ленты»: верхняя кромка слева→направо, нижняя — обратно.
pub fn bar_ribbon_points(area: Rect, drive: &VizDrive, gain: f32, dpi: u32) -> Vec<(i32, i32)> {
    let mut pts = Vec::new();
    ribbon_points_into(area, drive, gain, dpi, &mut pts);
    pts
}

fn ribbon_points_into(
    area: Rect,
    drive: &VizDrive,
    gain: f32,
    dpi: u32,
    pts: &mut Vec<(i32, i32)>,
) {
    pts.clear();
    if area.w <= 0 || area.h <= 0 {
        return;
    }
    let step = s(10, dpi).max(4);
    let n = (area.w / step).clamp(8, 160) as usize;
    let mid = area.y as f32 + area.h as f32 * 0.5;
    let half_h = area.h as f32 * 0.5;
    let cap = h_fac(gain).min(1.9);
    for i in 0..n {
        let xn = i as f32 / (n - 1) as f32;
        let env = 0.70 + 0.30 * (std::f32::consts::PI * xn).sin().clamp(0.0, 1.0).powf(0.4);
        let v = mirror_band(&drive.spec, xn);
        let h = (0.05 + 0.92 * (v * env).clamp(0.0, 1.0).powf(0.78) * cap).min(1.0) * half_h;
        let x = area.x as f32 + xn * (area.w - 1) as f32;
        pts.push((x.round() as i32, (mid - h).round() as i32));
    }
    for i in (0..n).rev() {
        let xn = i as f32 / (n - 1) as f32;
        let env = 0.70 + 0.30 * (std::f32::consts::PI * xn).sin().clamp(0.0, 1.0).powf(0.4);
        let v = mirror_band(&drive.spec, xn);
        let h = (0.05 + 0.92 * (v * env).clamp(0.0, 1.0).powf(0.78) * cap).min(1.0) * half_h;
        let x = area.x as f32 + xn * (area.w - 1) as f32;
        pts.push((x.round() as i32, (mid + h * 0.92).round() as i32));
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
        "ribbon" => {
            let step = s(10, dpi).max(4);
            let n = (area.w / step).clamp(8, 160) as usize;
            let mid = area.y as f32 + area.h as f32 * 0.5;
            let half_h = area.h as f32 * 0.5;
            let hcap = h_fac(gain).min(1.9);
            for i in 0..n {
                let xn = i as f32 / (n - 1) as f32;
                let env = 0.70 + 0.30 * (std::f32::consts::PI * xn).sin().clamp(0.0, 1.0).powf(0.4);
                let v = mirror_band(&drive.spec, xn);
                let h = (0.05 + 0.92 * (v * env).clamp(0.0, 1.0).powf(0.78) * hcap).min(1.0) * half_h;
                let x = area.x as f32 + xn * (area.w - 1) as f32;
                rects.push((x.round(), (mid - h - 1.0).round(), step as f32, 2.0));
            }
        }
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
        "blocks" => {
            const COLS: usize = 48;
            const ROWS: usize = 6;
            let slot = area.w as f32 / COLS as f32;
            let gap = (slot * 0.28).max(1.0);
            let bw = (slot - gap).max(1.0);
            let cell_h = area.h as f32 / ROWS as f32;
            let row_gap = s(2, dpi).max(1) as f32 * 0.5;
            for i in 0..COLS {
                let idx = (i * (BANDS - 1)) / (COLS - 1);
                let v = (drive.spec[idx.min(BANDS - 1)] * h_fac(gain)).clamp(0.0, 1.0);
                let lit = ((v * ROWS as f32).ceil() as usize).min(ROWS);
                for r in 0..lit {
                    let y = base_y as f32 - (r + 1) as f32 * cell_h + row_gap;
                    rects.push((
                        area.x as f32 + i as f32 * slot + gap * 0.5,
                        y,
                        bw,
                        (cell_h - row_gap * 2.0).max(1.0),
                    ));
                }
            }
        }
        "dots" => {
            const COLS: usize = 48;
            const ROWS: usize = 5;
            let slot = area.w as f32 / COLS as f32;
            let row_h = area.h as f32 / ROWS as f32;
            let dot = (slot * 0.50).min(row_h * 0.55).max(1.0);
            for i in 0..COLS {
                let idx = (i * (BANDS - 1)) / (COLS - 1);
                let v = (drive.spec[idx.min(BANDS - 1)] * h_fac(gain)).clamp(0.0, 1.0);
                let lit = ((v * ROWS as f32).ceil() as usize).min(ROWS);
                let cx = area.x as f32 + (i as f32 + 0.5) * slot;
                for r in 0..lit {
                    let cy = base_y as f32 - (r as f32 + 0.5) * row_h;
                    rects.push((cx - dot * 0.5, cy - dot * 0.5, dot, dot));
                }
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
    if area.w <= 0 || area.h <= 0 || !drive.active {
        return;
    }
    thread_local! {
        static RECT_BUF: std::cell::RefCell<Vec<(f32, f32, f32, f32)>> =
            std::cell::RefCell::new(Vec::with_capacity(512));
        static RIBBON_BUF: std::cell::RefCell<Vec<(i32, i32)>> =
            std::cell::RefCell::new(Vec::with_capacity(340));
    }
    RECT_BUF.with(|buf| {
        let mut rects = buf.borrow_mut();
        if style == "ribbon" {
            RIBBON_BUF.with(|rb| {
                let mut pts = rb.borrow_mut();
                ribbon_points_into(area, drive, gain, dpi, &mut pts);
                if pts.is_empty() {
                    return;
                }
                let base = theme::ACCENT & 0x00FF_FFFF;
                let a_scale = if playing { 1.0 } else { 0.4 };
                let st = g.save_state();
                g.clip(area);
                g.fill_poly(
                    &pts,
                    argb(46.0 * a_fac(gain) * a_scale, rgb_mix(base, WARM, 0.25)),
                );
                bar_rects_into(area, drive, style, gain, playing, dpi, &mut rects);
                if !rects.is_empty() {
                    g.fill_rects(
                        &rects,
                        argb(95.0 * a_fac(gain) * a_scale, rgb_mix(base, WARM, 0.5)),
                    );
                }
                g.restore_state(st);
            });
            return;
        }
        bar_rects_into(area, drive, style, gain, playing, dpi, &mut rects);
        if rects.is_empty() {
            return;
        }
        let base = theme::ACCENT & 0x00FF_FFFF;
        let a_scale = if playing { 1.0 } else { 0.4 };
        let base_alpha = match style {
            "blocks" => 118.0,
            "dots" => 108.0,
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
    fn strength_bipolar_mapping() {
        assert!((strength(-100) - 0.15).abs() < 1e-6);
        assert!((strength(0) - 1.0).abs() < 1e-6);
        assert!((strength(100) - 2.0).abs() < 1e-6);
        assert!((strength(250) - 2.0).abs() < 1e-6);
        assert!((strength(-250) - 0.15).abs() < 1e-6);
        let vals: Vec<f32> = [-100, -50, 0, 50, 100].iter().map(|&l| strength(l)).collect();
        for w in vals.windows(2) {
            assert!(w[1] > w[0], "strength must grow monotonically: {vals:?}");
        }
    }

    #[test]
    fn strength_label_and_migration() {
        assert_eq!(strength_label(0), "0%");
        assert_eq!(strength_label(35), "+35%");
        assert_eq!(strength_label(-40), "-40%");
        assert_eq!(migrate_strength(60), 0);
        assert_eq!(migrate_strength(100), 50);
        assert_eq!(migrate_strength(40), -30);
        assert_eq!(migrate_strength(0), -90);
    }

    #[test]
    fn styles_defaults_are_valid_and_distinct() {
        for place in VizPlace::ALL {
            let styles = place.styles();
            assert_eq!(styles.len(), 6);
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
        assert_eq!(VizPlace::Mini.default_style(), "aurora");
        assert_eq!(VizPlace::Player.default_style(), "aurora");
        assert_eq!(VizPlace::Bar.default_style(), "ribbon");
        assert_eq!(resolve_style(VizPlace::Mini, "rays"), "aurora");
        assert_eq!(resolve_style(VizPlace::Player, "radial"), "aurora");
        assert_eq!(resolve_style(VizPlace::Bar, "radial"), "ribbon");
        assert_eq!(resolve_style(VizPlace::Bar, "mirror"), "mirror");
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
        for style in MINI_STYLES.iter().map(|s| s.id) {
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
        for style in MINI_STYLES.iter().map(|s| s.id) {
            let sum = |gain: f32| -> f32 {
                let mut a = 0.0f32;
                for yy in (-110..=110).step_by(5) {
                    for xx in (-110..=110).step_by(5) {
                        a += mini_visualizer_alpha(xx as f32, yy as f32, 236.0, &drive, style, gain);
                    }
                }
                a
            };
            let low = sum(strength(-100));
            let mid = sum(strength(0));
            let high = sum(strength(100));
            assert!(high > mid * 1.10, "{style}: +100% ({high}) must be visibly stronger than 0% ({mid})");
            assert!(mid > low * 1.10, "{style}: 0% ({mid}) must be visibly stronger than -100% ({low})");
        }
    }

    #[test]
    fn mini_styles_all_differ() {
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
        let grids: Vec<(&str, Vec<i32>)> = MINI_STYLES.iter().map(|s| (s.id, grid(s.id))).collect();
        for (id, g) in &grids {
            assert!(g.iter().any(|v| *v > 0), "mini style {id} is empty");
        }
        for i in 0..grids.len() {
            for j in i + 1..grids.len() {
                assert_ne!(grids[i].1, grids[j].1, "mini styles {} and {} look identical", grids[i].0, grids[j].0);
            }
        }
    }

    #[test]
    fn bar_viz_rects_grow_with_strength() {
        let drive = active_drive(0.5);
        let area = Rect::new(300, 700, 600, 40);
        let total = |rects: &[(f32, f32, f32, f32)]| rects.iter().map(|r| r.3).sum::<f32>();
        let mut shapes = Vec::new();
        for style in ["wave", "bars", "mirror", "blocks", "dots"] {
            let low = bar_rects(area, &drive, style, strength(-100), true, 96);
            let mid = bar_rects(area, &drive, style, strength(0), true, 96);
            let high = bar_rects(area, &drive, style, strength(100), true, 96);
            assert!(!low.is_empty());
            assert!(
                total(&high) > total(&mid) * 1.1,
                "{style}: +100% must increase heights: {} vs {}",
                total(&high),
                total(&mid)
            );
            assert!(
                total(&mid) > total(&low) * 1.1,
                "{style}: 0% must increase heights vs -100%: {} vs {}",
                total(&mid),
                total(&low)
            );
            let first = if mid.is_empty() { (0, 0) } else { (mid[0].0.round() as i32, mid[0].2.round() as i32) };
            shapes.push((style, mid.len(), first));
        }
        assert_ne!(shapes[0].1, shapes[1].1, "wave has thin lines, bars has 48 columns");
        assert_ne!(shapes[0].1, shapes[2].1, "wave vs mirror sample counts differ");
        assert_eq!(shapes[1].1, 48);
        // Zero area yields nothing.
        assert!(bar_rects(Rect::new(0, 0, 0, 10), &drive, "wave", 1.0, true, 96).is_empty());
        assert!(bar_rects(Rect::new(0, 0, 0, 10), &drive, "ribbon", 1.0, true, 96).is_empty());
    }

    #[test]
    fn bar_ribbon_points_grow_and_stay_in_area() {
        let drive = active_drive(0.5);
        let area = Rect::new(300, 700, 600, 40);
        let mid = area.y as f32 + area.h as f32 * 0.5;
        let max_dev = |gain: f32| -> f32 {
            let pts = bar_ribbon_points(area, &drive, gain, 96);
            assert!(pts.len() >= 16 && pts.len() % 2 == 0);
            assert!(pts.iter().all(|&(x, y)| x >= area.x - 1 && x <= area.right() + 1 && y >= area.y - 1 && y <= area.bottom() + 1));
            let n = pts.len() / 2;
            for i in 0..n {
                assert!(pts[i].0 <= pts[i + 1].0 || i + 1 == n, "top edge must go left to right");
                assert_eq!(pts[i].0, pts[pts.len() - 1 - i].0, "bottom edge must mirror x");
                assert!(pts[i].1 <= pts[pts.len() - 1 - i].1, "top edge above bottom");
            }
            pts[..n].iter().map(|&(_, y)| (mid - y as f32).abs()).fold(0.0f32, f32::max)
        };
        let low = max_dev(strength(-100));
        let midv = max_dev(strength(0));
        let high = max_dev(strength(100));
        assert!(high > midv * 1.1, "ribbon height must grow at +100%: {high} vs {midv}");
        assert!(midv > low * 1.1, "ribbon height must shrink at -100%: {midv} vs {low}");
        assert!(low < area.h as f32 * 0.5, "at -100% the ribbon stays calm");
    }

    #[test]
    fn bar_rects_into_does_not_allocate() {
        let drive = active_drive(0.6);
        let area = Rect::new(300, 700, 600, 40);
        let mut out = Vec::with_capacity(512);
        for style in ["ribbon", "wave", "bars", "mirror", "blocks", "dots"] {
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
    fn viz_preview_contact_sheet() {
        use super::super::draw;
        let drive = active_drive(0.55);
        let gain = strength(0);
        let dst = std::path::Path::new("target").join("viz-preview.png");
        if let Some(parent) = dst.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        draw::draw_dib_to_png(1240, 1260, |g| {
            let bg = 0xFF0E0E10u32;
            let card = 0xFF1C1C22u32;
            let text = 0xFFF2F2F5u32;
            let dim = 0xFF9AA0ADu32;
            let title_font = draw::Font::new(17.0, true);
            let small_font = draw::Font::new(12.0, false);
            g.fill_rect(Rect::new(0, 0, 1240, 1260), bg);
            g.text("Мини-плеер (6 скинов)", &title_font, Rect::new(24, 12, 600, 26), text, draw::TextFlags::LEFT | draw::TextFlags::VCENTER);
            let names = ["aurora", "pulse", "bloom", "ring", "dust", "wave"];
            let titles = ["Аврора", "Пульс", "Цветок", "Кольцо", "Пыль", "Волна"];
            let sz = 170i32;
            for (i, &st) in names.iter().enumerate() {
                let x = 24 + i as i32 * 198;
                let y = 48;
                g.fill_round(Rect::new(x, y, sz, sz), 18.0, 0xFF262630);
                g.fill_round(Rect::new(x + 8, y + 8, sz - 16, sz - 16), 14.0, 0xFF3A3A48);
                let cell = 4i32;
                let steps = sz / cell;
                for gy in 0..steps {
                    for gx in 0..steps {
                        let px = gx as f32 * cell as f32 + cell as f32 * 0.5 - sz as f32 * 0.5;
                        let py = gy as f32 * cell as f32 + cell as f32 * 0.5 - sz as f32 * 0.5;
                        let a = mini_visualizer_alpha(px, py, sz as f32, &drive, st, gain);
                        if a >= 4.0 {
                            g.fill_rect(
                                Rect::new(x + gx * cell, y + gy * cell, cell, cell),
                                ((a as u32) << 24) | 0x00FF_FFFF,
                            );
                        }
                    }
                }
                g.text(titles[i], &small_font, Rect::new(x, y + sz + 4, sz, 18), dim, draw::TextFlags::CENTER | draw::TextFlags::VCENTER);
            }
            g.text("Нижняя полоса (6 скинов)", &title_font, Rect::new(24, 266, 600, 26), text, draw::TextFlags::LEFT | draw::TextFlags::VCENTER);
            let bar_names = ["ribbon", "wave", "bars", "mirror", "blocks", "dots"];
            let bar_titles = ["Лента", "Волна", "Столбики", "Зеркало", "Блоки", "Точки"];
            for (i, &st) in bar_names.iter().enumerate() {
                let y = 298 + i as i32 * 58;
                g.fill_round(Rect::new(24, y, 1192, 50), 8.0, card);
                g.text(bar_titles[i], &small_font, Rect::new(34, y + 14, 100, 22), dim, draw::TextFlags::LEFT | draw::TextFlags::VCENTER);
                paint_bar_viz(g, Rect::new(140, y + 5, 1050, 40), 96, &drive, st, gain, true);
            }
            g.text("Проигрыватель / винил (6 скинов)", &title_font, Rect::new(24, 658, 600, 26), text, draw::TextFlags::LEFT | draw::TextFlags::VCENTER);
            let pl_names = ["aurora", "halo", "tunnel", "orbit", "spectrum", "sunburst"];
            let pl_titles = ["Аврора", "Гало", "Туннель", "Орбита", "Спектр", "Лучи"];
            for (i, &st) in pl_names.iter().enumerate() {
                let col = i as i32 % 3;
                let row = i as i32 / 3;
                let x = 24 + col * 402;
                let y = 690 + row * 276;
                let w = 390i32;
                let h = 250i32;
                let st_save = g.save_state();
                g.translate(x as f32, y as f32);
                g.fill_round(Rect::new(0, 0, w, h), 12.0, 0xFF141418);
                let cx = w as f32 * 0.5;
                let cy = h as f32 * 0.5;
                paint_vinyl_viz(g, cx, cy, 78.0, w, h, 96, 1.0, &drive, st, gain);
                g.fill_ellipse(Rect::new((cx - 78.0) as i32, (cy - 78.0) as i32, 156, 156), 0xFF101012);
                g.stroke_ellipse(Rect::new((cx - 78.0) as i32, (cy - 78.0) as i32, 156, 156), 0x66FF8A8A, 1.5);
                g.fill_ellipse(Rect::new((cx - 7.0) as i32, (cy - 7.0) as i32, 14, 14), 0xFF2B2B32);
                g.text(pl_titles[i], &small_font, Rect::new(10, 8, 160, 18), dim, draw::TextFlags::LEFT | draw::TextFlags::VCENTER);
                g.restore_state(st_save);
            }
        }, &dst).expect("contact sheet png");
        assert!(dst.exists());
        println!("viz preview: {}", dst.display());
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
