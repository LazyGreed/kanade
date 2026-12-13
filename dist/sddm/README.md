# Kanade theme for SDDM

The login screen follows Kanade’s lock screen. See the [SDDM guide](../../docs/wiki/SDDM.md) to install it or check which theme SDDM loads.

## Preview changes

Run the [preview script](../../scripts/sddm-preview) from the repository root. It uses Xvfb or Qt’s offscreen renderer and leaves the running display manager alone.

```sh
scripts/sddm-preview --only qt6-1080
```

Run `scripts/sddm-preview` without arguments for the full set of render and greeter checks. PNGs and logs go to `$XDG_RUNTIME_DIR/sddm-preview` or a private temporary directory. Pass `--out DIR` to choose another directory.

The preview needs Python 3, Xvfb and `qml6`. The greeter checks also use SDDM’s test mode, libX11, libXtst and ImageMagick’s `import`. Install `qml-qt5` for the Qt 5 previews.

## Edit the theme

[Main.qml](kanade/Main.qml) adapts SDDM’s user list, session selection and authentication signals for [Greeter.qml](kanade/Greeter.qml). If the greeter fails to load, Main shows a plain login form. Keep SDDM-specific code in Main so the [preview harness](preview/harness.qml) can supply the same inputs.

[theme.conf](kanade/theme.conf) lists the defaults. [Sanitize.js](kanade/Sanitize.js) validates overrides from `theme.conf.user`. Image paths stay relative to the theme directory, except for the shared backdrop below.

## Installed files

Run `kanade sddm status` to see the active theme and required setup commands. As root, `kanade sddm setup` installs the QML under `/usr/local/share/kanade-sddm/themes/kanade/`. Run `kanade sddm sync` as your desktop user to refresh only `/usr/local/share/kanade-sddm-data/backdrop.png`.

The theme code stays root-owned. Other local users can read the backdrop, so choose an image you’re comfortable showing before login.
