//! Only the compositor's acknowledgement of the current unlock starts the fade.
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
struct Reveal(Option<Instant>);

impl Service for Reveal {
    fn new() -> Self {
        Self::default()
    }
}

impl Reveal {
    fn observe(&mut self, news: News, newest: u64, was_locked: bool, now: Instant) {
        self.0 = (was_locked && news == News::Unlocked(newest)).then_some(now);
    }

    fn opacity(&self, now: Instant, motion: Mode) -> f32 {
        let Some(start) = self.0 else { return 0.0 };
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
    Reveal::write().observe(news, newest, was_locked, Instant::now());
}

pub(super) fn cancel() {
    Reveal::write().0 = None;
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
