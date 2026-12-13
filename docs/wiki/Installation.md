# Installation

Kanade runs on niri or Umbriel with a Vulkan driver. On Arch Linux and derivatives, run the [installer](../../scripts/install) as your regular user. It looks for `paru` first, then `yay`. If neither is installed, it tries `sudo pacman -S --needed --noconfirm paru`. If your repositories lack `paru`, install a helper first or [build manually](#manual-build).

Stop any other notification daemon and remove its autostart entry before starting Kanade. If mako runs as a user service, for example, run `systemctl --user disable --now mako.service`. Only one daemon can receive desktop notifications.

## Existing niri or Umbriel session

```sh
curl -fsSL https://raw.githubusercontent.com/LazyGreed/kanade/main/scripts/install | sh -s -- --shell-only
```

This installs Kanade and its dependencies, skips the desktop packages and leaves your niri config alone. The installer copies the [Umbriel config](../../dist/umbriel/config.toml) if yours is missing, even with `--shell-only`.

The installer builds `main` in `~/.local/share/kanade/src` by default. It installs `~/.cargo/bin/kanade`, shell completions, the icon and a systemd user unit. It enables the unit and restarts it immediately if `niri.service` is active. Keep `~/.cargo/bin` on your session's `PATH` so keybindings can run `kanade`.

- **niri** starts Kanade through `niri.service`. Remove any duplicate `spawn-at-startup "kanade"` entry.
- **Umbriel** starts Kanade through `autostart` under `[general]`. Add `"kanade"` once to that list if you keep your own config, then start a new session. Install [Umbriel](Umbriel.md) separately.

## Fresh niri desktop

Run this from a TTY to install niri, the desktop portal, PipeWire audio, fonts, kitty and awww alongside Kanade.

```sh
curl -fsSL https://raw.githubusercontent.com/LazyGreed/kanade/main/scripts/install | sh
```

The installer copies the [default bindings and layer rules](../../dist/niri/config.kdl) only if `~/.config/niri/config.kdl` is missing. It selects a Vulkan driver for Intel and AMD. For NVIDIA install `nvidia-utils` or `vulkan-nouveau` yourself. Run `niri-session` and press **Mod+T** to open kitty with the supplied bindings.

## Installer options

Pass options after `sh -s --`. From a checkout, run `scripts/install` with the same options to build that tree.

| Option | Effect |
| --- | --- |
| `--ref REF` | Build a branch or tag instead of `main`. Only available outside a checkout. |
| `--no-niri` | Skip automatic niri installation and its default config. |
| `--niri` | Install niri and awww even with `--shell-only`. Supply a missing niri config unless `--no-niri` is set. |
| `--optional` | Add tools for clipboard history, recording, wallpaper colors and night light. Enable and start Bluetooth, UPower and power-profiles-daemon. Install NetworkManager without enabling it. |
| `--sddm` | Install niri, awww, SDDM and the [login theme](SDDM.md). Supply a missing niri config even with `--no-niri`. |
| `--sddm-greeter keep` or `--sddm-greeter niri` | With `--sddm`, leave the greeter configuration alone or run it on niri. The default is niri on hybrid NVIDIA systems and keep elsewhere. |

If SDDM is disabled, `--sddm` can disable your current display manager and replace its service link. It enables SDDM for the next boot without starting it now.

## Manual build

From the repository root on Arch, install the build and runtime dependencies. Rust provides Cargo. The PipeWire bindings need the PipeWire headers and libclang from `clang`.

```sh
sudo pacman -S --needed git base-devel rust pkgconf clang wayland libxkbcommon \
  fontconfig freetype2 expat vulkan-icd-loader libpulse pipewire pam systemd dbus util-linux
cargo install --locked --root "$HOME/.cargo" --path .
install -Dm644 dist/kanade.png ~/.local/share/icons/hicolor/256x256/apps/kanade.png
```

Install your compositor and GPU driver separately. On Arch, use `vulkan-intel` for Intel or `vulkan-radeon` for AMD. For Umbriel, follow the [autostart instructions](Umbriel.md). For a running niri session managed by systemd, install the [user unit](../../dist/kanade.service) and start it.

```sh
install -Dm644 dist/kanade.service ~/.config/systemd/user/kanade.service
systemctl --user daemon-reload
systemctl --user enable --now kanade.service
```

## Check your session

```sh
kanade doctor
kanade settings
```

`kanade doctor` checks the renderer, notification server, helper programs and layer rules. For [wallpapers](Wallpapers.md), install `awww` and add `matugen` for wallpaper colors. Clipboard restore needs `wl-clipboard`. See [Capture](Capture.md) for recording tools and encoders.

On niri, apply only the rules you want. Each command edits your niri config.

| Command | Effect |
| --- | --- |
| `kanade niri-config rules apply overview-backdrop` | Keep the wallpaper visible in the overview. |
| `kanade niri-config rules apply blur-xray` | Blur the windows behind Kanade when using the Blur finish. |
| `kanade niri-config rules apply screencast-banners` | Cover notification banners with black rectangles in screencasts. Privacy dots stay visible. |

## Recover a failed niri service

If Kanade repeatedly crashes while locked, niri can stay on a red screen. Switch to another TTY with **Ctrl+Alt+F3** and inspect the log.

```sh
journalctl --user -u kanade.service -b
```

After fixing the cause, clear the restart limit and bring the lock screen back.

```sh
systemctl --user reset-failed kanade.service
systemctl --user restart kanade.service
```

## Update or uninstall

`kanade update` builds `main`, refreshes the user unit and restarts it if active. Run the installer again for package changes. Keep your own edits outside the installer's checkout, which it resets on update. Use `systemctl --user edit kanade.service` for unit overrides.

Before uninstalling, replace any keybindings that call Kanade, especially your lock shortcut.

```sh
curl -fsSL https://raw.githubusercontent.com/LazyGreed/kanade/main/scripts/install | sh -s -- --uninstall
```

The uninstaller removes the binary, completions, unit, icon and installer checkout. It uses `sudo` to remove Kanade's SDDM files. It leaves packages, user configs, unit backups and the display manager selection in place.
