# Kanade theme for SDDM

A liquid-glass login screen for SDDM with a sculpted hero clock, floating glass login card, luminous double-ring avatar bezel, integrated password submit button, floating bottom control dock, and a procedural aurora gradient fallback when no wallpaper is set. See the [SDDM guide](../../docs/wiki/SDDM.md) to install it or check which theme SDDM loads.

## Preview changes

From the repository root, run the 1920×1080 Qt 6 preview first. The [preview script](../../scripts/sddm-preview) uses Xvfb or Qt’s offscreen renderer, so you can check layout changes without restarting SDDM.

```sh
scripts/sddm-preview --only qt6-1080
```

Run `scripts/sddm-preview` without arguments for the full set of render and greeter checks. PNGs and logs go to `$XDG_RUNTIME_DIR/sddm-preview` or a private temporary directory. Pass `--out DIR` to choose another directory.

The preview needs Python 3, Xvfb and `qml6`. The greeter checks also use SDDM’s test mode, libX11, libXtst and ImageMagick’s `import`. Install `qml-qt5` for the Qt 5 previews.

## Edit the theme

Edit the layout in [Greeter.qml](kanade/Greeter.qml). Keep SDDM’s user list, session selection and authentication signals in [Main.qml](kanade/Main.qml). The [preview harness](preview/harness.qml) supplies the same inputs.

If SDDM shows a plain login form instead of your changes, check the greeter logs. Main displays that fallback when the theme fails to load.

[theme.conf](kanade/theme.conf) lists the defaults. [Sanitize.js](kanade/Sanitize.js) validates overrides from `theme.conf.user`. Image paths stay relative to the theme directory, except for the shared backdrop below.

## Match the lock screen

1. Run `kanade sddm status` as your desktop user. Follow its setup steps in order. After upgrading Kanade, run `kanade sddm setup` as root if the theme files are stale.
2. As root, edit `/usr/local/share/kanade-sddm/themes/kanade/theme.conf.user`. Keep the file root-owned and mode `0644`. Set these keys in the existing `[General]` section, preserving the `backdrop` line and other settings.

   ```ini
   finish=paper
   tone=light
   ```

3. Run `kanade sddm sync` and `kanade sddm status` as your desktop user. Check that the theme files are current before logging out. The next greeter reads the settings.

Choose `finish=mono`, `finish=paper` or `finish=blur` and `tone=light` or `tone=dark`. Missing or invalid values fall back independently to `mono` and `dark`. Clear any `surface` override to use the matching solid background. Use `clock24=false` for a 12-hour clock.

Setup preserves these choices. Changes to your desktop appearance need the same edit to match. Blur uses the neutral lock palette and translucent fields. The amount of wallpaper blur comes from `sddm.blur` when you sync.

## Installed files

Check `kanade sddm status` for the active theme and setup commands. The two write steps use different accounts.

- As root, `kanade sddm setup` installs the QML under `/usr/local/share/kanade-sddm/themes/kanade/`.
- As your desktop user, `kanade sddm sync` refreshes the backdrop at `/usr/local/share/kanade-sddm-data/backdrop.png`.

The theme code stays root-owned. Other local users can read the backdrop, so choose an image you’re comfortable showing before login.
