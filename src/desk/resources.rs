//! One sampler for all outputs. Read procfs only while a resource face is enabled.
use std::{
    collections::BTreeMap,
    fs,
    sync::{Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};

use kanade_runtime::{
    Monitors, MutexExt,
    service::{self, Service},
};

use crate::config;
use crate::sources::windows::{App, Windows};

static WAKE_STATE: Mutex<u64> = Mutex::new(0);
static WAKE_SIGNAL: Condvar = Condvar::new();
static WATCHING: OnceLock<()> = OnceLock::new();

fn notify() {
    let mut generation = WAKE_STATE.locked();
    *generation = generation.wrapping_add(1);
    WAKE_SIGNAL.notify_all();
}

fn watch_changes() {
    WATCHING.get_or_init(|| {
        service::watch::<config::Reloads>(notify);
        service::watch::<Monitors>(notify);
    });
}

fn enabled() -> bool {
    Monitors::read()
        .all()
        .iter()
        .any(|m| config::on(&m.name).desk_resources)
}

fn park_until_change(generation: u64) {
    let mut guard = WAKE_STATE.locked();
    while *guard == generation {
        guard = WAKE_SIGNAL
            .wait(guard)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

fn wait_poll_interval(generation: u64, interval: Duration) {
    let deadline = Instant::now() + interval;
    let mut guard = WAKE_STATE.locked();
    while *guard == generation {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let (next, result) = WAKE_SIGNAL
            .wait_timeout(guard, remaining)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard = next;
        if result.timed_out() {
            break;
        }
    }
}

#[derive(Default, PartialEq)]
struct Resources {
    cpu: Option<u64>,
    ram: Option<u64>,
    app: Option<(String, u64)>,
}

impl Service for Resources {
    const LISTENS: bool = true;

    fn new() -> Self {
        Self::default()
    }

    fn listen() {
        watch_changes();
        let mut previous = None;
        let mut sample: Option<(Instant, Counters)> = None;
        let mut app = None;
        loop {
            let generation = *WAKE_STATE.locked();
            if enabled() {
                let current = fs::read_to_string("/proc/stat")
                    .ok()
                    .and_then(|s| ticks(&s));
                if sample
                    .as_ref()
                    .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(10))
                {
                    let now = Instant::now();
                    let counters = app_counters();
                    app = sample.take().and_then(|(at, before)| {
                        busiest(&before, &counters, now.duration_since(at))
                    });
                    sample = Some((now, counters));
                }
                let next = Self {
                    app: app.clone(),
                    cpu: previous.zip(current).and_then(|(a, b)| usage(a, b)),
                    ram: fs::read_to_string("/proc/meminfo")
                        .ok()
                        .and_then(|s| memory(&s)),
                };
                previous = current;
                if *Self::read() != next {
                    *Self::write() = next;
                }
                wait_poll_interval(generation, Duration::from_secs(2));
            } else {
                previous = None;
                sample = None;
                app = None;
                if *Self::read() != Self::default() {
                    *Self::write() = Self::default();
                }
                park_until_change(generation);
            }
        }
    }
}

pub(super) fn line() -> String {
    let stats = Resources::read();
    let show = |v: Option<u64>| v.map_or_else(|| String::from("—"), |n| format!("{n}%"));
    let mut line = format!("CPU {}   RAM {}", show(stats.cpu), show(stats.ram));
    if let Some((name, cpu)) = &stats.app {
        line.push_str(&format!("  {name} {cpu}% CPU"));
    }
    line
}

// Keep scope identities separate so a newly opened instance contributes no lifetime CPU.
type Counters = BTreeMap<String, (String, u64)>;

fn scope_id(unit: &str) -> Option<&str> {
    let scope = unit.strip_prefix("app-")?.strip_suffix(".scope")?;
    let (id, instance) = scope.rsplit_once('-')?;
    if instance.is_empty() {
        return None;
    }
    Some(
        id.strip_prefix("flatpak-")
            .or_else(|| id.strip_prefix("gnome-"))
            .or_else(|| id.strip_prefix("KDE-"))
            .unwrap_or(id),
    )
}

fn app_counters() -> Counters {
    let names: BTreeMap<_, _> = Windows::read()
        .running()
        .iter()
        .filter_map(|running| {
            let App::Desktop(entry) = &running.app else {
                return None;
            };
            let id = entry.id.strip_suffix(".desktop")?;
            let name = entry.name.trim();
            if name.is_empty() || name.chars().any(char::is_control) {
                return None;
            }
            let mut short: String = name.chars().take(8).collect();
            if short.len() < name.len() {
                short.push('…');
            }
            Some((id.to_owned(), short))
        })
        .collect();
    if names.is_empty() {
        return Counters::new();
    }
    let uid = rustix::process::getuid().as_raw();
    let slice = format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/app.slice");
    let Ok(entries) = fs::read_dir(slice) else {
        return Counters::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_name().as_encoded_bytes().ends_with(b".scope"))
        .take(64)
        .filter_map(|entry| {
            let unit = entry.file_name().into_string().ok()?;
            let name = names.get(scope_id(&unit)?)?;
            let stat = fs::read_to_string(entry.path().join("cpu.stat")).ok()?;
            let used = stat
                .lines()
                .find_map(|line| line.strip_prefix("usage_usec "))?
                .trim()
                .parse()
                .ok()?;
            Some((unit, (name.clone(), used)))
        })
        .collect()
}

fn busiest(before: &Counters, after: &Counters, elapsed: Duration) -> Option<(String, u64)> {
    let mut totals = BTreeMap::<&str, u64>::new();
    for (unit, (_, used)) in after {
        if let Some((_, old)) = before.get(unit)
            && let Some(delta) = used.checked_sub(*old)
        {
            let total = totals.entry(scope_id(unit)?).or_default();
            *total = total.checked_add(delta)?;
        }
    }
    let (id, used) = totals.into_iter().max_by_key(|(_, used)| *used)?;
    let cpu = u64::try_from((u128::from(used) * 100).checked_div(elapsed.as_micros())?).ok()?;
    let (_, (name, _)) = after.iter().find(|(unit, _)| scope_id(unit) == Some(id))?;
    (cpu > 0).then(|| (name.clone(), cpu))
}

// The guest columns already count towards user and nice. Exclude them from the total.
fn ticks(stat: &str) -> Option<(u64, u64)> {
    let mut fields = stat.lines().next()?.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let mut times = [0_u64; 8];
    for time in &mut times {
        *time = fields.next()?.parse().ok()?;
    }
    let idle = times[3].checked_add(times[4])?;
    Some((times.into_iter().try_fold(0_u64, u64::checked_add)?, idle))
}

fn percent(total: u64, free: u64) -> Option<u64> {
    total
        .checked_sub(free)?
        .checked_mul(100)?
        .checked_div(total)
}

fn usage(before: (u64, u64), after: (u64, u64)) -> Option<u64> {
    percent(
        after.0.checked_sub(before.0)?,
        after.1.checked_sub(before.1)?,
    )
}

fn memory(info: &str) -> Option<u64> {
    let field = |key: &str| {
        info.lines()
            .find_map(|line| line.strip_prefix(key))?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
    };
    percent(field("MemTotal:")?, field("MemAvailable:")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_cpu_counts_only_matching_scope_deltas_and_combines_instances() {
        let sample = |a, b, c| {
            Counters::from([
                (
                    "app-flatpak-org.example.App-1.scope".into(),
                    ("App".into(), a),
                ),
                ("app-org.example.App-2.scope".into(), ("App".into(), b)),
                ("app-other-3.scope".into(), ("Other".into(), c)),
            ])
        };
        let before = sample(10, 20, 30);
        let mut after = sample(1_000_010, 2_000_020, 2_500_030);
        after.insert("app-new-4.scope".into(), ("New".into(), 99_999_999));
        let interval = Duration::from_secs(10);
        assert_eq!(busiest(&before, &after, interval), Some(("App".into(), 30)));
        assert_eq!(busiest(&after, &before, interval), None);
        assert_eq!(busiest(&before, &before, interval), None);
        assert_eq!(scope_id("unrelated.scope"), None);
    }

    #[test]
    fn cpu_counts_guest_once_and_wait_as_idle() {
        let a = ticks("cpu  10 0 0 20 0 0 0 0 5 0").unwrap();
        let b = ticks("cpu  15 0 0 23 2 0 0 0 9 0").unwrap();
        assert_eq!(usage(a, b), Some(50));
        assert_eq!(usage(a, a), None);
        assert_eq!(usage(b, a), None);
        assert_eq!(ticks("cpu 1 2"), None);
    }

    #[test]
    fn ram_uses_available_and_rejects_missing_or_invalid_samples() {
        assert_eq!(
            memory("MemTotal: 100 kB\nMemFree: 5 kB\nMemAvailable: 25 kB"),
            Some(75)
        );
        assert_eq!(memory("MemTotal: 100 kB"), None);
        assert_eq!(memory("MemTotal: 1 kB\nMemAvailable: 2 kB"), None);
    }

    #[test]
    fn parked_sampler_wakes_immediately_on_notify() {
        let generation = *WAKE_STATE.locked();
        let handle = std::thread::spawn(move || {
            park_until_change(generation);
        });
        std::thread::sleep(Duration::from_millis(15));
        let start = Instant::now();
        notify();
        handle.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
