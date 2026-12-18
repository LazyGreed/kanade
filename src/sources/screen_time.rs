//! Focused time per app. Off, the Module starts nothing, so this file is never read
//! and no focus callback is registered. On, niri's existing window events feed a worker, which
//! writes the private state file and posts the limit Transient. The draw thread only reads the
//! Service.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use chrono::{Days, NaiveDate};
use kanade_runtime::{MutexExt, service::Service};

use super::niri::{self, AppHeard, AppWindow};
use crate::atomic::{self, Mode};
use crate::clock;
use crate::config;
use crate::island::activity::{Activity, Detail, Id, Interrupt, Kind, Lifetime, Priority, Scope};
use crate::island::service::IslandService;
use crate::supervise;

// kept days, and apps in one day; past that the oldest day and the smallest app go
const DAYS: usize = 7;
const APPS: usize = 48;
pub(crate) const MAX_EXCLUDED: usize = 48;

// an app id and a title, cut so a window cannot grow the file
const ID: usize = 128;
const TITLE: usize = 80;

// a file larger than this is ignored, not trusted
const FILE_MOST: usize = 256 * 1024;

const FILE: &str = "kanade/screen-time";
const UNKNOWN: &str = "unknown";

// the limit notice; no app id and no title
const NOTICE: &str = "Reached today's limit";

// how long the notice shows
const SHOWN: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Win {
    id: u64,
    app_id: String,
    title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Open {
    id: String,
    title: Option<String>,
    since: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppTime {
    id: String,
    seconds: u64,
    title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Day {
    date: NaiveDate,
    apps: Vec<AppTime>,
}

// today's list, as the Surface reads it. Titles are absent unless the switch is on
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub seconds: u64,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScreenTime {
    pub paused: bool,
    pub unsaved: bool,
    pub excluded: BTreeSet<String>,
    pub history: Vec<(NaiveDate, Vec<Row>)>,
    pub total: u64,
    pub rows: Vec<Row>,

    // the open interval, so a frame can add what has passed since the last event
    pub open_id: Option<String>,
    pub open_since: Option<i64>,
    pub open_title: Option<String>,
}

impl Service for ScreenTime {
    fn new() -> Self {
        ScreenTime::default()
    }

    fn listen() {}
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Ledger {
    days: Vec<Day>,
    excluded: BTreeSet<String>,
    windows: BTreeMap<u64, Win>,
    open: Option<Open>,

    // the window niri last said was focused, so a later change of its app id follows it
    focused: Option<u64>,
    fired: Option<NaiveDate>,
    dirty: bool,
    paused: bool,
}

#[derive(Clone, Copy)]
pub enum Control {
    Pause(bool),
    Clear,
}

enum Note {
    Apps(AppHeard),
    Control(Control),
    Exclude(String, bool),
}

pub(crate) fn exclude(id: String, excluded: bool) {
    enqueue(Note::Exclude(id, excluded));
}

pub fn control(action: Control) {
    enqueue(Note::Control(action));
}

struct Inbox {
    notes: Mutex<Vec<Note>>,
    wake: Condvar,
}

static INBOX: OnceLock<Inbox> = OnceLock::new();

// registered only from `start`, which the catalog calls only while the Module is on
pub fn start() {
    INBOX.get_or_init(|| Inbox {
        notes: Mutex::new(Vec::new()),
        wake: Condvar::new(),
    });
    niri::on_apps(hear);
    supervise::spawn("screen-time", follow);
}

pub fn reload() {
    if let Some(inbox) = INBOX.get() {
        inbox.wake.notify_one();
    }
}

fn hear(event: AppHeard) {
    enqueue(Note::Apps(event));
}

fn enqueue(event: Note) {
    let Some(inbox) = INBOX.get() else {
        return;
    };

    inbox.notes.locked().push(event);
    inbox.wake.notify_one();
}

fn follow() {
    let mut ledger = path()
        .as_deref()
        .and_then(read_file)
        .map(|bytes| Ledger::decode(&bytes))
        .unwrap_or_default();
    let Some(inbox) = INBOX.get() else {
        return;
    };

    publish(
        &ledger,
        clock::unix_seconds(),
        config::get().screen_time_titles,
    );
    loop {
        let limit = limit_secs();

        let now = clock::unix_seconds();
        let until = ledger.due(now, limit, local_date);
        let notes = take(inbox, until);
        let now = clock::unix_seconds();
        let titles = config::get().screen_time_titles;
        if !titles {
            ledger.drop_titles();
        }
        let fire = ledger.batch(notes, now, titles, limit, local_date);

        if ledger.dirty {
            ledger.dirty = !path().is_some_and(|path| save(&path, &ledger, titles));
        }
        publish(&ledger, now, titles);

        if fire {
            post_limit();
        }
    }
}

fn take(inbox: &Inbox, until: Option<i64>) -> Vec<Note> {
    let mut notes = inbox.notes.locked();

    loop {
        if !notes.is_empty() {
            return std::mem::take(&mut *notes);
        }

        let now = clock::unix_seconds();

        match until {
            Some(until) if until <= now => return Vec::new(),
            Some(until) => {
                let left = Duration::from_secs((until - now) as u64);
                let (guard, _) = inbox
                    .wake
                    .wait_timeout(notes, left)
                    .unwrap_or_else(PoisonError::into_inner);

                notes = guard;

                // a timeout or a reload, which queues nothing, rereads the switches
                if notes.is_empty() {
                    return Vec::new();
                }
            }
            None => {
                notes = inbox
                    .wake
                    .wait(notes)
                    .unwrap_or_else(PoisonError::into_inner);

                if notes.is_empty() {
                    return Vec::new();
                }
            }
        }
    }
}

fn limit_secs() -> u64 {
    config::get().screen_time_limit.as_secs()
}

fn local_date(seconds: i64) -> NaiveDate {
    clock::local_time(seconds)
        .map(|time| time.date())
        .unwrap_or_else(|| utc_date(seconds))
}

fn utc_date(seconds: i64) -> NaiveDate {
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or_default();
    let days = seconds.div_euclid(86_400);

    if days >= 0 {
        epoch
            .checked_add_days(Days::new(days as u64))
            .unwrap_or(epoch)
    } else {
        epoch
            .checked_sub_days(Days::new(days.unsigned_abs()))
            .unwrap_or(epoch)
    }
}

fn path() -> Option<PathBuf> {
    config::base(
        "XDG_STATE_HOME",
        ".local/state",
        std::env::var("HOME").ok().as_deref(),
    )
    .map(|dir| dir.join(FILE))
}

fn read_file(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let mut bytes = Vec::new();

    file.by_ref()
        .take(FILE_MOST as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;

    (bytes.len() <= FILE_MOST).then_some(bytes)
}

fn save(path: &Path, ledger: &Ledger, titles: bool) -> bool {
    let encoded = ledger.encode(titles);
    if encoded.len() > FILE_MOST {
        return false;
    }
    if let Err(error) = atomic::write(path, encoded.as_bytes(), Mode::Private) {
        eprintln!("kanade: screen time: not written ({error})");
        return false;
    }
    true
}

fn publish(ledger: &Ledger, now: i64, titles: bool) {
    let day = local_date(now);
    let next = ledger.snapshot(day, titles);
    let mut service = ScreenTime::write();

    if *service == next {
        service.quiet();
    } else {
        *service = next;
    }
}

fn post_limit() {
    let activity = Activity::new(
        Id::new(Kind::ScreenTime, "limit"),
        Priority::Feedback,
        Lifetime::Transient(SHOWN),
        Scope::FocusedOutput,
        Interrupt::None,
    )
    .expect("the notice lasts")
    .with_detail(Detail::ScreenTime(String::from(NOTICE)));

    IslandService::write().post(activity, Instant::now());
}

fn app_id(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return String::from(UNKNOWN);
    };
    let id: String = raw
        .chars()
        .filter(|character| !character.is_control() && *character != '\t')
        .take(ID)
        .collect();

    if id.is_empty() {
        String::from(UNKNOWN)
    } else {
        id
    }
}

fn title_of(raw: Option<&str>, titles: bool) -> Option<String> {
    if !titles {
        return None;
    }

    let title: String = raw?
        .chars()
        .filter(|character| !character.is_control() && *character != '\t')
        .take(TITLE)
        .collect();
    let title = title.trim();

    (!title.is_empty()).then(|| title.to_owned())
}

fn win_of(window: &AppWindow, titles: bool, excluded: &BTreeSet<String>) -> Win {
    let app_id = app_id(window.app_id.as_deref());
    Win {
        id: window.id,
        title: title_of(
            window.title.as_deref(),
            titles && !excluded.contains(&app_id),
        ),
        app_id,
    }
}

impl Ledger {
    fn batch(
        &mut self,
        notes: Vec<Note>,
        now: i64,
        titles: bool,
        limit: u64,
        date_of: impl Fn(i64) -> NaiveDate,
    ) -> bool {
        if notes.is_empty() {
            return self.account(now, limit, date_of);
        }
        let mut fire = false;
        for note in notes {
            match note {
                Note::Apps(event) => fire |= self.note(event, now, titles, limit, &date_of),
                Note::Exclude(id, excluded) => {
                    if excluded {
                        if self.excluded.len() >= MAX_EXCLUDED || !self.excluded.insert(id.clone())
                        {
                            continue;
                        }
                        self.purge_excluded();
                        for win in self.windows.values_mut().filter(|win| win.app_id == id) {
                            win.title = None;
                        }
                        if self.seconds(date_of(now)) < limit && fire {
                            self.fired = None;
                            fire = false;
                        }
                    } else if !self.excluded.remove(&id) {
                        continue;
                    }
                    self.focus(self.focused, now, &date_of);
                    self.dirty = true;
                }
                Note::Control(action) => {
                    if matches!(action, Control::Clear) {
                        fire = false;
                    }
                    fire |= self.control(action, now, limit, &date_of);
                }
            }
        }
        fire
    }

    fn purge_excluded(&mut self) {
        for day in &mut self.days {
            day.apps.retain(|app| !self.excluded.contains(&app.id));
        }
        self.days.retain(|day| !day.apps.is_empty());
    }

    fn control(
        &mut self,
        action: Control,
        now: i64,
        limit: u64,
        date_of: impl Fn(i64) -> NaiveDate,
    ) -> bool {
        let mut fire = false;
        match action {
            Control::Pause(true) => {
                fire = self.account(now, limit, &date_of);
                self.paused = true;
            }
            Control::Pause(false) if !self.paused => return false,
            Control::Pause(false) => self.paused = false,
            Control::Clear => {
                self.days.clear();
                self.fired = None;
            }
        }
        self.open = None;
        for window in self.windows.values_mut() {
            window.title = None;
        }
        self.focus(self.focused, now, &date_of);
        self.dirty = true;
        fire
    }

    fn note(
        &mut self,
        heard: AppHeard,
        now: i64,
        titles: bool,
        limit: u64,
        date_of: impl Fn(i64) -> NaiveDate,
    ) -> bool {
        let fired = self.account(now, limit, &date_of);

        let collect_titles = titles && !self.paused;
        match heard {
            AppHeard::All(windows) => {
                let focused = windows
                    .iter()
                    .find(|window| window.focused)
                    .map(|window| window.id);

                self.windows = windows
                    .iter()
                    .map(|window| (window.id, win_of(window, collect_titles, &self.excluded)))
                    .collect();
                self.focused = focused;
                self.focus(focused, now, &date_of);
            }
            AppHeard::Opened(window) => {
                let id = window.id;

                if window.focused {
                    self.focused = Some(id);
                }
                self.windows
                    .insert(id, win_of(&window, collect_titles, &self.excluded));
                if window.focused || self.focused == Some(id) {
                    self.focus(self.focused, now, &date_of);
                }
            }
            AppHeard::Closed(id) => {
                self.windows.remove(&id);
                if self.focused == Some(id) {
                    self.focused = None;
                    self.focus(None, now, &date_of);
                }
            }
            AppHeard::Focused(id) => {
                self.focused = id;
                self.focus(id, now, &date_of);
            }
            AppHeard::Lost => {
                self.windows.clear();
                self.focused = None;
                self.open = None;
                self.dirty = true;
            }
        }

        if !titles {
            self.drop_titles();
        }

        fired
    }

    // the focused window's app, or none when no window has the focus
    fn focus(&mut self, id: Option<u64>, now: i64, date_of: &impl Fn(i64) -> NaiveDate) {
        if self.paused {
            return;
        }
        let next = id
            .and_then(|id| self.windows.get(&id))
            .filter(|win| !self.excluded.contains(&win.app_id))
            .cloned();

        match next {
            Some(win) if self.open.as_ref().is_some_and(|open| open.id == win.app_id) => {
                if win.title.is_some() {
                    if let Some(open) = &mut self.open {
                        open.title = win.title.clone();
                    }
                    self.remember_title(&win.app_id, win.title.as_deref(), date_of(now));
                }
            }
            Some(win) => {
                self.open = Some(Open {
                    id: win.app_id,
                    title: win.title,
                    since: now,
                });
                self.dirty = true;
            }
            None => {
                if self.open.take().is_some() {
                    self.dirty = true;
                }
            }
        }
    }

    fn remember_title(&mut self, id: &str, title: Option<&str>, day: NaiveDate) {
        let Some(title) = title else {
            return;
        };
        if let Some(found) = self.days.iter_mut().find(|found| found.date == day)
            && let Some(app) = found.apps.iter_mut().find(|app| app.id == id)
        {
            app.title = Some(title.to_owned());
            self.dirty = true;
        }
    }

    fn drop_titles(&mut self) {
        let mut dropped = false;

        for day in &mut self.days {
            for app in &mut day.apps {
                dropped |= app.title.take().is_some();
            }
        }
        if let Some(open) = &mut self.open {
            dropped |= open.title.take().is_some();
        }
        for win in self.windows.values_mut() {
            dropped |= win.title.take().is_some();
        }
        self.dirty |= dropped;
    }

    // close the open interval up to `now`, splitting on local midnights. Whether the limit crossed
    fn account(&mut self, now: i64, limit: u64, date_of: impl Fn(i64) -> NaiveDate) -> bool {
        let Some(open) = self.open.clone() else {
            return false;
        };

        if now <= open.since {
            return false;
        }

        let mut at = open.since;
        let mut fired = false;

        while at < now {
            let day = date_of(at);
            let end = now.min(next_midnight(at, day, &date_of));

            if end <= at {
                break;
            }

            let before = self.seconds(day);
            self.add(day, &open.id, open.title.as_deref(), (end - at) as u64);
            fired |= self.cross(day, before, self.seconds(day), limit);
            at = end;
        }

        self.open = Some(Open { since: now, ..open });
        self.dirty = true;
        fired
    }

    fn add(&mut self, day: NaiveDate, id: &str, title: Option<&str>, seconds: u64) {
        if seconds == 0 {
            return;
        }

        let day = self.day(day);

        if let Some(app) = day.apps.iter_mut().find(|app| app.id == id) {
            app.seconds = app.seconds.saturating_add(seconds);
            if title.is_some() {
                app.title = title.map(str::to_owned);
            }
        } else {
            day.apps.push(AppTime {
                id: id.to_owned(),
                seconds,
                title: title.map(str::to_owned),
            });
        }

        if day.apps.len() > APPS {
            let keep = id.to_owned();
            let drop_at = day
                .apps
                .iter()
                .enumerate()
                .filter(|(_, app)| app.id != keep)
                .min_by_key(|(_, app)| app.seconds)
                .map(|(index, _)| index);

            if let Some(index) = drop_at {
                day.apps.remove(index);
            }
        }

        self.days.sort_by_key(|day| day.date);
        while self.days.len() > DAYS {
            self.days.remove(0);
        }
    }

    fn day(&mut self, date: NaiveDate) -> &mut Day {
        if let Some(index) = self.days.iter().position(|day| day.date == date) {
            return &mut self.days[index];
        }

        self.days.push(Day {
            date,
            apps: Vec::new(),
        });
        self.days.last_mut().expect("just pushed")
    }

    fn seconds(&self, day: NaiveDate) -> u64 {
        self.days
            .iter()
            .find(|known| known.date == day)
            .map(|day| day.apps.iter().map(|app| app.seconds).sum())
            .unwrap_or(0)
    }

    fn cross(&mut self, day: NaiveDate, before: u64, after: u64, limit: u64) -> bool {
        if limit == 0 || self.fired == Some(day) || before >= limit || after < limit {
            return false;
        }

        self.fired = Some(day);
        self.dirty = true;
        true
    }

    // when the open interval will cross the limit, if it will, and not after it already has
    fn due(&self, now: i64, limit: u64, date_of: impl Fn(i64) -> NaiveDate) -> Option<i64> {
        let day = date_of(now);
        let midnight = next_midnight(now, day, &date_of);
        let Some(open) = &self.open else {
            return self
                .days
                .iter()
                .any(|known| known.date == day)
                .then_some(midnight);
        };

        if limit == 0 || self.fired == Some(day) {
            return Some(midnight);
        }

        let closed = self.seconds(day);
        if closed >= limit {
            return Some(midnight);
        }

        let at = open.since.saturating_add((limit - closed) as i64);

        Some(at.min(midnight))
    }

    fn snapshot(&self, day: NaiveDate, titles: bool) -> ScreenTime {
        let mut rows: Vec<Row> = self
            .days
            .iter()
            .find(|known| known.date == day)
            .map(|day| {
                day.apps
                    .iter()
                    .map(|app| Row {
                        id: app.id.clone(),
                        seconds: app.seconds,
                        title: titles.then(|| app.title.clone()).flatten(),
                    })
                    .collect()
            })
            .unwrap_or_default();

        rows.sort_by(|one, other| other.seconds.cmp(&one.seconds).then(one.id.cmp(&other.id)));

        ScreenTime {
            paused: self.paused,
            unsaved: self.dirty,
            excluded: self.excluded.clone(),
            history: self
                .days
                .iter()
                .rev()
                .filter(|known| known.date < day)
                .map(|known| {
                    (
                        known.date,
                        known
                            .apps
                            .iter()
                            .map(|app| Row {
                                id: app.id.clone(),
                                seconds: app.seconds,
                                title: None,
                            })
                            .collect(),
                    )
                })
                .collect(),
            total: rows.iter().map(|row| row.seconds).sum(),
            open_id: self.open.as_ref().map(|open| open.id.clone()),
            open_since: self.open.as_ref().map(|open| open.since),
            open_title: titles
                .then(|| self.open.as_ref().and_then(|open| open.title.clone()))
                .flatten(),
            rows,
        }
    }

    fn encode(&self, titles: bool) -> String {
        let mut out = String::from("1\n");
        if self.paused {
            out.push_str("P 1\n");
        }

        for id in &self.excluded {
            out.push_str(&format!("X {id}\n"));
        }

        for day in &self.days {
            out.push_str(&format!("D {}\n", day.date.format("%Y-%m-%d")));

            for app in &day.apps {
                out.push_str(&format!("A {} {}\n", app.seconds, app.id));

                if titles && let Some(title) = &app.title {
                    out.push_str(&format!("T {}\t{title}\n", app.id));
                }
            }
        }

        if let Some(fired) = self.fired {
            out.push_str(&format!("F {}\n", fired.format("%Y-%m-%d")));
        }

        out
    }

    fn decode(bytes: &[u8]) -> Ledger {
        if bytes.len() > FILE_MOST {
            return Ledger::default();
        }

        let text = String::from_utf8_lossy(bytes);
        let mut lines = text.lines();

        if lines.next() != Some("1") {
            return Ledger::default();
        }

        let mut ledger = Ledger::default();
        let mut day: Option<NaiveDate> = None;

        for line in lines {
            let mut parts = line.splitn(2, ' ');
            match (parts.next(), parts.next()) {
                (Some("P"), Some("1")) => ledger.paused = true,
                (Some("X"), Some(id))
                    if ledger.excluded.len() < MAX_EXCLUDED && app_id(Some(id)) == id =>
                {
                    ledger.excluded.insert(id.to_owned());
                }
                (Some("D"), Some(date)) => {
                    day = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok();
                    if let Some(date) = day {
                        ledger.days.push(Day {
                            date,
                            apps: Vec::new(),
                        });
                    }
                }
                (Some("A"), Some(rest)) if day.is_some() => {
                    let mut parts = rest.splitn(2, ' ');
                    let seconds = parts.next().and_then(|text| text.parse().ok()).unwrap_or(0);
                    let id = app_id(parts.next());

                    if seconds > 0
                        && let Some(day) = ledger.days.last_mut()
                    {
                        day.apps.push(AppTime {
                            id,
                            seconds,
                            title: None,
                        });
                    }
                }
                (Some("T"), Some(rest)) => {
                    let Some((id, title)) = rest.split_once('\t') else {
                        continue;
                    };
                    let id = app_id(Some(id));
                    let title = title_of(Some(title), true);

                    if let Some(day) = ledger.days.last_mut()
                        && let Some(app) = day.apps.iter_mut().find(|app| app.id == id)
                    {
                        app.title = title;
                    }
                }
                (Some("F"), Some(date)) => {
                    ledger.fired = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok();
                }
                _ => {}
            }
        }

        ledger.purge_excluded();
        ledger.days.sort_by_key(|day| day.date);
        while ledger.days.len() > DAYS {
            ledger.days.remove(0);
        }
        for day in &mut ledger.days {
            day.apps.sort_by_key(|app| std::cmp::Reverse(app.seconds));
            day.apps.truncate(APPS);
        }

        ledger
    }
}

fn next_midnight(at: i64, day: NaiveDate, date_of: &impl Fn(i64) -> NaiveDate) -> i64 {
    let mut lo = at + 1;
    let mut hi = at.saturating_add(26 * 3600);

    if date_of(hi) == day {
        return hi;
    }

    while lo < hi {
        let mid = lo + (hi - lo) / 2;

        if date_of(mid) == day {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }

    lo
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn day(year: i32, month: u32, date: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, date).unwrap()
    }

    fn utc(seconds: i64) -> NaiveDate {
        utc_date(seconds)
    }

    fn at(year: i32, month: u32, date: u32, hour: u32, min: u32) -> i64 {
        let days = (day(year, month, date) - day(1970, 1, 1)).num_days();

        days * 86_400 + i64::from(hour) * 3600 + i64::from(min) * 60
    }

    fn window(id: u64, app: &str, title: Option<&str>, focused: bool) -> AppWindow {
        AppWindow {
            id,
            app_id: Some(app.to_owned()),
            title: title.map(str::to_owned),
            focused,
        }
    }

    #[test]
    fn a_focus_change_moves_time_to_the_new_app() {
        let mut ledger = Ledger::default();
        let start = at(2026, 8, 14, 10, 0);

        ledger.note(
            AppHeard::All(vec![
                window(1, "kitty", None, true),
                window(2, "firefox", None, false),
            ]),
            start,
            false,
            0,
            utc,
        );
        ledger.note(AppHeard::Focused(Some(1)), start, false, 0, utc);
        ledger.note(AppHeard::Focused(Some(2)), start + 30, false, 0, utc);

        let snap = ledger.snapshot(utc(start), false);

        assert_eq!(snap.rows[0].id, "kitty");
        assert_eq!(snap.rows[0].seconds, 30);
        assert_eq!(snap.open_id.as_deref(), Some("firefox"));
        assert!(snap.rows.iter().all(|row| row.title.is_none()));
    }

    #[test]
    fn time_splits_on_the_local_day() {
        let mut ledger = Ledger::default();
        let late = at(2026, 8, 14, 23, 0);
        let early = at(2026, 8, 15, 1, 0);

        ledger.note(
            AppHeard::Opened(window(1, "kitty", None, true)),
            late,
            false,
            0,
            utc,
        );
        ledger.note(AppHeard::Focused(Some(1)), late, false, 0, utc);
        ledger.account(early, 0, utc);

        assert_eq!(ledger.seconds(day(2026, 8, 14)), 3600);
        assert_eq!(ledger.seconds(day(2026, 8, 15)), 3600);
        assert_eq!(ledger.days.len(), 2);
    }

    #[test]
    fn the_limit_fires_once_when_the_total_crosses_it() {
        let mut ledger = Ledger::default();
        let start = at(2026, 8, 14, 10, 0);
        let limit = 60;

        ledger.note(
            AppHeard::Opened(window(1, "kitty", None, true)),
            start,
            false,
            limit,
            utc,
        );

        assert!(!ledger.account(start + 59, limit, utc));
        assert!(ledger.account(start + 61, limit, utc));
        assert!(!ledger.account(start + 120, limit, utc));
        assert_eq!(ledger.fired, Some(day(2026, 8, 14)));

        let next = at(2026, 8, 15, 10, 0);
        ledger.note(AppHeard::Focused(None), start + 120, false, limit, utc);
        ledger.note(AppHeard::Focused(Some(1)), next, false, limit, utc);
        assert!(!ledger.account(next + 59, limit, utc));
        assert!(ledger.account(next + 61, limit, utc));
    }

    #[test]
    fn pausing_at_the_limit_fires_once_in_either_event_order() {
        for pause_first in [true, false] {
            let mut ledger = Ledger::default();
            ledger.note(
                AppHeard::Opened(window(1, "term", None, true)),
                0,
                false,
                60,
                utc,
            );
            let pause = Note::Control(Control::Pause(true));
            let focus = Note::Apps(AppHeard::Focused(Some(1)));
            let mut notes = if pause_first {
                vec![pause, focus]
            } else {
                vec![focus, pause]
            };
            notes.push(Note::Control(Control::Pause(false)));

            assert!(ledger.batch(notes, 60, false, 60, utc));
            assert_eq!(ledger.seconds(utc(0)), 60);
            assert_eq!(ledger.fired, Some(utc(0)));
            assert!(!ledger.batch(vec![], 61, false, 60, utc));
            assert_eq!(ledger.seconds(utc(0)), 61);
        }
    }

    #[test]
    fn clearing_cancels_a_pending_limit_notice() {
        let mut ledger = Ledger::default();
        ledger.note(
            AppHeard::Opened(window(1, "term", None, true)),
            0,
            false,
            60,
            utc,
        );
        let notes = vec![
            Note::Apps(AppHeard::Focused(Some(1))),
            Note::Control(Control::Clear),
        ];
        assert!(!ledger.batch(notes, 60, false, 60, utc));
        assert_eq!(ledger.fired, None);
        assert!(ledger.batch(vec![], 120, false, 60, utc));
    }

    #[test]
    fn titles_are_kept_only_while_the_switch_is_on() {
        let mut ledger = Ledger::default();
        let start = at(2026, 8, 14, 10, 0);

        ledger.note(
            AppHeard::Opened(window(1, "kitty", Some("secret title"), true)),
            start,
            false,
            0,
            utc,
        );
        ledger.note(AppHeard::Focused(Some(1)), start, false, 0, utc);
        ledger.account(start + 5, 0, utc);

        assert!(ledger.encode(false).contains("kitty"));
        assert!(!ledger.encode(false).contains("secret"));
        assert!(
            ledger
                .snapshot(utc(start), false)
                .rows
                .iter()
                .all(|row| row.title.is_none())
        );

        ledger.note(
            AppHeard::Opened(window(1, "kitty", Some("secret title"), true)),
            start + 5,
            true,
            0,
            utc,
        );
        ledger.account(start + 10, 0, utc);

        assert!(ledger.encode(true).contains("secret title"));
        assert!(!ledger.encode(false).contains("secret"));
    }

    #[test]
    fn ids_and_the_file_are_bounded() {
        let long = "a".repeat(200);
        let messy = String::from("ki\ntty\u{0007}");

        assert_eq!(app_id(Some(&long)).chars().count(), ID);
        assert_eq!(app_id(Some(&messy)), "kitty");
        assert_eq!(app_id(Some("")), UNKNOWN);
        assert_eq!(
            title_of(Some("  hi\nthere  "), true).as_deref(),
            Some("hithere")
        );
        assert_eq!(title_of(Some("secret"), false), None);

        let mut ledger = Ledger::default();
        let today = day(2026, 8, 14);

        for index in 0..APPS + 3 {
            ledger.add(today, &format!("app-{index}"), None, index as u64 + 1);
        }
        assert_eq!(ledger.days[0].apps.len(), APPS);

        for index in 0..DAYS + 2 {
            ledger.add(day(2026, 8, 1 + index as u32), "kitty", None, 1);
        }
        assert_eq!(ledger.days.len(), DAYS);
        assert_eq!(ledger.days[0].date, day(2026, 8, 4));

        let encoded = ledger.encode(false);
        let back = Ledger::decode(encoded.as_bytes());
        assert_eq!(back.days.len(), DAYS);

        let huge = vec![b'1'; FILE_MOST + 1];
        assert_eq!(Ledger::decode(&huge), Ledger::default());
    }

    #[test]
    fn the_state_file_is_private_and_round_trips() {
        let mut ledger = Ledger::default();
        ledger.add(day(2026, 8, 14), "kitty", Some("nope"), 12);
        ledger.fired = Some(day(2026, 8, 14));

        let dir = std::env::temp_dir().join(format!("kanade-screen-time-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("screen-time");

        save(&path, &ledger, false);

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let back = Ledger::decode(&std::fs::read(&path).unwrap());
        assert_eq!(back.seconds(day(2026, 8, 14)), 12);
        assert_eq!(back.fired, Some(day(2026, 8, 14)));
        assert!(
            back.days
                .iter()
                .all(|day| day.apps.iter().all(|app| app.title.is_none()))
        );
        assert!(!String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains("nope"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pause_survives_restart_and_clear_never_backfills() {
        let mut ledger = Ledger::default();
        ledger.note(
            AppHeard::Opened(window(1, "term", Some("secret"), true)),
            0,
            true,
            0,
            utc,
        );
        ledger.control(Control::Pause(true), 12, 0, utc);
        assert!(Ledger::decode(ledger.encode(false).as_bytes()).paused);
        assert_eq!(ledger.due(12, 0, utc), Some(86_400));
        ledger.note(
            AppHeard::Opened(window(2, "web", None, true)),
            30,
            false,
            0,
            utc,
        );
        ledger.control(Control::Pause(false), 50, 0, utc);
        ledger.account(53, 0, utc);
        assert_eq!(ledger.seconds(utc(0)), 15);
        assert_eq!(ledger.open.as_ref().unwrap().id, "web");
        ledger.control(Control::Clear, 60, 0, utc);
        assert_eq!(ledger.encode(true), "1\n");
        ledger.account(62, 0, utc);
        assert_eq!(ledger.seconds(utc(0)), 2);
        ledger.control(Control::Pause(true), 63, 0, utc);
        ledger.control(Control::Clear, 64, 0, utc);
        assert_eq!(ledger.encode(true), "1\nP 1\n");
    }

    #[test]
    fn exclusion_purges_history_and_stops_focus_until_restored() {
        let mut ledger = Ledger::default();
        ledger.add(utc(-1), "term", Some("private"), 40);
        ledger.note(
            AppHeard::All(vec![
                window(1, "term", Some("private"), true),
                window(2, "web", None, false),
            ]),
            0,
            true,
            10,
            utc,
        );
        assert!(!ledger.batch(
            vec![
                Note::Apps(AppHeard::Focused(Some(1))),
                Note::Exclude("term".into(), true)
            ],
            10,
            true,
            10,
            utc
        ));
        assert!(ledger.open.is_none());
        assert!(ledger.days.is_empty());
        assert!(ledger.windows[&1].title.is_none());
        assert_eq!(ledger.encode(true), "1\nX term\n");
        let mut ledger = Ledger::decode(ledger.encode(true).as_bytes());
        ledger.note(
            AppHeard::Opened(window(1, "term", Some("private"), true)),
            20,
            true,
            10,
            utc,
        );
        assert!(ledger.windows[&1].title.is_none());
        assert!(!ledger.account(60, 10, utc));
        ledger.note(
            AppHeard::Opened(window(2, "web", None, true)),
            60,
            true,
            10,
            utc,
        );
        ledger.note(AppHeard::Focused(Some(1)), 65, true, 10, utc);
        assert_eq!(ledger.seconds(utc(0)), 5);
        ledger.control(Control::Clear, 70, 10, utc);
        assert!(ledger.snapshot(utc(0), true).excluded.contains("term"));
        ledger.batch(vec![Note::Exclude("term".into(), false)], 90, true, 10, utc);
        ledger.account(92, 10, utc);
        assert_eq!(ledger.seconds(utc(0)), 2);
        assert!(!ledger.encode(true).contains("private"));
    }

    #[test]
    fn excluded_ids_are_bounded_and_override_stale_records() {
        let mut data =
            String::from("1\nD 2026-08-14\nA 4 app 0\nT app 0\tprivate\nX \nX bad\tid\n");
        for i in 0..=MAX_EXCLUDED {
            data.push_str(&format!("X app {i}\n"));
        }
        let ledger = Ledger::decode(data.as_bytes());
        assert_eq!(ledger.excluded.len(), MAX_EXCLUDED);
        assert!(ledger.excluded.contains("app 0"));
        assert!(!ledger.excluded.contains(&format!("app {MAX_EXCLUDED}")));
        assert!(ledger.days.is_empty());
    }

    #[test]
    fn history_excludes_today_and_titles() {
        let mut ledger = Ledger::default();
        ledger.add(utc(0), "term", Some("secret"), 12);
        ledger.add(utc(86400), "web", None, 2);
        let snap = ledger.snapshot(utc(86400), true);
        assert_eq!(snap.history.len(), 1);
        assert_eq!(snap.history[0].1[0].title, None);
        assert_eq!(snap.total, 2);
    }

    #[test]
    fn the_notice_names_no_app() {
        assert_eq!(NOTICE, "Reached today's limit");
        assert!(!NOTICE.contains("kitty"));
    }

    #[test]
    fn screen_time_is_off_by_default() {
        assert!(config::Config::default().off("screen-time"));
    }
}
