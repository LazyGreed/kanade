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

Each monitor has an Island where a status bar would go. Start a timer and the clock gives way to a countdown. Hover to reveal the pause button, or click the Island to open the timer. If you play music, the countdown can sit beside the track title.

Kanade also runs the Dock, [notification server](docs/wiki/Notifications.md) and [lock screen](docs/wiki/Lock.md). Use the [Launcher](docs/wiki/Launcher.md) to find recent files or search [clipboard history](docs/wiki/Clipboard.md). The [workspace overview](docs/wiki/Overview.md) lets you move windows between workspaces.

Use the [CLI](docs/wiki/CLI.md) to share [appearance presets](docs/wiki/Presets.md) or [show progress](docs/wiki/Live-Activities.md) on the Island. [Plugins](docs/wiki/Plugins.md) can also publish desktop widgets.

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
