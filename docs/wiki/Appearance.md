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
