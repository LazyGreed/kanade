use std::time::{Duration, Instant};

use kanade_runtime::service::Service;
use kanade_runtime::{Center, Column, Point, Rectangle, Row, Stack, Start, children};

use crate::icon::Icon;
use crate::island::motion::{Mode, Spring};
use crate::theme::{self, radius};
use crate::view;

use super::super::on_left;
use super::card::lines;
use super::chrome::pill_label;
use super::focus::{Part, click};
use super::model::{Card, Press};
use super::{CARD, CARD_INSET, TILE, TILE_GAP};

// A drag survives redraws but belongs to only one visit and one version of a card.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Source {
    pub(super) visit: u64,
    pub(super) id: u32,
    pub(super) version: u64,
}

pub(super) const SWIPE_DISTANCE: f32 = 64.0;
const FLICK_DISTANCE: f32 = 36.0;
const FLICK_SPEED: f32 = 800.0; // pixels per second
const PAUSE: Duration = Duration::from_millis(50);

#[derive(Default)]
pub(super) struct Swipe {
    source: Option<Source>,
    started: Option<Instant>,
    last_motion: Option<Instant>,
    rejected: bool,
    dx: f32,
    dy: f32,
    moved: bool,
    pub(super) suppress: Option<Source>,
    returning: Option<(Source, Spring<1>)>,
}

impl Service for Swipe {
    fn new() -> Self {
        Self::default()
    }
}

impl Swipe {
    pub(super) fn motion(&mut self, source: Source, point: Point, now: Instant) {
        if self.source != Some(source) {
            *self = Self {
                source: Some(source),
                started: Some(now),
                last_motion: Some(now),
                ..Self::default()
            };
        }
        if self.moved && (point.x - self.dx) * self.dx.signum() < 0.0 {
            self.rejected = true;
        }
        if point.x != self.dx
            && let Some(last) = self.last_motion.replace(now)
            && now.saturating_duration_since(last) >= PAUSE
        {
            // A nudge after a pause cannot revive a flick. Distance still counts.
            self.started = None;
        }
        self.dx = point.x;
        self.dy = point.y;
        self.moved |= self.dx.hypot(self.dy) >= 6.0;
        self.rejected |= self.moved && !self.horizontal();
    }

    pub(super) fn ready(&self, now: Instant) -> bool {
        if self.rejected || self.source.is_none() {
            return false;
        }
        let distance = self.dx.abs();
        if distance >= SWIPE_DISTANCE {
            return true;
        }
        let (Some(start), Some(last)) = (self.started, self.last_motion) else {
            return false;
        };
        distance >= FLICK_DISTANCE
            && last > start
            && now.saturating_duration_since(last) < PAUSE
            && distance >= FLICK_SPEED * now.saturating_duration_since(start).as_secs_f32()
    }

    fn horizontal(&self) -> bool {
        self.dx.abs() >= self.dy.abs() * 2.0
    }

    pub(super) fn shift(&self, source: Source) -> f32 {
        if self.source == Some(source) && self.moved && self.horizontal() {
            self.dx.clamp(-80.0, 80.0)
        } else {
            0.0
        }
    }

    pub(super) fn returning(&self, source: Source, now: Instant, mode: Mode) -> Option<f32> {
        let (owner, spring) = self.returning?;
        (owner == source && mode == Mode::Spring && !spring.settled(now)).then(|| spring.at(now)[0])
    }

    pub(super) fn finish(
        &mut self,
        source: Source,
        released: bool,
        config: &crate::config::Config,
        now: Instant,
    ) -> bool {
        if self.source != Some(source) {
            return false;
        }
        let shift = self.shift(source);
        let dismiss = released && self.ready(now);
        let timings = config.animation_timings();
        if !dismiss && shift != 0.0 && timings.motion == Mode::Spring {
            let mut spring = Spring::new([shift], timings.motion);
            spring.damp(timings.damping);
            spring.to([0.0], timings.surface_change, now);
            self.returning = Some((source, spring));
        }
        self.source = None;
        // The runtime dispatches a same-target click immediately after drag end.
        self.suppress = self.moved.then_some(source);
        dismiss
    }
}

pub(super) fn swipable(monitor: &str, visit: u64, card: &Card, words: f32) -> Rectangle {
    let source = Source {
        visit,
        id: card.id,
        version: card.version,
    };
    let (shift, ready) = {
        let swipe = Swipe::read();
        let now = Instant::now();
        let active = swipe.shift(source);
        let shift = if let Some(shift) =
            swipe.returning(source, now, crate::config::get().animation_timings().motion)
        {
            kanade_runtime::request_frame();
            shift
        } else {
            active
        };
        let ready = active != 0.0 && swipe.ready(now);
        if ready && active.abs() < SWIPE_DISTANCE {
            kanade_runtime::request_frame();
        }
        (shift, ready)
    };
    let monitor = monitor.to_owned();
    let press = card.press(Part::Body);
    let key = card.key();
    let output = monitor.clone();
    let width = TILE + TILE_GAP + words;
    let height = CARD - 2.0 * CARD_INSET;
    let body = Row::new(children![
        view::toast_tile(&card.toast, TILE, radius::TILE, &theme::island()),
        Column::new(lines(card, card.critical, words))
            .width(words)
            .gap(1.0),
    ])
    .gap(TILE_GAP)
    .align(Start);

    let content = Rectangle::new()
        .width(width)
        .height(height)
        .align_child(Start, Start)
        .translate(shift, 0.0)
        .child(body);

    // Keep the hit area stationary and separate from the reply, actions and controls.
    let target = Rectangle::new()
        .width(width)
        .height(height)
        .clip()
        .identity(source)
        .on_click_drag(
            move || Swipe::write().motion(source, Point::default(), Instant::now()),
            move |x, y| Swipe::write().motion(source, Point { x, y }, Instant::now()),
            move |released| {
                let mut swipe = Swipe::write();
                let dismiss = swipe.finish(source, released, &crate::config::get(), Instant::now());
                let consumed = swipe.suppress == Some(source);
                drop(swipe);
                if dismiss {
                    click(&output, Press::Dismiss(key));
                }
                consumed
            },
        )
        .on_click(on_left(move || click(&monitor, press.clone())));
    if shift == 0.0 {
        return target.child(content);
    }

    let roles = theme::island();
    let cue = Rectangle::new()
        .width(shift.abs())
        .height(height)
        .clip()
        .radius(radius::TILE)
        .fill(theme::faded(roles.primary, if ready { 0.24 } else { 0.12 }))
        .translate(if shift < 0.0 { width + shift } else { 0.0 }, 0.0)
        .align_child(Center, Center);
    let cue = if ready && shift.abs() >= SWIPE_DISTANCE {
        cue.child(pill_label("Dismiss").color(roles.primary))
    } else {
        cue.child(Icon::Dismiss.on(16.0, roles.primary))
    };
    target.child(
        Stack::new(children![cue, content])
            .width(width)
            .height(height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_deliberate_flick_can_finish_short_of_the_distance_threshold() {
        let source = Source {
            visit: 1,
            id: 2,
            version: 3,
        };
        let config = crate::config::Config::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for (first, end, elapsed, release, expected) in [
            ((18.0, 0.0), 40.0, 40, 42, true),
            ((-18.0, 0.0), -40.0, 40, 42, true),
            ((18.0, 0.0), 35.0, 20, 21, false),
            ((18.0, 0.0), 40.0, 40, 95, false),
            ((60.0, 0.0), 61.0, 70, 71, false),
            ((60.0, 0.0), 64.0, 70, 71, true),
            ((18.0, 0.0), 40.0, 200, 200, false),
            ((18.0, 14.0), 40.0, 40, 42, false),
            ((45.0, 0.0), 40.0, 40, 42, false),
            ((-18.0, 0.0), 40.0, 40, 42, false),
        ] {
            let mut swipe = Swipe::default();
            swipe.motion(source, Point::default(), start);
            swipe.motion(
                source,
                Point {
                    x: first.0,
                    y: first.1,
                },
                at(10),
            );
            swipe.motion(source, Point { x: end, y: 0.0 }, at(elapsed));
            assert_eq!(swipe.ready(at(release)), expected);
            assert_eq!(swipe.finish(source, true, &config, at(release)), expected);
            assert!(swipe.suppress == Some(source));
            assert!(!swipe.finish(source, true, &config, at(release)));
        }
    }
}
