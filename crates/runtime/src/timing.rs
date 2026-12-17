use std::sync::LazyLock;
use std::time::{Duration, Instant};
use std::{env, fmt};

// KANADE_FRAMES=1 prints a line for every drawn frame, to find where frame time goes
static ENABLED: LazyLock<bool> = LazyLock::new(|| env::var_os("KANADE_FRAMES").is_some());

pub fn enabled() -> bool {
    *ENABLED
}

// These intervals can overlap redraw work. Keep them out of frame records.
pub(crate) enum Pacing {
    Callback(&'static str, Duration),
    Retire(&'static str, Duration),
    Presented(&'static str, u32, Option<Duration>, u32),
    Discarded(&'static str, u32),
}

impl fmt::Display for Pacing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Callback(name, elapsed) => write!(
                f,
                "callback {name} request_to_dispatch_ns {}",
                elapsed.as_nanos()
            ),
            Self::Presented(name, surface, gap, refresh) => {
                write!(f, "presentation {name} surface {surface} presented gap_ns ")?;
                match gap {
                    Some(gap) => write!(f, "{}", gap.as_nanos())?,
                    None => f.write_str("unknown")?,
                }
                write!(f, " refresh_ns {refresh}")
            }
            Self::Discarded(name, surface) => {
                write!(f, "presentation {name} surface {surface} discarded")
            }
            Self::Retire(kind, elapsed) => {
                write!(f, "retire {kind} wait_ns {}", elapsed.as_nanos())
            }
        }
    }
}

// A configure or scale change can force a redraw while a callback is pending.
// Sample it without splitting a single refresh into two shorter observations.
pub(crate) fn sample(
    clock: &mut crate::clock::FrameClock,
    started: Instant,
    unconfigured: bool,
    pending: bool,
) -> Instant {
    if unconfigured {
        clock.reset();
        started
    } else if pending {
        clock.probe_now(started)
    } else {
        clock.next(started)
    }
}

// when a frame's steps finished, from the redraw starting to the gpu taking the frame
pub struct Timing {
    pub started: Instant,
    pub target: Instant,
    pub viewed: Instant,
    pub drawn: Instant,
    pub presented: Instant,
    pub hidden_wait: Option<Duration>,
}

impl Timing {
    #[inline]
    pub fn view_ms(&self) -> f32 {
        millis(self.started, self.viewed)
    }

    #[inline]
    pub fn draw_ms(&self) -> f32 {
        millis(self.viewed, self.drawn)
    }

    #[inline]
    pub fn gpu_ms(&self) -> f32 {
        self.presented
            .saturating_duration_since(self.drawn)
            .saturating_sub(self.hidden_wait.unwrap_or_default())
            .as_secs_f32()
            * 1000.0
    }

    fn work_ns(&self) -> u128 {
        self.presented
            .saturating_duration_since(self.started)
            .saturating_sub(self.hidden_wait.unwrap_or_default())
            .as_nanos()
    }

    #[allow(dead_code)]
    #[inline]
    pub fn total_ms(&self) -> f32 {
        millis(self.started, self.presented)
    }
}

#[inline]
fn millis(from: Instant, to: Instant) -> f32 {
    to.saturating_duration_since(from).as_secs_f32() * 1000.0
}

#[inline]
pub fn gap_ms(last: Option<Instant>, started: Instant) -> f32 {
    match last {
        Some(last) => millis(last, started),
        None => 0.0,
    }
}

// Preserve the leading timings and trailing submission fields used by scripts/frames
// and scripts/perf. Lead measures animation prediction, not display latency.
pub fn log(
    name: &str,
    width: u32,
    height: u32,
    last: Option<Instant>,
    timing: &Timing,
    presented: bool,
    gpu: Option<&crate::graphics::Gpu>,
) {
    if !*ENABLED {
        return;
    }

    // Add this wait to work_ns to recover elapsed frame time.
    if let Some(wait) = timing.hidden_wait {
        eprintln!("{}", Pacing::Retire("hidden_in_frame", wait));
    }
    let gap = gap_ms(last, timing.started);

    eprintln!(
        "frame {name} {width}x{height} gap {gap:.1} view {:.1} draw {:.1} gpu {:.1} lead_ns {} spare_bytes {} submitted {presented} work_ns {}",
        timing.view_ms(),
        timing.draw_ms(),
        timing.gpu_ms(),
        timing
            .target
            .saturating_duration_since(timing.started)
            .as_nanos(),
        gpu.map_or(0, crate::graphics::Gpu::spare_bytes),
        timing.work_ns(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pacing_records_are_distinct_from_frame_work() {
        let elapsed = Duration::from_nanos(12_345_678);
        assert_eq!(
            Pacing::Callback("dock", elapsed).to_string(),
            "callback dock request_to_dispatch_ns 12345678"
        );
        assert_eq!(
            Pacing::Retire("previous", elapsed).to_string(),
            "retire previous wait_ns 12345678"
        );
        assert_eq!(
            Pacing::Retire("drain", Duration::ZERO).to_string(),
            "retire drain wait_ns 0"
        );
    }

    #[test]
    fn forced_redraws_preserve_the_callback_interval() {
        for hz in [60, 120, 144, 240] {
            let mut clock = crate::clock::FrameClock::new();
            let period = Duration::from_nanos(1_000_000_000 / hz);
            let mut start = Instant::now();
            for _ in 0..5 {
                let target = sample(&mut clock, start, false, false);
                let forced = sample(&mut clock, start + period / 2, false, true);
                assert!(forced >= target);
                start += period;
            }
            let target = sample(&mut clock, start, false, false);
            assert!(target.duration_since(start).abs_diff(period) < Duration::from_micros(2));
            assert_eq!(sample(&mut clock, start, true, true), start);
            assert_eq!(
                sample(&mut clock, start + period, false, false),
                start + period
            );
        }
    }

    #[test]
    fn transparent_buffer_wait_is_in_wall_time_only() {
        let started = Instant::now();
        let timing = Timing {
            started,
            target: started,
            viewed: started + Duration::from_millis(1),
            drawn: started + Duration::from_millis(3),
            presented: started + Duration::from_millis(12),
            hidden_wait: Some(Duration::from_millis(8)),
        };
        assert!((timing.gpu_ms() - 1.0).abs() < 0.01);
        assert_eq!(timing.work_ns(), 4_000_000);
        assert!((timing.total_ms() - 12.0).abs() < 0.01);
    }

    #[test]
    fn timing_steps_and_gap_measure_milliseconds_safely() {
        let base = Instant::now();
        let timing = Timing {
            started: base,
            target: base,
            viewed: base + Duration::from_micros(1_500),
            drawn: base + Duration::from_micros(4_000),
            presented: base + Duration::from_micros(6_500),
            hidden_wait: None,
        };

        assert!((timing.view_ms() - 1.5).abs() < 0.01);
        assert!((timing.draw_ms() - 2.5).abs() < 0.01);
        assert!((timing.gpu_ms() - 2.5).abs() < 0.01);
        assert_eq!(timing.work_ns(), 6_500_000);
        assert!((timing.total_ms() - 6.5).abs() < 0.01);

        assert_eq!(gap_ms(None, base), 0.0);
        let prev = base.checked_sub(Duration::from_millis(8)).unwrap();
        assert!((gap_ms(Some(prev), base) - 8.0).abs() < 0.01);
        // non-monotonic timestamps saturate to 0 instead of panicking
        assert_eq!(gap_ms(Some(base + Duration::from_millis(5)), base), 0.0);
    }
}
