//! One sampler for all outputs. Read procfs only while a resource face is enabled.
use std::{fs, thread, time::Duration};

use kanade_runtime::{Monitors, service::Service};

use crate::config;

#[derive(Default, PartialEq)]
struct Resources {
    cpu: Option<u64>,
    ram: Option<u64>,
}

impl Service for Resources {
    const LISTENS: bool = true;

    fn new() -> Self {
        Self::default()
    }

    fn listen() {
        let mut previous = None;
        loop {
            if Monitors::read()
                .all()
                .iter()
                .any(|m| config::on(&m.name).desk_resources)
            {
                let current = fs::read_to_string("/proc/stat")
                    .ok()
                    .and_then(|s| ticks(&s));
                let next = Self {
                    cpu: previous.zip(current).and_then(|(a, b)| usage(a, b)),
                    ram: fs::read_to_string("/proc/meminfo")
                        .ok()
                        .and_then(|s| memory(&s)),
                };
                previous = current;
                if *Self::read() != next {
                    *Self::write() = next;
                }
            } else {
                previous = None;
            }
            thread::sleep(Duration::from_secs(2));
        }
    }
}

pub(super) fn line() -> String {
    let stats = Resources::read();
    let show = |v: Option<u64>| v.map_or_else(|| String::from("—"), |n| format!("{n}%"));
    format!("CPU {}   RAM {}", show(stats.cpu), show(stats.ram))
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
}
