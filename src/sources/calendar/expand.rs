use super::*;

pub(super) fn sort(found: &mut [Occurrence]) {
    found.sort_by(|a, b| {
        (a.span.0, !a.all_day, &a.title, a.span.1).cmp(&(b.span.0, !b.all_day, &b.title, b.span.1))
    });
}

/*
 * the events of one calendar that overlap `range`, in seconds since the epoch, up to `limit`;
 * false where its rules may have run to the limit. calcard stops there and says nothing, but each
 * occurrence it steps through it gives, but one an EXDATE takes or a change gives none for, so
 * fewer than the limit, less those, means none was cut
 */
pub(super) fn expand(
    calendar: &ICalendar,
    limit: usize,
    (start, end): (i64, i64),
    local: &impl Fn(i64) -> Option<NaiveDateTime>,
    found: &mut impl FnMut(Occurrence, &ICalendar, &ICalendarComponent),
) -> bool {
    let events = calendar.expand_dates(Tz::Floating, limit).events;

    let recurs = calendar
        .components
        .iter()
        .any(|component| rule_of(component).is_some());
    let taken: usize = calendar
        .components
        .iter()
        .flat_map(|component| &component.entries)
        .map(|entry| match entry.name {
            ICalendarProperty::Exdate => entry.values.len(),
            ICalendarProperty::RecurrenceId => 1,
            _ => 0,
        })
        .sum();
    let whole = !recurs || events.len() + taken < limit;

    for event in events {
        let Some(component) = calendar.component_by_id(event.comp_id) else {
            continue;
        };
        if component.component_type != ICalendarComponentType::VEvent || cancelled(component) {
            continue;
        }

        let end_at = match event.end {
            TimeOrDelta::Time(end) => end,
            TimeOrDelta::Delta(delta) => event.start + delta,
        };
        let (Some(start_at), Some(end_at)) =
            (offset(component, event.start), offset(component, end_at))
        else {
            continue;
        };
        let Some(occurrence) = occurrence(calendar, component, &start_at, &end_at, local) else {
            continue;
        };

        let (starts, ends) = occurrence.span;
        let inside = if occurrence.moment() {
            starts >= start && starts < end
        } else {
            starts < end && ends > start
        };
        if inside {
            found(occurrence, calendar, component);
        }
    }

    whole
}

/*
 * a time calcard gave with no zone, in the UTC or offset its event's DTSTART is written in: it
 * expands a recurring event so written as though it had none, which would put a daily 09:00Z
 * meeting at 09:00 on every clock
 */
pub(super) fn offset(component: &ICalendarComponent, at: DateTime<Tz>) -> Option<DateTime<Tz>> {
    let zone = start_of(component)
        .and_then(PartialDateTime::to_date_time)
        .and_then(|written| written.tz());

    match zone {
        Some(zone) if at.timezone().is_floating() => {
            zone.from_local_datetime(&at.naive_local()).single()
        }
        _ => Some(at),
    }
}

// the midnights that start `from` and `to`
pub(super) fn bounds(from: NaiveDate, to: NaiveDate) -> (NaiveDateTime, NaiveDateTime) {
    (from.and_time(NaiveTime::MIN), to.and_time(NaiveTime::MIN))
}

pub(super) fn occurrence(
    calendar: &ICalendar,
    component: &ICalendarComponent,
    start: &DateTime<Tz>,
    end: &DateTime<Tz>,
    local: &impl Fn(i64) -> Option<NaiveDateTime>,
) -> Option<Occurrence> {
    let timed = start_of(component).is_none_or(PartialDateTime::has_time);

    let (start, end, span) = if timed {
        let starts = seconds(start, local)?;
        let start = moment(start, local)?;

        // no DTEND nor DURATION is a moment, RFC 5545 3.6.1, which calcard stretches to the day
        let lasting = component.property(&ICalendarProperty::Dtend).is_some()
            || component.property(&ICalendarProperty::Duration).is_some();
        let ending = lasting
            .then(|| Some((moment(end, local)?, seconds(end, local)?)))
            .flatten();

        // the length is in absolute time, as the local clock may go back within it
        match ending {
            Some((end, ends)) if ends > starts => (start, end, (starts, ends)),
            _ => (start, start, (starts, starts)),
        }
    } else {
        // a date is the same day in every zone, so it stays as written
        let first = start.naive_local().date();
        let after = end.naive_local().date().max(first.succ_opt()?);
        let (start, end) = bounds(first, after);

        (start, end, (instant(start, local)?, instant(end, local)?))
    };

    Some(Occurrence {
        title: text(component, &ICalendarProperty::Summary).unwrap_or_default(),
        location: text(component, &ICalendarProperty::Location),
        start,
        end,
        span,
        all_day: !timed,
        added: text(component, &ICalendarProperty::Uid)
            .as_deref()
            .and_then(add::stem)
            .map(|stem| Added {
                stem: stem.to_owned(),
                zone: if timed {
                    component
                        .property(&ICalendarProperty::Dtstart)
                        .and_then(ICalendarEntry::tz_id)
                        .map(str::to_owned)
                } else {
                    None
                },
            }),
        repeat: rule_of(component).and_then(add::say_rule),
        alarms: triggers(calendar, component, local),
    })
}

// the local time of a moment; one with no zone is the same wall time everywhere
pub(super) fn moment(
    at: &DateTime<Tz>,
    local: &impl Fn(i64) -> Option<NaiveDateTime>,
) -> Option<NaiveDateTime> {
    if at.timezone().is_floating() {
        return Some(at.naive_local());
    }

    local(at.timestamp())
}

// a moment in seconds since the epoch; one with no zone is when the local clock reads it
pub(super) fn seconds(
    at: &DateTime<Tz>,
    local: &impl Fn(i64) -> Option<NaiveDateTime>,
) -> Option<i64> {
    if at.timezone().is_floating() {
        return instant(at.naive_local(), local);
    }

    Some(at.timestamp())
}

/*
 * when the local clock reads `at`, in seconds since the epoch: the first time in an hour it
 * repeats, and in one it skips, when it would have read it had it not. The zone's offsets a day
 * either side are the ones in force, as it changes at most once in two days
 */
pub(super) fn instant(
    at: NaiveDateTime,
    local: &impl Fn(i64) -> Option<NaiveDateTime>,
) -> Option<i64> {
    const DAY: i64 = 24 * 3600;

    let wall = at.and_utc().timestamp();
    let offset = |near: i64| local(near).map(|read| read.and_utc().timestamp() - near);
    let (before, after) = (offset(wall - DAY)?, offset(wall + DAY)?);

    [wall - before, wall - after]
        .into_iter()
        .filter(|&seconds| local(seconds) == Some(at))
        .min()
        .or(Some(wall - before))
}

pub(super) fn start_of(component: &ICalendarComponent) -> Option<&PartialDateTime> {
    match component
        .property(&ICalendarProperty::Dtstart)?
        .values
        .first()?
    {
        ICalendarValue::PartialDateTime(start) => Some(start),
        _ => None,
    }
}

pub(super) fn text(component: &ICalendarComponent, property: &ICalendarProperty) -> Option<String> {
    component
        .property(property)?
        .values
        .first()?
        .as_text()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

pub(super) fn cancelled(component: &ICalendarComponent) -> bool {
    component
        .property(&ICalendarProperty::Status)
        .and_then(|status| status.values.first())
        .is_some_and(|status| matches!(status, ICalendarValue::Status(ICalendarStatus::Cancelled)))
}

/*
 * `restart` makes each rule a copy starting a margin before the range and ending one past it, in its
 * own zone, so calcard's expansion does not spend its limit outside the range.
 */
pub(super) fn bounded<'a>(
    calendar: &'a ICalendar,
    (start, end): (i64, i64),
    local: &impl Fn(i64) -> Option<NaiveDateTime>,
) -> Cow<'a, ICalendar> {
    if !calendar
        .components
        .iter()
        .any(|component| rule_of(component).is_some())
    {
        return Cow::Borrowed(calendar);
    }

    let zones = calendar.build_tz_resolver().with_default(Tz::Floating);
    let changes = changes(calendar, &zones);
    let mut copy = calendar.clone();
    let mut taken = Vec::new();

    for master in &mut copy.components {
        let (Some(rule), Some(first)) = (
            rule_of(master).cloned(),
            moment_of(master, ICalendarProperty::Dtstart, None, &zones),
        ) else {
            continue;
        };
        let margin = margin(&rule);
        let (Some(before), Some(last)) = (
            first
                .reading(start, local)
                .and_then(|from| from.checked_sub_signed(margin)),
            first
                .reading(end, local)
                .and_then(|to| to.checked_add_signed(margin)),
        ) else {
            continue;
        };

        if first.at > last {
            master
                .entries
                .retain(|entry| entry.name != ICalendarProperty::Rrule);
            continue;
        }

        // calcard reads an UNTIL as the time it names, whatever its zone
        let until = rule
            .until
            .as_ref()
            .and_then(PartialDateTime::to_date_time)
            .map(|until| until.date_time);
        if until.is_none_or(|until| until > last) {
            for entry in &mut master.entries {
                if let Some(ICalendarValue::RecurrenceRule(rule)) = entry.values.first_mut() {
                    let mut until = PartialDateTime {
                        hour: Some(0),
                        minute: Some(0),
                        ..PartialDateTime::default()
                    };
                    write(&mut until, last);
                    rule.until = Some(until);
                }
            }
        }

        taken.extend(restart(master, &first, before, &zones, calendar, &changes));
    }

    copy.components.extend(taken);

    Cow::Owned(copy)
}

/*
 * how far past the range, in its own time, a rule expands each side: past a change of the clock
 * for one more often than daily, which may run to the limit in a day; past the days of an ISO week
 * a year's rule makes in the next year for any other
 */
pub(super) fn margin(rule: &ICalendarRecurrenceRule) -> TimeDelta {
    if rule.freq >= ICalendarFrequency::Hourly {
        TimeDelta::hours(1)
    } else {
        TimeDelta::days(9)
    }
}

// a change to one occurrence, or with RANGE=THISANDFUTURE to it and the ones after, as calcard reads it
