# Appearance

In [Settings](Settings.md), search for **Profile**. Switch back to **Custom** to use your saved finish, shape and accent.

| Profile | Finish | Corners | Accent |
| --- | --- | --- | --- |
| `studio` | Mono | Balanced | From finish |
| `notebook` | Paper | Square | From finish |
| `glass` | Blur | Rounded | From wallpaper |

Blur needs niri’s background effect protocol or [Umbriel layer rules](Umbriel.md#blur-behind-kanade). Without blur support the tint stays opaque. [High contrast](Accessibility.md#reduce-motion-and-increase-contrast) takes precedence.

Under **Shell**, set `opacity` to 50–100% and `radius` to 1–48 pixels, or use 0 to follow the corner style. Turn off `blur_enabled` to keep the Blur finish without background blur. Under **Type and size**, `spacing` adjusts gaps from 80% to 120% without resizing text. All four keys support per-monitor overrides.

To save or share these choices, see [Presets](Presets.md).

## Theme Studio

In **Settings** under **Appearance**, select **Dusk**, **Notebook** or **Glass** under **Featured themes** to preview a theme without changing your desktop. Alternatively, choose **New theme** to start from your current appearance.

For a local gallery, enter a folder under **Theme file or folder** and choose **Browse folder**. Leave the field blank to browse `$XDG_CONFIG_HOME/kanade/themes` (normally `~/.config/kanade/themes`). The gallery checks up to 24 `.toml` files and reports skipped files. Each tile shows a color sample, tone, finish and accent hex code. Select a tile to preview the theme before applying it.

To import a local [preset](Presets.md) directly, enter its path and choose **Import theme**. Try `examples/community/dusk.toml` in the source tree. If a preset includes `appearance.app_overrides`, remove that key from the copy you import.

Check the Island preview and the contrast ratios for text and the pause icon. Choose a swatch or type a `#RRGGBB` value for the accent, surface, foreground or gradient end. Clearing a color leaves it out of the theme and shows your local color.

Under **Wallpaper colors**, choose a swatch to copy it to the matching draft field, or choose **Copy all colors** for all four. Edit the hex values below. Copies stay fixed when the wallpaper changes. **Follow wallpaper accent** links just the accent to the current wallpaper and tone. If Matugen colors are unavailable, the accent follows the finish until colors arrive.

Under **Typography and spacing**, search for an installed font and select a family to preview it. **Inherit local font** leaves the family out of the exported theme. The preview scales the sample text. **Interface size** scales the whole shell when applied. Restart Kanade to use a new font. Adjust spacing independently with the minus and plus buttons or type an exact percentage.

Under **Corners**, choose a style and leave the radius at 0 to follow it. A radius of 1–48 pixels overrides the style. Under **Finish and shadows**, choose Paper for a flat Island or Mono or Blur for a shadow where supported. The preview approximates the shadow. Actual blur and shadows depend on the compositor. Changing finish or corner style switches the draft to Custom and preserves the other profile choices. Adjust opacity, wallpaper ambient light and gradient angle in the same section.

**Apply** saves the listed settings together. **Undo** restores them in one step. To share the draft without applying it, enter a theme name and a new file path, then choose **Export**. Export uses the same 16 KiB limit and appearance checks as import. Existing files are never overwritten. **Cancel** or Escape discards the draft and leaves exported files alone.

## Edit the palette

In Settings, search for **palette**. Click a swatch or Tab to the strip and use the arrow keys. For an exact color, enter a value such as `#3264B2` and press Enter. Each change saves immediately. The sample shows the active shell colors, including contrast adjustments. Choose the **Custom** profile to see your own accent. Picking a custom color also sets the accent source to **Custom**.

Set **Surface** and **Foreground** for the background and text. Add a gradient end color and adjust the angle from 0 to 359 degrees. For glass, choose the Blur finish, enable blur and adjust opacity. Noise adds grain. The sample uses a split background so you can see how much shows through.

**Reset** returns one setting to the layer below. **Reset palette** beside the custom color clears the Settings overrides for the accent source, four colors and gradient angle together. **Undo** restores them in one step.

## Automatic tone

**Tone and schedule** controls tone and profile independently. This example switches to light Notebook at 07:00 and dark Studio at 19:00 local time.

```toml
[appearance]
profile_mode = "schedule"
day_profile = "notebook"
night_profile = "studio"
tone_mode = "schedule"
light_at = "07:00"
dark_at = "19:00"
```

Set `tone_mode = "manual"` to keep your chosen `tone` while profiles switch. Set `profile_mode = "manual"` to keep your chosen `profile` while tones switch.

For sunrise and sunset, set either mode or both to `"sun"` and set `weather.location` to your latitude and longitude. Kanade falls back to the schedule if the location is missing or the day lacks a sunrise or sunset. Equal switch times or unavailable local time make the schedule use the manual choices.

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

Overrides take priority over the global profile and automatic tone. Omit a key to follow the global choice. Keep profile choices, both modes and the switch times under `[appearance]`.

## App sync

Enable `appearance.sync` to share the global finish, tone, accent and supported corner shapes after profile, schedule and contrast settings take effect. Monitor overrides only affect Kanade on that output. Blur exports opaque colors and never forces blur across apps.

Before exporting both tones, Kanade checks text against window, raised and selection backgrounds. It adjusts low-contrast colors toward the foreground, aiming for 4.5:1 or 7:1 with high contrast enabled. Links can differ from the accent fill. Kitty keeps its fixed light `color7` (`#5f6165`) and sets `text_fg_override_threshold 4.5 ratio` in light mode (unless configured in `kitty.conf`) so hardcoded truecolor apps stay readable. These checks cover generated palettes. Apps can override colors or draw text over other backgrounds.

Under **Desktop**, choose installed [icon and cursor themes](Icons.md) or leave both names empty to follow the global tone.

Paths below are relative to `$XDG_CONFIG_HOME` (normally `~/.config`).

- GTK 3 and 4 get CSS colors and selected corner rules. Themes and apps can override them. Qt uses palettes through `QT_QPA_PLATFORMTHEME=qt6ct` or `qt5ct`, and sets `standard_dialogs=xdgdesktopportal` when unset or `default` so Qt file dialogs use the desktop portal. The Qt style controls widget shapes. Restart GTK and Qt apps after changes.
- Kitty needs an existing `kitty/kitty.conf`. Kanade appends `include kanade.conf` and signals running instances to reload when colors change.
- For Foot 1.28, add `include=~/.config/foot/colors.ini` under `[main]` in `foot/foot.ini`. With a custom `$XDG_CONFIG_HOME`, use the literal absolute path to `foot/colors.ini`. Sync writes both palettes and selects the global tone for new terminals.
- Luciole needs an existing `luciole/` directory. Use `color_scheme = "auto"` to follow the selected palette in `colors.toml`. Kanade seeds a missing `config.toml` with `color_scheme = "auto"` and the corner scale. An existing user config or any edit to that seed leaves you in control of the config.
- OBS Studio needs an existing `obs-studio/` directory. Kanade writes `obs-studio/themes/Kanade.ovt` and selects `kanade.theme` under `[Appearance] Theme` in a non-symlink `obs-studio/user.ini`, using `on_primary` text on primary and selected controls and light icons in light mode. Restart OBS after changes.

### LibreWolf and Firefox

Sync generates `$XDG_CONFIG_HOME/kanade/browser.css` for browser controls. In `about:support` open the profile directory. From that directory run these commands to create a relative link.

```sh
mkdir -p chrome
ln -sr "${XDG_CONFIG_HOME:-$HOME/.config}/kanade/browser.css" chrome/kanade.css
```

Put `@import url("kanade.css");` at the top of `chrome/userChrome.css`. Add your overrides below the import. In `about:config` set `toolkit.legacyUserProfileCustomizations.stylesheets` to `true`. Restart the browser after setup and each time you want to refresh colors. [Pywalfox](https://addons.mozilla.org/firefox/addon/pywalfox/) is optional. If using it, press **Fetch Pywal colors** once.

To undo browser styling, remove the import and symlink, then restart. Disable sync to restore managed settings and remove generated exports. Remove the Foot include you added. Kanade leaves your Luciole config edits in place. For OBS Studio, disabling sync removes an owned `obs-studio/themes/Kanade.ovt` and restores the previous `[Appearance] Theme` if unchanged; manual edits are preserved.
