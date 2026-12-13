# Umbriel

Install Umbriel separately, then follow [Installation](Installation.md) for Kanade. At startup Kanade checks `$UMBRIEL_SOCKET` or `$XDG_RUNTIME_DIR/umbriel-$WAYLAND_DISPLAY.sock`. If it can reach Umbriel, it follows Umbriel's events. Otherwise it tries niri.

## Startup

The installer copies the [sample config](../../dist/umbriel/config.toml) if yours is missing. Otherwise add `"kanade"` once to `autostart` under `[general]`. Make sure Umbriel can find `~/.cargo/bin` on `PATH`, then log in again. Leave the [niri user service](Niri.md#startup) to niri.

The supplied config enables blur behind Kanade and optionally includes `kanade.toml`. If you use `appearance.sync`, change colors in Kanade's Appearance settings. Kanade rewrites that include.

## Key bindings

Add entries to the existing `[keybinds]` table. `Mod` means Super. The supplied config includes these shortcuts.

```toml
[keybinds]
"Mod+comma" = "spawn kanade settings open"
"Mod+Space" = "spawn kanade launcher toggle"
"Mod+L" = "spawn kanade lock"
```

`kanade keys open` lists Umbriel bindings, including those from included files, alongside nonconflicting niri bindings. [Settings](Settings.md#key-bindings) can rename a chord in the main file. Edit included files directly.

## Editing the config

`kanade settings open umbriel` edits `$UMBRIEL_CONFIG` or `$XDG_CONFIG_HOME/umbriel/config.toml` (normally `~/.config/umbriel/config.toml`). If your file is missing, Settings can create it from the supplied default. Keys can read `/etc/umbriel/config.toml` as a fallback. Kanade leaves system files alone.

```sh
kanade umbriel-config validate
kanade umbriel-config get layout.gap
kanade umbriel-config rules
```

When you press Save, Kanade checks both files with `umbriel config validate -c <file>` before replacing the original. Without the executable it can check only TOML syntax.

Kanade then requests `umbriel msg config-reload`. If that fails, the file contains your changes but the running session may still use the old settings. Use Undo or [restore a backup](CLI.md#compositor-config) from `$XDG_STATE_HOME/kanade/umbriel-config/`.

Kanade follows a symlink if you own both the link and its regular-file target, both paths are outside `/etc`, and the target and its directory are writable. It preserves the link. Hard links and concurrent edits block the write.

Recommended rule switches write immediately. `blur-kanade` enables blur behind Kanade windows and `overview-wallpaper` keeps the wallpaper in the overview. For monitors, open [Displays](Settings.md#displays). Keep saves changes under `[output."<connector>"]`.

## Capture and windows

Install `grim` for output and window screenshots, `slurp` for the fallback area picker and `wl-copy` for the clipboard. Run `kanade capture screenshot area`, `window` or `output` and keep the printed path if copying fails.

**Check what covers your window.** On Umbriel a window screenshot captures its visible rectangle. A window recording with `wf-recorder` keeps that rectangle even if you move the window. Anything underneath can appear in the video. Focus the window before starting.

For capture by window ID, color picking, switching dynamic cast targets or stopping a share through niri, see [niri](Niri.md#capture-and-windows). The Dock can list and focus Umbriel windows. Use Umbriel’s close shortcut to close one.

## Recovery

Under Umbriel, `kanade` starts `kanade-recover`. This parent process restarts the shell when it exits. Run `kanade status` for the parent PID and `kanade doctor` to check ownership. To stop Kanade while unlocked, send SIGTERM to the parent. Stopping only the child triggers a restart.

The parent remembers pending and confirmed locks in memory. A replacement shell relocks after a crash, even if the previous shell unlocked just before it crashed and never confirmed the unlock. The parent cannot detect a hung child.

**Keep the parent running while locked.** If it dies abruptly, the child exits and the parent loses the lock state. The session can stay blank. Use another TTY to start a compatible replacement locker. Ending the session risks losing unsaved work.
