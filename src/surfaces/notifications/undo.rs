use std::collections::VecDeque;
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::service::Service;

use super::Notifications;
use super::model::CardKey;

const WINDOW: Duration = Duration::from_secs(5);

struct Batch {
    due: Instant,
    cards: Vec<CardKey>,
}

#[derive(Default)]
pub(super) struct Pending {
    batches: VecDeque<Batch>,
    timer: Option<thread::Thread>,
}

impl Service for Pending {
    const LISTENS: bool = true;

    fn new() -> Self {
        Self::default()
    }

    // Deadlines outlive the center visit. Keep expired cards hidden until dispatch finishes.
    fn listen() {
        Self::write().timer = Some(thread::current());
        loop {
            let next = Self::read().batches.front().map(|batch| batch.due);
            let Some(due) = next else {
                thread::park();
                continue;
            };
            if due > Instant::now() {
                thread::sleep(due.saturating_duration_since(Instant::now()));
                continue;
            }
            let cards = Self::read().expired(Instant::now());
            for card in cards {
                Notifications::dismiss_version(card.id, card.version);
            }
            prune();
        }
    }
}

impl Pending {
    pub(super) fn hides(&self, key: CardKey) -> bool {
        self.batches.iter().any(|batch| batch.cards.contains(&key))
    }

    fn push(&mut self, mut cards: Vec<CardKey>, now: Instant) {
        cards.retain(|key| !self.hides(*key));
        if !cards.is_empty() {
            self.batches.push_back(Batch {
                due: now + WINDOW,
                cards,
            });
            if let Some(timer) = &self.timer {
                timer.unpark();
            }
        }
    }

    fn expired(&self, now: Instant) -> Vec<CardKey> {
        self.batches
            .iter()
            .take_while(|batch| batch.due <= now)
            .flat_map(|batch| batch.cards.iter().copied())
            .collect()
    }

    fn latest(&self, now: Instant) -> Option<Instant> {
        self.batches
            .back()
            .map(|batch| batch.due)
            .filter(|due| *due > now)
    }

    fn restore(&mut self, due: Instant, now: Instant) {
        if self.latest(now) == Some(due) {
            self.batches.pop_back();
        }
    }

    fn retain(&mut self, mut current: impl FnMut(CardKey) -> bool) {
        self.batches.retain_mut(|batch| {
            batch.cards.retain(|key| current(*key));
            !batch.cards.is_empty()
        });
    }
}

pub(super) fn dismiss(mut cards: Vec<CardKey>) {
    cards.retain(|key| key.current());
    Pending::write().push(cards, Instant::now());
}

pub(super) fn latest() -> Option<Instant> {
    Pending::read().latest(Instant::now())
}

pub(super) fn restore(due: Instant) {
    Pending::write().restore(due, Instant::now());
}

pub(super) fn prune() {
    if !Pending::read().batches.is_empty() {
        let mut pending = Pending::write();
        pending.retain(CardKey::current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_is_version_bound_and_never_restarts_an_earlier_deadline() {
        let mut pending = Pending::default();
        let now = Instant::now();
        let first = CardKey { id: 1, version: 1 };
        let second = CardKey { id: 2, version: 1 };
        let later = now + Duration::from_secs(1);
        pending.push(vec![first], now);
        pending.push(vec![first, second], later);
        pending.restore(now + WINDOW, later);
        assert!(pending.hides(first) && pending.hides(second));
        pending.restore(later + WINDOW, later);
        pending.restore(later + WINDOW, later);
        assert!(!pending.hides(second));
        assert!(pending.expired(later).is_empty());
        pending.restore(now + WINDOW, now + WINDOW);
        assert_eq!(pending.expired(now + WINDOW), [first]);
        assert_eq!(pending.latest(now + WINDOW), None);
    }

    #[test]
    fn replacement_sender_close_and_clear_remove_only_pending_versions() {
        let mut pending = Pending::default();
        let now = Instant::now();
        let group = [1, 2, 3].map(|id| CardKey { id, version: 1 });
        let replacement = CardKey { id: 1, version: 2 };
        pending.push(group.to_vec(), now);
        assert!(!pending.hides(replacement));
        pending.retain(|key| [replacement, group[2]].contains(&key));
        assert_eq!(pending.expired(now + WINDOW), [group[2]]);
        pending.retain(|_| false);
        assert!(pending.expired(now + WINDOW).is_empty());
        assert_eq!(pending.latest(now), None);
    }
}
