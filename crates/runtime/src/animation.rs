/*
 * asks for one more frame after this one; call it from the view while
 * something you move yourself has not arrived, and stop calling it once
 * it has, so the window can rest
 */
pub fn request_frame() {
    moving::set();
}

// maximum delta time accepted by frame-paced motion helpers (50 ms / 20 Hz floor)
// prevents large visual jumps on frame drops while remaining exact at 60/120/144/240Hz+
#[allow(dead_code)]
pub const MAX_FRAME_DT: f32 = 0.05;

// default settling threshold for scalar motion helpers
#[allow(dead_code)]
pub const DEFAULT_EPSILON: f32 = 0.001;

// maximum sub-step for spring integration (~240 Hz) so stiff springs stay stable at any refresh rate
#[allow(dead_code)]
const MAX_SPRING_SUBSTEP: f32 = 1.0 / 240.0;

/// Clamps a frame delta time in seconds to `[0.0, MAX_FRAME_DT]`, rejecting NaN and negative spikes.
#[allow(dead_code)]
#[inline]
pub fn clamp_dt(dt: f32) -> f32 {
    if !dt.is_finite() || dt <= 0.0 {
        0.0
    } else {
        dt.min(MAX_FRAME_DT)
    }
}

/// Requests another frame only when an animation is still in motion, suppressing redundant wakeups
/// once motion settles.
#[allow(dead_code)]
#[inline]
pub fn request_if_moving(is_moving: bool) {
    if is_moving {
        request_frame();
    }
}

/// Frame-rate-independent exponential damping across 60/120/144/240Hz displays.
/// Returns `(next_value, still_moving)` and snaps cleanly to `target` once within `epsilon`.
#[allow(dead_code)]
pub fn damp(current: f32, target: f32, half_life: f32, dt: f32, epsilon: f32) -> (f32, bool) {
    let eps = epsilon.max(0.0);
    if (target - current).abs() <= eps {
        return (target, false);
    }

    let dt = clamp_dt(dt);
    if dt == 0.0 {
        return (current, true);
    }

    if !half_life.is_finite() || half_life <= 0.0 {
        return (target, false);
    }

    let factor = 1.0 - 0.5_f32.powf(dt / half_life);
    let next = current + (target - current) * factor;

    if (target - next).abs() <= eps {
        (target, false)
    } else {
        (next, true)
    }
}

/// Sub-stepped semi-implicit Euler spring step that stays stable and consistent across
/// 60/120/144/240Hz refresh rates. Returns `(next_value, next_velocity, still_moving)`.
#[allow(dead_code)]
pub fn step_spring(
    value: f32,
    velocity: f32,
    target: f32,
    stiffness: f32,
    damping: f32,
    dt: f32,
    epsilon: f32,
) -> (f32, f32, bool) {
    let eps = epsilon.max(0.0);
    if (target - value).abs() <= eps && velocity.abs() <= eps {
        return (target, 0.0, false);
    }

    let dt = clamp_dt(dt);
    if dt == 0.0 {
        return (value, velocity, true);
    }

    let steps = (dt / MAX_SPRING_SUBSTEP).ceil().max(1.0) as usize;
    let sub_dt = dt / steps as f32;
    let mut x = value;
    let mut v = velocity;

    for _ in 0..steps {
        let accel = (target - x) * stiffness - v * damping;
        v += accel * sub_dt;
        x += v * sub_dt;
    }

    if (target - x).abs() <= eps && v.abs() <= eps {
        (target, 0.0, false)
    } else {
        (x, v, true)
    }
}

/// Smooth cubic ease-out curve clamped to `[0.0, 1.0]`.
#[allow(dead_code)]
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// Smooth cubic ease-in-out curve clamped to `[0.0, 1.0]`.
#[allow(dead_code)]
#[inline]
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let u = -2.0 * t + 2.0;
        1.0 - (u * u * u) * 0.5
    }
}

pub mod moving {
    use std::sync::atomic::{AtomicBool, Ordering};

    // set by any animation the view read that has not arrived yet
    static MOVING: AtomicBool = AtomicBool::new(false);

    #[inline]
    pub fn set() {
        // avoid dirtying the cache line when already marked moving this frame
        if !MOVING.load(Ordering::Relaxed) {
            MOVING.store(true, Ordering::Relaxed);
        }
    }

    // asked once after each view, so the flag only ever describes that view
    #[inline]
    pub fn take() -> bool {
        // fast-path read avoids an atomic RMW on settled frames
        if !MOVING.load(Ordering::Relaxed) {
            return false;
        }
        MOVING.swap(false, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_dt_rejects_invalid_and_caps_frame_drop_spikes() {
        assert_eq!(clamp_dt(f32::NAN), 0.0);
        assert_eq!(clamp_dt(f32::INFINITY), 0.0);
        assert_eq!(clamp_dt(-0.016), 0.0);
        assert_eq!(clamp_dt(0.0), 0.0);
        // 240Hz, 120Hz, 60Hz pass through unclipped
        assert!((clamp_dt(1.0 / 240.0) - 1.0 / 240.0).abs() < 1e-6);
        assert!((clamp_dt(1.0 / 120.0) - 1.0 / 120.0).abs() < 1e-6);
        assert!((clamp_dt(1.0 / 60.0) - 1.0 / 60.0).abs() < 1e-6);
        // 250ms hitch is clamped to MAX_FRAME_DT
        assert_eq!(clamp_dt(0.25), MAX_FRAME_DT);
    }

    #[test]
    fn damp_is_refresh_rate_independent_and_settles() {
        let half_life = 0.08;
        let run = |hz: usize| {
            let dt = 1.0 / hz as f32;
            let mut v = 0.0;
            for _ in 0..(hz / 4) {
                v = damp(v, 100.0, half_life, dt, 0.0001).0;
            }
            v
        };

        let at_60 = run(60);
        let at_120 = run(120);
        let at_240 = run(240);

        assert!((at_60 - at_120).abs() < 0.05, "{at_60} vs {at_120}");
        assert!((at_120 - at_240).abs() < 0.05, "{at_120} vs {at_240}");

        // snaps to target and reports settled once within epsilon
        let (settled, active) = damp(99.9995, 100.0, half_life, 1.0 / 60.0, DEFAULT_EPSILON);
        assert_eq!(settled, 100.0);
        assert!(!active);
    }

    #[test]
    fn spring_converges_and_settles_without_overshooting_wildly() {
        let mut x = 0.0;
        let mut v = 0.0;
        let mut active = true;

        for _ in 0..180 {
            let (nx, nv, m) = step_spring(x, v, 1.0, 260.0, 32.0, 1.0 / 120.0, 0.001);
            x = nx;
            v = nv;
            active = m;
            if !active {
                break;
            }
        }

        assert!(!active, "spring should settle within 1.5s");
        assert_eq!(x, 1.0);
        assert_eq!(v, 0.0);
    }

    #[test]
    fn easing_curves_hit_endpoints_and_clamp() {
        assert_eq!(ease_out_cubic(-1.0), 0.0);
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5);

        assert_eq!(ease_in_out_cubic(-1.0), 0.0);
        assert_eq!(ease_in_out_cubic(0.0), 0.0);
        assert!((ease_in_out_cubic(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(ease_in_out_cubic(1.0), 1.0);
        assert_eq!(ease_in_out_cubic(2.0), 1.0);
    }

    #[test]
    fn moving_flag_sets_and_resets_cleanly() {
        moving::take();
        assert!(!moving::take());

        request_if_moving(false);
        assert!(!moving::take());

        request_if_moving(true);
        assert!(moving::take());
        assert!(!moving::take());
    }
}
