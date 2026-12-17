# Gestures

## Touchpad swipes and pointer edges

Add the actions you want to [your config](Configuration.md). Merge these lines into any existing `[gestures]` table. No action runs by default, and these names need no recorded strokes.

```toml
[gestures]
swipe-left = "island collapse"
swipe-right = "launcher open"
edge-top = "calendar open"
```

- With the pointer over a Kanade surface, swipe with three fingers and lift. Use `swipe-left`, `swipe-right`, `swipe-up` or `swipe-down`. A slow swipe needs 60 logical pixels along the main axis. A quick flick can trigger the action from 36 pixels. Reversing direction before lifting makes the action harder to trigger. Kanade ignores cancelled swipes and near-diagonals. The compositor must forward Wayland pointer gestures.
- Move the pointer into the outer three logical pixels of a Kanade surface and stay there for half a second. Use `edge-top`, `edge-bottom`, `edge-left` or `edge-right`. Corners and drags do nothing. Move away and back to repeat.

## Switch workspaces

On Umbriel 1.1.0, Niri, Sway or Hyprland, add these mappings under `[gestures]` to switch workspaces on the focused display.

```toml
swipe-up = "workspace next"
swipe-down = "workspace previous"
```

Kanade follows workspace index order, skips gaps and stops at either end. It needs a connected compositor and a single focused workspace with a known display. While you swipe, the destination label follows your fingers. When the compositor reports windows there, the label shows an app ID and the number of other windows, or just a window count. It never shows window titles. Lift to switch or slide back within 36 logical pixels of your starting point to cancel. The label settles after a successful switch and fades away on cancellation. Reduced motion keeps the label still and skips the fade. Umbriel uses `umbriel msg workspace-switch` with the focused output and an index from 1 to 64. These actions work only as gesture mappings. To try the first one, run `kanade gesture trigger swipe-up`.

## Desktop-wide and keyboard bindings

Run `kanade gesture trigger swipe-right` to test the example. Bind that command to a key, swipe or hot edge in your compositor for use outside Kanade surfaces. Any configured name works. If the compositor already handles a swipe, it may withhold it from Kanade.

The command refuses unmapped names, a locked session or an active drawing overlay. It returns when Kanade schedules the action. The same action restrictions apply to all gestures. `kanade gesture list` lists recorded strokes only.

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
