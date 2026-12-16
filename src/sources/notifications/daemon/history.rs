//! A valid private snapshot (even an empty list) is the opt-in. Never serialize a bus card.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use super::{Notification, Notifications, PER_APP, Retention, TOTAL, Urgency, persistence};
use crate::atomic::{self, Mode};

// Milliseconds, app, plain title and critical flag. Bodies and sender capabilities stay in memory.
type Saved = (u64, String, String, bool);
const APP: usize = 128;
const TITLE: usize = 512;
const LIMIT: u64 = (TOTAL * (6 * (APP + TITLE) + 64)) as u64;

fn sensitive(title: &str) -> bool {
    let lower = title.to_lowercase();
    [
        "password",
        "passcode",
        "one-time",
        "verification code",
        "security code",
        "otp",
        "2fa",
    ]
    .iter()
    .any(|word| lower.contains(word))
        || title
            .split(|c: char| !c.is_ascii_digit())
            .any(|digits| (4..=8).contains(&digits.len()))
}

fn saved(note: &Notification) -> Option<Saved> {
    if note.retention == Retention::Memory
        || !note.effects.history
        || note.value.is_some()
        || note.app_name.len() > APP
        || note.summary.len() > TITLE
    {
        return None;
    }
    let title = super::super::plain_summary(note);
    if sensitive(&title) || sensitive(&note.app_name) {
        return None;
    }
    Some((
        note.received
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis()
            .try_into()
            .ok()?,
        note.app_name.clone(),
        title,
        note.urgency == Urgency::Critical,
    ))
}

impl Notifications {
    pub(super) fn restore_history(&mut self, path: Option<PathBuf>) {
        self.history_file = path;
        let Some(text) = self
            .history_file
            .as_deref()
            .and_then(|path| persistence::private_text(path, LIMIT))
        else {
            return;
        };
        let Ok(entries) = serde_json::from_str::<Vec<Saved>>(&text) else {
            return;
        };
        if entries.len() > TOTAL
            || entries.iter().any(|(_, app, title, _)| {
                app.len() > APP || title.len() > TITLE || sensitive(title) || sensitive(app)
            })
        {
            return;
        }
        self.saving = true;
        // Snoozes already occupy the first local IDs and take priority over history.
        for (ms, app, title, critical) in entries.into_iter().rev() {
            if self.list.len() >= TOTAL {
                break;
            }
            if self.list.iter().filter(|n| n.app_name == app).count() >= PER_APP {
                continue;
            }
            let Some(received) = UNIX_EPOCH.checked_add(Duration::from_millis(ms)) else {
                continue;
            };
            self.list.push(Notification {
                retention: Retention::Restored { resumed: false },
                id: u32::MAX - self.list.len() as u32,
                version: self.next_version,
                app_name: app,
                summary: title,
                urgency: if critical {
                    Urgency::Critical
                } else {
                    Urgency::Normal
                },
                ..persistence::reminder(received)
            });
            self.next_version += 1;
        }
        self.list.sort_by_key(|note| note.received);
    }

    pub(crate) fn saving_history(&self) -> bool {
        self.saving
    }

    pub(crate) fn toggle_history(&mut self) {
        let Some(path) = self.history_file.as_deref() else {
            return;
        };
        let result = if self.saving {
            fs::remove_file(path).or_else(|err| {
                if err.kind() == io::ErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(err)
                }
            })
        } else {
            self.snapshot(path)
        };
        match result {
            Ok(()) => self.saving = !self.saving,
            Err(error) => eprintln!("kanade: notification history: {error}"),
        }
    }

    fn snapshot(&self, path: &Path) -> io::Result<()> {
        let mut entries: Vec<_> = self.active().filter_map(saved).collect();
        entries.sort_by_key(|entry| entry.0);
        let bytes = serde_json::to_vec(&entries)?;
        atomic::write(path, &bytes, Mode::Private)
    }

    pub(super) fn save_history(&self) {
        if self.saving
            && let Some(path) = &self.history_file
            && let Err(error) = self.snapshot(path)
        {
            eprintln!("kanade: notification history: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Action, CardAction, Reason};
    use super::*;
    use kanade_runtime::service::Service;
    use std::os::unix::fs::MetadataExt;
    use std::time::SystemTime;

    fn restart(path: &Path) -> Notifications {
        let mut notes = Notifications::new();
        notes.restore_history(Some(path.to_owned()));
        notes
    }

    fn message() -> Notification {
        Notification {
            app_name: "Mail".into(),
            summary: "<b>Invoice</b>".into(),
            body: "private body".into(),
            sender: ":1.2".into(),
            retention: Retention::Save,
            urgency: Urgency::Critical,
            reply: Some("Respond".into()),
            has_default: true,
            actions: vec![Action {
                key: "pay".into(),
                label: "Pay".into(),
            }],
            ..persistence::reminder(UNIX_EPOCH)
        }
    }

    fn history_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "kanade-history-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn restart_restores_only_opted_in_titles_and_clear_erases_them() {
        let path = history_path();
        let mut notes = restart(&path);
        notes.add(message(), 0);
        assert!(!notes.saving_history() && !path.exists());
        notes.toggle_history();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            r#"[[0,"Mail","Invoice",true]]"#
        );
        let mut notes = restart(&path);
        assert!(notes.saving_history());
        let [note] = notes.list() else {
            panic!("expected one restored title")
        };
        assert!(persistence::local(note.id));
        assert_eq!(note.retention, Retention::Restored { resumed: false });
        assert_eq!(note.summary, "Invoice");
        assert_eq!(note.urgency, Urgency::Critical);
        assert!(
            note.sender.is_empty()
                && note.body.is_empty()
                && note.reply.is_none()
                && note.actions.is_empty()
                && !note.has_default
        );
        let (id, version) = (note.id, note.version);
        assert!(!notes.apply_version(id, version, CardAction::Invoke("pay")));
        assert!(!notes.apply_version(id, version, CardAction::Reply("reply")));
        notes.close(id, Reason::Closed);
        assert_eq!(notes.list().len(), 1);
        assert!(notes.apply_version(id, version, CardAction::Dismiss));
        assert!(restart(&path).list().is_empty());
        let id = notes.add(message(), 0);
        notes.add(
            Notification {
                retention: Retention::Memory,
                ..message()
            },
            id,
        );
        assert!(restart(&path).list().is_empty());
        notes.add(message(), 0);
        notes.clear_all();
        assert_eq!(fs::read_to_string(&path).unwrap(), "[]");
        assert!(restart(&path).list().is_empty());
        let entries = vec![(0u64, "Mail", "Title", false); TOTAL];
        atomic::write(&path, &serde_json::to_vec(&entries).unwrap(), Mode::Private).unwrap();
        assert_eq!(restart(&path).list().len(), PER_APP);
        atomic::write(&path, b"[", Mode::Private).unwrap();
        assert!(!restart(&path).saving_history());
        notes.toggle_history();
        assert!(!path.exists() && !restart(&path).saving_history());
    }

    #[test]
    fn snoozing_a_restored_title_preserves_literal_markup_on_wake_and_restart() {
        let path = history_path();
        let mut notes = restart(&path);
        notes.add(
            Notification {
                summary: "&lt;tag&gt;".into(),
                ..message()
            },
            0,
        );
        notes.toggle_history();
        let mut notes = restart(&path);
        let note = &notes.list()[0];
        assert_eq!(note.summary, "<tag>");
        let due = std::time::Instant::now();
        assert!(notes.defer(note.id, note.version, due));
        notes.resume_due(due, &[], |_| false);
        let note = notes.active().next().unwrap();
        assert_eq!(note.retention, Retention::Restored { resumed: true });
        assert_eq!(note.urgency, Urgency::Critical);
        let mut card = note.clone();
        card.image = "/test.png".into(); // Skip the desktop app icon lookup.
        assert_eq!(crate::sources::notifications::toast(&card).summary, "<tag>");
        assert_eq!(restart(&path).list()[0].summary, "<tag>");
        notes.toggle_history();
    }

    #[test]
    fn private_progress_and_excluded_titles_stay_in_memory() {
        let mut note = message();
        note.effects.history = false;
        assert!(saved(&note).is_none());
        for note in [
            Notification {
                retention: Retention::Memory,
                ..message()
            },
            Notification {
                value: Some(20),
                ..message()
            },
            Notification {
                summary: "Your code is 546123".into(),
                ..message()
            },
            Notification {
                summary: "a".repeat(TITLE + 1),
                ..message()
            },
        ] {
            assert!(saved(&note).is_none());
        }
    }
}
