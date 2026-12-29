//! Small easing helpers for UI animations (no external crates).

/// Hover fade duration, ms.
pub const HOVER_MS: f32 = 120.0;
/// View-change slide duration, ms.
pub const VIEW_MS: f32 = 160.0;
/// Time constant for smooth wheel scrolling, ms.
pub const SCROLL_TAU_MS: f32 = 40.0;
/// Time constant for the queue panel slide, ms.
pub const QUEUE_TAU_MS: f32 = 42.0;
/// Длительность «пульса» сердца при лайке, мс.
pub const LIKE_PULSE_MS: f32 = 260.0;

/// Cubic ease-out: fast start, gentle landing. Input clamped to 0..=1.
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Eased progress 0..=1 for `elapsed_ms` out of `dur_ms`.
pub fn progress(elapsed_ms: f32, dur_ms: f32) -> f32 {
    if dur_ms <= 0.0 {
        return 1.0;
    }
    ease_out_cubic(elapsed_ms / dur_ms)
}

/// Frame-rate independent exponential approach of `cur` toward `target`.
pub fn approach(cur: f32, target: f32, dt_ms: f32, tau_ms: f32) -> f32 {
    if tau_ms <= 0.0 || dt_ms <= 0.0 {
        return if tau_ms <= 0.0 { target } else { cur };
    }
    let k = 1.0 - (-dt_ms / tau_ms).exp();
    cur + (target - cur) * k
}

/// Period of the equalizer loop; the phase is taken modulo it so the f32
/// time base stays small enough to animate on real UNIX-millisecond stamps.
pub const EQ_PERIOD_MS: u64 = 60_000;

/// Slow vinyl rotation: 15°/s, one full turn every 24 seconds.
pub const VINYL_DEG_PER_MS: f32 = 0.015;

/// Полная скорость вращения диска мини-плеера, град/мс (22°/с ≈ 16.4 с на оборот).
pub const MINI_SPIN_DEG_PER_MS: f32 = 0.022;
/// Жёсткость пружины выдвижения диска, 1/с (90 % пути ≈ 0.46 с, покой ≈ 1.0 с).
pub const MINI_SLIDE_LAMBDA: f32 = 8.5;
/// Разгон вращения, 1/с (90 % оборотов ≈ 1.0 с, 99 % ≈ 1.7 с).
pub const MINI_SPIN_UP_LAMBDA: f32 = 3.8;
/// Выбег вращения при остановке, 1/с (50 % ≈ 1.05 с, 10 % ≈ 2.4 с, стоп ≈ 3.9 с,
/// докручивает ≈ 27°).
pub const MINI_SPIN_DOWN_LAMBDA: f32 = 1.6;
/// Порог прилипания пружины выдвижения (доля пути) и вращения (град/мс).
pub const MINI_SLIDE_SNAP: f32 = 0.0015;
pub const MINI_SPIN_SNAP: f32 = 0.0003;

/// Один шаг критически демпфированной пружины: точное решение для постоянной
/// цели, поэтому результат не зависит от частоты кадров. `vel` — скорость
/// `cur` в единицах `cur` в секунду, `lambda` — скорость сходимости, 1/с.
pub fn spring_step(cur: f32, vel: f32, target: f32, lambda: f32, dt_s: f32) -> (f32, f32) {
    if dt_s <= 0.0 || lambda <= 0.0 {
        return (cur, vel);
    }
    let p = cur - target;
    let e = (-lambda * dt_s).exp();
    let a = vel + lambda * p;
    (target + (p + a * dt_s) * e, (vel - lambda * a * dt_s) * e)
}

/// `spring_step` с прилипанием: как только значение подошло к цели ближе
/// `snap`, возвращается точная цель и нулевая скорость (пружина «встала»).
pub fn spring_settle(cur: f32, vel: f32, target: f32, lambda: f32, snap: f32, dt_s: f32) -> (f32, f32) {
    let (v, a) = spring_step(cur, vel, target, lambda, dt_s);
    if (v - target).abs() <= snap {
        (target, 0.0)
    } else {
        (v, a)
    }
}

/// Equalizer bar height factor (0.3..=1.0) for bar `bar` at time `now_ms`.
pub fn eq_bar(now_ms: u64, bar: u32) -> f32 {
    let t = (now_ms % EQ_PERIOD_MS) as f32;
    let speed = 0.0045 + 0.0011 * (bar as f32 % 3.0);
    let phase = bar as f32 * 2.1;
    0.3 + 0.7 * (0.5 + 0.5 * (t * speed + phase).sin())
}

/// Horizontal offset of the queue panel sliding in from the right:
/// `t = 0` → `width` (hidden outside), `t = 1` → `0` (docked).
pub fn panel_dx(t: f32, width: i32) -> i32 {
    ((1.0 - t.clamp(0.0, 1.0)) * width as f32).round() as i32
}

/// Position between MCI polls: `base_ms` plus time elapsed since the poll,
/// clamped to the track length (when known).
pub fn interp_position(base_ms: u64, elapsed_ms: u64, len_ms: u64) -> u64 {
    if len_ms == 0 {
        return base_ms;
    }
    base_ms.saturating_add(elapsed_ms).min(len_ms)
}

/// Hover fade amount: 0 if another element is hovered, eased 0..=1 while
/// `elapsed_ms` runs from 0 to `HOVER_MS`, 1 when no start time is known.
pub fn hover_amount(hovered: bool, elapsed_ms: Option<f32>) -> f32 {
    if !hovered {
        return 0.0;
    }
    match elapsed_ms {
        Some(ms) => progress(ms, HOVER_MS),
        None => 1.0,
    }
}

/// Затухание hover после ухода курсора: 1.0 → 0.0 за HOVER_MS.
pub fn hover_leave_amount(elapsed_ms: f32) -> f32 {
    (1.0 - ease_out_cubic(elapsed_ms / HOVER_MS)).clamp(0.0, 1.0)
}

/// Масштаб сердца при лайке: плавная sin-дуга 1.0 → 1.3 → 1.0 за LIKE_PULSE_MS.
pub fn like_pulse_scale(elapsed_ms: f32) -> f32 {
    let p = (elapsed_ms / LIKE_PULSE_MS).clamp(0.0, 1.0);
    if p >= 1.0 {
        1.0
    } else {
        1.0 + 0.3 * (p * std::f32::consts::PI).sin()
    }
}

/// One exponential smoothing step with snapping when already close enough.
pub fn smooth_to(cur: f32, target: f32, dt_ms: f32, tau_ms: f32, snap: f32) -> f32 {
    if (cur - target).abs() <= 0.01 {
        return target;
    }
    let next = approach(cur, target, dt_ms, tau_ms);
    if (next - target).abs() < snap {
        target
    } else {
        next
    }
}

/// Progress-bar position: frozen while paused or not playing, otherwise
/// interpolated from the last MCI poll.
pub fn playback_position(base_ms: u64, elapsed_ms: u64, len_ms: u64, playing: bool, paused: bool) -> u64 {
    if !playing || paused {
        base_ms
    } else {
        interp_position(base_ms, elapsed_ms, len_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_cubic_is_clamped_and_monotonic() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(-1.0), 0.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        let a = ease_out_cubic(0.25);
        let b = ease_out_cubic(0.75);
        assert!(a > 0.25 && a < b && b < 1.0, "fast start then decelerate: {a} {b}");
    }

    #[test]
    fn progress_reaches_one_at_duration() {
        assert_eq!(progress(0.0, VIEW_MS), 0.0);
        assert_eq!(progress(VIEW_MS, VIEW_MS), 1.0);
        assert_eq!(progress(VIEW_MS * 2.0, VIEW_MS), 1.0);
        assert_eq!(progress(10.0, 0.0), 1.0);
        assert!(progress(HOVER_MS / 2.0, HOVER_MS) > 0.5);
    }

    #[test]
    fn sidebar_width_animates_smoothly_to_collapsed_size() {
        let mut w = 232.0f32;
        let mut moved_early = false;
        for step in 0..60 {
            let prev = w;
            w = smooth_to(w, 68.0, 16.0, 55.0, 0.2);
            if step == 9 && w < 200.0 && w > 68.0 {
                moved_early = true;
            }
            assert!(w <= prev + 1e-4, "width must not jump back: {prev} -> {w}");
        }
        assert!(moved_early, "sidebar should visibly move during the first ~160 ms");
        assert_eq!(w, 68.0, "animation must settle exactly at the target");
        assert_eq!(smooth_to(68.0, 232.0, 16.0, 55.0, 0.2) > 68.0, true);
    }

    #[test]
    fn approach_converges_exponentially_and_snaps() {
        let mut v = 0.0f32;
        let mut steps = 0;
        while (v - 1.0).abs() > 0.01 && steps < 100 {
            v = approach(v, 1.0, 16.0, SCROLL_TAU_MS);
            steps += 1;
        }
        assert!((10..=40).contains(&steps), "should converge in a handful of frames, took {steps}");
        assert_eq!(approach(5.0, 5.0, 16.0, SCROLL_TAU_MS), 5.0);
        assert_eq!(approach(0.0, 1.0, 16.0, 0.0), 1.0);
        let a = approach(100.0, 0.0, 16.0, QUEUE_TAU_MS);
        assert!(a < 100.0 && a > 50.0);
    }

    #[test]
    fn eq_bar_stays_in_range_and_varies() {
        for now in [0u64, 137, 1000, 123456] {
            let mut distinct = (0..3).map(|b| eq_bar(now, b)).collect::<Vec<_>>();
            for &v in &distinct {
                assert!((0.15..=1.0).contains(&v), "eq bar out of range: {v}");
            }
            distinct.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            assert!(distinct.len() >= 2, "bars must not all be equal at {now}");
        }
        assert!((eq_bar(1000, 0) - eq_bar(1000, 0)).abs() < 1e-6);
    }

    #[test]
    fn eq_bar_moves_on_real_unix_timestamps() {
        // Real `now_ms()` values are ~1.79e12; f32 would quantize the phase
        // and the bars would freeze. A 40 ms step must visibly change them.
        let t0 = 1_795_000_000_000u64;
        let a = [eq_bar(t0, 0), eq_bar(t0, 1), eq_bar(t0, 2)];
        let b = [eq_bar(t0 + 40, 0), eq_bar(t0 + 40, 1), eq_bar(t0 + 40, 2)];
        assert!(
            a.iter().zip(b.iter()).any(|(x, y)| (x - y).abs() > 0.02),
            "equalizer bars are frozen at real timestamps: {a:?} vs {b:?}"
        );
    }

    #[test]
    fn panel_dx_slides_from_width_to_zero() {
        assert_eq!(panel_dx(0.0, 368), 368);
        assert_eq!(panel_dx(1.0, 368), 0);
        assert_eq!(panel_dx(-1.0, 368), 368);
        assert_eq!(panel_dx(2.0, 368), 0);
        assert_eq!(panel_dx(0.5, 368), 184);
    }

    #[test]
    fn hover_amount_fades_in_and_is_instant_out() {
        assert_eq!(hover_amount(false, Some(50.0)), 0.0);
        assert_eq!(hover_amount(true, None), 1.0);
        assert_eq!(hover_amount(true, Some(0.0)), 0.0);
        assert_eq!(hover_amount(true, Some(HOVER_MS)), 1.0);
        let mid = hover_amount(true, Some(HOVER_MS / 2.0));
        assert!(mid > 0.5 && mid < 1.0, "{mid}");
    }

    #[test]
    fn hover_leave_fades_out() {
        assert!((hover_leave_amount(0.0) - 1.0).abs() < 1e-6);
        let mid = hover_leave_amount(HOVER_MS / 2.0);
        assert!(mid > 0.1 && mid < 0.9, "mid fade {mid}");
        assert_eq!(hover_leave_amount(HOVER_MS), 0.0);
        assert_eq!(hover_leave_amount(HOVER_MS * 2.0), 0.0);
        let mut prev = 1.0f32;
        for step in 1..=10 {
            let v = hover_leave_amount(HOVER_MS * step as f32 / 10.0);
            assert!(v <= prev + 1e-6, "fade must be monotonic: {prev} -> {v}");
            prev = v;
        }
        assert_eq!(prev, 0.0);
    }

    #[test]
    fn like_pulse_scales_and_returns() {
        assert!((like_pulse_scale(0.0) - 1.0).abs() < 1e-6);
        let mid = like_pulse_scale(LIKE_PULSE_MS / 2.0);
        assert!((mid - 1.3).abs() <= 0.01, "mid pulse {mid}");
        assert!((like_pulse_scale(LIKE_PULSE_MS) - 1.0).abs() < 1e-6);
        assert_eq!(like_pulse_scale(LIKE_PULSE_MS * 2.0), 1.0);
        let mut prev = 1.0f32;
        for step in 1..=5 {
            let v = like_pulse_scale(LIKE_PULSE_MS * step as f32 / 10.0);
            assert!(v >= prev - 1e-6, "pulse must rise to the middle");
            prev = v;
        }
        for step in 6..=10 {
            let v = like_pulse_scale(LIKE_PULSE_MS * step as f32 / 10.0);
            assert!(v <= prev + 1e-6, "pulse must fall after the middle");
            prev = v;
        }
        assert_eq!(like_pulse_scale(-10.0), 1.0);
    }

    #[test]
    fn smooth_to_converges_and_snaps() {
        let mut scroll = 0.0f32;
        let mut frames = 0;
        while scroll != 240.0 && frames < 60 {
            scroll = smooth_to(scroll, 240.0, 16.0, SCROLL_TAU_MS, 0.5);
            frames += 1;
        }
        assert_eq!(scroll, 240.0);
        assert!(frames <= 30, "took {frames} frames");
        assert_eq!(smooth_to(100.0, 100.0, 16.0, SCROLL_TAU_MS, 0.5), 100.0);
        let mut q = 0.0f32;
        let mut steps = 0;
        while q != 1.0 && steps < 60 {
            q = smooth_to(q, 1.0, 16.0, QUEUE_TAU_MS, 0.004);
            steps += 1;
        }
        assert_eq!(q, 1.0);
        assert!(steps <= 20, "queue slide took {steps} steps");
    }

    #[test]
    fn playback_position_advances_only_while_playing_and_not_paused() {
        assert_eq!(playback_position(1000, 300, 180_000, true, false), 1300);
        assert_eq!(playback_position(1000, 300, 180_000, false, false), 1000);
        assert_eq!(playback_position(1000, 300, 180_000, true, true), 1000);
        assert_eq!(playback_position(179_900, 300, 180_000, true, false), 180_000);
    }

    #[test]
    fn interp_position_advances_and_clamps_to_length() {
        assert_eq!(interp_position(1000, 250, 180_000), 1250);
        assert_eq!(interp_position(179_900, 500, 180_000), 180_000);
        assert_eq!(interp_position(500, 250, 0), 500);
        assert_eq!(interp_position(500, 0, 0), 500);
    }

    #[test]
    fn spring_step_is_frame_rate_independent() {
        let run = |fps: f32| {
            let mut cur = 0.0f32;
            let mut vel = 0.0f32;
            let steps = (fps * 1.0).round() as usize;
            for _ in 0..steps {
                let (c, v) = spring_step(cur, vel, 1.0, MINI_SLIDE_LAMBDA, 1.0 / fps);
                cur = c;
                vel = v;
            }
            cur
        };
        let a = run(30.0);
        let b = run(60.0);
        let c = run(120.0);
        assert!((a - b).abs() < 1e-4 && (b - c).abs() < 1e-4, "{a} {b} {c}");
        let lambda = MINI_SLIDE_LAMBDA as f64;
        let analytic = (1.0 - (1.0 + lambda) * (-lambda).exp()) as f32;
        assert!((b - analytic).abs() < 1e-3, "{b} vs {analytic}");
        assert_eq!(spring_step(0.3, 0.2, 1.0, MINI_SLIDE_LAMBDA, 0.0), (0.3, 0.2));
    }

    #[test]
    fn spring_slide_soft_start_no_overshoot_settles() {
        let dt = 1.0 / 60.0;
        let mut cur = 0.0f32;
        let mut vel = 0.0f32;
        let mut prev = 0.0f32;
        let mut frames = 0;
        while cur != 1.0 && frames < 200 {
            let (c, v) = spring_settle(cur, vel, 1.0, MINI_SLIDE_LAMBDA, MINI_SLIDE_SNAP, dt);
            if frames == 0 {
                assert!((0.005..=0.02).contains(&c), "first slide frame {c}");
            }
            assert!(c >= prev - 1e-6, "slide went backwards");
            assert!(c <= 1.0001, "slide overshoot {c}");
            assert!(c - prev <= 0.06, "slide jumped by {}", c - prev);
            prev = c;
            cur = c;
            vel = v;
            frames += 1;
        }
        assert_eq!(cur, 1.0);
        assert!(frames as f32 * dt <= 1.2, "slide out took {} s", frames as f32 * dt);

        let mut cur = 1.0f32;
        let mut vel = 0.0f32;
        let mut frames = 0;
        while cur != 0.0 && frames < 200 {
            let (c, v) = spring_settle(cur, vel, 0.0, MINI_SLIDE_LAMBDA, MINI_SLIDE_SNAP, dt);
            assert!(c <= prev.max(1.0) + 1e-6 && c >= -0.0001);
            prev = c;
            cur = c;
            vel = v;
            frames += 1;
        }
        assert_eq!(cur, 0.0);
        assert!(frames as f32 * dt <= 1.2, "slide in took {} s", frames as f32 * dt);
    }

    #[test]
    fn spring_spin_up_reaches_full_speed_smoothly() {
        let dt = 1.0 / 60.0;
        let target = MINI_SPIN_DEG_PER_MS;
        let mut cur = 0.0f32;
        let mut vel = 0.0f32;
        let mut prev = 0.0f32;
        let mut t = 0.0f32;
        let mut reached_90 = None;
        let mut settled = None;
        for frame in 0..200 {
            let (c, v) = spring_settle(cur, vel, target, MINI_SPIN_UP_LAMBDA, MINI_SPIN_SNAP, dt);
            if frame == 0 {
                assert!(c / target < 0.01, "first spin frame fraction {}", c / target);
            }
            assert!(c >= prev - 1e-7, "spin up went backwards");
            assert!(c <= target + 1e-6);
            prev = c;
            cur = c;
            vel = v;
            t += dt;
            if reached_90.is_none() && c >= target * 0.9 {
                reached_90 = Some(t);
            }
            if settled.is_none() && c == target {
                settled = Some(t);
                break;
            }
        }
        assert!(reached_90.unwrap_or(99.0) <= 1.15, "90% spin too late: {reached_90:?}");
        assert!(settled.unwrap_or(99.0) <= 2.0, "spin settle too late: {settled:?}");
    }

    #[test]
    fn spring_spin_down_coasts_and_never_reverses() {
        let dt = 1.0 / 60.0;
        let omega0 = MINI_SPIN_DEG_PER_MS;
        let mut cur = omega0;
        let mut vel = 0.0f32;
        let mut t = 0.0f32;
        let mut angle = 0.0f32;
        let mut stopped = None;
        for _ in 0..400 {
            let (c, v) = spring_settle(cur, vel, 0.0, MINI_SPIN_DOWN_LAMBDA, MINI_SPIN_SNAP, dt);
            assert!(c >= 0.0, "spin reversed: {c}");
            assert!(c <= cur + 1e-7, "spin down sped up");
            angle += cur * dt * 1000.0;
            cur = c;
            vel = v;
            t += dt;
            if cur == 0.0 {
                stopped = Some(t);
                break;
            }
            if (t - 0.5).abs() < dt * 0.5 {
                assert!(cur >= omega0 * 0.60, "spin at 0.5 s too low: {}", cur / omega0);
            }
            if (t - 2.4).abs() < dt * 0.5 {
                assert!(cur <= omega0 * 0.12, "spin at 2.4 s too high: {}", cur / omega0);
            }
        }
        let stopped = stopped.expect("spin never came to rest");
        assert!((2.0..=4.5).contains(&stopped), "spin stopped at {stopped}");
        assert!((20.0..=35.0).contains(&angle), "coast angle {angle}");
    }
}
