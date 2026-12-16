<p align="center">
  <img src="docs/assets/kanade-mascot.png" width="220" alt="Kanade mascot">
</p>

<h1 align="center">Kanade</h1>
<p align="center">A desktop shell for <a href="docs/wiki/Niri.md">niri</a> and <a href="docs/wiki/Umbriel.md">Umbriel</a>, written in Rust.</p>
<p align="center">
  <a href="docs/wiki/Installation.md">Installation</a> ·
  <a href="docs/wiki/Keyboard.md">Keybindings</a> ·
  <a href="docs/wiki/Configuration.md">Configuration</a> ·
  <a href="docs/wiki/Appearance.md">Appearance</a> ·
  <a href="docs/wiki/Home.md">Wiki</a>
</p>

Each monitor has an [Island](docs/wiki/Island.md) where a status bar would go. Start a timer and the clock gives way to a countdown. Hover to reveal the pause button, or click the Island to open the timer. If you play music, the countdown can sit beside the track title.

Kanade also runs the [Dock](docs/wiki/Dock.md), [notification server](docs/wiki/Notifications.md) and [lock screen](docs/wiki/Lock.md). Use the [Launcher](docs/wiki/Launcher.md) to find recent files or search [clipboard history](docs/wiki/Clipboard.md). Stage local files in [Files](docs/wiki/Files.md) to drag them into another app. The [workspace overview](docs/wiki/Overview.md) lets you move windows between workspaces.

## Things to try in 0.1.10

- In [Animation Studio](docs/wiki/Studio.md#preview-motion), drag a **Cubic Bézier** handle and switch Settings pages to try the curve.
- Start a [Pomodoro cycle](docs/wiki/Focus.md) with `kanade focus pomodoro`. Run `kanade focus status` to check the round and time left.
- In [Automation](docs/wiki/Automation.md), set a **Workspace** rule to use the **Notebook** profile on workspace 3.
- Run `kanade community catalog inspect study` to review the [Study desk widget pack](docs/wiki/Widget-Packs.md#use-a-bundled-pack) without applying it.
- Press Ctrl+T on a text entry in [Clipboard](docs/wiki/Clipboard.md#clipboard-studio). Choose **Single line** and press Enter to copy.
- Save a [workspace scene](docs/wiki/Presets.md#local-workspace-scenes) with `kanade scene save demo`. Move a window to another workspace, then run `kanade scene preview demo` to see where it would return.

## More things to try

- Choose **Expand timers** in the [Island layout](docs/wiki/Island.md#layout). Start a timer while music plays and scroll between the two.
- Try **Notebook** on one [display](docs/wiki/Settings.md#displays). Preview a theme in [Theme Studio](docs/wiki/Appearance.md#theme-studio) and export it without changing your desktop.
- Press Ctrl+N in [Clipboard](docs/wiki/Clipboard.md) to cycle through pin collections, or join a [meeting](docs/wiki/Calendar.md) from its reminder.

To customize your desktop, [edit the palette](docs/wiki/Appearance.md#edit-the-palette), arrange [Desk widgets](docs/wiki/Desk.md), set the [lock screen clock](docs/wiki/Lock.md), preview [wallpapers](docs/wiki/Wallpapers.md) or bind [touchpad gestures](docs/wiki/Gestures.md).

> [!WARNING]
> Expect bugs and breaking changes.

## Install on Arch Linux

Already running niri or Umbriel? Stop any other notification daemon, then install the shell from `main`.

```sh
curl -fsSL https://raw.githubusercontent.com/LazyGreed/kanade/main/scripts/install | sh -s -- --shell-only
```

Starting from a TTY? Follow [Installation](docs/wiki/Installation.md#fresh-niri-desktop) to install niri and a terminal too.

If you already have a compositor config, keep it. Follow the [niri](docs/wiki/Niri.md) or [Umbriel](docs/wiki/Umbriel.md) guide to start Kanade at login and add the shortcuts you want.

## Try it

Run these in your session. Check `doctor` for missing helpers, then watch the clock as you start the timer.

```sh
kanade doctor
kanade timer start 25m
```

[Apache 2.0](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
