//! Whether a fullscreen window covers the Island, and when it shows over one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use kanade_runtime::{Monitor, MutexExt};

use crate::island::motion::Mode;
use crate::sources::fullscreen;

// the monitors whose Island shows over a fullscreen window, or morphs back to hide there again
static RAISED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/*
 * whether a fullscreen window covers the Top layer on `monitor`, where the Dock and Banners sit and
 * the Island unless raised; none in niri's overview, which draws the Top layer over every window
 */
pub fn covered(monitor: &Monitor, overview: impl FnOnce() -> bool) -> bool {
    // the Island read only under a fullscreen window, so a view that need not never redraws for it
    fullscreen::covers(monitor) && !overview()
}

/*
 * whether the Island shows over a fullscreen window: from when it is wanted, until the morph back
 * comes to rest, so it hides there whole rather than cut off mid-morph
 */
pub(super) fn raise(monitor: &str, wanted: bool, settled: bool) -> bool {
    let mut raised = RAISED.locked();

    if wanted {
        raised.insert(monitor.to_owned());
        true
    } else if settled {
        raised.remove(monitor);
        false
    } else {
        raised.contains(monitor)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Visibility {
    Hidden,
    Overlay,
    Ordinary,
}

enum Return {
    Hidden,
    Fading(Instant),
}

static RETURNS: Mutex<BTreeMap<String, Return>> = Mutex::new(BTreeMap::new());

pub(super) fn retain(present: impl Fn(&str) -> bool) {
    RAISED.locked().retain(|name| present(name));
    RETURNS.locked().retain(|name, _| present(name));
}

// Only real draws record a hide. A probe may be followed by another state change before paint.
pub(super) fn opacity(monitor: &str, visibility: Visibility, now: Instant) -> f32 {
    let config = crate::config::get();
    sample(
        &mut RETURNS.locked(),
        monitor,
        visibility,
        now,
        config.island.motion,
        config.animation_duration(Duration::from_millis(150)),
    )
}

fn sample(
    returns: &mut BTreeMap<String, Return>,
    monitor: &str,
    visibility: Visibility,
    now: Instant,
    motion: Mode,
    duration: Duration,
) -> f32 {
    match visibility {
        Visibility::Hidden => {
            returns.insert(monitor.to_owned(), Return::Hidden);
            return 0.0;
        }
        Visibility::Overlay => {
            returns.remove(monitor);
            return 1.0;
        }
        Visibility::Ordinary => {}
    }
    let Some(state) = returns.get_mut(monitor) else {
        return 1.0;
    };
    let start = match *state {
        Return::Hidden => {
            *state = Return::Fading(now);
            now
        }
        Return::Fading(start) => start,
    };
    let elapsed = now.saturating_duration_since(start);
    if motion == Mode::Reduced || elapsed >= duration {
        returns.remove(monitor);
        return 1.0;
    }
    let t = elapsed.as_secs_f32() / duration.as_secs_f32();
    t * (2.0 - t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Visibility::*;

    #[test]
    fn return_is_per_output_and_starts_again_only_after_another_hide() {
        let mut returns = BTreeMap::new();
        let start = Instant::now();
        let mut draw = |name: &str, visibility, ms| {
            sample(
                &mut returns,
                name,
                visibility,
                start + Duration::from_millis(ms),
                Mode::Spring,
                Duration::from_millis(150),
            )
        };
        assert_eq!(draw("a", Ordinary, 0), 1.0);
        assert_eq!(draw("a", Hidden, 1), 0.0);
        assert_eq!(draw("b", Ordinary, 2), 1.0);
        assert_eq!(draw("a", Ordinary, 1000), 0.0);
        assert_eq!(draw("a", Ordinary, 1075), 0.75);
        assert_eq!(draw("a", Hidden, 1076), 0.0);
        assert_eq!(draw("a", Ordinary, 1100), 0.0);
        assert_eq!(draw("a", Ordinary, 1250), 1.0);
        assert_eq!(draw("a", Ordinary, 1251), 1.0);
        assert!(returns.is_empty());
    }

    #[test]
    fn overlays_and_reduced_motion_cancel_pending_returns() {
        let now = Instant::now();
        for (visibility, motion, duration) in [
            (Overlay, Mode::Spring, Duration::from_millis(150)),
            (Ordinary, Mode::Reduced, Duration::from_millis(150)),
            (Ordinary, Mode::Spring, Duration::ZERO),
        ] {
            for state in [Return::Hidden, Return::Fading(now)] {
                let mut returns = BTreeMap::from([("a".to_owned(), state)]);
                assert_eq!(
                    sample(&mut returns, "a", visibility, now, motion, duration),
                    1.0
                );
                assert!(returns.is_empty());
            }
        }
    }
}
