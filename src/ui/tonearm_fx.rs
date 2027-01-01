//! Живые процедурные эффекты тонармов в полноэкранном оверлее винила.
//!
//! Все частицы без состояния: их позиция вычисляется из `(i, t, e, p)` и
//! детерминированного хеша, поэтому на паузе эффекты просто замирают, а при
//! возобновлении продолжают движение с той же фазы. Горячий путь не выделяет
//! память в куче: только стековый `ParticleBuf` на 24 частицы.

use super::draw::G;
use super::theme::s;
use super::viz::VizDrive;
use std::f32::consts::{PI, TAU};

/// Геометрия тонарма и пластинки в пикселях текущего кадра.
pub struct FxGeom {
    pub cx: f32,
    pub cy: f32,
    /// Радиус пластинки.
    pub r_disc: f32,
    /// Пивот тонарма.
    pub pivot: (f32, f32),
    /// Текущий угол тонарма, радианы.
    pub ang: f32,
    /// Длина тонарма в пикселях.
    pub arm_len: f32,
    /// Середина трубы.
    pub arm_mid: (f32, f32),
    /// Кончик трубы у иглы (`pivot + dir * arm_len * 0.92`).
    pub tip: (f32, f32),
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub alpha: f32,
    /// Цвет 0xRRGGBB (альфа отдельно в `alpha`).
    pub rgb: u32,
    /// 0 — кружок, 1 — искра-крестик, 2 — ромб, 3 — штрих вдоль тонарма,
    /// 4 — лепесток.
    pub kind: u8,
}

impl Particle {
    const ZERO: Particle = Particle {
        x: 0.0,
        y: 0.0,
        r: 0.0,
        alpha: 0.0,
        rgb: 0,
        kind: 0,
    };
}

pub struct ParticleBuf {
    pub items: [Particle; 24],
    pub len: usize,
}

impl Default for ParticleBuf {
    fn default() -> Self {
        Self { items: [Particle::ZERO; 24], len: 0 }
    }
}

impl ParticleBuf {
    fn push(&mut self, p: Particle) {
        if self.len < self.items.len() {
            self.items[self.len] = p;
            self.len += 1;
        }
    }
}

fn hash01(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn fract1(x: f32) -> f32 {
    x - x.floor()
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn argb(alpha: f32, rgb: u32) -> u32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    (a << 24) | (rgb & 0x00FF_FFFF)
}

/// Чистый расчёт частиц для скина `skin_id`. Без GDI+, без аллокаций.
pub fn particles_into(
    skin_id: &str,
    geom: &FxGeom,
    t: f32,
    e: f32,
    p: f32,
    dpi: u32,
    out: &mut ParticleBuf,
) {
    out.len = 0;
    let e = e.clamp(0.0, 1.0);
    let p = p.clamp(0.0, 1.0);
    let act = 0.35 + 0.65 * e;
    let k = dpi as f32 / 96.0;
    let dp = |v: f32| v * k;
    let bound_x = (geom.r_disc * 1.95).abs().max(1.0);
    let bound_y = (geom.r_disc * 1.95).abs().max(1.0);
    let mut add = |x: f32, y: f32, r: f32, alpha: f32, rgb: u32, kind: u8| {
        if !x.is_finite() || !y.is_finite() || !r.is_finite() || !alpha.is_finite() {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.004 || r <= 0.02 {
            return;
        }
        out.push(Particle {
            x: x.clamp(geom.cx - bound_x, geom.cx + bound_x),
            y: y.clamp(geom.cy - bound_y, geom.cy + bound_y),
            r,
            alpha: a,
            rgb: rgb & 0x00FF_FFFF,
            kind,
        });
    };

    match skin_id {
        "chrome" => {
            // 10 белых искр-бликов бегут вдоль трубы к игле и мерцают.
            for i in 0..10 {
                let iu = i as u32;
                let h1 = hash01(iu * 97 + 11);
                let h2 = hash01(iu * 193 + 47);
                let h3 = hash01(iu * 313 + 7);
                let ph = fract1(t * 0.8 + h1);
                let x = lerp(geom.arm_mid.0, geom.tip.0, ph) + (h2 - 0.5) * dp(5.0);
                let y = lerp(geom.arm_mid.1, geom.tip.1, ph) + (h3 - 0.5) * dp(5.0);
                let tw = 0.5 + 0.5 * (t * 9.0 + i as f32 * 1.7).sin();
                let alpha = (0.35 + 0.65 * tw) * (0.5 + 0.5 * act);
                add(x, y, dp(1.0 + 1.0 * h3), alpha, 0xFFFFFF, 1);
            }
        }
        "classic" => {
            // 6 тёплых пылинок медленно блуждают вокруг иглы и трубы.
            for i in 0..6 {
                let iu = i as u32;
                let h1 = hash01(iu * 131 + 7);
                let h2 = hash01(iu * 271 + 23);
                let ang = t * (0.18 + 0.12 * h1) * if i % 2 == 0 { 1.0 } else { -1.0 }
                    + h1 * TAU;
                let rad = dp(14.0) + h2 * dp(26.0);
                let x = geom.tip.0
                    + rad * ang.cos() * 0.9
                    + dp(9.0) * (t * 0.25 + i as f32).sin();
                let y = geom.tip.1
                    + rad * ang.sin() * 0.75
                    + dp(7.0) * (t * 0.21 + i as f32 * 1.3).cos();
                let a = (0.28 + 0.30 * (0.5 + 0.5 * (t * 0.7 + i as f32).sin()))
                    * (0.55 + 0.45 * act);
                add(x, y, dp(1.2 + 0.9 * h2), a, 0xFFD9A0, 0);
            }
        }
        "photo" => {
            // Два блика-линзы медленно ползут вдоль трубы.
            for i in 0..2 {
                let iu = i as u32;
                let h = hash01(iu * 77 + 5);
                let ph = fract1(t * (0.11 + 0.05 * h) + 0.2 + 0.5 * i as f32);
                let x = lerp(geom.arm_mid.0, geom.tip.0, ph);
                let y = lerp(geom.arm_mid.1, geom.tip.1, ph);
                let tw = 0.5 + 0.5 * (t * 2.0 + i as f32).sin();
                let a = (0.35 + 0.45 * tw) * (0.5 + 0.5 * act);
                add(x, y, dp(1.5 + 0.6 * i as f32), a, 0xFFFFFF, 1);
            }
        }
        "crystal" => {
            // 8 вращающихся ромбов-звёздочек вокруг пивота.
            let orbit = geom.arm_len * 0.9;
            for i in 0..8 {
                let th = i as f32 / 8.0 * TAU + t * (0.25 + 0.5 * e);
                let x = geom.pivot.0 + orbit * th.cos();
                let y = geom.pivot.1 + orbit * th.sin();
                let tw = 0.7 + 0.3 * (t * 2.2 + i as f32).sin();
                let a = (0.55 + 0.35 * act) * tw;
                add(x, y, dp(4.2 + 0.8 * (i % 2) as f32), a, 0xDFF0FF, 2);
            }
            // 8 ромбиков-искр падают вниз с гравитацией и покачиванием.
            for i in 0..8 {
                let iu = i as u32;
                let h1 = hash01(iu * 113 + 17);
                let h2 = hash01(iu * 211 + 53);
                let ph = fract1(t * (0.28 + 0.22 * h1) + h2);
                let x0 = geom.cx + (h2 - 0.5) * geom.r_disc * 1.3;
                let y0 = geom.cy - geom.r_disc * 0.6 + h1 * geom.r_disc * 0.35;
                let x = x0 + dp(9.0) * (ph * TAU + i as f32).sin() * 0.55;
                let y = y0 + geom.r_disc * 0.85 * ph * ph;
                let a = (1.0 - ph) * 0.85 * (0.55 + 0.45 * act);
                add(x, y, dp(2.0 + 1.2 * h1), a, 0xBFE6FF, 2);
            }
        }
        "gold" => {
            // 16 золотых искр поднимаются от иглы и трубы, мерцая.
            for i in 0..16 {
                let iu = i as u32;
                let h1 = hash01(iu * 101 + 3);
                let h2 = hash01(iu * 197 + 29);
                let h3 = hash01(iu * 53 + 7);
                let ph = fract1(t * (0.24 + 0.32 * h1) + h2);
                let bx = lerp(geom.arm_mid.0, geom.tip.0, h3) + (h1 - 0.5) * dp(18.0);
                let by = lerp(geom.arm_mid.1, geom.tip.1, h1) + dp(10.0);
                let x = bx + dp(8.0) * (t * 0.9 + i as f32).sin() + (h2 - 0.5) * dp(16.0) * ph;
                let y = by - ph * dp(64.0) * (0.65 + 0.35 * h1);
                let tw = 0.5 + 0.5 * (t * 8.0 + i as f32 * 1.1).sin();
                let a = (1.0 - ph) * (0.32 + 0.58 * tw) * (0.55 + 0.45 * act);
                let rgb = if i % 2 == 0 { 0xFFD27A } else { 0xFFC24B };
                add(x, y, dp(1.0 + 1.4 * h2), a, rgb, if i % 3 == 0 { 1 } else { 0 });
            }
        }
        "woodbrass" => {
            // 10 тёплых пылинок медленно плавают вокруг иглы.
            for i in 0..10 {
                let iu = i as u32;
                let h1 = hash01(iu * 67 + 11);
                let h2 = hash01(iu * 157 + 31);
                let ax = dp(12.0 + 28.0 * h1);
                let ay = dp(10.0 + 24.0 * h2);
                let x = geom.tip.0 + ax * (t * 0.30 + i as f32 * 1.7 + h1 * TAU).sin() * 0.85;
                let y = geom.tip.1 + ay * (t * 0.23 + i as f32 * 1.2 + h2 * TAU).sin() * 0.85;
                let tw = 0.55 + 0.45 * (t * 0.9 + i as f32).sin();
                let a = (0.30 + 0.35 * tw) * (0.6 + 0.4 * act);
                add(x, y, dp(1.5 + 1.1 * h1), a, 0xFFC98A, 0);
            }
        }
        "neon" => {
            // 6 неоновых искр-разрядов бегут вдоль трубы.
            let seed_t = (t * 12.0).max(0.0) as u32;
            for i in 0..6 {
                let iu = i as u32;
                let h1 = hash01(iu * 89 + 7);
                let h2 = hash01(iu * 173 + 19);
                let ph = fract1(t * (0.45 + 0.35 * h1) + h2);
                let jx = (hash01(iu * 7 + seed_t.wrapping_mul(31)) - 0.5) * dp(12.0);
                let jy = (hash01(iu * 13 + seed_t.wrapping_mul(17) + 5) - 0.5) * dp(12.0);
                let x = lerp(geom.arm_mid.0, geom.tip.0, ph) + jx;
                let y = lerp(geom.arm_mid.1, geom.tip.1, ph) + jy;
                let tw = 0.6 + 0.4 * (t * 11.0 + i as f32 * 1.7).sin();
                let a = ((0.35 + 0.45 * p + 0.25 * e) * tw).clamp(0.0, 1.0);
                let rgb = if i % 2 == 0 { 0xFF4FD8 } else { 0x8A5CFF };
                add(x, y, dp(1.3 + 1.2 * h2), a, rgb, if i % 2 == 0 { 0 } else { 1 });
            }
        }
        "newyear" => {
            // 10 снежинок падают вокруг тонарма, покачиваясь.
            for i in 0..10 {
                let iu = i as u32;
                let h1 = hash01(iu * 71 + 13);
                let h2 = hash01(iu * 139 + 37);
                let ph = fract1(t * (0.16 + 0.16 * h1) + h2);
                let base_x = lerp(geom.arm_mid.0, geom.tip.0, h1)
                    + (h2 - 0.5) * geom.r_disc * 0.85;
                let x = base_x + dp(12.0 + 6.0 * h2) * (t * 1.4 + i as f32 * 1.3).sin();
                let y0 = geom.cy - geom.r_disc * 0.6 + h2 * geom.r_disc * 0.25;
                let y = y0 + ph * geom.r_disc * 1.05;
                let a = (0.62 + 0.30 * h1) * (0.65 + 0.35 * act) * (0.65 + 0.35 * ph);
                add(x, y, dp(1.5 + 1.4 * h2), a, 0xFFFFFF, 0);
            }
        }
        "moon" => {
            // 10 серебристо-голубых пылинок дрейфуют по дугам вокруг диска.
            for i in 0..10 {
                let iu = i as u32;
                let h1 = hash01(iu * 59 + 9);
                let h2 = hash01(iu * 157 + 31);
                let dir = if i % 2 == 0 { 1.0 } else { -1.0 };
                let th = h1 * TAU + t * (0.15 + 0.2 * h2) * dir;
                let rr = geom.r_disc * (0.72 + 0.32 * h2);
                let x = geom.cx + th.cos() * rr;
                let y = geom.cy + th.sin() * rr;
                let tw = 0.5 + 0.5 * (t * 2.0 + i as f32 * 1.4).sin();
                let a = (0.28 + 0.45 * tw) * (0.55 + 0.45 * act);
                add(x, y, dp(1.0 + 1.3 * h1), a, 0xCFE0FF, if i % 3 == 0 { 1 } else { 0 });
            }
        }
        "sakura" => {
            // 10 розовых лепестков падают с покачиванием.
            for i in 0..10 {
                let iu = i as u32;
                let h1 = hash01(iu * 83 + 7);
                let h2 = hash01(iu * 167 + 29);
                let ph = fract1(t * (0.10 + 0.12 * h1) + h2);
                let x0 = geom.cx + (h1 - 0.5) * geom.r_disc * 1.55;
                let x = x0
                    + dp(14.0) * (t * 1.3 + i as f32 * 1.7).sin()
                    + dp(7.0) * (ph * TAU + i as f32).cos();
                let y0 = geom.cy - geom.r_disc * 0.65 + h2 * geom.r_disc * 0.25;
                let y = y0 + ph * geom.r_disc * 1.15;
                let wob = 0.7 + 0.3 * (t * 1.1 + i as f32).sin();
                let fade = (0.45 + 0.55 * (PI * ph).sin().abs()).clamp(0.0, 1.0);
                let a = (0.78 + 0.22 * h1) * fade * (0.6 + 0.4 * act);
                let rgb = if i % 2 == 0 { 0xFFC2D2 } else { 0xFFAEC6 };
                add(x, y, dp(3.6) * (0.85 + 0.25 * wob), a, rgb, 4);
            }
        }
        "steampunk" => {
            // 12 оранжево-жёлтых искр вылетают из-под иглы вверх-влево.
            for i in 0..12 {
                let iu = i as u32;
                let h1 = hash01(iu * 97 + 13);
                let h2 = hash01(iu * 211 + 41);
                let ph = fract1(t * (0.45 + 0.35 * h1) + h2);
                let vx = -dp(18.0 + 26.0 * h1);
                let vy = -dp(34.0 + 30.0 * h2);
                let g = dp(65.0);
                let x = geom.tip.0 + vx * ph + dp(5.0) * (ph * 6.0 + i as f32).sin();
                let y = geom.tip.1 + vy * ph + 0.5 * g * ph * ph;
                let a = (1.0 - ph).powf(0.7) * (0.66 + 0.34 * h2) * (0.65 + 0.35 * act);
                let rgb = if i % 3 == 0 { 0xFFD060 } else { 0xFFB347 };
                add(x, y, dp(1.3 + 1.4 * h1), a, rgb, if i % 4 == 0 { 1 } else { 0 });
            }
        }
        "space" => {
            // 10 мерцающих звёзд вокруг пластинки.
            for i in 0..10 {
                let iu = i as u32;
                let h1 = hash01(iu * 73 + 5);
                let h2 = hash01(iu * 149 + 31);
                let h3 = hash01(iu * 233 + 17);
                let dir = if i % 2 == 0 { 1.0 } else { -1.0 };
                let th = h1 * TAU + t * (0.03 + 0.05 * h2) * dir;
                let rr = geom.r_disc * (0.95 + 0.55 * h3);
                let x = geom.cx + th.cos() * rr;
                let y = geom.cy + th.sin() * rr;
                let tw = 0.45 + 0.55 * (t * 2.4 + i as f32 * 1.7).sin().abs();
                let a = tw * (0.5 + 0.35 * act);
                add(x, y, dp(0.8 + 1.2 * h2) * (0.7 + 0.5 * tw), a, 0xFFFFFF, if i % 2 == 0 { 1 } else { 0 });
            }
            // Комета: ядро + хвост из 10 затухающих точек на орбите вокруг пивота.
            let orbit = geom.arm_len * 1.12;
            let th = (t * (0.5 + 0.7 * e)).rem_euclid(TAU) + 0.8;
            for k in 0..=10u32 {
                let a_k = th - k as f32 * 0.035;
                let x = geom.pivot.0 + orbit * a_k.cos();
                let y = geom.pivot.1 + orbit * a_k.sin();
                if k == 0 {
                    let r = dp(2.6) * (1.0 + 0.15 * p);
                    add(x, y, r, 1.0, 0xFFFFFF, 0);
                } else {
                    let f = 1.0 - k as f32 / 11.0;
                    let a = (0.72 * f * f + 0.05) * (0.55 + 0.45 * act);
                    add(x, y, dp(1.9) * f + dp(0.35), a, 0x9FB4FF, 0);
                }
            }
        }
        "carbon" => {
            // 8 белых штрихов-линий бегут вдоль трубы к игле.
            for i in 0..8 {
                let iu = i as u32;
                let ph = fract1(t * 2.2 + i as f32 / 8.0);
                // Штрихи идут параллельно трубе, слегка смещаясь в стороны,
                // чтобы белые линии читались и поверх светлого тонарма.
                let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                let off = side * dp(2.2 + 2.4 * hash01(iu * 37 + 5));
                let x = lerp(geom.arm_mid.0, geom.tip.0, ph) - geom.ang.sin() * off;
                let y = lerp(geom.arm_mid.1, geom.tip.1, ph) + geom.ang.cos() * off;
                let len = dp(16.0 + 10.0 * hash01(iu * 71 + 9));
                let a = (0.25 + 0.60 * ph) * (0.60 + 0.40 * act);
                add(x, y, len, a, 0xFFFFFF, 3);
            }
        }
        _ => {}
    }
}

/// Рисует эффекты тонарма `skin_id` (id из `TONEARM_SKINS`).
pub fn paint(g: &G, skin_id: &str, geom: &FxGeom, drive: &VizDrive, dpi: u32) {
    if !g.is_valid() {
        return;
    }
    let t = drive.t;
    let e = drive.energy.clamp(0.0, 1.0);
    let p = drive.pulse.clamp(0.0, 1.0);
    let act = 0.35 + 0.65 * e;
    if !drive.active && e < 0.005 {
        return;
    }
    let sp = |v: i32| s(v, dpi) as f32;
    let dp = |v: f32| v * dpi as f32 / 96.0;

    // Фоновые элементы: свечения, вспышки, гирлянда, молнии, дымка.
    match skin_id {
        "chrome" => {
            g.draw_glow(geom.tip.0, geom.tip.1, sp(26), 0xBFD8FF, 0.18 * act + 0.10 * p);
        }
        "classic" => {
            g.draw_glow(geom.tip.0, geom.tip.1, sp(30), 0xFFC87A, 0.22 * act + 0.12 * p);
        }
        "photo" => {
            let ph = fract1(t / 2.4);
            if ph < 0.10 {
                let a = 1.0 - ph / 0.10;
                g.draw_glow(geom.pivot.0, geom.pivot.1, sp(40), 0xFFFFFF, 0.6 * a);
                let w = dp(1.2).max(0.8);
                for i in 0..6 {
                    let ang = i as f32 * TAU / 6.0 + 0.35;
                    let len = dp(14.0 + 12.0 * hash01(i * 71 + 3)) * (0.8 + 0.2 * a);
                    let (ca, sa) = (ang.cos(), ang.sin());
                    let inner = sp(6);
                    g.draw_line_f(
                        geom.pivot.0 + ca * inner,
                        geom.pivot.1 + sa * inner,
                        geom.pivot.0 + ca * (inner + len),
                        geom.pivot.1 + sa * (inner + len),
                        argb(a * 0.8, 0xFFFFFF),
                        w,
                    );
                }
            }
        }
        "crystal" => {
            g.draw_glow(geom.pivot.0, geom.pivot.1, sp(34), 0xCFE4FF, 0.16 * act);
        }
        "gold" => {
            g.draw_glow(geom.tip.0, geom.tip.1, sp(28), 0xFFD27A, 0.20 * act + 0.10 * p);
        }
        "woodbrass" => {
            g.draw_glow(geom.tip.0, geom.tip.1, sp(28), 0xFFC98A, 0.16 * act);
        }
        "neon" => {
            let a = (0.16 + 0.30 * p + 0.20 * e).clamp(0.0, 0.9);
            for k in 0..3 {
                let u = 0.25 + 0.25 * k as f32;
                let x = lerp(geom.arm_mid.0, geom.tip.0, u);
                let y = lerp(geom.arm_mid.1, geom.tip.1, u);
                let rgb = if k == 1 { 0x8A5CFF } else { 0xFF4FD8 };
                g.draw_glow(x, y, sp(24), rgb, a);
            }
            if p > 0.35 {
                let seed = (t * 12.0).max(0.0) as u32;
                let u = 0.25 + 0.5 * hash01(seed + 3);
                let mut px = lerp(geom.arm_mid.0, geom.tip.0, u);
                let mut py = lerp(geom.arm_mid.1, geom.tip.1, u);
                let side = if hash01(seed + 4) > 0.5 { 1.0 } else { -1.0 };
                let base_dir = geom.ang + side * PI * 0.55;
                let seg_len = dp(3.5 + 4.0 * hash01(seed + 5));
                let bolt_a = (0.45 + 0.45 * p).clamp(0.0, 0.95);
                let w = dp(1.2).max(0.8);
                for j in 0..4 {
                    let jit = (hash01(seed + 11 + j) - 0.5) * 0.9;
                    let a2 = base_dir + jit;
                    let nx = px + a2.cos() * seg_len;
                    let ny = py + a2.sin() * seg_len;
                    g.draw_line_f(px, py, nx, ny, argb(bolt_a, 0xE8F0FF), w);
                    px = nx;
                    py = ny;
                }
            }
        }
        "newyear" => {
            g.draw_glow(geom.tip.0, geom.tip.1, sp(26), 0xFFE08A, 0.14 * act);
            let cols = [0xFF3B30u32, 0x34C759, 0xFFD60A, 0x5AC8FA];
            for i in 0..8 {
                let u = i as f32 / 7.0;
                let x = lerp(geom.pivot.0, geom.tip.0, u);
                let y = lerp(geom.pivot.1, geom.tip.1, u);
                let br = 0.35 + 0.65 * (0.5 + 0.5 * (t * 4.0 + i as f32 * 1.3).sin());
                let rgb = cols[i % 4];
                g.draw_glow(x, y, sp(9), rgb, (0.25 * br * (0.5 + 0.5 * act)).clamp(0.0, 1.0));
                g.fill_ellipse_f(x, y, dp(2.2), dp(2.2), argb(0.45 + 0.5 * br, rgb));
            }
        }
        "moon" => {
            g.draw_glow(geom.pivot.0, geom.pivot.1, sp(32), 0xCFE0FF, 0.16 * act);
        }
        "sakura" => {
            g.draw_glow(geom.pivot.0, geom.pivot.1, sp(30), 0xFFB7C8, 0.14 * act);
        }
        "steampunk" => {
            for i in 0..3 {
                let h = hash01(i * 97 + 31);
                let ph = fract1(t * (0.18 + 0.10 * h) + h * 0.6);
                let x = geom.tip.0 - dp(8.0 + 14.0 * h) + dp(12.0) * (ph * 5.0).sin() * 0.6;
                let y = geom.tip.1 - dp(10.0) - ph * dp(40.0);
                let a = 0.14 * (1.0 - ph).clamp(0.0, 1.0) * (0.65 + 0.35 * act);
                g.draw_glow(x, y, sp(30), 0x8A8578, a);
            }
        }
        "space" => {
            let orbit = geom.arm_len * 1.12;
            let th = (t * (0.5 + 0.7 * e)).rem_euclid(TAU) + 0.8;
            let nx = geom.pivot.0 + orbit * th.cos();
            let ny = geom.pivot.1 + orbit * th.sin();
            let ga = (0.18 + 0.32 * p + 0.12 * e).clamp(0.0, 0.8) * (0.6 + 0.4 * act);
            g.draw_glow(nx, ny, sp(26), 0x9FB4FF, ga);
            g.draw_glow(geom.pivot.0, geom.pivot.1, sp(24), 0x9FB4FF, 0.12 * act);
        }
        "carbon" => {
            g.draw_glow(geom.tip.0, geom.tip.1, sp(24), 0xFF5A36, 0.12 * act + 0.28 * p);
        }
        _ => {
            g.draw_glow(geom.tip.0, geom.tip.1, sp(26), 0xFFFFFF, 0.16 * act + 0.20 * p);
        }
    }

    let mut buf = ParticleBuf::default();
    particles_into(skin_id, geom, t, e, p, dpi, &mut buf);
    let dir = (geom.ang.cos(), geom.ang.sin());
    for i in 0..buf.len {
        let part = buf.items[i];
        let col = argb(part.alpha, part.rgb);
        match part.kind {
            1 => {
                let r = part.r;
                g.draw_line_f(part.x - r * 1.8, part.y, part.x + r * 1.8, part.y, col, 1.0);
                g.draw_line_f(part.x, part.y - r * 1.1, part.x, part.y + r * 1.1, col, 1.0);
                g.fill_ellipse_f(part.x, part.y, r * 0.85, r * 0.85, col);
            }
            2 => {
                let r = part.r;
                let pts = [
                    (part.x, part.y - r),
                    (part.x + r * 0.62, part.y),
                    (part.x, part.y + r),
                    (part.x - r * 0.62, part.y),
                ];
                g.fill_poly_f(&pts, col);
            }
            3 => {
                let len = part.r;
                let x2 = part.x - dir.0 * len;
                let y2 = part.y - dir.1 * len;
                g.draw_line_f(x2, y2, part.x, part.y, col, dp(1.8).max(0.9));
            }
            4 => {
                let r = part.r;
                g.fill_ellipse_f(part.x, part.y, r, r * 0.58, col);
            }
            _ => {
                g.fill_ellipse_f(part.x, part.y, part.r, part.r, col);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw;

    fn geom() -> FxGeom {
        let (cx, cy, r_disc) = (800.0, 500.0, 220.0);
        let pivot = (950.0, 250.0);
        let ang = 2.2f32;
        let arm_len = r_disc * 0.8;
        let dir = (ang.cos(), ang.sin());
        let arm_mid = (pivot.0 + dir.0 * arm_len * 0.45, pivot.1 + dir.1 * arm_len * 0.45);
        let tip = (pivot.0 + dir.0 * arm_len * 0.92, pivot.1 + dir.1 * arm_len * 0.92);
        FxGeom { cx, cy, r_disc, pivot, ang, arm_len, arm_mid, tip, w: 1280, h: 800 }
    }

    #[test]
    fn all_skins_produce_finite_particles() {
        let geom = geom();
        for skin in &draw::TONEARM_SKINS {
            for &t in &[0.0f32, 0.37, 5.0, 1234.5] {
                for &e in &[0.0f32, 0.5, 1.0] {
                    for &p in &[0.0f32, 1.0] {
                        let mut buf = ParticleBuf::default();
                        particles_into(skin.id, &geom, t, e, p, 96, &mut buf);
                        assert!(buf.len <= 24, "{}: too many particles {}", skin.id, buf.len);
                        assert!(buf.len > 0, "{}: no particles", skin.id);
                        for part in &buf.items[..buf.len] {
                            assert!(part.x.is_finite() && part.y.is_finite(), "{}: non-finite xy", skin.id);
                            assert!(part.r.is_finite() && part.r > 0.0, "{}: bad radius", skin.id);
                            assert!(part.alpha.is_finite() && (0.0..=1.0).contains(&part.alpha), "{}: bad alpha", skin.id);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn deterministic() {
        let geom = geom();
        for skin in &draw::TONEARM_SKINS {
            let mut a = ParticleBuf::default();
            let mut b = ParticleBuf::default();
            particles_into(skin.id, &geom, 12.345, 0.7, 0.4, 120, &mut a);
            particles_into(skin.id, &geom, 12.345, 0.7, 0.4, 120, &mut b);
            assert_eq!(a.len, b.len);
            assert_eq!(&a.items[..a.len], &b.items[..b.len], "{}", skin.id);
        }
    }

    #[test]
    fn unknown_skin_is_safe() {
        let geom = geom();
        let mut buf = ParticleBuf::default();
        particles_into("nope", &geom, 1.0, 0.5, 0.5, 96, &mut buf);
        assert!(buf.len <= 24);
    }

    #[test]
    fn bounded() {
        let geom = geom();
        for skin in &draw::TONEARM_SKINS {
            for &t in &[0.0f32, 0.37, 5.0, 1234.5] {
                for &e in &[0.0f32, 0.5, 1.0] {
                    for &p in &[0.0f32, 1.0] {
                        let mut buf = ParticleBuf::default();
                        particles_into(skin.id, &geom, t, e, p, 144, &mut buf);
                        for part in &buf.items[..buf.len] {
                            assert!(
                                (part.x - geom.cx).abs() <= geom.r_disc * 2.0
                                    && (part.y - geom.cy).abs() <= geom.r_disc * 2.0,
                                "{} particle escapes bounds: {}",
                                skin.id,
                                part.x
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn hash01_range() {
        for i in 0..10_000u32 {
            let v = hash01(i.wrapping_mul(2654435761));
            assert!((0.0..=1.0).contains(&v), "hash out of range: {v}");
        }
    }

    #[test]
    #[ignore]
    fn paint_cost_budget() {
        use std::time::Instant;
        let geom = FxGeom {
            cx: 820.0,
            cy: 470.0,
            r_disc: 360.0,
            pivot: (1060.0, 210.0),
            ang: 2.25,
            arm_len: 360.0 * 0.80,
            arm_mid: (1060.0 + 2.25f32.cos() * 288.0 * 0.45, 210.0 + 2.25f32.sin() * 288.0 * 0.45),
            tip: (1060.0 + 2.25f32.cos() * 288.0 * 0.92, 210.0 + 2.25f32.sin() * 288.0 * 0.92),
            w: 1457,
            h: 903,
        };
        let base = VizDrive { spec: [0.0; 24], energy: 0.65, pulse: 0.8, t: 0.0, active: true, ..VizDrive::default() };
        let frames = 24u32;
        let mut total_us = 0.0f64;
        let mut worst_us = 0.0f64;
        let mut count = 0u32;
        for skin in &draw::TONEARM_SKINS {
            let mut sum_ns = 0u128;
            draw::render_argb(1457, 903, |g| {
                for k in 0..frames {
                    let d = VizDrive { t: 1.0 + k as f32 * 0.016, ..base };
                    let st = Instant::now();
                    paint(g, skin.id, &geom, &d, 120);
                    sum_ns += st.elapsed().as_nanos();
                }
            });
            let avg = sum_ns as f64 / frames as f64 / 1000.0;
            println!("tonearm_fx {:>10}: {:>7.1} us/frame", skin.id, avg);
            total_us += avg;
            worst_us = worst_us.max(avg);
            count += 1;
        }
        println!("tonearm_fx average: {:.1} us/frame, worst: {:.1} us/frame", total_us / count as f64, worst_us);
        assert!(total_us / count as f64 <= 1500.0, "effect budget exceeded: {:.1} us", total_us / count as f64);
    }

    #[test]
    #[ignore]
    fn render_preview_sheet() {
        use crate::ui::draw::{Font, TextFlags};
        use crate::ui::theme;
        use crate::ui::Rect;
        let (cell_w, cell_h, cols) = (360, 250, 4);
        let rows = (draw::TONEARM_SKINS.len() as i32 + cols - 1) / cols;
        let (w, h) = (cell_w * cols, cell_h * rows + 44);
        let dst = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("tonearm_fx_preview.png");
        draw::draw_dib_to_png(w, h, |g| {
            g.fill_rect(Rect::new(0, 0, w, h), 0xFF121216);
            let title = Font::new(20.0, true);
            g.text("ym-rs · эффекты тонармов", &title, Rect::new(16, 8, w - 32, 28), 0xFFF2F2F4, TextFlags::LEFT | TextFlags::VCENTER);
            for (i, skin) in draw::TONEARM_SKINS.iter().enumerate() {
                let ox = (i as i32 % cols) * cell_w;
                let oy = 44 + (i as i32 / cols) * cell_h;
                g.fill_round(Rect::new(ox + 8, oy + 8, cell_w - 16, cell_h - 16), 14.0, 0xFF1B1B21);
                let cx = ox as f32 + cell_w as f32 * 0.5;
                let cy = oy as f32 + cell_h as f32 * 0.52;
                let r_disc = 74.0f32;
                let pivot = (cx + 86.0, cy - 74.0);
                let ang = 2.24f32;
                let arm_len = r_disc * 0.80;
                let dir = (ang.cos(), ang.sin());
                let arm_mid = (pivot.0 + dir.0 * arm_len * 0.45, pivot.1 + dir.1 * arm_len * 0.45);
                let tip = (pivot.0 + dir.0 * arm_len * 0.92, pivot.1 + dir.1 * arm_len * 0.92);
                // Условная пластинка и тонарм под эффектами.
                g.fill_ellipse(Rect::new((cx - r_disc) as i32, (cy - r_disc) as i32, (r_disc * 2.0) as i32, (r_disc * 2.0) as i32), 0xFF0C0C10);
                g.stroke_ellipse(Rect::new((cx - r_disc) as i32, (cy - r_disc) as i32, (r_disc * 2.0) as i32, (r_disc * 2.0) as i32), 0xFF343844, 1.5);
                g.stroke_ellipse(Rect::new((cx - r_disc * 0.62) as i32, (cy - r_disc * 0.62) as i32, (r_disc * 1.24) as i32, (r_disc * 1.24) as i32), theme::ACCENT, 2.0);
                g.draw_line_f(pivot.0, pivot.1, pivot.0 + dir.0 * arm_len, pivot.1 + dir.1 * arm_len, 0xFFD8DCE8, 4.0);
                g.fill_ellipse_f(pivot.0, pivot.1, 9.0, 9.0, 0xFF9AA3B8);
                let geom = FxGeom { cx, cy, r_disc, pivot, ang, arm_len, arm_mid, tip, w, h };
                let t = if skin.id == "photo" { 2.42 } else { 1.35 + i as f32 * 0.73 };
                let drive = VizDrive { spec: [0.0; 24], energy: 0.72, pulse: 0.85, t, active: true, ..VizDrive::default() };
                paint(g, skin.id, &geom, &drive, 96);
                let f_small = Font::new(12.0, true);
                let f_id = Font::new(9.5, false);
                g.text(skin.title, &f_small, Rect::new(ox + 20, oy + cell_h - 38, 120, 16), 0xFFF2F2F4, TextFlags::LEFT | TextFlags::VCENTER);
                g.text(skin.id, &f_id, Rect::new(ox + 142, oy + cell_h - 38, cell_w - 160, 16), 0xFF9A9AA6, TextFlags::LEFT | TextFlags::VCENTER);
            }
        }, &dst).expect("preview sheet png");
        println!("preview saved: {}", dst.display());
    }

    #[test]
    fn paint_renders_visible_pixels_for_every_skin() {
        let geom = FxGeom {
            cx: 110.0,
            cy: 110.0,
            r_disc: 60.0,
            pivot: (160.0, 50.0),
            ang: 2.2,
            arm_len: 60.0 * 0.8,
            arm_mid: (140.0, 85.0),
            tip: (169.0, 89.0),
            w: 220,
            h: 220,
        };
        let drive = VizDrive { spec: [0.0; 24], energy: 0.6, pulse: 0.8, t: 1.234, active: true, ..VizDrive::default() };
        for skin in &draw::TONEARM_SKINS {
            let pixels = draw::render_argb(220, 220, |g| {
                paint(g, skin.id, &geom, &drive, 96);
            });
            assert!(pixels.iter().any(|&px| px != 0), "{}: paint drew nothing", skin.id);
        }
        // Неизвестный скин тоже рисует только свечение и не падает.
        let pixels = draw::render_argb(220, 220, |g| {
            paint(g, "unknown-skin", &geom, &drive, 96);
        });
        assert!(pixels.iter().any(|&px| px != 0));
        // На паузе (active=false, energy=0) не рисуем ничего.
        let idle = VizDrive { spec: [0.0; 24], energy: 0.0, pulse: 0.0, t: 9.0, active: false, ..VizDrive::default() };
        for skin in &draw::TONEARM_SKINS {
            let pixels = draw::render_argb(220, 220, |g| {
                paint(g, skin.id, &geom, &idle, 96);
            });
            assert!(pixels.iter().all(|&px| px == 0), "{}: drew on pause", skin.id);
        }
    }
}
