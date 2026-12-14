# Appearance presets

Save the global appearance from your configuration and Settings, review a shared file, then apply it.

```sh
kanade preset export "My desktop" desktop.toml
kanade preset inspect morning.toml
kanade preset import morning.toml
```

Export creates a new file and refuses to overwrite an existing one. Omit the filename to print TOML. Keep presets outside the Kanade config directory so the shell won't read them as configuration layers.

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

Use a name of 1–80 characters on one line and a local UTF-8 TOML file up to 16 KiB. `inspect` checks it without writing. An unknown key, unsupported version or invalid value rejects the whole preset. Import writes all changes together to the Settings file. The running shell watches that file and reloads it. Restart Kanade for font changes and reopen existing windows for scale changes.
