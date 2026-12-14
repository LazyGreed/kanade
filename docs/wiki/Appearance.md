# Appearance

In [Settings](Settings.md), search for **Profile**. Switch back to **Custom** to use your saved finish, shape and accent.

| Profile | Finish | Corners | Accent |
| --- | --- | --- | --- |
| `studio` | Mono | Balanced | From finish |
| `notebook` | Paper | Square | From finish |
| `glass` | Blur | Rounded | From wallpaper |

Blur needs niri’s background effect protocol or [Umbriel layer rules](Umbriel.md#blur-behind-kanade). Without blur support the tint stays opaque. [High contrast](Accessibility.md#reduce-motion-and-increase-contrast) takes precedence.

## Automatic tone

Use `manual` to keep the configured `tone`. For local switch times choose `schedule`. This example uses the default times.

```toml
[appearance]
profile = "notebook"
tone = "dark"
tone_mode = "schedule"
light_at = "07:00"
dark_at = "19:00"
```

For sunrise and sunset, change `tone_mode` to `"sun"` and set `weather.location` to your latitude and longitude. Kanade falls back to the schedule if the location is missing or the day lacks a sunrise or sunset. Equal switch times or unavailable local time leave the manual tone in effect.

## Override one monitor

Use connector names from [Displays](Settings.md#displays) in your [Kanade configuration](Configuration.md#per-output-keys). This keeps the laptop panel light and gives the external display a custom accent.

```toml
[output."eDP-1".appearance]
tone = "light"
finish = "paper"
scale = 125

[output."DP-1".appearance]
shape = "square"
accent = "custom"
custom_accent = "#3264B2"
```

Overrides take priority over the global profile and automatic tone. Omit a key to follow the global choice. Keep `profile`, `tone_mode` and the switch times under `[appearance]`.

## App sync

Enable `appearance.sync` to share the global finish, tone, accent and supported corner shapes after profile, schedule and contrast settings take effect. Monitor overrides only affect Kanade on that output. Blur exports opaque colors and never forces blur across apps.

Paths below are relative to `$XDG_CONFIG_HOME` (normally `~/.config`).

- GTK 3 and 4 get CSS colors and selected corner rules. Themes and apps can override them. Qt uses palettes through `QT_QPA_PLATFORMTHEME=qt6ct` or `qt5ct`. The Qt style controls widget shapes. Restart GTK and Qt apps after changes.
- Kitty needs an existing `kitty/kitty.conf`. Kanade appends `include kanade.conf` and signals running instances to reload when colors change.
- For Foot 1.28, add `include=~/.config/foot/colors.ini` under `[main]` in `foot/foot.ini`. With a custom `$XDG_CONFIG_HOME`, use the literal absolute path to `foot/colors.ini`. Sync writes both palettes and selects the global tone for new terminals.
- Luciole needs an existing `luciole/` directory. Use `color_scheme = "auto"` to follow the selected palette in `colors.toml`. Kanade seeds a missing `config.toml` with the corner scale. An existing user config or any edit to that seed leaves you in control of the scale.

### LibreWolf and Firefox

Sync generates `$XDG_CONFIG_HOME/kanade/browser.css` for browser controls. In `about:support` open the profile directory. From that directory run these commands to create a relative link.

```sh
mkdir -p chrome
ln -sr "${XDG_CONFIG_HOME:-$HOME/.config}/kanade/browser.css" chrome/kanade.css
```

Put `@import url("kanade.css");` at the top of `chrome/userChrome.css`. Add your overrides below the import. In `about:config` set `toolkit.legacyUserProfileCustomizations.stylesheets` to `true`. Restart the browser after setup and each time you want to refresh colors. [Pywalfox](https://addons.mozilla.org/firefox/addon/pywalfox/) is optional. If using it, press **Fetch Pywal colors** once.

To undo browser styling, remove the import and symlink, then restart. Disable sync to restore managed settings and remove generated exports. Remove the Foot include you added. Kanade leaves your Luciole config edits in place.
