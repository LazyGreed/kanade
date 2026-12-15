# Launcher

Type an app name, a setting, or a calculation. After two characters, matching recent files appear alongside other results. The folder under each filename helps distinguish files with the same name.

| Search | What appears | Enter |
| --- | --- | --- |
| `files:` | Recent files, newest first | Open in the default app |
| `files:qbr` | Literal names such as `QBR.pdf` before initial matches such as `Quarterly Budget Report.pdf` | Open in the default app |
| `files:report pdf` | Recent files with both words in the name or folder | Open in the default app |
| `clip:invoice` | Clipboard entries containing “invoice” | Restore the full entry to the clipboard |
| `clip:image png` | PNG images from clipboard history | Restore the image to the clipboard |

Fuzzy matching applies to filenames. You can also combine words from the folder and filename. For example, `files:finance budget` finds `Finance/Quarterly Budget Report.pdf`.

`files:` uses the same recent list as [Files](Files.md). It refreshes in the background when Launcher opens. Files outside that list won’t appear.

Clipboard previews appear only after you type a search term following `clip:`. Ordinary searches and `clip:` alone show no history. Both `clip:` and `files:` keep results local even when there are no matches. To paste a restored entry, return to the destination app and press its paste shortcut.

Use **Up** and **Down** to select a result, **Enter** to activate it, or **Ctrl+1** through **Ctrl+9** to activate a numbered result. **Ctrl+K** shows actions such as **Copy path** for files. **Esc** closes the actions.

The single-character shortcuts still open their dedicated surfaces. Type `~` for Files, `>` for Clipboard, `@` for Wallpapers, or `:` for Emoji. Type `?` to search enabled commands. `kanade dmenu` searches only the choices it receives.
