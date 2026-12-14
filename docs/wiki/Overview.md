# Workspace overview

The overview groups workspaces by monitor, with the focused monitor first. Each thumbnail shows the column widths and stacked windows reported by the compositor. Floating windows have a separate row. The frame estimates which columns are visible on the active workspace.

The overview and dock can show live window contents, including windows on other workspaces. Anyone looking at your screen may see those contents and titles. Kanade requests frames while previews are in use and keeps thumbnails in memory. It stops showing previews when Kanade starts locking the session. A missing or blocked preview leaves the app icon and title where space allows.

On Niri, Kanade starts a short window cast and reads one frame through PipeWire and GStreamer. This needs Niri’s ScreenCast service, `gst-launch-1.0`, the PipeWire and GL plugins, and working EGL support. Previews are suppressed during other casts reported by Niri. On Umbriel, Kanade uses `grim -T` when the window ID matches a foreign toplevel handle. Neither path copies a screenshot to your clipboard or crops the visible desktop.

Click a window to focus it, or use the arrow keys and press Enter. The first key reveals the selection if it is hidden. Escape closes the overview. A pinned overview stays open after selection.

## Reorder workspaces

Choose **Up** or **Down** in a workspace header to move it one position on its monitor. You can also move the keyboard ring to a header control with the arrow keys and press Enter. The overview stays open and follows the compositor’s order.

Niri can move any workspace by ID. Umbriel offers these controls only for the focused workspace. **Down** disappears when the next workspace is the automatic empty one at the end of the monitor’s list. You can still drag a window there or focus that empty workspace and move it **Up**. Kanade rechecks focus and the adjacent workspace before sending the action. If focus changes between that check and the action, Umbriel can move the newly focused workspace.

## Move a window

Drag a tiled or floating window onto another workspace, including an empty one. Release when **Move here** appears on the desired row. The overview stays open and requests the move without following focus. To cancel, return to the original row or release between rows. Scrolling cancels the drag. Scroll to the desired row before starting a new drag.

### Niri

Kanade sends the window ID and workspace ID to Niri. It discards a drop if the source window has moved or disappeared, the destination is gone, or the event stream has reconnected. The thumbnails follow compositor updates. Kanade does not retry an unconfirmed move.

### Umbriel

Only the focused window can be dragged. Click a different window to focus it first, then reopen the overview if it closed. Kanade never changes focus to complete a drag.

While the overview has keyboard focus, Umbriel still marks one window as focused on the source workspace. On release, Kanade asks Umbriel to confirm both workspaces and the focused window. If it cannot confirm them, it cancels the move. Umbriel’s move command acts on whichever window has focus when the command runs. If focus changes after the last check, Umbriel can move the newly focused window.
