# Island

Scroll over the Island to cycle through ongoing activities and media on that monitor. Scroll down to move forward or up to go back. Click `+N` to show the next hidden activity, even with wheel shortcuts off. Click the selected activity to open its Surface. Right-click to pin a Peek while you browse.

A critical alert can interrupt the selection. When it clears, the Island returns to your choice if that activity is still running. If the selected activity ends, the next one takes its place. An open Surface keeps its own scrolling behavior.

While a critical alert is active, lower-priority activities cannot automatically open a Surface over it. You can still open a Surface yourself.

Compact media keeps the same width when you pause, resume, or change tracks. In a split Island, this keeps the boundary between the two click targets in place. Long titles are shortened to fit.

## Layout

Set `layout` in the `[island]` section of your [configuration](Configuration.md).

```toml
[island]
layout = "auto"
wheel = true
```

| Layout | What you see |
| --- | --- |
| `auto` (default) | The Island splits when a second activity is available. |
| `compact` | One activity in the body, with the others shown as dots. Hover to Peek. |
| `expanded` | Persistent activities show their Peek details without a hover or a keyboard grab. |
| `media` (Expand media) | Show the Peek when media is the primary activity. Otherwise use `auto`. |
| `timers` (Expand timers) | Show the Peek when a running timer is the primary activity. Otherwise use `auto`. |

When media is the only activity, scroll over its [Peek](Media.md) to adjust speaker volume. Scrolling over a volume indicator also adjusts volume. Set `wheel = false` to disable both Island wheel shortcuts.

[Reduced motion](Accessibility.md) skips the spring and segment slide while keeping short content fades.
