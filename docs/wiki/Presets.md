# Appearance presets

Save the global appearance from your configuration and Settings, review a shared file, then apply it.

```sh
kanade preset export "My desktop" desktop.toml
kanade preset inspect morning.toml
kanade preset preview morning.toml
kanade preset import morning.toml
```

Export creates a new file and refuses to overwrite an existing one. `inspect`, `preview`, and `import` also accept zero-code JSON look packs (`look.json`) and the tri-state `appearance.glass_tint` (`"clear"`, `"default"`, `"tinted"`) setting for `finish = "blur"`. Omit the filename to print TOML. Keep presets outside the Kanade config directory so the shell won't read them as configuration layers.

## Example `morning.toml`

```toml
version = 1
name = "Morning"

[appearance]
profile = "custom"
tone = "light"
finish = "mono"
shape = "rounded"
accent = "custom"
custom_accent = "#396387"
scale = 100
opacity = 95
spacing = 100
radius = 16
blur_enabled = true
```

Version 1 also accepts `font`, `icon_theme` and `cursor_theme`. Use installed names with letters, digits, spaces or `._+-()`. For custom colors use `surface`, `foreground` and `gradient_end` as `#RRGGBB`. Set `gradient_angle` to 0–359 degrees and `noise` and `ambient` to 0–100. `app_overrides` takes a comma-separated string such as `"kitty=dark,foot=light"`. Review application names before sharing. Import replaces the whole list when present.

The `preset` commands work offline. See [Community](Community.md) to download a shared preset or publish a Desk widget. Unset optional preferences are omitted on export. Import leaves omitted keys, per-output overrides, accessibility preferences and automatic tone schedules alone. Those local choices can affect the result.

Use a name of 1–80 characters on one line and a local UTF-8 TOML file up to 16 KiB. `inspect` prints the validated TOML. `preview` compares each incoming setting with your current configuration and prints `set` or `keep`. Both leave Settings untouched. An unknown key, unsupported version or invalid value rejects the whole preset. Import writes all changes together to the Settings file. The running shell watches that file and reloads it. Restart Kanade for font changes and reopen existing windows for scale changes.

## Local workspace scenes

Save the monitor and workspace of each open window with an app ID and a workspace. Move a window, then preview and restore the arrangement in the same Umbriel or niri session.

```sh
kanade scene save work
kanade scene preview work
kanade scene restore work
```

Preview labels each saved window `keep` or `move` and shows its destination without moving it. Restore checks the entire scene against the current compositor session, window IDs, exact app IDs, workspace IDs and outputs. A closed window, a missing workspace or a changed monitor can invalidate the scene. Save again to replace it. Extra windows stay put. Restore never launches apps or recreates workspaces.

Niri moves by ID even if workspace numbers change. Umbriel uses the saved output and workspace index and focuses each window before moving it. Avoid switching focus during restore. Kanade checks focus immediately before the move, but the compositor handles those requests separately. If a check or move fails, restore stops and earlier moves remain in place. Preview again before retrying.

Use 1–64 ASCII letters, digits, underscores or hyphens for the name. Save replaces the private file at `$XDG_STATE_HOME/kanade/scenes/<name>.json` (normally under `~/.local/state`). The file is limited to 256 KiB. Scenes omit window titles and stay separate from shared appearance presets.

### Organize additional windows

Open more windows after saving a scene. Preview the arrangement, then apply it explicitly.

```sh
kanade scene organize work
kanade scene organize work --apply
```

Organize restores saved windows and includes additional windows whose exact app ID has one destination in the scene. If you saved terminals on two workspaces, extra terminals stay put. Each invocation checks the scene again and uses the windows open at that moment. Nothing launches or runs in the background.

### Reusable workspace templates

Open one window of each app and arrange them on the workspaces you want. List only the apps Kanade may launch. For example, if the compositor reports `foot` and `org.gnome.Calculator`, use their installed desktop IDs.

```sh
kanade scene template-save work foot.desktop org.gnome.Calculator.desktop
kanade scene template work
kanade scene template work --apply
```

`template-save` replaces `$XDG_STATE_HOME/kanade/scenes/work.template.json` and leaves the ordinary `work` scene alone. The template stores desktop IDs, output names and workspace numbers. You can reuse it after signing in again. Each destination must already exist on the same output. Preview shows `launch`, `move` or `keep` with the current workspace ID.

Only `--apply` starts missing apps and moves windows. Kanade checks installed, visible launcher entries and matches each window's exact, case-sensitive app ID to the desktop ID without `.desktop`. Paths and commands are rejected. Multiple matching windows stop the operation. Other apps stay put.

Kanade waits up to ten seconds after requesting launches for matching windows to appear. A failure leaves apps open and earlier moves in place. Preview again before retrying.

## Temporary profiles

Create `$XDG_CONFIG_HOME/kanade/automation/contexts.toml` (normally `~/.config/kanade/automation/contexts.toml`). Include only the sections you want. Replace the example app IDs with the exact, case-sensitive IDs your compositor reports.

```toml
[presentation]
profile = "studio"
fullscreen_apps = ["libreoffice-impress"]

[gaming]
profile = "glass"
apps = ["steam_app_12345"]

[work]
profile = "notebook"
apps = ["dev.zed.Zed", "foot"]

[[workspace]]
name = "Code"
profile = "notebook"

[battery]
profile = "studio"
at_or_below = 30

[[time]]
start = "22:45"
end = "06:15"
profile = "glass"
```

The first match in this priority order wins, using file order to break ties within each list.

1. **Presentation** applies while the privacy module reports an open screen cast, including paused casts and recordings. Optionally list presentation apps that also trigger it when focused and fullscreen.
2. **Gaming** requires a listed app in focus and fullscreen on the focused output.
3. **Work** requires a listed app in focus, including windowed apps.
4. **Workspace** matches the focused workspace. Give each `[[workspace]]` either an exact, case-sensitive `name` or a positive `index` such as `index = 2`.
5. **Battery** requires the battery module to report a percentage and no charger. Omit `at_or_below` to match any percentage, or set it to 0–100 inclusive.
6. **Time** uses local 24-hour time. Each `[[time]]` includes `start` and excludes `end`. The example crosses midnight. The two times must differ.

Each section needs a `profile` of `studio`, `notebook`, `glass` or `custom`. The last uses your configured finish, corners and accent. Tone schedules and high contrast still apply. When a match ends, Kanade uses the next match or restores your current manual or scheduled profile. These changes affect the shell only and leave Settings and desktop appearance sync alone.

Kanade watches this UTF-8 file (up to 16 KiB). Run `kanade config validate` without a filename to check all files in the running shell. Invalid values, unknown fields and commands reject the file at startup or keep the previous configuration on reload. Delete the file to disable automation.
