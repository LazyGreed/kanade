# Community themes and widgets

## Marketplace in Settings

Open **Settings → Marketplace** and type in the page’s search field. Each word must match the section name, ID, kind or description. Try `bundled widget` or `installed theme`. Choose **Refresh** after changing files or using the CLI.

- **Preview** opens a static Island for a bundled or installed theme or widget pack. Packs also show their Desk widgets. Missing appearance settings use your current preferences. **Close preview** dismisses the sample. Only **Apply** changes preferences or shows live widgets.
- **Inspect** shows validated TOML below an entry. **Install** saves a bundled copy without applying it. To save another local file, choose **Install from file**, enter a new ID and an absolute TOML path, then choose **Install file**.
- **Apply** uses the copy in the selected section. Themes write preferences to Settings. Widgets need a running shell and space on the Desk. A pack can do both. **Remove** asks for confirmation and deletes only the installed copy. Applied preferences and active widgets remain.
- **Enabled plugins** lists local manifests. **Inspect** shows the declared output and producer source. **Disable** asks for confirmation before removing the enabled copy. The page never starts a producer or downloads content.

### Add a local screenshot

**Preview** can show your own screenshot above the sample. For the bundled Dusk theme, copy a screenshot from the current directory and reopen the preview.

```sh
previews="${XDG_STATE_HOME:-$HOME/.local/state}/kanade/marketplace-previews"
install -d -m 700 "$previews"
install -m 600 screenshot.png "$previews/bundled-dusk.png"
```

Use `bundled-<id>.png` or `installed-<id>.png` for a theme or widget pack. For example, an installed copy of Study uses `installed-study.png`. Screenshots stay separate from catalog files. Remove the image yourself when you retire or reuse an ID.

Use a static RGB or RGBA PNG up to 8 MiB, 4096 pixels per side and 8,388,608 pixels total. Keep the directory and file private and avoid symbolic links. If the screenshot is missing or rejected, Preview still shows the sample.

## Browse the offline catalog

The catalog ships with Kanade. Listing, searching and inspecting work without a network connection or a running shell.

```sh
kanade community catalog
kanade community catalog search widget meeting
kanade community catalog inspect reading
```

`catalog list` also lists all entries. Search matches every word anywhere in the ID, kind or description, ignoring ASCII case. Use the exact ID for inspection and import. The themes are `dusk` and `paper`, the widgets are `reading` and `break`, and the [widget packs](Widget-Packs.md) are `study` and `meeting`.

`kanade community catalog import reading` shows the bundled widget for 15 minutes. `apply` is an alias for `import`. The same module requirements and Settings changes apply as for local files. Inspection prints the full validated TOML, so review it before sharing.

## Save a catalog entry for later

`install` saves a private copy of a bundled entry. Use `install-file <id> <file>` for a local theme, widget or pack. Neither command applies settings, shows widgets or runs a plugin. For example, from the repository root, save two entries and inspect the local copy.

```sh
kanade community catalog install reading
kanade community catalog install-file my-dusk examples/community/dusk.toml
kanade community catalog installed
kanade community catalog inspect-installed my-dusk
```

`installed` lists saved IDs and kinds. Run `kanade community catalog apply-installed my-dusk` to apply the saved theme. `kanade community catalog uninstall my-dusk` removes only the saved copy and leaves applied settings intact. Uninstall an existing ID before replacing it.

## Use a local file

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

## Theme Studio

Open **Settings → Appearance → Theme Studio**. Choose **New theme** to copy your current global visual preferences, or enter a local file path and choose **Import theme**. Studio leaves application overrides out of new themes and refuses files containing `appearance.app_overrides`. Imported drafts keep only the preferences in the file and the edits you make.

Pick swatches or type `#RRGGBB` to preview changes. Editing the accent switches a named profile to Custom and keeps its finish and corners. A scheduled profile can still override that accent. The contrast readout checks text against the surface and the gradient endpoint. Aim for at least 4.5:1 on both. Kanade can adjust the preview text for readability. The file keeps your chosen colors.

- **Export** writes a named theme to a new file and leaves the draft open. Enter a name of up to 80 characters and a path in an existing directory outside Kanade’s configuration. Export never replaces an existing file.
- **Apply** saves the draft preferences to Settings as one undoable change.
- **Cancel** or **Esc** discards the draft. The source file and any exported copy stay untouched.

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
