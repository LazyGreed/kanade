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

## Things to try in 0.1.12

- In the Launcher, type `ask: quiet time then dim the screen`. Review the [local assistant’s](docs/wiki/Assistant.md) steps before confirming.
- During a recording, open Capture and choose **Add marker**. Use [Markers](docs/wiki/Recording.md) to rename it before stopping. Kanade saves the labels in a `.vtt` file beside the video.
- With one `foot` terminal open, run `kanade scene template-save work foot.desktop`. After signing in again, preview the [workspace template](docs/wiki/Presets.md#reusable-workspace-templates) with `kanade scene template work`. Add `--apply` to launch or move the terminal.
- Save a [desktop snapshot](docs/wiki/Snapshots.md#move-a-profile-to-another-machine) with `kanade snapshot save work`, then export it with `kanade snapshot export work "$HOME/work.json"`. Keep the file private.
- Check [Performance](docs/wiki/Performance.md#hybrid-cpugpu-rendering-and-idle-memory) and [memory sampling](docs/memory.md): small and idle surfaces render on CPU (`tiny-skia` + `wl_shm`, `<= 524,288` drawn px) with full idle Vulkan teardown (`KANADE_FORCE_GPU=1` to override), backed by a shared source reactor and 512 KiB supervised stacks.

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
