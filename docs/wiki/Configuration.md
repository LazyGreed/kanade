# Configuration

Create `~/.config/kanade/config.toml` (or `$XDG_CONFIG_HOME/kanade/config.toml`). Start with just the keys you want to change. For example, to make the shell 10% larger on every monitor, put these lines in the file.

```text
[appearance]
scale = 110
```

Kanade reloads the directory when you save. Check which value it actually used.

```sh
kanade config validate "${XDG_CONFIG_HOME:-$HOME/.config}/kanade/config.toml"
kanade config get appearance.scale
kanade status
```

`get` shows the value and its source. If a change doesn't take effect, check for a [Settings](Settings.md) override. Run `kanade config reset appearance.scale` to remove that override and use the value from your files again.

The default finish is **Mono** (`appearance.finish = "mono"`). Existing files and `kanade config set` still accept `tinted-solid`. Settings and `kanade config get` use `mono`. Paper uses a fixed base palette for each tone. The wallpaper can still supply its accent.

The lock screen uses the same finish and color tone for its clock, password field, status and media controls. `lock.backdrop` independently selects what appears behind them. Blur frosts the controls locally, so a sharp wallpaper stays sharp outside the controls. If the wallpaper cannot load, the current finish supplies the solid background.

Settings → [Lock screen](Lock.md) previews changes with a sample account, wallpaper and player. Set `lock.clock_size` from 64 to 112 logical pixels and `lock.avatar = false` to hide the picture or initial. The account name stays visible. Both keys accept per-output overrides.

## How Kanade reads it

Later layers win. Kanade merges tables by key and replaces lists in full.

1. Kanade starts with the [defaults](#defaults).
2. It reads nonhidden `*.toml` files in the config directory in alphabetical order. For example, `config.toml` overrides `10-theme.toml`.
3. It applies `$XDG_STATE_HOME/kanade/settings.toml` (normally `~/.local/state/kanade/settings.toml`). Settings, shell controls and commands such as `kanade config set` and `kanade module enable` write overrides here. They leave your Kanade config files alone.

Set `schema_version` at the top of a file, before any table headers. Kanade assumes version 1 when you omit it. It migrates older settings in memory, including per-output overrides. For example, version 5 maps `finish = "liquid-glass"` to `"mono"` and drops `refraction`. An invalid or unsupported version rejects the whole file.

At startup Kanade skips unreadable or malformed files and ignores invalid keys. Earlier values still apply. Once Kanade is running, a reload error leaves **all** current settings in place. This includes a broken symlink or a file that disappears between discovery and reading. Fix the link or remove it, then save again.

Use `kanade status` for the last successful load, errors and pending restarts. `kanade config validate` checks all layers without applying them. For editor completion, `kanade config schema` prints JSON Schema.

## Moving settings

Run `kanade config export desktop.toml` outside your config directory. It combines the settings you explicitly set in your files and in Settings, including per-output overrides, in the usual layer order. It leaves out defaults, comments, hook commands, gesture bindings, launcher quicklinks, calendar subscription addresses, clipboard exclusion phrases and the lock screen PAM service. Review the result before sharing it. It can still contain private details such as your location, local paths and app names.

- `kanade config inspect desktop.toml` checks the file and lists its schema version and assignment names without printing values.
- `kanade config migrate old.toml current.toml` converts an older layer to the current `schema_version`. A missing version means version 1. The source stays untouched. Omit the destination for migration or export to print TOML.
- `kanade config import current.toml` merges assignments into Settings. It skips keys set by files in your config directory, leaves existing overrides for those keys alone and preserves unrelated settings. An output override is a separate key. Use `kanade config get` to check a global value and `kanade config reset` to remove a Settings override.

Transfers use local TOML files up to 1 MiB. Export and migration require a new destination. Inspection, migration and import reject the local-only settings listed above, invalid values, unknown keys and unsupported versions. Use ordinary dotted keys such as `appearance.scale`, without quoting the entire path. Check a file you trust with `kanade config validate <file>` for detailed diagnostics.

Before replacing an existing settings file, import saves its original bytes beside it as `settings.toml.bak.0` or the next free number. It publishes the new file atomically. Keep backups private because they can include local-only values. If nothing changes, import writes nothing. Restart Kanade for keys marked as requiring a restart.

## Examples

### Per-output keys

Set a global scale and override it on a laptop panel. Substitute your connector name from Displays or `niri msg outputs`. Only keys marked “per output” accept overrides. A monitor-specific value takes priority over a global value in any layer.

```text
[appearance]
scale = 110

[output."eDP-1"]
appearance.scale = 125
rest.battery = true
```

`appearance.scale` multiplies the compositor scale. At 125% on a 1.5× output, Kanade draws at 1.875×. The lock screen keeps its own scale.

### Notification rules

Keep chat notifications in history without a Banner or sound, and let calendar reminders through Do Not Disturb.

```text
[[notifications.rules]]
app = "Chat"
banner = false
sound = "off"

[[notifications.rules]]
category = "calendar"
bypass_dnd = true
```

The first matching rule wins. For example, if Chat sends a calendar notification, the first rule above hides it even though the category matches the second.

Use at least one of `app`, `desktop_entry`, `category` or `summary`. All supplied conditions must match, ignoring case. `summary` matches part of the title. Check the name and category the sender actually uses.

- `history = false` drops the notification after its Banner closes, or immediately if `banner = false`. Hiding the Banner also hides progress. `timeout` sets the Banner duration in milliseconds. `urgency` accepts `low`, `normal` or `critical`.
- Enable `notifications.sound` for audio. A rule can choose a sound or set `volume` from 0 to 100. Otherwise Kanade checks sender hints, the urgency sound, `sound_file` and finally `message-new-instant`. New notifications can play a sound. Replacements stay silent.
- Critical and bypass Banners can appear during Do Not Disturb, but all sounds stay muted. `notifications.fullscreen_silence` also mutes sounds over a fullscreen window on the focused output. A matching rule takes priority over silencing an app from the Dock or Notifications.

### Modules

```sh
kanade module list
kanade module enable screen-time
```

Restart Kanade for Module changes. `module list` explains dependencies and pending changes. For example, turning off `windows` also disables the Dock. You cannot disable `island`. Disabling `privacy` removes the capture indicators.

Screen time records app IDs by default. Enable `screen-time.titles` only if you want window titles on disk. The `idle` and `dictation` Modules also start disabled. Check [locking](Keyboard.md#idle-and-locking) and [dictation setup](Dictation.md) before enabling them.

## Appearance and layout

See [Appearance](Appearance.md) for profiles and the [palette editor](Appearance.md#edit-the-palette). Use [Presets](Presets.md) to share global preferences.

- Choose an [Island layout](Island.md#layout), adjust [Dock magnification](Dock.md#magnification) or hide [device messages](OSD.md#settings).
- `shell.mode = "combined"` joins the Island and Dock at `shell.edge` and `shell.align`. Switching back to `separate` restores their independent positions. `bar.on` changes how the Island looks in its small forms.
- Set `dock.pinned` to an ordered list of desktop file IDs. Drag pinned icons to reorder them. For an unmatched app, check `kanade status` and map its window app ID to the desktop file ID under `[windows.apps]`.
- Arrange `controls.tiles` in [Quick Settings](Quick-Settings.md#arrange-tiles). The layout must fit three rows. Wi-Fi and Bluetooth need at least half a row each. See [Desk](Desk.md) for desktop widgets and notes.
- `animation.speed` changes transition speed without changing hover delays or countdowns. `KANADE_REDUCED_MOTION=1` forces reduced motion and `0` turns it off. Otherwise `reduced_motion = true` or a desktop request enables it. See [Accessibility](Accessibility.md).

### Wallpaper and theme sync

Matugen derives light and dark colors from the wallpaper. Without it, Kanade uses built-in colors. Check [Wallpapers](Wallpapers.md) for image downloads, monitor selection and moving backgrounds.

Before enabling `appearance.sync`, finish any screen share or remote desktop session. Changes to GTK colors can restart the running GTK and GNOME portal backends, closing open dialogs and interrupting your connection.

Sync uses the global profile’s finish, accent and corner shape with the current global tone. Per-monitor overrides stay local to Kanade. Sync sets the desktop preference and GTK theme, writes app palettes and updates [niri](Niri.md#validate-changes) or [Umbriel](Umbriel.md#startup). Matugen’s own output templates are separate.

See [App sync](Appearance.md#app-sync) for setup and removal. With sync enabled, `appearance.app_overrides` lets you [choose a tone or disable an export for a supported app](App-Overrides.md).

## Data and privacy

- `clipboard.exclude` skips text containing any comma-separated phrase, ignoring case. An empty item invalidates the whole list. See [Clipboard](Clipboard.md#exclude-sensitive-text) for the effect on saved pins.

- `calendar.paths` reads local `.ics` files and directories recursively. You can edit only events you create in Kanade, stored in `$XDG_DATA_HOME/kanade/events`. `calendar.reminder` adds a fallback for timed events. Zero leaves the event's own alarms active.
- `calendar.subscriptions` accepts up to 16 public HTTPS feeds. Kanade treats `webcal://` as HTTPS and rejects redirects to HTTP. It keeps the last good copy on failure. Keep config files private if URLs contain tokens. Settings shows the full addresses. `kanade calendar-subscriptions status` identifies feeds by position. For account sync, see [Google Calendar](Google-Calendar.md).
- In Data, **Find a place** sends your search to Open-Meteo. **Use my location** asks ipwho.is to estimate your city from your IP. Both run only on request. To skip the lookup, enter `weather.location` yourself.
- Once you set a location, Kanade sends coordinates to [Open-Meteo](https://open-meteo.com/) every 30 minutes and on refresh. Weather data © Open-Meteo, CC BY 4.0.
- `media.lyrics = "local"` reads `song.lrc` beside `song.flac`. With `"lrclib"`, a local miss sends the playing track's title, artist, album and length to [LRCLIB](https://lrclib.net/) while Media is open. Kanade caches results under `$XDG_CACHE_HOME/kanade/lyrics`.
- `ui.describe = "content"` exposes text such as clipboard entries and window titles to local inspection. Keep `"structure"` for redacted text or set `"off"` to disable [UI inspection](CLI.md#inspection).
- Define [Hooks](Hooks.md) and [Gestures](Gestures.md) in config files. Settings and `kanade config set` refuse both.

## Power and displays

- `focus.auto = ["cast"]` enables Focus during a screen cast. It requires the `privacy` Module. When the cast ends, Kanade reverses only changes it made and you left alone.
- For scheduled night light, install `wlsunset` and set `night-light.sunset` and `night-light.sunrise`, or provide `weather.location`. Location-based scheduling works with the Weather Module off.
- `battery.critical_action` needs the `session` Module. When the countdown starts, plug in or press Cancel within 60 seconds. Hibernation requires a working resume setup.
- `brightness.backend = "auto"` prefers the backlight, then DDC/CI on the focused monitor. DDC/CI needs `i2c-dev` and write access to the monitor's `/dev/i2c-*` device. Restart after changing the backend. Kanade caches the level, so adjustments with the monitor's own buttons can leave it out of sync.

## Defaults

`kanade config defaults` prints this block. Commented examples show optional values.

One generated comment under `[lock]` is outdated. The [lock screen](Keyboard.md#idle-and-locking) accepts up to four hidden PAM prompts, including your password. A prompt that echoes input still fails.

```toml
# the island snaps to its new shape and fades its content; the fade is 80 ms at 100% animation speed; KANADE_REDUCED_MOTION=1 or 0 overrides it, per output
reduced_motion = false

# the time an idle island shows: "24h" (14:05) or "12h" (2:05 PM), per output
clock = "24h"

[timings]
# pointer resting on a Compact island before it peeks, ms 1-60000
hover = 120
# morph to a larger form, ms 1-60000
expand = 150
# one Surface replacing another, and a new track dissolving in, ms 1-60000
surface_change = 180
# morph to a smaller form, ms 1-60000
collapse = 136
# pointer out before a Peek or Surface collapses, ms 1-60000
grace = 250
# the OSD, and a workspace switch on the island, ms 1-60000
osd = 1200

[theme]
# accepted from older config files; no longer changes the shell theme
# palette = "~/Pictures/wallpaper.jpg"

[shell]
# separate keeps the Island and Dock in their own positions; combined puts both in one shell, with apps on either side
mode = "separate"
# which top or bottom edge the combined shell hangs from; stored while Separate is active
edge = "top"
# where along that edge the combined shell sits; stored while Separate is active
align = "center"
# volume for opening, closing and switching controls. Set to 0 to mute. Do Not Disturb also silences these sounds., % 0-100
interaction_volume = 0

[appearance]
# selects light or dark for Settings and all three finishes, per output
tone = "dark"
# "mono" uses wallpaper neutrals or gray with the selected accent. "paper" uses warm paper or charcoal with cobalt accents, independent of wallpaper and artwork. "blur" uses a wallpaper tint over compositor blur on niri 26.04 with ext_background_effect or Umbriel with the blur-kanade layer rule. Elsewhere the tint stays opaque, per output
finish = "mono"
# Adjusts frosted glass density when Finish is Blur: "clear" shows more backdrop, "default" balances contrast and translucency, and "tinted" deepens legibility., per output
glass_tint = "default"
# Manual uses Color tone. Schedule follows local switch times. Sun uses weather.location and falls back to Schedule without a location or daily sunrise and sunset.
tone_mode = "manual"
# Local time for light mode, 07:00 if empty
# light_at = "07:00"
# Local time for dark mode, 19:00 if empty
# dark_at = "19:00"
# Studio uses balanced Mono, Notebook uses square Paper and Glass uses rounded Blur with wallpaper accents. Custom restores your finish, shape and accent.
profile = "custom"
# Manual uses Profile. Schedule uses Light at and Dark at. Sun follows the weather location and falls back to those times.
profile_mode = "manual"
# Profile from the light time or sunrise until night
day_profile = "notebook"
# Profile from the dark time or sunset until day
night_profile = "studio"
# In Custom, follow the finish or choose rounded, balanced or square corners, per output
shape = "finish"
# Surface opacity in percent, % 50-100, per output
opacity = 100
# Spacing between items as a percentage of the default, % 80-120, per output
spacing = 100
# Use 0 to follow the corner style or set a radius in pixels, px 0-48, per output
radius = 0
# Allow background blur on supported compositors, per output
blur_enabled = true
# In Custom, use the finish, wallpaper or a custom color adjusted for contrast, per output
accent = "finish"
# Enter #RRGGBB for the Custom accent. Leave empty to use the finish, per output
# custom_accent = "#485BFF"
# Enter #RRGGBB or leave empty to follow the finish, per output
# surface = "#20242A"
# Enter #RRGGBB or leave empty for automatic text color, per output
# foreground = "#F5F5F6"
# Enter #RRGGBB to blend from the surface color or leave empty for a solid surface, per output
# gradient_end = "#38405A"
# Set the gradient direction in degrees, ° 0-359, per output
gradient_angle = 0
# Adjust the amount of grain on surfaces, % 0-100, per output
noise = 0
# Adjust the strength of ambient lighting, % 0-100, per output
ambient = 0
# Set kitty, foot, luciole, browser, niri, umbriel or obs to dark, light, inherit or off (e.g. kitty=dark,foot=off). Leave empty to clear overrides.
# app_overrides = "kitty=dark,foot=light"
# shares the global tone, finish, accent and supported corner shapes with GTK, Qt, KDE, niri, Umbriel, Kitty, Foot, Luciole, OBS Studio and browser chrome. Restart GTK, Qt and OBS apps after changes
sync = false
# follow the desktop's reduced motion and higher contrast preferences (the settings portal): the first turns reduced_motion on, the second makes the Island, Dock and Banners a solid finish, with nothing written to your files; reduced_motion = true or KANADE_REDUCED_MOTION=1 win over a desktop that does not ask, KANADE_REDUCED_MOTION=0 over one that does; the desktop is followed live while the shell runs, and turning this on or off applies at the next reload, which Settings makes, without a restart
accessibility = true
# how the Island and Dock settle: "bouncy" like macOS, "smooth" with no overshoot, "snappy", "playful", or "custom" using animation.damping, per output
motion = "bouncy"
# installed family for shell labels; unset uses Open Sauce One. A family without a static SemiBold face renders regular weights, takes a restart
# font = "Open Sauce One"
# Installed icon theme to use when appearance sync is on
# icon_theme = "Papirus"
# Installed cursor theme to use when appearance sync is on
# cursor_theme = "Adwaita"
# the size of everything Kanade draws, on top of each output's own scale: 100% is unchanged, 125% a quarter larger. Windows already open keep their size; the lock screen is not scaled, % 80-200, per output
scale = 100

[animation]
# spring damping ratio for appearance.motion = "custom". Lower values bounce more. At 100% the spring settles without overshoot, % 20-100
damping = 69
# 100% is unchanged; higher values are faster. Interaction delays and countdowns do not change, % 25-400, per output
speed = 100

[island]
# the edge of the screen the Island hangs from
edge = "top"
# where along its edge the Island sits
align = "center"
# Choose automatic, compact or expanded layout for the Island, per output
layout = "auto"
# Persistent activities in priority order (timer, recording, dictation, battery, reminder, caffeine, live, media). An empty list uses automatic priority.
# priorities = ["media", "timer"]
# how wide the Surfaces with a list grow, as their content asks, px 520-800
width = 520
# how tall the Surfaces with a list grow, as their content asks, px 330-600
height = 400
# an idle Island slides past its edge, back as the pointer touches the edge under it or anything shows
autohide = false
# windows keep off the Island's strip of the screen, unless it autohides; off, it floats over them
reserve = false
# the wheel over the Island sets the volume while it shows Media or the volume; over anything else it does nothing
wheel = true
# a Bluetooth device connecting or going, the charger plugged in or out, a new sound output and a Wi-Fi network joined show on the Island for a moment, each while its Module is on
device_events = true

[bar]
# draw the Island's small forms as a bar along its edge: the time and date leading, the battery and capture dots trailing, instead of a pill around its content; along a left or right edge it stays upright
on = false
# how much of the output's width the bar spans, % 30-100, per output
width = 100

[rest]
# an idle Island shows the time; with it and the battery off, the Island hides as it does with autohide, per output
clock = true
# an idle Island shows the battery's percent after the time, per output
battery = false

[rest.peek]
# the time's Peek shows the battery's percent beside the time, where an autohidden Island is seen, per output
battery = true
# the time's Peek shows the weather beside the date, per output
weather = true
# the time's Peek shows the next event beside the date, per output
agenda = true

[privacy]
# dots at the Island's trailing end while a microphone, camera or screen cast is in use, and the apps named in Controls, with whether a cast captures a window or a screen; not shown over a fullscreen window
indicators = true

[clipboard]
# Skip text containing any of these comma-separated phrases, ignoring case
# exclude = "private, confidential"

[banners]
# how a Banner comes in: "morph" out from under the Island, "drop" from the edge, or "fade"
entrance = "morph"

[modules]
# every Module is on unless set to false here; idle, dictation and screen-time are off unless set to true, takes a restart
dictation = false
idle = false
screen-time = false

[windows.apps]
# app id = the .desktop file it belongs to, where Kanade's guess is wrong
# jetbrains-idea = "intellij-idea-ultimate-edition"

[dock]
# .desktop file ids, in the Dock's order
# pinned = ["firefox", "kitty"]
# the edge of the screen the Dock sits on; beside the Island, on its edge and side or either centered, it sits further in than the Island; wherever the Island grows over it, as an open Surface, it steps aside and fades back as the Island closes
edge = "bottom"
# where along its edge the Dock sits
align = "center"
# the Dock hides until the pointer touches the edge under it; beside the Island it always shows, as the pointer could not reach past the Island; merged with it, it folds into the Island as `merge = "fold"` does
autohide = false
# windows keep off the Dock's strip of the screen, unless it autohides; off, it floats over them
reserve = true
# how much an icon grows under the pointer, its neighbors less
magnification = "classic"
# how big the icons are at rest; the gaps between and how far the swell under the pointer reaches grow with them
size = "medium"
# how the Dock and the Island join where they share an edge and a side, along a top or bottom edge: crown, the Island rising from the Dock's middle; keystone, the Island the Dock's middle piece; fold, the Dock unfolding out of the Island under the pointer; off, the Dock beside the Island, further in
merge = "crown"

[battery]
# at or below, a draining battery shows on the island, % 5-50
low = 20
# at or below, the battery interrupts and battery.critical_action counts down; one above battery.low counts as battery.low, % 2-30
critical = 10
# what a draining critical battery does after a 60 s countdown that Cancel or a charger stops: "none", "suspend", "hibernate" or "poweroff"
critical_action = "none"

[media]
# Album artwork in the full media player
artwork_shape = "theme"
# what moves beside a playing track
visualizer = "bars"
# the current line of a playing track's synced lyrics on the Media Surface, from a .lrc file beside a local track, or also from LRCLIB, which is told the track's title, artist, album and length
lyrics = "off"

[timer.pomodoro]
# how long a pomodoro's focus lasts, unless `kanade timer pomodoro` says, min 1-180
work = 25
# how long the break after a focus lasts, min 1-180
break = 5
# how long the break after the last round's focus lasts, min 1-180
long_break = 15
# how many focus rounds come before a long break, rounds 1-12
rounds = 4

[live]
# how long a live Activity from `kanade activity` shows without a word from its program, min 1-1440
stale = 30

[brightness]
# what sets the brightness: "backlight", an external monitor over "ddcci" (DDC/CI, needs the i2c-dev module and access to /dev/i2c-*), or "auto" for the backlight, else a monitor, takes a restart
backend = "auto"

[osd]
# a keyboard layout switch shows as an OSD, with two or more layouts
layout = true

[notifications]
# a notification arriving plays the sound it names, else a default, through pw-play or canberra-gtk-play; never under Do Not Disturb
sound = false
# while a fullscreen window covers the focused output, a non-Critical Banner waits and no notification sound plays; a Critical one, and one a rule lets bypass Do Not Disturb, still shows; waiting Banners show when it no longer covers, without the sound again
fullscreen_silence = true
# the sound of a notification whose sender and urgency name none: an absolute file path (a leading ~/ is your home) or a freedesktop sound name; unset plays message-new-instant, and a missing file is noted and replaced by it
# sound_file = "~/Music/ding.oga"
# the volume of a notification sound, for that sound alone and never the system volume; 0 plays none, and a rule's volume goes over it, % 0-100
sound_volume = 100
# the sound of a Low notification whose sender names none: a file, a freedesktop sound name or "off"; unset follows sound_file
# sound_low = "off"
# the sound of a Normal notification whose sender names none: a file, a freedesktop sound name or "off"; unset follows sound_file
# sound_normal = "message-new-instant"
# the sound of a Critical notification whose sender names none: a file, a freedesktop sound name or "off"; unset follows sound_file; never under Do Not Disturb
# sound_critical = "~/Music/alarm.oga"
# per app: the first rule whose app, desktop_entry, category and summary piece all match, ignoring case, sets banner, history, sound (false, a file or a sound name), volume (%), bypass_dnd, timeout (ms) and urgency
# rules = [{ app = "Slack", banner = false }, { bypass_dnd = true, summary = "battery" }]

[desk]
# the time and date in large plain text on the desktop, under every window, one per output; the clock itself takes no click, per output
clock = false
# the corner of the output the Desk stands in, per output
clock_corner = "bottom-right"
# previous, play or pause and next buttons for the player on the desktop, under every window, one set per output; only the buttons take the pointer; needs the media Module, per output
media = false
# the temperature and condition on the desktop, from the forecast already fetched; nothing while the weather Module is off or there is no forecast; takes no click, per output
weather = false
# the next event's time on the desktop, from the calendar; nothing while the calendar Module is off or there is no event; takes no click, per output
agenda = false
# the next event's title on the Desk agenda; off, the line is the time and the countdown; the title only when this is on, per output
agenda_titles = false
# the playing track's title and artist on the desktop; off, neither is shown, and the player is not read for them; needs the media Module, per output
media_titles = false
# your notes on the desktop, newest last, in $XDG_STATE_HOME/kanade/desk-notes; a click on the card types into it in place and Escape keeps it; off, the card is not drawn and the file is not read, per output
notes = false
# show CPU and memory usage on the desktop, per output
resources = false
# show handles to move and resize plugin widgets on the desktop, per output
edit = false

[desk.place]
# set x and y in pixels from the output’s top left, optionally with width and height, for clock, resources, weather, agenda, notes, media, plugin-1, plugin-2 or plugin-3. Drag the bar to move a face or the diagonal grip to resize it, per output
# clock = { x = 40, y = 40 }

[controls]
# the switches the Controls Surface shows, in order, each "name" or "name:size" (wifi, bluetooth, caffeine, dnd, night-light, focus, charge-limit, power-profile, media, capture; half, full or icon, where wifi and bluetooth have no icon); at most three rows, a tile this machine cannot use, like the charge limit without a battery that has one, is left out; the pencil in Controls edits them
tiles = ["wifi", "bluetooth", "caffeine", "dnd", "night-light", "focus"]

[wallpaper]
# the images the Wallpapers Surface shows, else ~/Pictures/Wallpapers; an empty folder is filled once from the Favorites list at https://github.com/ItsTerm1n4l/Wallpapers
# directory = "~/Pictures/Wallpapers"
# Thumbnail size in the wallpaper picker
density = "balanced"
# Local TOML file listing wallpaper collections
# collections = "~/Pictures/collections.toml"
# on, a wallpaper picked in the shell (the Wallpapers Surface, `kanade wallpaper shuffle`) is set on that monitor alone; off, on every monitor. `kanade wallpaper set --output` names one either way
per_monitor = true
# contagion, outline, ripple, liquid, ink, pixelate, burn and depth animate in Kanade. For awww transitions, "simple" fades at its own pace, "fade" fades, "wipe" sweeps across, "grow" opens a circle and "outer" closes one, from the tile chosen on the Wallpapers Surface, else the middle, and "random" lets awww pick one each time
transition = "simple"
# on, a moving image or video picked as the wallpaper is drawn by Kanade, at the speed it was made at, and pauses while the session is locked, the compositor's overview is open or a fullscreen or maximized window covers its monitor; off, awww shows such a file as its first picture
moving = false
# shift the wallpaper to give the desktop a sense of depth
parallax = false
# shade the wallpaper with a color gradient
gradient = false
# add a soft glow to the wallpaper
glow = false
# how long a transition other than "simple" takes, ms 1-60000
transition_duration = 1000

[launcher]
# an app's own actions, like a browser's New Private Window, are rows of the Launcher once two letters are typed
actions = true
# Kanade's own commands, like Toggle Caffeine or Screenshot Area, are rows of the Launcher once two letters of their name are typed; pressing one runs it
commands = true
# "island" opens the Launcher in the Island's own body; "detached" opens it in a window of its own, centred on the focused output
style = "island"
# your own rows in the Launcher, each a title and a target: a url opened in the default browser, or an argv list run directly with no shell, a leading `~/` in a word being your home directory; `passes_query = true` adds the typed query as one last word and hides the row until something is typed, and a row that fits nothing does not hide the web's rows; a layer replaces the list below; file only
# quicklinks = [{ title = "GitHub", url = "https://github.com" }, { argv = ["kitty", "-e", "vim", "~/notes.md"], title = "Notes" }, { argv = ["lookup"], passes_query = true, title = "Look up" }]

[calendar]
# Start each calendar row on Monday or Sunday
week_start = "monday"
# iCalendar (.ics) files and directories of them, read recursively, else $XDG_DATA_HOME/calendars
# paths = ["~/.local/share/calendars", "~/Documents/holidays.ics"]
# minutes before a timed event with no reminders of its own to remind of it, 0 for none, min 0-10080
reminder = 0
# https:// (or webcal://) addresses of public iCalendar feeds, fetched into read-only calendars; an address may hold a secret, so none is logged or shown
# subscriptions = ["https://example.org/holidays.ics", "webcal://example.org/team.ics"]
# minutes between fetches of each subscription, at least 30, min 30-1440
subscription_interval = 60

[weather]
# where the weather is for, as [latitude, longitude] in degrees, north and east positive; unset fetches nothing. Settings finds it from a place name
# location = [52.52, 13.41]
# the location's name, which the Weather Surface shows
# place = "Berlin"
# °C and km/h, or °F and mph
units = "metric"

[capture]
# a screenshot `capture screenshot` saved opens in an editor on the focused output, to draw rectangles and arrows and save a copy beside it; off, only the saved notice shows. The pointer draws; Escape closes without writing and Ctrl+Z takes back the last shape
annotate = false

[recording]
# how much of the picture a screen recording keeps: "low", "medium", "high" or "max". Each is one fixed quantizer for the encoder in use, so a still screen costs nothing and a busy one what it needs; each step changes the size of a busy picture by about a quarter
quality = "high"
# what encodes a screen recording as H.264: "vaapi" (the GPU through VA-API: Intel, AMD), "nvenc" (an NVIDIA GPU), "software" (libx264 on the CPU), or "auto" for the first that works, in that order; NVENC is not tried while VA-API works, so an NVIDIA GPU that sleeps stays asleep. One that does not work gives way to software, which `kanade doctor` and the log say. Read when a recording starts
encoder = "auto"
# the DRM render node VA-API encodes on, like /dev/dri/renderD128; unset finds an Intel or AMD one, the GPU that drives the display first, and never an NVIDIA one
# device = "/dev/dri/renderD128"

[screen-time]
# minutes of focused time before one notice that day, 0 for none, min 0-1440
limit = 0
# keep the focused window's title in the private screen-time file, off so only the app id is kept
titles = false

[gestures]
# gesture name = the Kanade verb it runs, like "island collapse"; record a gesture with `kanade gesture record <name>`; never a program, which a hook or a verb of yours runs; file only
# check = "island collapse"
# circle = "launcher open"

[dictate]
# where a dictation's text goes: "copy" puts it on the clipboard, "paste" puts it there and sends Ctrl+V to the focused window, "type" types it with wtype. Either of the last two falls back to the clipboard, marked sensitive, when the window in front is not the one you started in, is in dictate.never_in, or wtype fails
insert = "copy"
# app ids, as niri names them (`niri msg windows`), whose windows only ever get the clipboard, like a password manager
# never_in = ["org.keepassxc.KeePassXC"]

[night-light]
# warms the screen through wlsunset: "off", "on" all day, or on a "schedule" from sunset to sunrise
mode = "off"
# the screen's color temperature while warm; lower is warmer, 6500 is neutral, K 1000-6500
temperature = 4000
# when the schedule warms the screen, as "HH:MM"; with night-light.sunrise it is the schedule, else the sun at weather.location is
# sunset = "20:00"
# when the schedule turns the screen neutral again, as "HH:MM"
# sunrise = "07:00"

[focus]
# Focus turns Do Not Disturb on, and off again if it was off before
dnd = true
# Focus keeps the session awake, and releases it again if it was not held before
caffeine = true
# Focus warms the screen, and turns the night light off again if it was off before
night_light = false
# what turns Focus on by itself, and off again when it ends, only if nobody turned Focus on or off meanwhile: "cast" is a screen cast running (needs the privacy Module); empty is never
# auto = ["cast"]

[lock]
# what the lock screen shows behind the clock: the wallpaper awww shows on that output "blurred", sharp as "wallpaper", "dimmed", or "solid"; solid also stands in for a wallpaper that is not png, jpeg, webp, gif or svg
backdrop = "blurred"
# Position the lock screen content horizontally, per output
placement = "auto"
# Arrange the time on the lock screen, per output
clock_layout = "classic"
# Show battery status, weather or both while locked, per output
widgets = "none"
# size of the time on the lock screen in logical pixels, px 64-112, per output
clock_size = 112
# show the account picture or initial above the lock screen password field, per output
avatar = true
# layer the clock with the lock screen background
depth = false
# allow motion in the lock screen background
animated = false
# show an audio spectrum on the lock screen
spectrum = false
# what anyone can see and use while locked: "controls" for playback buttons, "details" to also show title, artist, artwork and progress with seeking, or "off" to hide the player
media = "controls"
# the PAM service that checks the password, a file of that name in /etc/pam.d; unset uses login. Letters, digits, dots, dashes and underscores. Only the first hidden prompt gets the password; an echoed or later one fails the check, and PAM's own messages show under the field. A name with no file refuses every lock
# pam_service = "login"
# seconds after the idle Module locks the session in which any key, click, scroll or pointer movement unlocks it without a password; never for `kanade lock`, a lock before sleep or a lock asked again after a failure; 0 is none, s 0-30
grace = 0

[sddm]
# the SDDM theme `kanade sddm` writes its look for, by its directory name; unset is Kanade's own, kanade
# theme = "kanade"
# what the login screen shows behind the clock: the wallpaper awww shows when `kanade sddm sync` runs, the image at sddm.background_path, the solid color sddm.surface, or "none", which writes no picture
background = "wallpaper"
# the image for sddm.background "path": png, jpeg, webp, gif or svg, a symbolic link to one is followed; its first frame
# background_path = "~/Pictures/login.png"
# the login screen's color where there is no picture, #rrggbb; unset is the theme's own
# surface = "#0c0d11"
# how far the login screen's picture is blurred, in pixels of the picture; 32 is the lock screen's, 0 is sharp, px 0-128
blur = 32
# how dark the login screen's picture is made, whole percent of black over it; 0 is none, % 0-100
dim = 33
# whether the shell writes the login screen's picture again whenever the wallpaper changes, with sddm.background "wallpaper", once root has made the overlay directory (`kanade sddm status` prints the command); off by default, as the file is readable by the login screen's own user and by anyone who can read the overlay directory, so it holds a picture of your desktop
sync = false

[idle]
# seconds idle before the screens fade toward dark, until the lock; any input brings them back; 0 is never, s 0-86400
dim = 270
# seconds idle before the session locks, as `kanade lock` does; 0 is never, s 0-86400
lock = 300
# seconds idle before niri powers the monitors off, back on at any input; never before the lock holds; 0 is never, s 0-86400
screen_off = 330
# seconds idle before the machine suspends, through logind; never before the lock holds; 0 is never, s 0-86400
suspend = 0

[settings]
# tell once, at the first start with checks that need attention, to open Settings' Health page
health_notice = true

[ui]
# what `kanade ui describe` says of the windows, and so what an agent or script can read: "structure" is roles, names, states and places with every label and value `<redacted>`; "content" adds what notifications, the clipboard, the calendar and lyrics show (never a password), for debugging on this machine; "off" refuses `kanade ui` entirely
describe = "structure"

[hooks]
# a command run, as a list of strings with no shell, when niri holds the lock; the program is looked up on PATH, a leading ~/ in it is your home, and KANADE_HOOK names the event
# lock = ["notify-send", "Kanade", "hook"]
# a command run when the lock ends
# unlock = ["notify-send", "Kanade", "hook"]
# a command run when a wallpaper is set or shown, its path in KANADE_WALLPAPER
# wallpaper = ["notify-send", "Kanade", "hook"]
# a command run when appearance.tone changes, "dark" or "light" in KANADE_TONE
# tone = ["notify-send", "Kanade", "hook"]
# a command run when the charger goes in or out, "plugged" or "unplugged" in KANADE_CHARGER
# charger = ["notify-send", "Kanade", "hook"]
# a command run as the machine goes to sleep, before the lock is asked; sleep waits for it only until logind's delay ends
# suspend = ["notify-send", "Kanade", "hook"]
# a command run when the machine wakes, or a sleep failed
# resume = ["notify-send", "Kanade", "hook"]
# a command run when the shell has started, once every Module that is on has
# started = ["notify-send", "Kanade", "hook"]
# a command run when Do Not Disturb goes on or off, "on" or "off" in KANADE_DND
# dnd = ["notify-send", "Kanade", "hook"]
# a command run when the power profile changes, its name (power-saver, balanced or performance) in KANADE_POWER_PROFILE; not the one at start
# power_profile = ["notify-send", "Kanade", "hook"]
# a command run before logind is asked to end the session, after the countdown or at once; the log out waits for it up to hooks.timeout, and at most a few seconds
# logout = ["notify-send", "Kanade", "hook"]
# a command run before logind is asked to restart, after the countdown or at once; the restart waits for it up to hooks.timeout, and at most a few seconds
# reboot = ["notify-send", "Kanade", "hook"]
# a command run before logind is asked to power off, after the countdown or at once; the power off waits for it up to hooks.timeout, and at most a few seconds
# poweroff = ["notify-send", "Kanade", "hook"]
# a command still running after this is killed; one run of an event at a time, a fire meanwhile is dropped, s 1-300
timeout = 10

[output."eDP-1"]
# for the output of this name only, over the keys above from any file
# reduced_motion = false
# clock = "24h"
# appearance.tone = "dark"
# appearance.finish = "mono"
# appearance.glass_tint = "default"
# appearance.shape = "finish"
# appearance.opacity = 100
# appearance.spacing = 100
# appearance.radius = 0
# appearance.blur_enabled = true
# appearance.accent = "finish"
# appearance.gradient_angle = 0
# appearance.noise = 0
# appearance.ambient = 0
# animation.speed = 100
# appearance.motion = "bouncy"
# appearance.scale = 100
# island.layout = "auto"
# bar.width = 100
# rest.clock = true
# rest.battery = false
# rest.peek.battery = true
# rest.peek.weather = true
# rest.peek.agenda = true
# desk.clock = false
# desk.clock_corner = "bottom-right"
# desk.media = false
# desk.weather = false
# desk.agenda = false
# desk.agenda_titles = false
# desk.media_titles = false
# desk.notes = false
# desk.resources = false
# desk.edit = false
# lock.placement = "auto"
# lock.clock_layout = "classic"
# lock.widgets = "none"
# lock.clock_size = 112
# lock.avatar = true
```
