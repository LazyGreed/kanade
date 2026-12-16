use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pause {
    Manual,
    PowerSaver,
    LowBattery,
}

pub(super) fn reason(manual: bool, saver: bool, draining: Option<u8>, low: u32) -> Option<Pause> {
    if manual {
        Some(Pause::Manual)
    } else if saver {
        Some(Pause::PowerSaver)
    } else if draining.is_some_and(|percent| u32::from(percent) <= low) {
        Some(Pause::LowBattery)
    } else {
        None
    }
}

// Both the picker and the desktop sample this clock. Paused redraws must
// preserve the phase, and the first redraw after a pause starts a new interval.
#[derive(Default)]
pub(super) struct Phase {
    elapsed: Duration,
    since: Option<Instant>,
}

impl Phase {
    pub(super) fn sample(&mut self, now: Instant, paused: bool) -> (f32, f32) {
        if let Some(start) = self.since {
            self.elapsed += now.saturating_duration_since(start);
        }
        self.since = (!paused).then_some(now);
        let seconds = self.elapsed.as_secs_f64();
        let angle = (seconds * 9.0 % 360.0) as f32;
        let midpoint = 0.5 + 0.18 * (seconds * 0.23).sin() as f32;
        (angle, midpoint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_only_when_every_reason_clears() {
        assert_eq!(reason(true, true, Some(5), 20), Some(Pause::Manual));
        assert_eq!(reason(false, true, Some(5), 20), Some(Pause::PowerSaver));
        assert_eq!(reason(false, true, None, 20), Some(Pause::PowerSaver));
        assert_eq!(reason(false, false, Some(20), 20), Some(Pause::LowBattery));
        assert_eq!(reason(false, false, Some(21), 20), None);
        assert_eq!(reason(false, false, None, 20), None);
    }

    #[test]
    fn gradient_retains_its_phase_through_redraws_and_resume() {
        let mut phase = Phase::default();
        let start = Instant::now();
        let mut sample =
            |seconds, paused| phase.sample(start + Duration::from_secs(seconds), paused);
        let first = sample(0, false);
        let stopped = sample(5, true);
        assert_ne!(first.0, stopped.0);
        assert_ne!(first.1, stopped.1);
        assert_eq!(sample(60, true), stopped);
        assert_eq!(sample(120, false), stopped);
        assert_eq!(sample(121, false).0, stopped.0 + 9.0);
    }
}
