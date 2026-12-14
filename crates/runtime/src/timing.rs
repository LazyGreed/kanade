use std::env;
use std::sync::LazyLock;
use std::time::Instant;

// KANADE_FRAMES=1 prints a line for every drawn frame, to find where frame time goes
static ENABLED: LazyLock<bool> = LazyLock::new(|| env::var_os("KANADE_FRAMES").is_some());

pub fn enabled() -> bool {
    *ENABLED
}

// when a frame's steps finished, from the redraw starting to the gpu taking the frame
pub struct Timing {
    pub started: Instant,
    pub viewed: Instant,
    pub drawn: Instant,
    pub presented: Instant,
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
        millis(self.drawn, self.presented)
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

/*
 * gap is the time since this window's last frame, so a drop shows as a
 * gap near 33 ms or more; view, draw and gpu are this frame's own steps
 */
pub fn log(
    name: &str,
    width: u32,
    height: u32,
    last: Option<Instant>,
    timing: &Timing,
    presented: bool,
) {
    if !*ENABLED {
        return;
    }

    let gap = gap_ms(last, timing.started);

    eprintln!(
        "frame {name} {width}x{height} gap {gap:.1} view {:.1} draw {:.1} gpu {:.1} submitted {presented} work_ns {}",
        timing.view_ms(),
        timing.draw_ms(),
        timing.gpu_ms(),
        timing.presented.duration_since(timing.started).as_nanos(),
    );
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn timing_steps_and_gap_measure_milliseconds_safely() {
        let base = Instant::now();
        let timing = Timing {
            started: base,
            viewed: base + Duration::from_micros(1_500),
            drawn: base + Duration::from_micros(4_000),
            presented: base + Duration::from_micros(6_500),
        };

        assert!((timing.view_ms() - 1.5).abs() < 0.01);
        assert!((timing.draw_ms() - 2.5).abs() < 0.01);
        assert!((timing.gpu_ms() - 2.5).abs() < 0.01);
        assert!((timing.total_ms() - 6.5).abs() < 0.01);

        assert_eq!(gap_ms(None, base), 0.0);
        let prev = base.checked_sub(Duration::from_millis(8)).unwrap();
        assert!((gap_ms(Some(prev), base) - 8.0).abs() < 0.01);
        // non-monotonic timestamps saturate to 0 instead of panicking
        assert_eq!(gap_ms(Some(base + Duration::from_millis(5)), base), 0.0);
    }
}
