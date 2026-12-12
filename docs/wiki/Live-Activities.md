# Live Activities and Hooks

Two ways a program reacts to the shell: a **live Activity** shows what it is doing on the Island, and a **hook** runs a command when something happens.

## Live Activities

A live Activity is a line on every island posted by a program: a title, an optional progress bar and a detail line. They come from `kanade activity`, from notifications' progress, and from an app's launcher entry. The `live` Module is on by default.

- At most 8 are live at once, of which notifications hold at most 3 and launcher entries at most 2 (a newer one takes the oldest's place). Another client Activity past 8 is refused until one ends.
- An id is 1 to 64 letters, digits, `.`, `_` or `-`, and may not begin with `notification.`. Starting an id again starts it afresh.
- A live Activity its program stops talking to is withdrawn after `live.stale`, 30 minutes by default (1 to 1440). `activity touch` says it still runs.
- Titles and details are one line of plain text, control characters becoming spaces, cut to 80 and 160 characters, and never logged. A change within 250 ms of the last is held and shown when it is due; one that changes nothing shows nothing.

```sh
kanade activity start build "Building kanade"
kanade activity progress build 40
kanade activity detail build "compiling view"
kanade activity end build "done"
```

| Verb | Does |
|---|---|
| `start <id> <title>` | posts the Activity |
| `progress <id> <amount>` | a percent (`40`, `40%`) or a fraction (`0.4`); draws a bar |
| `detail <id> [<text>]` | a line under the title; none clears it |
| `end\|fail <id> [<text>]` | ends it as done or failed, shown for 10 s on the focused output |
| `touch <id>` | says it still runs |
| `list` | each live one: id, progress (`-` when none), title, tab-separated |
| `actions <id> [<key>=<label>]...` | up to 3 buttons, replacing those it had; none clears them |
| `pressed <id>` | takes the oldest waiting press, prints its key; exit 1 with none |
| `wait <id> [--timeout <seconds>]` | waits for a press, prints its key; exit 1 on timeout |
| `run <id> <title> [--action <key>=<label>]... -- <command>...` | runs a command with an Activity for it, ended as done on exit 0 and failed otherwise, and exits as the command did |

**Buttons.** A key is 1 to 32 of `a-z`, `0-9`, `_`, `-`; a label is one line cut to 24 characters and never the shell's own words (`Cancel`, `Now`, `Dismiss`, `Stop`, `Confirm`). The buttons show on Peek only. Kanade never runs anything for a press: it queues the key for the poster to read with `pressed` or `wait`. At most 4 presses wait, the oldest dropped, and a pressed button shows `...` until the poster's next `detail`, `progress`, `end`, `fail` or `actions`, or 10 seconds.

`activity run` reads presses itself: `--action cancel=<label>` sends SIGTERM to the command on a press. It exits 127 when the command cannot start and 128 + the signal when one ended it. The signal goes to the command, not its process group.

## Hooks

A hook is a command the config lists for an event. They are in `[hooks]` ([Configuration](Configuration.md)), each a list of strings: the program and its arguments, run without a shell. At most 32 arguments, each at most 4096 bytes.

```toml
[hooks]
lock = ["notify-send", "Kanade", "locked"]
charger = ["sh", "-c", "echo $KANADE_CHARGER >> ~/power.log"]
timeout = 10
```

| Event | Fires | Environment |
|---|---|---|
| `lock`, `unlock` | the lock is held, or ended | |
| `wallpaper` | a wallpaper is set or shown | `KANADE_WALLPAPER` its path |
| `tone` | `appearance.tone` changes | `KANADE_TONE` `dark` or `light` |
| `charger` | the charger goes in or out | `KANADE_CHARGER` `plugged` or `unplugged` |
| `suspend`, `resume` | the machine sleeps (before the lock is asked), wakes, or a sleep failed | |
| `started` | the shell started, once every Module that is on has | |
| `dnd` | Do Not Disturb goes on or off | `KANADE_DND` `on` or `off` |
| `power_profile` | the power profile changes (not the one at start) | `KANADE_POWER_PROFILE` its name |
| `logout`, `reboot`, `poweroff` | before logind is asked to end, restart or power off | |

`KANADE_HOOK` names the event in every run.

- `hooks.timeout` is 1 to 300 seconds, 10 by default. A command still running is killed.
- One run of an event is in flight at a time; a fire meanwhile is dropped, so a slow command never piles up.
- A hook runs only under `setpriv --pdeathsig KILL` from util-linux, with an allow-listed environment, so it never outlives Kanade. Without `setpriv` no hook runs, and Kanade says so once.
- The Module that owns an event must be on, and so must `hooks`. A hook is set in a config file only: `kanade config set` and Settings refuse it.
- A logout, restart or power off waits for its hook up to `hooks.timeout`, and at most a few seconds. Nothing is prevented or cancelled.
- `kanade status` reports how many hooks are configured and the last refusal. A background process a hook leaves behind is not held by Kanade.

See [ADR 0042](../adr/0042-live-activities-from-outside.md), [ADR 0055](../adr/0055-hooks-run-user-commands.md) and [ADR 0110](../adr/0110-external-live-activities-carry-actions-and-hear-them-pressed.md).
