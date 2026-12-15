use std::time::Instant;

use kanade_runtime::service::Service;
use kanade_runtime::{Center, Column, Point, Rectangle, Row, Stack, Start, children};

use crate::icon::Icon;
use crate::island::motion::{Mode, Spring};
use crate::sources::notifications::Notifications;
use crate::theme::{self, radius};
use crate::view;

use super::super::on_left;
use super::card::lines;
use super::chrome::pill_label;
use super::focus::{Part, click};
use super::model::Card;
use super::{CARD, CARD_INSET, TILE, TILE_GAP};

// A drag survives redraws but belongs to only one visit and one version of a card.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Source {
    pub(super) visit: u64,
    pub(super) id: u32,
    pub(super) version: u64,
}

pub(super) const SWIPE_DISTANCE: f32 = 64.0;

#[derive(Default)]
pub(super) struct Swipe {
    source: Option<Source>,
    origin: Point,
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
    pub(super) fn motion(&mut self, source: Source, point: Point) {
        if self.source != Some(source) {
            *self = Self {
                source: Some(source),
                origin: point,
                ..Self::default()
            };
        }
        self.dx = point.x - self.origin.x;
        self.dy = point.y - self.origin.y;
        self.moved |= self.dx.hypot(self.dy) >= 6.0;
    }

    pub(super) fn ready(&self) -> bool {
        self.dx.abs() >= SWIPE_DISTANCE && self.horizontal()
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
        let dismiss = released && self.ready();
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
        let active = swipe.shift(source);
        let shift = if let Some(shift) = swipe.returning(
            source,
            Instant::now(),
            crate::config::get().animation_timings().motion,
        ) {
            kanade_runtime::request_frame();
            shift
        } else {
            active
        };
        (shift, active.abs() >= SWIPE_DISTANCE)
    };
    let monitor = monitor.to_owned();
    let press = card.press(Part::Body);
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
        .on_drag(move |point| Swipe::write().motion(source, point))
        .on_drag_end(move |released| {
            if Swipe::write().finish(source, released, &crate::config::get(), Instant::now()) {
                Notifications::dismiss_version(source.id, source.version);
            }
        })
        .on_click(on_left(move || {
            if Swipe::read().suppress != Some(source) {
                click(&monitor, press.clone());
            }
        }));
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
    let cue = if ready {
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
