# Workspace overview

Run `kanade strip open`. The overview groups workspaces by monitor, with the focused monitor first. One or two workspaces use the full width. With three or more, the overview shows two workspaces per row, ordered left to right. Each thumbnail shows the column widths and stacked windows reported by the compositor. Floating windows have a separate row. The frame estimates which columns are visible on the active workspace.

The overview, dock and Window controls can show live window contents, including windows on other workspaces. The Window header shows the focused window. The ⅓, ½ and ⅔ buttons crop the same frame to illustrate each column width. Apps may reflow their contents when resized. Anyone looking at your screen may see those contents and titles. Kanade refreshes thumbnails one window at a time and keeps them in memory. Focused windows, keyboard selections, dragged windows and their target tiles get priority. Older requests still get a turn. More windows or a slow capture can increase the time between updates. Closing the overview or Window controls cancels that view’s pending requests and discards its frames. A dock preview can still request its own frames. Kanade clears previews when monitors change or the session starts locking. A missing or blocked preview leaves the app icon and title where space allows. Kanade waits before retrying a failed capture.

On Niri, Kanade starts a short window cast and reads one frame through PipeWire and GStreamer. This needs Niri’s ScreenCast service, `gst-launch-1.0`, the PipeWire and GL plugins, and working EGL support. Previews are suppressed during other casts reported by Niri. On Umbriel, Kanade uses `grim -T` when the window ID matches a foreign toplevel handle. Neither path copies a screenshot to your clipboard or crops the visible desktop.

Click a window to focus it, or use the arrow keys and press Enter. If the selection is hidden, the first arrow key or Enter reveals it. A pinned overview stays open after selection.

Type part of a window title or app ID to filter the overview regardless of case. Press Enter to focus a match. While filtering, you can’t drag windows or use workspace actions. Escape clears the filter, then a second Escape closes the overview.

Use **−** and **+** or press `-` and `+` (or `=`) to change thumbnail size from 60% to 180% in steps of 20 percentage points. You can also scroll over the zoom controls. Scroll up to zoom in or down to zoom out. Click the percentage or press `0` to reset to 100%.

## Move a window with the keyboard

Clear any filter, select a window with the arrow keys and press Ctrl+M to open the workspace picker. If the selection was hidden, press Ctrl+M again after it appears. Use Up or Down to preview the window on another workspace. Press Enter to move it. The compositor chooses its position. Escape or Ctrl+M cancels the move. Umbriel can move only the focused window.

## Empty workspaces

On Niri, select **Focus empty workspace** to switch to that workspace. On Umbriel, choose **Move focused window here** to move the focused window without following it. This action appears only when Kanade can identify the window. Both controls accept a click or the arrow keys and Enter. You can also drag a window to an empty workspace.

## Reorder workspaces

Choose **Up** or **Down** in a workspace header to move it one position on its monitor. You can also move the keyboard ring to a header control with the arrow keys and press Enter. The overview stays open and follows the compositor’s order.

Niri can move any workspace by ID. Umbriel offers these controls only for the focused workspace. **Down** disappears when the next workspace is the automatic empty one at the end of the monitor’s list. You can still drag a window there or focus that empty workspace and move it **Up**. Kanade rechecks focus and the adjacent workspace before sending the action. If focus changes between that check and the action, Umbriel can move the newly focused workspace.

## Move a window

Drag a tiled or floating window onto another workspace, including an empty one. A copy of the thumbnail snaps to the destination. Release when **Move here** appears above the workspace. The compositor chooses the final position. The overview stays open and requests the move without following focus. To cancel a drag, press Escape before releasing. Scrolling the list or changing zoom also cancels the drag.

On the same workspace, drag a tiled window over another tile and check the workspace heading before releasing. The line marks the insertion edge. A horizontal line shows a move within a stack. A vertical line shows where the column will land. The preview shows every window moving with that column, in stack order.

- **Move window here** moves one window up or down one position in its stack. Aim for the immediate neighbor.
- **Move column here** moves the entire column, including any stacked windows, to the target column’s position. On Umbriel, move one column at a time.

Floating windows can move between workspaces but have no tile position.

### Niri

For a move between workspaces, Kanade sends the window ID and workspace ID to Niri. It discards a drop if the source window has moved or disappeared, the destination is gone, or the event stream has reconnected. The thumbnails follow compositor updates. Kanade does not retry an unconfirmed move.

Rearranging tiles on the same workspace can focus the dragged window first. Kanade checks focus and both tile positions again before moving. A canceled move can leave focus on that window.

### Umbriel

Only the focused window can move between workspaces or rearrange tiles. Click a different window to focus it first, then reopen the overview if it closed. Kanade never changes focus to complete a drag.

While the overview has keyboard focus, Umbriel still marks one window as focused on the source workspace. On release, Kanade asks Umbriel to confirm both workspaces and the focused window. If it cannot confirm them, it cancels the move. Umbriel’s move command acts on whichever window has focus when the command runs. If focus changes after the last check, Umbriel can move the newly focused window.

## Close a window

Drag the thumbnail to **Drop here to close window** beside the zoom controls. Release inside the target when it reads **Release to close window**. This immediately requests a close without a confirmation from Kanade. To cancel, press Escape before releasing.

Both compositors can close an unfocused window by ID. Kanade checks that the window still belongs to its original workspace. On Umbriel the target appears only if Kanade finds a matching compositor executable on `PATH` and its `umbriel msg --help` advertises `window-close [<window-id>]`.
