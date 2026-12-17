//! The Notifications Surface: the history, newest first, each with its actions and a
//! dismiss, then Do Not Disturb and Clear all. An app with more than one notification shows them
//! as a stack: the newest one with a count, pressed to open the stack, whose head then closes it
//! and whose cross dismisses them all. A stack is closed again each time the Surface opens. Arrow
//! keys move a ring over every part of it and Enter presses what the ring is on, so it works
//! without a pointer. It says when another daemon has the notifications, and when there are none.

use std::sync::atomic::{AtomicU64, Ordering};

use kanade_runtime::service::{self, Service};
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{Column, Rectangle, Size, Start, TextInput, Widget};

use crate::icon::Icon;
use crate::island::presentation::Surface;
use crate::island::service::IslandService;
use crate::sources::notifications::{Daemon, Notifications};
use crate::theme;
use crate::theme::space::{INSET, TARGET};
use crate::view;

mod card;
mod chrome;
mod focus;
mod model;
mod reply;
mod swipe;
mod undo;

#[cfg(test)]
mod tests;

use self::chrome::{Controls, footer, header, list, pill_label, state};
use self::focus::{At, Shape, asks, most};
use self::model::{Entry, cards, count, rows, shapes};
use self::reply::reply_fields;

pub use self::focus::{Focus, key};
// the content's width, which every row fills, as wide as the largest body (`island.width`)
fn width() -> f32 {
    view::largest().width - 2.0 * INSET
}

const SEARCH: &str = "notification history search";
const HEADER: f32 = 34.0;
const FOOTER: f32 = HEADER;
const CONTROL_GAP: f32 = 8.0;
const MOON: f32 = 16.0;
const TRACK: f32 = 30.0;
const DND_EXTRA: f32 = MOON + TRACK + 2.0 * CONTROL_GAP;

fn section_gap() -> f32 {
    theme::space::scaled(theme::space::GAP)
}

fn card_gap() -> f32 {
    theme::space::scaled(8.0)
}

// what the cards scroll in, as tall as the largest body (`island.height`) leaves
fn room() -> f32 {
    view::largest().height - 2.0 * INSET - HEADER - FOOTER - 2.0 * section_gap()
}

// what a state, as no notifications, takes of the list
const STATE: f32 = 120.0;

const CARD: f32 = 74.0;
const PROGRESS_HEIGHT: f32 = 18.0;

// what a stack shows of the notifications behind its newest, and the head of an open stack
const STACK: f32 = 10.0;
const HEAD: f32 = 36.0;
const DATE_HEIGHT: f32 = 26.0;
const PILL_PADDING: f32 = 10.0;
const CARD_INSET: f32 = 12.0;

// the action row a card with actions adds under its text
const ACTIONS: f32 = 32.0;

// the reply field a card whose sender takes one adds under its actions, on the card's own gap
const REPLY: f32 = TARGET + 8.0;

// past this many a card shows only the first ones; the sender's own window has the rest
const MOST_ACTIONS: usize = 3;
const ACTION_WIDTH: f32 = 120.0;

const TILE: f32 = 36.0;
const TILE_GAP: f32 = 10.0;

const SNOOZE_MINUTES: u64 = 10;

// Reserve one column for Silence and Snooze.
fn control_width() -> f32 {
    let measured = match pill_label(&format!("Snooze {SNOOZE_MINUTES}m")).width() {
        Size::Fixed(natural) => natural.ceil() + 8.0,
        _ => 78.0,
    };
    measured.clamp(78.0, 120.0)
}

// pixels per wheel line
const WHEEL: f32 = 40.0;

/*
 * tells the island how tall the Notifications Surface asks to be: as its stacks closed when a
 * visit opens it, and as the ones open in the visit now. After each change of the notifications,
 * the daemon or a stack, never from a view
 */
pub fn fit() {
    let _ordered = super::fitting();
    let (visit, _output) = {
        let island = IslandService::read();
        (
            island.visit(),
            island.expanded_on().map(theme::Output::enter),
        )
    };
    let focus = Focus::read().of(visit, false);

    /*
     * the notifications are read and turned into cards once, and the rows are grouped from those:
     * the body asks for the list with the stacks closed and with the ones this visit opened, and
     * reading the daemon twice for the same list held every other Surface's fit behind both
     */
    let (fresh, now) = match *Daemon::read() {
        Daemon::Running => {
            let mut cards = cards();
            let fresh = asks(&shapes(&cards, &[], focus.timeline));
            if focus.open.is_empty() && !focus.filter.active() {
                (fresh, fresh)
            } else {
                focus.filter.apply(&mut cards);
                (fresh, asks(&shapes(&cards, &focus.open, focus.timeline)))
            }
        }
        Daemon::Starting | Daemon::Conflict(_) | Daemon::NoBus => {
            let none = Vec::new();

            (asks(&none), asks(&none))
        }
    };

    super::ask(Surface::Notifications, fresh, Some((visit, now)));
}

// at start: the body follows the notifications and the stacks open from now on
pub fn start() {
    service::watch::<Notifications>(undo::prune);
    service::watch::<undo::Pending>(fit);
    service::watch::<Notifications>(fit);
    service::watch::<Daemon>(fit);
    service::watch::<Focus>(fit);
    service::watch::<crate::config::Reloads>(fit);
    service::watch::<IslandService>(fit_on_open);
    fit();
}

// The cached height can predate the choice of output. Refit once per opening.
fn fit_on_open() {
    static VISIT: AtomicU64 = AtomicU64::new(0);
    let island = IslandService::read();
    if island.surface() == Some(Surface::Notifications)
        && VISIT.swap(island.visit(), Ordering::Relaxed) != island.visit()
    {
        drop(island);
        fit();
    }
}

/*
 * `open` says the Surface is open rather than fading out, so only then does the ring show. The
 * rest is the view's own read of IslandService, so this never reads it again
 */
pub fn surface(monitor: &str, open: bool, visit: u64, held: bool, dnd: bool) -> Rectangle {
    let focus = Focus::read().of(visit, held);
    let cards = rows(&focus);
    let shapes: Vec<Shape> = cards.iter().map(Entry::shape).collect();
    let daemon = Daemon::read().clone();

    let ring = (open && focus.ring.shown && !TextInput::is_focused(SEARCH))
        .then(|| At::place(focus.ring.at, &shapes, focus.filter.active()));
    let offset = focus.offset.clamp(0.0, most(&shapes));
    let fields = reply_fields(
        monitor,
        visit,
        &cards,
        &shapes,
        offset,
        ring.map(|place| place.row),
    );

    let list: Box<dyn Widget> = match daemon {
        Daemon::Conflict(other) => Box::new(state(
            Icon::Bell.crossed(28.0),
            &format!("{other} is the notification daemon"),
            "Stop it and restart Kanade to see notifications here",
        )),
        // the daemon gets the bus name within a moment of starting, so nothing says anything yet
        Daemon::Starting | Daemon::NoBus => {
            Box::new(Rectangle::new().width(width()).height(STATE.min(room())))
        }
        Daemon::Running if cards.is_empty() && focus.filter.active() => Box::new(state(
            Icon::Search.draw(28.0),
            "No matching notifications",
            "Try another search or reset filters",
        )),
        Daemon::Running if cards.is_empty() => Box::new(state(
            Icon::Bell.draw(28.0),
            "No notifications",
            if dnd {
                "Do Not Disturb is on"
            } else {
                "New ones show here"
            },
        )),
        Daemon::Running => Box::new(list(monitor, visit, &cards, &shapes, ring, offset, &fields)),
    };

    let footer_ring = ring
        .filter(|place| place.row == cards.len())
        .map(|place| place.column);

    let shape = view::largest();
    let controls = Controls::new(width());

    Rectangle::new()
        .width(shape.width)
        .height(shape.height)
        .padding(INSET)
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::Region, "notifications"))
        .child(
            Column::new(vec![
                Box::new(view::rise(
                    0,
                    header(monitor, visit, &focus.filter, focus.timeline, &controls),
                )) as Box<dyn Widget>,
                Box::new(view::rise(1, list)),
                Box::new(view::rise(
                    2,
                    footer(
                        monitor,
                        dnd,
                        count(&cards) > 0,
                        &focus.filter,
                        footer_ring,
                        &controls,
                    ),
                )),
            ])
            .width(width())
            .gap(section_gap()),
        )
}
