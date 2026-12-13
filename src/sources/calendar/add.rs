//! An event typed into the Calendar Surface (ADR 0045), kept as an iCalendar file of its own in
//! `$XDG_DATA_HOME/kanade/events`, one file per event, which the `calendar` Module reads like any
//! other. The text is `[dates ][start[-end] ]title[@place][!reminder][*repeat]`, a date as
//! `2026-10-15` and a time as `14:30`: with no date it is the chosen day, with no time the event
//! lasts the day, with a start alone it lasts an hour. A date range `2026-10-15..2026-10-17` makes
//! it last several days: the last day twice over for an all-day event, or the end time on the last
//! day for a timed one. `@` gives a place, `!15m` (or `!1h`) a reminder before the start,
//! `*daily`, `*weekly`, `*weekdays`, `*monthly` or `*yearly` a repeat, and `~Europe/Berlin` the time
//! zone of a timed event. With no zone the times are floating and keep their wall time. Changing
//! one rewrites its SUMMARY, DTSTART, DTEND, LOCATION, RRULE and reminder, and keeps what else the
//! file holds (ADR 0113); its zone is kept, not changed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};

use calcard::common::timezone::Tz;
use calcard::icalendar::{
    ICalendarComponentType, ICalendarFrequency, ICalendarProperty, ICalendarRecurrenceRule,
    ICalendarWeekday,
};

use super::{Occurrence, Trigger, data_home};
use crate::atomic::{self, Mode};
use crate::clock;
use crate::sources::ical::{escape, line};

const PRODID: &str = "-//Kanade//Calendar//EN";

// ends the UID of every event typed here, ahead of which is the name of its file
const DOMAIN: &str = "@kanade";

// under the XDG data directory
const DIRECTORY: &str = "kanade/events";

// a title longer is no title, and would fold into many lines
const TITLE: usize = 200;

// a place longer is no place, and would fold into many lines
const PLACE: usize = 200;

// the most a reminder may be before the start, a week
const REMIND: i64 = 7 * 24 * 60;

// how long an event with a start and no end lasts
const HOUR: TimeDelta = TimeDelta::hours(1);

static ADDED: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, PartialEq, Eq)]
pub struct Event {
    title: String,
    when: When,
    location: Option<String>,

    // minutes before the start
    reminder: Option<i64>,
    repeat: Option<Repeat>,

    // the iCalendar zone a timed event is in, none to keep its wall time
    zone: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum When {
    Day(NaiveDate),

    // the first and last day, both included
    Days(NaiveDate, NaiveDate),
    Span(NaiveDateTime, NaiveDateTime),
}

// a repeat Kanade writes, the only rules the field can say
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repeat {
    Daily,
    Weekly,
    Weekdays,
    Monthly,
    Yearly,
}

impl Repeat {
    fn word(self) -> &'static str {
        match self {
            Repeat::Daily => "daily",
            Repeat::Weekly => "weekly",
            Repeat::Weekdays => "weekdays",
            Repeat::Monthly => "monthly",
            Repeat::Yearly => "yearly",
        }
    }

    fn rule(self) -> &'static str {
        match self {
            Repeat::Daily => "FREQ=DAILY",
            Repeat::Weekly => "FREQ=WEEKLY",
            Repeat::Weekdays => "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            Repeat::Monthly => "FREQ=MONTHLY",
            Repeat::Yearly => "FREQ=YEARLY",
        }
    }

    // the repeat a word says
    fn of(word: &str) -> Option<Self> {
        [
            Repeat::Daily,
            Repeat::Weekly,
            Repeat::Weekdays,
            Repeat::Monthly,
            Repeat::Yearly,
        ]
        .into_iter()
        .find(|repeat| repeat.word() == word)
    }
}

/*
 * the word for a rule the field can say, none for one it cannot; other parts (an UNTIL, a COUNT,
 * the parts a restarted rule writes out) do not hide it, as a repeat is only rewritten when it
 * changes, and then only from one Kanade wrote whole
 */
pub(super) fn say_rule(rule: &ICalendarRecurrenceRule) -> Option<&'static str> {
    let days = rule.byday.as_slice();
    let weekdays = days.iter().all(|day| day.ordwk.is_none())
        && days.iter().map(|day| day.weekday).eq([
            ICalendarWeekday::Monday,
            ICalendarWeekday::Tuesday,
            ICalendarWeekday::Wednesday,
            ICalendarWeekday::Thursday,
            ICalendarWeekday::Friday,
        ]);

    let repeat = match rule.freq {
        ICalendarFrequency::Daily => Repeat::Daily,
        ICalendarFrequency::Weekly if weekdays => Repeat::Weekdays,
        ICalendarFrequency::Weekly => Repeat::Weekly,
        ICalendarFrequency::Monthly => Repeat::Monthly,
        ICalendarFrequency::Yearly => Repeat::Yearly,
        _ => return None,
    };

    Some(repeat.word())
}

// where the events added here are, for the calendar to read
pub fn directory() -> Option<PathBuf> {
    data_home().map(|home| home.join(DIRECTORY))
}

// `text` as an event on `day`, or what to correct in it
pub fn parse(text: &str, day: NaiveDate) -> Result<Event, String> {
    let text = text.trim();
    let (first, rest) = split(text);

    // a first word that starts like a date is meant as one, so a typo in it is said, not made a title
    let (dates, text) = if date_like(first) {
        (dates(first)?, rest.trim())
    } else {
        ((day, day), text)
    };

    let (first, rest) = split(text);

    // the same for a time
    let (text, when) =
        if first.starts_with(|char: char| char.is_ascii_digit()) && first.contains(':') {
            (rest.trim(), span(first, dates)?)
        } else {
            (text, all_day(dates))
        };

    let Said {
        title,
        location,
        reminder,
        repeat,
        zone,
    } = extras(text)?;

    if title.is_empty() {
        return Err(String::from("Give it a title"));
    }
    if title.chars().count() > TITLE {
        return Err(format!("Keep the title under {TITLE} letters"));
    }
    if location
        .as_ref()
        .is_some_and(|place| place.chars().count() > PLACE)
    {
        return Err(format!("Keep the place under {PLACE} letters"));
    }
    if zone.is_some() && !matches!(when, When::Span(..)) {
        return Err(String::from("A time zone needs a time"));
    }

    Ok(Event {
        title,
        when,
        location,
        reminder,
        repeat,
        zone,
    })
}

// the days an all-day event with no time lasts
fn all_day((from, to): (NaiveDate, NaiveDate)) -> When {
    match from == to {
        true => When::Day(from),
        false => When::Days(from, to),
    }
}

/*
 * the title, then the place after `@`, the reminder after `!` and the repeat after `*`, each a
 * token of its own at the end: `Dentist @Clinic !15m *weekly`. A marker not at the start of a word,
 * or with nothing after it, is part of the title
 */
fn extras(text: &str) -> Result<Said, String> {
    let mut rest = text.trim().to_owned();

    let repeat = match take(&mut rest, '*', true) {
        Some(word) => Some(repeat_of(&word)?),
        None => None,
    };
    let reminder = match take(&mut rest, '!', true) {
        Some(word) => Some(minutes(&word)?),
        None => None,
    };
    // before the place, whose words may hold a tilde: the zone is the last one at a word start
    let zone = match take(&mut rest, '~', true) {
        Some(word) => Some(zone_of(&word)?),
        None => None,
    };

    // `@` with nothing, or a space, after it is no place: a title may hold one
    let location = match token(&rest, '@') {
        Some((_, after)) if !after.starts_with(char::is_whitespace) && !after.trim().is_empty() => {
            take(&mut rest, '@', false).map(|place| place.trim().to_owned())
        }
        _ => None,
    };

    Ok(Said {
        title: rest.trim().to_owned(),
        location,
        reminder,
        repeat,
        zone,
    })
}

// what the text after the times says
struct Said {
    title: String,
    location: Option<String>,
    reminder: Option<i64>,
    repeat: Option<Repeat>,
    zone: Option<String>,
}

// the word after the last `mark` at the start of a word in `text`, taken off it; none for a
// marker that is not there, or, for `word`, one whose word has a space in it
fn take(text: &mut String, mark: char, word: bool) -> Option<String> {
    let (before, after) = token(text, mark)?;

    if word && after.contains(char::is_whitespace) {
        return None;
    }

    let after = after.to_owned();
    let before = before.trim_end().to_owned();
    *text = before;
    Some(after)
}

// what follows the last `mark` at the start of a word in `text`, and what is before it
fn token(text: &str, mark: char) -> Option<(&str, &str)> {
    let at = text
        .char_indices()
        .rev()
        .find(|(at, char)| {
            *char == mark && (*at == 0 || text[..*at].ends_with(char::is_whitespace))
        })
        .map(|(at, _)| at)?;

    Some((&text[..at], &text[at + mark.len_utf8()..]))
}

// a zone calcard knows, by its canonical iCalendar name: no alias, fixed offset or permissive form
fn zone_of(word: &str) -> Result<String, String> {
    match word.parse::<Tz>() {
        Ok(Tz::Tz(zone)) if zone.name() == word && canonical(word) => Ok(word.to_owned()),
        _ => Err(format!(
            "{word} is not a canonical time zone, like Europe/Berlin"
        )),
    }
}

/*
 * whether `word` is shaped like a tzdb name, so calcard's permissive aliases (a leading slash and
 * a colon, a Windows name) and tzdb links (`US/Eastern`) are not taken for zones: a known root
 * and one or more plain components, or UTC or GMT alone
 */
fn canonical(word: &str) -> bool {
    let roots = [
        "Africa",
        "America",
        "Antarctica",
        "Arctic",
        "Asia",
        "Atlantic",
        "Australia",
        "Etc",
        "Europe",
        "Indian",
        "Pacific",
    ];
    let mut parts = word.split('/');
    let Some(first) = parts.next() else {
        return false;
    };

    if matches!(first, "UTC" | "GMT") {
        return parts.next().is_none();
    }
    if !roots.contains(&first) {
        return false;
    }

    let rest: Vec<_> = parts.collect();

    !rest.is_empty()
        && rest.iter().all(|part| {
            !part.is_empty()
                && part.chars().all(|char| {
                    char.is_ascii_alphanumeric() || matches!(char, '_' | '-' | '+' | '.')
                })
        })
}

fn repeat_of(word: &str) -> Result<Repeat, String> {
    match word.to_ascii_lowercase().as_str() {
        "daily" => Ok(Repeat::Daily),
        "weekly" => Ok(Repeat::Weekly),
        "weekdays" => Ok(Repeat::Weekdays),
        "monthly" => Ok(Repeat::Monthly),
        "yearly" => Ok(Repeat::Yearly),
        _ => Err(format!(
            "{word} is not a repeat: *daily, *weekly, *weekdays, *monthly or *yearly"
        )),
    }
}

// `15m` or `1h`, minutes before
fn minutes(word: &str) -> Result<i64, String> {
    let (number, unit) = match word.strip_suffix('m') {
        Some(number) => (number, 1),
        None => match word.strip_suffix('h') {
            Some(number) => (number, 60),
            None => return Err(format!("{word} is not a reminder, like 15m or 1h")),
        },
    };
    let count: i64 = number
        .parse()
        .map_err(|_| format!("{word} is not a reminder, like 15m or 1h"))?;
    let minutes = count.saturating_mul(unit);

    (0..=REMIND)
        .contains(&minutes)
        .then_some(minutes)
        .ok_or_else(|| format!("A reminder is up to {} hours before", REMIND / 60))
}

fn split(text: &str) -> (&str, &str) {
    text.split_once(char::is_whitespace).unwrap_or((text, ""))
}

/*
 * whether `word` is meant as a date: four digits and a dash start it (so `2026-10`, `2026-1-5`),
 * or it is only digits and two or more dashes or slashes (`10/15/2026`). A word with a colon is
 * a time's, said as one. A range is judged by its first date
 */
fn date_like(word: &str) -> bool {
    let word = word.split_once("..").map_or(word, |(first, _)| first);
    let bytes = word.as_bytes();
    let year = bytes.len() > 4 && bytes[..4].iter().all(u8::is_ascii_digit) && bytes[4] == b'-';
    let marks = word
        .chars()
        .filter(|char| matches!(char, '-' | '/'))
        .count();
    let plain = word
        .chars()
        .all(|char| char.is_ascii_digit() || matches!(char, '-' | '/'));

    !word.contains(':') && (year || (plain && marks >= 2))
}

// `2026-10-15`, or `2026-10-15..2026-10-17`, only as written with four, two and two digits
fn dates(text: &str) -> Result<(NaiveDate, NaiveDate), String> {
    let (from, to) = match text.split_once("..") {
        Some((from, to)) => (date(from)?, date(to)?),
        None => (date(text)?, date(text)?),
    };

    (from <= to)
        .then_some((from, to))
        .ok_or_else(|| String::from("It ends before it starts"))
}

// `2026-10-15`, only as written with four, two and two digits
fn date(text: &str) -> Result<NaiveDate, String> {
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(at, byte)| {
            matches!(at, 4 | 7) == (*byte == b'-') && (matches!(at, 4 | 7) || byte.is_ascii_digit())
        });

    shaped
        .then(|| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok())
        .flatten()
        .ok_or_else(|| format!("{text} is not a date, like 2026-10-15"))
}

// `14:30` or `14:30-15:45` on the days `(from, to)`, the end on the last day
fn span(text: &str, (from, to): (NaiveDate, NaiveDate)) -> Result<When, String> {
    let time = |text: &str| {
        NaiveTime::parse_from_str(text, "%H:%M")
            .map_err(|_| format!("{text} is not a time, like 14:30"))
    };
    let (start, end) = match text.split_once('-') {
        Some((start, end)) => (time(start)?, Some(time(end)?)),
        None => (time(text)?, None),
    };

    let start = from.and_time(start);
    let end = match end {
        Some(end) if to > from => to.and_time(end),
        Some(end) if end <= start.time() => return Err(String::from("It ends before it starts")),
        Some(end) => from.and_time(end),
        None => start + HOUR,
    };

    (end > start)
        .then_some(When::Span(start, end))
        .ok_or_else(|| String::from("It ends before it starts"))
}

// the name of the file an event's UID points to, none for a UID not made here; a file elsewhere
// may carry any UID, so only what this makes names a path
pub fn stem(uid: &str) -> Option<&str> {
    uid.strip_suffix(DOMAIN).filter(|stem| {
        !stem.is_empty()
            && stem.len() <= 64
            && stem
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
    })
}

// the name of the file in `events`, the events directory, that `file` is, none for any other file
pub fn named<'a>(file: &'a Path, events: Option<&Path>) -> Option<&'a str> {
    let stem = file.file_stem()?.to_str()?;

    (events.is_some()
        && file.parent() == events
        && file.extension().is_some_and(|extension| extension == "ics")
        && self::stem(&uid(stem)) == Some(stem))
    .then_some(stem)
}

// the UID of the event kept in file `stem`
pub fn uid(stem: &str) -> String {
    format!("{stem}{DOMAIN}")
}

/*
 * the event as typed again, to change it, its date first so the change can move it, then its place,
 * reminder and repeat as the file writes them. A zoned event is said in its own zone, so its wall
 * time survives the way a floating one's does. An end an hour after the start is the start alone,
 * as typed; an end on another day is said with the dates both ways
 */
pub fn text(event: &Occurrence) -> String {
    let (start, end) = event_times(event);
    let hour = end == start + HOUR;
    let day = start.format("%Y-%m-%d");
    let last = end.date().pred_opt();

    let mut text = match (event.all_day, event.moment() || hour) {
        (true, _) => match last.filter(|last| *last > start.date()) {
            Some(last) => format!("{day}..{} {}", last.format("%Y-%m-%d"), event.title),
            None => format!("{day} {}", event.title),
        },
        (false, true) => format!("{day} {} {}", start.format("%H:%M"), event.title),
        (false, false) if end.date() == start.date() => format!(
            "{day} {}-{} {}",
            start.format("%H:%M"),
            end.format("%H:%M"),
            event.title
        ),
        (false, false) => format!(
            "{day}..{} {}-{} {}",
            end.format("%Y-%m-%d"),
            start.format("%H:%M"),
            end.format("%H:%M"),
            event.title
        ),
    };

    if let Some(location) = &event.location {
        text.push_str(&format!(" @{location}"));
    }
    if let Some(alarm) = say_alarm(&event.alarms) {
        text.push_str(&format!(" !{alarm}"));
    }
    if let Some(word) = event.repeat.and_then(Repeat::of) {
        text.push_str(&format!(" *{}", word.word()));
    }
    if let Some(zone) = event_zone(event) {
        text.push_str(&format!(" ~{zone}"));
    }

    text
}

// the reminder a set of alarms is, in minutes before the start, none for one the field cannot say
fn alarm_minutes(alarms: &[Trigger]) -> Option<i64> {
    match alarms {
        [Trigger::Start(seconds)] if *seconds <= 0 && seconds % 60 == 0 => Some(-seconds / 60),
        _ => None,
    }
}

fn say_alarm(alarms: &[Trigger]) -> Option<String> {
    let minutes = alarm_minutes(alarms)?;

    Some(match (minutes, minutes % 60) {
        (0, _) => String::from("0m"),
        (minutes, 0) => format!("{}h", minutes / 60),
        _ => format!("{minutes}m"),
    })
}

// the event as a file of its own; the calendar sees it once the watch reads the directory again
pub fn save(event: &Event) -> io::Result<()> {
    let uid = format!(
        "{:x}-{:x}-{:x}",
        clock::unix_seconds(),
        process::id(),
        ADDED.fetch_add(1, Ordering::Relaxed)
    );

    write(&uid, event)
}

/*
 * why a change or a removal was refused, in words for the field: the file is left as it was
 */
#[derive(Debug)]
struct Refused(&'static str);

impl std::fmt::Display for Refused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for Refused {}

pub const CHANGED: &str = "Changed elsewhere";
const UNSAFE: &str = "Its file holds more than Kanade can change safely";
const UNSAID: &str = "The field cannot say this event; change its file";
const ZONE: &str = "Changing the time zone is not supported; change its file";
const SPAN: &str = "Its time zone does not cover that date; change its file";

fn refuse(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, Refused(why))
}

// what went wrong in `doing`, for the Surface: a refusal as it is said, any other error named
pub fn say(error: &io::Error, doing: &str) -> String {
    match error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<Refused>())
    {
        Some(refused) => refused.0.to_owned(),
        None => format!("Could not {doing}: {error}"),
    }
}

// a file larger is no event of ours
const LARGEST: u64 = 1 << 20;

/*
 * `event` in place of the one in file `stem`, which must still be as `was` showed it: the file is
 * read, checked and rewritten keeping all it holds besides SUMMARY, DTSTART and DTEND
 */
pub fn replace(stem: &str, event: &Event, was: &Occurrence) -> io::Result<()> {
    replace_in(&events()?, stem, event, was, clock::local_time)
}

// the file of event `stem` removed, if it is still as `was` showed it
pub fn remove(stem: &str, was: &Occurrence) -> io::Result<()> {
    remove_in(&events()?, stem, was, clock::local_time)
}

// the event in file `stem` re-read from disk, if it is still owned, typable, and valid
pub fn reread(stem: &str) -> Option<Occurrence> {
    reread_in(&events().ok()?, stem, clock::local_time)
}

fn reread_in(
    dir: &Path,
    stem: &str,
    local: impl Fn(i64) -> Option<NaiveDateTime>,
) -> Option<Occurrence> {
    let path = file_in(dir, stem).ok()?;
    let text = current(&path).ok()?;
    let read = super::parse(&text).ok()?;

    if !super::kept_here(&path, &read, Some(dir)) {
        return None;
    }

    let calendars: Vec<_> = read.into_iter().flat_map(super::series).collect();
    let event = calendars
        .iter()
        .flat_map(|calendar| &calendar.components)
        .find(|component| {
            component.component_type == ICalendarComponentType::VEvent
                && super::text(component, &ICalendarProperty::Uid)
                    .as_deref()
                    .and_then(self::stem)
                    == Some(stem)
        })?;

    let date = super::start_of(event)?.to_date_time()?.date_time.date();
    let last = date.succ_opt().unwrap_or(date);
    let found = super::occurrences(&calendars, date, last, local);
    let fresh = found
        .occurrences
        .into_iter()
        .find(|now| now.added.as_ref().is_some_and(|added| added.stem == stem))?;

    if !typable(&fresh) {
        return None;
    }

    Some(fresh)
}

fn events() -> io::Result<PathBuf> {
    directory().ok_or_else(|| io::Error::other("no data directory"))
}

fn replace_in(
    dir: &Path,
    stem: &str,
    event: &Event,
    was: &Occurrence,
    local: impl Fn(i64) -> Option<NaiveDateTime>,
) -> io::Result<()> {
    let path = file_in(dir, stem)?;
    let text = current(&path)?;

    check(&text, (dir, &path), stem, was, local)?;

    // the field holds one date and HH:MM times: an event it cannot say would be cut to fit
    if !typable(was) {
        return Err(refuse(UNSAID));
    }

    // a zone is kept as it is: rewriting its definition is the file's business
    if event.zone.as_deref() != event_zone(was) {
        return Err(refuse(ZONE));
    }

    let text = rewrite(&text, &uid(stem), event, was)?;

    atomic::write(&path, text.as_bytes(), Mode::Private)
}

fn remove_in(
    dir: &Path,
    stem: &str,
    was: &Occurrence,
    local: impl Fn(i64) -> Option<NaiveDateTime>,
) -> io::Result<()> {
    let path = file_in(dir, stem)?;

    check(&current(&path)?, (dir, &path), stem, was, local)?;

    fs::remove_file(path)
}

fn file(stem: &str) -> io::Result<PathBuf> {
    file_in(&events()?, stem)
}

// the file of event `stem` in `dir`; only a name this makes is one
fn file_in(dir: &Path, stem: &str) -> io::Result<PathBuf> {
    if self::stem(&uid(stem)) != Some(stem) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }

    Ok(dir.join(format!("{stem}.ics")))
}

// what the file holds now; one gone is one changed elsewhere
fn current(path: &Path) -> io::Result<String> {
    let read = || {
        if fs::metadata(path)?.len() > LARGEST {
            return Err(refuse(UNSAFE));
        }

        fs::read_to_string(path)
    };

    read().map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => refuse(CHANGED),
        io::ErrorKind::InvalidData if error.get_ref().is_none() => refuse(UNSAFE),
        _ => error,
    })
}

/*
 * `text` must parse back to the same event: the field says one date and HH:MM times, so it cannot
 * preserve seconds, an all-day title that looks like a time, or an end the shape of `text` leaves
 * out. A zone is said only when the event has one, and must be the same one. Missing or overlong
 * titles are left for the field to supply
 */
fn typable(was: &Occurrence) -> bool {
    let title = was.title.trim();
    let given = !title.is_empty() && title.chars().count() <= TITLE;
    let shape = Occurrence {
        title: if given {
            title.to_owned()
        } else {
            String::from("x")
        },
        ..was.clone()
    };
    let Ok(typed) = parse(&text(&shape), was.start.date()) else {
        return false;
    };
    // what the field cannot say is left out of the text, and the file keeps it, unless changed
    let repeat = was.repeat.and_then(Repeat::of);
    let reminder = alarm_minutes(&was.alarms);

    (!given || typed.title == title)
        && match typed.when {
            When::Day(day) => {
                was.all_day
                    && was.start == day.and_time(NaiveTime::MIN)
                    && day
                        .succ_opt()
                        .is_some_and(|next| was.end == next.and_time(NaiveTime::MIN))
            }
            When::Days(first, last) => {
                was.all_day
                    && was.start == first.and_time(NaiveTime::MIN)
                    && last
                        .succ_opt()
                        .is_some_and(|next| was.end == next.and_time(NaiveTime::MIN))
            }
            When::Span(start, end) => !was.all_day && event_times(was) == (start, end),
        }
        && typed.location == was.location
        && typed.reminder == reminder
        && typed.repeat == repeat
        && typed.zone.as_deref() == event_zone(was)
}

// the iCalendar zone an event added here was written in, none for a floating one
fn event_zone(event: &Occurrence) -> Option<&str> {
    event.added.as_ref().and_then(|added| added.zone.as_deref())
}

// the wall time of `seconds` in `zone`, none for a zone with no rules
fn wall(seconds: i64, zone: Tz) -> Option<NaiveDateTime> {
    let at = DateTime::from_timestamp(seconds, 0)?;

    match zone {
        Tz::Tz(zone) => Some(at.with_timezone(&zone).naive_local()),
        Tz::Fixed(offset) => Some(at.with_timezone(&offset).naive_local()),
        Tz::Floating => None,
    }
}

// the event's start and end as its own zone reads them, or as the local clock does
fn event_times(event: &Occurrence) -> (NaiveDateTime, NaiveDateTime) {
    event_zone(event)
        .and_then(|zone| zone.parse::<Tz>().ok())
        .and_then(|zone| Some((wall(event.span.0, zone)?, wall(event.span.1, zone)?)))
        .unwrap_or((event.start, event.end))
}

/*
 * whether `text`, the file of event `stem` in `dir`, still holds the event as `was` showed it: its
 * title, start and end, read the way the calendar reads them, so a time written with a zone
 * compares as it showed. Then whether it is Kanade's by the rule that read it as such, so a file
 * merged by hand with another UID's event is not
 */
fn check(
    text: &str,
    (dir, path): (&Path, &Path),
    stem: &str,
    was: &Occurrence,
    local: impl Fn(i64) -> Option<NaiveDateTime>,
) -> io::Result<()> {
    let Ok(read) = super::parse(text) else {
        return Err(refuse(CHANGED));
    };
    let owned = super::kept_here(path, &read, Some(dir));

    let calendars: Vec<_> = read.into_iter().flat_map(super::series).collect();
    let last = was.end.date().max(was.start.date());
    let found = super::occurrences(
        &calendars,
        was.start.date(),
        last.succ_opt().unwrap_or(last),
        local,
    );
    let same = found.occurrences.iter().any(|now| {
        now.added.as_ref().is_some_and(|added| added.stem == stem)
            && (&now.title, now.start, now.end, now.span, now.all_day)
                == (&was.title, was.start, was.end, was.span, was.all_day)
    });

    match (same, owned) {
        (false, _) => Err(refuse(CHANGED)),
        (true, false) => Err(refuse(UNSAFE)),
        (true, true) => Ok(()),
    }
}

// the properties a change would break or lose the meaning of
const NOT_CHANGED: [&str; 5] = ["RDATE", "EXRULE", "EXDATE", "RECURRENCE-ID", "DURATION"];

/*
 * update SUMMARY, DTSTART, DTEND, LOCATION, RRULE and the reminder of `uid`, preserving every other
 * line and its place. A place, repeat or reminder the field did not change is left as the file has
 * it, so one changed elsewhere is kept. Refuse other events, mismatched UIDs, repeats' exceptions,
 * durations, or zoned times rather than lose or guess at data
 */
fn rewrite(text: &str, uid: &str, event: &Event, was: &Occurrence) -> io::Result<String> {
    let lines = unfold(text);

    let mut open: Vec<String> = Vec::new();
    let (mut events, mut uids) = (0, 0);
    let (mut summary, mut start, mut end, mut last) = (None, None, None, None);
    let (mut location, mut repeat) = (None, None);
    let mut alarms: Vec<(usize, usize)> = Vec::new();
    let (mut alarm, mut trigger, mut action) = (None, None, None);

    for (at, content) in lines.iter().enumerate() {
        let split = content.find([':', ';']).ok_or(refuse(UNSAFE))?;
        let (name, after) = content.split_at(split);
        let name = name.to_ascii_uppercase();
        let value = after
            .strip_prefix(':')
            .map(|value| value.trim().to_ascii_uppercase());

        match (name.as_str(), value) {
            ("BEGIN", Some(kind)) => {
                let allowed = match kind.as_str() {
                    "VCALENDAR" => open.is_empty(),
                    "VEVENT" => open == ["VCALENDAR"],
                    "VALARM" => open == ["VCALENDAR", "VEVENT"],
                    _ => !open.is_empty(),
                };

                if !allowed {
                    return Err(refuse(UNSAFE));
                }
                events += usize::from(kind == "VEVENT");
                alarm = (kind == "VALARM").then_some(at);
                open.push(kind);
            }
            ("END", Some(kind)) => {
                if open.pop() != Some(kind.clone()) {
                    return Err(refuse(UNSAFE));
                }
                match kind.as_str() {
                    "VEVENT" => last = Some(at),
                    "VALARM" => {
                        let Some(begin) = alarm.take() else {
                            return Err(refuse(UNSAFE));
                        };
                        alarms.push((begin, at));
                    }
                    _ => {}
                }
            }
            ("BEGIN" | "END", None) => return Err(refuse(UNSAFE)),
            (name, _) if open == ["VCALENDAR", "VEVENT"] => {
                let slot = match name {
                    "SUMMARY" => Some(&mut summary),
                    "DTSTART" => Some(&mut start),
                    "DTEND" => Some(&mut end),
                    "LOCATION" => Some(&mut location),
                    "RRULE" => Some(&mut repeat),
                    "UID" => {
                        uids += 1;
                        if after.strip_prefix(':').map(str::trim) != Some(uid) {
                            return Err(refuse(UNSAFE));
                        }
                        None
                    }
                    other if NOT_CHANGED.contains(&other) => return Err(refuse(UNSAFE)),
                    _ => None,
                };

                if let Some(slot) = slot
                    && slot.replace(at).is_some()
                {
                    return Err(refuse(UNSAFE));
                }
            }
            (name, value) if open == ["VCALENDAR", "VEVENT", "VALARM"] => match name {
                "TRIGGER" => {
                    if trigger.replace(at).is_some() {
                        return Err(refuse(UNSAFE));
                    }
                }
                "ACTION" => action = value,
                _ => {}
            },
            _ => {}
        }
    }

    // one event of this UID, in a calendar, with a start whose times Kanade writes
    let (Some(start), Some(last), true) =
        (start, last, open.is_empty() && events == 1 && uids == 1)
    else {
        return Err(refuse(UNSAFE));
    };
    for at in [Some(start), end].into_iter().flatten() {
        if !writable(&lines[at], event_zone(was)) {
            return Err(refuse(UNSAFE));
        }
    }

    let write_location = (event.location != was.location).then_some(event.location.as_deref());
    let write_repeat = (event.repeat != was.repeat.and_then(Repeat::of)).then_some(event.repeat);
    let write_alarm = (event.reminder != alarm_minutes(&was.alarms)).then_some(event.reminder);

    // a later occurrence of a repeat is not the event: changing it would move the whole series
    if repeat.is_some() && !names_start(&lines[start], was) {
        return Err(refuse(UNSAID));
    }

    // a rule the field cannot say whole (an UNTIL, a COUNT) is kept unless the repeat changes,
    // and then only when it is one Kanade wrote
    if let Some(at) = repeat
        && matches!(write_repeat, Some(Some(_)))
    {
        let value = lines[at]
            .split_once(':')
            .map(|(_, value)| value.trim().to_ascii_uppercase())
            .unwrap_or_default();

        if ![
            Repeat::Daily,
            Repeat::Weekly,
            Repeat::Weekdays,
            Repeat::Monthly,
            Repeat::Yearly,
        ]
        .into_iter()
        .any(|repeat| repeat.rule() == value)
        {
            return Err(refuse(UNSAFE));
        }
    }

    // a reminder changes only a file with one plain alarm, or one with none
    if write_alarm.is_some() {
        if alarms.len() > 1 {
            return Err(refuse(UNSAFE));
        }
        if alarms.len() == 1 {
            let shown = matches!(action.as_deref(), Some("DISPLAY" | "AUDIO"));
            let plain = trigger.is_some_and(|at| plain_trigger(&lines[at]));

            if !shown || !plain {
                return Err(refuse(UNSAFE));
            }
        }
    }

    let timezone = regenerated(&lines, event, was)?;
    let mut out = String::with_capacity(text.len() + 128);
    let when = when_lines(&event.when, event.zone.as_deref());
    let insert = alarms.first().map_or(last, |(begin, _)| *begin);
    let mut skipping = None;

    for (at, content) in lines.iter().enumerate() {
        // a definition that no longer covers the event is written again in its place
        if let Some((begin, end, block)) = &timezone {
            if at == *begin {
                block.iter().for_each(|content| line(&mut out, content));
            }
            if (*begin..=*end).contains(&at) {
                continue;
            }
        }

        // what the file has no line for goes before its reminders, or at the end of the event
        if at == insert {
            if location.is_none()
                && let Some(Some(place)) = write_location
            {
                line(&mut out, &location_line(place));
            }
            if repeat.is_none()
                && let Some(Some(rule)) = write_repeat
            {
                line(&mut out, &rrule_line(rule));
            }
            if alarms.is_empty()
                && let Some(Some(minutes)) = write_alarm
            {
                alarm_lines(&event.title, minutes)
                    .into_iter()
                    .for_each(|content| line(&mut out, &content));
            }
        }

        if skipping.is_some_and(|end| at <= end) {
            continue;
        }
        skipping = None;

        // a reminder taken away is its whole alarm
        if write_alarm == Some(None)
            && let Some((begin, end)) = alarms.first()
            && at == *begin
        {
            skipping = Some(*end);
            continue;
        }

        // a title that was missing goes at the end of the event, after its reminders
        if at == last && summary.is_none() {
            line(&mut out, &title_line(&event.title));
        }

        match at {
            // both times where DTSTART was, so a missing DTEND has a place and none stays twice
            _ if at == start => when.iter().for_each(|content| line(&mut out, content)),
            _ if Some(at) == end => {}
            _ if Some(at) == summary => line(&mut out, &title_line(&event.title)),
            _ if Some(at) == location => match write_location {
                Some(Some(place)) => line(&mut out, &location_line(place)),
                Some(None) => {}
                None => line(&mut out, content),
            },
            _ if Some(at) == repeat => match write_repeat {
                Some(Some(rule)) => line(&mut out, &rrule_line(rule)),
                Some(None) => {}
                None => line(&mut out, content),
            },
            _ if Some(at) == trigger => match write_alarm {
                Some(Some(minutes)) => line(&mut out, &trigger_line(minutes)),
                _ => line(&mut out, content),
            },
            _ => line(&mut out, content),
        }
    }

    Ok(out)
}

/*
 * the VTIMEZONE to write when the event moves to another year, as calcard defines it for the new
 * span, or a refusal when the file's definition is not one Kanade can safely replace: one block of
 * this event's zone, and no other zone named outside it. None when the years do not change
 */
fn regenerated(
    lines: &[String],
    event: &Event,
    was: &Occurrence,
) -> io::Result<Option<(usize, usize, Vec<String>)>> {
    let Some(zone) = event_zone(was) else {
        return Ok(None);
    };
    let (was_start, was_end) = event_times(was);
    let (start, end) = match &event.when {
        When::Span(start, end) => (*start, *end),
        _ => return Ok(None),
    };
    if was_start.year() == start.year() && was_end.year() == end.year() {
        return Ok(None);
    }

    let mut block = None;
    let (mut open, mut tzid) = (None, None);

    for (at, content) in lines.iter().enumerate() {
        let upper = content.to_ascii_uppercase();

        match upper.as_str() {
            "BEGIN:VTIMEZONE" => {
                if open.replace(at).is_some() {
                    return Err(refuse(SPAN));
                }
                tzid = None;
            }
            "END:VTIMEZONE" => {
                let Some(begin) = open.take() else {
                    return Err(refuse(SPAN));
                };
                if block.replace((begin, at, tzid.take())).is_some() {
                    return Err(refuse(SPAN));
                }
            }
            _ if open.is_some() && upper.starts_with("TZID:") => {
                tzid = Some(content[5..].trim().to_owned());
            }
            _ if open.is_none() => {
                for after in upper.split("TZID=").skip(1) {
                    let name = after.split([':', ';']).next().unwrap_or_default();

                    if !name.eq_ignore_ascii_case(zone) {
                        return Err(refuse(SPAN));
                    }
                }
            }
            _ => {}
        }
    }

    let Some((begin, end, Some(defined))) = block else {
        return Err(refuse(SPAN));
    };
    if !defined.eq_ignore_ascii_case(zone) {
        return Err(refuse(SPAN));
    }

    // the block must be the one calcard generates for this file as it is, or a hand edit (a
    // custom property, a changed observance) would be overwritten
    let without: Vec<String> = lines[..begin]
        .iter()
        .chain(&lines[end + 1..])
        .cloned()
        .collect();
    let mut calendars = super::parse(&without.join("\r\n")).map_err(|_| refuse(SPAN))?;

    if calendars.len() != 1 {
        return Err(refuse(SPAN));
    }
    calendars[0].add_missing_timezones();

    if lines[begin..=end] != timezone_block(&unfold(&calendars[0].to_string()))?[..] {
        return Err(refuse(SPAN));
    }

    let generated = timezone_block(&unfold(&vcalendar(
        event,
        "span@kanade",
        NaiveDateTime::default(),
    )))?;

    Ok(Some((begin, end, generated)))
}

// the one VTIMEZONE block in `lines`, as content lines
fn timezone_block(lines: &[String]) -> io::Result<Vec<String>> {
    let begins: Vec<_> = lines
        .iter()
        .enumerate()
        .filter(|(_, content)| content.eq_ignore_ascii_case("BEGIN:VTIMEZONE"))
        .map(|(at, _)| at)
        .collect();
    let ends: Vec<_> = lines
        .iter()
        .enumerate()
        .filter(|(_, content)| content.eq_ignore_ascii_case("END:VTIMEZONE"))
        .map(|(at, _)| at)
        .collect();

    match (begins.as_slice(), ends.as_slice()) {
        ([begin], [end]) if begin < end => Ok(lines[*begin..=*end].to_vec()),
        _ => Err(refuse(SPAN)),
    }
}

// whether `content`, a DTSTART line, names the start the Surface showed
fn names_start(content: &str, was: &Occurrence) -> bool {
    let content = content.to_ascii_uppercase();
    let Some((name, value)) = content.split_once(':') else {
        return false;
    };
    let value = value.trim();
    let moment = event_times(was).0.format("%Y%m%dT%H%M%S").to_string();

    match (was.all_day, name) {
        (true, "DTSTART;VALUE=DATE") => value == was.start.format("%Y%m%d").to_string(),
        (false, "DTSTART") => event_zone(was).is_none() && value == moment,
        (false, name) => {
            event_zone(was)
                .is_some_and(|zone| name == format!("DTSTART;TZID={}", zone.to_ascii_uppercase()))
                && value == moment
        }
        (true, _) => false,
    }
}

// whether `content`, a TRIGGER line, is a plain duration from the start: no date, no RELATED=END
fn plain_trigger(content: &str) -> bool {
    let content = content.to_ascii_uppercase();
    let Some((name, value)) = content.split_once(':') else {
        return false;
    };
    if name != "TRIGGER" {
        return false;
    }
    let value = value.trim();
    let value = value
        .strip_prefix('-')
        .or_else(|| value.strip_prefix('+'))
        .unwrap_or(value);
    let Some(duration) = value.strip_prefix("PT") else {
        return false;
    };

    !duration.is_empty()
        && duration
            .chars()
            .all(|char| char.is_ascii_digit() || matches!(char, 'H' | 'M' | 'S'))
        && duration.chars().any(|char| char.is_ascii_digit())
}

fn title_line(title: &str) -> String {
    format!("SUMMARY:{}", escape(title))
}

fn location_line(place: &str) -> String {
    format!("LOCATION:{}", escape(place))
}

fn rrule_line(repeat: Repeat) -> String {
    format!("RRULE:{}", repeat.rule())
}

fn trigger_line(minutes: i64) -> String {
    match minutes {
        0 => String::from("TRIGGER:PT0M"),
        minutes => format!("TRIGGER:-PT{minutes}M"),
    }
}

fn alarm_lines(title: &str, minutes: i64) -> Vec<String> {
    vec![
        String::from("BEGIN:VALARM"),
        String::from("ACTION:DISPLAY"),
        format!("DESCRIPTION:{}", escape(title)),
        trigger_line(minutes),
        String::from("END:VALARM"),
    ]
}

/*
 * a DTSTART or DTEND of a date, or of a moment in `zone`: floating when it is none, and otherwise
 * with exactly that zone, as Kanade writes them and no other. A zoned start and a floating end are
 * not one event's
 */
fn writable(content: &str, zone: Option<&str>) -> bool {
    let content = content.to_ascii_uppercase();
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());

    let Some((name, value)) = content.split_once(':') else {
        return false;
    };
    let value = value.trim();
    let moment = value.len() == 15
        && value.as_bytes()[8] == b'T'
        && digits(&value[..8])
        && digits(&value[9..]);

    match name {
        "DTSTART;VALUE=DATE" | "DTEND;VALUE=DATE" => value.len() == 8 && digits(value),
        "DTSTART" | "DTEND" => zone.is_none() && moment,
        name if name.starts_with("DTSTART;TZID=") || name.starts_with("DTEND;TZID=") => {
            let base = name.split_once(';').map_or(name, |(base, _)| base);
            zone.is_some_and(|zone| name == format!("{base};TZID={}", zone.to_ascii_uppercase()))
                && moment
        }
        _ => false,
    }
}

// the content lines of `text`, unfolded (RFC 5545 3.1), blank ones left out
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();

    for physical in text.split('\n') {
        let physical = physical.strip_suffix('\r').unwrap_or(physical);

        match (physical.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(more), Some(last)) => last.push_str(more),
            _ if physical.trim().is_empty() => {}
            _ => lines.push(physical.to_owned()),
        }
    }

    lines
}

fn write(stem: &str, event: &Event) -> io::Result<()> {
    let stamp = DateTime::from_timestamp(clock::unix_seconds(), 0).unwrap_or_default();
    let text = vcalendar(event, &uid(stem), stamp.naive_utc());

    atomic::write(&file(stem)?, text.as_bytes(), Mode::Private)
}

// the DTSTART and DTEND of `when`, in `zone` when it has one
fn when_lines(when: &When, zone: Option<&str>) -> Vec<String> {
    let date = |date: NaiveDate| date.format("%Y%m%d");
    let moment = |at: NaiveDateTime| at.format("%Y%m%dT%H%M%S");

    match when {
        When::Day(day) => {
            let next = day.checked_add_days(Days::new(1)).unwrap_or(*day);

            vec![
                format!("DTSTART;VALUE=DATE:{}", date(*day)),
                format!("DTEND;VALUE=DATE:{}", date(next)),
            ]
        }
        When::Days(first, last) => {
            let after = last.checked_add_days(Days::new(1)).unwrap_or(*last);

            vec![
                format!("DTSTART;VALUE=DATE:{}", date(*first)),
                format!("DTEND;VALUE=DATE:{}", date(after)),
            ]
        }
        When::Span(start, end) => match zone {
            Some(zone) => vec![
                format!("DTSTART;TZID={zone}:{}", moment(*start)),
                format!("DTEND;TZID={zone}:{}", moment(*end)),
            ],
            None => vec![
                format!("DTSTART:{}", moment(*start)),
                format!("DTEND:{}", moment(*end)),
            ],
        },
    }
}

fn vcalendar(event: &Event, uid: &str, stamp: NaiveDateTime) -> String {
    let mut text = String::new();
    let mut put = |content: String| line(&mut text, &content);

    put(String::from("BEGIN:VCALENDAR"));
    put(String::from("VERSION:2.0"));
    put(format!("PRODID:{PRODID}"));
    put(String::from("BEGIN:VEVENT"));
    put(format!("UID:{uid}"));
    put(format!("DTSTAMP:{}Z", stamp.format("%Y%m%dT%H%M%S")));
    when_lines(&event.when, event.zone.as_deref())
        .into_iter()
        .for_each(&mut put);
    put(title_line(&event.title));
    if let Some(repeat) = event.repeat {
        put(rrule_line(repeat));
    }
    if let Some(location) = &event.location {
        put(location_line(location));
    }
    if let Some(minutes) = event.reminder {
        alarm_lines(&event.title, minutes)
            .into_iter()
            .for_each(&mut put);
    }
    put(String::from("END:VEVENT"));
    put(String::from("END:VCALENDAR"));

    match event.zone {
        Some(_) => with_timezones(text),
        None => text,
    }
}

/*
 * `text` with a VTIMEZONE for each zone its events name, as calcard defines it from the zone's own
 * rules: a TZID alone is not a zone other programs can read, and its daylight saving changes with
 * the years. Falls back to `text` if calcard cannot read what was just written
 */
fn with_timezones(text: String) -> String {
    let Ok(mut calendars) = super::parse(&text) else {
        return text;
    };
    for calendar in &mut calendars {
        calendar.add_missing_timezones();
    }

    let mut out = String::with_capacity(text.len() + 512);
    for calendar in &calendars {
        out.push_str(&calendar.to_string());
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 13).unwrap()
    }

    fn at(hour: u32, minute: u32) -> NaiveDateTime {
        day().and_hms_opt(hour, minute, 0).unwrap()
    }

    #[test]
    fn a_title_alone_lasts_the_day_and_a_start_lasts_an_hour() {
        assert_eq!(
            parse("  Dentist, 2nd visit ", day()),
            Ok(Event {
                title: String::from("Dentist, 2nd visit"),
                when: When::Day(day()),
                location: None,
                reminder: None,
                repeat: None,
                zone: None,
            })
        );
        assert_eq!(
            parse("9:05 Standup", day()).map(|event| event.when),
            Ok(When::Span(at(9, 5), at(10, 5)))
        );
        assert_eq!(
            parse("14:30-15:45 Review", day()).map(|event| event.when),
            Ok(When::Span(at(14, 30), at(15, 45)))
        );
    }

    #[test]
    fn what_cannot_be_an_event_says_what_to_correct() {
        assert!(parse("25:00 Late", day()).is_err());
        assert!(parse("15:00-14:00 Backwards", day()).is_err());
        assert!(parse("14:30", day()).is_err());
        assert!(parse("   ", day()).is_err());
    }

    // a first word that starts like a time never becomes the title of an all-day event
    #[test]
    fn a_malformed_time_is_not_a_title() {
        for typed in [
            "14:xx Dentist",
            "3:30pm Dentist",
            "14:30- Dentist",
            "9:00-10:xx Standup",
        ] {
            assert!(parse(typed, day()).is_err(), "{typed}");
        }
        assert_eq!(
            parse("Re: 14:30 plan", day()).map(|event| event.when),
            Ok(When::Day(day()))
        );
        assert!(parse(&"x".repeat(TITLE + 1), day()).is_err());
    }

    // the one event a file holds, as the calendar's own reader finds it
    fn read_back(text: &str) -> Occurrence {
        let calendars: Vec<_> = super::super::parse(text)
            .unwrap()
            .into_iter()
            .flat_map(super::super::series)
            .collect();
        let mut found =
            super::super::occurrences(&calendars, day(), day().succ_opt().unwrap(), |seconds| {
                DateTime::from_timestamp(seconds, 0).map(|at| at.naive_utc())
            });

        assert_eq!(found.occurrences.len(), 1);
        found.occurrences.remove(0)
    }

    // the file reads back through the calendar's own reader as the event typed
    #[test]
    fn the_file_is_an_event_the_calendar_reads() {
        let event = parse("14:30-15:00 Plan; ship, repeat", day()).unwrap();
        let text = vcalendar(&event, "a@kanade", at(8, 0));

        assert!(text.contains("DTSTART:20261013T143000\r\n"));
        assert!(text.contains("SUMMARY:Plan\\; ship\\, repeat\r\n"));

        let found = read_back(&text);

        assert_eq!(found.title, "Plan; ship, repeat");
        assert_eq!(found.start, at(14, 30));
        assert_eq!(
            found.added.as_ref().map(|added| added.stem.as_str()),
            Some("a")
        );
    }

    // what the field shows to change an event types back as the same event
    #[test]
    fn an_event_typed_again_is_the_event() {
        for typed in [
            "Dentist",
            "9:05-10:05 Standup",
            "14:30-15:45 Review",
            "23:30 Deployment",
            "2026-10-13 23:30 Deployment",
        ] {
            let event = parse(typed, day()).unwrap();
            let found = read_back(&vcalendar(&event, "a@kanade", at(8, 0)));

            assert_eq!(parse(&text(&found), day()), Ok(event));
        }
    }

    // a UID in a file from elsewhere never names a path
    #[test]
    fn only_a_uid_made_here_names_a_file() {
        assert_eq!(stem("69e5ea0f-1f4a-0@kanade"), Some("69e5ea0f-1f4a-0"));
        assert_eq!(stem("../../x@kanade"), None);
        assert_eq!(stem("a/b@kanade"), None);
        assert_eq!(stem("@kanade"), None);
        assert_eq!(stem("abc@example.com"), None);
        assert!(file("../x").is_err());
    }

    fn utc(seconds: i64) -> Option<NaiveDateTime> {
        DateTime::from_timestamp(seconds, 0).map(|at| at.naive_utc())
    }

    // a scratch events directory, removed with it
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("kanade-add-{name}-{}", process::id()));

            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        fn put(&self, stem: &str, text: &str) -> PathBuf {
            let path = self.0.join(format!("{stem}.ics"));

            fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    // an event with what Kanade never writes: a place, a folded note, a program's own property and
    // a reminder with a SUMMARY and a DESCRIPTION of its own
    fn rich(summary: &str, uid: &str) -> String {
        [
            "BEGIN:VCALENDAR",
            "VERSION:2.0",
            "PRODID:-//Other//EN",
            "BEGIN:VEVENT",
            &format!("UID:{uid}"),
            "DTSTAMP:20261001T080000Z",
            "DTSTART:20261013T143000",
            "DTEND:20261013T150000",
            &format!("SUMMARY:{summary}"),
            "LOCATION:Clinic\\, 2nd floor",
            "DESCRIPTION:A note that folds",
            "  onto a second line",
            "X-KANADE-NOTE:keep me",
            "BEGIN:VALARM",
            "ACTION:DISPLAY",
            "DESCRIPTION:Dentist soon",
            "SUMMARY:alarm title",
            "TRIGGER:-PT15M",
            "END:VALARM",
            "END:VEVENT",
            "END:VCALENDAR",
            "",
        ]
        .join("\r\n")
    }

    // the event as the Surface would have loaded it
    fn loaded(text: &str) -> Occurrence {
        read_back(text)
    }

    #[test]
    fn a_date_first_moves_the_event_to_that_day() {
        let other = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();

        assert_eq!(
            parse("2026-11-02 Dentist", day()).map(|event| event.when),
            Ok(When::Day(other))
        );
        assert_eq!(
            parse("2026-11-02 14:30-15:00 Dentist", day()).map(|event| event.when),
            Ok(When::Span(
                other.and_hms_opt(14, 30, 0).unwrap(),
                other.and_hms_opt(15, 0, 0).unwrap()
            ))
        );
        // a word that is not the first stays in the title, and so does a short dash
        assert_eq!(
            parse("2026-11-02 2026-27 budget", day()).map(|event| event.title),
            Ok(String::from("2026-27 budget"))
        );
        assert_eq!(
            parse("3-2 win", day()).map(|event| event.title),
            Ok(String::from("3-2 win"))
        );
    }

    // a first word that starts like a date never becomes the title, as with a time
    #[test]
    fn a_malformed_or_impossible_date_is_said_not_made_a_title() {
        for typed in [
            "2026-1-5 Dentist",
            "2026-13-01 Dentist",
            "2026-02-30 Dentist",
            "2026-10 Dentist",
            "2026-10-15x Dentist",
            "10/15/2026 Dentist",
            "10-15-2026 Dentist",
            "2026-10-15T14:30 Dentist",
            "2026-10-15",
        ] {
            assert!(parse(typed, day()).is_err(), "{typed}");
        }
    }

    // parse, write, read and parse again gives the event, on a day of its own
    #[test]
    fn a_dated_event_survives_being_written_and_read() {
        for typed in [
            "2026-12-24 Dinner",
            "2026-12-24 18:00 Dinner",
            "2026-12-24 18:00-23:30 Dinner",
        ] {
            let event = parse(typed, day()).unwrap();
            let file = vcalendar(&event, "a@kanade", at(8, 0));
            let found = {
                let calendars: Vec<_> = super::super::parse(&file)
                    .unwrap()
                    .into_iter()
                    .flat_map(super::super::series)
                    .collect();
                let from = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
                let mut found =
                    super::super::occurrences(&calendars, from, from.succ_opt().unwrap(), utc);

                found.occurrences.remove(0)
            };

            assert_eq!(parse(&text(&found), day()), Ok(event), "{typed}");
        }
    }

    // a change keeps the UID, the place, the notes, a program's property and the reminder
    #[test]
    fn a_change_rewrites_only_the_title_and_the_times() {
        let scratch = Scratch::new("keep");
        let original = rich("Dentist", "ab-1@kanade");
        let path = scratch.put("ab-1", &original);
        let was = loaded(&original);

        let event = parse(
            "2026-10-14 9:00-9:45 Dentist, moved @Clinic, 2nd floor !15m",
            day(),
        )
        .unwrap();
        replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap();

        let changed = fs::read_to_string(&path).unwrap();
        let (before, after) = (unfold(&original), unfold(&changed));
        let kept: Vec<_> = before
            .iter()
            .filter(|line| {
                !["SUMMARY:Dentist", "DTSTART:", "DTEND:"]
                    .iter()
                    .any(|own| line.starts_with(own))
            })
            .cloned()
            .collect();
        let mut rest = after.iter();

        // every other line, in its order: the alarm's own SUMMARY too
        for line in &kept {
            assert!(rest.any(|now| now == line), "{line} lost");
        }
        assert!(after.contains(&String::from("SUMMARY:Dentist\\, moved")));
        assert!(after.contains(&String::from("DTSTART:20261014T090000")));
        assert!(after.contains(&String::from("DTEND:20261014T094500")));
        assert!(after.contains(&String::from("SUMMARY:alarm title")));
        assert_eq!(after.len(), before.len());

        let now = loaded_on(&changed, NaiveDate::from_ymd_opt(2026, 10, 14).unwrap());

        assert_eq!(now.title, "Dentist, moved");
        assert_eq!(now.location.as_deref(), Some("Clinic, 2nd floor"));
        assert_eq!(
            now.added.as_ref().map(|added| added.stem.as_str()),
            Some("ab-1")
        );
        assert!(after.contains(&String::from(
            "DESCRIPTION:A note that folds onto a second line"
        )));
    }

    fn loaded_on(text: &str, on: NaiveDate) -> Occurrence {
        let calendars: Vec<_> = super::super::parse(text)
            .unwrap()
            .into_iter()
            .flat_map(super::super::series)
            .collect();
        let mut found = super::super::occurrences(&calendars, on, on.succ_opt().unwrap(), utc);

        assert_eq!(found.occurrences.len(), 1);
        found.occurrences.remove(0)
    }

    // an event with no title gets one where the file can hold it
    #[test]
    fn a_missing_title_is_added_to_the_event() {
        let scratch = Scratch::new("missing");
        let original = rich("Dentist", "ab-1@kanade").replace("SUMMARY:Dentist\r\n", "");
        let path = scratch.put("ab-1", &original);
        let was = loaded(&original);

        let event = parse("14:30-15:00 Dentist @Clinic, 2nd floor !15m", day()).unwrap();
        replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap();

        let lines = unfold(&fs::read_to_string(&path).unwrap());

        assert!(lines.contains(&String::from("SUMMARY:Dentist")));
        // the title joined the event, not the reminder
        let alarm = lines
            .iter()
            .position(|line| line == "BEGIN:VALARM")
            .unwrap();
        assert!(
            lines
                .iter()
                .position(|line| line == "SUMMARY:Dentist")
                .unwrap()
                > alarm
        );
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.starts_with("SUMMARY:"))
                .count(),
            2
        );
    }

    // the file changed under the field: nothing is written, and the Surface says why
    #[test]
    fn a_change_or_removal_of_an_event_changed_elsewhere_is_refused() {
        let scratch = Scratch::new("conflict");
        let original = rich("Dentist", "ab-1@kanade");
        let path = scratch.put("ab-1", &original);
        let was = loaded(&original);
        let event = parse("Mine @Clinic, 2nd floor !15m", day()).unwrap();

        for elsewhere in [
            original.replace("SUMMARY:Dentist", "SUMMARY:Doctor"),
            original.replace("T143000", "T153000"),
            original.replace("DTEND:20261013T150000", "DTEND:20261013T160000"),
        ] {
            fs::write(&path, &elsewhere).unwrap();

            let replaced = replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap_err();
            let removed = remove_in(&scratch.0, "ab-1", &was, utc).unwrap_err();

            assert_eq!(say(&replaced, "save"), "Changed elsewhere");
            assert_eq!(say(&removed, "remove"), "Changed elsewhere");
            assert_eq!(fs::read_to_string(&path).unwrap(), elsewhere);
        }

        // a place or a note changed elsewhere is not a change to what was shown
        fs::write(&path, original.replace("Clinic", "Annex")).unwrap();
        replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains("Annex"));

        // one gone, or put back as it was and removed
        let again = loaded(&original);
        fs::write(&path, &original).unwrap();
        remove_in(&scratch.0, "ab-1", &again, utc).unwrap();
        let gone = remove_in(&scratch.0, "ab-1", &again, utc).unwrap_err();

        assert_eq!(say(&gone, "remove"), "Changed elsewhere");
    }

    // only Kanade's own files change: a name that is no stem, a UID that is another's, a repeat,
    // a time with a zone, several events
    #[test]
    fn a_file_that_is_not_an_owned_plain_event_is_never_rewritten_or_removed() {
        let scratch = Scratch::new("owned");
        let original = rich("Dentist", "ab-1@kanade");
        let was = loaded(&original);
        let event = parse("Mine !15m", day()).unwrap();

        for stem in ["../x", "a/b", "", "zz", "ab-1/../ab-1"] {
            let error = replace_in(&scratch.0, stem, &event, &was, utc).unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{stem}");
            assert!(remove_in(&scratch.0, stem, &was, utc).is_err());
        }

        let odd = [
            original.replace("UID:ab-1@kanade", "UID:ab-1@example.com"),
            original.replace("UID:ab-1@kanade", "UID:cd-2@kanade"),
            original.replace("DTSTART:20261013T143000", "DTSTART:20261013T143000Z"),
            original.replace("DTSTART:", "DTSTART;TZID=Europe/Paris:"),
            original.replace("DTEND:20261013T150000", "DURATION:PT30M"),
            original.replace(
                "END:VCALENDAR",
                "BEGIN:VEVENT\r\nUID:ab-1@kanade\r\nEND:VEVENT\r\nEND:VCALENDAR",
            ),
            original.replace("END:VEVENT", "END:VALARM"),
            original.replace("UID:ab-1@kanade\r\n", ""),
            original.replace("LOCATION", "garbage with no colon\r\nLOCATION"),
        ];

        for text in odd {
            let path = scratch.put("ab-1", &text);
            // the rewrite alone refuses it too, whatever the check before it says
            assert!(
                rewrite(&text, "ab-1@kanade", &event, &was).is_err(),
                "{text}"
            );

            let error = replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap_err();

            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            assert_ne!(error.kind(), io::ErrorKind::NotFound);
        }

        // a copy under another name, or another file's UID, is not removed either
        let foreign = original.replace("UID:ab-1@kanade", "UID:ab-1@example.com");
        let path = scratch.put("ab-1", &foreign);

        assert!(remove_in(&scratch.0, "ab-1", &was, utc).is_err());
        assert!(path.exists());
    }

    // what the field cannot say is not cut to fit: the change is refused, the removal is not
    #[test]
    fn an_event_the_field_cannot_say_is_not_changed_but_can_be_removed() {
        let scratch = Scratch::new("shrink");
        let event = parse("Mine !15m", day()).unwrap();
        let original = rich("Dentist", "ab-1@kanade");
        let longer = [
            original.replace("DTEND:20261013T150000\r\n", ""),
            original.replace("T143000", "T143005"),
            // a title that starts like a time would be read as one
            original
                .replace("DTSTART:20261013T143000", "DTSTART;VALUE=DATE:20261013")
                .replace("DTEND:20261013T150000", "DTEND;VALUE=DATE:20261014")
                .replace("SUMMARY:Dentist", "SUMMARY:10:30 Standup"),
        ];

        for text in longer {
            let path = scratch.put("ab-1", &text);
            let was = loaded(&text);
            let error = replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap_err();

            assert_eq!(say(&error, "save"), UNSAID, "{text}");
            assert_eq!(fs::read_to_string(&path).unwrap(), text);

            remove_in(&scratch.0, "ab-1", &was, utc).unwrap();
            assert!(!path.exists());
        }

        // what Kanade writes is always one it can say
        for typed in [
            "Dentist",
            "9:05 Standup",
            "14:30-15:45 Review",
            "23:30 Deployment",
        ] {
            let first = vcalendar(&parse(typed, day()).unwrap(), "ab-1@kanade", at(8, 0));
            let path = scratch.put("ab-1", &first);

            replace_in(&scratch.0, "ab-1", &event, &loaded(&first), utc).unwrap();
            assert_ne!(fs::read_to_string(&path).unwrap(), first, "{typed}");
        }
    }

    // a file merged by hand with another UID's event loses neither
    #[test]
    fn a_file_holding_another_event_is_not_removed() {
        let scratch = Scratch::new("merged");
        let original = rich("Dentist", "ab-1@kanade");
        let was = loaded(&original);
        let merged = original.replace(
            "END:VCALENDAR",
            "BEGIN:VEVENT\r\nUID:cd-2@kanade\r\nDTSTART:20261020T100000\r\nSUMMARY:Other\r\nEND:VEVENT\r\nEND:VCALENDAR",
        );
        let path = scratch.put("ab-1", &merged);

        let removed = remove_in(&scratch.0, "ab-1", &was, utc).unwrap_err();
        let replaced = replace_in(
            &scratch.0,
            "ab-1",
            &parse("Mine", day()).unwrap(),
            &was,
            utc,
        )
        .unwrap_err();

        assert_eq!(say(&removed, "remove"), UNSAFE);
        assert_eq!(say(&replaced, "save"), UNSAFE);
        assert_eq!(fs::read_to_string(&path).unwrap(), merged);
    }

    // the file as another program writes it: LF line ends, lower case names, folded lines and a
    // SUMMARY with a parameter all change in place and lose nothing
    #[test]
    fn the_rewrite_reads_a_file_as_other_programs_write_it() {
        let scratch = Scratch::new("shapes");
        let original = rich("Dentist", "ab-1@kanade");
        let event = parse("2026-10-14 9:00-9:45 Moved @Clinic, 2nd floor !15m", day()).unwrap();
        let on = NaiveDate::from_ymd_opt(2026, 10, 14).unwrap();

        let shapes = [
            original.replace("\r\n", "\n"),
            original
                .replace("SUMMARY:Dentist", "summary:Dentist")
                .replace("DTSTART:", "dtstart:")
                .replace("DTEND:", "dtend:")
                .replace("LOCATION", "location"),
            original
                .replace("DTSTART:20261013T143000", "DTSTART:20261013\r\n T143000")
                .replace("SUMMARY:Dentist", "SUMMARY:Den\r\n tist"),
            original.replace("SUMMARY:Dentist", "SUMMARY;LANGUAGE=en:Dentist"),
        ];

        for text in shapes {
            let path = scratch.put("ab-1", &text);

            replace_in(&scratch.0, "ab-1", &event, &loaded(&text), utc).unwrap();

            let changed = fs::read_to_string(&path).unwrap();
            let lines = unfold(&changed);
            let now = loaded_on(&changed, on);

            assert_eq!(now.title, "Moved", "{text}");
            assert_eq!(
                (now.start, now.end),
                (
                    on.and_hms_opt(9, 0, 0).unwrap(),
                    on.and_hms_opt(9, 45, 0).unwrap()
                )
            );
            assert_eq!(now.location.as_deref(), Some("Clinic, 2nd floor"));
            // the event's own, once each, and the reminder's SUMMARY as it was
            for name in [
                "SUMMARY:Moved",
                "DTSTART:20261014T090000",
                "DTEND:20261014T094500",
                "SUMMARY:alarm title",
                "X-KANADE-NOTE:keep me",
            ] {
                assert_eq!(
                    lines.iter().filter(|line| *line == name).count(),
                    1,
                    "{name} in {changed}"
                );
            }
            assert_eq!(
                lines
                    .iter()
                    .filter(|line| line.to_ascii_uppercase().starts_with("SUMMARY"))
                    .count(),
                2
            );
        }
    }

    // an all-day event with no DTEND is one day, and gets its end where DTSTART was
    #[test]
    fn an_all_day_event_with_no_end_is_given_one() {
        let scratch = Scratch::new("no-end");
        let original = rich("Dentist", "ab-1@kanade")
            .replace("DTSTART:20261013T143000", "DTSTART;VALUE=DATE:20261013")
            .replace("DTEND:20261013T150000\r\n", "");
        let path = scratch.put("ab-1", &original);
        let was = loaded(&original);

        replace_in(
            &scratch.0,
            "ab-1",
            &parse("Mine !15m", day()).unwrap(),
            &was,
            utc,
        )
        .unwrap();

        let lines = unfold(&fs::read_to_string(&path).unwrap());
        let at = |name: &str| lines.iter().position(|line| line == name).unwrap();

        assert_eq!(
            at("DTEND;VALUE=DATE:20261014"),
            at("DTSTART;VALUE=DATE:20261013") + 1
        );
    }

    // after a change elsewhere, the event is re-read from disk with its new values
    #[test]
    fn reread_returns_updated_occurrence_and_none_when_gone_or_unsafe() {
        let scratch = Scratch::new("reread");
        let original = rich("Dentist", "cd-2@kanade");
        scratch.put("cd-2", &original);

        let read = reread_in(&scratch.0, "cd-2", utc).unwrap();
        assert_eq!(read.title, "Dentist");
        assert_eq!(
            read.added.as_ref().map(|added| added.stem.as_str()),
            Some("cd-2")
        );

        // modified event with new title
        let modified = original.replace("SUMMARY:Dentist", "SUMMARY:Doctor");
        scratch.put("cd-2", &modified);

        let read2 = reread_in(&scratch.0, "cd-2", utc).unwrap();
        assert_eq!(read2.title, "Doctor");

        // deleted file returns None
        let _ = fs::remove_file(scratch.0.join("cd-2.ics"));
        assert_eq!(reread_in(&scratch.0, "cd-2", utc), None);
    }

    fn on(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    // a place, a reminder and a repeat are words at the end of the title, not inside it
    #[test]
    fn a_place_a_reminder_and_a_repeat_are_typed_after_the_title() {
        let event = parse("2026-10-15 14:30-15:00 Review @Room 4 !1h *weekdays", day()).unwrap();

        assert_eq!(event.title, "Review");
        assert_eq!(event.location.as_deref(), Some("Room 4"));
        assert_eq!(event.reminder, Some(60));
        assert_eq!(event.repeat, Some(Repeat::Weekdays));

        // a marker not at the start of a word, or with nothing after it, is the title's
        for typed in ["Re: 14:30 plan @ home", "2 * 3 * 4", "Ask ! someone"] {
            let event = parse(typed, day()).unwrap();

            assert_eq!(event.title, typed);
            assert_eq!(
                (event.location, event.reminder, event.repeat),
                (None, None, None)
            );
        }
        // while one meant as a marker and malformed is said
        for typed in [
            "Dentist *often",
            "Dentist !15x",
            "Dentist !200h",
            "Dentist !m",
        ] {
            assert!(parse(typed, day()).is_err(), "{typed}");
        }
    }

    // a date range lasts several days, all day or from a time on the first to one on the last
    #[test]
    fn a_date_range_lasts_several_days() {
        let trip = parse("2026-10-15..2026-10-17 Trip", day()).unwrap();

        assert_eq!(trip.when, When::Days(on(2026, 10, 15), on(2026, 10, 17)));
        assert!(parse("2026-10-17..2026-10-15 Trip", day()).is_err());
        assert!(parse("2026-10-15..2026-13-15 Trip", day()).is_err());

        let file = vcalendar(&trip, "a@kanade", at(8, 0));

        assert!(file.contains("DTSTART;VALUE=DATE:20261015\r\n"));
        assert!(file.contains("DTEND;VALUE=DATE:20261018\r\n"));

        // read back on a day it spans, it is typed as it was
        let found = loaded_on(&file, on(2026, 10, 15));

        assert_eq!(parse(&text(&found), day()).unwrap().when, trip.when);

        let conference = parse("2026-10-15..2026-10-17 9:00-18:00 Conf", day()).unwrap();

        assert_eq!(
            conference.when,
            When::Span(
                on(2026, 10, 15).and_hms_opt(9, 0, 0).unwrap(),
                on(2026, 10, 17).and_hms_opt(18, 0, 0).unwrap()
            )
        );

        let file = vcalendar(&conference, "b@kanade", at(8, 0));
        let found = loaded_on(&file, on(2026, 10, 16));

        assert_eq!(parse(&text(&found), day()).unwrap().when, conference.when);
    }

    // a new event writes its place, reminder and repeat beside its times
    #[test]
    fn a_new_event_writes_its_place_reminder_and_repeat() {
        let event = parse("14:30 Review @Room 4 !15m *weekly", day()).unwrap();
        let file = vcalendar(&event, "a@kanade", at(8, 0));

        assert!(file.contains("RRULE:FREQ=WEEKLY\r\n"));
        assert!(file.contains("LOCATION:Room 4\r\n"));
        assert!(file.contains(
            "BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Review\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\n"
        ));
        assert_eq!(
            parse(&text(&read_back(&file)), day()).unwrap().repeat,
            Some(Repeat::Weekly)
        );
    }

    // a change sets, keeps or removes each thing the field says, in place
    #[test]
    fn a_change_sets_keeps_or_removes_the_place_reminder_and_repeat() {
        let scratch = Scratch::new("fields");
        let original =
            rich("Dentist", "ab-1@kanade").replace("DTSTAMP", "RRULE:FREQ=WEEKLY\r\nDTSTAMP");
        let path = scratch.put("ab-1", &original);
        let was = loaded(&original);

        assert_eq!(was.repeat.and_then(Repeat::of), Some(Repeat::Weekly));

        let event = parse("2026-10-14 9:00-9:45 Moved @Annex !30m *monthly", day()).unwrap();

        replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap();

        let changed = fs::read_to_string(&path).unwrap();

        assert!(changed.contains("LOCATION:Annex\r\n"));
        assert!(changed.contains("RRULE:FREQ=MONTHLY\r\n"));
        assert!(changed.contains("TRIGGER:-PT30M\r\n"));
        assert!(!changed.contains("Clinic"));
        assert_eq!(changed.matches("BEGIN:VALARM").count(), 1);

        // taken out of the field, they go
        let was = loaded_on(&changed, on(2026, 10, 14));
        let event = parse("2026-10-14 9:00-9:45 Moved", day()).unwrap();

        replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap();

        let bare = fs::read_to_string(&path).unwrap();

        assert!(!bare.contains("LOCATION"));
        assert!(!bare.contains("RRULE"));
        assert!(!bare.contains("VALARM"));
    }

    // a repeat's later occurrence is not the event: changing it is refused, not moved
    #[test]
    fn a_later_occurrence_of_a_repeat_is_not_changed() {
        let scratch = Scratch::new("series");
        let original =
            rich("Dentist", "ab-1@kanade").replace("DTSTAMP", "RRULE:FREQ=DAILY\r\nDTSTAMP");

        scratch.put("ab-1", &original);

        let later = loaded_on(&original, on(2026, 10, 15));

        assert!(text(&later).contains("*daily"));

        let event = parse(&text(&later), day()).unwrap();
        let error = replace_in(&scratch.0, "ab-1", &event, &later, utc).unwrap_err();

        assert_eq!(say(&error, "save"), UNSAID);
    }

    // a zone is a word at the end of a timed event, and needs a time
    #[test]
    fn a_zone_is_typed_on_a_timed_event_only() {
        let event = parse("2026-10-15 14:30-15:00 Review ~Europe/Berlin", day()).unwrap();

        assert_eq!(event.zone.as_deref(), Some("Europe/Berlin"));
        assert_eq!(
            parse("Review ~Europe/Berlin", day()).unwrap_err(),
            "A time zone needs a time"
        );
        assert!(parse("14:30 Review ~Not/AZone", day()).is_err());
        assert!(parse("14:30 Review ~UTC", day()).is_ok());

        // only a canonical IANA name: no alias, fixed offset or permissive form
        for zone in [
            "/a:b/c/Europe/Berlin",
            "US/Eastern",
            "europe/berlin",
            "Europe/Berlin/",
            "+02:00",
        ] {
            assert!(
                parse(&format!("14:30 Review ~{zone}"), day()).is_err(),
                "{zone}"
            );
        }

        // a tilde inside a word, as a `!` or `*`, is the title's
        let plain = parse("Re: ~home 14:30 plan", day()).unwrap();

        assert_eq!(plain.title, "Re: ~home 14:30 plan");
        assert_eq!(plain.zone, None);
    }

    // a zoned event is written with its zone and read back in it, winter and summer
    #[test]
    fn a_zoned_event_keeps_its_wall_time_and_zone() {
        for (typed, start, end) in [
            ("2026-01-15 9:00-10:00 Call ~Europe/Berlin", (8, 0), (9, 0)),
            ("2026-07-15 9:00-10:00 Call ~Europe/Berlin", (7, 0), (8, 0)),
        ] {
            let event = parse(typed, day()).unwrap();
            let file = vcalendar(&event, "a@kanade", at(8, 0));

            assert!(file.contains("DTSTART;TZID=Europe/Berlin:"));
            assert!(file.contains("BEGIN:VTIMEZONE"));
            assert!(file.contains("TZID:Europe/Berlin"));

            let on =
                NaiveDate::parse_from_str(typed.split(' ').next().unwrap(), "%Y-%m-%d").unwrap();
            let found = loaded_on(&file, on);

            // the local clock here is UTC, so the zone's offset shows
            assert_eq!(found.start, on.and_hms_opt(start.0, start.1, 0).unwrap());
            assert_eq!(found.end, on.and_hms_opt(end.0, end.1, 0).unwrap());
            assert_eq!(
                found.added.as_ref().and_then(|added| added.zone.as_deref()),
                Some("Europe/Berlin")
            );
            assert_eq!(parse(&text(&found), day()), Ok(event));
        }
    }

    // across a daylight saving change the wall times survive, and the length is the real one
    #[test]
    fn a_zoned_event_across_a_daylight_saving_change_keeps_its_wall_times() {
        for (typed, length) in [
            // the hour Berlin skips: two wall hours are one real one
            ("2026-03-29 01:30-03:30 Call ~Europe/Berlin", 3600),
            // the hour Berlin repeats: two wall hours are three real ones
            ("2026-10-25 01:30-03:30 Call ~Europe/Berlin", 10_800),
        ] {
            let event = parse(typed, day()).unwrap();
            let file = vcalendar(&event, "a@kanade", at(8, 0));
            let on =
                NaiveDate::parse_from_str(typed.split(' ').next().unwrap(), "%Y-%m-%d").unwrap();
            let found = loaded_on(&file, on);
            let When::Span(start, end) = event.when else {
                panic!("{typed}");
            };

            assert_eq!(event_times(&found), (start, end), "{typed}");
            assert_eq!(found.span.1 - found.span.0, length);
            assert_eq!(parse(&text(&found), day()), Ok(event));
        }
    }

    // a change keeps the zone and its definition, and a zone change is refused
    #[test]
    fn a_zoned_event_changes_in_its_zone_but_not_to_another() {
        let scratch = Scratch::new("zone");
        let first = parse("2026-01-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap();
        let file = vcalendar(&first, "ab-1@kanade", at(8, 0));
        let path = scratch.put("ab-1", &file);
        let was = loaded_on(&file, on(2026, 1, 15));

        // moved into summer time, same zone
        let event = parse("2026-07-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap();

        replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap();

        let changed = fs::read_to_string(&path).unwrap();

        assert!(changed.contains("DTSTART;TZID=Europe/Berlin:20260715T090000"));
        assert!(changed.contains("DTEND;TZID=Europe/Berlin:20260715T100000"));
        assert!(changed.contains("BEGIN:VTIMEZONE"));
        assert_eq!(changed.matches("BEGIN:VTIMEZONE").count(), 1);

        let now = loaded_on(&changed, on(2026, 7, 15));

        // 09:00 CEST is 07:00 UTC
        assert_eq!(now.start, on(2026, 7, 15).and_hms_opt(7, 0, 0).unwrap());

        let other = parse("2026-07-15 9:00-10:00 Call ~Europe/Paris", day()).unwrap();
        let error = replace_in(&scratch.0, "ab-1", &other, &now, utc).unwrap_err();

        assert_eq!(say(&error, "save"), ZONE);

        // nor does a floating event gain one
        let floating_file = vcalendar(
            &parse("2026-07-15 9:00-10:00 Call", day()).unwrap(),
            "cd-2@kanade",
            at(8, 0),
        );

        scratch.put("cd-2", &floating_file);

        let floating = loaded_on(&floating_file, on(2026, 7, 15));
        let zoned = parse("2026-07-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap();

        assert_eq!(
            say(
                &replace_in(&scratch.0, "cd-2", &zoned, &floating, utc).unwrap_err(),
                "save"
            ),
            ZONE
        );
    }

    // a start and an end in different zones are not one event's
    #[test]
    fn a_zoned_event_with_two_zones_is_not_changed() {
        let scratch = Scratch::new("two-zones");
        let file = vcalendar(
            &parse("2026-07-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap(),
            "ab-1@kanade",
            at(8, 0),
        )
        .replace("DTEND;TZID=Europe/Berlin", "DTEND;TZID=Europe/Paris");
        let path = scratch.put("ab-1", &file);
        let was = loaded_on(&file, on(2026, 7, 15));
        let event = parse("2026-07-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap();
        let error = replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap_err();

        assert_eq!(say(&error, "save"), UNSAFE);
        assert_eq!(fs::read_to_string(&path).unwrap(), file);
    }

    // moved to another year, the event's own zone definition is written again for its span
    #[test]
    fn a_zoned_event_moved_to_another_year_gets_a_new_definition() {
        let scratch = Scratch::new("zone-span");
        let first = parse("2026-01-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap();
        let file = vcalendar(&first, "ab-1@kanade", at(8, 0));
        let path = scratch.put("ab-1", &file);
        let was = loaded_on(&file, on(2026, 1, 15));
        let event = parse("2035-07-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap();

        replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap();

        let changed = fs::read_to_string(&path).unwrap();

        assert!(changed.contains("DTSTART;TZID=Europe/Berlin:20350715T090000"));
        assert_eq!(changed.matches("BEGIN:VTIMEZONE").count(), 1);

        let now = loaded_on(&changed, on(2035, 7, 15));

        // 09:00 CEST is 07:00 UTC
        assert_eq!(now.start, on(2035, 7, 15).and_hms_opt(7, 0, 0).unwrap());
        assert_eq!(now.span.1 - now.span.0, 3600);
    }

    // a definition Kanade cannot safely replace refuses the year change instead
    #[test]
    fn a_year_change_without_one_owned_definition_is_refused() {
        let scratch = Scratch::new("zone-span-refused");
        let file = vcalendar(
            &parse("2026-01-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap(),
            "ab-1@kanade",
            at(8, 0),
        );
        let begin = file.find("BEGIN:VTIMEZONE").unwrap();
        let end = file.find("END:VTIMEZONE").unwrap() + "END:VTIMEZONE\r\n".len();
        let stripped = format!("{}{}", &file[..begin], &file[end..]);
        let path = scratch.put("ab-1", &stripped);
        let was = loaded_on(&stripped, on(2026, 1, 15));
        let event = parse("2035-07-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap();
        let error = replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap_err();

        assert_eq!(say(&error, "save"), SPAN);
        assert_eq!(fs::read_to_string(&path).unwrap(), stripped);
    }

    // a hand-edited definition is not overwritten: the year change is refused and it stays
    #[test]
    fn a_hand_edited_definition_survives_a_refused_year_change() {
        let scratch = Scratch::new("zone-span-edited");
        let file = vcalendar(
            &parse("2026-01-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap(),
            "ab-1@kanade",
            at(8, 0),
        )
        .replace(
            "END:VTIMEZONE",
            "X-GOOGLE-CALENDAR-CONTENT:keep\r\nEND:VTIMEZONE",
        );
        let path = scratch.put("ab-1", &file);
        let was = loaded_on(&file, on(2026, 1, 15));
        let event = parse("2035-07-15 9:00-10:00 Call ~Europe/Berlin", day()).unwrap();
        let error = replace_in(&scratch.0, "ab-1", &event, &was, utc).unwrap_err();

        assert_eq!(say(&error, "save"), SPAN);
        assert_eq!(fs::read_to_string(&path).unwrap(), file);
    }
}
