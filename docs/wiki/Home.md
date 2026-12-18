# Kanade wiki

[Install Kanade](Installation.md), then set up [niri](Niri.md) or [Umbriel](Umbriel.md). Each guide shows how to start the shell at login and bind **Mod+Space** to the Launcher. Check [compositor compatibility](Compatibility.md) for capture limits. If the Island never appears, run `kanade doctor` in a terminal inside your session.

## Set up your desktop

- Open [Settings](Settings.md) with `kanade settings open`. Look up defaults and find out which file wins in [Configuration](Configuration.md), or save a [desktop snapshot](Snapshots.md).
- [Find a shortcut](Keyboard.md), [record a mouse gesture](Gestures.md) or [reduce motion and adjust contrast](Accessibility.md).
- [Schedule day and night profiles](Appearance.md), [share a preset](Presets.md) or [sync icons and cursors](Icons.md).
- [Edit the palette](Appearance.md#edit-the-palette), [set a tone per app](App-Overrides.md) or [import a community theme or widget](Community.md).
- [Preview motion in Animation Studio](Studio.md), tune [motion by display](Motion.md), [switch profiles automatically](Automation.md) or [import a widget pack](Widget-Packs.md).
- Check [HDR](HDR.md) display notes, configure [interaction sounds](Sounds.md) or check the [battery charge limit](CLI.md#charge-limit).
- [Set a wallpaper per monitor](Wallpapers.md), [rotate a collection](Collections.md) or [put a clock or a note on the desktop](Desk.md).
- [Customize the lock screen](Lock.md) or [match the SDDM login screen to the lock screen](SDDM.md).

## Use the desktop

- [Cycle through Island activities](Island.md), customize [Island design](Island-Design.md), [preview windows in the Dock](Dock.md), [reorder workspaces](Overview.md) or tune [fullscreen behavior](Fullscreen.md).
- [Adjust app volume in Quick Settings](Quick-Settings.md), [hide device messages](OSD.md) or [cancel a shutdown](Power.md).
- [Search recent files in the Launcher](Launcher.md), ask the [local assistant](Assistant.md) or [exclude sensitive text from Clipboard history](Clipboard.md).
- [Stage files for drag and drop](Files.md) or [copy text as a single line](Clipboard.md#clipboard-studio).
- [Start a Focus session](Focus.md), review [Screen Time history](History.md) or [restore a workspace scene](Presets.md#local-workspace-scenes).
- [Search notifications](Notifications.md) or [seek by lyric](Media.md).
- [Add an event or subscribe to a calendar](Calendar.md). For a Google account, follow [Google Calendar](Google-Calendar.md).
- [Record a window or redact a screenshot](Capture.md), and label [recording markers](Recording.md).
- [Dictate text](Dictation.md) and check what audio goes to Google.

## Write a script

Use the [CLI](CLI.md) to control the shell. To put a build on the Island, wrap the build command in a [Live Activity](Live-Activities.md). To run a command when a setting changes, use a [hook](Hooks.md). See [Plugins](Plugins.md) to publish a Desk widget or an Island activity.

## Test the shell

Check [shell health and recovery](Health.md), [idle CPU and redraw times](Performance.md) or [compare screenshots across builds](Visual-Testing.md).

[Sample the running shell](../memory.md) at rest, with a panel open or after unlocking.
