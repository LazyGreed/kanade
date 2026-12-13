# Gestures

## Record a gesture

To open the Launcher by drawing a check mark, run `kanade gesture record check`. Hold the left mouse button on the focused monitor, draw the mark in one stroke and release. Draw it twice more, taking less than eight seconds per stroke.

Add the action to [your config](Configuration.md). If you already have a `[gestures]` table, add just the second line.

```toml
[gestures]
check = "launcher open"
```

Run `kanade gesture list` to check the mapping. Run `kanade gesture` or use a [shortcut](Keyboard.md#gestures), then draw the check mark once. The Launcher opens when you release the button.

Escape, right-click, a second `kanade gesture`, a timeout or locking the session cancels the overlay. You need an unlocked session and at least one recording to use it.

## Change or remove a gesture

- To open the calendar with the same stroke, change the line to `check = "calendar open"`. Only config files accept mappings. Omit the `kanade` prefix. Spaces separate arguments and quotes have no special meaning inside the value.
- Kanade rejects shell commands, `ui` actions, interactive commands such as `dmenu` and `capture color`, commands for a program's own Activity, and logout, reboot or poweroff. For commands triggered by shell events, see [Hooks](Hooks.md).
- Record the same name again to replace its samples. `kanade gesture forget check` removes the samples. Remove the config entry separately.

Kanade stores up to 64 gestures in `$XDG_STATE_HOME/kanade/gestures.toml` (normally `~/.local/state/kanade/gestures.toml`). Use 1 to 32 ASCII letters, digits, hyphens or underscores per name. If Kanade rejects the file, fix the reported error before recording again. It leaves the file intact.

## If you see “No gesture”

Start at the same end of the stroke every time. A clockwise circle and a counterclockwise circle count as different gestures. Horizontal and vertical lines look alike because Kanade rotates the shapes before comparing them.

Draw at least 60 px of stroke and cover at least 24 px horizontally or vertically.

Choose distinct shapes. Kanade requires a score of at least 0.85 and a lead of 0.04 over the next gesture.
