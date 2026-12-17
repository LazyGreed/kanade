# Desk

## Put a clock and notes on the desktop

The Desk module starts with every widget hidden. Kanade calls these widgets faces. They sit behind windows and disappear in the overview. To put a clock and notes on your desktop, add this to your [configuration](Configuration.md).

```toml
[desk]
clock = true
notes = true
clock_corner = "bottom-right"

[output."eDP-1"]
desk.notes = false
```

This hides notes on `eDP-1`. Replace it with your output name or omit the output section to show notes everywhere.

Search Settings for **Desk resources** or set `resources = true` under `[desk]` to show CPU and RAM use as percentages. A dash means a reading is unavailable.

For other faces, turn on the corresponding module and set the key under `[desk]`.

| Key | Module | What appears |
| --- | --- | --- |
| `weather` | `weather` | Current forecast |
| `agenda` | `calendar` | Next event time. Add `agenda_titles = true` for the title. |
| `media` | `media` | Playback controls. Add `media_titles = true` for the track and artist. |

Leave titles off if you share your screen.

## Arrange faces

Drag the vertical bar on the inner edge to move a face. Drag the diagonal grip to resize it. An outline shows the box you’re changing. Guide lines appear when it snaps to an output margin, the center of the screen, or another built-in face’s edge or center. Drag more than eight logical pixels past a guide to pull free.

Release to save the position and size for that output, or press Escape during the drag to cancel. The Desk keeps faces clear of the Island when space allows.

On a built-in face, right-click either grip to hide or restore the background behind that face. Kanade remembers the choice separately for each output in `$XDG_STATE_HOME/kanade/desk-backgrounds.json` (normally `~/.local/state/kanade/desk-backgrounds.json`). Live plugin widgets have no background. Turn on **Edit Desk widgets** in Settings to reveal their move and resize grips. Turn it off after arranging them to let clicks pass through again. Built-in grips remain available.

### Move and layer a selection

With **Edit Desk widgets** on, click the numbered face buttons at the bottom of the output. Each click adds or removes a face. Outlines mark the selection. Drag any selected bar to move the group together. You can also drag the body of a clock, resource display, forecast, agenda or plugin. Use the bar for notes and media so their controls stay usable. Each selected face can snap to guides as the group moves. The group stops when its outer edge reaches a margin. Escape during the drag restores every member. Release saves all positions together under that output’s `desk.place`. A diagonal grip still resizes only its own face.

Click **Undo** or press Z with focus on a grip or toolbar button to reverse a saved move or resize. A group move counts as one change. Each output keeps its last 32 changes until Kanade exits. If another edit has changed a saved placement, Undo skips that change and leaves the newer placement intact.

Select just one face to show four corner handles. Drag one to resize against the opposite corner. With focus on a grip or toolbar button, the arrow keys move the original diagonal grip in 16-pixel steps. Guides show where the edge snaps. Press Enter to save or Escape to undo the resize.

**Front** and **Back** move the selection above or below the other faces, keeping the selected faces in order. Use the numbered buttons to reach a covered face. **Clear** drops the selection. **Grid** snaps the group’s top left or the edge being resized to a 16-pixel grid. Nearby alignment guides take priority. Grid snapping starts off and applies only in edit mode. Kanade remembers grid and layer choices per output in `$XDG_STATE_HOME/kanade/desk-canvas.json` (normally `~/.local/state/kanade/desk-canvas.json`).

With keyboard focus on a grip or toolbar button, use the displayed number keys to toggle faces, Page Up for Front, Page Down for Back, G for Grid and Escape to clear. A note being typed keeps its keys.

To edit plugins on one display, set `desk.edit = true` under its `[output."eDP-1"]` section. Manual placements use the slots `plugin-1` through `plugin-3`.

To place a face by hand, set its top-left position in pixels from the output's top left. Add both `width` and `height` in whole pixels or omit both for the default size. Kanade limits the size to fit the output. Faces without a position stack in `clock_corner`.

```toml
[desk.place]
clock = { x = 48, y = 48, width = 320, height = 160 }
```

## Take notes

Click the card to append a note. Enter starts another line. Backspace removes the last character or line break. Escape or a click elsewhere saves and leaves the card. Switching outputs, entering the overview or hiding the card also ends editing. The card leaves Left, Right, Tab and shortcuts alone. It accepts ordinary keys only, so you can’t compose text with an input method.

The card shows the five newest notes and shortens long lines. Kanade saves the full text about once a second while you type and immediately when you finish. Only your user can read `$XDG_STATE_HOME/kanade/desk-notes` (normally `~/.local/state/kanade/desk-notes`).

Each note holds up to 500 characters. Copy anything you want to keep elsewhere. Once the file reaches 200 notes or 64 KiB, Kanade drops the oldest notes.

## Control playback

Point at an enabled media button. Left or Right first shows the focus ring, then moves it. Enter or Space activates the selected button. Escape clears the ring. There is no keyboard shortcut to focus the Desk directly. A click on a faded button passes through. While you edit a note or drag a face, that action takes keyboard input first.
