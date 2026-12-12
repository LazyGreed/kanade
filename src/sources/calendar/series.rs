use super::*;

pub(super) struct Change {
    // the component, in the calendar it is in
    pub(super) index: usize,

    // calcard's key for its rule: the SEQUENCE, which both share
    pub(super) sequence: i64,

    // the occurrence it changes, and when it starts instead
    pub(super) from: DateTime<Tz>,
    pub(super) to: DateTime<Tz>,
    pub(super) onward: bool,
}

pub(super) fn changes(calendar: &ICalendar, zones: &TzResolver<&str>) -> Vec<Change> {
    calendar
        .components
        .iter()
        .enumerate()
        .filter_map(|(index, component)| {
            let entry = component.property(&ICalendarProperty::RecurrenceId)?;
            let Some(ICalendarValue::PartialDateTime(changed)) = entry.values.first() else {
                return None;
            };
            let start_zone = component
                .property(&ICalendarProperty::Dtstart)
                .and_then(|entry| entry.tz_id());
            let from = changed
                .to_date_time_with_tz(zones.resolve_or_default(entry.tz_id().or(start_zone)))?;
            let to = match start_of(component) {
                Some(start) => start.to_date_time_with_tz(zones.resolve_or_default(start_zone))?,
                None => from,
            };

            Some(Change {
                index,
                sequence: sequence(component),
                from,
                to,
                onward: entry
                    .params
                    .iter()
                    .any(|param| param.name == ICalendarParameterName::Range),
            })
        })
        .collect()
}

pub(super) fn sequence(component: &ICalendarComponent) -> i64 {
    match component
        .property(&ICalendarProperty::Sequence)
        .and_then(|entry| entry.values.first())
    {
        Some(ICalendarValue::Integer(sequence)) => *sequence,
        _ => i64::MAX,
    }
}

/*
 * advances recurrence expansion near the query range by stepping whole periods forward
 * while preserving duration (DTEND), keeping occurrence alignment for EXDATE and
 * RECURRENCE-ID, carrying forward prior modifications, and excluding COUNT rules.
 */
pub(super) fn restart(
    component: &mut ICalendarComponent,
    start: &Written,
    before: NaiveDateTime,
    zones: &TzResolver<&str>,
    calendar: &ICalendar,
    changes: &[Change],
) -> Option<ICalendarComponent> {
    let end = moment_of(component, ICalendarProperty::Dtend, Some(start), zones);
    let mut rule = rule_of(component)?.clone();
    if rule.count.is_some() || !restartable(&rule) {
        return None;
    }

    let timed = start_of(component).is_some_and(PartialDateTime::has_time);
    let length = match (&end, component.property(&ICalendarProperty::Duration)) {
        (Some(end), _) => end.at - start.at,
        (None, Some(duration)) => match duration.values.first() {
            Some(ICalendarValue::Duration(duration)) => {
                duration.to_time_delta().unwrap_or_default()
            }
            _ => TimeDelta::zero(),
        },
        (None, None) if timed => TimeDelta::zero(),
        (None, None) => TimeDelta::days(1),
    };
    let length = length.max(TimeDelta::zero());

    let sequence = sequence(component);
    let changes: Vec<&Change> = changes
        .iter()
        .filter(|change| change.sequence == sequence)
        .collect();

    implied(&mut rule, start.at);

    let mut at = moved_near(
        &rule,
        start,
        end.as_ref(),
        before.checked_sub_signed(length)?,
    )?;
    let mut taken = None;

    // the last change onward before the new start, which calcard would have met on the way
    let first = start.zone.from_local_datetime(&at).single()?;
    if let Some(change) = changes
        .iter()
        .filter(|change| change.onward && change.from < first)
        .max_by_key(|change| change.from)
    {
        taken = take_over(
            component,
            calendar.components.get(change.index)?,
            change,
            first,
            &changes,
            zones,
        );

        // where it cannot, the rule starts again before the first change onward, as it is
        if taken.is_none() {
            let earliest = changes
                .iter()
                .filter(|change| change.onward)
                .map(|change| change.from.with_timezone(&start.zone).naive_local())
                .min()?;
            let target = earliest.checked_sub_signed(margin(&rule) + length)?;
            at = moved_near(&rule, start, end.as_ref(), target)?;
        }
    }
    let shift = at - start.at;

    for entry in &mut component.entries {
        match (&entry.name, entry.values.first_mut()) {
            (ICalendarProperty::Dtstart, Some(ICalendarValue::PartialDateTime(value))) => {
                write(value, at);
            }
            (ICalendarProperty::Dtend, Some(ICalendarValue::PartialDateTime(value))) => {
                if let Some(end) = &end {
                    write(value, end.at + shift);
                }
            }
            (ICalendarProperty::Rrule, Some(ICalendarValue::RecurrenceRule(value))) => {
                **value = rule.clone();
            }
            _ => {}
        }
    }

    taken
}

/*
 * the rule's start moved a whole number of periods on, to `target` or before; a time the clock
 * skips or repeats is no DTSTART calcard reads, so a period earlier. None for one not after the
 * start, or past the rule's UNTIL
 */
pub(super) fn moved_near(
    rule: &ICalendarRecurrenceRule,
    start: &Written,
    end: Option<&Written>,
    target: NaiveDateTime,
) -> Option<NaiveDateTime> {
    // calcard reads UNTIL as a wall time, as `at` is
    let until = rule.until.as_ref().and_then(PartialDateTime::to_date_time);

    (0..4).find_map(|back| {
        let at = moved(rule, start.at, target, back)?;
        let shift = at - start.at;
        let fits = at > start.at
            && until.as_ref().is_none_or(|until| at <= until.date_time)
            && start.exists(at)
            && end.is_none_or(|end| end.exists(end.at + shift));

        fits.then_some(at)
    })
}

/*
 * calcard applies a change onward by the same offset until another, naming it by its component;
 * the copy is therefore a clone of `changed` taking over at `first`. Do not take over across a
 * change or EXDATE at either end, or one moved across `first`.
 */
pub(super) fn take_over(
    master: &ICalendarComponent,
    changed: &ICalendarComponent,
    change: &Change,
    first: DateTime<Tz>,
    changes: &[&Change],
    zones: &TzResolver<&str>,
) -> Option<ICalendarComponent> {
    let by = change.to - change.from;
    let moved = first.checked_add_signed(by)?;
    let zone = first.timezone();

    let clash = changes.iter().any(|other| {
        other.from == first
            || other.from == moved
            || (other.from < first
                && other
                    .from
                    .checked_sub_signed(by)
                    .is_some_and(|at| at >= first))
    });
    let skipped = exdates(master, zones).any(|exdate| exdate == moved);
    let timed = |component| start_of(component).map(PartialDateTime::has_time);
    if clash || skipped || timed(master) != timed(changed) {
        return None;
    }

    let begins = master.property(&ICalendarProperty::Dtstart)?;
    let mut from = begins.clone();
    from.name = ICalendarProperty::RecurrenceId;
    from.params.extend(
        changed
            .property(&ICalendarProperty::RecurrenceId)?
            .params
            .iter()
            .filter(|param| param.name == ICalendarParameterName::Range)
            .cloned(),
    );
    let mut to = begins.clone();
    for (entry, at) in [(&mut from, first), (&mut to, moved)] {
        let Some(ICalendarValue::PartialDateTime(value)) = entry.values.first_mut() else {
            return None;
        };
        write(value, at.with_timezone(&zone).naive_local());
        if value.to_date_time_with_tz(zone) != Some(at) {
            return None;
        }
    }

    // calcard gives the occurrences after the change the rule's length
    let lasting = changed.property(&ICalendarProperty::Dtend).is_some()
        || changed.property(&ICalendarProperty::Duration).is_some();
    let length = lasting.then(|| default_length(master)).flatten();

    let mut taken = changed.clone();
    taken.entries.retain(|entry| {
        !matches!(
            entry.name,
            ICalendarProperty::RecurrenceId
                | ICalendarProperty::Dtstart
                | ICalendarProperty::Dtend
                | ICalendarProperty::Duration
        )
    });
    taken.entries.extend([from, to]);
    if let Some(length) = length {
        let seconds = length.num_seconds();
        taken.entries.push(ICalendarEntry {
            name: ICalendarProperty::Duration,
            params: Vec::new(),
            values: vec![ICalendarValue::Duration(ICalendarDuration {
                neg: seconds < 0,
                weeks: 0,
                days: 0,
                hours: 0,
                minutes: 0,
                seconds: u32::try_from(seconds.unsigned_abs()).ok()?,
            })],
        });
    }

    Some(taken)
}

// a rule's EXDATEs, as calcard reads them
pub(super) fn exdates<'a>(
    master: &'a ICalendarComponent,
    zones: &'a TzResolver<&str>,
) -> impl Iterator<Item = DateTime<Tz>> + 'a {
    let start_zone = master
        .property(&ICalendarProperty::Dtstart)
        .and_then(|entry| entry.tz_id());

    master
        .entries
        .iter()
        .filter(|entry| entry.name == ICalendarProperty::Exdate)
        .flat_map(move |entry| {
            let zone = zones.resolve_or_default(entry.tz_id().or(start_zone));

            entry.values.iter().filter_map(move |value| match value {
                ICalendarValue::PartialDateTime(at) => at.to_date_time_with_tz(zone),
                _ => None,
            })
        })
}

// the length calcard gives a rule's occurrences, from the times its start and end name
pub(super) fn default_length(master: &ICalendarComponent) -> Option<TimeDelta> {
    let start = start_of(master)?;
    let begins = start.to_date_time()?.date_time;

    if let Some(ICalendarValue::PartialDateTime(end)) = master
        .property(&ICalendarProperty::Dtend)
        .and_then(|entry| entry.values.first())
    {
        return Some(end.to_date_time()?.date_time - begins);
    }
    if let Some(ICalendarValue::Duration(duration)) = master
        .property(&ICalendarProperty::Duration)
        .and_then(|entry| entry.values.first())
    {
        return duration.to_time_delta();
    }

    // one with a time lasts to the end of its day, RFC 5545 3.6.1 as calcard reads it
    if start.has_time() {
        return Some(begins.with_hour(23)?.with_minute(59)?.with_second(59)? - begins);
    }

    Some(TimeDelta::days(1))
}

// a DTSTART or DTEND as calcard reads it: the local time it names, in its zone
pub(super) struct Written {
    pub(super) at: NaiveDateTime,

    // a fixed offset for UTC or an offset, where every time exists once
    pub(super) zone: Tz,
}

impl Written {
    // whether `at` is a time calcard reads in the zone, once
    pub(super) fn exists(&self, at: NaiveDateTime) -> bool {
        self.zone.from_local_datetime(&at).single().is_some()
    }

    // what its zone's clock reads at `at` seconds since the epoch; with none, the local clock
    pub(super) fn reading(
        &self,
        at: i64,
        local: &impl Fn(i64) -> Option<NaiveDateTime>,
    ) -> Option<NaiveDateTime> {
        if self.zone.is_floating() {
            return local(at);
        }

        Some(
            DateTime::from_timestamp(at, 0)?
                .with_timezone(&self.zone)
                .naive_local(),
        )
    }
}

// a DTEND without a TZID is in its DTSTART's zone, as calcard reads it
pub(super) fn moment_of(
    component: &ICalendarComponent,
    property: ICalendarProperty,
    start: Option<&Written>,
    zones: &TzResolver<&str>,
) -> Option<Written> {
    let entry = component.property(&property)?;
    let Some(ICalendarValue::PartialDateTime(value)) = entry.values.first() else {
        return None;
    };
    let read = value.to_date_time()?;

    let zone = match (read.tz(), entry.tz_id()) {
        (Some(zone), _) => zone,
        (None, Some(name)) => zones.resolve_or_default(Some(name)),
        (None, None) => start.map_or(Tz::Floating, |start| start.zone),
    };

    Some(Written {
        at: read.date_time,
        zone,
    })
}

/*
 * whether a rule starts again exactly anywhere a whole number of periods on: each hourly to
 * yearly one does, as calcard steps it evenly, skipping hours and days its filters leave out. One
 * more often does while it steps evenly, which a filter on days or on hours, or for one each
 * second on minutes, breaks: calcard skips those a whole hour or day at a time
 */
pub(super) fn restartable(rule: &ICalendarRecurrenceRule) -> bool {
    let days = !(rule.bymonth.is_empty()
        && rule.byweekno.is_empty()
        && rule.byyearday.is_empty()
        && rule.bymonthday.is_empty()
        && rule.byday.is_empty());

    match rule.freq {
        ICalendarFrequency::Minutely => !days && rule.byhour.is_empty(),
        ICalendarFrequency::Secondly => !days && rule.byhour.is_empty() && rule.byminute.is_empty(),
        _ => true,
    }
}

// the parts of a rule its first occurrence implies, written out, as calcard fills them in
pub(super) fn implied(rule: &mut ICalendarRecurrenceRule, start: NaiveDateTime) {
    // each under 60, so they fit
    let (hour, minute, second) = (
        start.hour() as u8,
        start.minute() as u8,
        start.second() as u8,
    );
    let (month, day) = (start.month() as u8, start.day() as i8);

    let days = rule.byweekno.is_empty()
        && rule.byyearday.is_empty()
        && rule.bymonthday.is_empty()
        && rule.byday.is_empty();
    if days {
        match rule.freq {
            ICalendarFrequency::Yearly => {
                if rule.bymonth.is_empty() {
                    rule.bymonth = vec![ICalendarMonth::new(month, false)];
                }
                rule.bymonthday = vec![day];
            }
            ICalendarFrequency::Monthly => rule.bymonthday = vec![day],
            ICalendarFrequency::Weekly => {
                rule.byday = vec![ICalendarDay {
                    ordwk: None,
                    weekday: weekday(start.weekday()),
                }];
            }
            _ => {}
        }
    }

    if rule.byhour.is_empty() && rule.freq < ICalendarFrequency::Hourly {
        rule.byhour = vec![hour];
    }
    if rule.byminute.is_empty() && rule.freq < ICalendarFrequency::Minutely {
        rule.byminute = vec![minute];
    }
    if rule.bysecond.is_empty() && rule.freq < ICalendarFrequency::Secondly {
        rule.bysecond = vec![second];
    }
}

pub(super) fn weekday(day: Weekday) -> ICalendarWeekday {
    match day {
        Weekday::Mon => ICalendarWeekday::Monday,
        Weekday::Tue => ICalendarWeekday::Tuesday,
        Weekday::Wed => ICalendarWeekday::Wednesday,
        Weekday::Thu => ICalendarWeekday::Thursday,
        Weekday::Fri => ICalendarWeekday::Friday,
        Weekday::Sat => ICalendarWeekday::Saturday,
        Weekday::Sun => ICalendarWeekday::Sunday,
    }
}

/*
 * `start` a whole number of the rule's periods on, the last at or before `target`'s period, less
 * `back` more: one period, or an hour's worth of a rule more often than hourly. A month's or a
 * year's period starts on its first day, as the rule's own days are written out
 */
pub(super) fn moved(
    rule: &ICalendarRecurrenceRule,
    start: NaiveDateTime,
    target: NaiveDateTime,
    back: i64,
) -> Option<NaiveDateTime> {
    let interval = i64::from(rule.interval.unwrap_or(1).max(1));

    match rule.freq {
        ICalendarFrequency::Secondly
        | ICalendarFrequency::Minutely
        | ICalendarFrequency::Hourly => {
            let unit = interval
                * match rule.freq {
                    ICalendarFrequency::Secondly => 1,
                    ICalendarFrequency::Minutely => 60,
                    _ => 3600,
                };
            let periods = (target - start).num_seconds() / unit - back * (3600 / unit).max(1);

            start.checked_add_signed(TimeDelta::try_seconds(periods.checked_mul(unit)?)?)
        }
        ICalendarFrequency::Daily | ICalendarFrequency::Weekly => {
            let unit = interval
                * if rule.freq == ICalendarFrequency::Weekly {
                    7
                } else {
                    1
                };
            let periods = (target.date() - start.date()).num_days() / unit - back;

            start.checked_add_signed(TimeDelta::try_days(periods.checked_mul(unit)?)?)
        }
        ICalendarFrequency::Monthly | ICalendarFrequency::Yearly => {
            let unit = interval
                * if rule.freq == ICalendarFrequency::Yearly {
                    12
                } else {
                    1
                };
            let months = |at: NaiveDateTime| i64::from(at.year()) * 12 + i64::from(at.month0());
            let periods = (months(target) - months(start)) / unit - back;
            let month = months(start).checked_add(periods.checked_mul(unit)?)?;

            NaiveDate::from_ymd_opt(
                i32::try_from(month.div_euclid(12)).ok()?,
                u32::try_from(month.rem_euclid(12)).ok()? + 1,
                1,
            )
            .map(|first| first.and_time(start.time()))
        }
    }
}

// sets a date, and its time if it has one, keeping its zone
pub(super) fn write(value: &mut PartialDateTime, at: NaiveDateTime) {
    value.year = u16::try_from(at.year()).ok();
    value.month = u8::try_from(at.month()).ok();
    value.day = u8::try_from(at.day()).ok();

    if value.has_time() {
        value.hour = u8::try_from(at.hour()).ok();
        value.minute = u8::try_from(at.minute()).ok();
        value.second = u8::try_from(at.second()).ok();
    }
}

pub(super) fn rule_of(component: &ICalendarComponent) -> Option<&ICalendarRecurrenceRule> {
    match component
        .property(&ICalendarProperty::Rrule)?
        .values
        .first()?
    {
        ICalendarValue::RecurrenceRule(rule) => Some(rule),
        _ => None,
    }
}

/*
 * a rule whose COUNT is over the limit made into one that ends at its last occurrence, as an
 * UNTIL, so `restart` can start it near the range: counting takes its occurrences from its own
 * start, a limit's worth at a time, each walk starting again at the last one found. Read once
 * with the file; false for one too long to walk, which keeps its COUNT
 */
pub(super) fn counted(calendar: &mut ICalendar) -> bool {
    let Some(master) = calendar.components.iter_mut().find(|component| {
        component
            .property(&ICalendarProperty::RecurrenceId)
            .is_none()
            && rule_of(component).and_then(|rule| rule.count).unwrap_or(0) as usize > LIMIT
    }) else {
        return true;
    };

    let mut walk = bare(master);
    let Some(ICalendarValue::PartialDateTime(first)) = walk
        .property(&ICalendarProperty::Dtstart)
        .and_then(|entry| entry.values.first())
        .cloned()
    else {
        return true;
    };
    let (Some(start), Some(mut rule)) = (first.to_date_time(), rule_of(&walk).cloned()) else {
        return true;
    };
    let start = start.date_time;
    let mut left = rule.count.unwrap_or(0) as usize;
    let mut from = start;
    let mut last = None;
    let mut walked = 0;

    loop {
        // after the first walk, its start is the last occurrence found, which it finds again
        let again = usize::from(last.is_some());
        let ask = (left + again).min(LIMIT);
        rule.count = u32::try_from(ask).ok();

        let found = starts(&mut walk, from, &rule);

        let new = found
            .iter()
            .filter(|&&at| last.is_none_or(|last| at > last))
            .count();
        left = left.saturating_sub(new);
        walked += new;
        last = found.iter().copied().max().or(last);

        if left == 0 || found.len() < ask || new == 0 {
            break;
        }
        if walked >= COUNTED {
            return false;
        }

        if again == 0 {
            implied(&mut rule, start);
        }
        let Some(next) = last else {
            break;
        };
        from = next;
    }

    let Some(last) = last else {
        return true;
    };
    for entry in &mut master.entries {
        if let Some(ICalendarValue::RecurrenceRule(rule)) = entry.values.first_mut() {
            rule.count = None;
            // a date's rule ends on a date, any other at a time
            let mut until = PartialDateTime {
                hour: first.has_time().then_some(0),
                minute: first.has_time().then_some(0),
                ..PartialDateTime::default()
            };
            write(&mut until, last);
            rule.until = Some(until);
        }
    }

    true
}

// how many occurrences `counted` walks at most
pub(super) const COUNTED: usize = 10 * LIMIT;

// a rule's start and itself alone, with no zone: the rule steps through its local times alone
pub(super) fn bare(master: &ICalendarComponent) -> ICalendarComponent {
    let mut walk = master.clone();
    walk.entries.retain_mut(|entry| match entry.name {
        ICalendarProperty::Dtstart => {
            entry
                .params
                .retain(|param| param.name != ICalendarParameterName::Tzid);
            true
        }
        ICalendarProperty::Rrule => true,
        _ => false,
    });

    walk
}

// the starts of a bare rule's first occurrences, up to the limit, from `from` by `rule`
pub(super) fn starts(
    walk: &mut ICalendarComponent,
    from: NaiveDateTime,
    rule: &ICalendarRecurrenceRule,
) -> Vec<NaiveDateTime> {
    for entry in &mut walk.entries {
        match (&entry.name, entry.values.first_mut()) {
            (ICalendarProperty::Dtstart, Some(ICalendarValue::PartialDateTime(value))) => {
                write(value, from);
            }
            (ICalendarProperty::Rrule, Some(ICalendarValue::RecurrenceRule(value))) => {
                **value = rule.clone();
            }
            _ => {}
        }
    }

    let head = ICalendarComponent {
        component_type: ICalendarComponentType::VCalendar,
        ..ICalendarComponent::default()
    };

    ICalendar {
        components: vec![head, walk.clone()],
    }
    .expand_dates(Tz::Floating, LIMIT)
    .events
    .iter()
    .map(|event| event.start.naive_local())
    .collect()
}

/*
 * split recurring events from the rest because calcard's occurrence limit applies to a whole
 * calendar, so a runaway rule would otherwise hide the events after it. Copies keep time zones and
 * each event's alarms (ADR 0043).
 */
pub(super) fn series(calendar: ICalendar) -> Vec<ICalendar> {
    let uid = |component: &ICalendarComponent| text(component, &ICalendarProperty::Uid);

    let recurring: HashSet<String> = calendar
        .components
        .iter()
        .filter(|component| component.property(&ICalendarProperty::Rrule).is_some())
        .filter_map(uid)
        .collect();

    // each event's alarms by its place, to go with it
    let mut alarms: HashMap<usize, Vec<ICalendarComponent>> = HashMap::new();
    for (index, event) in calendar.components.iter().enumerate() {
        if event.component_type != ICalendarComponentType::VEvent {
            continue;
        }

        let of: Vec<ICalendarComponent> = event
            .component_ids
            .iter()
            .filter_map(|&id| calendar.components.get(usize::try_from(id).ok()?))
            .filter(|alarm| alarm.component_type == ICalendarComponentType::VAlarm)
            .map(|alarm| ICalendarComponent {
                component_ids: Vec::new(),
                ..alarm.clone()
            })
            .collect();
        if !of.is_empty() {
            alarms.insert(index, of);
        }
    }

    let mut head = Vec::new();
    let mut timezones = Vec::new();
    let mut rest = Vec::new();
    let mut each: Vec<(Option<String>, Vec<ICalendarComponent>)> = Vec::new();

    for (index, mut component) in calendar.components.into_iter().enumerate() {
        component.component_ids.clear();

        match component.component_type {
            ICalendarComponentType::VCalendar => {
                head.push(component);
            }
            ICalendarComponentType::VTimezone => {
                timezones.push(component);
            }
            ICalendarComponentType::VEvent => {
                component.entries.retain(|entry| {
                    !matches!(
                        entry.name,
                        ICalendarProperty::Attendee
                            | ICalendarProperty::Organizer
                            | ICalendarProperty::Attach
                            | ICalendarProperty::Comment
                            | ICalendarProperty::Categories
                            | ICalendarProperty::Contact
                            | ICalendarProperty::Resources
                            | ICalendarProperty::RelatedTo
                            | ICalendarProperty::RequestStatus
                            | ICalendarProperty::Created
                            | ICalendarProperty::Dtstamp
                            | ICalendarProperty::LastModified
                            | ICalendarProperty::Other(_)
                    )
                });

                let key = uid(&component).filter(|uid| recurring.contains(uid));
                let alone =
                    key.is_none() && component.property(&ICalendarProperty::Rrule).is_some();

                // the event, then its alarms
                let mut with = vec![component];
                with.extend(alarms.remove(&index).unwrap_or_default());

                if key.is_none() && !alone {
                    rest.extend(with);
                } else if let Some(group) = each
                    .iter_mut()
                    .find(|(uid, _)| key.is_some() && *uid == key)
                {
                    group.1.extend(with);
                } else {
                    each.push((key, with));
                }
            }
            _ => {}
        }
    }

    pub(super) fn tzid(component: &ICalendarComponent) -> Option<&str> {
        component
            .property(&ICalendarProperty::Tzid)
            .and_then(|entry| entry.values.first())
            .and_then(|value| value.as_text())
    }

    // the VCALENDAR first, as calcard reads a calendar's root, then only time zones these events name
    let with_head = |events: Vec<ICalendarComponent>| {
        let mut components: Vec<ICalendarComponent> = Vec::with_capacity(head.len() + events.len());
        components.extend(head.iter().cloned());
        {
            let referenced: HashSet<&str> = events
                .iter()
                .flat_map(|component| &component.entries)
                .flat_map(|entry| {
                    let params = entry
                        .parameters(&ICalendarParameterName::Tzid)
                        .filter_map(|value| value.as_text());
                    let values = (entry.name == ICalendarProperty::Tzid)
                        .then(|| entry.values.iter().filter_map(|value| value.as_text()))
                        .into_iter()
                        .flatten();
                    params.chain(values)
                })
                .collect();

            for tz in &timezones {
                if tzid(tz).is_some_and(|id| referenced.contains(id)) {
                    components.push(tz.clone());
                }
            }
        }
        components.extend(events);
        link(&mut components);

        ICalendar { components }
    };

    let mut found: Vec<ICalendar> = each
        .into_iter()
        .map(|(_, events)| with_head(events))
        .collect();
    if !rest.is_empty() {
        found.push(with_head(rest));
    }

    found
}

// each event's children again: the alarms right after it, as `series` placed them
pub(super) fn link(components: &mut [ICalendarComponent]) {
    let mut event = None;

    for index in 0..components.len() {
        match components[index].component_type {
            ICalendarComponentType::VEvent => event = Some(index),
            ICalendarComponentType::VAlarm => {
                if let (Some(event), Ok(id)) = (event, u32::try_from(index)) {
                    components[event].component_ids.push(id);
                }
            }
            _ => event = None,
        }
    }
}
