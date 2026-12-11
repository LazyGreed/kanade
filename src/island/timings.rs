//! Motion and pointer timing value object for the Island aggregate.
//! Pure and runtime-free (enforced by `crate::boundary`).

use std::time::Duration;

use super::motion::Mode;

// how long a morph takes, by what it changes, see `response`: 0.8 of 180, 220 and 180 ms
pub(super) const EXPAND: Duration = Duration::from_millis(144);
pub(super) const SURFACE_CHANGE: Duration = Duration::from_millis(176);
pub(super) const COLLAPSE: Duration = Duration::from_millis(144);

// a pointer resting on a Compact island for 100-140 ms peeks
pub(super) const HOVER_DELAY: Duration = Duration::from_millis(120);

// pointer out collapses after 200-300 ms, back in before that keeps the island open
pub(super) const GRACE: Duration = Duration::from_millis(250);

// a little past the target and back, like macOS's island
pub(super) const DAMPING: f32 = 0.72;

// the island's motion and pointer timings; the defaults are the constants above
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timings {
    pub motion: Mode,

    // the body axes' damping ratio, `motion::CRITICAL` never passing the target
    pub damping: f32,

    pub expand: Duration,
    pub surface_change: Duration,
    pub collapse: Duration,
    pub reduced_fade: Duration,
    pub hover: Duration,
    pub grace: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            motion: Mode::Spring,
            damping: DAMPING,
            expand: EXPAND,
            surface_change: SURFACE_CHANGE,
            collapse: COLLAPSE,
            reduced_fade: super::motion::REDUCED_FADE,
            hover: HOVER_DELAY,
            grace: GRACE,
        }
    }
}

impl Timings {
    // a new track dissolves in about as long as a Surface takes to replace another
    pub fn track_change(&self) -> Duration {
        self.surface_change
    }

    // reduced motion uses one short fade instead of the shape's normal transition response
    pub fn for_motion(&self, response: Duration) -> Duration {
        if self.motion == Mode::Reduced {
            self.reduced_fade
        } else {
            response
        }
    }

    pub(super) fn closing_damping(self) -> f32 {
        1.0 - (1.0 - self.damping) * (0.06 / 0.28)
    }
}
