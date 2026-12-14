# Workspace overview

The overview groups workspaces by monitor, with the focused monitor first. Each thumbnail shows the column widths and stacked windows reported by the compositor. Floating windows have a separate row. The frame estimates which columns are visible on the active workspace.

Kanade draws the thumbnails from layout information, app icons and titles. It does not request screenshots, start a screencast or read window pixels. Window titles can still be visible to anyone looking at the overview.

Click a window to focus it, or use the arrow keys and press Enter. The first key reveals the selection if it is hidden. Escape closes the overview. A pinned overview stays open after selection.

## Move a window

Drag a tiled or floating window onto another workspace, including an empty one. Release when **Move here** appears on the desired row. The overview stays open and requests the move without following focus. To cancel, return to the original row or release between rows. Scrolling cancels the drag. Scroll to the desired row before starting a new drag.

### Niri

Kanade sends the window ID and workspace ID to Niri. It discards a drop if the source window has moved or disappeared, the destination is gone, or the event stream has reconnected. The thumbnails follow compositor updates. Kanade does not retry an unconfirmed move.

### Umbriel

Only the focused window can be dragged. Click a different window to focus it first, then reopen the overview if it closed. Kanade never changes focus to complete a drag.

While the overview has keyboard focus, Umbriel still marks one window as focused on the source workspace. On release, Kanade asks Umbriel to confirm both workspaces and the focused window. If it cannot confirm them, it cancels the move. Umbriel’s move command acts on whichever window has focus when the command runs. If focus changes after the last check, Umbriel can move the newly focused window.
