# niri

If you already use niri, [install Kanade with `--shell-only`](Installation.md#existing-niri-or-umbriel-session). Keep your KDL file. You can copy individual shortcuts and layer rules from [Kanade’s niri config](../../dist/niri/config.kdl).

## Startup

From a TTY, run `niri-session`. With systemd, `niri.service` starts the [Kanade user service](../../dist/kanade.service) that the installer enabled. For a manual build, [install the unit](Installation.md#manual-build) first. Remove any `spawn-at-startup "kanade"` line so you only start one copy.

In a terminal inside niri, check both services and ask the shell for its status.

```sh
systemctl --user status niri.service kanade.service
kanade status
kanade api v1 capabilities
kanade doctor
```

The service runs `~/.cargo/bin/kanade` and restarts it after an exit. **Keep the service running while locked.** If niri shows a red screen after repeated crashes, [check the log and recover the lock screen](Installation.md#recover-a-failed-niri-service) from another TTY.

### Direct startup

If you run `niri` directly without `niri.service`, try `kanade` in a terminal inside that session. To start it at login, add the following at the top level of `~/.config/niri/config.kdl`.

```kdl
spawn-at-startup "kanade"
```

This runs once at startup. You lose the service’s automatic restart if the shell crashes while locked. Prefer `niri-session` with systemd if you use Kanade as your locker.

## Key bindings

Copy the shortcuts inside the braces into your existing `binds` block. Replace any bindings that use the same keys. In a standalone niri session, `Mod` defaults to Super.

```kdl
binds {
    Mod+Space { spawn-sh "kanade launcher toggle"; }
    Mod+comma { spawn-sh "kanade settings open"; }
    Mod+L { spawn-sh "kanade lock"; }
}
```

Try **Mod+Space** first. If `kanade launcher toggle` works in a terminal but the shortcut fails, check that `~/.cargo/bin` is on niri’s `PATH` at login. Run `kanade keys open` to see [shortcuts](Keyboard.md) and check [PAM](Keyboard.md#idle-and-locking) before relying on the lock shortcut.

## Layer rules

Run `kanade niri-config rules` to check your file. The supplied config already includes the first two rules. Apply only what you need. Each command writes immediately.

| Command | When to use it |
| --- | --- |
| `kanade niri-config rules apply overview-backdrop` | The wallpaper disappears when you open the overview. |
| `kanade niri-config rules apply blur-xray` | You chose Blur but windows behind the Island, Dock, banners or Launcher still look sharp. |
| `kanade niri-config rules apply screencast-banners` | You want niri to replace notification banners with black rectangles in screencasts. |

Blur needs niri 26.04 with `ext_background_effect`. Without support, Kanade uses an opaque finish.

The last rule targets `kanade-banners` only. Privacy dots, the Island and the open notification list stay visible. It won’t protect screenshots. Keep the scope at `screencast` so Kanade can still capture its own layers.

## Validate changes

```sh
kanade niri-config validate
kanade niri-config get layout.gaps
kanade niri-config bindings
kanade niri-config backups
```

Kanade reads `$NIRI_CONFIG` or `$XDG_CONFIG_HOME/niri/config.kdl`, usually `~/.config/niri/config.kdl`. To check another file, use `kanade niri-config --config ./config.kdl validate`. A warning about the optional `kanade.kdl` include is normal before Appearance writes its colors.

Open `kanade settings open niri` to preview pending edits. [Settings](Settings.md#niri) checks the original and proposed KDL with `niri validate`. If niri rejects a reload, it keeps the previous settings. Check the footer and [restore a backup](CLI.md#compositor-config) if needed. Edit included files directly. Use [Displays](Settings.md#displays) for a timed monitor trial.

## Capture and windows

The supplied **Mod+Shift+S** runs niri’s screenshot picker. For Kanade’s annotation tools, enable `capture.annotate` and run `kanade capture screenshot area`. Use `kanade capture color` for a pixel’s hex value.

To record one window, find its ID with `niri msg windows`. For example, `kanade capture record start window 12 mic` records window 12 with the microphone. Keep it visible and finish with `kanade capture record stop`. [Capture](Capture.md) lists encoder dependencies and explains how to switch a running share that supports dynamic targets.

## Troubleshoot IPC

If the Island appears but the window list is empty, run these inside niri.

```sh
printenv NIRI_SOCKET
niri msg windows
journalctl --user -u kanade.service -b
```

Check `result.compositor.name` in the [capabilities reply](Compatibility.md). For niri, expect `niri` and `capture.window` set to `tracked`.

Kanade uses `NIRI_SOCKET` to follow window and workspace changes. If `niri msg windows` fails too, check the session environment before changing bindings. If both compositor sockets are reachable, Kanade prefers [Umbriel](Umbriel.md). Check which session started the shell, especially when running one compositor inside another.
