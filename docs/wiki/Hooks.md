# Hooks

A hook is your own command run at a moment of the session: pause a player on
lock, retheme on a wallpaper, save state before a log out. `hooks.<event>` in the
config holds it as a list of strings, the program first and its arguments after,
with no shell between. `["sh", "-c", "..."]` is there when you want one. The keys
and their defaults are in [Configuration](Configuration.md); hooks are set in
config files only, never by `kanade config set` or the Settings window.

A hook runs as you, on a thread of its own, so the shell never waits for
it, except where the moment itself must: `suspend`, `logout`, `reboot` and
`poweroff` are waited for, bounded, as the lifecycle limits below say.

## Events

The set is closed. Each event has one command.

| Event | Fires | Payload |
| --- | --- | --- |
| `lock` | niri holds the lock | none |
| `unlock` | the lock ended | none |
| `suspend` | before sleep, before the lock is asked | none |
| `resume` | the machine woke, or a sleep failed | none |
| `wallpaper` | a wallpaper was set or shown | `KANADE_WALLPAPER`, its path |
| `tone` | `appearance.tone` changed | `KANADE_TONE`, `dark` or `light` |
| `charger` | the charger went in or out | `KANADE_CHARGER`, `plugged` or `unplugged` |
| `started` | the shell started, every Module that is on has | none |
| `dnd` | Do Not Disturb went on or off | `KANADE_DND`, `on` or `off` |
| `power_profile` | the active power profile changed | `KANADE_POWER_PROFILE`, its name |
| `logout` | before logind is asked to end the session | none |
| `reboot` | before logind is asked to restart | none |
| `poweroff` | before logind is asked to power off | none |

`charger`, `wallpaper` and `power_profile` take their first observation as a
baseline: starting Kanade fires none of them. A Module that is off fires nothing,
and neither does an off `hooks` Module.

## What the command gets

- `KANADE_HOOK`: the event name, such as `wallpaper`.
- `KANADE_HOOK_VALUE`: the event's payload under one name for every event, empty
  for one that carries none. A script that handles any event can read this one
  variable; the event's own variable above keeps its name beside it.
- The event's own variable, for the events that have one.
- Its argv exactly as the config lists it, and no stdin.

Kanade's environment is cleared first. The child inherits only what finds its
program and home (`PATH`, `HOME`, `TERM`, `USER`, `LOGNAME`, `SHELL`), the
session's locale and directories (`LANG`, `LC_*`, every `XDG_*` including
`XDG_RUNTIME_DIR`), what draws and talks to the session (`WAYLAND_DISPLAY`,
`DISPLAY`, `XAUTHORITY`, `DBUS_SESSION_BUS_ADDRESS`, `PULSE_SERVER`,
`SSH_AUTH_SOCK`) and the shell's own `KANADE_*`. A variable whose name says it
carries a credential is withheld (`*_TOKEN`, `*_KEY`, `*_CREDENTIALS`, `SECRET*`,
`PASSWORD*`, `AWS_*`, `OPENAI_*`, `ANTHROPIC_*`, `CI_*`), so a secret Kanade was
started with does not reach a command the config lists. The hook protocol's own
names are never inherited: `KANADE_HOOK`, `KANADE_HOOK_*` and the event payload
variables are set by the fire alone, so a stale payload from the environment
Kanade was started in cannot name an event that did not happen.

## Lifecycle and limits

- One run of an event is in flight at a time. A fire meanwhile is dropped,
  counted, and said once on stderr; events never wait on each other.
- A command runs for at most `hooks.timeout` seconds (default 10, 1 to 300), then
  it is killed. Only the direct child is killed: a `sh -c` command's own children
  may live on, so `exec` the last one when it must.
- A run is under `setpriv --pdeathsig KILL`, so it dies with Kanade. Without
  `setpriv` on `PATH` no hook runs at all, and Kanade says once to install
  util-linux.
- At most 4 KiB of the command's stderr is read; the rest is drained unread, so a
  flood grows neither memory nor a status line.
- `logout`, `reboot` and `poweroff` are waited for before logind is asked, up to
  `hooks.timeout` and at most 3 s. `suspend` is waited for only as long as
  logind's delay allows. A waiter that gives up stops the run: the command is
  killed instead of outliving the bound it was given.
- A command that leaves a background process holding its pipes behind still ends
  its run with the command, not with that process.

## Failures

A failure shows once on stderr with the event and the first line of the
command's own error, and in `kanade status` with the streak. It is never an
Activity, so a broken hook never reaches the island. A command Kanade could not
start is a refusal, in Kanade's own words; one whose output was lost may have
acted, so it counts as a failure of the command's, never as the last refusal.
`kanade status` also has one line for the hooks: how many commands are
configured and the last refusal, if any.

## Example

```toml
[hooks]
lock = ["playerctl", "pause"]
unlock = ["playerctl", "play"]
wallpaper = ["sh", "-c", "matugen image \"$KANADE_WALLPAPER\""]
charger = ["sh", "-c", "case \"$KANADE_HOOK_VALUE\" in plugged) brightnessctl set 80% ;; *) brightnessctl set 40% ;; esac"]
```

See ADR [0055](../adr/0055-hooks-run-user-commands.md) and
[0076](../adr/0076-more-hook-events.md).
