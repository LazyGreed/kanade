# Umbriel

Install Umbriel separately, then follow [Installation](Installation.md) for Kanade. At startup Kanade checks `$UMBRIEL_SOCKET` or `$XDG_RUNTIME_DIR/umbriel-$WAYLAND_DISPLAY.sock`. If it can reach Umbriel, it follows Umbriel's events. Otherwise it tries niri.

## Startup

The installer copies `dist/umbriel/config.toml` only if you have no user config. If you already have one, add `"kanade"` to the `autostart` list under `[general]` and make sure Umbriel can find `~/.cargo/bin` on `PATH`. Start Kanade once. The systemd user unit belongs to niri.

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

Save validates the old and new files with `umbriel config validate -c <file>`, replaces the file and requests `umbriel msg config-reload`. Without the executable, validation covers TOML syntax only. If reload fails, the running compositor may still use the old settings. Use Undo or [restore a backup](CLI.md#compositor-config) from `$XDG_STATE_HOME/kanade/umbriel-config/`.

Kanade follows a symlink if you own both the link and its regular-file target, both paths are outside `/etc`, and the target and its directory are writable. It preserves the link. Hard links and concurrent edits block the write.

Recommended rule switches write immediately. `blur-kanade` enables blur behind Kanade windows and `overview-wallpaper` keeps the wallpaper in the overview. For monitors, open [Displays](Settings.md#displays). Keep saves changes under `[output."<connector>"]`.

## Capture and windows

Use `kanade capture screenshot area` or `output`. Install `grim` for output shots and `slurp` with `grim` for the fallback area picker. Kanade offers the PNG to `wl-copy`. A clipboard failure leaves the saved file intact.

Window screenshots, color picking, dynamic cast targets, stopping a share through niri and screen or window recording require niri. The Dock can list and focus Umbriel windows. Use Umbriel's close shortcut to close one.

## Recovery

Under Umbriel, `kanade` starts `kanade-recover`. This parent process restarts the shell when it exits. Run `kanade status` for the parent PID and `kanade doctor` to check ownership. To stop Kanade while unlocked, send SIGTERM to the parent. Stopping only the child triggers a restart.

The parent remembers pending and confirmed locks in memory. A replacement shell relocks after a crash, even if the previous shell unlocked just before it crashed and never confirmed the unlock. The parent cannot detect a hung child.

**Keep the parent running while locked.** If it dies abruptly, the child exits and the parent loses the lock state. The session can stay blank. Use another TTY to start a compatible replacement locker. Ending the session risks losing unsaved work.
