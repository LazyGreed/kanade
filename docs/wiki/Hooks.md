# Hooks

## Pause a player on lock

Install `playerctl` and make sure `setpriv` from util-linux is on Kanade's `PATH`. Add the following to a TOML file under `~/.config/kanade/`. Only config files can define hook commands. Settings and `kanade config set` refuse them.

```toml
[hooks]
lock = ["playerctl", "pause"]
timeout = 10
```

Run `kanade status` to check the configured hook count. Each event takes one command, run as your user with no standard input. Kanade passes the program and arguments literally. For variable expansion, invoke a shell explicitly. For example, add this line under `[hooks]` if you use Matugen.

```toml
wallpaper = ["sh", "-c", 'exec matugen image "$KANADE_WALLPAPER"']
```

## Choose an event

Every command receives `KANADE_HOOK` with the event name and `KANADE_HOOK_VALUE` with the value below, empty for events without one. The named variables hold the same values.

| Event | When it runs | Value |
| --- | --- | --- |
| `started` | After enabled modules start | None |
| `lock`, `unlock` | When the lock takes effect or ends | None |
| `suspend`, `resume` | Before the sleep lock request, then on wake or failed sleep | None |
| `wallpaper` | When the wallpaper changes | `KANADE_WALLPAPER`, image path |
| `tone` | When the appearance tone changes | `KANADE_TONE`, `light` or `dark` |
| `charger` | When power connects or disconnects | `KANADE_CHARGER`, `plugged` or `unplugged` |
| `dnd` | When Do Not Disturb changes | `KANADE_DND`, `on` or `off` |
| `power_profile` | When the active power profile changes | `KANADE_POWER_PROFILE`, profile name |
| `logout`, `reboot`, `poweroff` | Before Kanade asks logind to act | None |

The initial wallpaper, charger state and power profile don't trigger hooks. Both `hooks` and the module providing the event must be enabled.

## Diagnose a missed hook

- Check `kanade status` for refusals and repeated failures. Kanade logs the first line of a failing command's error to stderr. Without `setpriv`, no hooks run.
- Kanade passes a limited environment including `PATH`, `HOME`, locale, session and XDG variables. Don't rely on your interactive shell settings. The command list allows 32 entries of up to 4096 bytes each.
- If the previous run of the same event is still active, Kanade drops the new one. Different events can run concurrently.
- `timeout` accepts 1 to 300 seconds and defaults to 10. Logout, reboot and poweroff wait at most three seconds. Suspend waits only as long as logind allows. A failed hook cannot veto the action.
- Kanade stops the direct child on timeout or shell exit. Descendants can survive. Use `exec` for the final command in a shell script when it must stop too.
