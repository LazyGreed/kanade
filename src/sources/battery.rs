//! Low and critical battery: one Persistent Activity while the battery drains to
//! `battery.low`, shown amber with its number. At `battery.critical` it turns Critical, red, and
//! preempts an open Surface, and `battery.critical_action`, unless none, counts down through the
//! session Module as a restart does, so Cancel stops it. Charging withdraws it and cancels the
//! countdown.
//!
//! The kernel's power supply files have no subscription, so this reads them every 5 s, and every
//! second for a while after the kernel announces a charger going in or out (`wake`), as the status
//! may settle after the announcement. A read that changes nothing the island shows posts nothing.
//!
//! Controls gets time left from UPower on changes and every 30 s. When time to empty is
//! missing, use the current discharge rate without changing the low battery thresholds.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kanade_runtime::{MutexExt, service::Service};

use super::charge_limit::ChargeLimit;
use super::notifications;
use super::osd::UPOWER;
use super::session;
use crate::backoff::Backoff;
use crate::bus::{Argument, Bus, Value};
use crate::config::{self, CriticalAction};
use crate::hooks::{self, Event};
use crate::island::activity::{
    Activity, Charge, Detail, Ending, Id, Interrupt, Kind, Lifetime, Priority, Scope,
};
use crate::island::service::IslandService;
use crate::reactor::{self, Next};
use crate::{modules, supervise};

// Poll every 1 s while a change settles, every 2 s with a battery present so charger changes
// show promptly without a dedicated thread, and every 5 s on machines with no battery.
const POLL_SETTLE: Duration = Duration::from_secs(1);
const SETTLE_WINDOW: Duration = Duration::from_secs(6);
const POLL_BATTERY: Duration = Duration::from_secs(2);
const POLL_NO_BATTERY: Duration = Duration::from_secs(5);

const POWER_SUPPLIES: &str = "/sys/class/power_supply";

// the battery as Rest shows it, `rest.battery`; written only by `follow`, none without a battery
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BatteryLevel {
    pub percent: Option<u8>,
    pub charging: bool,
    pub draining: bool,
}

impl BatteryLevel {
    // whether the machine has a battery now: a desktop's Rest has none to show, a hot-plugged one shows
    pub fn present(self) -> bool {
        self.percent.is_some()
    }

    pub fn draining_percent(self) -> Option<u8> {
        self.percent.filter(|_| self.draining)
    }
}

impl From<Reading> for BatteryLevel {
    fn from(reading: Reading) -> Self {
        BatteryLevel {
            percent: reading.present.then_some(reading.percent).flatten(),
            charging: reading.charging,
            draining: reading.draining,
        }
    }
}

impl Service for BatteryLevel {
    // read as it is first asked, so Rest knows at its first frame whether there is a battery
    fn new() -> Self {
        Reading::read().into()
    }

    fn listen() {}
}

// whether the charger was in as the watcher last saw, none before it saw anything
static PLUGGED: Mutex<Option<bool>> = Mutex::new(None);

/*
 * a watcher of `BatteryLevel`: the charger going in or out fires its hook. What it first
 * sees is a baseline, and a machine without a battery has no charger to tell of
 */
pub fn follow_charger_hook() {
    let level = *BatteryLevel::read();

    if !level.present() {
        return;
    }

    let before = PLUGGED.locked().replace(level.charging);

    if before.is_some_and(|before| before != level.charging) {
        hooks::fire_with(
            Event::Charger,
            if level.charging {
                "plugged"
            } else {
                "unplugged"
            },
        );
    }
}

// UPower's device for the machine's batteries as one, the one a desktop environment shows
const DISPLAY: &str = "/org/freedesktop/UPower/devices/DisplayDevice";

// how often the estimate is asked again while the reading stays as it is
const ESTIMATE: Duration = Duration::from_secs(30);

fn minutes(seconds: f64) -> Option<u32> {
    let minutes = seconds / 60.0;
    (1.0..=f64::from(u32::MAX))
        .contains(&minutes)
        .then_some(minutes as u32)
}

fn discharge(properties: &Value) -> Option<u32> {
    let seconds = properties.get("TimeToEmpty").number();
    if seconds > 0.0 {
        return minutes(seconds);
    }
    // UPower reports EnergyRate as a magnitude in both directions. State 2 is discharging.
    let watts = properties.get("EnergyRate").number();
    if properties.get("State").number() != 2.0 || watts <= 0.0 {
        return None;
    }
    minutes(properties.get("Energy").number() * 3600.0 / watts)
}

// Whole minutes on battery power or until full while charging
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Remaining {
    // no known status or discharge estimate
    #[default]
    Unknown,
    Empty(u32),
    Full(u32),
    Charged,
    Charging,
    PluggedIn,
}

impl Remaining {
    fn estimate(reading: Reading) -> Remaining {
        if !reading.present {
            return Remaining::Unknown;
        }

        const DEVICE: &str = "org.freedesktop.UPower.Device";
        match reading.state {
            Remaining::Charging => {
                let seconds = Bus::system().property(UPOWER, DISPLAY, DEVICE, "TimeToFull");
                minutes(seconds.number()).map_or(Remaining::Charging, Remaining::Full)
            }
            _ if reading.draining => {
                let properties = Bus::system().call(
                    UPOWER,
                    DISPLAY,
                    "org.freedesktop.DBus.Properties",
                    "GetAll",
                    &[Argument::from(DEVICE)],
                );
                discharge(&properties).map_or(Remaining::Unknown, Remaining::Empty)
            }
            state => state,
        }
    }

    // like "2 h 5 min left" or "45 min to full", none while unknown
    pub fn said(self) -> Option<String> {
        let (minutes, then) = match self {
            Remaining::Unknown => return None,
            Remaining::Charged => return Some("Full".into()),
            Remaining::Charging => return Some("Charging".into()),
            Remaining::PluggedIn => return Some("Plugged in".into()),
            Remaining::Empty(minutes) => (minutes, "left"),
            Remaining::Full(minutes) => (minutes, "to full"),
        };

        Some(match minutes {
            60.. => format!("{} h {} min {then}", minutes / 60, minutes % 60),
            _ => format!("{minutes} min {then}"),
        })
    }
}

impl Service for Remaining {
    fn new() -> Self {
        Remaining::default()
    }

    fn listen() {}
}

// the battery as last read
#[derive(Debug, Clone, Copy, PartialEq)]
struct Reading {
    // false without a battery, as on a desktop
    present: bool,

    // none while the kernel gives no number, which is never low nor critical
    percent: Option<u8>,

    // on battery power; false without a battery, or plugged in, charging or not
    draining: bool,

    // plugged in, as Rest shows it; `Not charging` is plugged in, usually because it is full
    charging: bool,
    state: Remaining,
}

impl Reading {
    // the machine's batteries, as one
    fn read() -> Reading {
        let cells: Vec<Cell> = batteries().iter().map(|path| Cell::read(path)).collect();

        Reading::of(&cells)
    }

    /*
     * several batteries, as some laptops have, weigh by their energy, as UPower does, else average.
     * Only `Discharging` drains: `Unknown` or nothing is what a battery says when it cannot tell,
     * and a guess must not power the machine off
     */
    fn of(cells: &[Cell]) -> Reading {
        let draining = cells.iter().any(|cell| cell.status == "Discharging");
        let charging = !draining
            && cells
                .iter()
                .any(|cell| matches!(cell.status.as_str(), "Charging" | "Full" | "Not charging"));

        let energy = cells
            .iter()
            .map(|cell| cell.energy)
            .collect::<Option<Vec<_>>>();
        let percent = match energy {
            Some(energy) if !energy.is_empty() => {
                let (now, full) = energy
                    .iter()
                    .fold((0, 0), |(now, full), cell| (now + cell.0, full + cell.1));

                (full > 0).then(|| (now * 100 / full).min(100) as u8)
            }
            _ => {
                let capacity = cells
                    .iter()
                    .map(|cell| cell.capacity)
                    .collect::<Option<Vec<_>>>();

                capacity
                    .filter(|capacity| !capacity.is_empty())
                    .map(|capacity| {
                        let sum: u32 = capacity.iter().map(|&percent| u32::from(percent)).sum();
                        (sum / capacity.len() as u32).min(100) as u8
                    })
            }
        };

        Reading {
            present: !cells.is_empty(),
            percent,
            draining,
            charging,
            state: if !charging {
                Remaining::Unknown
            } else if cells.iter().all(|cell| cell.status == "Full") {
                Remaining::Charged
            } else if cells.iter().any(|cell| cell.status == "Charging") {
                Remaining::Charging
            } else {
                Remaining::PluggedIn
            },
        }
    }
}

// one battery as the kernel gives it
#[derive(Debug, Clone, PartialEq)]
struct Cell {
    status: String,
    capacity: Option<u8>,

    // now and full, in µWh or µAh as the battery counts
    energy: Option<(u64, u64)>,
}

impl Cell {
    fn read(path: &Path) -> Cell {
        let number = |name: &str| supply(path, name).parse::<u64>().ok();
        let pair = |now: &str, full: &str| number(now).zip(number(full));

        Cell {
            status: supply(path, "status"),
            capacity: supply(path, "capacity").parse().ok(),
            energy: pair("energy_now", "energy_full").or_else(|| pair("charge_now", "charge_full")),
        }
    }
}

// at or below, the battery shows amber, and at or below `critical` red, preempting
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Thresholds {
    low: u8,
    critical: u8,
}

impl Thresholds {
    fn configured() -> Thresholds {
        let battery = config::get().battery;
        let percent = |value: u32| u8::try_from(value).unwrap_or(u8::MAX);

        Thresholds {
            low: percent(battery.low),
            critical: percent(battery.critical()),
        }
    }
}

/*
 * what the island shows for `now`, given what it shows. Once shown, the charge stays shown, and
 * once critical stays critical, until the charger goes in: a reading that wobbles one percent up
 * at the threshold neither withdraws nor de-escalates it
 */
fn charge(shown: Option<Charge>, now: Reading, at: Thresholds) -> Option<Charge> {
    if !now.draining {
        return None;
    }

    // a battery that gives no number keeps what shows
    let Some(percent) = now.percent else {
        return shown;
    };

    let critical = percent <= at.critical || shown.is_some_and(|charge| charge.critical);

    (critical || percent <= at.low || shown.is_some()).then_some(Charge { percent, critical })
}

#[derive(Debug, PartialEq, Eq)]
enum Reminder {
    Low(u8),
    Charged(u8),
}

fn charge_target(limit: &ChargeLimit) -> u8 {
    limit
        .end
        .filter(|&end| limit.enabled && (1..100).contains(&end))
        .unwrap_or(100)
}

// Start disarmed inside either margin, even after a restart. A cable change alone
// never rearms a reminder. A changed threshold needs a fresh baseline of its own.
#[derive(Default)]
struct Reminders {
    low: Option<u8>,
    charged: Option<u8>,
}

impl Reminders {
    fn next(&mut self, reading: Reading, low: u8, target: u8) -> Option<Reminder> {
        const MARGIN: u8 = 3;
        let Some(percent) = reading.percent.filter(|_| reading.present) else {
            *self = Self::default();
            return None;
        };

        if percent.saturating_sub(low) >= MARGIN {
            self.low = Some(low);
        } else if self.low != Some(low) {
            self.low = None;
        }
        if target.saturating_sub(percent) >= MARGIN {
            self.charged = Some(target);
        } else if self.charged != Some(target) {
            self.charged = None;
        }

        if percent <= low && self.low.take().is_some() && reading.draining {
            return Some(Reminder::Low(percent));
        }
        if percent >= target && self.charged.take().is_some() && reading.charging {
            return Some(Reminder::Charged(percent));
        }
        None
    }
}

impl Reminder {
    fn notify(self) {
        let (summary, body) = match self {
            Self::Low(percent) => (
                "Low battery",
                format!("{percent}% remaining. Plug in your charger."),
            ),
            Self::Charged(percent) => (
                "Battery charged",
                format!("{percent}% charged. You can unplug your charger."),
            ),
        };

        // A slow notification daemon must not delay the critical countdown.
        reactor::spawn_blocking(move || {
            Bus::session().call(
                notifications::NAME,
                "/org/freedesktop/Notifications",
                notifications::NAME,
                "Notify",
                &[
                    Argument::from("Kanade"),
                    Argument::Unsigned(0),
                    Argument::from(""),
                    Argument::from(summary),
                    Argument::from(body),
                    Argument::TextList(Vec::new()),
                    Argument::Map(
                        [("category".into(), Argument::from("device.battery"))].into(),
                    ),
                    Argument::Int(-1),
                ],
            );
        });
    }
}

// what the critical battery asks of the session Module, with the percent it reads
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    CountDown(Ending, u8),
    Cancel(u64),
}

// a countdown the session refused is asked again after this, doubled each time up to `LONGEST`
const SOONEST: Duration = Duration::from_secs(5);
const LONGEST: Duration = Duration::from_secs(60);

/*
 * counts down once each time the battery turns critical while draining: Cancel, or a countdown that
 * ran out and woke on battery, does not start another until a charger has gone in, which also
 * cancels one counting. One the session refused is asked again, ever less often
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Guard {
    armed: bool,

    // the countdown it started, by serial, while it may still be counting
    counting: Option<u64>,

    // after a refusal: when to ask again
    again: Option<Instant>,
    backoff: Backoff,
}

impl Guard {
    fn new() -> Guard {
        Guard {
            armed: true,
            counting: None,
            again: None,
            backoff: Backoff::new(SOONEST, LONGEST),
        }
    }

    // what to ask after a reading at `now`; `critical` as the island shows it, so it is sticky too
    fn next(
        &mut self,
        draining: bool,
        critical: Option<Charge>,
        end: Option<Ending>,
        now: Instant,
    ) -> Option<Ask> {
        if !draining {
            self.armed = true;
            self.again = None;
            self.backoff.reset();
            return self.counting.take().map(Ask::Cancel);
        }

        let due = self.again.is_none_or(|at| at <= now);
        let charge = critical.filter(|_| self.armed && due)?;
        let end = end?;
        self.armed = false;

        Some(Ask::CountDown(end, charge.percent))
    }

    fn started(&mut self, serial: u64) {
        self.counting = Some(serial);
        self.again = None;
        self.backoff.reset();
    }

    // the session refused the countdown asked at `now`: asked again later
    fn refused(&mut self, now: Instant) {
        self.armed = true;
        self.again = Some(now + self.backoff.failed());
    }

    // a countdown not asked after all, asked again at the next reading
    fn retry(&mut self) {
        self.armed = true;
    }
}

fn ending(action: CriticalAction) -> Option<Ending> {
    match action {
        CriticalAction::None => None,
        CriticalAction::Suspend => Some(Ending::Suspend),
        CriticalAction::Hibernate => Some(Ending::Hibernate),
        CriticalAction::PowerOff => Some(Ending::PowerOff),
    }
}

// asks the session Module, which owns countdowns; a refusal shows on the island from there
fn ask(guard: &mut Guard, ask: Ask) {
    match ask {
        Ask::Cancel(serial) => session::cancel(serial),
        Ask::CountDown(_, _) if !modules::on("session") => {
            eprintln!(
                "kanade: battery: battery.critical_action needs the session Module, which is off"
            );
        }
        // a battery critical as Kanade starts, read before the session thread is
        Ask::CountDown(_, _) if !session::started() => guard.retry(),
        Ask::CountDown(end, percent) => match session::count_down(end, percent) {
            Ok(serial) => guard.started(serial),
            Err(why) => {
                eprintln!("kanade: battery: cannot count down, asking again: {why}");
                guard.refused(Instant::now());
            }
        },
    }
}

// the supplies that power the machine: not its AC adapter, nor a mouse's or headset's battery
fn batteries() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(POWER_SUPPLIES) else {
        return Vec::new();
    };

    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| supply(path, "type") == "Battery" && supply(path, "scope") != "Device")
        .collect()
}

fn supply(path: &Path, name: &str) -> String {
    let text = fs::read_to_string(path.join(name)).unwrap_or_default();

    text.trim().to_owned()
}

fn activity(charge: Charge) -> Activity {
    // Ongoing, so it becomes a Satellite beside a higher primary rather than nag over it
    let (priority, interrupt) = if charge.critical {
        (Priority::Critical, Interrupt::Preempt)
    } else {
        (Priority::Ongoing, Interrupt::None)
    };

    Activity::new(
        id(),
        priority,
        Lifetime::Persistent,
        Scope::Global,
        interrupt,
    )
    .expect("a Persistent that does not auto-expand is valid")
    .with_detail(Detail::Battery(charge))
}

// one, so escalating to critical replaces the low one
fn id() -> Id {
    Id::new(Kind::Battery, "battery")
}

// Runs on the shared timer reactor; UPower D-Bus estimates are dispatched to the blocking pool.
pub fn follow() {
    let mut shown = None;
    let mut last = None;
    let mut estimated: Option<Instant> = None;
    let mut settling = Instant::now() + SETTLE_WINDOW;
    let mut guard = Guard::new();
    let mut reminders = Reminders::default();
    let estimating = Arc::new(AtomicBool::new(false));

    let _handle = reactor::schedule("battery", Next::At(Instant::now()), move || {
        let reading = Reading::read();
        let thresholds = Thresholds::configured();
        let next = charge(shown, reading, thresholds);
        let target = charge_target(&ChargeLimit::read());
        if let Some(reminder) = reminders.next(reading, thresholds.low, target)
            && modules::on("notifications")
        {
            reminder.notify();
        }

        if next != shown {
            let now = Instant::now();
            let mut island = IslandService::write();

            match next {
                Some(charge) => island.post(activity(charge), now),
                None => island.withdraw(&id(), now),
            }
        }

        let critical = next.filter(|charge| charge.critical);
        let end = ending(config::get().battery.critical_action);

        if let Some(next) = guard.next(reading.draining, critical, end, Instant::now()) {
            ask(&mut guard, next);
        }

        let busy = last != Some(reading);
        if busy {
            *BatteryLevel::write() = reading.into();
            settling = Instant::now() + SETTLE_WINDOW;
        }

        if (busy || estimated.is_none_or(|at| at.elapsed() >= ESTIMATE))
            && estimating
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            estimated = Some(Instant::now());
            let flag = Arc::clone(&estimating);
            reactor::spawn_blocking(move || {
                struct ResetOnDrop(Arc<AtomicBool>);
                impl Drop for ResetOnDrop {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::Release);
                    }
                }
                let _reset = ResetOnDrop(flag);

                let estimate = Remaining::estimate(reading);
                let mut remaining = Remaining::write();

                if *remaining == estimate {
                    remaining.quiet();
                } else {
                    *remaining = estimate;
                }
            });
        }

        shown = next;
        last = Some(reading);

        let now = Instant::now();
        let delay = if now < settling {
            POLL_SETTLE
        } else if reading.present {
            POLL_BATTERY
        } else {
            POLL_NO_BATTERY
        };
        Next::After(delay)
    });

    supervise::handoff();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discharge_prefers_upower_then_uses_remaining_wh_and_draw_in_watts() {
        let estimate = |time, state, rate| {
            discharge(&Value::Map(
                [
                    ("TimeToEmpty".into(), Value::Number(time)),
                    ("State".into(), Value::Number(state)),
                    ("Energy".into(), Value::Number(24.0)),
                    ("EnergyRate".into(), Value::Number(rate)),
                ]
                .into(),
            ))
        };
        assert_eq!(estimate(5400.0, 2.0, 12.0), Some(90));
        assert_eq!(estimate(30.0, 2.0, 12.0), None);
        assert_eq!(estimate(0.0, 2.0, 12.0), Some(120));
        assert_eq!(estimate(0.0, 1.0, 12.0), None);
        for rate in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(estimate(0.0, 2.0, rate), None);
        }
        assert_eq!(discharge(&Value::Nothing), None);
    }

    const AT: Thresholds = Thresholds {
        low: 20,
        critical: 10,
    };

    fn draining(percent: u8) -> Reading {
        Reading {
            present: true,
            percent: Some(percent),
            draining: true,
            charging: false,
            state: Remaining::Unknown,
        }
    }

    fn plugged(percent: u8) -> Reading {
        Reading {
            draining: false,
            charging: true,
            state: Remaining::Charging,
            ..draining(percent)
        }
    }

    #[test]
    fn reminders_ignore_startup_reconnect_and_threshold_wobble() {
        let mut reminders = Reminders::default();
        let mut next = |reading| reminders.next(reading, 20, 80);
        assert_eq!(next(draining(20)), None);
        assert_eq!(next(plugged(23)), None);
        assert_eq!(next(draining(19)), Some(Reminder::Low(19)));
        assert_eq!(next(plugged(21)), None);
        assert_eq!(next(draining(20)), None);
        assert_eq!(next(plugged(80)), Some(Reminder::Charged(80)));
        assert_eq!(next(draining(78)), None);
        assert_eq!(next(plugged(80)), None);
        assert_eq!(next(draining(77)), None);
        assert_eq!(next(plugged(81)), Some(Reminder::Charged(81)));
        assert_eq!(next(draining(20)), Some(Reminder::Low(20)));
    }

    #[test]
    fn wrong_direction_missing_samples_and_new_limits_do_not_trigger_reminders() {
        let mut reminders = Reminders::default();
        let mut next = |reading, cap| reminders.next(reading, 20, cap);
        assert_eq!(next(plugged(100), 100), None);
        assert_eq!(next(plugged(20), 100), None);
        assert_eq!(next(draining(20), 100), None);
        assert_eq!(next(draining(100), 100), None);
        assert_eq!(next(plugged(100), 100), None);
        assert_eq!(next(plugged(75), 100), None);
        assert_eq!(next(plugged(80), 80), None);
        assert_eq!(
            next(
                Reading {
                    percent: None,
                    ..draining(50)
                },
                80
            ),
            None
        );
        assert_eq!(next(draining(19), 80), None);
        assert_eq!(next(plugged(90), 100), None);
        assert_eq!(next(plugged(100), 100), Some(Reminder::Charged(100)));
    }

    #[test]
    fn only_enabled_known_caps_replace_full_charge() {
        let mut limit = ChargeLimit {
            end: Some(80),
            ..ChargeLimit::default()
        };
        assert_eq!(charge_target(&limit), 100);
        limit.enabled = true;
        assert_eq!(charge_target(&limit), 80);
        limit.end = None;
        assert_eq!(charge_target(&limit), 100);
    }

    fn shown(percent: u8, critical: bool) -> Option<Charge> {
        Some(Charge { percent, critical })
    }

    #[test]
    fn the_battery_shows_at_its_thresholds_and_holds_until_charging() {
        assert_eq!(charge(None, draining(21), AT), None);
        assert_eq!(charge(None, draining(20), AT), shown(20, false));
        assert_eq!(charge(None, draining(10), AT), shown(10, true));

        // a wobble up past a threshold neither withdraws nor de-escalates
        assert_eq!(charge(shown(20, false), draining(21), AT), shown(21, false));
        assert_eq!(charge(shown(10, true), draining(11), AT), shown(11, true));

        // a charger withdraws it, at any percent
        let plugged = Reading {
            draining: false,
            ..draining(5)
        };
        assert_eq!(charge(shown(5, true), plugged, AT), None);
    }

    fn cell(status: &str, capacity: Option<u8>, energy: Option<(u64, u64)>) -> Cell {
        Cell {
            status: status.to_owned(),
            capacity,
            energy,
        }
    }

    // an unreadable or unsure battery must never power the machine off
    #[test]
    fn a_battery_that_cannot_tell_is_never_critical() {
        let unread = Reading::of(&[cell("Discharging", None, None)]);
        assert_eq!(unread.percent, None);
        assert_eq!(charge(None, unread, AT), None);
        assert_eq!(charge(shown(15, false), unread, AT), shown(15, false));

        let unsure = Reading::of(&[cell("Unknown", Some(3), None)]);
        assert!(!unsure.draining);
        assert_eq!(charge(None, unsure, AT), None);
    }

    #[test]
    fn plugged_in_status_distinguishes_full_charging_and_held() {
        for (status, label) in [
            ("Full", "Full"),
            ("Charging", "Charging"),
            ("Not charging", "Plugged in"),
        ] {
            let reading = Reading::of(&[cell(status, Some(95), None)]);
            assert!(reading.charging);
            assert_eq!(reading.state.said().as_deref(), Some(label));
        }
    }

    #[test]
    fn battery_automation_requires_confirmed_discharge() {
        let unknown = BatteryLevel::from(Reading::of(&[cell("Unknown", Some(3), None)]));
        assert_eq!(unknown.percent, Some(3));
        assert!(!unknown.charging);
        assert_eq!(unknown.draining_percent(), None);
        assert_eq!(BatteryLevel::from(draining(3)).draining_percent(), Some(3));
        assert_eq!(BatteryLevel::from(plugged(3)).draining_percent(), None);
    }

    #[test]
    fn several_batteries_weigh_by_energy() {
        let both = Reading::of(&[
            cell("Discharging", Some(5), Some((1, 20))),
            cell("Unknown", Some(90), Some((72, 80))),
        ]);

        assert_eq!(both.percent, Some(73));
        assert!(both.draining);
        assert_eq!(charge(None, both, AT), None);

        let none = Reading::of(&[]);
        assert!(!none.present && none.percent.is_none() && !none.draining);
    }

    #[test]
    fn a_critical_battery_counts_down_once_until_a_charger_goes_in() {
        let end = Some(Ending::Suspend);
        let now = Instant::now();
        let mut guard = Guard::new();

        assert_eq!(guard.next(true, None, end, now), None);
        assert_eq!(
            guard.next(true, shown(5, true), end, now),
            Some(Ask::CountDown(Ending::Suspend, 5))
        );
        guard.started(7);

        // Cancel, or waking on battery after it ran out, starts no other
        assert_eq!(guard.next(true, shown(5, true), end, now), None);

        // a charger cancels it and re-arms
        assert_eq!(guard.next(false, None, end, now), Some(Ask::Cancel(7)));
        assert_eq!(guard.next(false, None, end, now), None);
        assert_eq!(
            guard.next(true, shown(5, true), end, now),
            Some(Ask::CountDown(Ending::Suspend, 5))
        );
    }

    #[test]
    fn no_action_counts_nothing_down_and_stays_armed() {
        let now = Instant::now();
        let mut guard = Guard::new();

        assert_eq!(guard.next(true, shown(5, true), None, now), None);
        assert_eq!(
            guard.next(true, shown(5, true), Some(Ending::Hibernate), now),
            Some(Ask::CountDown(Ending::Hibernate, 5))
        );
    }

    // a countdown the session refused is asked again, ever less often, until one starts
    #[test]
    fn a_refused_countdown_is_asked_again() {
        let end = Some(Ending::PowerOff);
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut guard = Guard::new();

        assert_eq!(
            guard.next(true, shown(5, true), end, at(0)),
            Some(Ask::CountDown(Ending::PowerOff, 5))
        );
        guard.refused(at(0));

        assert_eq!(guard.next(true, shown(5, true), end, at(4)), None);
        assert_eq!(
            guard.next(true, shown(5, true), end, at(5)),
            Some(Ask::CountDown(Ending::PowerOff, 5))
        );
        guard.refused(at(5));

        // the wait doubles
        assert_eq!(guard.next(true, shown(5, true), end, at(14)), None);
        assert_eq!(
            guard.next(true, shown(5, true), end, at(15)),
            Some(Ask::CountDown(Ending::PowerOff, 5))
        );
        guard.started(3);

        // started, it counts down once as before
        assert_eq!(guard.next(true, shown(5, true), end, at(100)), None);
        assert_eq!(guard.next(false, None, end, at(101)), Some(Ask::Cancel(3)));
    }
}
