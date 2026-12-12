//! Smooth exponential scroll interpolation for scrollable Island lists.
//!
//! Keeps authoritative `Service` scroll offsets untouched while gliding the rendered visual
//! offset smoothly toward the target at display refresh rate, snapping cleanly on first draw,
//! after idle gaps, or when reduced motion is enabled.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use kanade_runtime::MutexExt;

use crate::config;
use crate::island::motion::Mode;

// Frame-rate-independent exponential smoothing time constant (~45ms snappy macOS glide).
const TAU_SECS: f32 = 0.045;

// Snap to target once within 0.35 logical pixels so we stop requesting frames cleanly.
const SETTLE_PX: f32 = 0.35;

// If a list has not been drawn for longer than this gap, snap immediately with no fly-in.
const STALE_GAP: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy)]
struct State {
    current: f32,
    last_target: f32,
    last_at: Instant,
}

static STATES: LazyLock<Mutex<HashMap<&'static str, State>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn clamp_bounds(target: f32, most: f32) -> (f32, f32) {
    let max = if most.is_finite() { most.max(0.0) } else { 0.0 };
    let clamped = if target.is_finite() {
        target.clamp(0.0, max)
    } else {
        0.0
    };

    (clamped, max)
}

fn step(key: &'static str, target: f32, most: f32, now: Instant, reduced: bool) -> (f32, bool) {
    let (target, max) = clamp_bounds(target, most);
    let mut states = STATES.locked();

    let snap = reduced
        || states
            .get(key)
            .is_none_or(|state| now.saturating_duration_since(state.last_at) > STALE_GAP);

    if snap {
        states.insert(
            key,
            State {
                current: target,
                last_target: target,
                last_at: now,
            },
        );
        return (target, false);
    }

    let state = states.get_mut(key).expect("state checked above");
    state.current = state.current.clamp(0.0, max);

    let dt = now.saturating_duration_since(state.last_at).as_secs_f32();
    if dt > 0.0 {
        let alpha = 1.0 - (-dt / TAU_SECS).exp();
        state.current = (state.current + (target - state.current) * alpha).clamp(0.0, max);
    }

    state.last_target = target;
    state.last_at = now;

    if (target - state.current).abs() <= SETTLE_PX {
        state.current = target;
        (target, false)
    } else {
        (state.current, true)
    }
}

/// Returns the smoothed visual scroll offset for `key`, clamped to `[0.0, most]`, and requests
/// another frame while still gliding toward `target`.
pub(crate) fn visual(key: &'static str, target: f32, most: f32, now: Instant) -> f32 {
    let reduced = config::get().island.motion == Mode::Reduced;
    let (offset, moving) = step(key, target, most, now, reduced);

    if moving {
        kanade_runtime::request_frame();
    }

    offset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_call_snaps_to_target() {
        let now = Instant::now();
        let (offset, moving) = step("test::first_call", 120.0, 400.0, now, false);

        assert_eq!(offset, 120.0);
        assert!(!moving);
    }

    #[test]
    fn small_dt_interpolates_smoothly_and_converges() {
        let mut now = Instant::now();
        let key = "test::smooth_glide";

        let (start, moving) = step(key, 0.0, 500.0, now, false);
        assert_eq!(start, 0.0);
        assert!(!moving);

        // One 144Hz frame (~7ms) toward 200px should glide partway and request another frame.
        now += Duration::from_millis(7);
        let (mid, moving) = step(key, 200.0, 500.0, now, false);
        assert!(
            mid > 0.0 && mid < 200.0,
            "expected interpolation, got {mid}"
        );
        assert!(moving);

        let mut prev = mid;
        let mut settled = false;
        for _ in 0..80 {
            now += Duration::from_millis(7);
            let (next, still_moving) = step(key, 200.0, 500.0, now, false);
            assert!(next >= prev && next <= 200.0);
            prev = next;
            if !still_moving {
                settled = true;
                break;
            }
        }

        assert!(settled, "expected scroll to settle within 80 frames");
        assert_eq!(prev, 200.0);
    }

    #[test]
    fn stale_gap_snaps_cleanly_without_fly_in() {
        let t0 = Instant::now();
        let key = "test::stale_gap";

        let (first, _) = step(key, 180.0, 400.0, t0, false);
        assert_eq!(first, 180.0);

        // Reopening after >500ms snaps directly to the new target (e.g. 0.0).
        let t1 = t0 + Duration::from_millis(600);
        let (reopened, moving) = step(key, 0.0, 400.0, t1, false);
        assert_eq!(reopened, 0.0);
        assert!(!moving);
    }

    #[test]
    fn reduced_motion_and_bounds_clamp() {
        let t0 = Instant::now();
        let key = "test::reduced_and_clamp";

        let (first, moving) = step(key, 50.0, 100.0, t0, false);
        assert_eq!(first, 50.0);
        assert!(!moving);

        let t1 = t0 + Duration::from_millis(7);
        let (snapped, moving) = step(key, 150.0, 100.0, t1, true);
        assert_eq!(snapped, 100.0);
        assert!(!moving);

        let t2 = t1 + Duration::from_millis(7);
        let (clamped_low, moving) = step(key, -20.0, 100.0, t2, true);
        assert_eq!(clamped_low, 0.0);
        assert!(!moving);
    }
}
