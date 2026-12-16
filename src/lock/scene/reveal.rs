//! The clock settles inside the secure scene. Only the compositor's acknowledgement
//! of the current unlock starts the desktop fade.
//! The overlay carries no lock content and never accepts input.

use std::time::{Duration, Instant};

use kanade_lock::News;
use kanade_runtime::service::Service;
use kanade_runtime::{
    Full, Keyboard, Layer, LayerWindow, Monitor, Parent, Rectangle, Zone, request_frame,
};

use crate::island::motion::Mode;
use crate::{config, theme};

const LENGTH: Duration = Duration::from_millis(240);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Reveal {
    #[default]
    Idle,
    Pending,
    Entering(Instant),
    Desktop(Instant),
}

impl Service for Reveal {
    fn new() -> Self {
        Self::default()
    }
}

impl Reveal {
    fn begin_lock(motion: Mode) -> Self {
        match motion {
            Mode::Spring => Self::Pending,
            Mode::Reduced => Self::Idle,
        }
    }

    fn observe(&mut self, news: News, newest: u64, was_locked: bool, now: Instant) {
        match news {
            News::Locked(id) if id == newest && *self == Self::Pending => {
                *self = Self::Entering(now)
            }
            News::Locked(id) if id == newest && matches!(self, Self::Desktop(_)) => {
                *self = Self::Idle
            }
            News::Unlocked(id) if id == newest && was_locked => *self = Self::Desktop(now),
            News::Finished(id) | News::Unlocked(id) if id == newest => *self = Self::Idle,
            News::Gone => *self = Self::Idle,
            _ => {}
        }
    }

    fn clock_size(self, px: u8, motion: Mode, now: Instant) -> u8 {
        // Keep the first secure frame still until the compositor confirms the lock.
        let elapsed = match self {
            Self::Pending => Duration::ZERO,
            Self::Entering(start) => now.saturating_duration_since(start),
            _ => return px,
        };
        size(px, elapsed, motion)
    }

    fn opacity(self, now: Instant, motion: Mode) -> f32 {
        let Self::Desktop(start) = self else {
            return 0.0;
        };
        if motion == Mode::Reduced {
            return 0.0;
        }
        let elapsed = now.saturating_duration_since(start);
        let remaining = LENGTH.saturating_sub(elapsed).as_secs_f32() / LENGTH.as_secs_f32();
        // Ease both ends so the first frame and the return to the desktop settle gently.
        0.72 * remaining * remaining * (3.0 - 2.0 * remaining)
    }
}

pub(in crate::lock) fn transition(news: News, newest: u64, was_locked: bool) {
    let start = {
        let mut reveal = Reveal::write();
        let previous = *reveal;
        reveal.observe(news, newest, was_locked, Instant::now());
        if previous == *reveal {
            reveal.quiet();
            return;
        }
        let Reveal::Entering(start) = *reveal else {
            return;
        };
        start
    };
    // The desktop overlay is hidden while locked, so it receives no frame callbacks.
    // A service write refreshes the secure scenes, including the last settled frame.
    let timer = std::thread::Builder::new()
        .name("lock-entry".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(16));
                let mut reveal = Reveal::write();
                if *reveal != Reveal::Entering(start) {
                    reveal.quiet();
                    break;
                }
                if start.elapsed() >= LENGTH {
                    *reveal = Reveal::Idle;
                    break;
                }
            }
        });
    if timer.is_err() {
        *Reveal::write() = Reveal::Idle;
    }
}

pub(super) fn begin_lock() {
    let state = Reveal::begin_lock(config::get().island.motion);
    *Reveal::write() = state;
}

fn size(px: u8, elapsed: Duration, motion: Mode) -> u8 {
    if motion == Mode::Reduced {
        return px;
    }
    let remaining = LENGTH.saturating_sub(elapsed).as_secs_f32() / LENGTH.as_secs_f32();
    let delta = (8.0 * remaining * remaining).round() as u8;
    if px >= 72 { px - delta } else { px + delta }
}

pub(super) fn clock_size(px: u8, motion: Mode) -> u8 {
    Reveal::read().clock_size(px, motion, Instant::now())
}

pub(super) fn opacity() -> f32 {
    Reveal::read().opacity(Instant::now(), config::get().island.motion)
}

pub(super) fn window(monitor: &Monitor, opacity: f32) -> LayerWindow {
    let _scope = theme::Output::enter(&monitor.name);
    if opacity > 0.0 {
        request_frame();
    }
    let roles = theme::island();
    LayerWindow::new()
        .width(Full)
        .height(Full)
        .layer(Layer::Overlay)
        .space(Zone::Ignore)
        .keyboard(Keyboard::None)
        .namespace("kanade-lock")
        .visible(opacity > 0.0)
        .click_through()
        .child(
            Rectangle::new()
                .width(Parent)
                .height(Parent)
                .fill(theme::mix(roles.surface, roles.primary, opacity * 0.15))
                .opacity(opacity),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_settles_inside_the_supported_range_and_skips_reduced_motion() {
        for px in 64..=112 {
            let first = size(px, Duration::ZERO, Mode::Spring);
            assert!((64..=112).contains(&first));
            assert_eq!(first.abs_diff(px), 8);
            assert_eq!(size(px, LENGTH / 2, Mode::Spring).abs_diff(px), 2);
            assert_eq!(size(px, LENGTH, Mode::Spring), px);
            assert_eq!(size(px, Duration::ZERO, Mode::Reduced), px);
        }
    }

    #[test]
    fn delayed_ack_starts_from_the_first_secure_frame() {
        let now = Instant::now();
        let ack = now + LENGTH * 4;
        let mut reveal = Reveal::begin_lock(Mode::Spring);
        assert_eq!(reveal.clock_size(96, Mode::Spring, now), 88);
        assert_eq!(reveal.clock_size(96, Mode::Spring, ack), 88);
        reveal.observe(News::Locked(2), 2, false, ack);
        assert_eq!(reveal.clock_size(96, Mode::Spring, ack), 88);
        reveal.observe(News::Locked(2), 2, true, ack + LENGTH / 2);
        assert_eq!(reveal.clock_size(96, Mode::Spring, ack + LENGTH / 2), 94);
        assert_eq!(reveal.clock_size(96, Mode::Spring, ack + LENGTH), 96);
        let mut reduced = Reveal::begin_lock(Mode::Reduced);
        reduced.observe(News::Locked(2), 2, false, ack);
        assert_eq!(reduced, Reveal::Idle);
    }

    #[test]
    fn stale_news_preserves_each_phase_and_current_cancellation_stops_it() {
        let now = Instant::now();
        for phase in [Reveal::Pending, Reveal::Entering(now), Reveal::Desktop(now)] {
            for news in [News::Locked(1), News::Finished(1), News::Unlocked(1)] {
                let mut reveal = phase;
                reveal.observe(news, 2, true, now + LENGTH / 2);
                assert_eq!(reveal, phase);
            }
            for news in [News::Finished(2), News::Gone, News::Unlocked(2)] {
                let mut reveal = phase;
                reveal.observe(news, 2, false, now);
                assert_eq!(reveal, Reveal::Idle);
            }
        }
    }

    #[test]
    fn reveal_requires_a_held_lock_and_the_newest_unlock_acknowledgement() {
        let mut reveal = Reveal::default();
        let now = Instant::now();
        for (news, held) in [
            (News::Finished(2), true),
            (News::Gone, true),
            (News::Locked(2), true),
            (News::Unlocked(1), true),
            (News::Unlocked(2), false),
        ] {
            reveal.observe(news, 2, held, now);
            assert_eq!(reveal.opacity(now, Mode::Spring), 0.0);
        }
        reveal.observe(News::Unlocked(2), 2, true, now);
        let halfway = reveal.opacity(now + LENGTH / 2, Mode::Spring);
        assert!((halfway - 0.36).abs() < 0.001);
        let mut previous = reveal.opacity(now, Mode::Spring);
        for tick in 1..=12 {
            let opacity = reveal.opacity(now + LENGTH * tick / 12, Mode::Spring);
            assert!(opacity < previous && opacity >= 0.0);
            previous = opacity;
        }
        assert_eq!(reveal.opacity(now + LENGTH, Mode::Spring), 0.0);
        assert_eq!(reveal.opacity(now, Mode::Reduced), 0.0);
        reveal.observe(News::Locked(3), 3, false, now);
        assert_eq!(reveal.opacity(now, Mode::Spring), 0.0);
    }
}
