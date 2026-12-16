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

#[derive(Default)]
struct Reveal {
    unlock: Option<Instant>,
    entry: Option<Instant>,
}

impl Service for Reveal {
    fn new() -> Self {
        Self::default()
    }
}

impl Reveal {
    fn observe(&mut self, news: News, newest: u64, was_locked: bool, now: Instant) {
        self.unlock = (was_locked && news == News::Unlocked(newest)).then_some(now);
        if news != News::Locked(newest) {
            self.entry = None;
        }
    }

    fn opacity(&self, now: Instant, motion: Mode) -> f32 {
        let Some(start) = self.unlock else { return 0.0 };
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
    let entry = {
        let mut reveal = Reveal::write();
        reveal.observe(news, newest, was_locked, Instant::now());
        reveal.entry
    };
    let Some(start) = entry else {
        return;
    };
    // The desktop overlay is hidden while locked, so it receives no frame callbacks.
    // A service write refreshes the secure scenes, including the last settled frame.
    let timer = std::thread::Builder::new()
        .name("lock-entry".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(16));
                let mut reveal = Reveal::write();
                if reveal.entry != Some(start) {
                    break;
                }
                if start.elapsed() >= LENGTH {
                    reveal.entry = None;
                    break;
                }
            }
        });
    if timer.is_err() {
        Reveal::write().entry = None;
    }
}

pub(super) fn begin_lock() {
    let entry = (config::get().island.motion != Mode::Reduced).then(Instant::now);
    *Reveal::write() = Reveal {
        unlock: None,
        entry,
    };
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
    let Some(start) = Reveal::read().entry else {
        return px;
    };
    size(px, start.elapsed(), motion)
}

pub(super) fn opacity() -> f32 {
    Reveal::read().opacity(Instant::now(), config::get().island.motion)
}

pub(super) fn window(monitor: &Monitor, opacity: f32) -> LayerWindow {
    let _scope = theme::Output::enter(&monitor.name);
    if opacity > 0.0 {
        request_frame();
    }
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
                .fill(theme::island().surface)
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
    fn only_the_current_lock_acknowledgement_keeps_the_entrance_running() {
        let now = Instant::now();
        for news in [
            News::Locked(2),
            News::Locked(1),
            News::Finished(2),
            News::Unlocked(2),
            News::Gone,
        ] {
            let mut reveal = Reveal {
                entry: Some(now),
                unlock: None,
            };
            reveal.observe(news, 2, true, now);
            assert_eq!(reveal.entry.is_some(), news == News::Locked(2));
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
