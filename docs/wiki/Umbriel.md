# Umbriel

Install Umbriel separately, then follow [Installation](Installation.md) for Kanade. At startup Kanade checks `$UMBRIEL_SOCKET` or `$XDG_RUNTIME_DIR/umbriel-$WAYLAND_DISPLAY.sock`. If it can reach Umbriel, it follows Umbriel's events. Otherwise it tries niri, then the [Sway and Hyprland workspace adapters](Compatibility.md#sway-and-hyprland-workspaces).

## Startup

The installer copies the [sample config](../../dist/umbriel/config.toml) if yours is missing. Otherwise add `"kanade"` once to `autostart` under `[general]`. Make sure Umbriel can find `~/.local/bin` on `PATH`, then log in again. Leave the [niri user service](Niri.md#startup) to niri.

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
kanade umbriel-config backups
```

When you press Save, Kanade checks both files with `umbriel config validate -c <file>` before replacing the original. Without the executable it can check only TOML syntax.

Kanade then requests `umbriel msg config-reload`. If that fails, the file contains your changes but the running session may still use the old settings. Use Undo or [restore a backup](CLI.md#compositor-config) from `$XDG_STATE_HOME/kanade/umbriel-config/`.

Kanade follows a symlink if you own both the link and its regular-file target, both paths are outside `/etc`, and the target and its directory are writable. It preserves the link. Hard links and concurrent edits block the write.

For monitors, open [Displays](Settings.md#displays). Keep updates a matching `[output."<connector>"]` or EDID table (preferring the connector table when both exist), or creates `[output."<connector>"]`. The `overview-wallpaper` rule keeps the wallpaper in the overview.

## Animation presets

In **Umbriel → Animations**, choose **Fade** (125 ms, full size), **Quick** (150 ms, pop in at 75%) or **Smooth** (250 ms, zoom from 50%). The same scale applies when floating windows minimize toward the bottom center of the display. Restore reverses the animation. Opening applies to new windows from any launcher.

Presets replace the opening, minimize and workspace curves with `easeout` and set each duration separately. They preserve the global duration, switches and workspace style. Reset the corresponding duration before choosing a spring, which sets its own timing. Adjust any field before **Save**, or use **Discard** to drop pending edits. **Reset** on a duration restores inherited timing.

**Slide** works without a shader. **Reveal** requires an included animation shader. For example, include Umbriel’s `effects/animation/workspace_wipe/effect.toml` and enter `workspace_wipe` under **Workspace reveal effect**.

## Native workspace swipes

In **Umbriel → Touchpad**, set both three-finger directions along the display’s workspace axis to **Workspaces**. Use up and down for vertical workspaces or left and right for horizontal ones. Umbriel handles the gesture directly. The other directions and four-finger bindings stay unchanged.

## Blur behind Kanade

Choose [Glass or the Blur finish](Appearance.md) and enable blur in Umbriel. In `kanade settings open umbriel`, switch blur separately for the Island, Dock, Dock menu, notification banners and Launcher. Recommended rule switches write immediately.

Turning one off splits a combined Kanade rule so the other surfaces keep their blur. A **Custom rule** disables its switch. Edit that rule in Umbriel’s `config.toml`. The `blur-kanade` preset covers all five surfaces and preserves custom rules.

`kanade umbriel-config rules` and `kanade doctor` show which surfaces have managed or custom blur rules. `partial 3/5` means three surfaces have blur enabled. `kanade umbriel-config rules remove blur-kanade` removes only managed rules.

## Capture and windows

Install `grim` for screenshots and `slurp` for fallback area selection. `kanade capture color` uses both to pick a pixel and `wl-copy` to copy its hex value. Keep the `umbriel` executable on `PATH` for focused window screenshots and recordings. Run `kanade capture screenshot area`, `window` or `output` and keep the printed path if copying fails.

Run `kanade api v1 capabilities` and check `result.compositor.name` for `umbriel`. The [capabilities reply](Compatibility.md) reports `capture.window` as `fixed_region`.

**Check what covers your window.** On Umbriel a window screenshot captures its visible rectangle. A window recording with `wf-recorder` keeps that rectangle even if you move the window. Anything underneath can appear in the video. Focus the window before starting.

Kanade runs `wf-recorder --no-damage` on Umbriel to keep capturing frames when the screen is still. This can increase CPU and power use on an idle desktop. If you see **First frame pending**, [check recording status](Capture.md#record-the-screen) before starting another recording.

See [recording dependencies](Capture.md#record-the-screen). For window IDs, dynamic cast targets or Stop sharing, see [niri](Niri.md#capture-and-windows). The Dock can list and focus Umbriel windows. Use Umbriel’s close shortcut to close one.

## Recovery

Under Umbriel, `kanade` starts `kanade-recover`. This parent process restarts the shell when it exits. Run `kanade status` for the parent PID and `kanade doctor` to check ownership. To stop Kanade while unlocked, send SIGTERM to the parent. Stopping only the child triggers a restart.

The parent remembers pending and confirmed locks in memory. A replacement shell relocks after a crash, even if the previous shell unlocked just before it crashed and never confirmed the unlock. The parent cannot detect a hung child.

**Keep the parent running while locked.** If it dies abruptly, the child exits and the parent loses the lock state. The session can stay blank. Use another TTY to start a compatible replacement locker. Ending the session risks losing unsaved work.
