# Clipboard

Run `kanade clipboard open`. Type to search the full text of a copy. Every word must match, in any order and regardless of case. For pictures, search by kind, such as `image png`. A thumbnail appears when a preview is available.

Use Up and Down to select a row, Page Up and Page Down to move through longer lists, or Home and End to jump to either end. Left and Right choose copy, pin, collection or delete. Tab and Shift+Tab move through actions across rows. Press Enter to activate the selected action. Restoring text or an image requires `wl-copy`. On success, Clipboard closes and the Island shows **Copied to clipboard** for two seconds. There is no Undo. Deleting a row leaves the current system clipboard alone.

Click a thumbnail or press Ctrl+I on an image for a larger preview. Enter copies the original. Click **Collection** or press Ctrl+G to organize the original image. Backspace or Ctrl+I returns to the list. Escape closes the clipboard.

## Clipboard Studio

On a PNG row, press Ctrl+T to preview a 90° clockwise rotation. Click a button or use Left and Right, Tab or Shift+Tab to choose **Original**, **Rotate 90°**, **Mirror** (horizontal flip) or **Grayscale**. Each starts from the original. Enter copies the selected result once it’s ready. Backspace or Ctrl+T returns to your search.

Edits run locally in memory. They produce an 8-bit RGBA PNG without source metadata or hidden colors in fully transparent pixels. Editing supports still PNGs up to 8,388,608 pixels and 8,192 pixels per side. Results must fit the 16 MiB entry limit. Other formats keep the original preview and copy actions. The original pin and collection stay unchanged. Copied results can enter history, and text exclusions do not inspect pixels.

Click the text icon on a row or press Ctrl+T to preview **Trim**. Choose a button or use Left and Right (Shift+Tab and Tab) to cycle through transformations. Each starts from the original text.

- **Trim** removes whitespace at both ends.
- **Uppercase** and **Lowercase** use Unicode case conversion.
- **Single line** trims the ends and replaces each run of whitespace with one space.

The preview shows the beginning of the result. Press Enter or click **Copy** to copy the full result. Backspace, Ctrl+T or **Back** returns to your search. Empty, oversized and excluded results cannot be copied.

The original entry and its pin stay unchanged. The copied text goes through normal history capture, including duplicate handling, exclusions and eviction limits.

## Organize pins

Press Ctrl+P to pin or unpin a row. Click the folder or press Ctrl+G to edit its collection. Type a name (up to 60 UTF-8 bytes) and press Enter to save and pin the entry. Use the same name for other entries to group them. Each pin can belong to one collection. Save a blank name to keep the pin without a collection. Ctrl+G cancels the edit. Unpinning removes the membership.

Click **Pins only** or **All entries**, or press Ctrl+F, to switch views without losing your query.

**Collections** shows the number of named collections. Click it or press Ctrl+N to cycle through them and back to all pins. Each name shows its total pin count, even while you search.

Search words can match a collection name and the copy together. For example, `work png` finds PNG images in a collection called Work. Collection names share the unencrypted pin file. Keep sensitive details out of names. Older versions of Kanade cannot load pins while the file contains collection names.

Pins stay first and survive `kanade clipboard clear` and restarts. Delete a pin to forget it, or unpin it to keep it in memory until cleared or evicted. History holds up to 50 entries and 64 MiB, with a 16 MiB limit per entry. Up to 20 pins totaling 16 MiB can be saved. Kanade stores them unencrypted in the owner-only file `$XDG_STATE_HOME/kanade/clipboard-pins` (normally `~/.local/state/kanade/clipboard-pins`). Images larger than 64 KiB spill out of RAM into private owner-only (`0600`) files under `$XDG_RUNTIME_DIR/kanade/clipboard/` and are swept on eviction, clear, or restart.

## Exclude sensitive text

In a file such as `~/.config/kanade/clipboard.toml`, use recognizable labels that appear in sensitive copies. Keep actual secrets out of configuration files.

```toml
[clipboard]
exclude = "authorization: bearer, api_key=, confidential"
```

Kanade trims whitespace around each comma-separated literal and ignores case. A match anywhere in the text excludes the entire copy. Kanade does not scan images. It rejects concealed offers marked with `x-kde-passwordManagerHint`, `application/x-nspasteboard-concealed-type`, or `application/x-keepassxc-secret` before reading them, even without exclusions.

An empty item, as in `private,,secret`, invalidates the entire `exclude` setting. At startup, that setting provides no exclusion rule. A failed reload keeps the previous rules.

Reloading removes matches from history, including pins. At startup, Kanade skips matching saved pins. Their bytes may remain on disk until the next pin change rewrites the file. Exclusions leave the system clipboard available for pasting.
