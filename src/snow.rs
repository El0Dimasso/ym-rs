//! Декоративный снегопад (1 декабря — 28 февраля): чистая симуляция без Win32.
//! Рисует её `src/ui/snow_layer.rs`, а тикает `TIMER_ANIM` → `App::snow_step`.

/// Семя детерминированного ГПСЧ (xorshift64): одинаковый «узор» при каждом старте.
const SEED: u64 = 0x5EED_2026_1201;

// --- сезон ---------------------------------------------------------------

/// Снег идёт с 1 декабря по 28 февраля включительно (29 февраля в високосный
/// год — уже без снега: пользователь сказал буквально «по 28 февраля»).
pub fn season_active(month: u32, day: u32) -> bool {
    month == 12 || month == 1 || (month == 2 && day <= 28)
}

/// `"YYYY-MM-DD"` → `(месяц, день)`.
pub fn month_day(date: &str) -> Option<(u32, u32)> {
    let mut it = date.split('-');
    let _year: u32 = it.next()?.parse().ok()?;
    let month: u32 = it.next()?.parse().ok()?;
    let day: u32 = it.next()?.parse().ok()?;
    Some((month, day))
}

/// Сезон по локальному времени из `listen::now_stamp()` (`Stamp { date: "YYYY-MM-DD", .. }`).
pub fn in_season(stamp: &crate::listen::Stamp) -> bool {
    month_day(&stamp.date)
        .map(|(m, d)| season_active(m, d))
        .unwrap_or(false)
}

// --- снежинки ------------------------------------------------------------

/// Одна снежинка. Координаты и скорости — в аппаратно-независимых пикселях (dp, 1/96").
#[derive(Clone, Debug, PartialEq)]
pub struct Flake {
    pub x: f32,            // центр по горизонтали, dp
    pub y: f32,            // центр по вертикали, dp
    pub r: f32,            // радиус, dp
    pub vy: f32,           // скорость падения, dp/с
    pub sway: f32,         // амплитуда бокового покачивания, dp/с
    pub phase: f32,        // фаза покачивания и мерцания, рад
    pub twinkle_freq: f32, // частота мерцания, рад/с
    pub alpha: f32,        // базовая непрозрачность 0..1
    pub depth: f32,        // 0 — дальний план (мелкий, медленный), 1 — ближний
}

/// Снегопад: пул снежинок, детерминированный ГПСЧ, время `t` в секундах.
pub struct Snow {
    w: f32,
    h: f32,
    t: f32,
    flakes: Vec<Flake>,
    rng: u64,
}

impl Snow {
    pub fn new(w: f32, h: f32) -> Self {
        let w = w.max(1.0);
        let h = h.max(1.0);
        let mut s = Snow { w, h, t: 0.0, flakes: Vec::new(), rng: SEED };
        let n = Self::target_count(w, h);
        for _ in 0..n {
            let mut f = spawn_top(w, &mut s.rng);
            // стартовый разброс по всей высоте, чтобы снег шёл сразу, а не «высыпался» сверху
            f.y = rand(&mut s.rng) * (h + 40.0) - 20.0;
            s.flakes.push(f);
        }
        s
    }

    /// Сколько снежинок держим для окна w×h (dp): ~1 на 17 000 dp², от 28 до 110.
    pub fn target_count(w: f32, h: f32) -> usize {
        ((w * h / 17_000.0).round() as usize).clamp(28, 110)
    }

    pub fn resize(&mut self, w: f32, h: f32) {
        self.w = w.max(1.0);
        self.h = h.max(1.0);
        let target = Self::target_count(self.w, self.h);
        let mut rng = self.rng;
        while self.flakes.len() < target {
            let mut f = spawn_top(self.w, &mut rng);
            f.y = rand(&mut rng) * (self.h + 40.0) - 20.0;
            self.flakes.push(f);
        }
        self.flakes.truncate(target);
        for f in self.flakes.iter_mut() {
            if f.x > self.w + f.r {
                f.x = rand(&mut rng) * self.w;
            }
            if f.y > self.h + f.r {
                f.y = rand(&mut rng) * self.h;
            }
        }
        self.rng = rng;
    }

    /// Шаг симуляции; `dt` в секундах, клампится в 0..0.1 (после паузы окно не «взрывается»).
    pub fn tick(&mut self, dt: f32) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        if dt <= 0.0 {
            return;
        }
        self.t += dt;
        let t = self.t;
        let w = self.w;
        let h = self.h;
        // ГПСЧ вынесен в локальную переменную: внутри цикла по flakes нельзя
        // одновременно держать &mut self.flakes и звать &mut self-методы.
        let mut rng = self.rng;
        for f in self.flakes.iter_mut() {
            // медленные «порывы ветра» + индивидуальное покачивание
            let wind = (t * 0.17 + f.phase * 0.35).sin() * 9.0 + (t * 0.05).sin() * 5.0;
            f.x += ((t * 0.9 + f.phase).sin() * f.sway + wind * (0.4 + 0.6 * f.depth)) * dt;
            f.y += f.vy * dt;
            let r = f.r;
            if f.x < -r {
                f.x += w + 2.0 * r;
            } else if f.x > w + r {
                f.x -= w + 2.0 * r;
            }
            if f.y - r > h {
                // растворилась за нижним краем — рождается заново сверху
                *f = spawn_top(w, &mut rng);
            }
        }
        self.rng = rng;
    }

    pub fn flakes(&self) -> &[Flake] {
        &self.flakes
    }

    /// Время симуляции, с — для мерцания альфы при отрисовке.
    pub fn time(&self) -> f32 {
        self.t
    }

    #[cfg(test)]
    pub(crate) fn flake_mut(&mut self, i: usize) -> &mut Flake {
        &mut self.flakes[i]
    }
}

// --- ГПСЧ и спавн (свободные функции — см. комментарий в tick) -----------------

fn rand(rng: &mut u64) -> f32 {
    let mut x = *rng;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *rng = x;
    (x >> 32) as f32 / (u32::MAX as f32 + 1.0)
}

/// Новая снежинка над верхним краем (y чуть выше 0).
fn spawn_top(w: f32, rng: &mut u64) -> Flake {
    let depth = rand(rng);
    let r = 1.1 + depth * 2.4 + rand(rng) * 0.5; // 1.1..4.0 dp
    let vy = 18.0 + depth * 38.0 + rand(rng) * 8.0; // 18..64 dp/с
    let sway = 6.0 + depth * 20.0 + rand(rng) * 6.0;
    let alpha = 0.32 + depth * 0.48; // 0.32..0.80
    let twinkle_freq = 0.6 + rand(rng) * 1.8;
    let x = rand(rng) * w;
    let phase = rand(rng) * std::f32::consts::TAU;
    Flake { x, y: -r - rand(rng) * 8.0, r, vy, sway, phase, twinkle_freq, alpha, depth }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn season_boundaries() {
        assert!(season_active(12, 1));
        assert!(season_active(12, 31));
        assert!(season_active(1, 1));
        assert!(season_active(2, 28));
        assert!(!season_active(2, 29)); // буквально «по 28 февраля»
        assert!(!season_active(3, 1));
        assert!(!season_active(11, 30));
        assert!(!season_active(6, 15));
    }

    #[test]
    fn month_day_and_stamp() {
        assert_eq!(month_day("2026-12-29"), Some((12, 29)));
        assert_eq!(month_day("2027-03-01"), Some((3, 1)));
        assert_eq!(month_day("bad"), None);
        let stamp = |date: &str| crate::listen::Stamp { year: 2027, date: date.to_string(), hour: 12, ts: 0 };
        assert!(in_season(&stamp("2027-01-15")));
        assert!(in_season(&stamp("2026-12-01")));
        assert!(!in_season(&stamp("2027-03-01")));
        assert!(!in_season(&stamp("")));
    }

    #[test]
    fn count_bounds() {
        assert_eq!(Snow::target_count(1200.0, 760.0), 54); // 912000/17000 = 53.6 → 54
        assert_eq!(Snow::target_count(300.0, 200.0), 28); // нижний кламп
        assert_eq!(Snow::target_count(3840.0, 2160.0), 110); // верхний кламп
        assert_eq!(Snow::new(1200.0, 760.0).flakes().len(), 54);
    }

    #[test]
    fn flakes_fall_and_stay_in_bounds() {
        let mut s = Snow::new(1000.0, 700.0);
        let n = s.flakes().len();
        for _ in 0..600 {
            s.tick(1.0 / 60.0);
        }
        assert_eq!(s.flakes().len(), n);
        for f in s.flakes() {
            assert!(f.x >= -10.0 && f.x <= 1010.0, "x={}", f.x);
            assert!(f.y >= -60.0 && f.y <= 720.0, "y={}", f.y);
        }
    }

    #[test]
    fn respawns_from_top() {
        let mut s = Snow::new(800.0, 600.0);
        let r = s.flakes()[0].r;
        s.flake_mut(0).y = 600.0 + r + 5.0;
        s.tick(0.016);
        assert!(s.flakes()[0].y < 0.0, "пересев сверху, y={}", s.flakes()[0].y);
    }

    #[test]
    fn deterministic() {
        let mut a = Snow::new(800.0, 600.0);
        let mut b = Snow::new(800.0, 600.0);
        for _ in 0..120 {
            a.tick(0.016);
            b.tick(0.016);
        }
        assert_eq!(a.flakes(), b.flakes());
    }

    #[test]
    fn dt_is_clamped() {
        let mut s = Snow::new(800.0, 600.0);
        let y0 = s.flakes()[0].y;
        let vy = s.flakes()[0].vy;
        s.tick(10.0); // клампится до 0.1 с
        let moved = s.flakes()[0].y - y0;
        assert!(moved <= vy * 0.1 + 0.01, "moved={moved} vy={vy}");
        s.tick(f32::NAN);
        s.tick(-1.0);
    }

    #[test]
    fn resize_changes_count() {
        let mut s = Snow::new(1200.0, 760.0);
        let n0 = s.flakes().len();
        s.resize(500.0, 400.0);
        assert!(s.flakes().len() < n0);
        assert!(s.flakes().len() >= 28);
        s.resize(2000.0, 1400.0);
        assert_eq!(s.flakes().len(), Snow::target_count(2000.0, 1400.0));
    }
}
