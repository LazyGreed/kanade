# Island

Hover over a detached activity dot to see its status and a suggested next step. A paused timer shows the time left and suggests resuming it when that control is available. Timers and media without a matching control show **Show timer** or **Show media**. Click the dot to bring that activity into the Island. Selecting it leaves playback, timers and recordings unchanged. Hover over the Island to see the selected activity’s Peek and available controls.

Hover over `+N` to see how many activities are hidden. Click it repeatedly to cycle through hidden activities. Dots and `+N` work even with wheel shortcuts off.

Drag a detached dot or `+N` left for the next activity or right for the previous one. The preview shows its type and position. Release to select it, or drag back to cancel. This works with wheel shortcuts off.

Scroll down over the Island to move forward through ongoing activities and media on that monitor, or up to go back. Right-click to pin a Peek while you browse.

A critical alert can interrupt the selection. When it clears, the Island returns to your choice if that activity is still running. If the selected activity ends, the next one takes its place. An open Surface keeps its own scrolling behavior.

While a critical alert is active, lower-priority activities cannot automatically open a Surface over it. You can still open a Surface yourself.

Compact media keeps the same width when you pause, resume, or change tracks. In a split Island, this keeps the boundary between the two click targets in place. Long titles are shortened to fit.

## Activity priority

In [Settings](Settings.md#arrange-island-activities), drag **Media** above **Timer** to give music priority while a timer runs. Alerts can still interrupt. Choose **Automatic** to restore the default order.

## Layout

Set `layout` in the `[island]` section of your [configuration](Configuration.md).

```toml
[island]
layout = "auto"
wheel = true
priorities = ["media", "timer"]

[output."eDP-1"]
island.layout = "compact"
```

Replace `eDP-1` with your connector name. This example keeps the automatic layout on other monitors. The priority list applies to all monitors. Set `priorities = []` under `[island]` for automatic priority.

| Layout | What you see |
| --- | --- |
| `auto` (default) | The Island splits when a second activity is available. |
| `compact` | One activity in the body, with the others shown as dots. Hover to Peek. |
| `expanded` | Persistent activities show their Peek details without a hover or a keyboard grab. |
| `media` (Expand media) | Show the Peek when media is the primary activity. Otherwise use `auto`. |
| `timers` (Expand timers) | Show the Peek when a running timer is the primary activity. Otherwise use `auto`. |

When media is the only activity, scroll over its [Peek](Media.md) to adjust speaker volume. Scrolling over a volume indicator also adjusts volume. Set `wheel = false` to disable both Island wheel shortcuts.

[Reduced motion](Accessibility.md) skips the spring and segment slide while keeping short content fades.
