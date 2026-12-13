# Hooks

## Pause a player on lock

To pause playback when the screen locks, install `playerctl` and make sure Kanade can find `setpriv` from util-linux on `PATH`. Save this as `~/.config/kanade/hooks.toml`. Settings and `kanade config set` refuse hook commands.

```toml
[hooks]
lock = ["playerctl", "pause"]
timeout = 10
```

Run `kanade status` to check the hook count. The example runs `playerctl pause` as your user when the lock takes effect. Each event takes one command with no standard input.

Kanade passes arguments literally. If you need a variable such as `$KANADE_WALLPAPER`, invoke a shell explicitly. For example, add this line under `[hooks]` to run Matugen when the wallpaper changes.

```toml
wallpaper = ["sh", "-c", 'exec matugen image "$KANADE_WALLPAPER"']
```

## Choose an event

Read `KANADE_HOOK` for the event name and `KANADE_HOOK_VALUE` for its value. For example, a charger hook receives `charger` and either `plugged` or `unplugged`. The named variables below carry the same values. Events with no value pass an empty string.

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
