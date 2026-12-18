# CLI

Run `kanade` without arguments to start the shell. If it already starts at login, open a terminal in that session and use `kanade status` to check it. Most commands need a running shell. `kanade help` lists commands and `kanade help <command>` shows the arguments.

```sh
kanade status
kanade launcher toggle
kanade timer start 25m
kanade notifications dnd on until 17:30
```

## Exit status and output

| Code | Meaning |
|---|---|
| 0 | Kanade accepted the request. Some actions finish later. |
| 1 | A refusal, missing shell, cancellation or output error. |
| 2 | Unknown command or invalid arguments. |
| 3 | No confirmation. The action may still happen. Check its status before retrying. |

`kanade activity run` returns the child process's exit code. For lock confirmation, see [Session and power](#session-and-power). While locked, the shell accepts status checks for the shell, lock, idle and Modules, and another lock request. It blocks UI actions.

## JSON API v1

Pass ordinary command arguments after `call`. Each request prints one JSON object on stdout.

~~~sh
kanade api v1 commands
kanade api v1 capabilities
kanade api v1 call volume status
~~~

- `commands` works offline. Each entry in `result.commands` has `name`, `about`, `usage` and the owning `modules`. The list includes local commands.
- `capabilities` needs an unlocked running shell. Read `result.shell_version`, the internal socket `protocol`, `modules` (each with `name` and `enabled`) and [compositor features](Compatibility.md). The public JSON version is independent of the socket protocol.
- `call` runs a shell command with its usual side effects. On success, read the original reply string in `result.text`. Even a JSON reply from `ui describe` needs a second parse. Keep arguments, replies and errors out of public logs. They can contain private text.

Use the regular CLI for local commands, `dmenu`, `activity run`, Activity waits, `ui wait` and local dictation setup. You cannot nest `api` inside `call`.

On success the command exits 0, `version` is `1`, `ok` is `true` and `result` contains the fields described above. For example, `kanade api v2 commands` exits 2 and returns this error.

~~~json
{"version":1,"ok":false,"error":{"code":"unsupported_version","message":"expected v1"}}
~~~

Branch on `error.code` and use `error.message` for diagnostics. Exit 1 covers `locked`, `refused`, `no_shell`, `ipc_error` and `invalid_reply`. Exit 2 covers `unsupported_version`, `invalid_request`, `invalid_command`, `invalid_argument` and `local_only`. On exit 3 (`unknown_outcome`), check the current state before repeating an action.

## Surfaces

Use `kanade <name> open`, `close` or `toggle` on the focused monitor. For example, `kanade controls open` opens [Quick Settings](Quick-Settings.md) and `kanade island collapse` closes the open Island. See [Keyboard](Keyboard.md) for shortcuts.

| Task | Names |
|---|---|
| Find and switch | `launcher`, `files`, `keys`, `window`, `strip` (also `minimap`) |
| Manage the desktop | `controls`, `notifications`, `tray`, `media`, `wallpaper` |
| Copy and capture | `clipboard`, `emoji`, `capture` |
| Check your day | `calendar`, `weather`, `timer`, `screen-time` (off by default) |

- `launcher open` and a toggle that opens the Launcher wait for keyboard focus before returning success. You can then type immediately. An unconfirmed opening times out after five seconds.
- `files open` opens the [Files shelf](Files.md) for staging local files and browsing recents.
- In the [Launcher](Launcher.md), type `files:` for recent files or `clip:invoice` to search clipboard history. Enter restores a clipboard match. Paste it in the destination app.
- When you open an HTTP or HTTPS link, the Launcher calls `xdg-open` and tries to bring the default browser window forward. If Kanade cannot identify the browser or tell which window received the link, it leaves focus to the desktop.
- Pair `peek down` with `peek up` on key press and release. This leaves an open Surface alone.
- `settings open [<page>]` opens [Settings](Settings.md). Omit the page to return to the last one. Use `settings close` to close it.
- `gesture record <name>` records a stroke three times. `gesture list` shows mappings, `gesture` starts recognition and `gesture forget <name>` removes a recording. See [Gestures](Gestures.md).

### Switch windows by workspace

Run `kanade strip open` or `kanade minimap open` on niri, Umbriel, [Sway or Hyprland](Compatibility.md#sway-and-hyprland-workspaces). Click a window or use the arrows and Enter to focus it. Drag a window to another workspace to move it. On niri and Umbriel, use **Up** or **Down** in a workspace header to reorder workspaces. On Umbriel, you can move only the focused window or workspace. See [Workspace overview](Overview.md).

On niri and Umbriel, use `kanade scene save work`, `kanade scene preview work` and `kanade scene restore work` to [save and restore window placements](Presets.md#local-workspace-scenes) in the same session.

To reuse placements after signing in again, open one window per app and save a [workspace template](Presets.md#reusable-workspace-templates) with `kanade scene template-save work foot.desktop org.gnome.Calculator.desktop`. Run `kanade scene template work` to preview. Add `--apply` to launch missing apps and move windows to existing workspaces.

### Choose a line from stdin

```sh
printf '%s\n' Work Personal Archive | kanade dmenu --prompt 'Folder'
```

`dmenu` searches up to 5,000 nonempty lines of at most 1,000 characters each. It holds focus until you choose or cancel. It prints the original line on success. Escape, closing the Launcher or a replacement request exits 1 without output. A Launcher already in use for normal search refuses the request.

## Notifications and clipboard

`kanade notifications clear` dismisses all notifications, including those hidden by [search filters](Notifications.md). To silence interruptions for a meeting, pick a duration or a local end time.

```sh
kanade notifications dnd on 1h30m
kanade notifications dnd status
kanade notifications dnd off
```

`on` accepts up to 24 hours. `on until 17:30` uses the next occurrence of 17:30, which might be tomorrow. Use `toggle` to switch states. Changing the setting or restarting Kanade clears the deadline. Critical notifications and [rules](Configuration.md#notification-rules) can still show banners. All notification sounds stay muted.

`kanade clipboard clear` clears unpinned history and leaves the current clipboard alone. **Pins survive clearing and restarts.** Kanade saves them unencrypted in `$XDG_STATE_HOME/kanade/clipboard-pins`. Unpin or remove sensitive entries. A damaged file can leave a plaintext `clipboard-pins.bak` behind. Kanade skips copies marked sensitive by the sender and text matching [clipboard exclusions](Clipboard.md#exclude-sensitive-text).

## Capture

```sh
kanade capture screenshot area
kanade capture record start screen system
kanade capture record stop
```

`capture screenshot area|window|output` saves a PNG under `~/Pictures/Screenshots` and prints the path. For an area, drag over the frozen screen. If Kanade cannot freeze it, the compositor's picker or Umbriel's `slurp` and `grim` take over. See [Umbriel](Umbriel.md#capture-and-windows) for supported targets.

`capture record start` defaults to the focused screen without audio. Choose a target, then add `none`, `system`, `mic` or `mix` (`both` also mixes the microphone and system audio).

- `screen` records the focused monitor.
- `area` lets you draw a rectangle. To reuse a region, supply coordinates such as `area '0,0 1280x720'`.
- `window` uses the focused window. On [niri](Niri.md#capture-and-windows), append a window ID to choose another one. [Umbriel](Umbriel.md#capture-and-windows) captures a fixed rectangle.

`capture record status` reports progress. `pause` and `resume` need `ffmpeg`. After resuming, wait for `stop` to finish joining the segments before using the file in `~/Videos/Screencasts`. Locking stops and saves the recording. See [Capture](Capture.md) for dependencies and audio sync.

`capture color` copies and prints a hex color with `wl-copy`. Umbriel also needs `slurp` and `grim`.

On niri, `capture cast window [<id>]` or `capture cast monitor [<output>]` switches an existing dynamic share to the selected target. Omit the argument to use the focused one. `capture cast clear` clears the target.

## Dictation

Follow [Dictation](Dictation.md) to set up `dictate key` and `dictate consent` locally and enable the `dictation` Module. `dictate forget` removes the key and consent.

`dictate toggle` starts recording. Toggle again to send audio to Google's Gemini API for transcription. For push-to-talk pair `dictate down` and `dictate up`. Recording stops after 120 seconds. **Cancel before stopping** with `dictate cancel` to discard audio locally. Once upload begins, cancel only discards the result. `dictate status` reports readiness and progress.

## Session and power

| Command after `kanade` | Effect |
|---|---|
| `lock` | Wait for lock confirmation. Exit 1 on refusal, 3 on a timeout or a concurrent unlock. |
| `lock status` | Check the latest lock request and confirmation. |
| `idle status` | Show idle stages and inhibitors. |
| `caffeine on\|off\|toggle\|status` | Hold idle actions. Use `caffeine on 1h30m` for a time limit. Suspended time does not count. |
| `focus on\|off\|toggle\|status` | Control the configured combination of Do Not Disturb, caffeine and night light. Turning Focus off preserves manual changes. |
| `focus start 45m`, `focus pomodoro`, `focus cancel` | Start a [Focus session](Focus.md) or a Pomodoro cycle, or cancel the current session. |
| `night-light on\|off\|toggle\|status` | Start or stop `wlsunset`. This choice persists across restarts. |
| `session menu` | Open the [power menu](Power.md). Closing it leaves a countdown running. |
| `session suspend` | Request sleep immediately. Caffeine does not block it. |
| `session reboot\|poweroff\|logout` | Start a 60-second countdown. Adding `--now` skips it. |
| `session cancel` | Cancel the current countdown. |

Check [PAM and idle locking](Keyboard.md#idle-and-locking) before relying on a suspend shortcut. A new countdown replaces the previous one. **Save your work first.** The countdown can warn you about unsaved work but can’t prevent data loss.

Success means Kanade accepted the request. Check the Island for authentication prompts and refusals from logind. If logind never answers, the action may still happen. Kanade blocks further power requests until restart.

## Hardware and media

| Command after `kanade` | Effect |
|---|---|
| `wifi on\|off\|toggle\|status` | Control the NetworkManager radio. Turning it off disconnects Wi-Fi. |
| `bluetooth on\|off\|toggle\|status` | Control the BlueZ adapter. |
| `power-profile set <profile>` | Choose an available profile. Use `power-profile status` to list them or `power-profile cycle` to advance. |
| `battery limit on\|off\|status` | Check or toggle the [charge limit](#charge-limit). |
| `brightness set <percent>` | Set 1 to 100. `brightness up` and `down` step by five. `brightness status` shows the level. |
| `volume set <percent>` | Set 0 to 100. `volume up [<step>]` and `down [<step>]` default to five points. |
| `volume mute` or `volume mic-mute` | Toggle speaker or microphone mute. Append `on` or `off` for a specific state. `volume status` shows both. |
| `osd volume\|brightness` | Show the current level on the [on-screen display](OSD.md) after an external shortcut changes it. |
| `media play-pause\|next\|previous` | Control the playing or last selected player. Open [Media](Media.md) for seeking and lyrics. |

`wallpaper set <path>` sets all monitors by default. `wallpaper shuffle` normally changes the focused monitor. Append `--output eDP-1` or `--output all` to select a target. `wallpaper status` shows current images and the palette source. See [Wallpapers](Wallpapers.md).

### Charge limit

Run `kanade battery limit status` before switching the limit `on` or `off`. UPower uses the device’s threshold. If UPower is unavailable or lacks a supported battery, Kanade tries IdeaPad conservation mode, then the kernel’s `charge_control_end_threshold`.

The numeric fallback writes **80% on and 100% off**, replacing any previous limit. IdeaPad mode uses a hardware switch. A protected write may prompt through `pkexec`. The command accepts no percentage.

## Calendar, weather and timer

- `google-calendar sign-in <client.json>` starts [Google Calendar](Google-Calendar.md) authorization. Use `sync` or `status` to check it. `sign-out` revokes access and deletes local credentials and synced events.
- `calendar-subscriptions sync|status` refreshes or checks [public feeds](Configuration.md#data-and-privacy). `reminders status` lists reminder counts and the next due time. `reminders dismiss` clears visible reminders.
- `weather refresh` fetches a forecast for the configured location. `weather status` shows when it last updated.
- `timer start 25m` starts a countdown. Control it with `timer pause`, `timer resume` or `timer cancel`.

For a 25-minute work period and five-minute breaks, run `kanade timer pomodoro 25m 5m 15m 4`. After every fourth work period, the break lasts 15 minutes. Omit the arguments to use `timer.pomodoro` settings. `kanade timer skip` advances to the next phase.

## Activities

```sh
kanade activity run build 'Build project' -- cargo build
```

The child still runs if the shell is absent or the `live` Module is off. `run` exits 127 if it cannot start the command or 128 plus the signal number if a signal ends it. A cancel action sends SIGTERM only to the direct child. A wrapper's children can survive.

For progress and buttons, see [Live Activities](Live-Activities.md). Use `activity start`, `progress`, `detail` and `touch` to update a job. `activity list` shows live IDs. `activity actions` sets buttons, `pressed` reads a queued press and `wait` waits for one. Finish with `activity end` or `activity fail`.

Use `kanade activity plugin v1 widget` for temporary Desk widgets or `kanade activity plugin v1 island` for Live Activities. See [Plugins](Plugins.md) for a working countdown.

## Configuration

```sh
kanade config get timings.hover
kanade config set timings.hover 200
kanade config reset timings.hover
```

`get` reports the effective value and source. `set` writes an override to `settings.toml`. Pass text directly and other values as TOML. `reset` removes the override. These commands, `config defaults`, `config schema` and `config validate <file>` work offline. A running shell handles `config validate` for all layers and `config reload` to apply them. See [Configuration](Configuration.md).

Move [portable settings](Configuration.md#moving-settings) between machines offline. Keep the files outside the config directory. Both export and migration print TOML if you omit the destination.

```sh
kanade config export desktop.toml
kanade config inspect desktop.toml
kanade config migrate desktop.toml current.toml
kanade config preview current.toml
```

`inspect` lists keys, which can include app IDs and output names. A successful `preview` reports schema versions and counts only. Run `kanade config import current.toml` to merge the file into Settings. It skips assignments defined in your user config files and preserves unrelated overrides.

### Restore Settings

When import or restore replaces an existing `settings.toml`, it saves the previous bytes beside it in `$XDG_STATE_HOME/kanade/` (normally `~/.local/state/kanade/`). Creating a file or leaving it unchanged produces no backup. Check the printed backup path. **`0` is the first actual backup**, `settings.toml.bak.0`. Kanade uses the first free number from 0 through 999, so a number identifies a file regardless of its age.

If you have `settings.toml.bak.0`, preview it offline with `kanade config restore 0 --dry-run`. The comparison shows counts without keys or values. If current settings cannot be parsed, the preview warns that it cannot compare them.

Run `kanade config restore 0` only if you trust that snapshot. It replaces the **entire Settings file**, removing newer overrides absent from the backup and potentially restoring local hooks. Your config directory stays untouched. The backup must be a private regular file you own, with no group or other permissions. Symlinks are refused. Keep backups private and restart Kanade for changes that require it.

### Desktop snapshots

To [transfer a saved snapshot](Snapshots.md#move-a-profile-to-another-machine), run `kanade snapshot export work "$HOME/work.json"`. Copy the file privately to the other machine and keep its permissions at `0600`.

Run `kanade snapshot import "$HOME/work.json" travel` to save it under a new name. Check `kanade snapshot preview travel` for changes and removals before applying it with `kanade snapshot restore travel`. Restart Kanade after restoring.

### Presets and modules

Export global [appearance presets](Presets.md) with `kanade preset export "My desktop" colors.toml`. Check a file with `kanade preset inspect colors.toml` before applying it with `kanade preset import colors.toml`. Store presets outside the config directory.

`module list` shows dependencies and pending changes. `module enable <name>` and `module disable <name>` take effect after restart.

## Plugins

Use `kanade plugin inspect <script>` before `kanade plugin run <script>`. For a [named plugin](Plugins.md#named-plugins), start with `kanade plugin inspect-manifest <file>`. Enabling saves a copy. Only an explicit run starts the producer.

## Community themes and widgets

Browse bundled entries offline with `kanade community catalog`. Use `kanade community catalog inspect study` to check a [widget pack](Widget-Packs.md).

Use `kanade community inspect shared.toml` to check a local file before running `kanade community import shared.toml`. A theme writes Settings overrides. A widget appears temporarily on the Desk and needs a running shell with `live` and `desk` enabled.

See [Community](Community.md) for `community download`, `community export theme` and `community export widget`. Keep downloads outside the config directory.

## Compositor config

`niri-config` and `umbriel-config` edit the compositor files directly without a running shell. To work on a copy, put `--config <file>` immediately after the command name. Unlike display trials in [Settings](Settings.md#displays), CLI changes write immediately.

```sh
kanade niri-config validate
kanade niri-config get layout.gaps
kanade niri-config get 'output["eDP-1"].scale'
kanade umbriel-config get layout.gap
```

Both editors accept `get <path>`, `set <path> <value>`, `remove <path>`, `validate` and `rules`. Check `rules` before using `rules apply <id>` or `rules remove <id>`.

To undo an edit, run `kanade niri-config undo` or `kanade umbriel-config undo` while the file still matches the last write. Run `kanade niri-config backups` or `kanade umbriel-config backups` before choosing `restore <n>`. Both compositor editors number the newest backup `1`. `restore orig` restores the original backup.

- `niri-config bindings` lists editable chords and actions. `niri-config rebind 'Mod+Return' 'Mod+B'` changes just the chord. See [niri file restrictions](Settings.md#niri).
- For niri outputs, quote the name exactly as in the file. A connector and a make/model/serial string can refer to the same display. The CLI cannot resolve that alias. Prefer Displays if unsure. `remove 'output["eDP-1"]'` removes all managed keys in that block.
- See [Umbriel](Umbriel.md#editing-the-config) for TOML validation, symlinks and reloads.

## Shell and login screen

- `status` reports the last configuration load, errors and pending restarts. `doctor` runs read-only diagnostics and exits 1 on failure.
- `completions bash|fish|zsh` prints a completion script. See [Installation](Installation.md).
- `update` builds GitHub's `main` with Cargo, replaces `~/.local/bin/kanade`, refreshes the user unit and restarts it if active. A failed build leaves the installed binary intact.
- `sddm status` prints [repair steps](SDDM.md#repair-before-logging-out) for root and the desktop user. Check the report even on exit 0. `sddm setup` requires root. `sync` updates backdrop data. See [SDDM](SDDM.md) before using `sddm enable`, `disable` or `theme list|info|use`.

## Inspection

Run `kanade ui describe` to get a JSON tree from the last frame. Pass `--window dock` or another window name to any `ui` command to narrow the search. Use a node ID or unique suffix. Numbered rows can change after a list update.

| Command after `kanade ui` | Action |
|---|---|
| `press <name>` | Tap a control. A tap cannot activate a hold action. Sliders receive a press at the midpoint. |
| `focus <name>` | Focus a text field. |
| `type <name> <text>` | Focus the field and send text. |
| `key <name> <key>` | Send a key such as `enter` or `ctrl+k` to the window. |
| `scroll <name> <lines>` | Scroll down for positive values and up for negative values. |
| `wait <name> [--timeout <seconds>]` | Wait for a node to appear. The default is five seconds. |

Actions operate real controls. Ambiguous, disabled or covered targets can fail. The default `ui.describe = "structure"` redacts user content. `"content"` can reveal clipboard entries, notifications and other private text. Passwords stay hidden. The lock screen and gesture overlay have no tree.

## Motion inspection

```sh
kanade motion inspect interruptions --at 75 > motion.json
kanade motion inspect satellites --fps 144 --format html > motion.html
```

These commands replay synthetic Activities offline. Open the HTML to step through samples, or inspect the JSON for geometry, velocity and opacity. Repeat `--at` for exact millisecond samples. `kanade help motion` lists timing, edge and reduced-motion options.

Pass `--script <file>` to replay up to 256 events in 64 KiB. Start each line with milliseconds in ascending order. Equal times keep file order. Use `#` for comments. The maximum duration is 60,000 ms. Events beyond the recording duration are omitted.

```text
0 debug post timer primary ongoing persistent global none
500 peek down
650 peek up
800 controls open
835 island collapse
```

See `kanade help debug` for `post` and `withdraw`. Outside a replay these commands change the running Island.
