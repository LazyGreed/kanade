# Widget packs

A local widget is one UTF-8 TOML file. Kanade renders its text and optional progress on the Desk. It never executes the file or follows commands in it.

## Install a widget

Enable the `live` and `desk` modules. From the repository root, copy the example into your configuration directory.

```sh
dir="${XDG_CONFIG_HOME:-$HOME/.config}/kanade/widgets"
mkdir -p "$dir"
cp examples/widgets/storage.toml "$dir/"
```

Restart Kanade once after creating the folder. Its presence at startup enables the watcher. Edit `storage.toml` and save to see the change. Kanade waits for filesystem events between edits. Delete a file to remove its widget. Removing or moving the folder stops the watcher until the next start.

## Version 1

```toml
version = 1
text = "Archive storage"
value = "42 of 100 GiB"
percent = 42
```

Use `version = 1` and a nonempty `text` string. The optional `value` is a string and `percent` is an integer from 0 through 100. Text and value each occupy one line, shortened to 48 and 24 characters. Unknown fields invalidate the file.

To publish from another program, write a temporary file without a `.toml` suffix in the same directory and rename it over the old file. A malformed or oversized edit keeps the last valid version for that filename in memory. A new invalid file stays hidden.

Keep up to three visible `*.toml` files of at most 8 KiB each. Kanade skips hidden files, symlinks and subdirectories. A scan over three matching names or 64 total directory entries keeps the previous snapshot. [Plugin widgets](Plugins.md) take priority in the three Desk slots. Local files fill the remaining slots in filename order and stay available when a plugin widget expires.
