//! The notification daemon: Kanade owns `org.freedesktop.Notifications` and
//! keeps the list, the history, that `notifications` follows.

mod focus;
mod history;
mod image_hint;
mod notification;
mod persistence;
mod server;

pub(super) use notification::Retention;
pub use notification::{Action, Notification, Urgency};

use std::collections::HashMap;
use std::time::Instant;

use kanade_runtime::service::Service;

pub struct Notifications {
    list: Vec<Notification>,

    // Keep the original bus identity, actions and image under the same history bounds.
    snoozed: HashMap<u32, Instant>,
    snooze_file: Option<std::path::PathBuf>,
    history_file: Option<std::path::PathBuf>,
    saving: bool,

    // the spec keeps 0 for "no notification", so ids start at 1
    next_id: u32,

    // the version the next notification or replacement gets
    next_version: u64,

    running: bool,
}

enum CardAction<'a> {
    Click,
    Invoke(&'a str),
    Reply(&'a str),
    Dismiss,
}

// the history's bounds: this many of one app, and this many in all
const PER_APP: usize = 20;
const TOTAL: usize = 100;

/*
 * the ids to close for the bounds, the oldest received first, never `new`, which was just added: of
 * `app` past `PER_APP`, then of all past `TOTAL`
 */
fn oldest(list: &[Notification], app: &str, new: u32) -> Vec<u32> {
    let mut oldest: Vec<&Notification> = list
        .iter()
        .filter(|notification| notification.id != new)
        .collect();
    oldest.sort_by_key(|notification| notification.received);

    let of_app = oldest
        .iter()
        // Local reminders can come from many apps. Only the global bound applies to them.
        .filter(|notification| {
            (!persistence::local(notification.id)
                || matches!(notification.retention, Retention::Restored { .. }))
                && notification.app_name == app
        });
    let over_app = (of_app.clone().count() + 1).saturating_sub(PER_APP);
    let mut closing: Vec<u32> = of_app.take(over_app).map(|n| n.id).collect();

    let over_all = (list.len() - closing.len()).saturating_sub(TOTAL);

    let rest: Vec<u32> = oldest
        .iter()
        .filter(|notification| !closing.contains(&notification.id))
        .take(over_all)
        .map(|notification| notification.id)
        .collect();
    closing.extend(rest);

    closing
}

// the numbers the spec gives each way a notification can close
#[derive(Clone, Copy)]
pub enum Reason {
    // its rule keeps it out of the history, and its Banner is gone or never showed
    Expired = 1,

    Dismissed = 2,

    // the sender asked with CloseNotification
    Closed = 3,
}

// Kanade is the notification server here: programs send their notifications to it
impl Service for Notifications {
    fn new() -> Self {
        Self {
            list: Vec::new(),
            snoozed: HashMap::new(),
            snooze_file: None,
            history_file: None,
            saving: false,
            next_id: 1,
            next_version: 1,
            running: false,
        }
    }

    const LISTENS: bool = true;

    fn listen() {
        server::run();
    }
}

impl Notifications {
    // oldest first
    pub fn list(&self) -> &[Notification] {
        &self.list
    }

    pub(crate) fn active(&self) -> impl Iterator<Item = &Notification> {
        self.list
            .iter()
            .filter(|n| !self.snoozed.contains_key(&n.id))
    }

    pub fn snooze(id: u32, version: u64, until: Instant) {
        if Self::write().defer(id, version, until) {
            super::wake();
        }
    }

    fn defer(&mut self, id: u32, version: u64, until: Instant) -> bool {
        self.defer_all(&[(id, version)], until)
    }

    pub(crate) fn snooze_group(keys: &[(u32, u64)], until: Instant) {
        if Self::write().defer_all(keys, until) {
            super::wake();
        }
    }

    fn defer_all(&mut self, keys: &[(u32, u64)], until: Instant) -> bool {
        if keys.is_empty()
            || !keys.iter().all(|&(id, version)| {
                self.active()
                    .any(|n| n.id == id && n.version == version && n.effects.history)
            })
        {
            return false;
        }
        self.snoozed.extend(keys.iter().map(|&(id, _)| (id, until)));
        self.save_history();
        self.save_snoozes();
        true
    }

    pub(super) fn next_return(&self) -> Option<Instant> {
        self.snoozed.values().copied().min()
    }

    pub(super) fn resume_due(
        &mut self,
        now: Instant,
        rules: &[super::rules::Rule],
        quiet: impl Fn(&Notification) -> bool,
    ) {
        let before = self.snoozed.len();
        for note in &mut self.list {
            if self.snoozed.get(&note.id).is_some_and(|due| *due <= now) {
                self.snoozed.remove(&note.id);
                if persistence::local(note.id) {
                    if let Retention::Restored { resumed } = &mut note.retention {
                        *resumed = true;
                    } else {
                        note.urgency = Urgency::Normal;
                    }
                    server::apply_rules(note, rules);
                } else if quiet(note) {
                    note.effects = super::policy::quiet_app(note.effects.clone(), false, true);
                }
            }
        }
        if before != self.snoozed.len() {
            self.save_history();
            self.save_snoozes();
        }
    }

    // false when another daemon like mako or dunst already owns the name
    pub fn running(&self) -> bool {
        self.running
    }

    pub(crate) fn dismiss_version(id: u32, version: u64) {
        Self::dispatch(id, version, CardAction::Dismiss);
    }

    pub(crate) fn click_version(id: u32, version: u64) -> bool {
        Self::dispatch(id, version, CardAction::Click)
    }

    /// Focus the sending app's already-open window for a banner without a default action,
    /// leaving the notification in history.
    pub(crate) fn focus_app_version(id: u32, version: u64) {
        let target = Self::read()
            .active()
            .find(|n| n.id == id && n.version == version)
            .map(focus::FocusTarget::from_notification);
        if let Some(target) = target {
            focus::focus_now(target);
        }
    }

    pub(crate) fn invoke_version(id: u32, version: u64, key: &str) -> bool {
        Self::dispatch(id, version, CardAction::Invoke(key))
    }

    pub(crate) fn reply_version(id: u32, version: u64, text: &str) -> bool {
        Self::dispatch(id, version, CardAction::Reply(text))
    }

    fn dispatch(id: u32, version: u64, action: CardAction<'_>) -> bool {
        let applied = Self::write().apply_version(id, version, action);
        if applied {
            super::wake();
        }
        applied
    }

    fn apply_version(&mut self, id: u32, version: u64, action: CardAction<'_>) -> bool {
        let Some(note) = self.active().find(|n| n.id == id && n.version == version) else {
            return false;
        };
        match action {
            CardAction::Invoke(key) if !note.actions().iter().any(|action| action.key() == key) => {
                return false;
            }
            CardAction::Click => self.run_click(id),
            CardAction::Invoke(key) => self.run_action(id, key),
            CardAction::Reply(text) => return self.send_reply(id, text),
            CardAction::Dismiss => self.close(id, Reason::Dismissed),
        }
        true
    }

    pub fn clear() {
        Self::write().clear_all();
        super::wake();
    }

    fn clear_all(&mut self) {
        if !self.snoozed.is_empty() {
            self.snoozed.clear();
            self.save_snoozes();
        }
        for id in self.list.iter().map(Notification::id).collect::<Vec<_>>() {
            self.remove(id, Reason::Dismissed);
        }
        self.save_history();
    }

    /*
     * closes `version` of `id` when its rule keeps it out of the history; a newer version, or one
     * gone, stays as it is. Read first, as a write wakes every reader, then checked again under the
     * write that closes it, so a replacement in between is never closed
     */
    pub fn expire(id: u32, version: u64) {
        if !Self::read().expires(id, version) {
            return;
        }

        let closed = {
            let mut notifications = Self::write();
            if notifications.expires(id, version) {
                notifications.close(id, Reason::Expired);
                true
            } else {
                false
            }
        };

        if closed {
            super::wake();
        }
    }

    fn expires(&self, id: u32, version: u64) -> bool {
        self.list.iter().any(|notification| {
            notification.id == id
                && notification.version == version
                && !notification.effects.history
        })
    }

    // the notification itself was clicked: its default action, or focus + dismiss when it has none
    fn run_click(&mut self, id: u32) {
        if self.list.iter().any(|n| n.id == id && n.has_default) {
            self.run_action(id, server::DEFAULT_ACTION);
        } else {
            let target = self
                .list
                .iter()
                .find(|n| n.id == id)
                .map(focus::FocusTarget::from_notification);
            self.close(id, Reason::Dismissed);
            if let Some(target) = target {
                focus::focus_now(target);
            }
        }
    }

    /*
     * a reply typed on a notification that asked for one: told to its sender alone,
     * then closed unless it is resident. The text is cut to `REPLY_LIMIT` characters, kept
     * nowhere and never logged. False when there is nothing to reply to, text empty or no field
     */
    fn send_reply(&mut self, id: u32, text: &str) -> bool {
        let text: String = text.trim().chars().take(server::REPLY_LIMIT).collect();

        if text.is_empty() {
            return false;
        }

        // the bus name that created the notification, which a replacement by another one never
        // takes over: a reply goes to it alone
        let Some((sender, resident)) = self
            .list
            .iter()
            .find(|notification| notification.id == id)
            .filter(|notification| notification.reply.is_some() && !notification.sender.is_empty())
            .map(|notification| (notification.sender.clone(), notification.resident))
        else {
            return false;
        };

        server::announce_reply(&sender, id, &text);

        if !resident {
            self.close(id, Reason::Dismissed);
        }

        true
    }

    // the spec closes a notification once an action ran, unless it asked to stay.
    // Request a Wayland `xdg-activation-v1` token before emitting `ActionInvoked`, then emit
    // `NotificationClosed` right after so clients never drop the notification before handling it.
    fn run_action(&mut self, id: u32, key: &str) {
        let Some(notification) = self.list.iter().find(|notification| notification.id == id) else {
            return;
        };

        let resident = notification.resident;
        let is_default = key == server::DEFAULT_ACTION;
        let target = is_default.then(|| focus::FocusTarget::from_notification(notification));
        let key = key.to_owned();
        let should_announce_closed = if !resident {
            self.close_deferred(id)
        } else {
            false
        };

        kanade_runtime::request_activation_token(move |token| {
            if let Some(token) = token.filter(|t| !t.is_empty()) {
                server::announce_activation_token(id, &token);
            }
            server::announce_action(id, &key);
            if should_announce_closed {
                server::announce_closed(id, Reason::Dismissed);
            }
            if let Some(target) = target {
                focus::focus_after_action(target);
            }
        });
    }

    /*
     * a sender may replace its own earlier notification, which keeps its id and place. Anyone on
     * the bus can name an id, so a replacement by another sender never becomes the one a reply is
     * sent to: the creator's bus name stays, and with it the field, unless the replacement itself
     * asks for one
     */
    fn add(&mut self, mut notification: Notification, replaces_id: u32) -> u32 {
        notification.version = self.next_version;
        self.next_version += 1;

        if !persistence::local(replaces_id)
            && let Some(old) = self.list.iter_mut().find(|old| old.id == replaces_id)
        {
            notification.id = replaces_id;

            // Progress updates from the same sender wait with the card. A replacement
            // excluded from history must follow the normal banner expiry path immediately.
            let cancel = !notification.effects.history
                || notification.sender != old.sender
                || notification.app_name != old.app_name;

            if notification.sender != old.sender {
                notification.sender = old.sender.clone();
                notification.reply = None;
            }

            image_hint::remove(&old.image);

            let app = notification.app_name.clone();

            *old = notification;
            if cancel && self.snoozed.remove(&replaces_id).is_some() {
                self.save_snoozes();
            }

            // a replacement may name another app, so the bounds are of the app it names now
            self.trim(&app, replaces_id);

            return replaces_id;
        }

        let id = loop {
            let id = self.next_id;
            self.next_id += 1;
            if persistence::local(self.next_id) {
                self.next_id = 1;
            }
            if !self.list.iter().any(|note| note.id == id) {
                break id;
            }
        };

        notification.id = id;

        let app = notification.app_name.clone();

        self.list.push(notification);

        self.trim(&app, id);

        id
    }

    // a notification past the bounds closes as expired, the oldest of its app first
    fn trim(&mut self, app: &str, id: u32) {
        for old in oldest(&self.list, app, id) {
            self.remove(old, Reason::Expired);
        }
        self.save_history();
    }

    fn close(&mut self, id: u32, reason: Reason) {
        let before = self.list.len();
        self.remove(id, reason);
        if before != self.list.len() {
            self.save_history();
        }
    }

    // Removes the card from local state immediately while letting the caller emit
    // `NotificationClosed` after `ActivationToken` + `ActionInvoked`.
    fn close_deferred(&mut self, id: u32) -> bool {
        let Some(index) = self
            .list
            .iter()
            .position(|notification| notification.id == id)
        else {
            return false;
        };

        if self.snoozed.remove(&id).is_some() {
            self.save_snoozes();
        }
        let closed = self.list.remove(index);
        image_hint::remove(&closed.image);
        self.save_history();

        !persistence::local(id)
    }

    fn remove(&mut self, id: u32, reason: Reason) {
        if persistence::local(id) && matches!(reason, Reason::Closed) {
            return;
        }
        let Some(index) = self
            .list
            .iter()
            .position(|notification| notification.id == id)
        else {
            return;
        };

        if self.snoozed.remove(&id).is_some() {
            self.save_snoozes();
        }
        let closed = self.list.remove(index);

        image_hint::remove(&closed.image);

        if !persistence::local(id) {
            server::announce_closed(id, reason);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::sources::notifications::rules::Effects;

    fn notification(history: bool) -> Notification {
        Notification {
            app_name: String::new(),
            summary: String::new(),
            effects: Effects {
                history,
                ..Effects::default()
            },
            ..persistence::reminder(SystemTime::UNIX_EPOCH)
        }
    }

    fn version(notifications: &Notifications, id: u32) -> u64 {
        notifications
            .list
            .iter()
            .find(|notification| notification.id == id)
            .unwrap()
            .version
    }

    #[test]
    fn stale_card_actions_leave_the_replacement_active() {
        let mut notes = Notifications::new();
        let message = || Notification {
            sender: ":1.5".into(),
            reply: Some("Reply".into()),
            ..notification(true)
        };
        let id = notes.add(message(), 0);
        let old = version(&notes, id);
        notes.add(message(), id);
        let current = version(&notes, id);
        for action in [
            CardAction::Click,
            CardAction::Invoke("open"),
            CardAction::Reply("old draft"),
            CardAction::Dismiss,
        ] {
            assert!(!notes.apply_version(id, old, action));
        }
        assert_eq!(notes.active().next().unwrap().version(), current);
        assert!(notes.apply_version(id, current, CardAction::Click));
        assert!(notes.list().is_empty());
    }

    #[test]
    fn a_missing_action_does_not_close_the_card() {
        let mut notes = Notifications::new();
        let mut card = notification(true);
        card.actions.push(Action {
            key: "open".into(),
            label: "Open".into(),
        });
        let id = notes.add(card, 0);
        let current = version(&notes, id);
        assert!(!notes.apply_version(id, current, CardAction::Invoke("missing")));
        assert_eq!(version(&notes, id), current);
        assert!(notes.apply_version(id, current, CardAction::Invoke("open")));
        assert!(notes.list().is_empty());
    }

    #[test]
    fn group_snooze_checks_every_version_before_hiding_any_card() {
        let mut notes = Notifications::new();
        let due = Instant::now();
        let a = notes.add(notification(true), 0);
        let b = notes.add(
            Notification {
                urgency: Urgency::Critical,
                has_default: true,
                ..notification(true)
            },
            0,
        );
        let mut keys = [(a, version(&notes, a)), (b, version(&notes, b))];
        notes.add(notification(true), a);
        assert!(!notes.defer_all(&keys, due));
        assert_eq!(notes.active().count(), 2);
        keys[0].1 = version(&notes, a);
        assert!(notes.defer_all(&keys, due));
        assert_eq!(notes.active().count(), 0);
        notes.resume_due(due, &[], |_| false);
        assert_eq!(notes.active().count(), 2);
        let critical = notes.active().find(|n| n.id == b).unwrap();
        assert_eq!(critical.urgency, Urgency::Critical);
        assert!(critical.has_default_action());
    }

    #[test]
    fn snooze_returns_the_latest_version_once_and_preserves_the_reply_target() {
        let mut notes = Notifications::new();
        let now = Instant::now();
        let due = now + Duration::from_secs(60);
        let message = |body: &str| Notification {
            body: body.into(),
            sender: ":1.5".into(),
            reply: Some("Reply".into()),
            has_default: true,
            ..notification(true)
        };
        let id = notes.add(message("first"), 0);
        let original = version(&notes, id);
        assert!(notes.defer(id, original, due));
        notes.add(message("update"), id);
        assert_eq!(notes.next_return(), Some(due));
        notes.resume_due(now, &[], |_| panic!("early return"));
        assert_eq!(notes.active().count(), 0);
        assert_eq!(notes.list().len(), 1);
        notes.resume_due(due, &[], |_| false);
        assert_eq!(notes.next_return(), None);
        notes.resume_due(due, &[], |_| panic!("duplicate return"));
        assert!(!notes.defer(id, original, due));
        let returned = notes.active().next().unwrap();
        assert_eq!(returned.id(), id);
        assert_eq!(returned.body(), "update");
        assert!(returned.has_default_action());
        assert_eq!(returned.sender, ":1.5");
        assert!(notes.send_reply(id, "hi"));
    }

    #[test]
    fn snooze_respects_closure_silence_and_history_rules() {
        let mut notes = Notifications::new();
        let due = Instant::now();
        let later = due + Duration::from_secs(60);
        let first = notes.add(notification(true), 0);
        let second = notes.add(notification(true), 0);
        let third = notes.add(notification(true), 0);
        for (id, deadline) in [(first, later), (second, due), (third, later)] {
            assert!(notes.defer(id, version(&notes, id), deadline));
        }
        assert_eq!(notes.next_return(), Some(due));
        notes.close(first, Reason::Closed);
        notes.resume_due(due, &[], |_| true);
        assert_eq!(notes.next_return(), Some(later));
        let quiet = notes.active().next().unwrap();
        assert_eq!(quiet.id(), second);
        assert!(!quiet.effects().banner);
        assert_eq!(quiet.effects().sound, crate::sources::sound::Choice::Off);
        notes.add(notification(false), third);
        assert_eq!(notes.next_return(), None);
        assert!(!notes.defer(third, version(&notes, third), later));
        notes.resume_due(later, &[], |_| panic!("stale deadline"));
        assert_eq!(
            notes.active().map(Notification::id).collect::<Vec<_>>(),
            [second, third]
        );
    }

    // the history is bounded, so a burst from one app or many never grows it without end
    #[test]
    fn the_history_keeps_20_of_an_app_and_100_in_all() {
        let from = |id: u32, app: &str| Notification {
            id,
            app_name: app.to_owned(),
            received: SystemTime::UNIX_EPOCH + Duration::from_secs(u64::from(id)),
            ..notification(true)
        };

        let one_app: Vec<_> = (1..=21).map(|id| from(id, "a")).collect();
        assert_eq!(oldest(&one_app, "a", 21), vec![1]);
        assert!(oldest(&one_app[..20], "a", 20).is_empty());

        let many: Vec<_> = (1..=101).map(|id| from(id, &id.to_string())).collect();
        assert_eq!(oldest(&many, "101", 101), vec![1]);
        assert!(oldest(&many[..100], "100", 100).is_empty());
    }

    // a reply reaches only a notification that asked for one and whose sender is known, is never
    // empty, and closes it unless it is resident
    #[test]
    fn a_reply_needs_a_field_a_sender_and_text() {
        let mut notifications = Notifications::new();
        let replying = |resident| Notification {
            reply: Some(String::new()),
            sender: String::from(":1.5"),
            resident,
            ..notification(true)
        };

        let plain = notifications.add(notification(true), 0);
        let anonymous = notifications.add(
            Notification {
                sender: String::new(),
                ..replying(false)
            },
            0,
        );
        let asking = notifications.add(replying(false), 0);
        let staying = notifications.add(replying(true), 0);

        assert!(!notifications.send_reply(plain, "hi"));
        assert!(!notifications.send_reply(anonymous, "hi"));
        assert!(!notifications.send_reply(asking, " \n "));
        assert!(!notifications.send_reply(99, "hi"));

        assert!(notifications.send_reply(asking, "hi"));
        assert!(notifications.send_reply(staying, "hi"));

        let ids: Vec<u32> = notifications.list.iter().map(|n| n.id).collect();
        assert_eq!(ids, [plain, anonymous, staying]);
    }

    /*
     * a reply goes to the one bus name that created the notification. Ids are small and guessable,
     * so any client may replace one by naming its id; the text the user typed is never sent to it
     */
    #[test]
    fn a_reply_is_never_sent_to_a_sender_that_replaced_the_notification() {
        let mut notifications = Notifications::new();
        let asking = |sender: &str| Notification {
            app_name: String::from("Chat"),
            reply: Some(String::new()),
            sender: String::from(sender),
            ..notification(true)
        };

        let id = notifications.add(asking(":1.5"), 0);
        notifications.add(asking(":1.9"), id);

        // the creator's bus name stands, so that is who hears it
        assert_eq!(
            notifications
                .list
                .iter()
                .find(|notification| notification.id == id)
                .map(|notification| notification.sender.as_str()),
            Some(":1.5")
        );

        // and a replacement that takes no reply takes the field with it, so there is nothing to
        // send the draft to at all
        notifications.add(notification(true), id);
        assert!(!notifications.send_reply(id, "hi"));
    }

    // a replacement may name another app, and the bound is of the app it names now
    #[test]
    fn a_replacement_by_another_app_keeps_the_per_app_bound() {
        let mut notifications = Notifications::new();

        let mut ids = Vec::new();

        for app in ["a", "b"] {
            for _ in 0..PER_APP {
                ids.push(notifications.add(
                    Notification {
                        app_name: String::from(app),
                        ..notification(true)
                    },
                    0,
                ));
            }
        }

        assert_eq!(notifications.list.len(), 2 * PER_APP);

        // each of `a`'s is replaced by one naming `b`: `b` never grows past its bound
        for id in &ids[..PER_APP] {
            notifications.add(
                Notification {
                    app_name: String::from("b"),
                    ..notification(true)
                },
                *id,
            );

            let of_b = notifications
                .list
                .iter()
                .filter(|notification| notification.app_name == "b")
                .count();

            assert!(of_b <= PER_APP, "{of_b} of b");
        }

        assert!(notifications.list.len() <= 2 * PER_APP);
    }

    // an expiry of a version a replacement took over closes nothing, whatever the new one's rule
    #[test]
    fn a_stale_expiry_never_closes_a_replacement() {
        let mut notifications = Notifications::new();

        let id = notifications.add(notification(false), 0);
        let old = version(&notifications, id);
        assert!(notifications.expires(id, old));

        // replaced by one kept in the history
        notifications.add(notification(true), id);
        let kept = version(&notifications, id);
        assert!(!notifications.expires(id, old));
        assert!(!notifications.expires(id, kept));

        // and by one kept out of it: only its own expiry closes it
        notifications.add(notification(false), id);
        let unkept = version(&notifications, id);
        assert!(!notifications.expires(id, old));
        assert!(notifications.expires(id, unkept));
    }
}
