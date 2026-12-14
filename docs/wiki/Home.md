# Kanade wiki

[Install Kanade](Installation.md), then set up [niri](Niri.md) or [Umbriel](Umbriel.md). Each guide shows how to start the shell at login and bind **Mod+Space** to the Launcher. Check [compositor compatibility](Compatibility.md) for capture limits. If the Island never appears, run `kanade doctor` in a terminal inside your session.

## Set up your desktop

- Open [Settings](Settings.md) with `kanade settings open`. Look up defaults and find out which file wins in [Configuration](Configuration.md).
- [Find a shortcut](Keyboard.md), [record a mouse gesture](Gestures.md) or [reduce motion and adjust contrast](Accessibility.md).
- [Schedule day and night profiles](Appearance.md), [share a preset](Presets.md) or [sync icons and cursors](Icons.md).
- Check the [battery charge limit](CLI.md#charge-limit) before changing it.
- [Set a wallpaper per monitor](Wallpapers.md), [rotate a collection](Collections.md) or [put a clock or a note on the desktop](Desk.md).
- [Customize the lock screen](Lock.md) or [match the SDDM login screen to the lock screen](SDDM.md).

## Use the Island

- [Search recent files in the Launcher](Launcher.md) or [exclude sensitive text from Clipboard history](Clipboard.md).
- [Switch windows or move them between workspaces](Overview.md).
- [Search notifications](Notifications.md) or [seek by lyric](Media.md).
- [Add an event or subscribe to a calendar](Calendar.md). For a Google account, follow [Google Calendar](Google-Calendar.md).
- [Record a window or redact a screenshot](Capture.md).
- [Dictate text](Dictation.md) and check what audio goes to Google.

## Write a script

Use the [CLI](CLI.md) to control the shell. To put a build on the Island, wrap the build command in a [Live Activity](Live-Activities.md). To run a command when a setting changes, use a [hook](Hooks.md). See [Plugins](Plugins.md) to publish a Desk widget or an Island activity.

## Measure performance

[Check idle CPU and redraw times](Performance.md).

[Sample the running shell](../memory.md) at rest, with a panel open or after unlocking.
