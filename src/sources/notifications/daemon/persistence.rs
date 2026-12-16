//! Only absolute deadlines cross a restart. Live cards keep their monotonic timers.

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::super::rules::Effects;
use super::{Notification, Notifications, TOTAL, Urgency};
use crate::atomic::{self, Mode};
use crate::config;
use crate::sources::sound::Hints;

// Reserve the last TOTAL ids for local cards, outside the bus allocator.
pub(super) fn local(id: u32) -> bool {
    id > u32::MAX - TOTAL as u32
}

pub(super) fn path() -> Option<PathBuf> {
    config::base(
        "XDG_STATE_HOME",
        ".local/state",
        std::env::var("HOME").ok().as_deref(),
    )
    .map(|dir| dir.join("kanade/notification-snoozes"))
}

pub(super) fn reminder(received: SystemTime) -> Notification {
    Notification {
        retention: super::Retention::Memory,
        id: 0,
        app_name: "Kanade".into(),
        desktop_entry: String::new(),
        category: String::new(),
        summary: "Snoozed notification".into(),
        body: String::new(),
        icon: String::new(),
        image: String::new(),
        urgency: Urgency::Normal,
        actions: Vec::new(),
        has_default: false,
        reply: None,
        sender: String::new(),
        resident: false,
        sound: Hints::default(),
        value: None,
        timeout: None,
        received,
        version: 0,
        effects: Effects::default(),
    }
}

pub(super) fn private_text(path: &Path, limit: u64) -> Option<String> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.mode() & 0o077 != 0
        || meta.uid() != rustix::process::geteuid().as_raw()
    {
        return None;
    }
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text).ok()?;
    (text.len() <= limit as usize).then_some(text)
}

fn deadlines(path: &Path, wall: Duration) -> Option<Vec<Duration>> {
    let text = private_text(path, TOTAL as u64 * 21)?;
    if !text.ends_with('\n') || text.lines().count() > TOTAL {
        return None;
    }
    text.lines()
        .map(|line| {
            let due = Duration::from_millis(line.parse().ok()?);
            let remaining = due.saturating_sub(wall);
            (!due.is_zero() && remaining <= Duration::from_secs(86400)).then_some(remaining)
        })
        .collect()
}

impl Notifications {
    pub(super) fn restore_snoozes(&mut self, path: Option<PathBuf>) {
        self.snooze_file = path;
        let now = Instant::now();
        let received = SystemTime::now();
        let wall = received.duration_since(UNIX_EPOCH).unwrap_or_default();
        let Some(delays) = self.snooze_file.as_deref().and_then(|p| deadlines(p, wall)) else {
            return;
        };
        for (index, delay) in delays.into_iter().enumerate() {
            let id = u32::MAX - index as u32;
            self.list.push(Notification {
                id,
                version: (wall.as_nanos() as u64).wrapping_add(index as u64),
                ..reminder(received)
            });
            self.snoozed.insert(id, now + delay);
        }
    }

    pub(super) fn save_snoozes(&self) {
        let Some(path) = &self.snooze_file else {
            return;
        };
        let now = Instant::now();
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let mut text = String::new();
        for note in &self.list {
            if let Some(due) = self.snoozed.get(&note.id) {
                let deadline = wall + due.saturating_duration_since(now);
                text.push_str(&format!("{}\n", deadline.as_millis()));
            }
        }
        if let Err(error) = atomic::write(path, text.as_bytes(), Mode::Private) {
            eprintln!("kanade: notification snoozes: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Action, PER_APP, Reason};
    use super::*;
    use crate::sources::notifications::{policy, rules::Rule};
    use kanade_runtime::service::Service;
    use std::fs;

    fn file() -> PathBuf {
        std::env::temp_dir().join(format!(
            "kanade-snoozes-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn restart(path: &Path) -> Notifications {
        let mut notes = Notifications::new();
        notes.restore_snoozes(Some(path.to_owned()));
        notes
    }

    #[test]
    fn only_deadlines_survive_and_return_once_with_local_identity() {
        let path = file();
        let mut notes = restart(&path);
        let id = notes.add(
            Notification {
                app_name: "Private".into(),
                body: "Secret".into(),
                sender: ":1.1".into(),
                image: "/private".into(),
                reply: Some("Reply".into()),
                has_default: true,
                actions: vec![Action {
                    key: "go".into(),
                    label: "Go".into(),
                }],
                ..reminder(UNIX_EPOCH)
            },
            0,
        );
        let version = notes.list[0].version;
        assert!(notes.defer(id, version, Instant::now() + Duration::from_secs(600)));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .trim()
                .parse::<u64>()
                .is_ok()
        );

        let mut notes = restart(&path);
        let due = notes.next_return().unwrap();
        assert!(due > Instant::now());
        let local_id = notes.list[0].id;
        assert_ne!(local_id, id);
        notes.close(local_id, Reason::Closed);
        assert_ne!(notes.add(reminder(UNIX_EPOCH), local_id), local_id);
        notes.resume_due(due - Duration::from_secs(1), &[], |_| false);
        assert_eq!(notes.active().count(), 1);
        notes.resume_due(due, &[], |_| false);
        let card = notes.active().find(|n| n.id == local_id).unwrap();
        assert_ne!(card.version, version);
        assert_eq!(card.summary, "Snoozed notification");
        assert!(card.sender.is_empty() && card.image.is_empty() && card.body.is_empty());
        assert!(card.actions.is_empty() && !card.has_default && card.reply.is_none());
        assert!(
            card.effects.history && !card.effects.bypass_dnd && card.urgency != Urgency::Critical
        );
        assert!(!policy::play_sound(true, true, false, false));
        assert!(restart(&path).list.is_empty());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn overdue_reminder_uses_current_rules_and_invalid_files_are_ignored() {
        let path = file();
        for text in [
            "1\nbad\n".into(),
            "1".into(),
            "1\n".repeat(TOTAL + 1),
            "9".repeat(3000),
            "18446744073709551615\n".into(),
        ] {
            atomic::write(&path, text.as_bytes(), Mode::Private).unwrap();
            assert!(restart(&path).list.is_empty());
        }
        atomic::write(&path, b"1\n", Mode::Private).unwrap();
        let mut notes = restart(&path);
        let rule = Rule {
            app: Some("Kanade".into()),
            banner: Some(false),
            history: Some(false),
            ..Rule::default()
        };
        notes.resume_due(Instant::now(), &[rule], |_| false);
        let card = notes.active().next().unwrap();
        assert!(!card.effects.banner && notes.expires(card.id, card.version));
        assert!(restart(&path).list.is_empty());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn sender_close_clear_replacement_and_eviction_cancel_saved_deadlines() {
        let path = file();
        for case in 0..4 {
            let mut notes = restart(&path);
            let id = notes.add(reminder(UNIX_EPOCH), 0);
            assert!(notes.defer(id, notes.list[0].version, Instant::now()));
            assert_eq!(restart(&path).list.len(), 1);
            match case {
                0 => notes.close(id, Reason::Closed),
                1 => notes.clear_all(),
                2 => {
                    let mut update = reminder(UNIX_EPOCH);
                    update.effects.history = false;
                    notes.add(update, id);
                }
                _ => {
                    for _ in 0..PER_APP {
                        notes.add(reminder(UNIX_EPOCH), 0);
                    }
                }
            }
            assert!(restart(&path).list.is_empty());
        }
        fs::remove_file(path).unwrap();
    }
}
