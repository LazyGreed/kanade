use super::*;

#[derive(Debug, Clone, PartialEq)]
pub struct Reminded {
    // its event's UID, the title for one with none; a change to one occurrence shares it
    pub uid: String,
    pub occurrence: Occurrence,

    // its event's own alarms that show, none for one that has none
    pub triggers: Vec<Trigger>,

    // the meeting its event links to, if its URL, location or description has one (`meeting`)
    pub link: Option<String>,
}

// when an alarm goes off (RFC 5545 3.8.6.3)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trigger {
    // this many seconds after the occurrence starts, or ends; before it when negative
    Start(i64),
    End(i64),

    // at this moment, in seconds since the epoch, whichever occurrence it is
    At(i64),
}

/*
 * the triggers of an event's alarms that show, DISPLAY and AUDIO alike; an EMAIL or a PROCEDURE
 * is for another program, and Apple's ACTION:NONE is no alarm
 */
pub(super) fn triggers(
    calendar: &ICalendar,
    event: &ICalendarComponent,
    local: &impl Fn(i64) -> Option<NaiveDateTime>,
) -> Vec<Trigger> {
    event
        .component_ids
        .iter()
        .filter_map(|&id| calendar.components.get(usize::try_from(id).ok()?))
        .filter(|alarm| alarm.component_type == ICalendarComponentType::VAlarm)
        .filter(|alarm| {
            matches!(
                alarm
                    .property(&ICalendarProperty::Action)
                    .and_then(|action| action.values.first()),
                Some(ICalendarValue::Action(
                    ICalendarAction::Display | ICalendarAction::Audio
                ))
            )
        })
        .filter_map(|alarm| trigger(alarm, local))
        .collect()
}

pub(super) fn trigger(
    alarm: &ICalendarComponent,
    local: &impl Fn(i64) -> Option<NaiveDateTime>,
) -> Option<Trigger> {
    let entry = alarm.property(&ICalendarProperty::Trigger)?;

    match entry.values.first()? {
        ICalendarValue::Duration(duration) => {
            let seconds = duration.as_seconds();
            let end = entry.params.iter().any(|param| {
                param.name == ICalendarParameterName::Related
                    && param.value == ICalendarParameterValue::Related(ICalendarRelated::End)
            });

            Some(if end {
                Trigger::End(seconds)
            } else {
                Trigger::Start(seconds)
            })
        }
        // UTC as RFC 5545 asks; one with no zone is when the local clock reads it
        ICalendarValue::PartialDateTime(at) if at.has_time() => {
            let at = at.to_date_time()?;

            match at.offset {
                Some(_) => at
                    .to_date_time_with_tz(Tz::UTC)
                    .map(|at| Trigger::At(at.timestamp())),
                None => instant(at.date_time, local).map(Trigger::At),
            }
        }
        _ => None,
    }
}

// by start, all-day ones first
