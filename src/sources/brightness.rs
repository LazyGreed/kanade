//! The screen's backlight, 0 to 100. Polled, because the kernel doesn't announce
//! a change to the backlight file; half a second keeps brightness keys feeling live. Set through
//! logind, since the file belongs to root.
//!
//! Without a backlight, or with `brightness.backend = "ddcci"` (the accepted values are `auto`,
//! `backlight` and `ddcci`; anything else is read as `auto`), the level is that of the external
//! monitor on the focused output, over DDC/CI. With no external monitor focused there,
//! the one chosen before stands, its index clamped to the monitors now present. A monitor's level is
//! read on the ddc thread and cached until hotplug or wake. A periodic scan covers missed events.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::service::Service;
use kanade_runtime::worker::{self, Key};

use crate::bus::{Argument, Bus, SignalEvent, Value};
use crate::config::{self, Backend};
use crate::sources::compositor;
use crate::sources::ddc::{self, Monitor, Reading};
use crate::sources::wake::Message;
use crate::sources::{sleep, uevent};

const BACKLIGHTS: &str = "/sys/class/backlight";

const LOGIND: &str = "org.freedesktop.login1";
const SESSION_PATH: &str = "/org/freedesktop/login1/session/auto";
const SESSION: &str = "org.freedesktop.login1.Session";

// the external monitors are looked for again this long after the last look, for one plugged in
// later; a focus change looks at once instead, and does not put the deadline off
const RESCAN: Duration = Duration::from_secs(10);

static WATCHED: OnceLock<()> = OnceLock::new();

fn focus_changed() {
    worker::run_latest(Key("brightness-focus"), Brightness::refresh);
}

fn resume_message(arguments: &[Value]) -> Option<Message> {
    matches!(arguments.first(), Some(Value::Bool(false))).then_some(Message::Announced)
}

// Brightness also runs without the lock module and its sleep inhibitor.
fn watch_resume(send: Sender<Message>) -> crate::bus::SignalGuard {
    Bus::system().watch_signals(sleep::sleep_rule(), true, move |event| {
        let message = match event {
            SignalEvent::Signal(signal) => resume_message(signal.arguments()),
            SignalEvent::Reconnected => Some(Message::Announced),
            SignalEvent::Disconnected => None,
        };
        message.is_none_or(|message| send.send(message).is_ok())
    })
}

#[derive(Default)]
pub struct Brightness {
    // none on a desktop monitor without a backlight
    path: Option<PathBuf>,
    pending: Option<(u64, u8)>,
    generation: u64,

    // the external monitors, when DDC/CI is the backend, and the one on the focused output
    screens: Vec<Screen>,
    current: usize,

    // 0 to 100
    percent: u8,
}

struct Screen {
    monitor: Monitor,

    // none until the ddc thread read it
    reading: Option<Reading>,
    read: ReadState,
}

#[derive(PartialEq, Eq)]
enum ReadState {
    Needed,
    Pending,
    Done,
    Failed,
}

#[derive(PartialEq, Eq)]
enum Scan {
    Keep,
    Refresh,
    Invalidate,
}

impl Service for Brightness {
    fn new() -> Self {
        let backend = config::get().brightness_backend;
        let path = match backend {
            Backend::Ddc => None,
            Backend::Auto | Backend::Backlight => find(),
        };
        let mut brightness = Self {
            screens: match (&path, backend) {
                (None, Backend::Auto | Backend::Ddc) => screens(ddc::monitors(), &[], Scan::Keep),
                _ => Vec::new(),
            },
            path,
            ..Self::default()
        };

        brightness.update();

        brightness
    }

    fn interval() -> Duration {
        Duration::from_millis(500)
    }

    fn update(&mut self) -> bool {
        let Some(path) = &self.path else {
            return self.update_screens();
        };

        let current = read(path, "brightness");
        let highest = read(path, "max_brightness");

        if highest == 0 {
            return false;
        }

        let before = self.percent;

        self.percent = percent_of(current, highest);

        self.percent != before
    }

    const LISTENS: bool = true;

    fn listen() {
        if Self::read().path.is_some() {
            Self::listen_backlight();
        } else {
            Self::listen_ddc();
        }
    }
}

// Returns the next DDC rescan deadline, or `None` when uevent is healthy and not settling.
fn ddc_wait_deadline(up: bool, settling: bool, due: Instant) -> Option<Instant> {
    (!up || settling).then_some(due)
}

impl Brightness {
    fn refresh() {
        let mut service = Self::write();

        // a poll that found nothing new redraws nothing
        if !service.update() {
            service.quiet();
        }
    }

    fn listen_backlight() {
        let (send, recv) = mpsc::channel();
        let _resume = watch_resume(send.clone());
        let _subscription = uevent::subscribe("backlight", send);
        let mut up = false;

        loop {
            let message = if up {
                recv.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                recv.recv_timeout(Self::interval())
            };

            let refresh = match message {
                Ok(Message::Up) => {
                    up = true;
                    drain_uevents(&recv, &mut up);
                    true
                }
                Ok(Message::Announced) => {
                    drain_uevents(&recv, &mut up);
                    true
                }
                Ok(Message::Down) => {
                    up = false;
                    false
                }
                Err(RecvTimeoutError::Timeout) => true,
                Err(RecvTimeoutError::Disconnected) => {
                    up = false;
                    thread::sleep(Self::interval());
                    true
                }
            };

            if refresh {
                Self::refresh();
            }
        }
    }

    fn listen_ddc() {
        let (send, recv) = mpsc::channel();
        let _resume = watch_resume(send.clone());
        let _subscription = uevent::subscribe("drm", send);
        if WATCHED.set(()).is_ok() {
            compositor::watch_focus(focus_changed);
        }

        let mut up = false;
        let mut due = Instant::now() + RESCAN;
        let mut settling = false;
        Self::refresh();
        loop {
            let received = match ddc_wait_deadline(up, settling, due) {
                Some(deadline) => {
                    recv.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                }
                None => recv.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let scan = match received {
                Ok(message) => {
                    let mut scan = Scan::Refresh;
                    let was_up = up;
                    for event in std::iter::once(message).chain(recv.try_iter()) {
                        match event {
                            Message::Up => up = true,
                            Message::Down => up = false,
                            Message::Announced => scan = Scan::Invalidate,
                        }
                    }
                    // DRM can announce the connector before its DDC bus appears.
                    if scan == Scan::Invalidate {
                        settling = true;
                        due = Instant::now() + Duration::from_secs(1);
                    } else if was_up && !up {
                        due = Instant::now() + RESCAN;
                    }
                    scan
                }
                Err(RecvTimeoutError::Timeout) if up && !settling => Scan::Keep,
                Err(RecvTimeoutError::Timeout) => Scan::Refresh,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let monitors = ddc::monitors();
            let mut service = Self::write();
            let before = (service.present(), service.current, service.percent);
            service.rediscover(monitors, scan);
            service.update_screens();
            if before == (service.present(), service.current, service.percent) {
                service.quiet();
            }
            if Instant::now() >= due {
                settling = false;
                due = Instant::now() + RESCAN;
            }
        }
    }

    pub fn present(&self) -> bool {
        self.path.is_some() || self.screen().is_some_and(|screen| screen.reading.is_some())
    }

    // the level is a file the kernel keeps, not a monitor's remembered one
    pub fn backlight(&self) -> bool {
        self.path.is_some()
    }

    fn screen(&self) -> Option<&Screen> {
        self.screens.get(self.current)
    }

    // the monitor on the focused output, else the one before; asks the ddc thread for its level once
    fn update_screens(&mut self) -> bool {
        self.choose(
            compositor::focused_output().as_deref(),
            |bus, generation| {
                ddc::ask(bus, move |reading| {
                    let mut brightness = Brightness::write();

                    if brightness.learn(generation, bus, reading) {
                        brightness.update_screens();
                    } else {
                        brightness.quiet();
                    }
                });
            },
        )
    }

    fn rediscover(&mut self, monitors: Vec<Monitor>, scan: Scan) {
        self.generation = self.generation.wrapping_add(1);
        self.screens = screens(monitors, &self.screens, scan);
    }

    fn choose(&mut self, focused: Option<&str>, ask: impl FnOnce(u32, u64)) -> bool {
        let before = (self.current, self.percent);

        if let Some(focused) = focused
            && let Some(at) = self
                .screens
                .iter()
                .position(|screen| screen.monitor.connector == focused)
        {
            self.current = at;
        }

        self.current = self.current.min(self.screens.len().saturating_sub(1));

        if let Some(screen) = self.screens.get_mut(self.current)
            && screen.read == ReadState::Needed
        {
            screen.read = ReadState::Pending;
            ask(screen.monitor.bus, self.generation);
        }

        self.percent = self
            .screen()
            .and_then(|screen| screen.reading)
            .map_or(0, ddc::percent_of);

        before != (self.current, self.percent)
    }

    // the ddc thread's answer; a failed one is asked again when the monitors are looked for again
    fn learn(&mut self, generation: u64, bus: u32, reading: Option<Reading>) -> bool {
        if self.generation == generation
            && let Some(screen) = self
                .screens
                .iter_mut()
                .find(|screen| screen.monitor.bus == bus && screen.read == ReadState::Pending)
        {
            if let Some(reading) = reading {
                screen.read = ReadState::Done;
                screen.reading = Some(reading);
                return true;
            }
            screen.read = ReadState::Failed;
        }
        false
    }

    pub fn percent(&self) -> u8 {
        self.pending.map_or(self.percent, |(_, target)| target)
    }

    pub fn set(percent: u8) {
        Self::write().apply(percent);
    }

    fn apply(&mut self, percent: u8) {
        if let Some(path) = self.path.clone() {
            let generation = self.queue(percent);
            worker::run_latest(BACKLIGHT, move || {
                write_level(&path, percent);
                let mut brightness = Self::write();
                if brightness.complete(generation) {
                    brightness.update();
                } else {
                    brightness.quiet();
                }
            });
        } else {
            if let Some(screen) = self.screens.get_mut(self.current)
                && let Some(reading) = &mut screen.reading
            {
                // A refresh queued before this write must not undo it.
                screen.read = ReadState::Done;
                reading.current = ddc::value_of(percent, reading.max);
                ddc::set(screen.monitor.bus, percent, reading.max);
            }
            self.update_screens();
        }
    }

    fn queue(&mut self, percent: u8) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.pending = Some((self.generation, percent.clamp(1, 100)));
        self.generation
    }

    fn complete(&mut self, generation: u64) -> bool {
        if self.pending.is_some_and(|(id, _)| id == generation) {
            self.pending = None;
            return true;
        }
        false
    }
}

fn drain_uevents(recv: &Receiver<Message>, up: &mut bool) {
    while let Ok(message) = recv.try_recv() {
        match message {
            Message::Up => *up = true,
            Message::Down => *up = false,
            Message::Announced => {}
        }
    }
}

const BACKLIGHT: Key = Key("backlight");

// the monitors found, with what is already known of those that were there
fn screens(monitors: Vec<Monitor>, known: &[Screen], scan: Scan) -> Vec<Screen> {
    let known = if scan == Scan::Invalidate { &[] } else { known };
    monitors
        .into_iter()
        .map(|monitor| {
            let previous = known.iter().find(|screen| screen.monitor == monitor);
            let reading = previous.and_then(|screen| screen.reading);
            let read = if scan == Scan::Keep
                && previous
                    .is_some_and(|screen| screen.read == ReadState::Done && reading.is_some())
            {
                ReadState::Done
            } else {
                ReadState::Needed
            };
            Screen {
                reading,
                read,
                monitor,
            }
        })
        .collect()
}

/// What `kanade brightness` asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Set(u8),
    Up,
    Down,
    Status,
}

const STEP: u8 = 5;

impl Request {
    fn target(self, now: u8) -> Option<u8> {
        match self {
            Self::Status => None,
            Self::Set(percent) => Some(percent),
            Self::Up => Some(now.saturating_add(STEP).min(100)),
            Self::Down => Some(now.saturating_sub(STEP).max(1)),
        }
    }

    pub fn parse(arguments: &[&str]) -> Option<Request> {
        match arguments {
            ["set", percent] => percent
                .parse()
                .ok()
                .filter(|percent| (1..=100).contains(percent))
                .map(Request::Set),
            ["up"] => Some(Request::Up),
            ["down"] => Some(Request::Down),
            ["status"] => Some(Request::Status),
            _ => None,
        }
    }
}

// `kanade brightness`: the level of the backlight, or of the monitor on the focused output
pub fn request(request: Request) -> Result<String, String> {
    let mut brightness = Brightness::write();
    if !brightness.present() {
        brightness.quiet();
        return Err(String::from("there is no brightness to set"));
    }
    let now = brightness.percent();
    let Some(want) = request.target(now) else {
        brightness.quiet();
        return Ok(format!("{now}%"));
    };
    brightness.apply(want);
    Ok(format!("{want}%"))
}

fn write_level(path: &Path, percent: u8) {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return;
    };

    let highest = read(path, "max_brightness");

    // never 0, a black screen is hard to undo without seeing it
    let percent = u64::from(percent.clamp(1, 100));

    let level = level_of(percent, highest) as u32;

    let arguments = [
        Argument::from("backlight"),
        Argument::from(name),
        Argument::from(level),
    ];

    Bus::system().call(LOGIND, SESSION_PATH, SESSION, "SetBrightness", &arguments);
}

/*
 * `current` of `highest` as a percent, rounded as `write_level` rounds the other way, so a percent
 * set reads back as itself, not one lower, whatever the backlight's range
 */
fn level_of(percent: u64, highest: u64) -> u64 {
    // and never level 0, on a backlight of few steps too
    ((highest * percent + 50) / 100).max(1)
}

pub fn percent_of(current: u64, highest: u64) -> u8 {
    ((current * 100 + highest / 2) / highest).min(100) as u8
}

// the first backlight the kernel lists, a laptop usually has exactly one
fn find() -> Option<PathBuf> {
    let mut entries = fs::read_dir(BACKLIGHTS).ok()?.flatten();

    let first = entries.next()?;

    Some(first.path())
}

fn read(folder: &Path, name: &str) -> u64 {
    let text = fs::read_to_string(folder.join(name)).unwrap_or_default();

    text.trim().parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_steps_survive_stale_polls_and_earlier_writes() {
        let mut brightness = Brightness {
            percent: 50,
            ..Default::default()
        };
        let mut writes = Vec::new();
        for expected in [55, 60, 65] {
            let target = Request::Up.target(brightness.percent()).unwrap();
            writes.push(brightness.queue(target));
            assert_eq!(brightness.percent(), expected);
        }
        brightness.percent = 55;
        assert!(!brightness.complete(writes[0]));
        assert_eq!(brightness.percent(), 65);
        assert!(brightness.complete(writes[2]));
        // A failed final write exposes the actual level again.
        assert_eq!(brightness.percent(), 55);
    }

    fn monitor() -> Monitor {
        Monitor {
            connector: "DP-1".into(),
            bus: 7,
        }
    }

    fn reading(current: u16) -> Option<Reading> {
        Some(Reading { current, max: 100 })
    }

    fn discover(brightness: &mut Brightness, scan: Scan) -> u64 {
        brightness.rediscover(vec![monitor()], scan);
        let mut request = None;
        brightness.choose(None, |bus, generation| {
            assert_eq!(bus, 7);
            request = Some(generation);
        });
        request.unwrap()
    }

    #[test]
    fn reconnect_on_same_bus_rejects_old_reply() {
        let mut brightness = Brightness::default();
        let old = discover(&mut brightness, Scan::Invalidate);
        brightness.rediscover(vec![], Scan::Invalidate);
        assert!(!brightness.present());
        let new = discover(&mut brightness, Scan::Invalidate);
        assert!(brightness.learn(new, 7, reading(36)));
        assert!(!brightness.learn(old, 7, reading(90)));
        brightness.choose(None, |_, _| panic!("already read"));
        assert_eq!(brightness.percent(), 36);
    }

    #[test]
    fn fallback_keeps_reading_until_a_refresh_succeeds() {
        let mut brightness = Brightness::default();
        let first = discover(&mut brightness, Scan::Refresh);
        assert!(brightness.learn(first, 7, reading(50)));
        let poll = discover(&mut brightness, Scan::Refresh);
        assert!(brightness.present());
        assert_eq!(brightness.percent(), 50);
        assert!(!brightness.learn(poll, 7, None));
        brightness.choose(None, |_, _| panic!("retry waits for next scan"));
        assert!(brightness.present());
        assert_eq!(brightness.percent(), 50);
        let retry = discover(&mut brightness, Scan::Refresh);
        assert!(brightness.learn(retry, 7, reading(65)));
        brightness.choose(None, |_, _| panic!("already read"));
        assert_eq!(brightness.percent(), 65);
    }

    #[test]
    fn a_failed_refresh_is_retried_even_after_uevents_return() {
        let mut brightness = Brightness::default();
        let first = discover(&mut brightness, Scan::Keep);
        assert!(brightness.learn(first, 7, reading(50)));
        let refresh = discover(&mut brightness, Scan::Refresh);
        assert!(!brightness.learn(refresh, 7, None));
        brightness.choose(None, |_, _| panic!("wait for rescan"));
        let retry = discover(&mut brightness, Scan::Keep);
        assert_eq!(brightness.percent(), 50);
        assert!(brightness.learn(retry, 7, reading(60)));
        brightness.choose(None, |_, _| panic!("already read"));
        assert_eq!(brightness.percent(), 60);
    }

    #[test]
    fn wake_rereads_unchanged_connector_and_bus() {
        let mut brightness = Brightness::default();
        let first = discover(&mut brightness, Scan::Invalidate);
        assert!(brightness.learn(first, 7, reading(50)));
        brightness.rediscover(vec![monitor()], Scan::Keep);
        brightness.choose(None, |_, _| panic!("ordinary scan keeps the reading"));
        assert_eq!(brightness.percent(), 50);
        assert!(resume_message(&[Value::Bool(true)]).is_none());
        assert!(matches!(
            resume_message(&[Value::Bool(false)]),
            Some(Message::Announced)
        ));
        let wake = discover(&mut brightness, Scan::Invalidate);
        assert!(!brightness.present());
        assert!(brightness.learn(wake, 7, reading(72)));
        brightness.choose(None, |_, _| panic!("already read"));
        assert_eq!(brightness.percent(), 72);
    }

    #[test]
    fn ddc_rescan_parks_when_uevent_is_up_and_not_settling() {
        let due = Instant::now() + RESCAN;
        assert_eq!(ddc_wait_deadline(true, false, due), None);
        assert_eq!(ddc_wait_deadline(true, true, due), Some(due));
        assert_eq!(ddc_wait_deadline(false, false, due), Some(due));
        assert_eq!(ddc_wait_deadline(false, true, due), Some(due));
    }
}
