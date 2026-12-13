# Packaging Kanade

Build both binaries from the repository root with the [system dependencies](../docs/wiki/Installation.md#manual-build) installed.

```sh
cargo build --release --locked --workspace --bins
```

`target/release/kanade` runs the desktop shell. `target/release/kanade-install` launches the interactive installer. In a checkout the script sits outside the packaged layout, so pass its absolute path.

```sh
target/release/kanade-install --script "$PWD/scripts/install"
```

## Package layout

Keep `bin/kanade-install` and [`share/kanade/install.sh`](../scripts/install) under the same prefix. The installer resolves the script relative to its executable and ignores the working directory.

- The [Arch recipe](aur/PKGBUILD) builds the Git tag matching `pkgver` and installs both binaries under `/usr/bin`.
- The [Nix package](nix/kanade.nix) builds the checkout. Run `nix build` from the repository root using the [flake](../flake.nix).

## Run the packaged shell on niri

Both packages include the [systemd user unit](../dist/kanade.service) for [niri](../docs/wiki/Niri.md#startup). It starts `%h/.cargo/bin/kanade` by default. If you previously used Cargo, that can start an older copy even after a package upgrade.

Run `systemctl --user edit kanade.service`. Clear the inherited `ExecStart` first, then give the absolute path to the packaged binary. On Arch, use the following override.

```ini
[Service]
ExecStart=
ExecStart=/usr/bin/kanade
```

Neither package enables the unit. Check the override, then enable the service for your next `niri-session` login.

```sh
systemctl --user cat kanade.service
systemctl --user enable kanade.service
```

Enabling the unit leaves the current session alone. **Never stop or restart Kanade while locked.** If `niri.service` is active and your session is unlocked, run `systemctl --user restart kanade.service` to switch to the packaged binary now. This also starts an inactive unit.

If you started Kanade directly, avoid launching a second copy. Remove any `spawn-at-startup "kanade"` entry and wait until your next `niri-session` login. Check `systemctl --user status kanade.service` inside niri.

## Release archives

For a `v*` tag, the [release workflow](../.github/workflows/release.yml) checks the version against `Cargo.toml`, builds on Arch and publishes `SHA256SUMS` and two x86_64 Linux archives.

- The shell archive includes the unit, icon and license files.
- Extract the entire installer archive. Moving just the binary breaks its relative path to the script.
