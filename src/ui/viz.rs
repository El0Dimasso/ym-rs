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
    /// Средние частоты (полосы 6..14), 0..1.
    pub mid: f32,
    /// Высокие частоты (полосы 15..24), 0..1.
    pub high: f32,
    /// Огибающая бита: всплеск на onset и экспоненциальное затухание (~210 мс).
    pub beat: f32,
}

impl Default for VizDrive {
    fn default() -> Self {
        Self {
            spec: [0.0; BANDS],
            energy: 0.0,
            pulse: 0.0,
            t: 0.0,
            active: false,
            mid: 0.0,
            high: 0.0,
            beat: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct VizAuto {
    peak: [f32; BANDS],
    low_peak: f32,
    mid_peak: f32,
    high_peak: f32,
    drive: VizDrive,
}

impl Default for VizAuto {
    fn default() -> Self {
        Self {
            peak: [0.10; BANDS],
            low_peak: 0.10,
            mid_peak: 0.10,
            high_peak: 0.10,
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
        let mid_raw = raw_spec[6..14].iter().sum::<f32>() / 8.0;
        self.mid_peak = mid_raw.max(self.mid_peak - 0.55 * dt_s).max(0.08);
        let mid_target = (mid_raw / self.mid_peak).clamp(0.0, 1.0).powf(0.85);
        let high_raw = raw_spec[15..24].iter().sum::<f32>() / 9.0;
        self.high_peak = high_raw.max(self.high_peak - 0.55 * dt_s).max(0.08);
        let high_target = (high_raw / self.high_peak).clamp(0.0, 1.0).powf(0.85);
        let d = &mut self.drive;
        let k_att = 1.0 - (-dt / 14.0).exp();
        let k_rel = 1.0 - (-dt / 70.0).exp();
        let mut any = false;
        for i in 0..BANDS {
            let k = if target[i] > d.spec[i] { k_att } else { k_rel };
            d.spec[i] += (target[i] - d.spec[i]) * k;
            if d.spec[i] > 0.010 {
                any = true;
            }
        }
        let ke_att = 1.0 - (-dt / 24.0).exp();
        let ke_rel = 1.0 - (-dt / 140.0).exp();
        let prev = d.energy;
        d.energy += (e_target - d.energy) * if e_target > d.energy { ke_att } else { ke_rel };
        let onset = ((d.energy - prev).max(0.0) * 5.0).min(1.0);
        d.pulse = (d.pulse * 0.70 + onset).min(1.0);
        d.beat = (d.beat * (-dt / 210.0).exp()).max(onset);
        let k_att_mh = 1.0 - (-dt / 24.0).exp();
        let k_rel_mh = 1.0 - (-dt / 140.0).exp();
        d.mid += (mid_target - d.mid) * if mid_target > d.mid { k_att_mh } else { k_rel_mh };
        d.high += (high_target - d.high) * if high_target > d.high { k_att_mh } else { k_rel_mh };
        d.mid = d.mid.clamp(0.0, 1.0);
        d.high = d.high.clamp(0.0, 1.0);
        d.t = (now_ms as f64 / 1000.0) as f32;
        d.active = any || d.energy > 0.010;
        if !d.active {
            for v in d.spec.iter_mut() {
                *v = 0.0;
            }
            d.energy = 0.0;
            d.pulse = 0.0;
            d.mid = 0.0;
            d.high = 0.0;
            d.beat = 0.0;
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

#[inline]
fn catmull(p0: f32, p1: f32, p2: f32, p3: f32, f: f32) -> f32 {
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * f
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * f * f
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * f * f * f)
}

/// Band at `theta` (radians around the circle), interpolating 24 bands with
/// periodic Catmull-Rom (C1-непрерывно, без «полок» линейной интерполяции).
pub fn band_at(spec: &[f32; BANDS], theta: f32) -> f32 {
    let frac = theta.rem_euclid(TAU) / TAU * BANDS as f32;
    let fl = frac.floor();
    let i0 = (fl as isize).rem_euclid(BANDS as isize) as usize;
    let f = frac - fl;
    let p0 = spec[(i0 + BANDS - 1) % BANDS];
    let p1 = spec[i0];
    let p2 = spec[(i0 + 1) % BANDS];
    let p3 = spec[(i0 + 2) % BANDS];
    catmull(p0, p1, p2, p3, f).clamp(0.0, 1.0)
}

/// Mirrored layout "bass in the center": t01 = 0..1 left to right, 0.5 is
/// the center (bass), edges are highs. Catmull-Rom по непериодическим 0..23.
pub fn mirror_band(spec: &[f32; BANDS], t01: f32) -> f32 {
    let band = (2.0 * t01.clamp(0.0, 1.0) - 1.0).abs() * (BANDS - 1) as f32;
    let i0 = (band.floor() as usize).min(BANDS - 1);
    let f = band - band.floor();
    let at = |i: isize| -> f32 { spec[i.clamp(0, BANDS as isize - 1) as usize] };
    catmull(at(i0 as isize - 1), at(i0 as isize), at(i0 as isize + 1), at(i0 as isize + 2), f)
        .clamp(0.0, 1.0)
}

/// Мягкий тёпло-холодный оттенок мини-визуализатора (RGB, без альфы).
pub fn mini_visualizer_rgb(_dx: f32, dy: f32, sz: f32) -> u32 {
    let vert = (dy / sz.max(1.0) + 0.5).clamp(0.0, 1.0);
    rgb_mix(rgb_mix(WARM, COOL, vert), 0x00FF_FFFF, 0.5)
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
    let t = drive.t;
    let spec = &drive.spec;
    let energy = drive.energy;
    let pulse = drive.pulse;
    let mid = drive.mid;
    let high = drive.high;
    let beat = drive.beat;
    let mut a = 0.0f32;
    match style {
        "pulse" => {
            for i in 0..4usize {
                let f = i as f32;
                let breathe = 1.0
                    + (0.10 + 0.05 * f) * gain * (energy - 0.30)
                    + if i % 2 == 0 { 0.02 * pulse + 0.025 * beat } else { -0.02 * pulse - 0.01 * beat }
                    + 0.012 * mid * (f + 0.5);
                let rim = sz * (0.155 + 0.095 * f) * breathe;
                let sigma = (sz * (0.012 + 0.006 * f) * (0.7 + 0.3 * gain.min(1.5))).max(1.5);
                let ai = (95.0 + 120.0 * energy) * (1.0 - 0.16 * f) * a_fac(gain)
                    * (1.0 + 0.30 * pulse + 0.14 * beat);
                a += ai * (-(d - rim) * (d - rim) / (2.0 * sigma * sigma)).exp();
            }
            if d < sz * 0.30 {
                let k = 1.0 - d / (sz * 0.30);
                a += (0.10 + 0.16 * energy + 0.08 * pulse + 0.06 * beat + 0.05 * mid) * 255.0
                    * gain.min(1.3)
                    * k
                    * k;
            }
        }
        "bloom" => {
            let theta = dy.atan2(dx);
            let v = band_at(spec, theta);
            let lobe = (0.5 + 0.5 * (6.0 * theta).cos()).powf(2.6);
            let rmax = sz
                * (0.13
                    + 0.34 * (0.30 + 0.70 * v) * lobe * (0.60 + 0.40 * gain.min(1.6))
                    + 0.03 * pulse
                    + 0.02 * beat
                    + 0.025 * mid);
            if d < rmax {
                let edge = smooth01((rmax - d) / (sz * 0.035));
                let fill = 0.25 + 0.75 * (d / rmax.max(1.0));
                a += (60.0 + 150.0 * v) * a_fac(gain) * edge * (0.35 + 0.65 * fill)
                    * (1.0 + 0.10 * beat);
            }
            if d < sz * 0.07 {
                a += (90.0 * energy + 22.0 * beat) * (1.0 - d / (sz * 0.07));
            }
        }
        "ring" => {
            let theta = dy.atan2(dx);
            const N: usize = 48;
            let r0 = sz * 0.30;
            let slot = TAU / N as f32;
            let ang = theta.rem_euclid(TAU);
            let frac = ang / slot;
            let within = frac.fract();
            let v = band_at(spec, theta);
            let len = sz
                * (0.025 + 0.155 * ((v * gain).min(1.6)).powf(0.85) * 0.75)
                * (1.0 + 0.04 * beat);
            if d >= r0 && d <= r0 + len && (within - 0.5).abs() <= 0.31 {
                let t_end = smooth01((r0 + len - d) / (sz * 0.018));
                let ang_w = smooth01((0.47 - (within - 0.5).abs()) / 0.08);
                a += (125.0 + 115.0 * v) * a_fac(gain) * t_end * ang_w
                    * (1.0 + 0.10 * pulse + 0.08 * beat);
            }
            let rw = (sz * 0.006).max(1.0);
            a += (42.0 + 8.0 * beat) * a_fac(gain) * (-(d - r0) * (d - r0) / (2.0 * rw * rw)).exp();
        }
        "dust" => {
            const NP: usize = 20;
            for p in 0..NP {
                let h1 = hash01((p as u32).wrapping_mul(2_654_435_761).wrapping_add(17));
                let h2 = hash01((p as u32).wrapping_mul(40_503).wrapping_add(91));
                let h3 = hash01((p as u32).wrapping_mul(7_919).wrapping_add(5));
                let orb = sz
                    * (0.10 + 0.36 * h2)
                    * (1.0 + 0.10 * gain * (energy - 0.35) * (0.4 + 0.6 * h3) + 0.05 * beat + 0.025 * mid);
                let speed = (0.12 + 0.30 * h3) * if p % 2 == 0 { 1.0 } else { -0.55 }
                    * (0.8 + 0.6 * energy);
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
                    * (1.0 + 0.35 * pulse + 0.20 * beat + 0.10 * high);
                a += amp * (-(ddx * ddx + ddy * ddy) / (2.0 * sigma * sigma)).exp();
            }
        }
        "wave" => {
            let xn = dx / sz + 0.5;
            let yn = dy / sz;
            let env = (std::f32::consts::PI * xn).sin().clamp(0.0, 1.0).powf(0.5);
            let v = mirror_band(spec, xn);
            let amp = sz * (0.035 + 0.11 * v * gain.clamp(0.1, 1.8))
                * (0.35 + 0.65 * env)
                * (0.75 + 0.35 * mid + 0.10 * beat);
            let ph = t * 2.0 + xn * (14.0 + 18.0 * v) + 1.0 + 0.18 * mid;
            let y1 = amp / sz * ph.sin();
            let sigma = 0.014 + 0.006 * v + 0.003 * high;
            let ed = -(yn - y1) * (yn - y1) / (2.0 * sigma * sigma);
            let ed2 = -(yn + y1) * (yn + y1) / (2.0 * sigma * sigma * 1.6);
            a += (150.0 + 95.0 * v) * a_fac(gain) * ed.exp() * (1.0 + 0.10 * beat);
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
                let al = (105.0 + 115.0 * e) * (1.0 + 0.22 * pulse + 0.12 * beat)
                    * a_fac(gain)
                    * (0.55 + 0.45 * f / 3.0)
                    * (0.9 + 0.15 * mid);
                a += al * g * fade_x * shim;
            }
            let dn = d / sz;
            a += (0.05 + 0.08 * energy + 0.02 * beat) * 255.0 * gain.min(1.2)
                * (-dn * dn * 9.0).exp()
                * (0.85 + 0.20 * mid);
        }
    }
    a.clamp(0.0, 255.0)
}

#[inline]
fn lut_pack(a: f32, dx: f32, dy: f32, sz: f32) -> u32 {
    let a8 = a.round().clamp(0.0, 255.0) as u32;
    let rgb = mini_visualizer_rgb(dx, dy, sz);
    let r = (a8 * ((rgb >> 16) & 0xFF) + 127) / 255;
    let g = (a8 * ((rgb >> 8) & 0xFF) + 127) / 255;
    let b = (a8 * (rgb & 0xFF) + 127) / 255;
    (a8 << 24) | (r << 16) | (g << 8) | b
}

/// Заполняет LUT мини-визуализатора premultiplied ARGB ячейками (n×n).
/// Для стиля «aurora» (и неизвестного id = он же) тригонометрия вынесена
/// из внутреннего цикла: по столбцам заранее считаются 4 ленты, в каждой
/// ячейке остаётся только `exp` по `yn`. Остальные стили пока идут общим
/// путём через `mini_visualizer_alpha`.
pub fn mini_visualizer_lut_into(
    sz: f32,
    drive: &VizDrive,
    style: &str,
    gain: f32,
    n: usize,
    out: &mut [u32],
) {
    if n == 0 || out.len() < n * n {
        return;
    }
    if !drive.active {
        out[..n * n].fill(0);
        return;
    }
    let sz = sz.max(1.0);
    let is_aurora = style == "aurora" || !MINI_STYLES.iter().any(|s| s.id == style);
    const MAXN: usize = 160;
    if is_aurora && n <= MAXN {
        let t = drive.t;
        let spec = &drive.spec;
        let energy = drive.energy;
        let pulse = drive.pulse;
        let beat = drive.beat;
        let mid = drive.mid;
        let mut ys = [[0.0f32; 4]; MAXN];
        let mut ws = [[0.0f32; 4]; MAXN];
        let mut inv = [[0.0f32; 4]; MAXN];
        let mut layer_al = [0.0f32; 4];
        let mut layer_amp = [0.0f32; 4];
        let mut layer_base = [0.0f32; 4];
        let mut layer_slope = [0.0f32; 4];
        let mut layer_ph0 = [0.0f32; 4];
        let mut layer_dph = [0.0f32; 4];
        let mut layer_f = [0.0f32; 4];
        let mut layer_inv = [0.0f32; 4];
        for k in 0..4usize {
            let f = k as f32;
            let e = band_avg(spec, k * 6, k * 6 + 6);
            layer_f[k] = f;
            layer_al[k] = (105.0 + 115.0 * e) * (1.0 + 0.22 * pulse + 0.12 * beat)
                * a_fac(gain)
                * (0.55 + 0.45 * f / 3.0)
                * (0.9 + 0.15 * mid);
            layer_amp[k] = 0.050 + 0.030 * e * gain;
            layer_base[k] = (f - 1.5) * 0.13 + (e - 0.35) * 0.16 * gain;
            layer_slope[k] = (f - 1.5) * -0.10;
            let shim = 0.55 + 0.45 * (0.5 + 0.5 * (t * 0.8 + f * 2.1).sin());
            layer_al[k] *= shim;
            let sigma = 0.020 + 0.020 * e;
            layer_inv[k] = 1.0 / (2.0 * sigma * sigma);
            layer_ph0[k] = t * (0.55 + 0.17 * f) + f * 1.7 + layer_slope[k] * 6.0;
            layer_dph[k] = TAU * (0.85 + 0.22 * f);
        }
        for ix in 0..n {
            let dx = ((ix as f32 + 0.5) / n as f32 - 0.5) * sz;
            let xn = dx / sz + 0.5;
            let x = xn - 0.5;
            let fade_x = smooth01(0.5 - (xn - 0.5).abs() * 1.35 + 0.15);
            for k in 0..4usize {
                let f = layer_f[k];
                let ph = layer_ph0[k] + xn * layer_dph[k];
                let yk = layer_base[k]
                    + layer_slope[k] * x
                    + layer_amp[k] * (ph.sin() + 0.35 * (ph * 2.03 + f).sin());
                ys[ix][k] = yk;
                ws[ix][k] = layer_al[k] * fade_x;
                inv[ix][k] = layer_inv[k];
            }
        }
        let base_a = (0.05 + 0.08 * energy + 0.02 * beat) * 255.0 * gain.min(1.2) * (0.85 + 0.20 * mid);
        for iy in 0..n {
            let dy = ((iy as f32 + 0.5) / n as f32 - 0.5) * sz;
            let yn = dy / sz;
            let mut dx = ((0.5) / n as f32 - 0.5) * sz;
            let step = sz / n as f32;
            for ix in 0..n {
                let mut a = 0.0f32;
                let yrow = ys[ix];
                let wrow = ws[ix];
                let irow = inv[ix];
                for k in 0..4usize {
                    let dyk = yn - yrow[k];
                    a += wrow[k] * (-(dyk * dyk) * irow[k]).exp();
                }
                let dn2 = (dx * dx + dy * dy) / (sz * sz);
                a += base_a * (-dn2 * 9.0).exp();
                out[iy * n + ix] = lut_pack(a, dx, dy, sz);
                dx += step;
            }
        }
        return;
    }
    if style == "wave" && n <= MAXN {
        let t = drive.t;
        let spec = &drive.spec;
        let energy = drive.energy;
        let pulse = drive.pulse;
        let high = drive.high;
        let beat = drive.beat;
        let mid = drive.mid;
        let _ = (energy, pulse);
        let a_fac_g = a_fac(gain);
        let mut y1s = [0.0f32; MAXN];
        let mut c1s = [0.0f32; MAXN];
        let mut c2s = [0.0f32; MAXN];
        let mut inv1s = [0.0f32; MAXN];
        let mut inv2s = [0.0f32; MAXN];
        for ix in 0..n {
            let dx = ((ix as f32 + 0.5) / n as f32 - 0.5) * sz;
            let xn = dx / sz + 0.5;
            let env = (std::f32::consts::PI * xn).sin().clamp(0.0, 1.0).powf(0.5);
            let v = mirror_band(spec, xn);
            let amp = sz
                * (0.035 + 0.11 * v * gain.clamp(0.1, 1.8))
                * (0.35 + 0.65 * env)
                * (0.75 + 0.35 * mid + 0.10 * beat);
            let ph = t * 2.0 + xn * (14.0 + 18.0 * v) + 1.0 + 0.18 * mid;
            y1s[ix] = amp / sz * ph.sin();
            let sigma = 0.014 + 0.006 * v + 0.003 * high;
            let inv = 1.0 / (2.0 * sigma * sigma);
            inv1s[ix] = inv;
            inv2s[ix] = inv / 1.6;
            c1s[ix] = (150.0 + 95.0 * v) * a_fac_g * (1.0 + 0.10 * beat);
            c2s[ix] = 95.0 * a_fac_g;
        }
        for iy in 0..n {
            let yn = (iy as f32 + 0.5) / n as f32 - 0.5;
            for ix in 0..n {
                let dx = ((ix as f32 + 0.5) / n as f32 - 0.5) * sz;
                let dy = yn * sz;
                let y1 = y1s[ix];
                let d1 = yn - y1;
                let d2 = yn + y1;
                let a = c1s[ix] * (-(d1 * d1) * inv1s[ix]).exp()
                    + c2s[ix] * (-(d2 * d2) * inv2s[ix]).exp();
                out[iy * n + ix] = lut_pack(a, dx, dy, sz);
            }
        }
        return;
    }
    if style == "dust" {
        // Частицы пыли (20 орбит) считаем один раз на кадр, а не в каждой
        // ячейке: в цикле остаётся только проверка квадрата и один `exp`.
        const NP: usize = 20;
        let t = drive.t;
        let spec = &drive.spec;
        let energy = drive.energy;
        let pulse = drive.pulse;
        let high = drive.high;
        let beat = drive.beat;
        let mid = drive.mid;
        let a_fac_g = a_fac(gain);
        let pad = sz * 0.07;
        let mut px = [0.0f32; NP];
        let mut py = [0.0f32; NP];
        let mut amp = [0.0f32; NP];
        let mut inv = [0.0f32; NP];
        for p in 0..NP {
            let h1 = hash01((p as u32).wrapping_mul(2_654_435_761).wrapping_add(17));
            let h2 = hash01((p as u32).wrapping_mul(40_503).wrapping_add(91));
            let h3 = hash01((p as u32).wrapping_mul(7_919).wrapping_add(5));
            let orb = sz
                * (0.10 + 0.36 * h2)
                * (1.0 + 0.10 * gain * (energy - 0.35) * (0.4 + 0.6 * h3) + 0.05 * beat + 0.025 * mid);
            let speed = (0.12 + 0.30 * h3)
                * if p % 2 == 0 { 1.0 } else { -0.55 }
                * (0.8 + 0.6 * energy);
            let ang = h1 * TAU + t * speed;
            px[p] = orb * ang.cos();
            py[p] = orb * ang.sin();
            let twinkle = 0.55 + 0.45 * (t * (1.4 + 2.0 * h3) + p as f32 * 1.9).sin();
            let vb = band_at(spec, ang);
            let sigma = sz * (0.008 + 0.010 * h1) * (0.85 + 0.25 * energy);
            amp[p] = (70.0 + 170.0 * vb)
                * twinkle
                * (0.35 + 0.65 * energy)
                * a_fac_g
                * (1.0 + 0.35 * pulse + 0.20 * beat + 0.10 * high);
            inv[p] = 1.0 / (2.0 * sigma * sigma);
        }
        for iy in 0..n {
            let dy = ((iy as f32 + 0.5) / n as f32 - 0.5) * sz;
            for ix in 0..n {
                let dx = ((ix as f32 + 0.5) / n as f32 - 0.5) * sz;
                let mut a = 0.0f32;
                for p in 0..NP {
                    let ddx = dx - px[p];
                    let ddy = dy - py[p];
                    if ddx.abs() <= pad && ddy.abs() <= pad {
                        a += amp[p] * (-(ddx * ddx + ddy * ddy) * inv[p]).exp();
                    }
                }
                out[iy * n + ix] = lut_pack(a, dx, dy, sz);
            }
        }
        return;
    }
    for iy in 0..n {
        let dy = ((iy as f32 + 0.5) / n as f32 - 0.5) * sz;
        for ix in 0..n {
            let dx = ((ix as f32 + 0.5) / n as f32 - 0.5) * sz;
            let a = mini_visualizer_alpha(dx, dy, sz, drive, style, gain);
            out[iy * n + ix] = lut_pack(a, dx, dy, sz);
        }
    }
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
    let dp = |v: f32| (v * dpi as f32 / 96.0).max(1.5);
    let thin = dp(1.5);
    let med = dp(2.0);
    let state = g.save_state();
    g.clip(Rect::new(0, 0, w, h));
    let t = drive.t;
    let spec = &drive.spec;
    let energy = drive.energy;
    let pulse = drive.pulse;
    let beat = drive.beat;
    let mid = drive.mid;
    let high = drive.high;
    match style {
        "halo" => {
            let r0 = r_disc * 1.08;
            for i in 0..4 {
                let f = i as f32;
                let rr = r0
                    * (1.0 + 0.055 * f)
                    * (1.0
                        + 0.020 * gain * energy * (0.6 + 0.2 * f)
                        + 0.012 * pulse
                        + 0.018 * beat
                        + 0.012 * mid);
                let al = te * (22.0 + 26.0 * energy) * (1.0 - 0.18 * f);
                g.stroke_ellipse_f(
                    cx,
                    cy,
                    rr,
                    rr,
                    argb(al * a_fac(gain), rgb_mix(base, WARM, f / 3.0)),
                    med,
                );
            }
            let n = 120usize;
            let rot = t * 0.12;
            for i in 0..n {
                let th = i as f32 / n as f32 * TAU - std::f32::consts::FRAC_PI_2 + rot;
                let v = band_at(spec, th);
                let ra = r0 * (1.0 + 0.010 * energy + 0.006 * beat);
                let rb = ra
                    + r_disc
                        * (0.020
                            + 0.16
                                * (v * gain).clamp(0.0, 1.5).powf(0.9)
                                * (1.0 + 0.08 * beat + 0.05 * mid));
                let a = te * (46.0 + 165.0 * v) * a_fac(gain) * (1.0 + 0.12 * beat);
                let col = if i % 2 == 0 { rgb_mix(base, WARM, 0.35) } else { base };
                let (c, sn) = (th.cos(), th.sin());
                g.draw_line_f(
                    cx + c * ra,
                    cy + sn * ra,
                    cx + c * rb,
                    cy + sn * rb,
                    argb(a, col),
                    med,
                );
            }
        }
        "tunnel" => {
            let inner = r_disc * 1.12;
            let outer = (w.max(h) as f32) * 0.62;
            let speed = 0.16 + 0.10 * (gain * energy).clamp(0.0, 2.0);
            for layer in 0..2 {
                let ls = if layer == 0 { speed } else { speed * 0.55 };
                let am = if layer == 0 { 1.0 } else { 0.5 };
                for i in 0..9 {
                    let p = (t * ls + i as f32 / 9.0 + layer as f32 * 0.37).fract();
                    let rr = inner + (outer - inner) * p * p;
                    let al = te
                        * 120.0
                        * (1.0 - p).powf(1.6)
                        * (0.35 + 0.65 * energy)
                        * a_fac(gain).min(1.2)
                        * am
                        * (1.0 + 0.10 * beat);
                    let col = rgb_mix(base, WARM, 1.0 - p);
                    g.stroke_ellipse_f(cx, cy, rr, rr, argb(al, col), med + p * 2.0);
                }
            }
            for i in 0..24 {
                let th = i as f32 / 24.0 * TAU + 0.13;
                let v = band_at(spec, th);
                let p = (t * 0.9 * (0.8 + 0.4 * energy) + i as f32 * 0.618).fract();
                let r1 = inner + (outer - inner) * p;
                let len = r_disc
                    * (0.08 + 0.22 * v * gain.clamp(0.2, 1.6))
                    * p
                    * (1.0 + 0.06 * beat);
                let r2 = (r1 + len).min(outer);
                let a = te * 60.0 * v * (1.0 - p) * a_fac(gain);
                let (c, sn) = (th.cos(), th.sin());
                g.draw_line_f(
                    cx + c * r1,
                    cy + sn * r1,
                    cx + c * r2,
                    cy + sn * r2,
                    argb(a, WARM),
                    med,
                );
            }
        }
        "orbit" => {
            let squash = 0.52f32;
            let spin_speed = 0.6 + 1.8 * energy;
            for ring in 0..3 {
                let f = ring as f32;
                let r_or = r_disc * (1.42 + 0.42 * f) * (1.0 + 0.02 * beat + 0.03 * mid);
                g.stroke_ellipse_f(
                    cx,
                    cy,
                    r_or,
                    r_or * squash,
                    argb(
                        te * (18.0 + 10.0 * f) * a_fac(gain) * (1.0 + 0.2 * beat),
                        rgb_mix(base, COOL, 0.4 + 0.2 * f),
                    ),
                    thin,
                );
                let n = 10 + ring * 4;
                let w_ang = (0.24 - 0.05 * f) * if ring == 1 { -0.7 } else { 1.0 };
                for j in 0..n {
                    let hsh = hash01((ring as u32 * 97 + j as u32 * 13 + 7).wrapping_mul(2_654_435_761));
                    let th = hsh * TAU + t * w_ang * (0.85 + 0.3 * hsh) * spin_speed;
                    let rr = r_or * (1.0 + 0.03 * (energy - 0.3) * gain + 0.02 * beat);
                    let px = cx + rr * th.cos();
                    let py = cy + rr * squash * th.sin();
                    let depth = 0.5 + 0.5 * th.sin();
                    let v = band_at(spec, th);
                    let rad = (s(2, dpi) as f32
                        * (0.8 + 1.6 * depth)
                        * (0.7 + 0.6 * v * gain.clamp(0.3, 1.5))
                        + pulse * 1.5 * depth
                        + beat * 1.0 * depth)
                        .max(0.8);
                    let col = rgb_mix(base, WARM, depth);
                    let a = te * (55.0 + 170.0 * v) * (0.45 + 0.55 * depth)
                        * a_fac(gain)
                        * (1.0 + 0.15 * beat);
                    let ga = (0.22 * a_fac(gain) * te * (0.5 + 0.5 * depth)).clamp(0.0, 1.0);
                    g.draw_glow(px, py, rad * 3.2, col, ga);
                    g.fill_ellipse_f(px, py, rad, rad, argb(a, col));
                }
            }
        }
        "spectrum" => {
            let r0 = r_disc * 1.065;
            let n = 72usize;
            let lw = s(3, dpi).max(2) as f32;
            let lw2 = s(2, dpi).max(1) as f32;
            let pulse_f = 1.0 + 0.06 * beat + 0.04 * mid;
            let rot = t * 0.03;
            for i in 0..n {
                let th = i as f32 / n as f32 * TAU - std::f32::consts::FRAC_PI_2 + rot;
                let v = band_at(spec, th);
                let len = r_disc
                    * (0.035 + 0.26 * (v * gain).clamp(0.0, 1.6).powf(0.92) * pulse_f);
                let rm = r0 + len * 0.55;
                let rt = r0 + len;
                let a1 = te * (90.0 + 150.0 * v) * a_fac(gain) * (1.0 + 0.10 * beat);
                let (c, sn) = (th.cos(), th.sin());
                g.draw_line_f(
                    cx + c * r0,
                    cy + sn * r0,
                    cx + c * rm,
                    cy + sn * rm,
                    argb(a1 * 0.85, base),
                    lw,
                );
                g.draw_line_f(
                    cx + c * rm,
                    cy + sn * rm,
                    cx + c * rt,
                    cy + sn * rt,
                    argb(a1, rgb_mix(base, WARM, 0.75)),
                    lw2,
                );
            }
            let rr0 = r0 * (1.0 + 0.01 * beat);
            g.stroke_ellipse_f(cx, cy, rr0, rr0, argb(te * 55.0 * a_fac(gain), base), med);
            let ext_r = r0 * 1.20 * (1.0 + 0.025 * gain * energy + 0.01 * beat);
            g.stroke_ellipse_f(
                cx,
                cy,
                ext_r,
                ext_r,
                argb(te * 0.08 * a_fac(gain) * (0.6 + 0.4 * energy), rgb_mix(base, WARM, 0.5)),
                s(6, dpi).max(2) as f32,
            );
            for i in 0..2 {
                let rr = r0 * (1.16 + 0.10 * i as f32) * (1.0 + 0.025 * gain * energy + 0.01 * beat);
                g.stroke_ellipse_f(
                    cx,
                    cy,
                    rr,
                    rr,
                    argb(
                        te * (18.0 + 14.0 * energy) * a_fac(gain),
                        rgb_mix(base, WARM, 0.5),
                    ),
                    thin,
                );
            }
        }
        "sunburst" => {
            let rot = t * (0.05 + 0.12 * energy);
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
                            * (0.55 + 0.45 * energy)
                            * (1.0 + 0.06 * beat + 0.05 * mid));
                let half = (TAU / n as f32) * (0.16 + 0.10 * v);
                let r_tip = r_base + len;
                let col = if i % 2 == 0 { base } else { rgb_mix(base, WARM, 0.6) };
                let a = te * (18.0 + 58.0 * v) * a_fac(gain) * (0.6 + 0.4 * energy) * (1.0 + 0.2 * beat);
                if a >= 2.0 {
                    let pts = [
                        (cx + r_base * (th - half).cos(), cy + r_base * (th - half).sin()),
                        (cx + r_tip * th.cos(), cy + r_tip * th.sin()),
                        (cx + r_base * (th + half).cos(), cy + r_base * (th + half).sin()),
                    ];
                    g.fill_poly_f(&pts, argb(a, col));
                }
            }
            let rr = r_disc * 1.10 * (1.0 + 0.015 * beat);
            g.stroke_ellipse_f(
                cx,
                cy,
                rr,
                rr,
                argb(te * (26.0 + 20.0 * energy) * a_fac(gain), rgb_mix(base, WARM, 0.4)),
                med + 0.5,
            );
        }
        _ => {
            // "aurora": 4 слоя мягких цветных волн-«сияний» до низа окна.
            let n = ((w as f32 / dp(12.0)).round() as i32).clamp(64, 128) as usize;
            let cols = [COOL, base, WARM, rgb_mix(base, 0x00FF_FFFF, 0.35)];
            let alphas = [0.10, 0.12, 0.10, 0.08];
            let mut pts = [(0.0f32, 0.0f32); 130];
            for l in 0..4usize {
                let f = l as f32;
                let e = band_avg(spec, l * 6, l * 6 + 6);
                for i in 0..n {
                    let xn = i as f32 / (n - 1) as f32;
                    let ph = t * (0.22 + 0.14 * f)
                        + f * 1.9
                        + xn * TAU * (0.7 + 0.25 * f)
                        + 0.25 * mid;
                    let amp = r_disc
                        * (0.18 + 0.12 * f)
                        * (0.35 + 0.65 * e)
                        * (0.5 + 0.5 * gain.clamp(0.1, 1.8))
                        * (1.0 + 0.06 * beat + 0.06 * high);
                    let y = cy
                        + r_disc * (0.05 + 0.30 * f)
                        + (e - 0.35) * r_disc * 0.25 * gain
                        + amp * ph.sin()
                        + amp * 0.30 * (ph * 2.1 + f).sin();
                    pts[i] = (xn * w as f32, y);
                }
                pts[n] = (w as f32, h as f32);
                pts[n + 1] = (0.0, h as f32);
                let col = cols[l];
                g.fill_poly_f(
                    &pts[..n + 2],
                    argb(te * alphas[l] * a_fac(gain) * (1.0 + 0.15 * beat + 0.10 * mid), col),
                );
                g.stroke_polyline_f(&pts[..n], argb(te * 0.10 * a_fac(gain), col), thin, false);
            }
        }
    }
    g.restore_state(state);
}

fn ribbon_points_f_into(
    area: Rect,
    drive: &VizDrive,
    gain: f32,
    dpi: u32,
    pts: &mut Vec<(f32, f32)>,
) {
    pts.clear();
    if area.w <= 0 || area.h <= 0 {
        return;
    }
    let step = s(4, dpi).max(2);
    let n = (area.w / step).clamp(64, 160) as usize;
    let mid = area.y as f32 + area.h as f32 * 0.5;
    let half_h = area.h as f32 * 0.5;
    let cap = h_fac(gain).min(1.9);
    let height = |xn: f32| -> f32 {
        let env = 0.70 + 0.30 * (std::f32::consts::PI * xn).sin().clamp(0.0, 1.0).powf(0.4);
        let v = mirror_band(&drive.spec, xn);
        let base = (0.05 + 0.92 * (v * env).clamp(0.0, 1.0).powf(0.78) * cap).min(1.0) * half_h;
        base * (1.0 + 0.03 * drive.beat + 0.02 * (drive.t * 2.0 + xn * 6.0).sin())
    };
    let left = area.x as f32;
    let span = (area.w - 1).max(1) as f32;
    for i in 0..n {
        let xn = i as f32 / (n - 1) as f32;
        pts.push((left + xn * span, mid - height(xn)));
    }
    for i in (0..n).rev() {
        let xn = i as f32 / (n - 1) as f32;
        pts.push((left + xn * span, mid + height(xn) * 0.92));
    }
}

/// Замкнутый полигон «ленты»: верхняя кромка слева→направо, нижняя — обратно.
pub fn bar_ribbon_points(area: Rect, drive: &VizDrive, gain: f32, dpi: u32) -> Vec<(i32, i32)> {
    let mut pts = Vec::new();
    ribbon_points_f_into(area, drive, gain, dpi, &mut pts);
    pts.into_iter().map(|(x, y)| (x.round() as i32, y.round() as i32)).collect()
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
    let dp = |v: f32| (v * dpi as f32 / 96.0).max(1.5);
    let cap = area.h as f32;
    let base_y = area.y as f32 + cap;
    match style {
        "ribbon" => {
            let step = s(4, dpi).max(2);
            let n = (area.w / step).clamp(64, 160) as usize;
            let mid = area.y as f32 + cap * 0.5;
            let half_h = cap * 0.5;
            let hcap = h_fac(gain).min(1.9);
            for i in 0..n {
                let xn = i as f32 / (n - 1) as f32;
                let env = 0.70 + 0.30 * (std::f32::consts::PI * xn).sin().clamp(0.0, 1.0).powf(0.4);
                let v = mirror_band(&drive.spec, xn);
                let base = (0.05 + 0.92 * (v * env).clamp(0.0, 1.0).powf(0.78) * hcap).min(1.0) * half_h;
                let h = base * (1.0 + 0.03 * drive.beat + 0.02 * (drive.t * 2.0 + xn * 6.0).sin());
                let x = area.x as f32 + xn * (area.w - 1) as f32;
                rects.push((x, mid - h - 1.0, step as f32, 2.0));
            }
        }
        "bars" => {
            const COLS: usize = 48;
            let slot = area.w as f32 / COLS as f32;
            let gap = (slot * 0.34).max(1.0);
            let bw = (slot - gap).max(1.0);
            for i in 0..COLS {
                let t01 = (i as f32 + 0.5) / COLS as f32;
                let v = mirror_band(&drive.spec, t01);
                let base = cap * (0.05 + 0.80 * (v * h_fac(gain)).min(1.25).powf(0.9));
                let h = (base * (1.0 + 0.06 * drive.beat)
                    + 0.03 * base * (drive.t * 2.0 + i as f32 * 0.35).sin())
                .max(2.0);
                let x = area.x as f32 + i as f32 * slot + gap * 0.5;
                rects.push((x, base_y - h, bw, h));
            }
        }
        "mirror" => {
            let spacing = s(8, dpi).max(4);
            let lw = s(3, dpi).max(2) as f32;
            let n = (area.w / spacing).clamp(8, 220) as usize;
            let total_w = (n as i32 - 1) * spacing;
            let x0 = area.x + (area.w - total_w) / 2;
            let mid = area.y as f32 + cap * 0.5;
            let half_cap = cap * 0.5;
            for i in 0..n {
                let t01 = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.5 };
                let env = 0.75 + 0.25 * (std::f32::consts::PI * t01).sin().clamp(0.0, 1.0).powf(0.4);
                let v = mirror_band(&drive.spec, t01);
                let half = ((0.05 + 0.95 * (v * env).clamp(0.0, 1.0).powf(0.8) * h_fac(gain))
                    * half_cap
                    * (1.0 + 0.04 * drive.beat))
                    .max(1.0);
                rects.push((x0 as f32 + i as f32 * spacing as f32, mid - half, lw, 2.0 * half));
            }
        }
        "blocks" => {
            const COLS: usize = 48;
            const ROWS: usize = 6;
            let slot = area.w as f32 / COLS as f32;
            let gap = (slot * 0.28).max(1.0);
            let bw = (slot - gap).max(1.0);
            let cell_h = cap / ROWS as f32;
            let row_gap = (dp(2.0)).max(1.0) * 0.5;
            for i in 0..COLS {
                let t01 = (i as f32 + 0.5) / COLS as f32;
                let v = (mirror_band(&drive.spec, t01) * h_fac(gain)).clamp(0.0, 1.0);
                let litf = v * ROWS as f32 * (1.0 + 0.08 * drive.beat);
                let lit = (litf.ceil() as usize).min(ROWS);
                for r in 0..lit {
                    let y = base_y - (r + 1) as f32 * cell_h + row_gap;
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
            let row_h = cap / ROWS as f32;
            let dot = (slot * 0.50).min(row_h * 0.55).max(1.0);
            for i in 0..COLS {
                let t01 = (i as f32 + 0.5) / COLS as f32;
                let v = (mirror_band(&drive.spec, t01) * h_fac(gain)).clamp(0.0, 1.0);
                let litf = v * ROWS as f32 * (1.0 + 0.08 * drive.beat);
                let lit = (litf.ceil() as usize).min(ROWS);
                let cx = area.x as f32 + (i as f32 + 0.5) * slot;
                for r in 0..lit {
                    let cy = base_y - (r as f32 + 0.5) * row_h;
                    rects.push((cx - dot * 0.5, cy - dot * 0.5, dot, dot));
                }
            }
        }
        _ => {
            let spacing = s(5, dpi).max(3);
            let lw = s(3, dpi).max(2) as f32;
            let n = (area.w / spacing).clamp(32, 160) as usize;
            for i in 0..n {
                let t01 = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.5 };
                let v = mirror_band(&drive.spec, t01);
                let env = 0.62 + 0.38 * (std::f32::consts::PI * t01).sin().clamp(0.0, 1.0).powf(0.35);
                let shaped = (v * env).clamp(0.0, 1.0).powf(0.72);
                let base = (0.035 + 0.965 * shaped * h_fac(gain)) * cap;
                let wave = 1.0
                    + 0.04 * (drive.t * 2.2 + t01 * 10.0).sin()
                    + 0.03 * drive.beat;
                let h = (base * wave).max(2.0);
                let cx = area.x as f32 + t01 * (area.w - 1) as f32;
                rects.push((cx - lw * 0.5, base_y - h, lw, h));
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
        static RIB_BUF: std::cell::RefCell<Vec<(f32, f32)>> =
            std::cell::RefCell::new(Vec::with_capacity(340));
    }
    let base = theme::ACCENT & 0x00FF_FFFF;
    let a_scale = if playing { 1.0 } else { 0.4 };
    let base_alpha = match style {
        "blocks" => 118.0,
        "dots" => 108.0,
        "bars" => 88.0,
        _ => 76.0,
    };
    let alpha = (base_alpha * a_fac(gain) * a_scale).clamp(0.0, 210.0);
    let col = ((alpha.round() as u32) << 24) | base;
    let dp = |v: f32| (v * dpi as f32 / 96.0).max(1.5);
    let cap = area.h as f32;
    let base_y = area.y as f32 + cap;
    let beat = drive.beat;
    let t = drive.t;
    let st = g.save_state();
    g.clip(area);
    match style {
        "ribbon" => {
            RIB_BUF.with(|rb| {
                let mut pts = rb.borrow_mut();
                ribbon_points_f_into(area, drive, gain, dpi, &mut pts);
                if pts.len() < 6 {
                    return;
                }
                let top_n = pts.len() / 2;
                let smooth = rgb_mix(base, WARM, 0.25);
                g.draw_glow(
                    area.x as f32 + area.w as f32 * 0.5,
                    area.y as f32 + cap * 0.9,
                    cap * 0.9,
                    smooth,
                    (0.10 * a_fac(gain) * a_scale).clamp(0.0, 1.0),
                );
                g.fill_poly_f(
                    &pts,
                    argb((46.0 / 255.0) * a_fac(gain) * a_scale, smooth),
                );
                let line_w = (1.5 * dpi as f32 / 96.0).max(1.5);
                g.stroke_polyline_f(
                    &pts[..top_n],
                    argb((0.38 * a_fac(gain) * a_scale).clamp(0.0, 1.0), rgb_mix(base, WARM, 0.5)),
                    line_w,
                    false,
                );
                // Мягкое нижнее отражение ленты: полигон от нижней кромки до
                // базовой линии полосы, alpha ×0.3 (без аллокаций).
                let mut refl = [(0.0f32, 0.0f32); 162];
                let rn = top_n.min(160);
                for i in 0..rn {
                    refl[i] = pts[top_n + i];
                }
                refl[rn] = (area.x as f32, area.y as f32 + cap);
                refl[rn + 1] = (area.x as f32 + area.w as f32 - 1.0, area.y as f32 + cap);
                g.fill_poly_f(
                    &refl[..rn + 2],
                    argb((46.0 / 255.0) * 0.30 * a_fac(gain) * a_scale, smooth),
                );
            });
        }
        "bars" => {
            const COLS: usize = 48;
            let slot = area.w as f32 / COLS as f32;
            let gap = (slot * 0.34).max(1.0);
            let bw = (slot - gap).max(1.0);
            for i in 0..COLS {
                let t01 = (i as f32 + 0.5) / COLS as f32;
                let v = mirror_band(&drive.spec, t01);
                let base_h = cap * (0.05 + 0.80 * (v * h_fac(gain)).min(1.25).powf(0.9));
                let h = (base_h * (1.0 + 0.06 * beat)
                    + 0.03 * base_h * (t * 2.0 + i as f32 * 0.35).sin())
                .max(2.0);
                let x = area.x as f32 + i as f32 * slot + gap * 0.5;
                g.fill_round_f(x, base_y - h, bw, h, bw * 0.35, col);
            }
        }
        "mirror" => {
            let spacing = s(8, dpi).max(4);
            let lw = s(3, dpi).max(2) as f32;
            let n = (area.w / spacing).clamp(8, 220) as usize;
            let total_w = (n as i32 - 1) * spacing;
            let x0 = area.x + (area.w - total_w) / 2;
            let mid = area.y as f32 + cap * 0.5;
            let half_cap = cap * 0.5;
            for i in 0..n {
                let t01 = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.5 };
                let env = 0.75 + 0.25 * (std::f32::consts::PI * t01).sin().clamp(0.0, 1.0).powf(0.4);
                let v = mirror_band(&drive.spec, t01);
                let half = ((0.05 + 0.95 * (v * env).clamp(0.0, 1.0).powf(0.8) * h_fac(gain))
                    * half_cap
                    * (1.0 + 0.04 * beat))
                    .max(1.0);
                let x = x0 as f32 + i as f32 * spacing as f32;
                g.draw_line_f(x, mid - half, x, mid + half, col, lw);
            }
        }
        "blocks" => {
            const COLS: usize = 48;
            const ROWS: usize = 6;
            let slot = area.w as f32 / COLS as f32;
            let gap = (slot * 0.28).max(1.0);
            let bw = (slot - gap).max(1.0);
            let cell_h = cap / ROWS as f32;
            let row_gap = (2.0f32 * dpi as f32 / 96.0).max(1.0) * 0.5;
            let bh = (cell_h - row_gap * 2.0).max(1.0);
            for i in 0..COLS {
                let t01 = (i as f32 + 0.5) / COLS as f32;
                let v = (mirror_band(&drive.spec, t01) * h_fac(gain)).clamp(0.0, 1.0);
                let litf = (v * ROWS as f32 * (1.0 + 0.08 * beat)).min(ROWS as f32);
                let full = litf.floor() as usize;
                let frac = litf - full as f32;
                let x = area.x as f32 + i as f32 * slot + gap * 0.5;
                for r in 0..full {
                    let y = base_y - (r + 1) as f32 * cell_h + row_gap;
                    g.fill_round_f(x, y, bw, bh, dp(1.5).min(3.0), col);
                }
                if full < ROWS && frac > 0.02 {
                    let y = base_y - (full + 1) as f32 * cell_h + row_gap;
                    let c = ((alpha * frac).round() as u32).min(255) << 24 | base;
                    g.fill_round_f(x, y, bw, bh, dp(1.5).min(3.0), c);
                }
            }
        }
        "dots" => {
            const COLS: usize = 48;
            const ROWS: usize = 5;
            let slot = area.w as f32 / COLS as f32;
            let row_h = cap / ROWS as f32;
            let dot = (slot * 0.50).min(row_h * 0.55).max(1.0);
            let rad = (dot * 0.5 * (1.0 + 0.15 * beat)).max(0.5);
            for i in 0..COLS {
                let t01 = (i as f32 + 0.5) / COLS as f32;
                let v = (mirror_band(&drive.spec, t01) * h_fac(gain)).clamp(0.0, 1.0);
                let litf = (v * ROWS as f32 * (1.0 + 0.08 * beat)).min(ROWS as f32);
                let full = litf.floor() as usize;
                let frac = litf - full as f32;
                let cx = area.x as f32 + (i as f32 + 0.5) * slot;
                for r in 0..full {
                    let cy = base_y - (r as f32 + 0.5) * row_h;
                    g.fill_ellipse_f(cx, cy, rad, rad, col);
                }
                if full < ROWS && frac > 0.02 {
                    let cy = base_y - (full as f32 + 0.5) * row_h;
                    let c = ((alpha * frac).round() as u32).min(255) << 24 | base;
                    g.fill_ellipse_f(cx, cy, rad, rad, c);
                }
            }
        }
        _ => {
            let spacing = s(5, dpi).max(3);
            let lw = s(3, dpi).max(2) as f32;
            let n = (area.w / spacing).clamp(32, 160) as usize;
            for i in 0..n {
                let t01 = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.5 };
                let v = mirror_band(&drive.spec, t01);
                let env = 0.62 + 0.38 * (std::f32::consts::PI * t01).sin().clamp(0.0, 1.0).powf(0.35);
                let shaped = (v * env).clamp(0.0, 1.0).powf(0.72);
                let base_h = (0.035 + 0.965 * shaped * h_fac(gain)) * cap;
                let wave = 1.0
                    + 0.04 * (t * 2.2 + t01 * 10.0).sin()
                    + 0.03 * beat;
                let h = (base_h * wave).max(2.0);
                let cx = area.x as f32 + t01 * (area.w - 1) as f32;
                g.fill_round_f(cx - lw * 0.5, base_y - h, lw, h, lw * 0.5, col);
            }
        }
    }
    g.restore_state(st);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active_drive(level: f32) -> VizDrive {
        let mut spec = [0.0f32; BANDS];
        for (i, v) in spec.iter_mut().enumerate() {
            *v = (level + 0.18 * ((i as f32) * 0.6).sin()).clamp(0.0, 1.0);
        }
        VizDrive {
            spec,
            energy: 0.65,
            pulse: 0.4,
            t: 0.37,
            active: true,
            mid: 0.55,
            high: 0.45,
            beat: 0.35,
        }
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
        // Catmull-Rom at the midpoint between band 0 and band 1: smooth
        // curve, no flat linear shelf (p0 = band 23 = 0, p3 = band 2 = 0).
        assert!((band_at(&spec, step * 0.5) - 0.84375).abs() < 1e-4);
        assert!((band_at(&spec, TAU) - 1.0).abs() < 1e-5, "TAU must wrap back to band 0");
        let below = band_at(&spec, -step * 0.5);
        assert!(below > 0.0 && below <= 1.0, "wrap below zero: {below}");
        // Значения всегда в 0..1 и без скачков на границе периода.
        let mut prev = band_at(&spec, 0.0);
        for i in 1..=480 {
            let th = i as f32 / 480.0 * TAU;
            let v = band_at(&spec, th);
            assert!((0.0..=1.0).contains(&v), "band_at out of range: {v}");
            if i < 480 {
                assert!((v - prev).abs() < 0.08, "jump at {th}: {prev} -> {v}");
            }
            prev = v;
        }
        assert!((prev - 1.0).abs() < 0.02, "period not continuous: {prev}");
    }

    #[test]
    fn mirror_band_centers_bass() {
        let mut spec = [0.0f32; BANDS];
        spec[0] = 1.0;
        spec[BANDS - 1] = 0.2;
        assert!((mirror_band(&spec, 0.5) - 1.0).abs() < 1e-5);
        assert!((mirror_band(&spec, 0.0) - 0.2).abs() < 1e-5);
        assert!((mirror_band(&spec, 1.0) - 0.2).abs() < 1e-5);
        let mut prev = mirror_band(&spec, 0.0);
        for i in 1..=240 {
            let t01 = i as f32 / 240.0;
            let v = mirror_band(&spec, t01);
            assert!((0.0..=1.0).contains(&v), "mirror_band out of range: {v}");
            assert!((v - prev).abs() < 0.35, "jump at {t01}: {prev} -> {v}");
            prev = v;
        }
    }

    #[test]
    fn beat_decays_and_mid_high_are_bounded() {
        let mut auto = VizAuto::default();
        let mut raw = [0.05f32; BANDS];
        raw[0..6].fill(0.85);
        raw[6..14].fill(0.35);
        raw[15..24].fill(0.25);
        let mut d = auto.tick(16.0, Some(raw), 1_000);
        assert!(d.beat > 0.0, "bass attack must raise beat");
        assert!(d.mid.is_finite() && (0.0..=1.0).contains(&d.mid));
        assert!(d.high.is_finite() && (0.0..=1.0).contains(&d.high));
        let b0 = d.beat;
        for i in 0..12 {
            d = auto.tick(16.0, Some(raw), 1_016 + i * 16);
        }
        assert!(d.beat < b0, "beat must decay over time: {b0} -> {}", d.beat);
        assert!(d.mid > 0.0, "mid bands must drive mid");
        assert!(d.high > 0.0, "high bands must drive high");
        assert!(d.mid.is_finite() && (0.0..=1.0).contains(&d.mid));
        assert!(d.high.is_finite() && (0.0..=1.0).contains(&d.high));
        // Без звука все поля обнуляются.
        let mut quiet = VizAuto::default();
        let mut q = quiet.tick(16.0, None, 2_000);
        for i in 0..40 {
            q = quiet.tick(16.0, None, 2_016 + i * 16);
        }
        assert!(!q.active);
        assert_eq!(q.mid, 0.0);
        assert_eq!(q.high, 0.0);
        assert_eq!(q.beat, 0.0);
    }

    #[test]
    fn bar_geometry_is_finite_and_bounded() {
        let drive = active_drive(0.6);
        let area = Rect::new(300, 700, 600, 40);
        for style in ["ribbon", "wave", "bars", "mirror", "blocks", "dots"] {
            let rects = bar_rects(area, &drive, style, 1.0, true, 96);
            assert!(!rects.is_empty(), "{style} has no geometry");
            assert!(rects.len() <= 220, "{style}: too many rects: {}", rects.len());
            for r in &rects {
                assert!(
                    r.0.is_finite() && r.1.is_finite() && r.2.is_finite() && r.3.is_finite() && r.2 > 0.0 && r.3 > 0.0,
                    "{style}: bad rect {r:?}"
                );
            }
        }
        let pts = bar_ribbon_points(area, &drive, 1.0, 96);
        assert!(pts.len() >= 64 * 2, "ribbon should have >= 64 top/bottom pairs, got {}", pts.len());
        assert!(mini_visualizer_rgb(0.0, -100.0, 200.0) != mini_visualizer_rgb(0.0, 100.0, 200.0));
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
        for i in 0..60 {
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
        // Плавное затухание energy теперь 140 мс: ждём ~0.8 с.
        for i in 0..50 {
            d = auto.tick(16.0, Some([0.0; BANDS]), 2_000 + i * 16);
        }
        assert!(!d.active, "must fade to inactive within ~0.8 s, energy {}", d.energy);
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
                let sz_f = sz as f32;
                let inner = sz - 16;
                for gy in 0..inner {
                    for gx in 0..inner {
                        let px = gx as f32 + 0.5 - inner as f32 * 0.5;
                        let py = gy as f32 + 0.5 - inner as f32 * 0.5;
                        let a = mini_visualizer_alpha(px, py, sz_f, &drive, st, gain);
                        if a >= 2.0 {
                            let rgb = mini_visualizer_rgb(px, py, sz_f);
                            g.fill_rect(
                                Rect::new(x + 8 + gx, y + 8 + gy, 1, 1),
                                ((a.round().clamp(0.0, 255.0) as u32) << 24) | rgb,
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
    fn fast_mini_lut_matches_alpha() {
        let drive = active_drive(0.70);
        let gain = strength(40);
        let sz = 236.0f32;
        let n = 96usize;
        let mut lut = [0u32; 96 * 96];
        for st in MINI_STYLES.iter().map(|s| s.id) {
            mini_visualizer_lut_into(sz, &drive, st, gain, n, &mut lut);
            for k in 0..96usize {
                let ix = (k * 37 + 5) % n;
                let iy = (k * 53 + 11) % n;
                let dx = ((ix as f32 + 0.5) / n as f32 - 0.5) * sz;
                let dy = ((iy as f32 + 0.5) / n as f32 - 0.5) * sz;
                let a = mini_visualizer_alpha(dx, dy, sz, &drive, st, gain);
                let expect = lut_pack(a, dx, dy, sz);
                let got = lut[iy * n + ix];
                for shift in [0u32, 8, 16, 24] {
                    let e = ((expect >> shift) & 0xFF) as i32;
                    let g = ((got >> shift) & 0xFF) as i32;
                    assert!(
                        (e - g).abs() <= 2,
                        "mini LUT {st} at {ix},{iy} byte {shift}: alpha={e} lut={g}"
                    );
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn perf_viz_paint() {
        use super::super::draw;
        use std::time::Instant;
        let drive = active_drive(0.55);
        let gain = strength(0);
        let frames = 16u32;
        // Полноэкранный визуализатор за винилом (1457×903 @120dpi).
        for st in PLAYER_STYLES.iter().map(|s| s.id) {
            let mut sum = 0u128;
            draw::render_argb(1457, 903, |g| {
                for k in 0..frames {
                    let d = VizDrive { t: 1.0 + k as f32 * 0.016, ..drive };
                    let t0 = Instant::now();
                    paint_vinyl_viz(g, 728.5, 451.5, 240.0, 1457, 903, 120, 1.0, &d, st, gain);
                    sum += t0.elapsed().as_nanos();
                }
            });
            let ms = sum as f64 / frames as f64 / 1e6;
            println!("viz player {st:>8}: {ms:.2} ms/frame");
            assert!(ms < 16.0, "player visualizer {st} too slow: {ms:.2} ms");
        }
        // Нижняя панель (1050×60 @120dpi).
        for st in BAR_STYLES.iter().map(|s| s.id) {
            let mut sum = 0u128;
            let n = 24u32;
            draw::render_argb(1050, 60, |g| {
                for k in 0..n {
                    let d = VizDrive { t: 1.0 + k as f32 * 0.016, ..drive };
                    let t0 = Instant::now();
                    paint_bar_viz(g, Rect::new(0, 0, 1050, 60), 120, &d, st, gain, true);
                    sum += t0.elapsed().as_nanos();
                }
            });
            let ms = sum as f64 / n as f64 / 1e6;
            println!("viz bar    {st:>8}: {ms:.3} ms/frame");
            assert!(ms < 4.0, "bar visualizer {st} too slow: {ms:.2} ms");
        }
        // Мини-плеер: заполнение LUT 96×96 (без накладных расходов GDI+).
        let n = 20u32;
        let sz = 236.0f32;
        let mut lut = [0u32; 96 * 96];
        for st in MINI_STYLES.iter().map(|s| s.id) {
            let t0 = Instant::now();
            for _ in 0..n {
                mini_visualizer_lut_into(sz, &drive, st, gain, 96, &mut lut);
                std::hint::black_box(&mut lut);
            }
            let ms = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
            println!("viz mini LUT 96x96 {st:>7}: {ms:.2} ms/frame");
            // Цель — 2.5 мс на кадр; допуск 3.0 мс на шум загруженной машины.
            assert!(ms < 3.0, "mini visualizer LUT {st} too slow: {ms:.2} ms");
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
