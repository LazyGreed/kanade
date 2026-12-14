//! Motion and pointer timing value object for the Island aggregate.
//! Pure and runtime-free (enforced by `crate::boundary`).

use std::time::Duration;

use super::motion::Mode;

// Dynamic Island spring responses (time to cover 95% of a move from rest):
// snappy expand, deliberate cross-surface morph, and slightly crisper collapse.
pub(super) const EXPAND: Duration = Duration::from_millis(150);
pub(super) const SURFACE_CHANGE: Duration = Duration::from_millis(180);
pub(super) const COLLAPSE: Duration = Duration::from_millis(136);

// Tactile press-scale compression and elastic spring release timings.
#[allow(dead_code)]
pub const PRESS_COMPRESS: f32 = 0.96;
#[allow(dead_code)]
pub const PRESS_DOWN: Duration = Duration::from_millis(70);
#[allow(dead_code)]
pub const PRESS_RELEASE: Duration = Duration::from_millis(125);
#[allow(dead_code)]
pub const PRESS_RELEASE_DAMPING: f32 = 0.66;

// a pointer resting on a Compact island for 100-140 ms peeks
pub(super) const HOVER_DELAY: Duration = Duration::from_millis(120);

// pointer out collapses after 200-300 ms, back in before that keeps the island open
pub(super) const GRACE: Duration = Duration::from_millis(250);

// Apple Dynamic Island elastic overshoot (~5.0% step overshoot on expand: exp(-pi*z/sqrt(1-z^2)))
pub(super) const DAMPING: f32 = 0.69;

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

    // Keep most of the travel elastic, but damp short reversals between
    // neighboring activities more than a fresh expansion.
    pub(super) fn handoff_damping(self) -> f32 {
        (self.damping + self.closing_damping()) * 0.5
    }

    // Tighter near-critically-damped settle on collapse (~0.972 at default damping, 1.0 at CRITICAL).
    pub(super) fn closing_damping(self) -> f32 {
        let bounce = (1.0 - self.damping).clamp(0.0, 1.0);
        (1.0 - bounce * 0.09).clamp(0.0, super::motion::CRITICAL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_damping_is_tighter_than_expand_and_preserves_critical() {
        let defaults = Timings::default();
        let closing = defaults.closing_damping();
        assert!(closing > defaults.damping);
        assert!((0.96..=super::super::motion::CRITICAL).contains(&closing));

        let critical = Timings {
            damping: super::super::motion::CRITICAL,
            ..defaults
        };
        assert_eq!(critical.closing_damping(), super::super::motion::CRITICAL);
    }

    #[test]
    fn collapse_is_crisper_than_expand_and_surface_change() {
        let defaults = Timings::default();
        assert!(defaults.collapse < defaults.expand);
        assert!(defaults.expand < defaults.surface_change);
        assert_eq!(defaults.track_change(), defaults.surface_change);
        assert_eq!(defaults.for_motion(defaults.expand), defaults.expand);

        let reduced = Timings {
            motion: Mode::Reduced,
            ..defaults
        };
        assert_eq!(reduced.for_motion(defaults.expand), reduced.reduced_fade);
    }
}
