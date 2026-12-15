//! The Notifications Surface: the history, newest first, each with its actions and a
//! dismiss, then Do Not Disturb and Clear all. An app with more than one notification shows them
//! as a stack: the newest one with a count, pressed to open the stack, whose head then closes it
//! and whose cross dismisses them all. A stack is closed again each time the Surface opens. Arrow
//! keys move a ring over every part of it and Enter presses what the ring is on, so it works
//! without a pointer. It says when another daemon has the notifications, and when there are none.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::sources::notifications::{Notification, Notifications, Urgency};
use kanade_runtime::service::{self, Service};
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Key, MutexExt, Padding, Point, Rectangle, Row, Scroll, Size,
    SpaceBetween, Stack, Start, Text, TextInput, Widget, children,
};

use crate::icon::Icon;
use crate::island::activity::Toast;
use crate::island::motion::{Mode, Spring};
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::sources::live;
use crate::sources::notifications::{self, Daemon};
use crate::theme::space::{INSET, TARGET};
use crate::theme::{self, DISABLED, radius};
use crate::view;

use super::ring::Ring;
use super::{Outline, RING, store};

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

// what a stack shows of the notifications behind its newest, and the head of an open stack
const STACK: f32 = 10.0;
const HEAD: f32 = 36.0;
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

// Reserve one column for Silence, Snooze and the stack count.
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
 * the reply fields there may be at once, across outputs: the runtime names a field by a static
 * string, so the pool is fixed rather than one name per notification, which never ends. What the
 * drawn part of a list can show is a handful, so this is more than one output asks
 */
const SLOTS: usize = 16;

const SLOT_NAMES: [&str; SLOTS] = [
    "notifications reply 0",
    "notifications reply 1",
    "notifications reply 2",
    "notifications reply 3",
    "notifications reply 4",
    "notifications reply 5",
    "notifications reply 6",
    "notifications reply 7",
    "notifications reply 8",
    "notifications reply 9",
    "notifications reply 10",
    "notifications reply 11",
    "notifications reply 12",
    "notifications reply 13",
    "notifications reply 14",
    "notifications reply 15",
];

/*
 * the ring and the scroll for one visit of the Surface (`IslandService::visit`), so every opening
 * starts at the top with the ring on the newest card. Written by input only, never by the view
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Focus {
    // none is the first part: the newest card, or Do Not Disturb with none
    ring: Ring<At>,
    filter: Filter,

    // the stacks open, by `group`
    open: Vec<u64>,

    // how far the cards scrolled, in pixels
    offset: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Filter {
    query: String,
    critical: bool,
}

impl Filter {
    fn active(&self) -> bool {
        self.critical || !self.query.is_empty()
    }

    fn apply(&self, cards: &mut Vec<Card>) {
        let query = self.query.trim().to_lowercase();
        cards.retain(|card| {
            (!self.critical || card.critical)
                && (query.is_empty()
                    || [&card.app, &card.toast.summary, &card.toast.body]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&query)))
        });
    }
}

impl Service for Focus {
    fn new() -> Self {
        Focus::default()
    }

    fn listen() {}
}

impl Focus {
    fn restart(&mut self, shown: bool) {
        self.ring.at = None;
        self.ring.shown = shown;
        self.offset = 0.0;
    }

    // this visit's focus; one kept from an earlier visit is over
    fn of(&self, visit: u64, held: bool) -> Focus {
        if self.ring.current(visit) {
            self.clone()
        } else {
            Focus {
                ring: Ring::start(visit, held),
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
enum At {
    Card { item: Item, row: usize, part: Part },
    Footer(Footer),
}

// what a row is: one notification, or the stack of an app, closed or open
#[derive(Debug, Clone, Copy, PartialEq)]
enum Item {
    Card(CardKey),
    Group { key: u64, members: u64 },

    // a live Activity, by the start it shows
    Live(u64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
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
enum Footer {
    Dnd,
    Clear,
}

// a card's place in the grid of parts: rows are the cards, newest first, then the footer
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    row: usize,
    column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Look {
    Card,

    // the newest of an app's notifications, with the others behind it
    Stack,

    // the line over an app's notifications while they show
    Head,

    // a live Activity with its action pills
    Live,
}

// Stacks and their headings share body, silence and dismiss. Snooze belongs to one card.
#[derive(Debug, Clone, PartialEq)]
struct Shape {
    item: Item,
    look: Look,
    actions: usize,

    // the sender takes a typed reply, so the card has a field for it
    reply: bool,
}

impl Shape {
    // the body, every action shown, the reply field, silence, snooze on single cards, then dismiss; a live Activity
    // has its body and its pills, the keyboard reaching each
    fn columns(&self) -> usize {
        match self.look {
            Look::Live => 1 + self.actions,
            Look::Card => self.actions + 4 + usize::from(self.reply),
            Look::Head | Look::Stack => 3,
        }
    }

    fn height(&self) -> f32 {
        match (self.look, self.actions) {
            (Look::Stack, _) => CARD + STACK,
            (Look::Head, _) => HEAD,
            (Look::Card, _) => {
                CARD + if self.actions == 0 { 0.0 } else { ACTIONS }
                    + if self.reply { REPLY } else { 0.0 }
            }
            (Look::Live, _) => super::live::HEIGHT,
        }
    }
}

// the footer has Clear all only while there is a notification to clear; a live Activity alone
// leaves Do Not Disturb
fn footer_columns(cards: &[Shape], filtered: bool) -> usize {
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
    fn place(at: Option<At>, cards: &[Shape], filtered: bool) -> Place {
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
                    (Some(card), Part::Silence) if card.look == Look::Card => last - 2,
                    (Some(card), Part::Snooze) if card.look == Look::Card => last - 1,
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
    fn on(place: Place, cards: &[Shape]) -> At {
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
                        column if card.look == Look::Card && column + 2 == columns => Part::Snooze,
                        column if column + 2 + usize::from(card.look == Look::Card) == columns => {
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
    fn moved(self, key: Key, cards: &[Shape], filtered: bool) -> Option<Place> {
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
fn most(cards: &[Shape]) -> f32 {
    (content(cards) - room()).max(0.0)
}

fn content(cards: &[Shape]) -> f32 {
    let heights: f32 = cards.iter().map(Shape::height).sum();

    heights + card_gap() * cards.len().saturating_sub(1) as f32
}

// how tall the cards ask the body to be, or a state for none; the island caps it
fn asks(cards: &[Shape]) -> f32 {
    let list = if cards.is_empty() {
        STATE
    } else {
        content(cards)
    };

    2.0 * INSET + HEADER + list + FOOTER + 2.0 * section_gap()
}

// the list as tall as its cards, scrolling once they reach past the room
fn listed(cards: &[Shape]) -> f32 {
    content(cards).min(room())
}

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
            let fresh = asks(&shapes(&cards, &[]));
            if focus.open.is_empty() && !focus.filter.active() {
                (fresh, fresh)
            } else {
                focus.filter.apply(&mut cards);
                (fresh, asks(&shapes(&cards, &focus.open)))
            }
        }
        Daemon::Starting | Daemon::Conflict(_) | Daemon::NoBus => {
            let none = Vec::new();

            (asks(&none), asks(&none))
        }
    };

    super::ask(Surface::Notifications, fresh, Some((visit, now)));
}

// the shapes the list has with `open`'s stacks showing
fn shapes(cards: &[Card], open: &[u64]) -> Vec<Shape> {
    rows_of(cards, open).iter().map(Entry::shape).collect()
}

// at start: the body follows the notifications and the stacks open from now on
pub fn start() {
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

// the top of the card in `row`
fn top(cards: &[Shape], row: usize) -> f32 {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct CardKey {
    id: u32,
    version: u64,
}

impl CardKey {
    fn current(self) -> bool {
        Notifications::read()
            .active()
            .any(|note| note.id() == self.id && note.version() == self.version)
    }
}

// what the ring presses
#[derive(Debug, Clone, PartialEq)]
enum Press {
    Open(CardKey),
    Action {
        card: CardKey,
        key: String,
    },
    Dismiss(CardKey),
    Snooze(CardKey),

    // the reply field of the notification, given the keyboard
    Reply(CardKey),

    // no Banner and no sound for this app, including Critical; history stays
    Silence {
        app: String,
        desktop: String,
    },

    // a live Activity's body, which opens Controls
    LiveOpen,

    // a live Activity's pill, queued for the program that posted it
    Live {
        id: String,
        serial: u32,
        key: String,
    },

    // a part with nothing to do, as a live card has no dismiss
    None,

    // a stack: open it or close it, or dismiss all it holds
    Toggle(u64),
    DismissAll(Vec<CardKey>),
    Critical,
    Reset,
    Dnd,
    Clear,
}

// what a card shows, read from the daemon's list
#[derive(Clone)]
struct Card {
    id: u32,
    version: u64,

    // groups the notifications into stacks, as the sender named itself
    app: String,
    toast: Toast,
    critical: bool,
    default: bool,
    desktop: String,

    // key and label, at most `MOST_ACTIONS`
    actions: Vec<(String, String)>,

    // the placeholder of the reply field, when the sender takes a typed reply
    reply: Option<String>,

    received: SystemTime,
}

impl Card {
    fn of(notification: &Notification) -> Card {
        Card {
            id: notification.id(),
            version: notification.version(),
            app: notification.app_name().to_owned(),
            toast: notifications::toast(notification),
            critical: notification.urgency() == Urgency::Critical,
            default: notification.has_default_action(),
            desktop: notification.desktop_entry().to_owned(),
            actions: notification
                .actions()
                .iter()
                .take(MOST_ACTIONS)
                .map(|action| (action.key().to_owned(), action.label().to_owned()))
                .collect(),
            reply: notification.reply().map(str::to_owned),
            received: notification.received(),
        }
    }

    fn key(&self) -> CardKey {
        CardKey {
            id: self.id,
            version: self.version,
        }
    }

    fn shape(&self) -> Shape {
        Shape {
            item: Item::Card(self.key()),
            look: Look::Card,
            actions: self.actions.len(),
            reply: self.reply.is_some(),
        }
    }

    fn press(&self, part: Part) -> Press {
        match part {
            Part::Body if self.default => Press::Open(self.key()),
            Part::Body | Part::Dismiss => Press::Dismiss(self.key()),
            Part::Action(index) => Press::Action {
                card: self.key(),
                key: self.actions[index].0.clone(),
            },
            Part::Reply => Press::Reply(self.key()),
            Part::Silence => Press::Silence {
                app: self.toast.app.clone(),
                desktop: self.desktop.clone(),
            },
            Part::Snooze => Press::Snooze(self.key()),
        }
    }
}

// an app's notifications, newest first: `front` is the newest
struct Group {
    key: u64,
    ids: Vec<CardKey>,
    front: Card,

    // a Critical one among them shows on the stack
    critical: bool,
}

// what the list shows: a live Activity's actions, a notification, or an app's stack closed or open
enum Entry {
    Live(super::live::Live),
    Card(Card),
    Stack(Group),
    Head(Group),
}

impl Entry {
    fn shape(&self) -> Shape {
        match self {
            Entry::Live(live) => Shape {
                item: Item::Live(live.key),
                look: Look::Live,
                actions: live.shown.actions.len(),
                reply: false,
            },
            Entry::Card(card) => card.shape(),
            Entry::Stack(group) => group.shape(Look::Stack),
            Entry::Head(group) => group.shape(Look::Head),
        }
    }

    fn press(&self, part: Part) -> Press {
        match self {
            Entry::Live(live) => match part {
                Part::Body => Press::LiveOpen,
                Part::Action(index) => Press::Live {
                    id: live.shown.id.clone(),
                    serial: live.shown.serial,
                    key: live.shown.actions[index].key.clone(),
                },
                _ => Press::None,
            },
            Entry::Card(card) => card.press(part),
            Entry::Stack(group) | Entry::Head(group) => match part {
                Part::Dismiss => Press::DismissAll(group.ids.clone()),
                Part::Snooze => Press::None,
                Part::Silence => Press::Silence {
                    app: group.front.toast.app.clone(),
                    desktop: group.front.desktop.clone(),
                },
                Part::Body | Part::Action(_) | Part::Reply => Press::Toggle(group.key),
            },
        }
    }
}

impl Group {
    fn shape(&self, look: Look) -> Shape {
        Shape {
            item: Item::Group {
                key: self.key,
                members: fingerprint(&self.ids),
            },
            look,
            actions: 0,
            reply: false,
        }
    }
}

// the same for the same app within a run, which is as long as a stack open is kept
fn group(app: &str) -> u64 {
    fingerprint(app)
}

fn fingerprint<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);

    hasher.finish()
}

/*
 * newest first, a replaced one counting from its replacement; one its rule keeps out of the
 * history never shows here, only as its Banner. An app's notifications are a stack, placed by its
 * newest, or a head and each of them while its key is in `open`; one alone is a card
 */
fn rows(focus: &Focus) -> Vec<Entry> {
    let mut rows: Vec<Entry> = if !focus.filter.active() && crate::modules::on("live") {
        super::live::rows(Instant::now())
            .into_iter()
            .map(Entry::Live)
            .collect()
    } else {
        Vec::new()
    };

    let mut history = cards();
    focus.filter.apply(&mut history);
    rows.extend(rows_of(&history, &focus.open));
    rows
}

// the rows `cards` make, the stacks in `open` showing their own cards under their head
fn rows_of(cards: &[Card], open: &[u64]) -> Vec<Entry> {
    let mut apps: Vec<Vec<Card>> = Vec::new();

    for card in cards.iter().cloned() {
        match apps
            .iter_mut()
            .find(|cards| cards.first().is_some_and(|first| first.app == card.app))
        {
            Some(cards) => cards.push(card),
            None => apps.push(vec![card]),
        }
    }

    let mut rows = Vec::new();

    for mut cards in apps {
        if cards.len() == 1 {
            rows.extend(cards.pop().map(Entry::Card));

            continue;
        }

        let key = group(&cards[0].app);

        let stack = Group {
            key,
            ids: cards.iter().map(Card::key).collect(),
            critical: cards.iter().any(|card| card.critical),
            front: cards[0].clone(),
        };

        if open.contains(&key) {
            rows.push(Entry::Head(stack));
            rows.extend(cards.into_iter().map(Entry::Card));
        } else {
            rows.push(Entry::Stack(stack));
        }
    }

    rows
}

// newest first
fn cards() -> Vec<Card> {
    #[cfg(test)]
    if let Some(history) = tests::HISTORY.get() {
        return history.clone();
    }

    let notifications = Notifications::read();

    let mut cards: Vec<Card> = notifications
        .active()
        .filter(|notification| notification.effects().history)
        .map(Card::of)
        .collect();
    cards.sort_by_key(|card| Reverse(card.received));

    cards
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
                    header(monitor, visit, &focus.filter, &controls),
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

// how many notifications the rows hold: a stack holds all of an app's, its head none
fn count(rows: &[Entry]) -> usize {
    rows.iter()
        .map(|row| match row {
            Entry::Live(_) => 0,
            Entry::Card(_) => 1,
            Entry::Stack(group) => group.ids.len(),
            Entry::Head(_) => 0,
        })
        .sum()
}

const PRIORITIES: &str = "All priorities";
const CRITICAL: &str = "Critical only";
const RESET: &str = "Reset filters";
const CLEAR: &str = "Clear all";
const DND: &str = "Do Not Disturb";

struct Controls {
    search: f32,
    action: f32,
    dnd: f32,
}

impl Controls {
    fn new(width: f32) -> Self {
        Self::measured(width, |label| match pill_label(label).width() {
            Size::Fixed(natural) => natural,
            _ => width,
        })
    }

    // Keep both right edges aligned and the search field still when filters change.
    fn measured(width: f32, measure: impl Fn(&str) -> f32) -> Self {
        let longest = [PRIORITIES, CRITICAL, RESET, CLEAR]
            .into_iter()
            .map(&measure)
            .fold(0.0, f32::max);
        let padding = 2.0 * PILL_PADDING;
        let available = width - CONTROL_GAP;
        let action = (longest.ceil() + padding).max(104.0).min(available * 0.4);
        let search = available - action;
        let dnd = (measure(DND).ceil() + DND_EXTRA + padding).min(search);
        Self {
            search,
            action,
            dnd,
        }
    }
}

fn header(monitor: &str, visit: u64, filter: &Filter, controls: &Controls) -> Row {
    if TextInput::text(SEARCH) != filter.query {
        TextInput::set_text(SEARCH, &filter.query);
    }
    let roles = theme::island();
    let output = monitor.to_owned();
    let submit = monitor.to_owned();
    let field_width = controls.search;
    let input = TextInput::new(SEARCH)
        .width((field_width - 42.0).max(1.0))
        .size(theme::text::BODY)
        .color(roles.on_surface)
        .placeholder("Search notifications")
        .on_change(move |query| {
            let mut focus = focus(&output);
            if focus.ring.current(visit) {
                focus.filter.query = query;
                focus.restart(false);
                store(focus);
                typing(&output);
            }
        })
        .on_submit(move |_| {
            let mut focus = focus(&submit);
            if focus.ring.current(visit) {
                TextInput::blur();
                focus.restart(true);
                store(focus);
                typing(&submit);
            }
        });
    let focused = TextInput::is_focused(SEARCH);
    let search = Rectangle::new()
        .width(field_width)
        .height(HEADER)
        .radius(theme::panel_radius(HEADER / 2.0))
        .fill(roles.surface_container)
        .border(
            if focused { RING } else { 1.0 },
            if focused {
                roles.primary
            } else {
                theme::faded(roles.outline, 0.30)
            },
        )
        .cursor(Cursor::Text)
        .on_click(super::on_left(|| TextInput::focus(SEARCH)))
        .align_child(Center, Center)
        .semantics(|| {
            Semantics::new(Role::TextInput, "search")
                .text(filter.query.as_str())
                .focused(focused)
        })
        .child(
            Row::new(children![
                Icon::Search.on(16.0, roles.on_surface_variant),
                input
            ])
            .gap(6.0)
            .align(Center),
        );
    let critical = pill(
        monitor,
        label_in(
            if filter.critical {
                CRITICAL
            } else {
                PRIORITIES
            },
            controls.action - 2.0 * PILL_PADDING,
        )
        .color(if filter.critical {
            roles.primary
        } else {
            roles.on_surface
        }),
        (controls.action, HEADER),
        false,
        Some(Press::Critical),
    )
    .semantics(|| Semantics::new(Role::Toggle, "critical only").checked(filter.critical));
    Row::new(children![search, critical])
        .width(width())
        .height(HEADER)
        .gap(CONTROL_GAP)
        .align(Center)
}

// an icon and what it means, in the middle of where the cards go
fn state(icon: Rectangle, title: &str, detail: &str) -> Rectangle {
    let mut lines = children![
        icon,
        centered_in(
            Text::new(title)
                .size(theme::text::BODY)
                .color(theme::island().on_surface)
                .weight(theme::text::SEMIBOLD),
            width()
        ),
    ];

    if !detail.is_empty() {
        lines.push(Box::new(centered_in(
            Text::new(detail)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::MEDIUM),
            width(),
        )));
    }

    Rectangle::new()
        .width(width())
        .height(STATE.min(room()))
        .align_child(Center, Center)
        .child(Column::new(lines).gap(6.0).align(Center))
}

/*
 * the cards scrolled `offset` down, clipped to the list, which only reacts where a card shows;
 * a thumb in the inset says where while they do not all fit
 */
fn list(
    monitor: &str,
    visit: u64,
    cards: &[Entry],
    shapes: &[Shape],
    ring: Option<Place>,
    offset: f32,
    fields: &HashMap<CardKey, Field>,
) -> Stack {
    let controls = control_width();
    let column = Column::new(
        cards
            .iter()
            .enumerate()
            .map(|(row, card)| {
                let ring = ring
                    .filter(|place| place.row == row)
                    .map(|place| place.column);

                match card {
                    Entry::Live(live) => {
                        let shown = live.clone();
                        let press_monitor = monitor.to_owned();

                        Box::new(super::live::card(live, width(), ring, move |index| {
                            let action = &shown.shown.actions[index];

                            click(
                                &press_monitor,
                                Press::Live {
                                    id: shown.shown.id.clone(),
                                    serial: shown.shown.serial,
                                    key: action.key.clone(),
                                },
                            );
                        }))
                    }
                    Entry::Card(card) => Box::new(self::card(
                        monitor,
                        visit,
                        card,
                        ring,
                        fields.get(&card.key()).copied(),
                        controls,
                    )) as Box<dyn Widget>,
                    Entry::Stack(group) => Box::new(stack(monitor, group, ring, controls)),
                    Entry::Head(group) => Box::new(head(monitor, group, ring, controls)),
                }
            })
            .collect(),
    )
    .width(width())
    .gap(card_gap());

    let most = most(shapes);
    let visual = super::smooth_scroll::visual(
        "notifications::list",
        offset,
        most,
        kanade_runtime::clock::now(),
    );

    let scrolled = monitor.to_owned();

    let viewport = Rectangle::new()
        .width(width())
        .height(listed(shapes))
        .clip()
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::List, "cards"))
        .on_scroll(move |Scroll { y, .. }| wheel(&scrolled, y))
        .child(
            Rectangle::new()
                .width(width())
                .height(content(shapes))
                .align_child(Start, Start)
                .translate(0.0, -visual)
                .child(column),
        );

    let mut layers = children![viewport];

    if most > 0.0 {
        let length = (room() * room() / content(shapes)).max(TARGET);
        let at = (room() - length) * visual / most;

        layers.push(Box::new(
            Rectangle::new()
                .width(3.0)
                .height(length)
                .radius(radius::HAIRLINE)
                .fill(theme::island().surface_container_high)
                .translate(width() + 7.0, at),
        ));
    }

    Stack::new(layers).width(width()).height(listed(shapes))
}

// macOS-style relative timestamp for Notification Center cards ("now", "2m", "1h", "1d")
fn relative_timestamp(received: SystemTime, now: SystemTime) -> String {
    let secs = now
        .duration_since(received)
        .map_or(0, |elapsed| elapsed.as_secs());

    if secs < 45 {
        String::from("now")
    } else if secs < 3600 {
        format!("{}m", (secs / 60).max(1))
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

// The sender and timestamp, summary and body.
fn lines(card: &Card, critical: bool, words_width: f32) -> Vec<Box<dyn Widget>> {
    let roles = theme::island();
    let sender = Text::new(&card.toast.app)
        .size(theme::text::LABEL_SMALL)
        .color(roles.on_surface_variant)
        .weight(theme::text::MEDIUM)
        .elide();

    let mut tags: Vec<Box<dyn Widget>> = Vec::new();

    // said in words before the sender, so it never rests on color alone or elides away
    if critical {
        tags.push(Box::new(
            Text::new("Critical")
                .size(theme::text::LABEL_SMALL)
                .color(theme::signals().critical)
                .weight(theme::text::SEMIBOLD),
        ));
    }

    tags.push(Box::new(sender));

    let from: Box<dyn Widget> = if tags.len() == 1 {
        tags.remove(0)
    } else {
        Box::new(Row::new(tags).gap(6.0).align(Center))
    };

    let header = Row::new(vec![
        from,
        Box::new(
            Text::new(relative_timestamp(card.received, SystemTime::now()))
                .size(theme::text::LABEL_SMALL)
                .color(theme::faded(roles.on_surface_variant, 0.8))
                .weight(theme::text::MEDIUM),
        ),
    ])
    .width(words_width)
    .gap(6.0)
    .justify(SpaceBetween)
    .align(Center);

    let mut lines = vec![
        Box::new(header) as Box<dyn Widget>,
        Box::new(
            Text::new(&card.toast.summary)
                .size(theme::text::BODY)
                .color(roles.on_surface)
                .weight(theme::text::SEMIBOLD)
                .elide(),
        ) as Box<dyn Widget>,
    ];

    if !card.toast.body.is_empty() {
        lines.push(Box::new(
            Text::new(&card.toast.body)
                .size(theme::text::LABEL)
                .color(roles.on_surface_variant)
                .weight(theme::text::MEDIUM)
                .elide(),
        ));
    }

    lines
}

fn badge(count: usize, width: f32) -> Rectangle {
    let roles = theme::island();
    let label = pill_label(&format!("Expand {count}")).color(roles.on_surface);

    Rectangle::new()
        .width(width)
        .height(18.0)
        .radius(9.0)
        .fill(theme::faded(roles.surface_container_high, 0.85))
        .border(1.0, theme::faded(roles.outline, 0.4))
        .align_child(Center, Center)
        .child(centered_in(label, width))
}

// A drag survives redraws but belongs to only one visit and one version of a card.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Source {
    visit: u64,
    id: u32,
    version: u64,
}

const SWIPE_DISTANCE: f32 = 64.0;

#[derive(Default)]
struct Swipe {
    source: Option<Source>,
    origin: Point,
    dx: f32,
    dy: f32,
    moved: bool,
    suppress: Option<Source>,
    returning: Option<(Source, Spring<1>)>,
}

impl Service for Swipe {
    fn new() -> Self {
        Self::default()
    }
}

impl Swipe {
    fn motion(&mut self, source: Source, point: Point) {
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

    fn ready(&self) -> bool {
        self.dx.abs() >= SWIPE_DISTANCE && self.horizontal()
    }

    fn horizontal(&self) -> bool {
        self.dx.abs() >= self.dy.abs() * 2.0
    }

    fn shift(&self, source: Source) -> f32 {
        if self.source == Some(source) && self.moved && self.horizontal() {
            self.dx.clamp(-80.0, 80.0)
        } else {
            0.0
        }
    }

    fn returning(&self, source: Source, now: Instant, mode: Mode) -> Option<f32> {
        let (owner, spring) = self.returning?;
        (owner == source && mode == Mode::Spring && !spring.settled(now)).then(|| spring.at(now)[0])
    }

    fn finish(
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

fn swipable(monitor: &str, visit: u64, card: &Card, words: f32) -> Rectangle {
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
        .on_click(super::on_left(move || {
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

/*
 * the sender's picture, who sent it, the summary and the body, a dismiss in the corner, and the
 * actions under the text. Pressing it opens it. `ring` is the column the ring is on
 */
fn card(
    monitor: &str,
    visit: u64,
    card: &Card,
    ring: Option<usize>,
    field: Option<Field>,
    controls: f32,
) -> Rectangle {
    let roles = theme::island();
    let words = width() - 2.0 * CARD_INSET - TILE - 3.0 * TILE_GAP - TARGET - controls;

    // After the actions and optional reply come silence, snooze and dismiss.
    let tail = card.actions.len() + 1 + usize::from(card.reply.is_some());

    let snooze = format!("Snooze {SNOOZE_MINUTES}m");
    let top = Row::new(children![
        swipable(monitor, visit, card, words),
        Column::new(children![
            quiet(
                monitor,
                controls,
                card.press(Part::Silence),
                notifications::silence::covers(&card.toast.app, &card.desktop),
                ring == Some(tail),
            ),
            card_button(
                monitor,
                controls,
                card.press(Part::Snooze),
                "snooze",
                &snooze,
                ring == Some(tail + 1)
            ),
        ])
        .gap(2.0),
        dismiss(monitor, card.press(Part::Dismiss), ring == Some(tail + 2)),
    ])
    .gap(TILE_GAP)
    .align(Start);

    let mut parts = children![top];

    if !card.actions.is_empty() {
        parts.push(Box::new(actions(monitor, card, ring, words + TARGET)));
    }

    if let Some(placeholder) = &card.reply {
        parts.push(Box::new(reply(
            monitor,
            visit,
            card,
            placeholder,
            ring == Some(card.actions.len() + 1),
            words + TARGET,
            field,
        )));
    }

    let press = card.press(Part::Body);
    let monitor = monitor.to_owned();

    let surface = Rectangle::new()
        .width(width())
        .height(card.shape().height())
        .radius(theme::panel_radius(radius::CARD))
        .continuous()
        .fill(roles.surface_container)
        .padding(CARD_INSET)
        .align_child(Start, Start)
        .identity((visit, card.key()))
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Item, "card").content(card.toast.summary.as_str()))
        .on_click(super::on_left(move || {
            click(&monitor, press.clone());
        }))
        .child(Column::new(parts).gap(8.0));

    if ring == Some(0) {
        surface.border_if(true)
    } else {
        surface.border(1.0, theme::faded(roles.outline, 0.45))
    }
}

/*
 * an app's newest notification with a count, and the edge of one or two more behind it. Pressing it
 * opens the stack; its cross dismisses every notification of the app. `ring` is the column the ring
 * is on
 */
fn stack(monitor: &str, group: &Group, ring: Option<usize>, controls: f32) -> Stack {
    let roles = theme::island();
    let card = &group.front;
    let words = width() - 2.0 * CARD_INSET - TILE - 3.0 * TILE_GAP - TARGET - controls;

    let top = Row::new(children![
        view::toast_tile(&card.toast, TILE, radius::TILE, &roles),
        Column::new(lines(card, group.critical, words))
            .width(words)
            .gap(1.0),
        Column::new(children![
            quiet(
                monitor,
                controls,
                Press::Silence {
                    app: card.toast.app.clone(),
                    desktop: card.desktop.clone(),
                },
                notifications::silence::covers(&card.toast.app, &card.desktop),
                ring == Some(1),
            ),
            badge(group.ids.len(), controls),
        ])
        .gap(4.0),
        dismiss(
            monitor,
            Press::DismissAll(group.ids.clone()),
            ring == Some(2)
        ),
    ])
    .gap(TILE_GAP)
    .align(Start);

    let press = Press::Toggle(group.key);
    let clicked = monitor.to_owned();

    let front = Rectangle::new()
        .width(width())
        .height(CARD)
        .radius(theme::panel_radius(radius::CARD))
        .continuous()
        .fill(roles.surface_container)
        .padding(CARD_INSET)
        .align_child(Start, Start)
        .identity(("stack", group.key, &group.ids))
        .cursor(Cursor::Pointer)
        .semantics(|| {
            Semantics::new(Role::Item, "stack")
                .label(format!("Expand {}", group.ids.len()))
                .content(card.toast.app.as_str())
        })
        .on_click(super::on_left(move || {
            click(&clicked, press.clone());
        }))
        .child(top);

    let front = if ring == Some(0) {
        front.border_if(true)
    } else {
        front.border(1.0, theme::faded(roles.outline, 0.45))
    };

    // the notifications behind, each progressively narrower, lower, and dimmer, farthest first
    let behind = (group.ids.len() - 1).min(2);
    let mut layers: Vec<Box<dyn Widget>> = Vec::new();

    for depth in (1..=behind).rev() {
        let opacity = if depth == 1 { 0.72 } else { 0.48 };
        let depth = depth as f32;

        layers.push(Box::new(
            Rectangle::new()
                .width(width() - 2.0 * STACK * depth)
                .height(CARD)
                .radius(theme::panel_radius(radius::CARD))
                .continuous()
                .fill(roles.surface_container_high)
                .border(1.0, theme::faded(roles.outline, 0.35))
                .opacity(opacity)
                .translate(STACK * depth, STACK * depth / 2.0),
        ));
    }

    layers.push(Box::new(front));

    Stack::new(layers).width(width()).height(CARD + STACK)
}

/*
 * the line over an open stack's notifications: the app and how many, pressed to close the stack,
 * and a cross that dismisses them all. `ring` is the column the ring is on
 */
fn head(monitor: &str, group: &Group, ring: Option<usize>, controls: f32) -> Rectangle {
    let less = Text::new(format!("Collapse {}", group.ids.len()))
        .size(theme::text::LABEL_SMALL)
        .color(theme::island().on_surface_variant)
        .weight(theme::text::MEDIUM);

    let less_width = match less.width() {
        Size::Fixed(natural) => natural,
        _ => 70.0,
    };

    let words = width() - 2.0 * CARD_INSET - TARGET - controls - less_width - 3.0 * TILE_GAP - 4.0;

    let label = Text::new(&group.front.toast.app)
        .size(theme::text::LABEL_SMALL)
        .color(theme::island().on_surface)
        .weight(theme::text::SEMIBOLD)
        .elide();

    let roles = theme::island();
    let head = Rectangle::new()
        .width(width())
        .height(HEAD)
        .radius(theme::panel_radius(HEAD / 2.0))
        .continuous()
        .fill(theme::faded(roles.surface_container, 0.82))
        .padding(Padding {
            top: 0.0,
            right: 6.0,
            bottom: 0.0,
            left: CARD_INSET,
        })
        .align_child(Start, Center)
        .identity(("head", group.key, &group.ids))
        .cursor(Cursor::Pointer);

    let head = if ring == Some(0) {
        head.border(RING, roles.on_surface)
    } else {
        head.border(1.0, theme::faded(roles.outline, 0.45))
    };

    let press = Press::Toggle(group.key);
    let clicked = monitor.to_owned();

    head.semantics(|| {
        Semantics::new(Role::Button, "head")
            .label(format!("Collapse {}", group.ids.len()))
            .content(group.front.toast.app.as_str())
    })
    .on_click(super::on_left(move || {
        click(&clicked, press.clone());
    }))
    .child(
        Row::new(children![
            Column::new(children![label]).width(words),
            less,
            quiet(
                monitor,
                controls,
                Press::Silence {
                    app: group.front.toast.app.clone(),
                    desktop: group.front.desktop.clone(),
                },
                notifications::silence::covers(&group.front.toast.app, &group.front.desktop),
                ring == Some(1),
            ),
            dismiss(
                monitor,
                Press::DismissAll(group.ids.clone()),
                ring == Some(2)
            ),
        ])
        .gap(TILE_GAP)
        .align(Center),
    )
}

// a pill per action, as wide as fits, under the text
fn actions(monitor: &str, card: &Card, ring: Option<usize>, width: f32) -> Row {
    let count = card.actions.len() as f32;
    let each = ((width - 6.0 * (count - 1.0)) / count).min(ACTION_WIDTH);

    let pills = card
        .actions
        .iter()
        .enumerate()
        .map(|(index, (_, label))| {
            let press = card.press(Part::Action(index));

            Box::new(
                pill(
                    monitor,
                    label_in(label, each - 2.0 * PILL_PADDING),
                    (each, TARGET),
                    ring == Some(index + 1),
                    Some(press),
                )
                .semantics(|| Semantics::new(Role::Button, "action").content(label.as_str())),
            ) as Box<dyn Widget>
        })
        .collect();

    // under the text, not the picture
    Row::new(children![
        Rectangle::new().width(TILE).height(TARGET),
        Row::new(pills).gap(6.0),
    ])
    .gap(TILE_GAP)
}

/*
 * the reply field under a card's actions: a click on it, or on the pill around it, gives it the
 * keyboard, and Enter sends. `ring` is whether the keyboard ring is on it; without a field (the
 * pool spent on what shows) the pill says it is there but takes nothing
 */
fn reply(
    monitor: &str,
    visit: u64,
    card: &Card,
    placeholder: &str,
    ring: bool,
    width: f32,
    field: Option<Field>,
) -> Row {
    let roles = theme::island();
    let placeholder = if placeholder.is_empty() {
        "Reply"
    } else {
        placeholder
    };

    let pill = Rectangle::new()
        .width(width)
        .height(TARGET)
        .radius(theme::panel_radius(TARGET / 2.0))
        .fill(theme::faded(roles.surface_container_high, 0.55))
        .padding(Padding {
            top: 0.0,
            right: PILL_PADDING,
            bottom: 0.0,
            left: PILL_PADDING,
        })
        .align_child(Start, Center)
        .cursor(Cursor::Text);

    let pill = match field {
        Some(field) => {
            let output = monitor.to_owned();
            let sent = monitor.to_owned();
            let key = card.key();

            let input = TextInput::new(field.name())
                .width(width - 2.0 * PILL_PADDING - 2.0)
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface)
                .placeholder(placeholder)
                .on_change(move |_| typing(&output))
                .on_submit(move |text| send(&sent, visit, key, field, &text));

            pill.on_click(super::on_left(move || TextInput::focus(field.name())))
                .child(input)
        }
        None => pill.opacity(DISABLED).child(
            Text::new(placeholder)
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface_variant)
                .weight(theme::text::MEDIUM),
        ),
    };

    let pill = if ring {
        pill.border(RING, roles.on_surface)
    } else {
        pill.border(1.0, theme::faded(roles.outline, 0.30))
    };

    Row::new(children![Rectangle::new().width(TILE).height(TARGET), pill,]).gap(TILE_GAP)
}

fn pill_label(label: &str) -> Text {
    Text::new(label)
        .size(theme::text::LABEL_SMALL)
        .weight(theme::text::SEMIBOLD)
}

fn label_in(label: &str, width: f32) -> Text {
    centered_in(pill_label(label).color(theme::island().on_surface), width)
}

// Elided text fills its width, so keep the natural width while it fits.
fn centered_in(text: Text, width: f32) -> Text {
    match text.width() {
        Size::Fixed(natural) if natural <= width => text,
        _ => text.elide(),
    }
}

// Silence or Unsilence for this app: no Banner and no sound, history kept
fn quiet(monitor: &str, width: f32, press: Press, silenced: bool, ring: bool) -> Rectangle {
    let label = if silenced { "Unsilence" } else { "Silence" };
    card_button(monitor, width, press, "silence", label, ring)
}

fn card_button(
    monitor: &str,
    width: f32,
    press: Press,
    name: &'static str,
    label: &str,
    ring: bool,
) -> Rectangle {
    let monitor = monitor.to_owned();

    Rectangle::new()
        .width(width)
        .height(TARGET)
        .radius(theme::panel_radius(TARGET / 2.0))
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, name).label(label))
        .on_click(super::on_left(move || {
            click(&monitor, press.clone());
        }))
        .child(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface)
                .weight(theme::text::MEDIUM)
                .elide(),
        )
        .border_if(ring)
}

// a round frosted target with a cross, pressed to close the notification, or a stack's
fn dismiss(monitor: &str, press: Press, ring: bool) -> Rectangle {
    let monitor = monitor.to_owned();
    let roles = theme::island();

    let label = match &press {
        Press::DismissAll(cards) => format!("Dismiss {} notifications", cards.len()),
        _ => "Dismiss notification".to_owned(),
    };
    // on the same 20 unit grid as every icon, so its 10 point cross keeps the icons' line
    let cross = Icon::Dismiss.on(16.0, roles.on_surface_variant);

    let button = Rectangle::new()
        .width(TARGET)
        .height(TARGET)
        .radius(TARGET / 2.0)
        .fill(theme::faded(roles.surface_container_high, 0.65))
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, "dismiss").label(label))
        .on_click(super::on_left(move || {
            click(&monitor, press.clone());
        }))
        .child(cross);

    if ring {
        button.border_if(true)
    } else {
        button.border(1.0, theme::faded(roles.outline, 0.4))
    }
}

// Do Not Disturb with a switch that says whether it is on, and Clear all while there is any
fn footer(
    monitor: &str,
    dnd: bool,
    any: bool,
    filter: &Filter,
    ring: Option<usize>,
    controls: &Controls,
) -> Row {
    let roles = theme::island();
    let (track, knob, at) = if dnd {
        (roles.primary, roles.on_primary, 14.0)
    } else {
        (roles.surface_container, roles.on_surface_variant, 0.0)
    };
    let switch = Rectangle::new()
        .width(TRACK)
        .height(16.0)
        .radius(8.0)
        .fill(track)
        .border(1.0, if dnd { track } else { knob })
        .padding(3.0)
        .align_child(Start, Center)
        .child(
            Rectangle::new()
                .width(10.0)
                .height(10.0)
                .radius(5.0)
                .fill(knob)
                .translate(at, 0.0),
        );

    let dnd = pill(
        monitor,
        Row::new(children![
            Icon::Moon.draw(MOON),
            label_in(DND, controls.dnd - 2.0 * PILL_PADDING - DND_EXTRA),
            switch,
        ])
        .gap(CONTROL_GAP)
        .align(Center),
        (controls.dnd, FOOTER),
        ring == Some(0),
        Some(Press::Dnd),
    )
    .semantics(|| Semantics::new(Role::Toggle, "dnd").checked(dnd));

    let filtered = filter.active();
    let clear = pill(
        monitor,
        label_in(
            if filtered { RESET } else { CLEAR },
            controls.action - 2.0 * PILL_PADDING,
        ),
        (controls.action, FOOTER),
        ring == Some(1),
        if filtered {
            Some(Press::Reset)
        } else {
            any.then_some(Press::Clear)
        },
    )
    .semantics(|| {
        Semantics::new(
            Role::Button,
            if filtered { "reset filters" } else { "clear" },
        )
        .disabled(!any && !filtered)
    });

    Row::new(children![dnd, clear])
        .width(width())
        .height(FOOTER)
        .justify(SpaceBetween)
        .align(Center)
}

// outlined, the ring in place of the outline; none to press leaves it faded and not pressable
fn pill(
    monitor: &str,
    child: impl Widget + 'static,
    (width, height): (f32, f32),
    ring: bool,
    press: Option<Press>,
) -> Rectangle {
    let roles = theme::island();
    let pill = Rectangle::new()
        .width(width)
        .height(height)
        .radius(theme::panel_radius(height / 2.0))
        .continuous()
        .fill(theme::faded(roles.surface_container_high, 0.72))
        .padding(Padding {
            top: 0.0,
            right: PILL_PADDING,
            bottom: 0.0,
            left: PILL_PADDING,
        })
        .align_child(Center, Center)
        .child(child);

    let pill = super::pill_face(pill);
    let pill = if ring {
        pill.border(RING, roles.on_surface)
    } else {
        pill.border(1.0, theme::faded(roles.outline, 0.48))
    };

    let monitor = monitor.to_owned();

    match press {
        Some(press) => pill
            .cursor(Cursor::Pointer)
            .on_click(super::on_left(move || {
                click(&monitor, press.clone());
            })),
        None => pill.opacity(DISABLED),
    }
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
    fn step(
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
fn click(monitor: &str, press: Press) {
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
        Press::Dismiss(card) => Notifications::dismiss_version(card.id, card.version),
        Press::Snooze(card) => Notifications::snooze(
            card.id,
            card.version,
            Instant::now() + Duration::from_secs(SNOOZE_MINUTES * 60),
        ),
        Press::DismissAll(cards) => {
            for card in cards {
                Notifications::dismiss_version(card.id, card.version);
            }
        }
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
fn wheel(monitor: &str, lines: f32) {
    let _output = theme::Output::enter(monitor);
    let mut focus = focus(monitor);

    let shapes: Vec<Shape> = rows(&focus).iter().map(Entry::shape).collect();
    let most = most(&shapes);

    focus.offset = (focus.offset.clamp(0.0, most) + lines * WHEEL).clamp(0.0, most);

    store(focus);
}

// this visit's focus, a fresh one when the stored one is from an earlier opening
fn focus(monitor: &str) -> Focus {
    let (visit, held) = {
        let island = IslandService::read();

        (island.visit(), island.held(monitor))
    };

    Focus::read().of(visit, held)
}

// one of the fixed reply fields, by its place in the pool
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Field(usize);

impl Field {
    fn name(self) -> &'static str {
        SLOT_NAMES[self.0]
    }
}

// whose text a slot holds: a card of one output, in one visit of the Surface
#[derive(Debug, Clone, PartialEq, Eq)]
struct Owner {
    wanted: bool,
    monitor: String,
    key: CardKey,
    visit: u64,
}

// the pool: who each slot is for, and the visit each output last showed
#[derive(Debug)]
struct Fields {
    owners: [Option<Owner>; SLOTS],
    visits: HashMap<String, u64>,
}

impl Default for Fields {
    fn default() -> Fields {
        Fields {
            owners: std::array::from_fn(|_| None),
            visits: HashMap::new(),
        }
    }
}

static FIELDS: LazyLock<Mutex<Fields>> = LazyLock::new(Mutex::default);

/*
 * the field of each reply card the list shows, kept from the last draw while its card stays, and
 * let go when the card leaves or the visit ends: what was typed in a slot is never the next card's
 */
fn reply_fields(
    monitor: &str,
    visit: u64,
    cards: &[Entry],
    shapes: &[Shape],
    offset: f32,
    ring: Option<usize>,
) -> HashMap<CardKey, Field> {
    // every reply card the list holds, so one that left lets its slot go
    let present: Vec<CardKey> = cards
        .iter()
        .filter_map(|entry| match entry {
            Entry::Card(card) if card.reply.is_some() => Some(card.key()),
            _ => None,
        })
        .collect();

    // what the drawn part shows, first, then the ring's; the rest keeps its text while a slot is free
    let mut wanted = Vec::new();

    for (row, entry) in cards.iter().enumerate() {
        let Entry::Card(card) = entry else {
            continue;
        };

        if card.reply.is_none() {
            continue;
        }

        let top = top(shapes, row);

        if top < offset + room() && top + shapes[row].height() > offset {
            wanted.push(card.key());
        }
    }

    if let Some(row) = ring
        && let Some(Entry::Card(card)) = cards.get(row)
        && card.reply.is_some()
        && !wanted.contains(&card.key())
    {
        wanted.push(card.key());
    }

    FIELDS.locked().fill(monitor, visit, &present, &wanted)
}

// the field of the reply card `key`, giving it a slot if it has none: a key may reach a card the
// last draw did not show yet
fn reply_field(monitor: &str, key: CardKey) -> Option<Field> {
    let visit = IslandService::read().visit();
    let mut fields = FIELDS.locked();

    fields.begin(monitor, visit);
    fields.give(monitor, key, visit, &[], TextInput::is_focused)
}

impl Fields {
    // an earlier visit's slots are all let go, the Surface starting fresh
    fn begin(&mut self, monitor: &str, visit: u64) {
        if self.visits.insert(monitor.to_owned(), visit) == Some(visit) {
            return;
        }

        for slot in 0..SLOTS {
            if self.owners[slot]
                .as_ref()
                .is_some_and(|owner| owner.monitor == monitor)
            {
                self.clear(slot);
            }
        }
    }

    // a card gone from the list keeps nothing of what was typed in its slot
    fn keep(&mut self, monitor: &str, present: &[CardKey]) {
        for slot in 0..SLOTS {
            let stale = self.owners[slot]
                .as_ref()
                .is_some_and(|owner| owner.monitor == monitor && !present.contains(&owner.key));

            if stale {
                self.clear(slot);
            }
        }
    }

    // who each card of `monitor` in `present` has, giving the `wanted` ones a slot
    fn fill(
        &mut self,
        monitor: &str,
        visit: u64,
        present: &[CardKey],
        wanted: &[CardKey],
    ) -> HashMap<CardKey, Field> {
        self.begin(monitor, visit);
        self.keep(monitor, present);

        for key in wanted {
            let _ = self.give(monitor, *key, visit, wanted, TextInput::is_focused);
        }

        let mut fields = HashMap::new();

        for (slot, owner) in self.owners.iter_mut().enumerate() {
            if let Some(owner) = owner
                && owner.monitor == monitor
                && present.contains(&owner.key)
            {
                owner.wanted = wanted.contains(&owner.key);
                fields.insert(owner.key, Field(slot));
            }
        }

        fields
    }

    // the slot of this card, giving it a free one, or one of this output's that `protected` does not name
    fn give(
        &mut self,
        monitor: &str,
        key: CardKey,
        visit: u64,
        protected: &[CardKey],
        focused: fn(&'static str) -> bool,
    ) -> Option<Field> {
        if let Some(slot) = (0..SLOTS).find(|&slot| {
            self.owners[slot]
                .as_ref()
                .is_some_and(|owner| owner.monitor == monitor && owner.key == key)
        }) {
            return Some(Field(slot));
        }

        let slot = (0..SLOTS)
            .find(|&slot| self.owners[slot].is_none())
            .or_else(|| {
                // A key can arrive before the next draw. Prefer slots outside the last view.
                self.owners
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, owner)| {
                        let owner = owner.as_ref()?;
                        (owner.monitor == monitor
                            && !protected.contains(&owner.key)
                            && !focused(SLOT_NAMES[slot]))
                        .then_some((owner.wanted, slot))
                    })
                    .min()
                    .map(|(_, slot)| slot)
            })?;

        self.clear(slot);
        self.owners[slot] = Some(Owner {
            wanted: true,
            monitor: monitor.to_owned(),
            key,
            visit,
        });

        Some(Field(slot))
    }

    // the slot is empty again, and what it held is not shown as another's
    fn clear(&mut self, slot: usize) {
        if self.owners[slot].take().is_none() {
            return;
        }

        let name = SLOT_NAMES[slot];

        TextInput::blur_if_focused(name);

        if !TextInput::text(name).is_empty() {
            TextInput::set_text(name, "");
        }
    }
}

// a key in a reply field: someone is using the island, so a held one waits the whole hold again
fn typing(monitor: &str) {
    IslandService::write().attend(monitor, Instant::now());
}

/*
 * the reply typed on a card goes to its sender, and the field is done; the card goes with the
 * notification when it closes. A callback kept from a field since given to another card, or since
 * an earlier visit, sends nothing
 */
fn send(monitor: &str, visit: u64, card: CardKey, field: Field, text: &str) {
    let owns = FIELDS.locked().owners[field.0]
        .as_ref()
        .is_some_and(|owner| owner.monitor == monitor && owner.key == card && owner.visit == visit);

    if !owns || !Notifications::reply_version(card.id, card.version, text) {
        return;
    }

    TextInput::set_text(field.name(), "");
    TextInput::blur_if_focused(field.name());
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use kanade_runtime::Key;

    use super::{
        At, Field, Fields, Item, Look, Part, Place, SLOTS, Shape, TextInput, footer_columns,
        relative_timestamp,
    };

    #[test]
    fn controls_reserve_padding_and_switch_space_for_wide_fonts() {
        use super::{
            CLEAR, CONTROL_GAP, CRITICAL, Controls, DND, DND_EXTRA, INSET, PILL_PADDING,
            PRIORITIES, RESET,
        };

        for width in [520.0, 800.0].map(|body| body - 2.0 * INSET) {
            for advance in [7.25, 10.0, 12.0] {
                let measure = |label: &str| label.chars().count() as f32 * advance;
                let controls = Controls::measured(width, measure);
                for label in [PRIORITIES, CRITICAL, RESET, CLEAR] {
                    assert!(controls.action >= measure(label) + 2.0 * PILL_PADDING);
                }
                assert!(controls.dnd >= measure(DND) + DND_EXTRA + 2.0 * PILL_PADDING);
                assert!(controls.dnd <= controls.search);
                assert_eq!(controls.search + CONTROL_GAP + controls.action, width);
            }
        }
    }

    #[test]
    fn oversized_labels_elide_without_displacing_the_switch_or_search() {
        use super::{Controls, DND_EXTRA, PILL_PADDING, Size, Widget, centered_in, pill_label};

        let controls = Controls::measured(280.0, |_| 600.0);
        let room = controls.dnd - DND_EXTRA - 2.0 * PILL_PADDING;
        assert!(room > 0.0 && controls.dnd <= controls.search);
        let long = pill_label(&"W".repeat(100));
        assert_eq!(centered_in(long, room).width(), Size::Parent);
        let short = pill_label("OK");
        let natural = short.width();
        assert_eq!(centered_in(short, room).width(), natural);
    }

    fn message(id: u32, critical: bool) -> super::Card {
        super::Card {
            id,
            version: 1,
            app: "Mail".into(),
            critical,
            default: false,
            desktop: String::new(),
            toast: super::Toast {
                app: "Mail".into(),
                summary: "Résumé".into(),
                body: "Invoice due".into(),
                image: None,
            },
            actions: vec![("pay".into(), "Pay".into())],
            reply: None,
            received: SystemTime::UNIX_EPOCH,
        }
    }

    pub(super) static HISTORY: std::sync::OnceLock<Vec<super::Card>> = std::sync::OnceLock::new();

    #[test]
    fn output_spacing_follows_open_reload_and_input() {
        use super::{Daemon, Focus, IslandService, Surface, key, wheel};
        use crate::config;
        use kanade_runtime::service::{self, Service};
        use std::time::Instant;

        // Isolate the installed config and notification history from other tests.
        const CHILD: &str = "KANADE_TEST_NOTIFICATION_SPACING";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "surfaces::notifications::tests::output_spacing_follows_open_reload_and_input",
                ])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }

        let configure = |spacing| {
            let mut cfg = config::Config::default();
            let table = format!("[output.panel.appearance]\nspacing={spacing}")
                .parse()
                .unwrap();
            assert!(config::apply_table(&mut cfg, &table).is_empty());
            config::install(cfg);
            config::announce();
            service::derive();
        };
        configure(80);
        crate::modules::resolve_fixture(&config::get());
        HISTORY.get_or_init(|| {
            (1..=16)
                .map(|id| {
                    let mut card = message(id, id <= 2);
                    card.app = format!("Mail {id}");
                    card
                })
                .collect()
        });
        super::start();
        service::derive();
        IslandService::write().open("panel", Surface::Notifications, Instant::now());
        service::derive();
        let height = || {
            IslandService::read()
                .shape("panel", Instant::now() + Duration::from_secs(5))
                .height
        };
        assert_eq!(height(), super::asks(&[]) - 4.0);

        *Daemon::write() = Daemon::Running;
        assert!(key("panel", Key::Shortcut('k')));
        service::derive();
        let shapes = super::shapes(&super::cards(), &[]);
        let short = super::asks(&shapes[..2]);
        assert_eq!(height(), short - 6.0);
        configure(120);
        assert_eq!(height(), short + 6.0);

        assert!(key("panel", Key::Shortcut('k')));
        service::derive();
        let global = super::most(&shapes);
        wheel("panel", 1000.0);
        assert_eq!(Focus::read().offset, global + 28.0);
        wheel("panel", -1000.0);
        for _ in 0..16 {
            assert!(key("panel", Key::Down));
        }
        assert_eq!(Focus::read().offset, global + 28.0);
    }

    #[test]
    fn spacing_keeps_keyboard_reveal_aligned_with_the_scroll_limits() {
        use super::{Entry, Focus, Ring, asks, listed, most, room, top};

        let rows: Vec<_> = (1..=16).map(|id| Entry::Card(message(id, false))).collect();
        let cards: Vec<_> = rows.iter().map(Entry::shape).collect();
        for (spacing, section, gap) in [(80, 8.0, 6.4), (100, 10.0, 8.0), (120, 12.0, 9.6)] {
            let mut config = crate::config::Config::default();
            config.appearance.spacing = spacing;
            let _output = super::theme::Output::for_test(config);
            let height = cards[0].height();
            let fixed = 2.0 * super::INSET + super::HEADER + super::FOOTER + 2.0 * section;
            assert_eq!(asks(&[]), fixed + super::STATE);
            assert_eq!(listed(&cards[..2]), 2.0 * height + gap);
            assert_eq!(listed(&cards), super::view::largest().height - fixed);
            assert_eq!(top(&cards, 15), 15.0 * height + 15.0 * gap);
            assert_eq!(most(&cards), asks(&cards) - super::view::largest().height);

            let mut focus = Focus {
                ring: Ring::start(1, true).onto(At::on(Place { row: 0, column: 0 }, &cards)),
                ..Focus::default()
            };
            for _ in 1..cards.len() {
                focus = focus.step(Key::Down, &rows, &cards).unwrap().0;
            }
            assert_eq!(focus.offset, most(&cards));
            assert_eq!(focus.offset + room(), top(&cards, 15) + height);
            for _ in 1..cards.len() {
                focus = focus.step(Key::Up, &rows, &cards).unwrap().0;
            }
            assert_eq!(focus.offset, 0.0);
        }
    }

    #[test]
    fn swipe_dismisses_only_on_horizontal_release_and_never_opens_after_a_drag() {
        use super::{Point, Source, Swipe};
        let source = Source {
            visit: 2,
            id: 3,
            version: 4,
        };
        let mut swipe = Swipe::default();
        let config = crate::config::Config::default();
        let now = std::time::Instant::now();
        for (x, y, released, ready, suppress) in [
            (70.0, 4.0, true, true, true),
            (-64.0, 0.0, true, true, true),
            (90.0, 0.0, false, true, true),
            (90.0, 80.0, true, false, true),
            (40.0, 0.0, true, false, true),
            (2.0, 1.0, true, false, false),
        ] {
            swipe.motion(source, Point::default());
            swipe.motion(source, Point { x, y });
            assert_eq!(swipe.ready(), ready);
            let shift = swipe.shift(source);
            assert_eq!(shift.abs() >= super::SWIPE_DISTANCE, ready);
            if y == 80.0 || !suppress {
                assert_eq!(shift, 0.0);
            }
            assert_eq!(
                swipe.shift(Source {
                    version: 5,
                    ..source
                }),
                0.0
            );
            assert_eq!(
                swipe.finish(source, released, &config, now),
                released && ready
            );
            assert_eq!(swipe.suppress == Some(source), suppress);
            assert_eq!(swipe.shift(source), 0.0);
            let returning = !(released && ready) && shift != 0.0;
            assert_eq!(
                swipe.returning(source, now, super::Mode::Spring),
                returning.then_some(shift)
            );
            assert_eq!(swipe.returning(source, now, super::Mode::Reduced), None);
            assert_eq!(
                swipe.returning(
                    source,
                    now + std::time::Duration::from_secs(2),
                    super::Mode::Spring
                ),
                None
            );
        }
        swipe.motion(source, Point::default());
        swipe.motion(source, Point { x: 100.0, y: 0.0 });
        assert!(!swipe.finish(
            Source {
                version: 5,
                ..source
            },
            true,
            &config,
            now
        ));
        swipe.motion(source, Point::default());
        assert!(!swipe.finish(source, true, &config, now));
        assert!(swipe.suppress.is_some());
    }

    #[test]
    fn pointer_and_keyboard_dismiss_only_the_version_they_showed() {
        use super::{Entry, Focus, Press, Ring};
        let mut card = message(7, false);
        let pointer = card.press(Part::Dismiss);
        assert_eq!(pointer, Press::Dismiss(card.key()));
        assert_eq!(card.press(Part::Body), pointer);
        let shapes = [card.shape()];
        let place = Place {
            row: 0,
            column: shapes[0].columns() - 1,
        };
        let focus = Focus {
            ring: Ring::start(1, true).onto(At::on(place, &shapes)),
            ..Focus::default()
        };
        let rows = [Entry::Card(card.clone())];
        for key in [Key::Enter, Key::Space, Key::Backspace] {
            assert_eq!(
                focus.clone().step(key, &rows, &shapes).unwrap().1,
                Some(pointer.clone())
            );
        }

        card.version += 1;
        let replacement = card.press(Part::Dismiss);
        assert_ne!(pointer, replacement);
        let shapes = [card.shape()];
        let rows = [Entry::Card(card)];
        let (focus, stale) = focus.step(Key::Backspace, &rows, &shapes).unwrap();
        assert_eq!(stale, None);
        assert_eq!(
            focus.step(Key::Enter, &rows, &shapes).unwrap().1,
            Some(replacement)
        );
    }

    #[test]
    fn snooze_is_reachable_between_silence_and_dismiss_without_displacing_reply() {
        let mut card = message(7, false);
        card.reply = Some("Reply".into());
        let shapes = [card.shape()];
        let parts = [
            Part::Body,
            Part::Action(0),
            Part::Reply,
            Part::Silence,
            Part::Snooze,
            Part::Dismiss,
        ];
        assert_eq!(shapes[0].columns(), parts.len());
        for (column, part) in parts.into_iter().enumerate() {
            let place = Place { row: 0, column };
            let at = At::on(place, &shapes);
            assert_eq!(
                at,
                At::Card {
                    item: Item::Card(card.key()),
                    row: 0,
                    part
                }
            );
            assert_eq!(At::place(Some(at), &shapes, false), place);
        }
        assert_eq!(card.press(Part::Snooze), super::Press::Snooze(card.key()));
    }

    #[test]
    fn history_matches_displayed_fields_and_groups_only_matches() {
        use super::{Filter, Press, group, rows_of};
        for query in ["mAiL", " RÉSUMÉ ", "voice DUE"] {
            let mut cards = vec![message(3, false), message(2, true), message(1, true)];
            Filter {
                query: query.into(),
                critical: true,
            }
            .apply(&mut cards);
            let closed = rows_of(&cards, &[]);
            assert_eq!(super::count(&closed), 2);
            assert_eq!(
                closed[0].press(Part::Dismiss),
                Press::DismissAll(vec![cards[0].key(), cards[1].key()])
            );
            let open = rows_of(&cards, &[group("Mail")]);
            assert_eq!(
                open[0].press(Part::Dismiss),
                Press::DismissAll(vec![cards[0].key(), cards[1].key()])
            );
            assert_eq!(
                open[1].press(Part::Action(0)),
                Press::Action {
                    card: cards[0].key(),
                    key: "pay".into()
                }
            );
        }
    }

    #[test]
    fn changed_group_keeps_focus_but_requires_a_fresh_dismissal() {
        use super::{Entry, Focus, Press, Ring, group, rows_of};
        for open in [vec![], vec![group("Mail")]] {
            let mut cards = [message(2, false), message(1, false)];
            let old = super::shapes(&cards, &open);
            let place = Place { row: 0, column: 2 };
            let focus = Focus {
                ring: Ring::start(1, true).onto(At::on(place, &old)),
                ..Focus::default()
            };
            cards[1].version += 1;
            let mut updated: Vec<_> = (3..19)
                .map(|id| {
                    let mut other = message(id, false);
                    other.app = format!("Chat {id}");
                    other
                })
                .collect();
            let row = updated.len();
            updated.extend(cards.iter().cloned());
            let rows = rows_of(&updated, &open);
            let shapes: Vec<_> = rows.iter().map(Entry::shape).collect();
            let (focus, press) = focus.step(Key::Enter, &rows, &shapes).unwrap();
            assert_eq!(press, None);
            assert_eq!(
                At::place(focus.ring.at, &shapes, false),
                Place { row, column: 2 }
            );
            let top = super::top(&shapes, row);
            assert!(top > super::room());
            assert!(focus.offset <= top);
            assert!(focus.offset + super::room() >= top + shapes[row].height());
            assert_eq!(
                focus.step(Key::Backspace, &rows, &shapes).unwrap().1,
                Some(Press::DismissAll(vec![cards[0].key(), cards[1].key()]))
            );
        }
    }

    #[test]
    fn left_from_a_child_collapses_only_its_stack_and_keeps_focus_on_it() {
        use super::{Entry, Focus, Press, Ring, group, rows_of};
        let mut cards = vec![
            message(4, false),
            message(3, false),
            message(2, true),
            message(1, true),
        ];
        for card in &mut cards[..2] {
            card.app = "Chat".into();
        }
        let open = vec![group("Chat"), group("Mail")];
        let rows = rows_of(&cards, &open);
        let shapes: Vec<_> = rows.iter().map(Entry::shape).collect();
        let focus = Focus {
            ring: Ring::start(1, true).onto(At::on(Place { row: 5, column: 1 }, &shapes)),
            open,
            ..Focus::default()
        };
        let (focus, press) = focus.step(Key::Left, &rows, &shapes).unwrap();
        assert_eq!(press, None);
        let (focus, press) = focus.step(Key::Left, &rows, &shapes).unwrap();
        assert_eq!(press, Some(Press::Toggle(group("Mail"))));
        let collapsed = super::shapes(&cards, &[group("Chat")]);
        assert_eq!(
            At::place(focus.ring.at, &collapsed, false),
            Place { row: 3, column: 0 }
        );
    }

    #[test]
    fn no_matches_still_allows_keyboard_reset_and_visits_start_fresh() {
        use super::{Filter, Focus, Press, Ring};
        let mut focus = Focus {
            ring: Ring::start(1, true),
            filter: Filter {
                query: "absent".into(),
                critical: false,
            },
            offset: 95.0,
            ..Focus::default()
        };
        let mut cards = vec![message(1, true)];
        focus.filter.apply(&mut cards);
        assert!(cards.is_empty());
        focus.restart(true);
        assert_eq!(focus.offset, 0.0);
        let (focus, _) = focus.step(Key::Right, &[], &[]).unwrap();
        assert!(!focus.of(2, true).filter.active());
        assert_eq!(
            focus.step(Key::Enter, &[], &[]).unwrap().1,
            Some(Press::Reset)
        );
    }

    #[test]
    fn a_live_activity_rings_its_body_and_pills() {
        let live = Shape {
            item: Item::Live(7),
            look: Look::Live,
            actions: 3,
            reply: false,
        };
        let card = Shape {
            item: Item::Card(message(1, false).key()),
            look: Look::Card,
            actions: 1,
            reply: false,
        };
        let cards = [live, card];

        assert_eq!(cards[0].columns(), 4);

        let place = At::place(
            Some(At::Card {
                item: Item::Live(7),
                row: 0,
                part: Part::Action(2),
            }),
            &cards,
            false,
        );

        assert_eq!(place, Place { row: 0, column: 3 });
        assert_eq!(
            At::on(place, &cards),
            At::Card {
                item: Item::Live(7),
                row: 0,
                part: Part::Action(2)
            }
        );
        assert_eq!(
            At::on(Place { row: 0, column: 0 }, &cards),
            At::Card {
                item: Item::Live(7),
                row: 0,
                part: Part::Body
            }
        );

        // the body and the pills are the row, so left and right stay on them
        assert_eq!(place.moved(Key::Right, &cards, false), Some(place));
        assert_eq!(
            place.moved(Key::Left, &cards, false),
            Some(Place { row: 0, column: 2 })
        );
    }

    #[test]
    fn a_live_activity_alone_leaves_clear_all_off_the_footer() {
        let live = Shape {
            item: Item::Live(7),
            look: Look::Live,
            actions: 1,
            reply: false,
        };

        assert_eq!(footer_columns(&[live], false), 1);
    }

    #[test]
    fn relative_timestamp_formats_macos_intervals() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert_eq!(relative_timestamp(now, now), "now");
        assert_eq!(
            relative_timestamp(now - Duration::from_secs(30), now),
            "now"
        );
        assert_eq!(
            relative_timestamp(now - Duration::from_secs(180), now),
            "3m"
        );
        assert_eq!(
            relative_timestamp(now - Duration::from_secs(7200), now),
            "2h"
        );
        assert_eq!(
            relative_timestamp(now - Duration::from_secs(172_800), now),
            "2d"
        );
    }

    #[test]
    fn a_reply_slot_is_never_another_cards() {
        let mut fields = Fields::default();
        let monitor = "m";
        let [one, two, three] = [1, 2, 3].map(|id| message(id, false).key());

        let first = fields.fill(monitor, 1, &[one, two], &[one, two]);

        assert_eq!(first.get(&one), Some(&Field(0)));
        assert_eq!(first.get(&two), Some(&Field(1)));

        TextInput::set_text(Field(0).name(), "draft");

        // reordered, each keeps its own slot and what was typed in it
        let again = fields.fill(monitor, 1, &[two, one], &[two, one]);

        assert_eq!(again.get(&one), Some(&Field(0)));
        assert_eq!(again.get(&two), Some(&Field(1)));
        assert_eq!(TextInput::text(Field(0).name()), "draft");

        let updated = super::CardKey { version: 2, ..one };
        let replaced = fields.fill(monitor, 1, &[updated, two], &[updated, two]);
        assert!(!replaced.contains_key(&one));
        assert_eq!(replaced.get(&updated), Some(&Field(0)));
        assert_eq!(TextInput::text(Field(0).name()), "");
        TextInput::set_text(Field(0).name(), "new draft");

        // gone, its text goes with it, and a new card takes the slot empty
        let left = fields.fill(monitor, 1, &[two, three], &[two, three]);

        assert_eq!(TextInput::text(Field(0).name()), "");
        assert_eq!(left.get(&three), Some(&Field(0)));

        // a new visit starts every slot of the output empty
        TextInput::set_text(Field(0).name(), "draft");

        let visit = fields.fill(monitor, 2, &[three], &[three]);

        assert_eq!(TextInput::text(Field(0).name()), "");
        assert_eq!(visit.get(&three), Some(&Field(0)));
    }

    #[test]
    fn keyboard_allocation_spares_the_focused_draft_and_visible_cards() {
        let mut fields = Fields::default();
        let ids: Vec<_> = (0..=SLOTS as u32)
            .map(|id| message(id, false).key())
            .collect();
        fields.fill("m", 1, &ids, &ids[..SLOTS]);
        fields.fill("m", 1, &ids, &[ids[1]]);
        TextInput::set_text(Field(0).name(), "draft");

        let field = fields.give("m", ids[SLOTS], 1, &[], |name| name == Field(0).name());
        assert_eq!(TextInput::text(Field(0).name()), "draft");
        assert_eq!(field, Some(Field(2)));
    }

    #[test]
    fn reply_slots_are_bounded_and_never_shared() {
        let mut fields = Fields::default();
        let ids: Vec<_> = (0..SLOTS as u32 + 5)
            .map(|id| message(id, false).key())
            .collect();
        let filled = fields.fill("m", 1, &ids, &ids);

        assert!(filled.len() <= SLOTS);

        let mut slots: Vec<usize> = filled.values().map(|field| field.0).collect();

        slots.sort_unstable();
        slots.dedup();

        assert_eq!(slots.len(), filled.len());
    }
}
