# Icon and cursor themes

To keep the same icons and pointer in light and dark mode, set the installed directory names under `appearance`. For example, if you have Papirus and Bibata installed, use

```toml
[appearance]
sync = true
icon_theme = "Papirus"
cursor_theme = "Bibata-Modern-Classic"
```

Names are case-sensitive. Kanade checks the `icons` directories under `$XDG_DATA_HOME` (normally `~/.local/share`) and `$XDG_DATA_DIRS` (normally `/usr/local/share` and `/usr/share`), plus `~/.icons`. Icon themes need an `index.theme` file. Cursor themes need a `cursors/` directory. A path or missing name leaves that setting unchanged.

Omit either key or set it to `""` to follow the global tone. Dark mode prefers Papirus-Dark and Bibata-Modern-Classic. Light mode prefers Papirus and Bibata-Modern-Ice. Kanade falls back to installed themes and skips a setting if none are available.

[Appearance sync](Appearance.md#app-sync) updates GNOME interface settings, GTK 3 and 4, and existing qt5ct and qt6ct configurations with a palette. Qt cursor support depends on the platform plugin. Restart apps that still show the old theme. Disabling sync restores previous values where the current setting still matches Kanade’s last write.
