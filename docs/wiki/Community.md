# Community themes and widgets

Try the [Dusk theme](../../examples/community/dusk.toml) or the [reading widget](../../examples/community/reading.toml) from the repository root. Inspection prints the validated settings without applying them.

```sh
kanade community inspect examples/community/dusk.toml
kanade community inspect examples/community/reading.toml
```

To apply the theme or show the widget, import its local file.

```sh
kanade community import examples/community/dusk.toml
kanade community import examples/community/reading.toml
```

A theme is an [appearance preset](Presets.md). Import writes the listed preferences together to Settings. Review any application overrides before importing. Restart Kanade for font changes.

A widget is a snapshot. Import sends one [plugin v1](Plugins.md) `show` request to the running shell. Enable `live` and `desk` and leave room on the Desk. A duplicate ID or full Desk rejects the request. The reading example expires after 15 minutes. To remove it sooner, run `kanade activity plugin v1 widget remove org.example.reading`.

## Download a file

Replace the example URL with a direct HTTPS link. Save outside the Kanade configuration directory so the shell cannot load a download as a configuration layer.

```sh
kanade community download 'https://example.org/dusk.toml' shared.toml
kanade community inspect shared.toml
```

Only `download` contacts the server. It refuses redirects, URL credentials and fragments, times out after 15 seconds and accepts up to 16 KiB of UTF-8 TOML. It validates the data and writes a new file without comments. Check the source and contents before running `kanade community import shared.toml`. Files cannot provide commands, scripts or automatic updates.

## Export your own

```sh
kanade community export theme 'My colors' colors.toml
kanade community export widget reading.toml org.example.reading 900 'Reading' 'Chapter 3 of 5' 60
```

Export refuses to overwrite files. Theme export includes application overrides, which may identify installed apps. Inspect the file before sharing.

Widget files require `version = 1` and a single `[widget]` table. Choose a unique plugin `id`, an integer lifetime in `seconds` from 1 to 3600 and a `text` label up to 48 characters. Optional fields are `value` (up to 24 characters) and `percent` (integer from 0 to 100). Use `''` for an empty value when exporting progress alone.
