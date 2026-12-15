use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use kanade_runtime::service::Service;
use kanade_runtime::{MutexExt, TextInput};

use crate::island::service::IslandService;
use crate::sources::notifications::Notifications;

use super::focus::{Shape, top};
use super::model::{CardKey, Entry};
use super::room;

/*
 * the reply fields there may be at once, across outputs: the runtime names a field by a static
 * string, so the pool is fixed rather than one name per notification, which never ends. What the
 * drawn part of a list can show is a handful, so this is more than one output asks
 */
pub(super) const SLOTS: usize = 16;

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

// one of the fixed reply fields, by its place in the pool
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Field(pub(super) usize);

impl Field {
    pub(super) fn name(self) -> &'static str {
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
pub(super) struct Fields {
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
pub(super) fn reply_fields(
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
pub(super) fn reply_field(monitor: &str, key: CardKey) -> Option<Field> {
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
    pub(super) fn fill(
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
    pub(super) fn give(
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
pub(super) fn typing(monitor: &str) {
    IslandService::write().attend(monitor, Instant::now());
}

/*
 * the reply typed on a card goes to its sender, and the field is done; the card goes with the
 * notification when it closes. A callback kept from a field since given to another card, or since
 * an earlier visit, sends nothing
 */
pub(super) fn send(monitor: &str, visit: u64, card: CardKey, field: Field, text: &str) {
    let owns = FIELDS.locked().owners[field.0]
        .as_ref()
        .is_some_and(|owner| owner.monitor == monitor && owner.key == card && owner.visit == visit);

    if !owns || !Notifications::reply_version(card.id, card.version, text) {
        return;
    }

    TextInput::set_text(field.name(), "");
    TextInput::blur_if_focused(field.name());
}
