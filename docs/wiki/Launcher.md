# Launcher

Type an app name, a setting, a system action, or a calculation. After two characters, Launcher also searches recent and local files. Each file shows its folder. Literal names rank ahead of initials. For example, `report` ranks ahead of `Report.pdf`, then `Reporting.pdf`, when you search for `report`. A file found in both lists appears once. When match quality and learned preferences tie, opening a result takes priority over running a command.

| Search | What appears | Enter |
| --- | --- | --- |
| `apps:fire` | Matching apps only | Launch the app |
| `windows:notes` | Open windows matching the title or app | Focus the window |
| `actions:new` | Enabled app actions and commands | Run the action or review the command |
| `calc: 6*7` | `42` | Copy the result |
| `units: 80 Mbps to MB/s` | `10 MB/s` | Copy the result |
| `settings:` | Settings pages | Open the page |
| `settings:scale` | Matching pages and settings | Open the relevant page |
| `= 5 km to m` | Calculator result | Copy the result |
| `?night light` | Enabled commands | Review the command |
| `files:` or `recent:` | Recent files, newest first | Open in the default app |
| `recent:report` | Matching recent files only | Open in the default app |
| `files:qbr` | Recent and local files such as `QBR.pdf` and `Quarterly Budget Report.pdf` | Open in the default app |
| `clip:invoice` | Matching clipboard entries | Restore the full entry to the clipboard |
| `clip:image png` | PNG images from clipboard history | Restore the image to the clipboard |

Press Ctrl+S to cycle through `apps:`, `files:`, `windows:`, `actions:`, `calc:` and `units:` while keeping your search text.

Conversions work offline. Try `units: 32 °F` to see Celsius and kelvin, or `units: 2*3 kWh to kJ` to convert an expression. Case matters for bits (`b`) and bytes (`B`). Converting power to energy requires a duration, so `units: 1 kW to kWh` returns no result.

These prefixes keep the search local even when nothing matches. Clipboard history appears only after a search term follows `clip:`. To paste a restored entry, return to the destination app and press its paste shortcut.

## Files

When Files is enabled, opening Launcher refreshes the [Files](Files.md) recent list and checks `~/Documents`, `~/Desktop`, and `~/Downloads` in the background. The local scan checks up to 256 directory entries per folder. It skips hidden files, symbolic links, and subfolders. File contents stay unread. Combined searches return up to 64 matching files. Combine words from a folder and filename with `files:documents budget`.

## Keyboard and review

Use **Up** and **Down** or **Shift+Tab** and **Tab** to move. Press **Enter** to choose a result or **Ctrl+1** through **Ctrl+9** to choose by position. **Ctrl+K** shows actions such as **Copy path**. **Esc** closes the actions.

Rows marked **Review** show a confirmation before running a command, following a quicklink, or opening a browser search. Check the action, then press **Enter** to confirm or **Esc** to cancel. Session actions such as `sleep` and `restart` require a complete name. Type `?` to browse ordinary enabled commands.

Type `~` for Files, `>` for Clipboard, `@` for Wallpapers, or `:` for Emoji. `kanade dmenu` searches only the choices it receives.
