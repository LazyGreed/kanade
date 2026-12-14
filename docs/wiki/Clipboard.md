# Clipboard

Run `kanade clipboard open`. Type to search the full text of a copy. Every word must match, in any order and regardless of case. For pictures, search by kind, such as `image png`. A thumbnail appears when a preview is available.

Use Up and Down to select a row. Use Left and Right to choose copy, pin or delete, then press Enter. Restoring text or an image requires `wl-copy`. Deleting a row leaves the current system clipboard alone.

Pins stay first and survive `kanade clipboard clear` and restarts. Delete a pin to forget it, or unpin it to keep it in memory until cleared or evicted. History holds up to 50 entries and 64 MiB, with a 16 MiB limit per entry. Up to 20 pins totaling 16 MiB can be saved. Kanade stores them unencrypted in the owner-only file `$XDG_STATE_HOME/kanade/clipboard-pins` (normally `~/.local/state/kanade/clipboard-pins`).

## Exclude sensitive text

In a file such as `~/.config/kanade/clipboard.toml`, use recognizable labels that appear in sensitive copies. Keep actual secrets out of configuration files.

```toml
[clipboard]
exclude = "authorization: bearer, api_key=, confidential"
```

Kanade trims whitespace around each comma-separated literal and ignores case. A match anywhere in the text excludes the entire copy. Kanade does not scan images. It rejects offers marked with `x-kde-passwordManagerHint` before reading them, even without exclusions.

An empty item, as in `private,,secret`, invalidates the entire `exclude` setting. At startup, that setting provides no exclusion rule. A failed reload keeps the previous rules.

Reloading removes matches from history, including pins. At startup, Kanade skips matching saved pins. Their bytes may remain on disk until the next pin change rewrites the file. Exclusions leave the system clipboard available for pasting.
