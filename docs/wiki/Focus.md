# Focus

Start a single work period or a Pomodoro cycle.

```sh
kanade focus start 45m
kanade focus pomodoro
kanade focus pomodoro 25m 5m 15m 4 --workspace 3 --profile notebook
kanade focus status
kanade focus cancel
```

A Pomodoro cycle alternates work and short breaks, then ends after one long break in place of the last short break. The four arguments are work duration, short break, long break and work rounds. Omit trailing arguments to use `timer.pomodoro.*` settings. Durations run from `1s` to `24h`, including combinations like `1h30m`. Choose 1 to 12 rounds.

`status` shows the quiet switches, phase, round and remaining time. With the Timer module enabled, a separate countdown appears on the island. An ordinary timer can run alongside it. Cancel the current Focus session before starting another.

## What changes

During work, Focus uses the same Do Not Disturb, caffeine and night light settings as `kanade focus on`. A break, cancellation or completion releases only switches the session turned on and still owns. If Focus was already on, it stays on through breaks. Manual `on`, `off` and `toggle` end the schedule and apply your choice. A shell restart forgets the session and its switch ownership.

To change workspace or appearance, add either flag after the durations.

- `--workspace 3` requests a one-time switch to an existing workspace by index on the focused output. This uses the niri, Sway or Hyprland workspace feed. An unavailable target refuses the start. A later compositor failure is logged and the session continues. Focus never moves you back.
- `--profile notebook` applies a shell appearance for the whole session, including breaks. Choose `custom`, `studio`, `notebook` or `glass`. When the session ends, the current settings and context rules determine the appearance. The option does not write a profile to disk.
