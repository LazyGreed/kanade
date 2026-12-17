# Launcher

Type an app name, a setting, a system action, or a calculation. After two characters, Launcher also searches recent and local files. Each file shows its folder. Literal names rank ahead of initials. For example, `report` ranks ahead of `Report.pdf`, then `Reporting.pdf`, when you search for `report`. A file found in both lists appears once. When match quality and learned preferences tie, opening a result takes priority over running a command.

With an empty search, **Shortcuts** offers Controls, Files, Appearance and Displays when enabled. Items already in Recents appear only there. The Files shortcut opens Files without listing filenames in the empty search.

**Close match** marks spelling suggestions below literal and related results. Try `apps:fierfox` for Firefox, `files:repotr.pdf` for Report.pdf or `actions:prviate` for New Private Window. A correction needs the same first character and at least four letters or digits. It allows one edit, or two from eight characters. Digits stay literal.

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

## Local assistant

Type `ask: quiet time then dim the screen` to preview Toggle Do Not Disturb followed by Brightness Down. Press **Enter** to inspect the numbered steps, then **Enter** on **Confirm** to run them. **Esc** cancels. Toggles reverse the current setting.

Use one to four actions from the chain list below, separated by `then` (128 bytes total after the prefix). Try `prevent sleep`, `warm the screen` or `turn sound down`. An unknown or disabled step blocks the whole preview. No web search or shell runs. Optional [local word vectors](#local-word-vectors) can suggest an action when every word is known and one label ranks first. Check the suggested commands before confirming.

## Action chains

Type `chain: dnd + dimmer` and press **Enter** to review both steps. Check the numbered list, then press **Enter** on **Confirm** to run them in order. **Esc** cancels before dispatch. A disabled step, refusal or missing confirmation stops the chain. Earlier steps stay in effect. Check the current state before retrying a toggle.

Use two to four enabled commands separated by `+`, with at most 128 bytes after the prefix. The allowed commands are `dnd`, `caffeine`, `night light`, `volume up`, `volume down`, `brightness up` and `brightness down`. The first three toggle their setting. Full command titles and exact aliases such as `dimmer` also work. Chains require Launcher commands. No shell, quicklinks, clipboard operations or session actions run in a chain.

## Offline intent search

Try `apps: browse the web`, `settings: second screen` or `actions: quiet time`. Related results rank below literal matches and above typos. Intent matching stays on the device and never searches clipboard history. Use a prefix to keep unmatched queries out of browser suggestions.

Optionally set `KANADE_LAUNCHER_EXAMPLES` in Kanade’s environment before startup. For example, `browser=look things up;terminal=open my console;dnd=meeting time` adds three local examples. Use lowercase words. Each intent ranks by its nearest example with at least two thirds of the distinct words shared across the two phrases. The launcher reads up to 64 examples of 128 bytes each and ignores the entire value above 8192 bytes. No model download is needed.

Supported labels are `browser`, `terminal`, `mail`, `displays`, `appearance`, `health`, `dnd`, `caffeine`, `night light`, `dimmer` and `quieter`. Examples only rank existing results. They cannot define commands or chain steps.

### Local word vectors

To match words that share no spelling, point `KANADE_LAUNCHER_VECTORS` at an absolute path before starting Kanade. Try this in a shell, then search for `apps: voyage` with a browser installed.

```sh
export KANADE_LAUNCHER_VECTORS="$(mktemp /tmp/kanade-vectors.XXXXXX)"
printf '%s\n' 'browser 1 0' 'terminal 0 1' 'voyage 0.98 0.02' > "$KANADE_LAUNCHER_VECTORS"
kanade
```

Use a regular UTF-8 file up to 2 MiB with no header or symlink. Each row contains a unique lowercase word followed by 2 to 300 finite numbers separated by whitespace. Use the same dimension throughout and avoid zero vectors. Include the label words as anchors (both `night` and `light` for `night light`). Kanade averages normalized vectors for known query words and compares the direction with each label. A cosine similarity of at least 0.8 ranks below phrase and example matches.

Kanade reads the file once in the background on first use. Search again after loading or restart Kanade to pick up edits. Missing or malformed files leave ordinary search intact. Kanade downloads nothing and vectors can only rank existing results.

## Files

When Files is enabled, opening Launcher refreshes the [Files](Files.md) recent list and checks `~/Documents`, `~/Desktop`, and `~/Downloads` in the background. The local scan checks up to 256 directory entries per folder. It skips hidden files, symbolic links, and subfolders. File contents stay unread. Combined searches return up to 64 matching files. Combine words from a folder and filename with `files:documents budget`.

## Keyboard and review

Use **Up** and **Down** or **Shift+Tab** and **Tab** to move. Press **Enter** to choose a result or **Ctrl+1** through **Ctrl+9** to choose by position. **Ctrl+K** shows actions such as **Copy path**. **Esc** closes the actions.

Rows marked **Review** show a confirmation before running a command, following a quicklink, or opening a browser search. Check the action, then press **Enter** to confirm or **Esc** to cancel. Session actions such as `sleep` and `restart` require a complete name. Type `?` to browse ordinary enabled commands.

Type `~` for Files, `>` for Clipboard, `@` for Wallpapers, or `:` for Emoji. `kanade dmenu` searches only the choices it receives.
