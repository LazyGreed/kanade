use std::cmp::Reverse;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::{Instant, SystemTime};

use kanade_runtime::service::Service;

use crate::island::activity::Toast;
use crate::sources::notifications::{self, Notification, Notifications, Urgency};

use super::MOST_ACTIONS;
use super::focus::{Focus, Item, Look, Part, Shape};

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Filter {
    pub(super) query: String,
    pub(super) critical: bool,
}

impl Filter {
    pub(super) fn active(&self) -> bool {
        self.critical || !self.query.is_empty()
    }

    pub(super) fn apply(&self, cards: &mut Vec<Card>) {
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

// the shapes the list has with `open`'s stacks showing
pub(super) fn shapes(cards: &[Card], open: &[u64], timeline: bool) -> Vec<Shape> {
    history_rows(cards, open, timeline)
        .iter()
        .map(Entry::shape)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct CardKey {
    pub(super) id: u32,
    pub(super) version: u64,
}

impl CardKey {
    pub(super) fn current(self) -> bool {
        Notifications::read()
            .active()
            .any(|note| note.id() == self.id && note.version() == self.version)
    }
}

// what the ring presses
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Press {
    Open(CardKey),
    Action {
        card: CardKey,
        key: String,
    },
    Dismiss(CardKey),
    Snooze(CardKey),
    SnoozeGroup(Vec<CardKey>),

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
    Undo(Instant),
    Critical,
    History,
    Timeline,
    Reset,
    Dnd,
    Clear,
}

// what a card shows, read from the daemon's list
#[derive(Clone)]
pub(super) struct Card {
    pub(super) id: u32,
    pub(super) version: u64,

    // groups the notifications into stacks, as the sender named itself
    pub(super) app: String,
    pub(super) toast: Toast,
    pub(super) critical: bool,
    pub(super) default: bool,
    pub(super) desktop: String,

    pub(super) progress: Option<u8>,

    // key and label, at most `MOST_ACTIONS`
    pub(super) actions: Vec<(String, String)>,

    // the placeholder of the reply field, when the sender takes a typed reply
    pub(super) reply: Option<String>,

    pub(super) received: SystemTime,
    pub(super) heading: Option<chrono::NaiveDate>,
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
            progress: notification.value(),
            actions: notification
                .actions()
                .iter()
                .take(MOST_ACTIONS)
                .map(|action| (action.key().to_owned(), action.label().to_owned()))
                .collect(),
            reply: notification.reply().map(str::to_owned),
            received: notification.received(),
            heading: None,
        }
    }

    pub(super) fn key(&self) -> CardKey {
        CardKey {
            id: self.id,
            version: self.version,
        }
    }

    pub(super) fn shape(&self) -> Shape {
        Shape {
            item: Item::Card(self.key()),
            look: Look::Card,
            heading: self.heading.is_some(),
            progress: self.progress.is_some(),
            actions: self.actions.len(),
            reply: self.reply.is_some(),
        }
    }

    pub(super) fn press(&self, part: Part) -> Press {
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
pub(super) struct Group {
    pub(super) key: u64,
    pub(super) ids: Vec<CardKey>,
    pub(super) front: Card,

    // a Critical one among them shows on the stack
    pub(super) critical: bool,
}

// what the list shows: a live Activity's actions, a notification, or an app's stack closed or open
pub(super) enum Entry {
    Live(super::super::live::Live),
    Card(Card),
    Stack(Group),
    Head(Group),
}

impl Entry {
    pub(super) fn shape(&self) -> Shape {
        match self {
            Entry::Live(live) => Shape {
                item: Item::Live(live.key),
                look: Look::Live,
                heading: false,
                progress: false,
                actions: live.shown.actions.len(),
                reply: false,
            },
            Entry::Card(card) => card.shape(),
            Entry::Stack(group) => group.shape(Look::Stack),
            Entry::Head(group) => group.shape(Look::Head),
        }
    }

    pub(super) fn press(&self, part: Part) -> Press {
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
                Part::Snooze => Press::SnoozeGroup(group.ids.clone()),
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
            heading: false,
            progress: false,
            actions: 0,
            reply: false,
        }
    }
}

// the same for the same app within a run, which is as long as a stack open is kept
pub(super) fn group(app: &str) -> u64 {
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
pub(super) fn rows(focus: &Focus) -> Vec<Entry> {
    let mut rows: Vec<Entry> = if !focus.filter.active() && crate::modules::on("live") {
        super::super::live::rows(Instant::now())
            .into_iter()
            .map(Entry::Live)
            .collect()
    } else {
        Vec::new()
    };

    let mut history = cards();
    focus.filter.apply(&mut history);
    rows.extend(history_rows(&history, &focus.open, focus.timeline));
    rows
}

// A date belongs to its first visible card, so it never takes a keyboard stop.
pub(super) fn history_rows(cards: &[Card], open: &[u64], timeline: bool) -> Vec<Entry> {
    if !timeline {
        return rows_of(cards, open);
    }
    let mut previous = None;
    cards
        .iter()
        .cloned()
        .map(|mut card| {
            let date = card
                .received
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()
                .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
                .and_then(crate::clock::local_time)
                .map(|time| time.date());
            if date != previous {
                card.heading = date;
                previous = date;
            }
            Entry::Card(card)
        })
        .collect()
}

// the rows `cards` make, the stacks in `open` showing their own cards under their head
pub(super) fn rows_of(cards: &[Card], open: &[u64]) -> Vec<Entry> {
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

        let mut front = cards[0].clone();
        let repeats = cards
            .iter()
            .filter(|c| {
                c.toast == front.toast
                    && c.critical == front.critical
                    && c.progress == front.progress
            })
            .count();
        let critical = cards.iter().filter(|c| c.critical).count();
        let mut summary = vec![format!("Expand {}", cards.len())];
        if repeats > 1 {
            summary.push(format!("{} matching latest", repeats));
        }
        if critical > 0 {
            summary.push(format!("{critical} critical"));
        }
        front.toast.body = summary.join(" · ");
        let stack = Group {
            key,
            ids: cards.iter().map(Card::key).collect(),
            critical: critical > 0,
            front,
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
pub(super) fn cards() -> Vec<Card> {
    #[cfg(test)]
    if let Some(history) = super::tests::HISTORY.get() {
        return history.clone();
    }

    let pending = super::undo::Pending::read();
    let notifications = Notifications::read();

    let mut cards: Vec<Card> = notifications
        .active()
        .filter(|notification| notification.effects().history)
        .map(Card::of)
        .filter(|card| !pending.hides(card.key()))
        .collect();
    cards.sort_by_key(|card| Reverse(card.received));

    cards
}

// how many notifications the rows hold: a stack holds all of an app's, its head none
pub(super) fn count(rows: &[Entry]) -> usize {
    rows.iter()
        .map(|row| match row {
            Entry::Live(_) => 0,
            Entry::Card(_) => 1,
            Entry::Stack(group) => group.ids.len(),
            Entry::Head(_) => 0,
        })
        .sum()
}
