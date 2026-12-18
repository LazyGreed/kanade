//! Spring-based scroll interpolation for scrollable Island lists.
//!
//! Keeps authoritative `Service` scroll offsets untouched while gliding the rendered visual
//! offset smoothly toward the target at display refresh rate, snapping cleanly on first draw,
//! after idle gaps, or when reduced motion is enabled.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use kanade_runtime::MutexExt;

use crate::config;
use crate::island::motion::{Mode, Spring};

// Snap to target once within 0.35 logical pixels so we stop requesting frames cleanly.
const SETTLE_PX: f32 = 0.35;

// If a list has not been drawn for longer than this gap, snap immediately with no fly-in.
const STALE_GAP: Duration = Duration::from_millis(500);

struct State {
    spring: Spring<1>,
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

fn step(
    key: &'static str,
    target: f32,
    most: f32,
    now: Instant,
    mode: Mode,
    response: Duration,
) -> (f32, bool) {
    let (target, max) = clamp_bounds(target, most);
    let mut states = STATES.locked();

    let stale_or_missing = states
        .get(key)
        .is_none_or(|state| now.saturating_duration_since(state.last_at) > STALE_GAP);

    if mode == Mode::Reduced || response.is_zero() || stale_or_missing {
        states.insert(
            key,
            State {
                // Reduced frames always snap. Leave a resting spring ready for re-enable.
                spring: Spring::new([target], Mode::Spring),
                last_at: now,
            },
        );
        return (target, false);
    }

    let Some(state) = states.get_mut(key) else {
        return (target, false);
    };
    // Start from the last displayed pose so the first input frame already moves.
    if state.spring.target() != [target] {
        state.spring.follow_bounded(target, response, state.last_at);
    }
    state.last_at = now;
    let current = state
        .spring
        .follow_bounded(target, response, now)
        .clamp(0.0, max);
    if (target - current).abs() <= SETTLE_PX {
        state.spring = Spring::new([target], mode);
        (target, false)
    } else {
        (current, true)
    }
}

/// Returns the smoothed visual scroll offset for `key`, clamped to `[0.0, most]`, and requests
/// another frame while still gliding toward `target`.
pub(crate) fn visual(key: &'static str, target: f32, most: f32, now: Instant) -> f32 {
    let timings = config::get().animation_timings();
    let (offset, moving) = step(
        key,
        target,
        most,
        now,
        timings.motion,
        timings.surface_change,
    );

    if moving {
        kanade_runtime::request_frame();
    }

    offset
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(key: &'static str, target: f32, most: f32, now: Instant, reduced: bool) -> (f32, bool) {
        let mode = if reduced { Mode::Reduced } else { Mode::Spring };
        super::step(
            key,
            target,
            most,
            now,
            mode,
            config::Config::default().animation_timings().surface_change,
        )
    }

    #[test]
    fn faster_scroll_reaches_the_same_offset_in_half_the_time() {
        let now = Instant::now();
        let glide = |key, speed, ms| {
            let response = config::scale_animation(Duration::from_millis(180), speed);
            super::step(key, 0.0, 500.0, now, Mode::Spring, response);
            super::step(
                key,
                200.0,
                500.0,
                now + Duration::from_millis(ms),
                Mode::Spring,
                response,
            )
        };
        assert_eq!(glide("test::normal", 100, 60), glide("test::fast", 200, 30));
    }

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
    fn early_retargets_keep_forward_speed_and_never_cross_a_nearby_target() {
        let start = Instant::now();
        let sample = |key, target, ms| {
            super::step(
                key,
                target,
                1000.0,
                start + Duration::from_millis(ms),
                Mode::Spring,
                Duration::from_millis(180),
            )
        };
        for (key, delta) in [
            ("test::closer", 4.0),
            ("test::reverse", -40.0),
            ("test::forward", 500.0),
        ] {
            sample(key, 100.0, 0);
            let (shown, _) = sample(key, 500.0, 20);
            let target = shown + delta;
            let (next, moving) = sample(key, target, 28);
            assert!(moving);
            assert!((next - shown) * delta > 0.0);
            assert!((next - shown).abs() < delta.abs());
            if delta == 500.0 {
                sample("test::cold", shown, 20);
                assert!(next > sample("test::cold", target, 28).0);
            }
            assert_eq!(sample(key, target, 200), (target, false));
        }
    }

    #[test]
    fn reduced_motion_cancels_momentum_and_reenables_from_the_snapped_pose() {
        let start = Instant::now();
        let key = "test::resume";
        step(key, 0.0, 500.0, start, false);
        assert!(step(key, 500.0, 500.0, start + Duration::from_millis(16), false).1);
        assert_eq!(
            step(key, 250.0, 500.0, start + Duration::from_millis(32), true),
            (250.0, false)
        );
        let (next, moving) = step(key, 200.0, 500.0, start + Duration::from_millis(48), false);
        assert!(moving && next > 200.0 && next < 250.0);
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
