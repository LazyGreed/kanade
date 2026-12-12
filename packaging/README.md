# Packaging

- `aur/PKGBUILD`: the AUR package. It builds the release tag from git and installs `kanade`,
  `kanade-install`, and `scripts/install` as `/usr/share/kanade/install.sh`, where the
  installer TUI finds it from `/usr/bin`.
- `nix/kanade.nix`: the Nix package, called by `flake.nix`; it installs the same pieces under
  the store path.
- `.github/workflows/release.yml`: on a `v*` tag it builds both binaries on Arch and publishes
  `kanade-<version>-x86_64-linux.tar.gz`, `kanade-install-<version>-x86_64-linux.tar.gz` (with
  `share/kanade/install.sh`), and `SHA256SUMS`. The shell and the installer are separate
  artifacts; the installer reads `share/kanade/install.sh` under its own prefix, or the path
  given with `--script`, and never searches the working directory.
