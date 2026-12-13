# Packaging Kanade

Build both binaries from the repository root with the [system dependencies](../docs/wiki/Installation.md#manual-build) installed.

```sh
cargo build --release --locked --workspace --bins
```

`target/release/kanade` runs the shell. `target/release/kanade-install` runs the interactive installer. To try the installer from a checkout, point it at the script explicitly.

```sh
target/release/kanade-install --script "$PWD/scripts/install"
```

## Package layout

Keep `bin/kanade-install` and [`share/kanade/install.sh`](../scripts/install) under the same prefix. The installer resolves the script relative to its executable and ignores the working directory.

- The [Arch recipe](aur/PKGBUILD) builds the Git tag matching `pkgver` and installs both binaries under `/usr/bin`.
- The [Nix package](nix/kanade.nix) builds the checkout. Run `nix build` from the repository root using the [flake](../flake.nix).

Both packages include the [systemd user unit](../dist/kanade.service). Its `ExecStart` points to `%h/.cargo/bin/kanade`. For a system package, set `ExecStart` to the packaged binary in a user override. Clear the old command first. For Arch, run `systemctl --user edit kanade.service` and enter the following lines.

```ini
[Service]
ExecStart=
ExecStart=/usr/bin/kanade
```

## Release archives

On a `v*` tag, the [release workflow](../.github/workflows/release.yml) checks the tag against `Cargo.toml`, builds on Arch and publishes two x86_64 Linux archives plus `SHA256SUMS`. The shell archive contains the unit, icon and license files. The installer archive contains the installer and its script. Extract the whole installer archive to preserve the layout.
