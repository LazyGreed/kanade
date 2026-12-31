# Per-app appearance overrides

To keep Kitty dark, start Foot in light mode, disable the Luciole export and have the browser follow the global tone, set these keys in the existing `[appearance]` section of your Kanade config.

```toml
sync = true
app_overrides = "kitty=dark,foot=light,luciole=off,browser=inherit"
```

Enabling [appearance sync](Appearance.md) also updates desktop settings. Finish any screen share first because portal restarts can interrupt it. With `sync = false`, Kanade restores managed settings and ignores every override.

Use each target from the table below at most once. Separate `target=mode` entries with commas and use lowercase names and modes. An unknown target, invalid mode, malformed entry or duplicate target invalidates the entire `app_overrides` value.

`dark` and `light` select a palette while keeping the global finish and accent. `off` removes that target's generated export. Omit a target or set it to `inherit` to follow the global tone. Set `app_overrides = ""` to reset all targets.

| Target | What changes |
| --- | --- |
| `kitty` | Kanade adds an include to an existing `kitty/kitty.conf` and asks running instances to reload. |
| `foot` | The initial tone for new terminals. Both palettes remain available. Add the [Foot include](Appearance.md) first and remove it yourself when switching sync off. |
| `luciole` | The selected palette in `luciole/colors.toml`. Create the directory and use `color_scheme = "auto"`. |
| `browser` | The shared `kanade/browser.css` for Firefox and LibreWolf. Follow the [browser setup](Appearance.md#librewolf-and-firefox), leave `kanade.follow-system-theme` false and restart the browser after changes. Remove your import and link when disabling it. |
| `niri` | Window colors included from an existing `niri/config.kdl`. |
| `umbriel` | Colors and borders included from an existing `umbriel/config.toml`. |
| `obs` | Generated `obs-studio/themes/Kanade.ovt` selected through `[Appearance] Theme` in an existing `obs-studio/` directory. Restart OBS after changes. |

Paths are relative to `$XDG_CONFIG_HOME` (usually `~/.config`). GTK, Qt, KDE, Zen preferences and Pywalfox still follow global sync. An app can still use desktop colors after you disable its individual export.
