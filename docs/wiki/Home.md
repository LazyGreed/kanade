# Kanade wiki

Kanade is a desktop shell for [niri](https://github.com/niri-wm/niri) and Umbriel, centered on an adaptive activity island. Start at [Installation](Installation.md) to set up a compositor and run it, at [Configuration](Configuration.md) to change how it behaves, and at [CLI](CLI.md) to drive it from scripts. The [README](../../README.md) gives the short overview.

| Page | Covers |
|---|---|
| [Installation](Installation.md) | requirements, building, running as a systemd user unit, recovering a crashing shell |
| [Umbriel](Umbriel.md) | running under Umbriel: its config, settings page, keybinds, recovery parent |
| [CLI](CLI.md) | every `kanade <verb>`, and exit statuses |
| [Configuration](Configuration.md) | config layers, every key and its default, Modules |
| [Settings](Settings.md) | the Settings window, compositor config editing for niri and Umbriel, and Outputs trials |
| [Desk](Desk.md) | clock, agenda, media buttons and notes on the desktop |
| [Live Activities and Hooks](Live-Activities.md) | showing a program's work on the Island, and running commands on events |
| [Hooks](Hooks.md) | running your own commands on session events |
| [Gestures](Gestures.md) | recording a stroke and running a verb when you draw it |
| [Capture](Capture.md) | screenshots and annotation, the color picker, sharing targets, screen recording |
| [Dictation](Dictation.md) | speaking to text with the Gemini API, what is sent to Google, setting up the key and consent |
| [Google Calendar](Google-Calendar.md) | signing in with your own OAuth client |
| [SDDM login screen](SDDM.md) | `kanade sddm`: Kanade's login screen theme, other themes, the overlay and the two root steps |
| [Keyboard](Keyboard.md) | niri keybinds, idle locking, keys inside each Surface |
| [Limitations](Limitations.md) | known gaps and what runs worse without an optional tool |

For the decisions behind it, see the [ADRs](../adr/), and the archived target design at [design](../archived/design.md). The names used here, such as Island, Surface and Activity, are defined in [CONTEXT.md](../../CONTEXT.md).
