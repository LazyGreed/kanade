# Widget packs

Import a [community pack](#community-packs) for temporary widgets and an optional theme. For a persistent Desk display that updates when you save a file, use a [local widget](#local-widgets-with-hot-reload). Both formats use `version = 1`. Only packs use `[[widgets]]` tables.

## Community packs

A pack combines up to three temporary [Desk widgets](Plugins.md) with an optional appearance preset. Try [Study desk](../../examples/community/study.toml) from the repository root. Inspection checks the whole file and prints TOML without applying anything.

```sh
kanade community inspect examples/community/study.toml
```

To import the example, start Kanade with `live` and `desk` enabled and leave two widget slots free. The example sets a dark tone and noise level 4. Those settings persist after the widgets expire.

```sh
kanade community import examples/community/study.toml
```

### Use a bundled pack

Without a checkout, use `kanade community catalog inspect study` and `kanade community catalog import study` for the same pack. Choose one import method to avoid duplicate IDs.

To try a pack without changing your theme, inspect `meeting` first. It shows two passive reminders for 5 and 30 minutes. It cannot hide private windows or stop screen sharing for you.

```sh
kanade community catalog inspect meeting
kanade community catalog import meeting
```

### Make and export a pack

Edit a copy of the example. Keep the file within 16 KiB of UTF-8 TOML. Use `version = 1` and a nonblank, single-line `name` of up to 80 characters. Supply one to three `[[widgets]]` tables. Each takes the same fields as a [community widget](Community.md), with a unique plugin ID. Use whole seconds from 1 to 3600 and a nonempty label of up to 48 characters. Optional fields are `value` (up to 24 characters) and `percent` (an integer from 0 to 100).

Omit `[appearance]` to leave Settings alone. Otherwise list only the [preset preferences](Presets.md) you want to change. Packs reject `app_overrides`, unknown fields and commands. Keep each widget inline in the file. Kanade does not load other files on its behalf.

Export a validated copy without comments by redirecting inspection output. Use a fresh destination outside the config directory. The shell opens the output file before validation, so share it only if the command succeeds.

```sh
kanade community inspect examples/community/study.toml > study-share.toml
```

### If an import stops

A validation error leaves the Desk and Settings untouched. After validation, Kanade sends one `show` request per widget in file order. It stops on the first failure and reports the affected ID and the number confirmed. A missing reply can leave the last request's outcome uncertain. A full Desk or existing ID can cause a refusal.

Kanade writes the theme only after every widget succeeds. If this write fails, the widgets remain. Earlier successful requests also remain after a later refusal. Wait for expiry or remove widgets you created before retrying. For example, remove the first study widget with `kanade activity plugin v1 widget remove org.example.study.book`.

## Local widgets with hot reload

A local widget is one UTF-8 TOML file. Kanade renders its text and optional progress on the Desk. It never executes the file or follows commands in it.

### Install a widget

Enable the `live` and `desk` modules. From the repository root, copy the example into your configuration directory.

```sh
dir="${XDG_CONFIG_HOME:-$HOME/.config}/kanade/widgets"
mkdir -p "$dir"
cp examples/widgets/storage.toml "$dir/"
```

Restart Kanade once after creating the folder. Its presence at startup enables the watcher. Edit `storage.toml` and save to see the change. Kanade waits for filesystem events between edits. Delete a file to remove its widget. Removing or moving the folder stops the watcher until the next start.

### Version 1

```toml
version = 1
text = "Archive storage"
value = "42 of 100 GiB"
percent = 42
```

Use `version = 1` and a nonempty `text` string. The optional `value` is a string and `percent` is an integer from 0 through 100. Text and value each occupy one line, shortened to 48 and 24 characters. Unknown fields invalidate the file.

To publish from another program, write a temporary file without a `.toml` suffix in the same directory and rename it over the old file. A malformed or oversized edit keeps the last valid version for that filename in memory. A new invalid file stays hidden.

Keep up to three visible `*.toml` files of at most 8 KiB each. Kanade skips hidden files, symlinks and subdirectories. A scan over three matching names or 64 total directory entries keeps the previous snapshot. [Plugin widgets](Plugins.md) take priority in the three Desk slots. Local files fill the remaining slots in filename order and stay available when a plugin widget expires.
