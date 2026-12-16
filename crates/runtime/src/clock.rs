//! The instant one frame samples, and the per-window clock that predicts when it reaches the
//! screen. Views read [`now`]; deadlines and input keep `Instant::now`.

use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    // set for one window's view and drawing, so every sample in the frame agrees
    static FROZEN: Cell<Option<Instant>> = const { Cell::new(None) };
}

// the instant the frame being drawn samples; real time outside a frozen frame
pub fn now() -> Instant {
    FROZEN.with(Cell::get).unwrap_or_else(Instant::now)
}

// freezes the samples this thread takes until `clear`, such as one frame's predicted present
pub fn set(at: Instant) {
    FROZEN.with(|frozen| frozen.set(Some(at)));
}

// real time again, after the frame that froze it
pub fn clear() {
    FROZEN.with(|frozen| frozen.set(None));
}

// the interval between frames until a window says how often it draws: 60 Hz
const DEFAULT_INTERVAL: Duration = Duration::from_micros(16_667);

// a frame interval a window can present at; slower is idle, faster is a redraw within a frame
const MIN_INTERVAL: Duration = Duration::from_millis(4);
const MAX_INTERVAL: Duration = Duration::from_millis(50);

// allow 25% callback jitter below the shortest predicted interval
const MIN_GAP: Duration = Duration::from_millis(3);
const MAX_GAP: Duration = Duration::from_millis(200);

// how much one frame moves the smoothed interval toward its gap
const WEIGHT: f32 = 0.2;

// how far a gap may sit from an interval and still be the same refresh's jitter
const SAME: f32 = 0.25;

// whether a gap is another frame at `interval` rather than a stall or a missed frame
fn same(gap: Duration, interval: Duration) -> bool {
    let interval = interval.as_secs_f32();

    (gap.as_secs_f32() - interval).abs() <= interval * SAME
}

/*
 * one window's frame clock: the last frame start and the smoothed interval between frames, so a
 * view samples at the time its frame is likely to reach the screen rather than at the callback
 */
pub struct FrameClock {
    last: Option<Instant>,
    last_target: Option<Instant>,
    interval: Duration,

    // a gap that disagreed with the interval, kept until a second one confirms a refresh change
    candidate: Option<Duration>,
}

impl FrameClock {
    pub fn new() -> Self {
        Self {
            last: None,
            last_target: None,
            interval: DEFAULT_INTERVAL,
            candidate: None,
        }
    }

    /*
     * the instant this frame should sample, from when it started; a frame that follows another at
     * the same refresh gets the time it is likely to present at, while an idle stretch or one late
     * frame samples real time and teaches nothing. A refresh change shows as two gaps that agree
     * with each other and not with the interval, so one stall or dropped frame cannot move it
     */
    pub fn next(&mut self, now: Instant) -> Instant {
        let computed = match self.last.replace(now) {
            None => now,
            Some(last) => {
                let gap = now.saturating_duration_since(last);

                if !(MIN_GAP..=MAX_GAP).contains(&gap) {
                    self.candidate = None;

                    now
                } else if gap > MAX_INTERVAL {
                    // slower than any screen presents, so a stall or a missed frame, not a refresh
                    self.candidate = None;

                    now
                } else if same(gap, self.interval) {
                    // another frame at this refresh, jitter included
                    self.candidate = None;

                    let smoothed = self.interval.mul_f32(1.0 - WEIGHT) + gap.mul_f32(WEIGHT);
                    self.interval = smoothed.clamp(MIN_INTERVAL, MAX_INTERVAL);

                    now + self.interval
                } else if self.candidate.is_some_and(|candidate| same(gap, candidate)) {
                    // two gaps in a row that disagree with the interval: the refresh changed
                    self.candidate = None;
                    self.interval = gap.clamp(MIN_INTERVAL, MAX_INTERVAL);

                    now + self.interval
                } else {
                    // one gap far from the interval is a stall or a missed frame, not a refresh
                    self.candidate = Some(gap);

                    now
                }
            }
        };

        let target = self.probe_now(computed);
        self.last_target = Some(target);
        target
    }

    // view probes never step `clock::now()` behind the previous frame's predicted present instant
    pub fn probe_now(&self, now: Instant) -> Instant {
        self.last_target.map_or(now, |last| now.max(last))
    }

    // a frame that was hidden or unconfigured ends the chain: no gap across it teaches the interval
    pub fn reset(&mut self) {
        self.last = None;
        self.last_target = None;
        self.candidate = None;
    }
}

impl Default for FrameClock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frozen_instant_is_sampled_until_cleared() {
        clear();

        let before = Instant::now();
        let at = before
            .checked_sub(Duration::from_millis(9))
            .expect("an instant before now");

        set(at);
        assert_eq!(now(), at);
        assert_eq!(now(), at);

        clear();
        assert!(now() > at);
    }

    #[test]
    fn the_frame_clock_never_samples_before_it_started() {
        let start = Instant::now();
        let mut clock = FrameClock::new();

        assert_eq!(clock.next(start), start);

        let second = start + Duration::from_micros(16_667);
        let target = clock.next(second);

        assert!(target >= second);
        assert!(target <= second + MAX_INTERVAL);
    }

    #[test]
    fn a_hundred_and_sixty_five_hertz_becomes_the_interval() {
        let start = Instant::now();
        let mut clock = FrameClock::new();
        let mut now = start;

        clock.next(now);

        for _ in 0..200 {
            now += Duration::from_micros(6_060);
            clock.next(now);
        }

        assert!(clock.interval < Duration::from_millis(7));
        assert!(clock.interval >= MIN_INTERVAL);

        let target = clock.next(now);

        assert!(target >= now);
        assert!(target <= now + MAX_INTERVAL);
    }

    #[test]
    fn jitter_and_an_isolated_drop_keep_the_120_hz_prediction() {
        let mut clock = FrameClock::new();
        let mut now = Instant::now();
        let frame = Duration::from_micros(8_333);
        clock.next(now);
        now += frame;
        clock.next(now);
        now += frame;
        assert_eq!(clock.next(now), now + frame);

        for i in 0..120 {
            if i == 60 {
                let settled = clock.interval;
                now += frame * 2;
                assert_eq!(clock.next(now), now);
                assert_eq!(clock.interval, settled);
            }
            now += Duration::from_micros(if i % 2 == 0 { 8_000 } else { 8_666 });
            let prediction = clock.next(now) - now;
            assert!(prediction.abs_diff(frame) < Duration::from_micros(100));
        }
    }

    #[test]
    fn jitter_across_the_minimum_interval_keeps_the_240_hz_prediction() {
        let mut clock = FrameClock::new();
        let mut now = Instant::now();
        let frame = Duration::from_micros(4_167);
        clock.next(now);

        for i in 0..120 {
            now += Duration::from_micros(if i % 2 == 0 { 3_900 } else { 4_433 });
            let prediction = clock.next(now) - now;
            if i >= 10 {
                assert!(prediction.abs_diff(frame) < Duration::from_micros(100));
            }
        }
    }

    #[test]
    fn sixty_hertz_stays_the_interval() {
        let start = Instant::now();
        let mut clock = FrameClock::new();
        let mut now = start;

        clock.next(now);

        for _ in 0..60 {
            now += Duration::from_micros(16_667);
            clock.next(now);
        }

        assert!(clock.interval.abs_diff(DEFAULT_INTERVAL) < Duration::from_micros(20));
    }

    #[test]
    fn an_idle_gap_is_not_a_frame_and_teaches_nothing() {
        let start = Instant::now();
        let mut clock = FrameClock::new();

        clock.next(start);
        let idle = start + Duration::from_secs(3);

        assert_eq!(clock.next(idle), idle);
        assert_eq!(clock.interval, DEFAULT_INTERVAL);

        // the first frame after the idle stretch is the one the next gap is measured from
        let resumed = idle + Duration::from_micros(16_667);
        let target = clock.next(resumed);

        assert!(target >= resumed);
        assert!(target <= resumed + MAX_INTERVAL);
        assert!(clock.interval.abs_diff(DEFAULT_INTERVAL) < Duration::from_micros(20));
    }

    #[test]
    fn one_late_frame_teaches_nothing() {
        let start = Instant::now();
        let mut clock = FrameClock::new();
        let frame = Duration::from_micros(16_667);
        let mut now = start;

        clock.next(now);

        for _ in 0..40 {
            now += frame;
            clock.next(now);
        }

        let settled = clock.interval;
        let stalled = now + Duration::from_millis(100);

        // a logic stall is not a frame apart, so it samples real time and leaves the interval
        assert_eq!(clock.next(stalled), stalled);
        assert_eq!(clock.interval, settled);

        now = stalled + frame;
        let target = clock.next(now);

        assert!(target >= now);
        assert!(clock.interval.abs_diff(settled) < Duration::from_micros(50));
    }

    #[test]
    fn a_missed_frame_does_not_inflate_the_interval() {
        let start = Instant::now();
        let mut clock = FrameClock::new();
        let frame = Duration::from_micros(16_667);
        let mut now = start;

        clock.next(now);

        for _ in 0..40 {
            now += frame;
            clock.next(now);
        }

        now += frame * 2;
        clock.next(now);
        now += frame;
        clock.next(now);

        assert!(clock.interval.abs_diff(frame) < Duration::from_millis(1));
    }

    #[test]
    fn repeated_stalls_never_become_a_refresh() {
        let start = Instant::now();
        let mut clock = FrameClock::new();
        let frame = Duration::from_micros(16_667);
        let mut now = start;

        clock.next(now);

        for _ in 0..40 {
            now += frame;
            clock.next(now);
        }

        let settled = clock.interval;

        // two stalls in a row agree with each other, but neither is a refresh a screen can present
        for _ in 0..3 {
            now += Duration::from_millis(100);

            assert_eq!(clock.next(now), now);
            assert_eq!(clock.interval, settled);
        }
    }

    #[test]
    fn a_sustained_refresh_change_is_adopted() {
        let start = Instant::now();
        let mut clock = FrameClock::new();
        let mut now = start;

        clock.next(now);

        for _ in 0..40 {
            now += Duration::from_micros(16_667);
            clock.next(now);
        }

        let fast = Duration::from_micros(6_944);

        for _ in 0..5 {
            now += fast;
            clock.next(now);
        }

        assert!(clock.interval.abs_diff(fast) < Duration::from_micros(500));
    }

    #[test]
    fn a_hidden_or_unconfigured_period_teaches_nothing() {
        let start = Instant::now();
        let mut clock = FrameClock::new();

        clock.next(start);
        clock.reset();

        let after = start + Duration::from_micros(6_000);

        assert_eq!(clock.next(after), after);
        assert_eq!(clock.interval, DEFAULT_INTERVAL);
    }

    #[test]
    fn the_interval_never_leaves_what_a_screen_can_present() {
        let start = Instant::now();
        let mut clock = FrameClock::new();
        let mut now = start;

        clock.next(now);

        for _ in 0..100 {
            now += Duration::from_millis(200);
            clock.next(now);

            assert!((MIN_INTERVAL..=MAX_INTERVAL).contains(&clock.interval));
        }

        // slower than any screen presents, so repeated gaps teach nothing instead of clamping up
        assert_eq!(clock.interval, DEFAULT_INTERVAL);

        // the slowest a screen may present still becomes the interval
        for _ in 0..10 {
            now += MAX_INTERVAL;
            clock.next(now);
        }

        assert_eq!(clock.interval, MAX_INTERVAL);

        for _ in 0..10 {
            now += Duration::from_micros(3_900);
            clock.next(now);
        }

        assert_eq!(clock.interval, MIN_INTERVAL);
    }

    #[test]
    fn probe_now_never_steps_before_last_target() {
        let start = Instant::now();
        let mut clock = FrameClock::new();

        assert_eq!(clock.probe_now(start), start);

        let frame = start + Duration::from_micros(16_667);
        clock.next(start);
        let target = clock.next(frame);
        assert!(target > frame);

        let mid = frame + Duration::from_millis(2);
        assert_eq!(clock.probe_now(mid), target);
        assert!(clock.probe_now(mid) >= target);

        let later = target + Duration::from_millis(5);
        assert_eq!(clock.probe_now(later), later);

        clock.reset();
        assert_eq!(clock.probe_now(mid), mid);
    }
}
