# Calendar

Run `kanade calendar open`. Use the arrow keys to pick a day, `n` and `p` to change months, and Home or `t` to return to today. Tab switches between the month and the day's agenda. In the agenda, Up and Down select an event.

## Add a local event

Press `a`, type one line and press Enter to save. Escape cancels. Try these on the selected day, or start with a date to choose another day.

```text
Day off
14:30 Dentist @Clinic, 2nd floor !15m
09:00-09:30 Team call ~Europe/Berlin !10m *weekdays
2026-10-15..2026-10-17 Conference
2026-10-15..2026-10-16 22:00-06:00 Night shift
```

Without a time, the event lasts all day, including the last date in a range. A start time alone gives you an hour. For an overnight event, include both dates and both times.

Put optional details after the title in this order, with a space before each marker.

| Detail | Example | Effect |
| --- | --- | --- |
| Place | `@Room 4` | The place can contain spaces. |
| Time zone | `~Europe/Berlin` | Use a name such as `Europe/Berlin` to keep Berlin time across daylight saving changes. Timed events only. Without a zone, the time follows your local clock. |
| Reminder | `!15m` or `!1h` | Set a reminder up to a week before the start. |
| Repeat | `*weekly` | Also accepts `*daily`, `*weekdays`, `*monthly` and `*yearly`. |

## Edit or remove an event

Select a local event and press `e` or click Edit. Keep its original time zone in the field. To change zones, edit the underlying file. For a repeating event, edit the first occurrence to change the series.

Hold `d` or the Remove button to delete the event. **Removing a repeat deletes the whole series.** There is no undo. Kanade stores each event in a private `.ics` file under `$XDG_DATA_HOME/kanade/events` (normally `~/.local/share/kanade/events`).

If you see `Changed elsewhere`, check the updated event before trying again. Kanade refuses edits that would lose information, such as changes to a file containing multiple events or recurrence exceptions.

## Show other calendars

Kanade watches `$XDG_DATA_HOME/calendars` by default. To read other `.ics` files or folders, set `paths` in your [configuration](Configuration.md). Kanade searches subfolders too.

```toml
[calendar]
paths = ["~/.local/share/calendars", "~/Documents/holidays.ics"]
reminder = 10
```

This adds a ten-minute reminder to timed events without their own alarm. Set `reminder = 0` to use only the events' own alarms.

For a public feed, add its HTTPS address to `subscriptions` under `[calendar]`. Kanade also accepts `webcal://` over HTTPS. Run `kanade calendar-subscriptions sync` to refresh now or `kanade calendar-subscriptions status` to check for errors. Kanade refreshes hourly by default and keeps the last good copy if a fetch fails.

Files from `paths`, subscriptions and [Google Calendar](Google-Calendar.md) are read-only here. Edit them at the source.
