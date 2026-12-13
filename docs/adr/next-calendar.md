# Calendar editing: a place, several days, a reminder and a repeat

Status: proposed for the next release. Extends ADR 0045 and ADR 0113.

## Context

The field that adds and changes Kanade's own events (ADR 0045, ADR 0113) could say one day and one
time, and a change rewrote only `SUMMARY`, `DTSTART` and `DTEND`. A place, a reminder or a repeat in
the file was kept but could not be seen or changed from the Surface, and an event over several days
was refused for change because the field could not say it. ADR 0113 deferred recurrence, time
zones and write-back.

## Decision

- **The text says more.** `[dates ][start[-end] ]title[@place][!reminder][*repeat]`. A date range
  `2026-10-15..2026-10-17` makes an all-day event cover every day of it, and a timed one run from
  its start on the first day to its end on the last. `@` to the end of a word gives a place (spaces
  allowed after it), `!15m` or `!1h` a reminder before the start (up to a week), and `*daily`,
  `*weekly`, `*weekdays`, `*monthly` or `*yearly` a repeat. A marker only counts at the start of a
  word: `Re: plan @ home` is a title. One that is meant as a marker and malformed (`*often`,
  `!15x`) is an error that keeps the text, as a malformed date or time is.
- **What is written.** A new event writes `LOCATION`, one `VALARM` (`ACTION:DISPLAY`, a `TRIGGER`
  before the start, a `DESCRIPTION` of the title) and `RRULE` beside its times. Times stay
  floating: no zone is written, and a file with a zoned time is still refused for change.
- **A change writes each thing only when it changed.** `LOCATION`, `RRULE` and the reminder are
  rewritten in place when the typed text differs from what the Surface showed, and left alone
  otherwise, so one changed elsewhere while the field was open is kept unless the user changes it.
  `SUMMARY` and the times are written as before. Everything else in the file stays where it was.
- **A repeat is changed carefully.** The field says a rule by its frequency, so a rule with an
  `UNTIL`, a `COUNT` or a `BYDAY` still shows as `*weekly`, and a title or date change keeps it
  whole. Changing the repeat itself is refused (`Its file holds more than Kanade can change
  safely`) unless the file's rule is exactly one Kanade writes. A later occurrence of a repeat is
  not the event, so changing one is refused (`The field cannot say this event; change its file`):
  it would move the whole series to that day.
- **A reminder is changed carefully.** It changes only a file with one alarm, whose action shows
  and whose trigger is a plain duration from the start; otherwise it is refused. The alarm's other
  lines are kept, and removing the reminder removes the whole alarm.
- **What is not changed.** An event with exceptions (`RDATE`, `EXDATE`, `EXRULE`,
  `RECURRENCE-ID`) or a `DURATION` is still refused, as are zoned times, another UID's event and a
  file with more than one event.
- **No write-back.** `calendar.paths`, Google's synced events and subscription files stay
  read-only (ADR 0015, ADR 0016, ADR 0062); CalDAV was removed (ADR 0045). A Google event has no
  event id, ETag or write scope here, and a write would need conflict handling and a live account
  to test. Kanade changes only the events it keeps in its own directory.

## Alternatives

**A richer grammar with a zone, a place with commas, repeats by day.** More to type, and each part
needs its own error state. The field stays a line of text; the file remains the place for anything
it cannot say.

**Write back to a vdir under `calendar.paths`.** That directory is another tool's (vdirsyncer,
khal), so a write would race it and could overwrite a server's copy with no ETag to check. ADR 0015
keeps it read-only.

**A Google write scope now.** It needs a new consent screen scope, the event id and ETag kept per
event, conflict handling and a live account to verify; none of that can be tested here, and the
mirror holds expanded single occurrences, not the series and its id.

## Consequences

- A place, a reminder and a repeat can be typed, read back and changed on Kanade's own events.
- An event over several days can be changed, and its days are kept.
- A repeat's later occurrence, and a repeat or reminder the field cannot say, is refused rather
  than cut to fit; the file can still be edited by hand, and the event removed.
- Time zones and writing back to Google, CalDAV or a subscribed feed are still not done.
