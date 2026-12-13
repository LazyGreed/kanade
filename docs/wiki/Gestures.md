# Gestures

## Record a gesture

Run `kanade gesture record check`. On the focused monitor, hold the left mouse button, draw a check mark in one stroke and release. Repeat twice. Finish each stroke within eight seconds.

Add the action to [your config](Configuration.md). If you already have a `[gestures]` table, add just the second line.

```toml
[gestures]
check = "launcher open"
```

Run `kanade gesture list` to check the mapping. Run `kanade gesture` or use a [shortcut](Keyboard.md#gestures), then draw the check mark once. The Launcher opens when you release the button.

Escape, right-click, a second `kanade gesture`, a timeout or locking the session cancels the overlay. You need an unlocked session and at least one recording to use it.

## Change or remove a gesture

- To change the action, edit the mapping. Use a Kanade command without the `kanade` prefix. Spaces separate arguments and quotes have no special meaning inside the value. Only config files accept mappings.
- Kanade rejects shell commands, `ui` actions, interactive commands such as `dmenu` and `capture color`, commands for a program's own Activity, and logout, reboot or poweroff. For commands triggered by shell events, see [Hooks](Hooks.md).
- Record the same name again to replace its samples. `kanade gesture forget check` removes the samples. Remove the config entry separately.

Kanade stores up to 64 gestures in `$XDG_STATE_HOME/kanade/gestures.toml` (normally `~/.local/state/kanade/gestures.toml`). Use 1 to 32 ASCII letters, digits, hyphens or underscores per name. If Kanade rejects the file, fix the reported error before recording again. It leaves the file intact.

## If you see “No gesture”

Use a stroke at least 60 px long that spans at least 24 px horizontally or vertically. Start at the same point on the shape and draw in the same direction each time. Clockwise and counterclockwise circles differ, but the recognizer rotates shapes to compare them, so horizontal and vertical lines look alike.

Choose distinct shapes. Kanade requires a score of at least 0.85 and a lead of 0.04 over the next gesture.
