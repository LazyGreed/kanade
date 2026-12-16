//! Progress an app reports through its launcher entry: the Unity `LauncherEntry`
//! signal, `com.canonical.Unity.LauncherEntry.Update(app_uri, properties)`, which Chromium and
//! Firefox downloads, Nautilus and others send on the session bus. An entry whose `progress-visible`
//! is true is a live Activity titled with the app's name; it ends as done at full, and goes
//! when the entry hides it. A visible count adds an item count to the detail.
//!
//! Any process on the session bus can send the signal, so what comes in is bounded as a client's
//! `kanade activity` is: the app is named by a `.desktop` file id of a small alphabet, at most two
//! entries are live (`live::LAUNCHED`), and the name shown is the desktop entry's, never the
//! signal's. A signal is taken only from the app it speaks for: its desktop file id, minus
//! `.desktop`, is also the bus name a D-Bus activatable app owns (the launcher entry spec), so when
//! the bus says that name has an owner, the signal must come from it. A name nobody owns, or one
//! D-Bus could not name (an id with a hyphen), says nothing and is taken as before. The thread
//! blocks on the signal, so it adds no idle wakeup.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use super::desktop;
use super::live;
use crate::bus::{Argument, Bus, Value};

const INTERFACE: &str = "com.canonical.Unity.LauncherEntry";
const SCHEME: &str = "application://";
const DBUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";

// the longest desktop file id taken; the live id is `launcher.` and this, within `live::ID`
const LONGEST: usize = 48;

// how many apps' progress are tracked at once; the live ones are fewer still
const TRACKED: usize = 16;

// the desktop entries are read again for an unknown app no oftener than this
const RESCAN: Duration = Duration::from_secs(30);

/// What an app says of its progress; the signal may carry only the properties that changed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Progress {
    pub visible: bool,

    // 0 to 1
    pub amount: f64,
    count_visible: bool,
    count: u16,
}

impl Progress {
    // Only a progress property starts or refreshes an Activity. Counts may change separately.
    fn apply(&mut self, properties: &Value) -> bool {
        let mut told = false;

        if let Value::Number(amount) = properties.get("progress") {
            // a NaN or an out-of-range amount is no more than the ends of the bar
            self.amount = if amount.is_nan() {
                0.0
            } else {
                amount.clamp(0.0, 1.0)
            };
            told = true;
        }

        if let Value::Bool(visible) = properties.get("progress-visible") {
            self.visible = *visible;
            if !self.visible {
                self.amount = 0.0;
            }
            told = true;
        }

        if let Value::Bool(visible) = properties.get("count-visible") {
            self.count_visible = *visible;
        }
        if let Value::Number(count) = properties.get("count")
            && count.is_finite()
            && count.fract() == 0.0
        {
            self.count = count.clamp(0.0, 1000.0) as u16;
        }

        told
    }

    fn items(self) -> u16 {
        if self.count_visible { self.count } else { 0 }
    }

    fn detail(self) -> String {
        match self.items() {
            0 => String::new(),
            1 => String::from("1 item"),
            1000 => String::from("999+ items"),
            count => format!("{count} items"),
        }
    }

    /// The bar in whole percent.
    pub fn percent(self) -> u8 {
        if self.amount >= 1.0 {
            100
        } else {
            ((self.amount * 100.0).round() as u8).min(99)
        }
    }
}

/// The desktop file id an `application://` URI names, if it is one of a small alphabet and length.
pub fn app_of(uri: &str) -> Option<&str> {
    let id = uri.strip_prefix(SCHEME)?;
    let name = id.strip_suffix(".desktop")?;

    let fits = !name.is_empty()
        && id.len() <= LONGEST
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));

    fits.then_some(id)
}

fn live_id(app: &str) -> String {
    format!("{}{app}", live::LAUNCHER)
}

// Badges may arrive before the bar. Keep them separate so they cannot fill the live slots.
#[derive(Default)]
struct Pending(VecDeque<(String, Progress)>);

impl Pending {
    fn take(&mut self, app: &str) -> Option<Progress> {
        let index = self.0.iter().position(|(id, _)| id == app)?;
        self.0.remove(index).map(|(_, progress)| progress)
    }

    fn store(&mut self, app: &str, progress: Progress) {
        if progress != Progress::default() {
            if self.0.len() == TRACKED {
                self.0.pop_front();
            }
            self.0.push_back((app.to_owned(), progress));
        }
    }
}

#[derive(Debug, PartialEq)]
enum Update {
    Show(u8, String),
    Detail(String),
    Hide,
    Finish(String),
}

#[derive(Default)]
struct Entries {
    tracked: HashMap<String, Progress>,
    pending: Pending,
}

impl Entries {
    fn update(&mut self, app: &str, properties: &Value) -> Option<Update> {
        let active = self.tracked.get(app).copied();
        let mut progress = active
            .or_else(|| self.pending.take(app))
            .unwrap_or_default();
        let refresh = progress.apply(properties);

        if !refresh {
            if let Some(before) = active {
                self.tracked.insert(app.to_owned(), progress);
                return (before.items() != progress.items())
                    .then(|| Update::Detail(progress.detail()));
            }
            self.pending.store(app, progress);
            return None;
        }

        if !progress.visible {
            self.tracked.remove(app);
            self.pending.store(app, progress);
            return active.map(|_| Update::Hide);
        }

        if progress.amount >= 1.0 {
            self.tracked.remove(app);
            progress.amount = 0.0;
            self.pending.store(app, progress);
            return active.map(|_| Update::Finish(progress.detail()));
        }

        if active.is_none() && self.tracked.len() >= TRACKED {
            self.pending.store(app, progress);
            return None;
        }
        self.tracked.insert(app.to_owned(), progress);
        Some(Update::Show(progress.percent(), progress.detail()))
    }
}

/// Runs on its own thread for good, or ends at once without a session bus.
pub fn follow() {
    let mut entries = Entries::default();
    let mut names = Names::default();
    let mut senders = Senders::default();

    for signal in Bus::session().signals(INTERFACE, "Update") {
        let [uri, properties] = signal.arguments() else {
            continue;
        };

        let Some(app) = app_of(uri.text()) else {
            continue;
        };

        if !senders.trusts(app, signal.sender(), guard_of) {
            continue;
        }

        let Some(update) = entries.update(app, properties) else {
            continue;
        };
        let id = live_id(app);
        match update {
            Update::Hide => live::withdraw(&id),
            Update::Finish(detail) => live::finish_with_detail(&id, Some(detail)),
            Update::Detail(detail) => live::launcher_detail(&id, detail),
            Update::Show(percent, detail) => {
                // refused past the Activities allowed; the next update asks again
                let _ = live::show(&id, &names.of(app), &detail, percent, None);
            }
        }
    }
}

/*
 * whose signal each app's progress is taken from: the owner of the app's own bus name, which is its
 * desktop file id without `.desktop` where that is a valid D-Bus name. Asked at most once per app
 * per RESCAN, never at each signal, as an app reports its progress at every step and a stranger
 * must not cost a round trip each; a restarted app is followed within RESCAN
 */
#[derive(Default)]
struct Senders {
    owners: HashMap<String, (Option<String>, Instant)>,
}

impl Senders {
    /*
     * whether a signal from `sender` speaks for `app`: a name nobody owns, or an id D-Bus could not
     * name, says nothing, and the signal is taken as it was before this check
     */
    fn trusts(&mut self, app: &str, sender: &str, ask: impl Fn(&str) -> Option<String>) -> bool {
        if sender.is_empty() {
            return false;
        }

        let Some(name) = app.strip_suffix(".desktop").filter(|name| bus_name(name)) else {
            return true;
        };

        let known = self.owners.get(app).filter(|(_, at)| at.elapsed() < RESCAN);
        let owner = match known {
            Some((owner, _)) => owner.clone(),
            None => {
                let owner = ask(name);

                self.owners
                    .insert(app.to_owned(), (owner.clone(), Instant::now()));

                owner
            }
        };

        owner.as_deref().is_none_or(|owner| owner == sender)
    }
}

// the unique name that owns `name` on the session bus, none when nobody does
fn guard_of(name: &str) -> Option<String> {
    let owner = Bus::session().call(
        DBUS,
        BUS_PATH,
        DBUS,
        "GetNameOwner",
        &[Argument::from(name)],
    );
    let owner = owner.text();

    (!owner.is_empty()).then(|| owner.to_owned())
}

// a well-known bus name, as D-Bus's spec has it (as `launch.rs` reads an activatable entry's id)
fn bus_name(name: &str) -> bool {
    let elements: Vec<&str> = name.split('.').collect();

    name.len() <= 255
        && elements.len() >= 2
        && elements.iter().all(|element| {
            element
                .chars()
                .next()
                .is_some_and(|first| !first.is_ascii_digit())
                && element
                    .chars()
                    .all(|char| char.is_ascii_alphanumeric() || char == '_' || char == '-')
        })
}

// the display names of desktop entries, read when an app is first met
#[derive(Default)]
struct Names {
    by_id: HashMap<String, String>,
    read: Option<Instant>,
}

impl Names {
    // the entry's name, else the file id without `.desktop`
    fn of(&mut self, app: &str) -> String {
        if !self.by_id.contains_key(app) && self.read.is_none_or(|at| at.elapsed() >= RESCAN) {
            self.by_id = desktop::scan(&desktop::dirs())
                .into_iter()
                .map(|entry| (entry.id, entry.name))
                .collect();
            self.read = Some(Instant::now());
        }

        self.by_id
            .get(app)
            .cloned()
            .unwrap_or_else(|| app.trim_end_matches(".desktop").to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn properties(entries: &[(&str, Value)]) -> Value {
        Value::Map(
            entries
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect::<BTreeMap<_, _>>(),
        )
    }

    // a stranger on the session bus must not drive an app's progress, though an app that owns no
    // name, or an id D-Bus cannot name, keeps working as before
    #[test]
    fn only_the_apps_own_sender_speaks_for_it() {
        let mut senders = Senders::default();
        let owned = |_: &str| Some(String::from(":1.7"));

        // the app that owns its own name, and not another
        assert!(senders.trusts("org.mozilla.firefox.desktop", ":1.7", owned));
        assert!(!senders.trusts("org.mozilla.firefox.desktop", ":1.9", |_| {
            Some(String::from(":1.7"))
        }));

        // an app whose name nobody owns: as before this check, and no round trip for the next
        assert!(senders.trusts("org.example.app.desktop", ":1.4", |_| None));
        assert!(senders.trusts("org.example.app.desktop", ":1.5", |_| {
            panic!("asked again before RESCAN")
        }));

        // an id D-Bus cannot name (a hyphen, or one element): never checked
        for app in ["libreoffice-writer.desktop", "firefox.desktop"] {
            assert!(senders.trusts(app, ":1.9", |_| panic!("asked for {app}")));
        }

        // nothing at all is no sender
        assert!(!senders.trusts("org.a.desktop", "", |_| panic!("asked")));
    }

    #[test]
    fn only_a_plain_desktop_file_id_names_an_app() {
        assert_eq!(
            app_of("application://org.mozilla.firefox.desktop"),
            Some("org.mozilla.firefox.desktop")
        );
        assert_eq!(app_of("application://a-b_c.desktop"), Some("a-b_c.desktop"));

        for uri in [
            "",
            "application://",
            "application://.desktop",
            "file:///a.desktop",
            "application://a.service",
            "application://a b.desktop",
            "application://a/b.desktop",
            "application://a\u{202e}.desktop",
            "application://a\n.desktop",
            &format!("application://{}.desktop", "a".repeat(LONGEST)),
        ] {
            assert_eq!(app_of(uri), None, "{uri:?}");
        }
    }

    #[test]
    fn a_badge_waits_for_visible_progress_without_starting_an_activity() {
        let mut entries = Entries::default();
        let badge = properties(&[
            ("count", Value::Number(3.0)),
            ("count-visible", Value::Bool(true)),
        ]);
        let bar = properties(&[
            ("progress-visible", Value::Bool(true)),
            ("progress", Value::Number(0.2)),
        ]);
        let app = "a.desktop";
        assert_eq!(entries.update(app, &badge), None);
        assert!(entries.tracked.is_empty());
        assert_eq!(
            entries.update(app, &bar),
            Some(Update::Show(20, "3 items".into()))
        );
        assert!(entries.pending.0.is_empty());

        for index in 0..=TRACKED {
            assert_eq!(entries.update(&format!("{index}.desktop"), &badge), None);
        }
        assert_eq!(entries.pending.0.len(), TRACKED);
        assert_eq!(
            entries.update("0.desktop", &bar),
            Some(Update::Show(20, String::new()))
        );
    }

    #[test]
    fn hiding_progress_preserves_the_badge_but_resets_the_amount() {
        let app = "a.desktop";
        let amount = properties(&[("progress", Value::Number(0.7))]);
        let hide = properties(&[
            ("progress-visible", Value::Bool(false)),
            ("count-visible", Value::Bool(true)),
            ("count", Value::Number(3.0)),
        ]);
        let show = properties(&[("progress-visible", Value::Bool(true))]);
        for active in [false, true] {
            let mut entries = Entries::default();
            assert_eq!(entries.update(app, &amount), None);
            if active {
                assert_eq!(
                    entries.update(app, &show),
                    Some(Update::Show(70, String::new()))
                );
            }
            assert_eq!(entries.update(app, &hide), active.then_some(Update::Hide));
            assert!(entries.tracked.is_empty());
            assert_eq!(
                entries.update(app, &show),
                Some(Update::Show(0, "3 items".into()))
            );
        }
    }

    #[test]
    fn completion_keeps_the_badge_and_waits_for_progress_to_restart() {
        let mut entries = Entries::default();
        let app = "a.desktop";
        let start = properties(&[
            ("progress-visible", Value::Bool(true)),
            ("count-visible", Value::Bool(true)),
            ("count", Value::Number(1.0)),
        ]);
        let finish = properties(&[
            ("progress", Value::Number(1.0)),
            ("count", Value::Number(2.0)),
        ]);
        let badge = properties(&[("count", Value::Number(3.0))]);
        let amount = properties(&[("progress", Value::Number(0.4))]);
        assert_eq!(
            entries.update(app, &start),
            Some(Update::Show(0, "1 item".into()))
        );
        assert_eq!(
            entries.update(app, &finish),
            Some(Update::Finish("2 items".into()))
        );
        assert_eq!(entries.update(app, &badge), None);
        assert!(entries.tracked.is_empty());
        assert_eq!(entries.pending.0[0].1.percent(), 0);
        assert_eq!(
            entries.update(app, &amount),
            Some(Update::Show(40, "3 items".into()))
        );
        assert_eq!(entries.update(app, &badge), None);
        let clear = properties(&[("count-visible", Value::Bool(false))]);
        assert_eq!(
            entries.update(app, &clear),
            Some(Update::Detail(String::new()))
        );
    }

    #[test]
    fn count_changes_keep_the_bar_and_respect_visibility_and_bounds() {
        let mut progress = Progress::default();
        assert!(progress.apply(&properties(&[
            ("progress-visible", Value::Bool(true)),
            ("progress", Value::Number(0.999)),
            ("count", Value::Number(1.0)),
        ])));
        assert_eq!(progress.detail(), "");
        assert!(!progress.apply(&properties(&[("count-visible", Value::Bool(true))])));
        assert_eq!(progress.detail(), "1 item");
        for (count, detail) in [
            (3.0, "3 items"),
            (f64::NAN, "3 items"),
            (1.5, "3 items"),
            (i64::MAX as f64, "999+ items"),
            (-1.0, ""),
            (1.0, "1 item"),
        ] {
            assert!(!progress.apply(&properties(&[("count", Value::Number(count))])));
            assert_eq!(progress.detail(), detail);
        }
        assert!(!progress.apply(&properties(&[("count-visible", Value::Bool(false))])));
        assert_eq!(progress.detail(), "");
        assert_eq!((progress.visible, progress.percent()), (true, 99));
    }

    #[test]
    fn only_progress_properties_refresh_the_bar() {
        let mut progress = Progress::default();

        // a count alone says nothing of progress
        assert!(!progress.apply(&properties(&[("count", Value::Number(3.0))])));
        assert!(!progress.visible);
        assert_eq!(progress.detail(), "");

        assert!(progress.apply(&properties(&[
            ("progress-visible", Value::Bool(true)),
            ("progress", Value::Number(0.426)),
        ])));
        assert_eq!((progress.visible, progress.percent()), (true, 43));

        // a later signal that carries only the amount keeps the rest
        assert!(progress.apply(&properties(&[("progress", Value::Number(7.0))])));
        assert_eq!((progress.visible, progress.percent()), (true, 100));

        assert!(progress.apply(&properties(&[("progress", Value::Number(f64::NAN))])));
        assert_eq!(progress.percent(), 0);

        // a value of another kind is no value
        assert!(!progress.apply(&properties(&[
            ("progress-visible", Value::Text(String::from("true"))),
            ("progress", Value::Text(String::from("0.5"))),
        ])));
        assert!(progress.visible);

        assert!(!progress.apply(&Value::Nothing));
    }
}
