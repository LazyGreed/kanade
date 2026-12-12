# Umbriel

Umbriel is the compositor Kanade supports in place of niri. Kanade picks a reachable Umbriel IPC socket (`$UMBRIEL_SOCKET`, else `$XDG_RUNTIME_DIR/umbriel-$WAYLAND_DISPLAY.sock`) before niri, then follows only that compositor's events. Install Umbriel separately; `scripts/install` does not install its package. [Installation](Installation.md) covers the desktop setup, [Settings](Settings.md) the window, and [Limitations](Limitations.md) what remains niri-only.

## Config and startup

Kanade reads and edits `$UMBRIEL_CONFIG`, else `$XDG_CONFIG_HOME/umbriel/config.toml` (default `~/.config/umbriel/config.toml`). Kanade never writes `/etc/umbriel/config.toml`; the Keys Surface falls back to reading it when your own config is missing.

The installer copies `dist/umbriel/config.toml` there when the file is missing, and keeps an existing one. It starts `kanade` through `[general] autostart`, includes the `blur-kanade` layer rule, and includes `kanade.toml` optionally, which `appearance.sync` writes. Keep Umbriel as the startup owner and `~/.cargo/bin` on its PATH. Edit the colors in `appearance`, not in `config.toml`: they belong to `kanade.toml`.

## Settings

`kanade settings open umbriel` opens the Umbriel page, also under Compositor while Umbriel runs. Its sections are General & Session, Effects, Layout & Scrolling, Tabs, Appearance & Blur, Title Bar, Colors, Animations, Overview & Hot Corners, Input & Focus, Keyboard, Touchpad, Mouse & Cursor, and Recommended rules.

- Changes are staged until **Save**; **Discard** drops them, and closing the window discards unsaved edits.
- Save validates the original and the result with `umbriel config validate -c <file>` (TOML syntax only when the `umbriel` binary is missing), replaces the file atomically, then requests `umbriel msg config-reload`.
- A failed reload is reported separately: the file was written and **Undo** stays available, but the running compositor may still use its old config.
- Backups live under `$XDG_STATE_HOME/kanade/umbriel-config/`. Undo takes back the last change while the file still matches it.
- A symlink is edited through to its target when both belong to you and neither is under `/etc`; the symlink is preserved. Hard-linked files and files changed elsewhere are refused.
- A missing config can be created from Kanade's supplied default on request.
- Recommended rules: `blur-kanade` (blur behind the Island, Dock, menus, Banners and Launcher) and `overview-wallpaper` (keep the wallpaper in the overview). Applying or removing one writes at once instead of waiting for Save.

### Outputs

The page shares the Outputs canvas and monitor cards of the niri page. Monitor snapshots come from Umbriel, and trials use `output-set` and change only compositor memory.

**Keep** writes the connector's `[output."<connector>"]` properties (`enabled`, `mode`, `position`, `scale`, `transform`, `vrr`) through the editor and requests a reload. **Revert** restores the pre-trial snapshot without writing the config. The last enabled monitor cannot be disabled. An Umbriel without `output-set` can show monitors but refuses trials. Recovery uses `$XDG_STATE_HOME/kanade/umbriel-outputs-pending.json`, separate from niri's record.

## Keybinds

Umbriel's binds are the `[keybinds]` table of its `config.toml`, e.g. `"Mod+Return" = "spawn kitty"` or `"Mod+Q" = { action = "window-close", repeat = false }`. `Mod` is always Super. Included files are read too.

- The Keys Surface lists them, and niri's binds alongside when no chord collides.
- The Settings page lists the table and stages chord renames. Save writes the renames together with the staged option changes, preserving each bind's action and options. A chord already in the table is refused.
- Only the main file's `[keybinds]` table is renamed; a bind from an include is not edited.

`kanade umbriel-config` changes single keys without a running shell: `validate`, `get <path>`, `set <path> <value>`, `remove <path>`, `undo`, `backups`, `restore <n>|orig`, and `rules [apply|remove <id>]`. Put `--config <file>` right after the verb to edit another file. See [CLI](CLI.md).

## Recovery

Under Umbriel, bare `kanade` starts a non-rendering parent named `kanade-recover` (an owner lock in `$XDG_RUNTIME_DIR/kanade-recovery.owner`), which runs one rendering shell and restarts it after any child exit.

- Restart delay starts at 250 ms and doubles to at most 8 s; a shell that ran 30 s resets it.
- The parent keeps acknowledged lock intent in memory, so a replacement restores a pending or held lock even though Umbriel supplies no logind `LockedHint`. A crash after an unlock but before its confirmation can cause a conservative relock.
- Duplicate starts are refused, including while an older direct shell runs. `kanade status` names the parent's PID and `kanade doctor` checks that it owns the running shell; `pgrep -x kanade` names only the rendering child.
- To stop recovery, send SIGTERM to the parent PID from `kanade status`. Stopping only the child restarts it. Compositor exit stops both, and `scripts/dev` controls the parent too.
- No passwords or lock-state markers are written to disk.
- Recovery requires the parent to survive. Abrupt parent death kills the child and loses lock intent; the parent is not restarted, and a hung shell is not detected. Do not stop it while locked expecting a fresh start to restore the lock screen. If it dies while locked, use another TTY with a compatible replacement locker; ending the session is the last resort.
- The systemd unit stays under `niri.service`; Umbriel needs no separate unit.

See [ADR 0147](../adr/0147-umbriel-compositor-support-and-config-editor.md) and [ADR 0149](../adr/0149-umbriel-starts-a-shell-recovery-parent.md).
