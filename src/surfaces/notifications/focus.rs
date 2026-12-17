use std::time::{Duration, Instant};

use kanade_runtime::service::Service;
use kanade_runtime::{Key, TextInput};

use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::sources::live;
use crate::sources::notifications::{self, Notifications};
use crate::theme;
use crate::theme::space::INSET;
use crate::view;

use super::super::ring::Ring;
use super::super::store;
use super::model::{CardKey, Entry, Filter, Press, rows};
use super::reply::{Field, SLOTS, reply_field, typing};
use super::undo;
use super::{
    ACTIONS, CARD, FOOTER, HEAD, HEADER, REPLY, SEARCH, SNOOZE_MINUTES, STACK, STATE, WHEEL,
    card_gap, room, section_gap,
};

/*
 * the ring and the scroll for one visit of the Surface (`IslandService::visit`), so every opening
 * starts at the top with the ring on the newest card. Written by input only, never by the view
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Focus {
    // none is the first part: the newest card, or Do Not Disturb with none
    pub(super) ring: Ring<At>,
    pub(super) filter: Filter,
    pub(super) timeline: bool,

    // the stacks open, by `group`
    pub(super) open: Vec<u64>,

    // how far the cards scrolled, in pixels
    pub(super) offset: f32,
}

impl Service for Focus {
    fn new() -> Self {
        Focus::default()
    }

    fn listen() {}
}

impl Focus {
    pub(super) fn restart(&mut self, shown: bool) {
        self.ring.at = None;
        self.ring.shown = shown;
        self.offset = 0.0;
    }

    // this visit's focus; one kept from an earlier visit is over
    pub(super) fn of(&self, visit: u64, held: bool) -> Focus {
        if self.ring.current(visit) {
            self.clone()
        } else {
            Focus {
                ring: Ring::start(visit, held),
                timeline: self.timeline,
                ..Focus::default()
            }
        }
    }
}

/*
 * where the ring is, by what it is on rather than where, so a card arriving above it keeps it on
 * the same card. `row` is where the card was, for when it goes
 */
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum At {
    Card { item: Item, row: usize, part: Part },
    Footer(Footer),
}

// what a row is: one notification, or the stack of an app, closed or open
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Item {
    Card(CardKey),
    Group { key: u64, members: u64 },

    // a live Activity, by the start it shows
    Live(u64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Part {
    Body,
    Action(usize),

    // the field to type a reply in
    Reply,

    // no Banner and no sound for this app, history kept
    Silence,
    Snooze,
    Dismiss,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Footer {
    Dnd,
    Clear,
}

// a card's place in the grid of parts: rows are the cards, newest first, then the footer
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Place {
    pub(super) row: usize,
    pub(super) column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Look {
    Card,

    // the newest of an app's notifications, with the others behind it
    Stack,

    // the line over an app's notifications while they show
    Head,

    // a live Activity with its action pills
    Live,
}

// Cards and closed stacks also offer Snooze between Silence and Dismiss.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shape {
    pub(super) item: Item,
    pub(super) look: Look,
    pub(super) heading: bool,
    pub(super) actions: usize,
    pub(super) progress: bool,

    // the sender takes a typed reply, so the card has a field for it
    pub(super) reply: bool,
}

impl Shape {
    // the body, every action shown, the reply field, silence, snooze on cards and stacks, then dismiss; a live Activity
    // has its body and its pills, the keyboard reaching each
    pub(super) fn columns(&self) -> usize {
        match self.look {
            Look::Live => 1 + self.actions,
            Look::Card => self.actions + 4 + usize::from(self.reply),
            Look::Stack => 4,
            Look::Head => 3,
        }
    }

    pub(super) fn height(&self) -> f32 {
        self.body_height()
            + if self.heading {
                super::DATE_HEIGHT
            } else {
                0.0
            }
    }

    pub(super) fn body_height(&self) -> f32 {
        match (self.look, self.actions) {
            (Look::Stack, _) => CARD + STACK,
            (Look::Head, _) => HEAD,
            (Look::Card, _) => {
                CARD + if self.progress {
                    super::PROGRESS_HEIGHT + 8.0
                } else {
                    0.0
                } + if self.actions == 0 { 0.0 } else { ACTIONS }
                    + if self.reply { REPLY } else { 0.0 }
            }
            (Look::Live, _) => super::super::live::HEIGHT,
        }
    }
}

// the footer has Clear all only while there is a notification to clear; a live Activity alone
// leaves Do Not Disturb
pub(super) fn footer_columns(cards: &[Shape], filtered: bool) -> usize {
    if !filtered && cards.iter().all(|card| card.look == Look::Live) {
        1
    } else {
        2
    }
}

fn columns(cards: &[Shape], row: usize, filtered: bool) -> usize {
    cards
        .get(row)
        .map_or_else(|| footer_columns(cards, filtered), Shape::columns)
}

impl At {
    /*
     * where the ring is in the grid; a card gone leaves it on the one that took its row, or on the
     * footer, on the same kind of part
     */
    pub(super) fn place(at: Option<At>, cards: &[Shape], filtered: bool) -> Place {
        let footer = cards.len();

        let Some(at) = at else {
            return Place { row: 0, column: 0 };
        };

        match at {
            At::Card { item, row, part } => {
                let row = cards
                    .iter()
                    .position(|card| match (card.item, item) {
                        (Item::Group { key: a, .. }, Item::Group { key: b, .. }) => a == b,
                        _ => card.item == item,
                    })
                    .unwrap_or(row.min(footer));
                let last = columns(cards, row, filtered) - 1;

                let column = match (cards.get(row), part) {
                    (Some(card), Part::Action(index)) if card.look == Look::Live => {
                        (index + 1).min(card.columns().saturating_sub(1))
                    }
                    (Some(_), _) if cards[row].look == Look::Live => 0,
                    (_, Part::Body) => 0,
                    (Some(card), Part::Reply) if card.reply => last - 3,
                    (Some(card), Part::Silence)
                        if matches!(card.look, Look::Card | Look::Stack) =>
                    {
                        last - 2
                    }
                    (Some(card), Part::Snooze) if matches!(card.look, Look::Card | Look::Stack) => {
                        last - 1
                    }
                    (_, Part::Silence) => last.saturating_sub(1),
                    (_, Part::Dismiss) => last,
                    (Some(card), Part::Action(index))
                        if card.item == item && index < card.actions =>
                    {
                        index + 1
                    }
                    _ => 0,
                };

                Place { row, column }
            }
            At::Footer(Footer::Dnd) => Place {
                row: footer,
                column: 0,
            },
            At::Footer(Footer::Clear) => Place {
                row: footer,
                column: footer_columns(cards, filtered) - 1,
            },
        }
    }

    // what the ring is on at `place`
    pub(super) fn on(place: Place, cards: &[Shape]) -> At {
        match cards.get(place.row) {
            Some(card) if card.look == Look::Live => At::Card {
                item: card.item,
                row: place.row,
                part: if place.column == 0 {
                    Part::Body
                } else {
                    Part::Action(place.column - 1)
                },
            },
            Some(card) => {
                let columns = card.columns();
                At::Card {
                    item: card.item,
                    row: place.row,
                    part: match place.column {
                        0 => Part::Body,
                        column if column + 1 == columns => Part::Dismiss,
                        column if card.look != Look::Head && column + 2 == columns => Part::Snooze,
                        column if column + 2 + usize::from(card.look != Look::Head) == columns => {
                            Part::Silence
                        }
                        column if card.reply && column + 4 == columns => Part::Reply,
                        column => Part::Action(column.saturating_sub(1)),
                    },
                }
            }
            None if place.column == 0 => At::Footer(Footer::Dnd),
            None => At::Footer(Footer::Clear),
        }
    }
}

impl Place {
    /*
     * up and down keep to the right edge from a dismiss or Clear all and otherwise go to the left
     * one, so the ring never lands on an action it did not come from; left and right stop at the
     * row's ends; Tab reads on through every part and back to the first
     */
    pub(super) fn moved(self, key: Key, cards: &[Shape], filtered: bool) -> Option<Place> {
        let footer = cards.len();
        let last = columns(cards, self.row, filtered) - 1;

        let to_row = |row: usize| {
            let edge = self.column == last && last > 0;

            Place {
                row,
                column: if edge {
                    columns(cards, row, filtered) - 1
                } else {
                    0
                },
            }
        };

        let place = match key {
            Key::Up if self.row > 0 => to_row(self.row - 1),
            Key::Down if self.row < footer => to_row(self.row + 1),
            Key::Left if self.column > 0 => Place {
                column: self.column - 1,
                ..self
            },
            Key::Right if self.column < last => Place {
                column: self.column + 1,
                ..self
            },
            Key::Tab if self.column < last => Place {
                column: self.column + 1,
                ..self
            },
            Key::Tab if self.row < footer => Place {
                row: self.row + 1,
                column: 0,
            },
            Key::Tab => Place { row: 0, column: 0 },
            Key::Home => Place { row: 0, column: 0 },
            Key::End => Place {
                row: footer.saturating_sub(1),
                column: 0,
            },
            Key::Up | Key::Down | Key::Left | Key::Right => self,
            _ => return None,
        };

        Some(place)
    }
}

// how far the cards can scroll: none while they fit
pub(super) fn most(cards: &[Shape]) -> f32 {
    (content(cards) - room()).max(0.0)
}

pub(super) fn content(cards: &[Shape]) -> f32 {
    let heights: f32 = cards.iter().map(Shape::height).sum();

    heights + card_gap() * cards.len().saturating_sub(1) as f32
}

// how tall the cards ask the body to be, or a state for none; the island caps it
pub(super) fn asks(cards: &[Shape]) -> f32 {
    let list = if cards.is_empty() {
        STATE
    } else {
        content(cards)
    };

    2.0 * INSET + HEADER + list + FOOTER + 2.0 * section_gap()
}

// the list as tall as its cards, scrolling once they reach past the room
pub(super) fn listed(cards: &[Shape]) -> f32 {
    content(cards).min(room())
}

// the top of the card in `row`
pub(super) fn top(cards: &[Shape], row: usize) -> f32 {
    cards[..row].iter().map(Shape::height).sum::<f32>() + card_gap() * row as f32
}

// the least scroll from `offset` that shows the card in `row` whole; the footer needs none
fn reveal(offset: f32, cards: &[Shape], row: usize) -> f32 {
    let Some(card) = cards.get(row) else {
        return offset;
    };

    let top = top(cards, row);

    offset.min(top).max(top + card.height() - room())
}

/*
 * a key while this island shows the Surface; false for one it does not use, which the window's own
 * keys then get. The first key only shows the ring where it is. A key it uses keeps a held island
 * open for another hold
 */
pub fn key(monitor: &str, key: Key) -> bool {
    let (visit, held) = {
        let island = IslandService::read();

        if island.presentation(monitor) != Presentation::Expanded(Surface::Notifications) {
            return false;
        }

        (island.visit(), island.held(monitor))
    };

    let mut focus = Focus::read().of(visit, held);
    let searching = TextInput::is_focused(SEARCH);
    match key {
        Key::Shortcut('f') | Key::Character('/') | Key::BackTab => {
            TextInput::focus(SEARCH);
            typing(monitor);
            return true;
        }
        Key::Shortcut('z')
            if !searching && !(0..SLOTS).any(|slot| TextInput::is_focused(Field(slot).name())) =>
        {
            let Some(due) = undo::latest() else {
                return false;
            };
            run(monitor, Press::Undo(due));
            typing(monitor);
            return true;
        }
        Key::Shortcut('h')
            if !searching && !(0..SLOTS).any(|slot| TextInput::is_focused(Field(slot).name())) =>
        {
            run(monitor, Press::History);
            typing(monitor);
            return true;
        }
        Key::Shortcut('t')
            if !searching && !(0..SLOTS).any(|slot| TextInput::is_focused(Field(slot).name())) =>
        {
            run(monitor, Press::Timeline);
            typing(monitor);
            return true;
        }
        Key::Shortcut('k') => {
            run(monitor, Press::Critical);
            typing(monitor);
            return true;
        }
        Key::Shortcut('r') if focus.filter.active() => {
            run(monitor, Press::Reset);
            typing(monitor);
            return true;
        }
        Key::Tab | Key::Down if searching => {
            TextInput::blur();
            focus.restart(true);
            store(focus);
            typing(monitor);
            return true;
        }
        _ => {}
    }
    let cards = rows(&focus);
    let shapes: Vec<Shape> = cards.iter().map(Entry::shape).collect();

    // a key the field does not take leaves it, so the ring moves instead of typing on
    if matches!(
        key,
        Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Tab | Key::BackTab
    ) {
        TextInput::blur();
    }

    let _output = theme::Output::enter(monitor);
    let Some((focus, press)) = focus.step(key, &cards, &shapes) else {
        return false;
    };

    store(focus);

    IslandService::write().attend(monitor, Instant::now());

    if let Some(press) = press {
        run(monitor, press);
    }

    true
}

impl Focus {
    /*
     * the focus after a key and what it presses, none when the key is not for the Surface. A key
     * while the ring is hidden only shows it, so nothing is pressed that the ring was not on
     */
    pub(super) fn step(
        mut self,
        key: Key,
        cards: &[Entry],
        shapes: &[Shape],
    ) -> Option<(Focus, Option<Press>)> {
        let place = At::place(self.ring.at, shapes, self.filter.active());
        let at = At::on(place, shapes);

        let press = match key {
            Key::Enter | Key::Space => Some(press(cards, shapes, place, self.filter.active())),
            // a backspace on the reply field would close the notification before it is typed in
            Key::Backspace
                if !matches!(
                    at,
                    At::Card {
                        part: Part::Reply,
                        ..
                    }
                ) =>
            {
                cards.get(place.row).map(|card| card.press(Part::Dismiss))
            }
            _ => None,
        };

        let moved = place.moved(key, shapes, self.filter.active());

        if press.is_none() && moved.is_none() {
            return None;
        }

        // A replacement can reuse an action index or change a group's members.
        // Show the updated selection before accepting an activation.
        let lost = matches!(self.ring.at, Some(At::Card { item, .. })
            if !shapes.iter().any(|shape| shape.item == item));
        if !self.ring.shown || (lost && press.is_some()) {
            self.ring.shown = true;
            self.ring = self.ring.onto(at);
            self.offset = reveal(self.offset.clamp(0.0, most(shapes)), shapes, place.row);

            return Some((self, None));
        }

        // Left from a child returns to its stack, even deep in a long group.
        if key == Key::Left
            && place.column == 0
            && let Some(entry) = cards.get(place.row)
        {
            let head = match entry {
                Entry::Head(_) => Some(place.row),
                Entry::Card(card) => cards[..place.row].iter().rposition(
                    |row| matches!(row, Entry::Head(group) if group.ids.contains(&card.key())),
                ),
                _ => None,
            };
            if let Some(row) = head {
                self.ring = self.ring.onto(At::on(Place { row, column: 0 }, shapes));
                let top = top(shapes, row);
                self.offset = self.offset.min(top).max(top + CARD + STACK - room());
                return Some((self, Some(cards[row].press(Part::Body))));
            }
        }

        if let Some(moved) = moved {
            self.ring = self.ring.onto(At::on(moved, shapes));
            self.offset = reveal(self.offset.clamp(0.0, most(shapes)), shapes, moved.row);
        }

        Some((self, press))
    }
}

fn press(cards: &[Entry], shapes: &[Shape], place: Place, filtered: bool) -> Press {
    match At::on(place, shapes) {
        At::Card { part, .. } => cards[place.row].press(part),
        At::Footer(Footer::Dnd) => Press::Dnd,
        At::Footer(Footer::Clear) if filtered => Press::Reset,
        At::Footer(Footer::Clear) => Press::Clear,
    }
}

// a press from the pointer hides the ring, which is for the keyboard
pub(super) fn click(monitor: &str, press: Press) {
    let focus = focus(monitor);

    store(Focus {
        ring: focus.ring.hidden(),
        ..focus
    });

    run(monitor, press);
}

// what opens something elsewhere closes the island, so it is not in the way of what opened
fn run(monitor: &str, press: Press) {
    match press {
        Press::Open(card) => {
            if Notifications::click_version(card.id, card.version) {
                view::collapse(monitor);
            }
        }
        Press::Action { card, key } => {
            if Notifications::invoke_version(card.id, card.version, &key) {
                view::collapse(monitor);
            }
        }
        Press::LiveOpen => view::open(monitor, Surface::Controls, false),
        Press::Live { id, serial, key } => live::act(&key, &format!("{id}#{serial}")),
        Press::None => {}
        Press::Dismiss(card) => undo::dismiss(vec![card]),
        Press::Snooze(card) => Notifications::snooze(
            card.id,
            card.version,
            Instant::now() + Duration::from_secs(SNOOZE_MINUTES * 60),
        ),
        Press::SnoozeGroup(cards) => {
            let keys: Vec<_> = cards.iter().map(|c| (c.id, c.version)).collect();
            Notifications::snooze_group(&keys, Instant::now() + Duration::from_secs(3600));
        }
        Press::DismissAll(cards) => undo::dismiss(cards),
        Press::Undo(due) => undo::restore(due),
        Press::Reply(card) => {
            if card.current()
                && let Some(field) = reply_field(monitor, card)
            {
                TextInput::focus(field.name());
            }
        }
        Press::Silence { app, desktop } => notifications::silence::toggle_named(&app, &desktop),
        Press::Toggle(key) => {
            let mut focus = focus(monitor);

            match focus.open.iter().position(|open| *open == key) {
                Some(index) => {
                    focus.open.remove(index);
                }
                None => focus.open.push(key),
            }

            store(focus);
        }
        Press::Dnd => {
            let dnd = IslandService::read().dnd();

            notifications::set_dnd(!dnd, Instant::now());
        }
        Press::History => Notifications::write().toggle_history(),
        Press::Timeline => {
            let mut focus = focus(monitor);
            focus.timeline = !focus.timeline;
            focus.restart(focus.ring.shown);
            store(focus);
        }
        Press::Critical | Press::Reset => {
            let mut focus = focus(monitor);
            if press == Press::Reset {
                focus.filter = Filter::default();
                TextInput::set_text(SEARCH, "");
            } else {
                focus.filter.critical = !focus.filter.critical;
            }
            focus.restart(focus.ring.shown);
            store(focus);
        }
        Press::Clear => {
            if !focus(monitor).filter.active() {
                Notifications::clear();
            }
        }
    }
}

// down scrolls further down the list
pub(super) fn wheel(monitor: &str, lines: f32) {
    let _output = theme::Output::enter(monitor);
    let mut focus = focus(monitor);

    let shapes: Vec<Shape> = rows(&focus).iter().map(Entry::shape).collect();
    let most = most(&shapes);

    focus.offset = (focus.offset.clamp(0.0, most) + lines * WHEEL).clamp(0.0, most);

    store(focus);
}

// this visit's focus, a fresh one when the stored one is from an earlier opening
pub(super) fn focus(monitor: &str) -> Focus {
    let (visit, held) = {
        let island = IslandService::read();

        (island.visit(), island.held(monitor))
    };

    Focus::read().of(visit, held)
}
