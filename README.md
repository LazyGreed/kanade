<p align="center">
  <img src="docs/assets/kanade-mascot.png" width="220" alt="Kanade mascot">
</p>

<h1 align="center">Kanade</h1>
<p align="center">A desktop shell for niri and Umbriel, written in Rust.</p>
<p align="center">
  <a href="docs/wiki/Installation.md">Installation</a> ·
  <a href="docs/wiki/Keyboard.md">Keybindings</a> ·
  <a href="docs/wiki/Configuration.md">Configuration</a> ·
  <a href="docs/wiki/Home.md">Wiki</a>
</p>

Each monitor has an Island where a status bar would go. Start a timer and the clock gives way to a countdown. Hover to reveal the pause button, or click the Island to open the timer. If you play music, the countdown can sit beside the track title.

Kanade also runs the Dock, notification server and lock screen. The [CLI](docs/wiki/CLI.md) opens the Launcher, controls the shell and lets [scripts show progress](docs/wiki/Live-Activities.md) on the Island.

> [!WARNING]
> Expect bugs and breaking changes.

## Install on Arch Linux

Already running niri or Umbriel? Stop any other notification daemon, then install the shell from `main`.

```sh
curl -fsSL https://raw.githubusercontent.com/LazyGreed/kanade/main/scripts/install | sh -s -- --shell-only
```

For a fresh niri desktop, omit `-s -- --shell-only`. See [Installation](docs/wiki/Installation.md) for dependencies, manual builds and session startup.

## Try it

With Kanade running, start a timer from a terminal. You can bind the same command to a key.

```sh
kanade timer start 25m
```

[Apache 2.0](LICENSE) · [Copyright](NOTICE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
