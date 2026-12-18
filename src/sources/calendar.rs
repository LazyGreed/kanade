//! Local calendars: the events of the iCalendar (`.ics`)
//! files under `calendar.paths`, else `$XDG_DATA_HOME/calendars`, which is where vdirsyncer and
//! khal keep theirs, a directory of `.ics` files for each calendar, and of the files
//! `google-calendar` and `caldav` sync. Kanade only reads them; nothing here
//! talks to a network or holds an account.
//!
//! The files are read on this source's thread, parsed whole into `Calendars`, and read again
//! after a change under a watched place settles, or a config reload. The watch is inotify on each
//! directory, each subdirectory of it and each file named on its own, or the nearest parent while
//! one does not exist yet, so watching costs no idle wakeups.
//!
//! The Calendar Surface asks `occurrences`, off its draw thread, for the days it shows:
//! recurrences, their exceptions and time zones come from calcard, each moment then becomes local
//! time through `clock`. A rule is started again just before those days, so one begun long ago
//! expands near them, not from its first occurrence, and a change to it and the occurrences after
//! goes on from there. One that still runs to the limit near those days makes the result partial,
//! which the agenda tells.
//! An occurrence keeps its absolute start and end for order and length; its local times are for
//! showing, and read backwards across a change back from summer time.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use calcard::common::PartialDateTime;
use calcard::common::timezone::Tz;
use calcard::icalendar::dates::TimeOrDelta;
use calcard::icalendar::timezone::TzResolver;
use calcard::icalendar::{
    ICalendar, ICalendarAction, ICalendarComponent, ICalendarComponentType, ICalendarDay,
    ICalendarDuration, ICalendarEntry, ICalendarFrequency, ICalendarMonth, ICalendarParameterName,
    ICalendarParameterValue, ICalendarProperty, ICalendarRecurrenceRule, ICalendarRelated,
    ICalendarStatus, ICalendarValue, ICalendarWeekday,
};
use calcard::{Entry, Parser};
use chrono::{
    DateTime, Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Timelike,
    Weekday,
};
use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask, Watches};
use kanade_runtime::{MutexExt, service::Service};

use super::{google, meeting, subscriptions};
use crate::{clock, config, modules, supervise};

pub mod add;

mod expand;
mod remind;
mod series;
mod source;

pub use remind::{Reminded, Trigger};
pub use source::{follow, reread, reread_config, upcoming};
pub(crate) use source::{occurrences, parse};

use expand::*;
use remind::*;
use series::*;
use source::*;

// where the calendars are without `calendar.paths`, under the XDG data directory
const DIRECTORY: &str = "calendars";

// a save is several events, and a sync writes many files at once
const DEBOUNCE: Duration = Duration::from_millis(150);

// how deep a directory's subdirectories are read, past any nesting a sync tool makes
const DEPTH: usize = 8;

// a file larger is no calendar a person keeps, and is not read
const LARGEST: u64 = 32 * 1024 * 1024;

// the occurrences one file may expand to for a range, so one runaway rule costs a bounded time
const LIMIT: usize = 100_000;

// compact projected horizon retained in RAM at rest (zero `ICalendar` ASTs retained)
const HORIZON_BEFORE_DAYS: u64 = 45;
const HORIZON_AFTER_DAYS: u64 = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SourceFile {
    pub(super) path: PathBuf,
    pub(super) stamp: Option<(SystemTime, u64)>,
    pub(super) own: bool,
}

#[derive(Clone)]
pub(super) struct Window {
    pub(super) from: NaiveDate,
    pub(super) to: NaiveDate,
    pub(super) span: (i64, i64),
    pub(super) occurrences: Arc<[Occurrence]>,
    pub(super) partial: bool,
    pub(super) reminded: Arc<[Reminded]>,
}

fn overlap((starts, ends): (i64, i64), (start, end): (i64, i64)) -> bool {
    if starts == ends {
        starts >= start && starts < end
    } else {
        starts < end && ends > start
    }
}

// the calendars as last read
#[derive(Clone, Default)]
pub struct Calendars {
    // each read, so a view knows to ask again
    pub generation: u64,

    /*
     * changes on each read that finds files after none, or none after some, so a view never shows
     * the events of files gone for those found after none
     */
    pub found: u64,

    // the `.ics` files found, read or not
    pub files: usize,

    // today's events, for the time's Peek
    pub upcoming: Upcoming,

    // compact projected window around today; full `ICalendar` ASTs are never retained at rest
    pub(super) window: Option<Window>,
    pub(super) sources: Arc<[SourceFile]>,
}

/*
 * the events of a day, expanded on the reading thread, and again on its own when the day turns,
 * so the time's Peek never expands on its draw thread
 */
#[derive(Clone, Default)]
pub struct Upcoming {
    day: Option<NaiveDate>,
    events: Arc<[Occurrence]>,
}

impl Upcoming {
    fn of(calendars: &Calendars, day: NaiveDate) -> Self {
        let events = calendars.occurrences(day, day + Days::new(1));

        Upcoming {
            day: Some(day),
            events: events.occurrences.into(),
        }
    }
}

impl Service for Calendars {
    fn new() -> Self {
        Calendars::default()
    }

    fn listen() {}
}

impl Calendars {
    // the events that fall on the days from `from` until `to`, in local time
    pub fn occurrences(&self, from: NaiveDate, to: NaiveDate) -> Events {
        if let Some(window) = &self.window
            && !window.partial
            && from >= window.from
            && to <= window.to
            && sources_unchanged(&self.sources)
        {
            let (start, end) = bounds(from, to);
            let (Some(start), Some(end)) = (
                instant(start, &clock::local_time),
                instant(end, &clock::local_time),
            ) else {
                return Events::default();
            };
            let occurrences = window
                .occurrences
                .iter()
                .filter(|occurrence| overlap(occurrence.span, (start, end)))
                .cloned()
                .collect();
            return Events {
                occurrences,
                partial: false,
            };
        }

        read_occurrences_from_sources(&self.sources, from, to, clock::local_time)
    }

    // the events from `range.0` until `range.1`, in seconds since the epoch, with their alarms
    pub fn reminded(&self, range: (i64, i64)) -> Vec<Reminded> {
        if let Some(window) = &self.window
            && !window.partial
            && range.0 >= window.span.0
            && range.1 <= window.span.1
            && sources_unchanged(&self.sources)
        {
            return window
                .reminded
                .iter()
                .filter(|item| overlap(item.occurrence.span, range))
                .cloned()
                .collect();
        }

        read_reminded_from_sources(&self.sources, range, clock::local_time)
    }
}

// the events in a range, sorted by start with all-day ones first
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Events {
    pub occurrences: Vec<Occurrence>,

    // whether a rule ran to the limit near the range, so some of its occurrences are missing
    pub partial: bool,
}

// an event Kanade itself added: the file it is kept in, and the iCalendar zone its start was
// written in, none when its times are floating
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    pub stem: String,
    pub zone: Option<String>,
}

// one time an event happens, in local time
#[derive(Debug, Clone, PartialEq)]
pub struct Occurrence {
    pub title: String,
    pub location: Option<String>,

    // what the local clock reads as it starts, for showing
    pub start: NaiveDateTime,

    // what it reads the moment after; an all-day one ends at the midnight after its last day, a
    // moment with no length at its start. Across a change back from summer time it can read
    // before the start
    pub end: NaiveDateTime,

    // its start and end in seconds since the epoch, which order it and give its length
    pub span: (i64, i64),
    pub all_day: bool,

    // the file in `add::directory` it was typed into, and the zone it was written in, so the
    // Surface can change it
    pub added: Option<Added>,

    // its repeat rule, and its alarms that show, so the Surface can say and change them
    pub repeat: Option<&'static str>,
    pub alarms: Vec<Trigger>,
}

impl Occurrence {
    // whether it falls on `day`, a moment on the day it is at
    pub fn on(&self, day: NaiveDate) -> bool {
        let (start, end) = bounds(day, day.succ_opt().unwrap_or(day));

        if self.moment() {
            return self.start.date() == day;
        }

        self.start.min(self.end) < end && self.start.max(self.end) > start
    }

    // whether it has no length
    pub fn moment(&self) -> bool {
        self.span.0 == self.span.1
    }
}

// whether a thread is expanding a new day's events
static TURNING: std::sync::LazyLock<Arc<AtomicBool>> =
    std::sync::LazyLock::new(|| Arc::new(AtomicBool::new(false)));

/*
 * today's events, from a view; on a new day they are yesterday's until a thread has expanded
 * today's, which then redraws it
 */
#[cfg(test)]
mod tests {

    use super::*;

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn at(date: NaiveDate, hour: u32, minute: u32) -> NaiveDateTime {
        date.and_hms_opt(hour, minute, 0).unwrap()
    }

    // a zone two hours east of UTC, all year
    fn plus_two(seconds: i64) -> Option<NaiveDateTime> {
        DateTime::from_timestamp(seconds + 2 * 3600, 0).map(|at| at.naive_utc())
    }

    fn calendar(events: &str) -> Vec<ICalendar> {
        parse(&format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//test//EN\r\n{events}END:VCALENDAR\r\n"
        ))
        .expect("a calendar")
        .into_iter()
        .flat_map(series)
        .map(|mut calendar| {
            assert!(counted(&mut calendar));
            calendar
        })
        .collect()
    }

    // New York's local time, daylight saving and all
    fn new_york(seconds: i64) -> Option<NaiveDateTime> {
        let zone: Tz = "America/New_York".parse().ok()?;
        DateTime::from_timestamp(seconds, 0).map(|at| at.with_timezone(&zone).naive_local())
    }

    // the events in a range, which all show
    fn complete(
        calendars: &[ICalendar],
        from: NaiveDate,
        to: NaiveDate,
        local: impl Fn(i64) -> Option<NaiveDateTime>,
    ) -> Vec<Occurrence> {
        let found = occurrences(calendars, from, to, local);
        assert!(!found.partial, "some of {from} to {to} missing");

        found.occurrences
    }

    // what calcard's whole expansion gives, with no limit and no restart
    fn whole(
        calendars: &[ICalendar],
        from: NaiveDate,
        to: NaiveDate,
        local: impl Fn(i64) -> Option<NaiveDateTime>,
    ) -> Vec<Occurrence> {
        let (start, end) = bounds(from, to);
        let range = (
            instant(start, &local).unwrap(),
            instant(end, &local).unwrap(),
        );
        let mut found = Vec::new();
        for calendar in calendars {
            assert!(expand(
                calendar,
                usize::MAX,
                range,
                &local,
                &mut |occurrence, _, _| found.push(occurrence),
            ));
        }
        sort(&mut found);
        found
    }

    fn event(lines: &[&str]) -> String {
        let mut text = String::from("BEGIN:VEVENT\r\n");
        for line in lines {
            text.push_str(line);
            text.push_str("\r\n");
        }
        text.push_str("END:VEVENT\r\n");
        text
    }

    fn titles(found: &[Occurrence]) -> Vec<(&str, NaiveDateTime)> {
        found
            .iter()
            .map(|occurrence| (occurrence.title.as_str(), occurrence.start))
            .collect()
    }

    #[test]
    fn a_timed_event_reads_in_local_time() {
        let calendars = calendar(&event(&[
            "UID:1",
            "SUMMARY:Standup",
            "LOCATION:Room 4",
            "DTSTART:20261008T080000Z",
            "DTEND:20261008T083000Z",
        ]));

        let found = complete(&calendars, day(2026, 10, 1), day(2026, 11, 1), plus_two);

        assert_eq!(
            found,
            [Occurrence {
                title: String::from("Standup"),
                location: Some(String::from("Room 4")),
                start: at(day(2026, 10, 8), 10, 0),
                end: at(day(2026, 10, 8), 10, 30),
                span: (1_791_446_400, 1_791_448_200),
                all_day: false,
                added: None,
                repeat: None,
                alarms: Vec::new(),
            }]
        );
    }

    // a zone the file names converts through UTC, daylight saving and all
    #[test]
    fn a_named_zone_converts_to_local_time() {
        let calendars = calendar(&event(&[
            "UID:1",
            "SUMMARY:Call",
            "DTSTART;TZID=America/New_York:20260707T090000",
            "DURATION:PT1H",
        ]));

        let found = complete(&calendars, day(2026, 7, 1), day(2026, 8, 1), plus_two);

        // 09:00 EDT is 13:00 UTC, 15:00 at UTC+2
        assert_eq!(titles(&found), [("Call", at(day(2026, 7, 7), 15, 0))]);
        assert_eq!(found[0].end, at(day(2026, 7, 7), 16, 0));
    }

    // no zone is the same wall time wherever it is read
    #[test]
    fn a_floating_time_stays_as_written() {
        let calendars = calendar(&event(&[
            "UID:1",
            "SUMMARY:Lunch",
            "DTSTART:20261008T120000",
            "DTEND:20261008T130000",
        ]));

        let found = complete(&calendars, day(2026, 10, 8), day(2026, 10, 9), plus_two);

        assert_eq!(titles(&found), [("Lunch", at(day(2026, 10, 8), 12, 0))]);
    }

    #[test]
    fn an_all_day_event_covers_its_days() {
        let calendars = calendar(&event(&[
            "UID:1",
            "SUMMARY:Trip",
            "DTSTART;VALUE=DATE:20261008",
            "DTEND;VALUE=DATE:20261010",
        ]));

        let found = complete(&calendars, day(2026, 10, 1), day(2026, 11, 1), plus_two);
        let trip = &found[0];

        assert!(trip.all_day);
        assert_eq!(
            (trip.start, trip.end),
            bounds(day(2026, 10, 8), day(2026, 10, 10))
        );
        assert!(!trip.on(day(2026, 10, 7)));
        assert!(trip.on(day(2026, 10, 8)));
        assert!(trip.on(day(2026, 10, 9)));
        assert!(!trip.on(day(2026, 10, 10)));

        // a date alone lasts the day
        let calendars = calendar(&event(&[
            "UID:2",
            "SUMMARY:Holiday",
            "DTSTART;VALUE=DATE:20261008",
        ]));
        let found = complete(&calendars, day(2026, 10, 1), day(2026, 11, 1), plus_two);
        assert_eq!(
            (found[0].start, found[0].end),
            bounds(day(2026, 10, 8), day(2026, 10, 9))
        );
    }

    // RFC 5545 3.6.1: a time with no end and no duration is a moment, not the rest of the day
    #[test]
    fn a_time_with_no_end_is_a_moment() {
        let calendars = calendar(&event(&[
            "UID:1",
            "SUMMARY:Call",
            "DTSTART:20261008T150000",
        ]));

        let found = complete(&calendars, day(2026, 10, 8), day(2026, 10, 9), plus_two);

        assert_eq!(found[0].start, found[0].end);
        assert!(found[0].on(day(2026, 10, 8)));
        assert!(!found[0].on(day(2026, 10, 9)));
    }

    #[test]
    fn a_long_event_falls_on_each_day_it_spans() {
        let calendars = calendar(&event(&[
            "UID:1",
            "SUMMARY:Night shift",
            "DTSTART:20261008T220000",
            "DTEND:20261009T060000",
        ]));

        let found = complete(&calendars, day(2026, 10, 9), day(2026, 10, 10), plus_two);

        assert_eq!(
            titles(&found),
            [("Night shift", at(day(2026, 10, 8), 22, 0))]
        );
        assert!(found[0].on(day(2026, 10, 8)) && found[0].on(day(2026, 10, 9)));

        // ending at midnight is not on the next day
        let calendars = calendar(&event(&[
            "UID:2",
            "SUMMARY:Late",
            "DTSTART:20261008T220000",
            "DTEND:20261009T000000",
        ]));
        let found = complete(&calendars, day(2026, 10, 1), day(2026, 11, 1), plus_two);
        assert!(!found[0].on(day(2026, 10, 9)));
    }

    // a rule with no end shows in any month, however far, with its exceptions
    #[test]
    fn an_endless_rule_recurs_in_any_range() {
        let calendars = calendar(&format!(
            "{}{}",
            event(&[
                "UID:weekly",
                "SUMMARY:Review",
                "DTSTART:20200106T100000",
                "DTEND:20200106T110000",
                "RRULE:FREQ=WEEKLY;BYDAY=MO",
                "EXDATE:20261012T100000",
            ]),
            event(&[
                "UID:weekly",
                "SUMMARY:Review, moved",
                "RECURRENCE-ID:20261019T100000",
                "DTSTART:20261020T140000",
                "DTEND:20261020T150000",
            ]),
        ));

        let found = complete(&calendars, day(2026, 10, 1), day(2026, 11, 1), plus_two);

        assert_eq!(
            titles(&found),
            [
                ("Review", at(day(2026, 10, 5), 10, 0)),
                ("Review, moved", at(day(2026, 10, 20), 14, 0)),
                ("Review", at(day(2026, 10, 26), 10, 0)),
            ]
        );

        // decades on, still there
        let found = complete(&calendars, day(2090, 1, 1), day(2090, 1, 8), plus_two);
        assert_eq!(titles(&found), [("Review", at(day(2090, 1, 2), 10, 0))]);
    }

    // an endless rule ends near the range, so it never crowds out the file's other events
    #[test]
    fn an_endless_rule_leaves_room_for_the_rest() {
        let calendars = calendar(&format!(
            "{}{}{}",
            event(&[
                "UID:flood",
                "SUMMARY:Flood",
                "DTSTART:20000101T000000",
                "RRULE:FREQ=MINUTELY",
            ]),
            event(&[
                "UID:hourly",
                "SUMMARY:Ping",
                "DTSTART:20200101T000000",
                "DURATION:PT1M",
                "RRULE:FREQ=HOURLY",
            ]),
            event(&[
                "UID:once",
                "SUMMARY:Dentist",
                "DTSTART:20261008T090000",
                "DTEND:20261008T100000",
            ]),
        ));

        let found = complete(&calendars, day(2026, 10, 8), day(2026, 10, 9), plus_two);

        assert_eq!(found.iter().filter(|o| o.title == "Ping").count(), 24);
        assert!(found.iter().any(|o| o.title == "Dentist"));
    }

    // an hourly rule begun long ago still shows its every occurrence today
    #[test]
    fn an_old_frequent_rule_recurs_now() {
        let calendars = calendar(&event(&[
            "UID:hourly",
            "SUMMARY:Ping",
            "DTSTART:20100101T001500",
            "DURATION:PT5M",
            "RRULE:FREQ=HOURLY",
        ]));

        let found = complete(&calendars, day(2026, 10, 1), day(2026, 11, 1), plus_two);

        assert_eq!(found.len(), 31 * 24);
        assert_eq!(found[0].start, at(day(2026, 10, 1), 0, 15));
        assert_eq!(found[1].start, at(day(2026, 10, 1), 1, 15));
        assert_eq!(found.last().unwrap().start, at(day(2026, 10, 31), 23, 15));
        assert!(found.iter().all(|o| o.span.1 - o.span.0 == 300));
    }

    // a rule started again near the range gives what its whole expansion does there
    #[test]
    fn a_restarted_rule_matches_its_whole_expansion() {
        let rules: &[&[&str]] = &[
            &[
                "DTSTART:20100315T093000",
                "DTEND:20100315T103000",
                "RRULE:FREQ=DAILY;UNTIL=20270301T000000",
                "EXDATE:20261010T093000",
            ],
            &[
                "DTSTART:20110104T180000",
                "DURATION:PT2H",
                "RRULE:FREQ=WEEKLY;INTERVAL=3;BYDAY=TU,TH;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART:20100131T120000",
                "RRULE:FREQ=MONTHLY;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART:20120127T160000",
                "RRULE:FREQ=MONTHLY;INTERVAL=5;BYDAY=-1FR;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART;VALUE=DATE:20100104",
                "RRULE:FREQ=YEARLY;BYWEEKNO=1;BYDAY=MO,SU;UNTIL=20270301",
            ],
            &[
                "DTSTART;VALUE=DATE:20120229",
                "DTEND;VALUE=DATE:20120302",
                "RRULE:FREQ=YEARLY;UNTIL=20290301",
            ],
            &[
                "DTSTART:20100101T020000",
                "DTEND:20100104T020000",
                "RRULE:FREQ=DAILY;INTERVAL=5;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART:20240101T013000",
                "DURATION:PT30M",
                "RRULE:FREQ=HOURLY;INTERVAL=5;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART:20250101T010000",
                "RRULE:FREQ=HOURLY;INTERVAL=5;BYHOUR=1,6,11;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART:20100106T080000",
                "RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE,FR;BYSETPOS=-1;WKST=SU;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART;TZID=America/New_York:20100315T020000",
                "RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=1,-1;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART:20100104T090000",
                "DURATION:PT15M",
                "RRULE:FREQ=HOURLY;BYDAY=MO,WE;BYHOUR=9,14;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART:20150103T050000",
                "RRULE:FREQ=HOURLY;INTERVAL=7;BYDAY=SA,SU;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART:20260201T090500",
                "RRULE:FREQ=MINUTELY;INTERVAL=7;BYHOUR=9,10;BYDAY=TU;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART:20260101T000300",
                "RRULE:FREQ=MINUTELY;INTERVAL=7;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART;TZID=America/New_York:20150104T013000",
                "DTEND;TZID=America/New_York:20150104T023000",
                "RRULE:FREQ=DAILY;INTERVAL=3;UNTIL=20270301T000000",
            ],
            &[
                "DTSTART;TZID=America/New_York:20100103T023000",
                "DURATION:PT1H",
                "RRULE:FREQ=WEEKLY;UNTIL=20270301T000000",
            ],
        ];
        let ranges = [
            (day(2026, 3, 1), day(2026, 4, 1)),
            (day(2026, 10, 1), day(2026, 11, 1)),
            (day(2026, 10, 31), day(2026, 11, 8)),
            (day(2026, 12, 25), day(2027, 1, 10)),
            (day(2028, 2, 25), day(2028, 3, 5)),
        ];

        for (index, rule) in rules.iter().enumerate() {
            let uid = format!("UID:{index}");
            let lines: Vec<&str> = [uid.as_str(), "SUMMARY:Rule"]
                .into_iter()
                .chain(rule.iter().copied())
                .collect();
            let calendars = calendar(&event(&lines));
            let mut shown = 0;

            for &(from, to) in &ranges {
                let restarted = complete(&calendars, from, to, new_york);
                assert_eq!(
                    restarted,
                    whole(&calendars, from, to, new_york),
                    "{rule:?} from {from} to {to}"
                );
                shown += restarted.len();
            }
            assert!(shown > 0, "{rule:?}");
        }
    }

    // a rule started again keeps its exceptions, a moved occurrence and a change to the rest
    #[test]
    fn a_restarted_rule_keeps_its_exceptions() {
        let calendars = calendar(&format!(
            "{}{}{}",
            event(&[
                "UID:daily",
                "SUMMARY:Walk",
                "DTSTART:20100101T070000",
                "DURATION:PT1H",
                "RRULE:FREQ=DAILY",
                "EXDATE:20261006T070000",
            ]),
            event(&[
                "UID:daily",
                "SUMMARY:Walk, late",
                "RECURRENCE-ID:20261007T070000",
                "DTSTART:20261007T200000",
                "DURATION:PT1H",
            ]),
            event(&[
                "UID:daily",
                "SUMMARY:Run",
                "RECURRENCE-ID;RANGE=THISANDFUTURE:20261008T070000",
                "DTSTART:20261008T060000",
                "DURATION:PT1H",
            ]),
        ));

        let found = complete(&calendars, day(2026, 10, 5), day(2026, 10, 9), plus_two);

        assert_eq!(
            found,
            whole(&calendars, day(2026, 10, 5), day(2026, 10, 9), plus_two)
        );
        assert_eq!(found.iter().filter(|o| o.title == "Walk, late").count(), 1);
        assert!(!found.iter().any(|o| o.start.date() == day(2026, 10, 6)));
        assert_eq!(
            titles(&found[found.len() - 1..]),
            [("Run", at(day(2026, 10, 8), 6, 0))]
        );
    }

    // a rule that cannot start again and runs to the limit before the range says some are missing
    #[test]
    fn a_rule_that_runs_to_the_limit_says_so() {
        let rule = |start: &str| {
            calendar(&event(&[
                "UID:1",
                "SUMMARY:Busy",
                start,
                "RRULE:FREQ=MINUTELY;BYHOUR=9",
            ]))
        };
        let october =
            |calendars| occurrences(calendars, day(2026, 10, 1), day(2026, 11, 1), plus_two);

        let old = rule("DTSTART:20100101T090000");
        let old = october(&old);
        assert!(old.partial);
        assert!(old.occurrences.is_empty());

        let new = rule("DTSTART:20260901T090000");
        let new = october(&new);
        assert!(!new.partial);
        assert_eq!(new.occurrences.len(), 31 * 60);
    }

    // a rule each second starts again just before a day, which it fills; six weeks of it are more
    // than the limit, and say so
    #[test]
    fn a_rule_each_second_fills_a_day() {
        let calendars = calendar(&event(&[
            "UID:tick",
            "SUMMARY:Tick",
            "DTSTART:20100101T000000",
            "RRULE:FREQ=SECONDLY",
        ]));

        let found = complete(&calendars, day(2026, 10, 8), day(2026, 10, 9), plus_two);
        assert_eq!(found.len(), 24 * 3600);
        assert_eq!(found[0].start, at(day(2026, 10, 8), 0, 0));
        assert_eq!(
            found[found.len() - 1].start,
            day(2026, 10, 8).and_hms_opt(23, 59, 59).unwrap()
        );

        let weeks = occurrences(&calendars, day(2026, 9, 28), day(2026, 11, 9), plus_two);
        assert!(weeks.partial);
        assert_eq!(weeks.occurrences[0].start, at(day(2026, 9, 28), 0, 0));
    }

    // an old change moves and names later occurrences without expanding the rule from it; the last
    // change, EXDATEs and in-range changes must match. A 2025-to-year-end rule fits calcard's limit.
    #[test]
    fn an_old_change_onward_holds_now() {
        let series = |zone: &str, [begins, moved, again]: [&str; 3], rule: &str| {
            calendar(&format!(
                "{}{}{}{}",
                event(&[
                    "UID:hourly",
                    "SUMMARY:Check",
                    &format!("DTSTART{zone}:{begins}0101T000000"),
                    "DURATION:PT10M",
                    rule,
                    &format!("EXDATE{zone}:20261010T121500"),
                ]),
                event(&[
                    "UID:hourly",
                    "SUMMARY:Moved",
                    &format!("RECURRENCE-ID;RANGE=THISANDFUTURE{zone}:{moved}0301T050000"),
                    &format!("DTSTART{zone}:{moved}0301T051500"),
                    "DURATION:PT30M",
                ]),
                event(&[
                    "UID:hourly",
                    "SUMMARY:Moved again",
                    &format!("RECURRENCE-ID;RANGE=THISANDFUTURE{zone}:{again}0601T101500"),
                    &format!("DTSTART{zone}:{again}0601T103000"),
                    "DURATION:PT30M",
                ]),
                event(&[
                    "UID:hourly",
                    "SUMMARY:Once",
                    &format!("RECURRENCE-ID{zone}:20261012T081500"),
                    &format!("DTSTART{zone}:20261012T090000"),
                    "DURATION:PT5M",
                ]),
            ))
        };

        for zone in ["", ";TZID=America/New_York"] {
            let recent = series(
                zone,
                ["2025", "2025", "2026"],
                "RRULE:FREQ=HOURLY;UNTIL=20270101T000000",
            );
            for (from, to) in [
                (day(2026, 10, 1), day(2026, 11, 1)),
                (day(2026, 10, 26), day(2026, 11, 9)),
            ] {
                let found = complete(&recent, from, to, new_york);
                assert_eq!(found, whole(&recent, from, to, new_york), "{zone} {from}");
            }

            let calendars = series(zone, ["2010", "2011", "2012"], "RRULE:FREQ=HOURLY");
            assert_eq!(
                complete(&calendars, day(2026, 10, 1), day(2026, 11, 1), new_york),
                complete(&recent, day(2026, 10, 1), day(2026, 11, 1), new_york),
                "{zone}"
            );

            let october = complete(&calendars, day(2026, 10, 1), day(2026, 11, 1), new_york);
            assert_eq!(october.len(), 31 * 24 - 1, "{zone}");
            assert!(
                october
                    .iter()
                    .all(|o| o.title == "Moved again" || o.title == "Once")
            );
            assert!(
                october
                    .iter()
                    .filter(|o| o.title == "Moved again")
                    .all(|o| o.start.minute() == 15 && o.span.1 - o.span.0 == 600)
            );
            assert_eq!(
                titles(
                    &complete(&calendars, day(2026, 10, 12), day(2026, 10, 13), new_york)[7..10]
                ),
                [
                    ("Moved again", at(day(2026, 10, 12), 7, 15)),
                    ("Once", at(day(2026, 10, 12), 9, 0)),
                    ("Moved again", at(day(2026, 10, 12), 9, 15)),
                ]
            );
        }
    }

    // a change onward that cannot take over where the rule starts again keeps it starting before
    // the change, so it still holds
    #[test]
    fn a_change_onward_that_cannot_take_over_holds() {
        let calendars = calendar(&format!(
            "{}{}",
            event(&[
                "UID:daily",
                "SUMMARY:Day",
                "DTSTART;VALUE=DATE:20100101",
                "RRULE:FREQ=DAILY",
            ]),
            event(&[
                "UID:daily",
                "SUMMARY:Morning",
                "RECURRENCE-ID;RANGE=THISANDFUTURE;VALUE=DATE:20110301",
                "DTSTART:20110301T090000",
                "DURATION:PT1H",
            ]),
        ));

        let (from, to) = (day(2026, 10, 1), day(2026, 11, 1));
        let found = complete(&calendars, from, to, plus_two);
        assert_eq!(found, whole(&calendars, from, to, plus_two));
        assert!(found.iter().all(|o| o.title == "Morning"));
        // each runs a day, the rule's own length, so the last of September reaches into the range
        assert_eq!(found.len(), 32);
    }

    // a COUNT over the limit still ends at its last occurrence, which it counts from its start
    #[test]
    fn a_long_count_ends_where_it_should() {
        let calendars = calendar(&event(&[
            "UID:count",
            "SUMMARY:Tick",
            "DTSTART:20100101T000000",
            "RRULE:FREQ=MINUTELY;INTERVAL=2;COUNT=250000",
        ]));

        // the 250000th starts 499998 minutes on: 14 Dec 2010, 05:18
        let found = complete(&calendars, day(2010, 12, 14), day(2010, 12, 15), plus_two);
        assert_eq!(found.last().unwrap().start, at(day(2010, 12, 14), 5, 18));
        assert_eq!(found.len(), 5 * 30 + 9 + 1);
    }

    // an event across the hour the clock repeats keeps its length and order
    #[test]
    fn an_event_across_the_repeated_hour_keeps_its_length() {
        let calendars = calendar(&format!(
            "{}{}",
            event(&[
                "UID:1",
                "SUMMARY:Across",
                "DTSTART:20261101T055000Z",
                "DTEND:20261101T061000Z",
            ]),
            event(&[
                "UID:2",
                "SUMMARY:After",
                "DTSTART:20261101T063000Z",
                "DTEND:20261101T064000Z",
            ]),
        ));

        let found = complete(&calendars, day(2026, 11, 1), day(2026, 11, 2), new_york);

        assert_eq!(
            titles(&found),
            [
                ("Across", at(day(2026, 11, 1), 1, 50)),
                ("After", at(day(2026, 11, 1), 1, 30)),
            ]
        );
        let across = &found[0];
        assert_eq!(across.end, at(day(2026, 11, 1), 1, 10));
        assert_eq!(across.span.1 - across.span.0, 20 * 60);
        assert!(!across.moment());
        assert!(across.on(day(2026, 11, 1)));
    }

    // a rule with a count or an end keeps it, the clamp only shortening one past the range
    #[test]
    fn a_rule_keeps_its_own_end() {
        let calendars = calendar(&format!(
            "{}{}",
            event(&[
                "UID:count",
                "SUMMARY:Course",
                "DTSTART;VALUE=DATE:20261001",
                "RRULE:FREQ=DAILY;COUNT=3",
            ]),
            event(&[
                "UID:until",
                "SUMMARY:Sprint",
                "DTSTART;VALUE=DATE:20261001",
                "RRULE:FREQ=WEEKLY;UNTIL=20261015",
            ]),
        ));

        let found = complete(&calendars, day(2026, 9, 1), day(2027, 1, 1), plus_two);

        assert_eq!(found.iter().filter(|o| o.title == "Course").count(), 3);
        assert_eq!(found.iter().filter(|o| o.title == "Sprint").count(), 3);
    }

    #[test]
    fn cancelled_events_and_todos_do_not_show() {
        let calendars = calendar(&format!(
            "{}BEGIN:VTODO\r\nUID:t\r\nSUMMARY:Task\r\nDTSTART:20261008T090000\r\nEND:VTODO\r\n",
            event(&[
                "UID:1",
                "SUMMARY:Off",
                "STATUS:CANCELLED",
                "DTSTART:20261008T090000",
            ]),
        ));

        assert_eq!(
            complete(&calendars, day(2026, 10, 1), day(2026, 11, 1), plus_two),
            []
        );
    }

    #[test]
    fn all_day_events_sort_first_then_by_start() {
        let calendars = calendar(&format!(
            "{}{}{}",
            event(&["UID:1", "SUMMARY:B", "DTSTART:20261008T090000"]),
            event(&["UID:2", "SUMMARY:A", "DTSTART:20261008T080000"]),
            event(&["UID:3", "SUMMARY:Day", "DTSTART;VALUE=DATE:20261008"]),
        ));

        let found = complete(&calendars, day(2026, 10, 8), day(2026, 10, 9), plus_two);

        assert_eq!(
            found.iter().map(|o| o.title.as_str()).collect::<Vec<_>>(),
            ["Day", "A", "B"]
        );
    }

    #[test]
    fn a_file_holds_any_number_of_calendars() {
        let one = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n";

        assert_eq!(parse(&one.repeat(3)).map(|found| found.len()), Ok(3));
        assert_eq!(parse(""), Err(String::from("no VCALENDAR in it")));
        assert!(
            parse("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\n").is_ok(),
            "read as far as it goes"
        );
    }

    // a file's contents are never said, only where it is
    #[test]
    fn a_bad_file_says_nothing_of_its_contents() {
        let problem = parse("secret meeting with someone\r\n").unwrap_err();

        assert!(!problem.contains("secret"), "{problem}");
    }

    #[test]
    fn the_default_place_is_the_data_directory() {
        assert_eq!(
            places(&[], Some(Path::new("/home/you/.local/share"))),
            [PathBuf::from("/home/you/.local/share/calendars")]
        );
        assert_eq!(
            places(&[String::from("/a.ics")], Some(Path::new("/x"))),
            [PathBuf::from("/a.ics")]
        );
    }

    // directories are read recursively, files named on their own as they are, and a missing
    // place is waited for at its nearest parent
    #[test]
    fn places_find_their_files_and_watches() {
        let root = std::env::temp_dir().join(format!("kanade-calendar-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("cal/work")).unwrap();
        fs::write(root.join("cal/a.ics"), "").unwrap();
        fs::write(root.join("cal/color"), "").unwrap();
        fs::write(root.join("cal/work/b.ICS"), "").unwrap();
        fs::write(root.join("one.ics"), "").unwrap();
        std::os::unix::fs::symlink(root.join("cal"), root.join("cal/work/loop")).unwrap();

        let found = find(&[
            root.join("cal"),
            root.join("one.ics"),
            root.join("missing/deeper"),
        ]);

        assert_eq!(
            found.files,
            [
                root.join("cal/a.ics"),
                root.join("cal/work/b.ICS"),
                root.join("one.ics"),
            ]
        );
        assert_eq!(
            found.targets,
            [
                (root.join("cal"), WATCHED_DIRECTORY, Want::Calendars),
                (root.join("cal/work"), WATCHED_DIRECTORY, Want::Calendars),
                (
                    root.clone(),
                    WATCHED_DIRECTORY,
                    Want::Named("one.ics".into())
                ),
                (root.join("one.ics"), WATCHED_FILE, Want::Any),
                (
                    root.clone(),
                    WATCHED_DIRECTORY,
                    Want::Named("missing".into())
                ),
            ]
        );

        fs::remove_dir_all(&root).unwrap();
    }

    // an event may be changed from the Surface only where Kanade wrote it, however its UID reads
    #[test]
    fn only_a_file_kanade_wrote_is_its_own() {
        let events = Path::new("/data/kanade/events");
        let event = |uid: &str| {
            calendar(&format!(
                "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20261013T100000\r\nSUMMARY:x\r\nEND:VEVENT\r\n"
            ))
        };
        let own = event("ab-1@kanade");

        assert!(kept_here(&events.join("ab-1.ics"), &own, Some(events)));

        // a copy in a vdir, a file of another name, another UID in it, none, or no events directory
        assert!(!kept_here(Path::new("/vdir/ab-1.ics"), &own, Some(events)));
        assert!(!kept_here(&events.join("copy.ics"), &own, Some(events)));
        assert!(!kept_here(
            &events.join("ab-1.ics"),
            &event("cd-2@kanade"),
            Some(events)
        ));
        assert!(!kept_here(
            &events.join("ab-1.ics"),
            &event("ab-1@example.com"),
            Some(events)
        ));
        assert!(!kept_here(&events.join("ab-1.ics"), &[], Some(events)));
        assert!(!kept_here(&events.join("ab-1.ics"), &own, None));
    }

    #[test]
    fn only_calendar_entries_matter_in_a_calendar_directory() {
        let wants = [Want::Calendars];

        assert!(wanted(
            &wants,
            EventMask::CLOSE_WRITE,
            Some(OsStr::new("a.ics"))
        ));
        assert!(wanted(
            &wants,
            EventMask::MOVED_TO,
            Some(OsStr::new("b.ICS"))
        ));
        assert!(wanted(
            &wants,
            EventMask::CREATE | EventMask::ISDIR,
            Some(OsStr::new("work"))
        ));
        assert!(!wanted(
            &wants,
            EventMask::CLOSE_WRITE,
            Some(OsStr::new("a.ics.tmp"))
        ));
        assert!(!wanted(
            &wants,
            EventMask::CLOSE_WRITE,
            Some(OsStr::new("displayname"))
        ));
        assert!(wanted(&wants, EventMask::DELETE_SELF, None));

        let named = [Want::Named(OsString::from("one.ics"))];
        assert!(wanted(
            &named,
            EventMask::MOVED_TO,
            Some(OsStr::new("one.ics"))
        ));
        assert!(!wanted(
            &named,
            EventMask::MOVED_TO,
            Some(OsStr::new("two.ics"))
        ));
    }

    #[test]
    fn a_moment_on_a_day_boundary_is_on_its_own_day() {
        let midnight = Occurrence {
            title: String::new(),
            location: None,
            start: at(day(2026, 10, 9), 0, 0),
            end: at(day(2026, 10, 9), 0, 0),
            span: (0, 0),
            all_day: false,
            repeat: None,
            alarms: Vec::new(),
            added: None,
        };

        assert!(midnight.on(day(2026, 10, 9)));
        assert!(!midnight.on(day(2026, 10, 8)));
        assert!(midnight.moment());
    }

    // the alarms that show, of plain and recurring events alike, as their triggers say
    #[test]
    fn an_event_keeps_the_alarms_that_show() {
        let calendars = calendar(
            "BEGIN:VEVENT\r\nUID:once\r\nSUMMARY:Review\r\n\
             DTSTART:20261012T100000Z\r\nDTEND:20261012T110000Z\r\n\
             BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\n\
             BEGIN:VALARM\r\nACTION:AUDIO\r\nTRIGGER;RELATED=END:-PT5M\r\nEND:VALARM\r\n\
             BEGIN:VALARM\r\nACTION:EMAIL\r\nTRIGGER:-PT1H\r\nEND:VALARM\r\n\
             BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\n\
             TRIGGER;VALUE=DATE-TIME:20261012T080000Z\r\nEND:VALARM\r\n\
             END:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:daily\r\nSUMMARY:Standup\r\n\
             DTSTART:20261011T090000Z\r\nDTEND:20261011T091500Z\r\nRRULE:FREQ=DAILY\r\n\
             BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\n\
             END:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:bare\r\nSUMMARY:Lunch\r\n\
             DTSTART:20261012T120000Z\r\nDTEND:20261012T130000Z\r\nEND:VEVENT\r\n",
        );
        let from = instant(at(day(2026, 10, 12), 0, 0), &plus_two).unwrap();
        let mut found = reminded(&calendars, (from, from + 24 * 3600), plus_two);
        found.sort_by_key(|reminded| reminded.occurrence.span.0);

        let read: Vec<(&str, i64, &[Trigger])> = found
            .iter()
            .map(|reminded| {
                (
                    reminded.uid.as_str(),
                    reminded.occurrence.span.0,
                    reminded.triggers.as_slice(),
                )
            })
            .collect();
        let eight = DateTime::parse_from_rfc3339("2026-10-12T08:00:00Z")
            .unwrap()
            .timestamp();

        assert_eq!(
            read,
            [
                ("daily", eight + 3600, &[Trigger::Start(-600)][..]),
                (
                    "once",
                    eight + 2 * 3600,
                    &[Trigger::Start(-900), Trigger::End(-300), Trigger::At(eight)][..]
                ),
                ("bare", eight + 4 * 3600, &[][..]),
            ]
        );
    }

    // a meeting link comes from the URL, LOCATION or DESCRIPTION, and only an allowed one
    #[test]
    fn an_event_links_to_the_meeting_its_fields_name() {
        let calendars = calendar(
            "BEGIN:VEVENT\r\nUID:url\r\nDTSTART:20261012T100000Z\r\n\
             URL:https://meet.google.com/abc-defg-hij\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:place\r\nDTSTART:20261012T110000Z\r\n\
             LOCATION:https://example.zoom.us/j/1\\, Room 4\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:notes\r\nDTSTART:20261012T120000Z\r\n\
             DESCRIPTION:Agenda\\nJoin https://teams.microsoft.com/l/x\\n\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:other\r\nDTSTART:20261012T130000Z\r\n\
             DESCRIPTION:https://example.com/j/1\r\nEND:VEVENT\r\n",
        );
        let from = instant(at(day(2026, 10, 12), 0, 0), &plus_two).unwrap();
        let mut found = reminded(&calendars, (from, from + 24 * 3600), plus_two);
        found.sort_by_key(|reminded| reminded.occurrence.span.0);

        let links: Vec<Option<&str>> = found.iter().map(|found| found.link.as_deref()).collect();

        assert_eq!(
            links,
            [
                Some("https://meet.google.com/abc-defg-hij"),
                Some("https://example.zoom.us/j/1"),
                Some("https://teams.microsoft.com/l/x"),
                None
            ]
        );
    }

    // calcard expands a recurring event written in UTC as though it had no zone
    #[test]
    fn a_recurring_event_in_utc_keeps_its_zone() {
        let calendars = calendar(&event(&[
            "UID:daily",
            "SUMMARY:Standup",
            "DTSTART:20261011T090000Z",
            "DTEND:20261011T091500Z",
            "RRULE:FREQ=DAILY",
        ]));

        let found = complete(&calendars, day(2026, 10, 12), day(2026, 10, 13), plus_two);
        let starts: Vec<NaiveDateTime> = found.iter().map(|found| found.start).collect();
        assert_eq!(starts, [at(day(2026, 10, 12), 11, 0)]);
    }

    #[test]
    fn reread_config_skips_parsing_when_places_are_unchanged_and_reloads_when_paths_change() {
        use std::process::Command;

        const CHILD: &str = "sources::calendar::tests::reread_config_skips_parsing_when_places_are_unchanged_and_reloads_when_paths_change_child";
        let root = std::env::temp_dir().join(format!("kanade-cal-reread-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let data = root.join("data");
        fs::create_dir_all(&data).unwrap();

        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", CHILD, "--nocapture"])
            .env("KANADE_TEST_CAL_REREAD", root.to_str().unwrap())
            .env("HOME", &root)
            .env("XDG_DATA_HOME", &data)
            .status()
            .unwrap();

        fs::remove_dir_all(&root).unwrap();
        assert!(status.success());
    }

    #[test]
    fn reread_config_skips_parsing_when_places_are_unchanged_and_reloads_when_paths_change_child() {
        let Some(root) = std::env::var_os("KANADE_TEST_CAL_REREAD").map(PathBuf::from) else {
            return;
        };

        let dir_a = root.join("cal-a");
        let dir_b = root.join("cal-b");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();

        let sample = |uid: &str, summary: &str| {
            format!(
                "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20261012T100000\r\nSUMMARY:{summary}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
            )
        };
        fs::write(dir_a.join("a1.ics"), sample("a1", "AlphaOne")).unwrap();
        fs::write(dir_b.join("b1.ics"), sample("b1", "BetaOne")).unwrap();

        let mut cfg = config::Config {
            calendars: vec![dir_a.to_string_lossy().into_owned()],
            ..config::Config::default()
        };
        config::install(cfg.clone());

        reread();
        let initial_gen = Calendars::read().generation;
        assert_eq!(Calendars::read().files, 1);

        // Adding a file on disk without changing `calendar.paths` does not re-parse on `reread_config()`.
        fs::write(dir_a.join("a2.ics"), sample("a2", "AlphaTwo")).unwrap();
        reread_config();
        assert_eq!(Calendars::read().generation, initial_gen);
        assert_eq!(Calendars::read().files, 1);

        // Direct `reread()` (used by inotify/google/subscriptions) still reads everything.
        reread();
        let after_full = Calendars::read().generation;
        assert_eq!(after_full, initial_gen + 1);
        assert_eq!(Calendars::read().files, 2);

        // Changing `calendar.paths` triggers a full reload in `reread_config()`.
        cfg.calendars = vec![dir_b.to_string_lossy().into_owned()];
        config::install(cfg);
        reread_config();
        let after_path_change = Calendars::read().generation;
        assert_eq!(after_path_change, after_full + 1);
        assert_eq!(Calendars::read().files, 1);
        let events = Calendars::read()
            .occurrences(day(2026, 10, 12), day(2026, 10, 13))
            .occurrences;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].title, "BetaOne");

        // Subsequent `reread_config()` with the same new `calendar.paths` skips parsing again.
        fs::write(dir_b.join("b2.ics"), sample("b2", "BetaTwo")).unwrap();
        reread_config();
        assert_eq!(Calendars::read().generation, after_path_change);
        assert_eq!(Calendars::read().files, 1);
    }

    #[test]
    fn series_keeps_only_referenced_vtimezones_and_preserves_occurrences() {
        let vtimezone = |tzid: &str, location: &str| {
            format!(
                "BEGIN:VTIMEZONE\r\n\
                 TZID:{tzid}\r\n\
                 X-LIC-LOCATION:{location}\r\n\
                 BEGIN:STANDARD\r\n\
                 TZOFFSETFROM:+0000\r\n\
                 TZOFFSETTO:+0000\r\n\
                 TZNAME:STD\r\n\
                 DTSTART:19700101T000000\r\n\
                 END:STANDARD\r\n\
                 END:VTIMEZONE\r\n"
            )
        };

        let ics = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//test//EN\r\n{}{}{}{}{}{}{}END:VCALENDAR\r\n",
            vtimezone("Custom/NewYork", "America/New_York"),
            vtimezone("Custom/Tokyo", "Asia/Tokyo"),
            vtimezone("Custom/London", "Europe/London"),
            vtimezone("Custom/Unused", "Europe/Paris"),
            event(&[
                "UID:ny",
                "SUMMARY:NY Daily",
                "DTSTART;TZID=Custom/NewYork:20261001T090000",
                "DURATION:PT1H",
                "RRULE:FREQ=DAILY",
            ]),
            event(&[
                "UID:tokyo",
                "SUMMARY:Tokyo Daily",
                "DTSTART;TZID=Custom/Tokyo:20261001T090000",
                "DURATION:PT1H",
                "RRULE:FREQ=DAILY",
            ]),
            event(&[
                "UID:london",
                "SUMMARY:London Once",
                "DTSTART;TZID=Custom/London:20261005T120000",
                "DURATION:PT1H",
            ]),
        );

        let raw = parse(&ics).expect("a calendar");
        assert_eq!(raw.len(), 1);

        let split: Vec<ICalendar> = raw.clone().into_iter().flat_map(series).collect();
        assert_eq!(split.len(), 3);

        let tzids = |cal: &ICalendar| -> Vec<String> {
            cal.timezones()
                .filter_map(|tz| text(tz, &ICalendarProperty::Tzid))
                .collect()
        };
        assert_eq!(tzids(&split[0]), ["Custom/NewYork"]);
        assert_eq!(tzids(&split[1]), ["Custom/Tokyo"]);
        assert_eq!(tzids(&split[2]), ["Custom/London"]);

        let from = day(2026, 10, 5);
        let to = day(2026, 10, 7);
        assert_eq!(
            complete(&split, from, to, plus_two),
            complete(&raw, from, to, plus_two)
        );
    }

    #[test]
    fn series_prunes_vevent_bloat_properties_while_preserving_scheduling_and_display_data() {
        let ics = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//test//EN\r\n\
             BEGIN:VTIMEZONE\r\n\
             TZID:Custom/Zone\r\n\
             X-LIC-LOCATION:UTC\r\n\
             BEGIN:STANDARD\r\n\
             TZOFFSETFROM:+0000\r\n\
             TZOFFSETTO:+0000\r\n\
             TZNAME:UTC\r\n\
             DTSTART:19700101T000000\r\n\
             END:STANDARD\r\n\
             END:VTIMEZONE\r\n\
             {}\
             END:VCALENDAR\r\n",
            event(&[
                "UID:standup",
                "SUMMARY:Team Standup",
                "DESCRIPTION:Daily sync",
                "URL:https://meet.example.com/standup",
                "LOCATION:Room 1",
                "STATUS:CONFIRMED",
                "SEQUENCE:2",
                "DTSTART;TZID=Custom/Zone:20261001T090000",
                "DURATION:PT30M",
                "RRULE:FREQ=DAILY",
                "ATTENDEE;CN=Alice:mailto:alice@example.com",
                "ORGANIZER;CN=Bob:mailto:bob@example.com",
                "ATTACH:https://example.com/agenda.pdf",
                "COMMENT:Optional",
                "CATEGORIES:Work,Sync",
                "CONTACT:Bob",
                "RESOURCES:Projector",
                "RELATED-TO:parent-uid",
                "REQUEST-STATUS:2.0;Success",
                "CREATED:20260901T000000Z",
                "DTSTAMP:20260901T000000Z",
                "LAST-MODIFIED:20260902T000000Z",
                "X-ALT-DESC;FMTTYPE=text/html:<p>Daily sync</p>",
                "BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT10M\r\nDESCRIPTION:Reminder\r\nEND:VALARM",
            ]),
        );

        let raw = parse(&ics).expect("a calendar");
        let split: Vec<ICalendar> = raw.clone().into_iter().flat_map(series).collect();
        assert_eq!(split.len(), 1);

        let vevent = split[0]
            .components
            .iter()
            .find(|c| c.component_type == ICalendarComponentType::VEvent)
            .expect("vevent");

        for dropped in [
            ICalendarProperty::Attendee,
            ICalendarProperty::Organizer,
            ICalendarProperty::Attach,
            ICalendarProperty::Comment,
            ICalendarProperty::Categories,
            ICalendarProperty::Contact,
            ICalendarProperty::Resources,
            ICalendarProperty::RelatedTo,
            ICalendarProperty::RequestStatus,
            ICalendarProperty::Created,
            ICalendarProperty::Dtstamp,
            ICalendarProperty::LastModified,
        ] {
            assert!(
                vevent.property(&dropped).is_none(),
                "{dropped:?} not pruned"
            );
        }
        assert!(
            !vevent
                .entries
                .iter()
                .any(|entry| matches!(entry.name, ICalendarProperty::Other(_))),
            "Other/X- properties not pruned"
        );

        assert_eq!(
            text(vevent, &ICalendarProperty::Summary).as_deref(),
            Some("Team Standup")
        );
        assert_eq!(
            text(vevent, &ICalendarProperty::Description).as_deref(),
            Some("Daily sync")
        );
        assert_eq!(
            text(vevent, &ICalendarProperty::Url).as_deref(),
            Some("https://meet.example.com/standup")
        );
        assert_eq!(
            text(vevent, &ICalendarProperty::Location).as_deref(),
            Some("Room 1")
        );
        assert!(vevent.property(&ICalendarProperty::Rrule).is_some());

        // VTimezone X-LIC-LOCATION and VAlarm remain intact.
        let vtz = split[0]
            .components
            .iter()
            .find(|c| c.component_type == ICalendarComponentType::VTimezone)
            .expect("vtimezone");
        assert!(
            vtz.entries
                .iter()
                .any(|entry| matches!(entry.name, ICalendarProperty::Other(_)))
        );
        let valarm = split[0]
            .components
            .iter()
            .find(|c| c.component_type == ICalendarComponentType::VAlarm)
            .expect("valarm");
        assert!(valarm.property(&ICalendarProperty::Trigger).is_some());

        let from = day(2026, 10, 5);
        let to = day(2026, 10, 7);
        assert_eq!(
            complete(&split, from, to, plus_two),
            complete(&raw, from, to, plus_two)
        );
        let span = (
            instant(at(from, 0, 0), &plus_two).unwrap(),
            instant(at(to, 0, 0), &plus_two).unwrap(),
        );
        assert_eq!(
            reminded(&split, span, plus_two),
            reminded(&raw, span, plus_two)
        );
    }

    #[test]
    fn compact_window_serves_in_horizon_and_rereads_on_mtime_or_horizon_shift() {
        let root = env::temp_dir().join(format!("kanade-cal-window-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("work.ics");
        let write_ics = |summary: &str, dt: &str| {
            fs::write(
                &path,
                format!(
                    "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:1\r\nSUMMARY:{summary}\r\nDTSTART:{dt}\r\nDURATION:PT1H\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
                ),
            )
            .unwrap();
        };

        let anchor = day(2026, 10, 10);
        write_ics("InWindow", "20261012T100000");

        let (window, sources) =
            project_window(std::slice::from_ref(&path), anchor, None, clock::local_time);
        let service = Calendars {
            generation: 1,
            found: 1,
            files: 1,
            upcoming: Upcoming::default(),
            window: Some(window),
            sources: sources.into(),
        };

        // In-window query succeeds from the compact projection without retaining ICalendar ASTs.
        let found = service
            .occurrences(day(2026, 10, 12), day(2026, 10, 13))
            .occurrences;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "InWindow");

        // Changing file contents/size invalidates the cached stamp and triggers on-demand re-read.
        write_ics("UpdatedTitleAfterMtimeChange", "20261012T100000");
        let refreshed = service
            .occurrences(day(2026, 10, 12), day(2026, 10, 13))
            .occurrences;
        assert_eq!(refreshed.len(), 1);
        assert_eq!(refreshed[0].title, "UpdatedTitleAfterMtimeChange");

        // Horizon shift outside [anchor - 45d, anchor + 120d) re-reads from disk on demand.
        write_ics("FarFuture", "20280501T100000");
        let far = service
            .occurrences(day(2028, 5, 1), day(2028, 5, 2))
            .occurrences;
        assert_eq!(far.len(), 1);
        assert_eq!(far[0].title, "FarFuture");

        let _ = fs::remove_dir_all(&root);
    }
}
