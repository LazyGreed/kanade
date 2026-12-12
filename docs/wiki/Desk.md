# Desk

The Desk draws faces of Services as plain text on the desktop: its own window on each output, under every window, hidden while the selected compositor's overview is open. Each face is drawn on a dark contrast plate, so its text reads on a bright wallpaper too. It is the `desk` Module, on by default, and every face is off by default.

## Faces

Set these in `[desk]` ([Configuration](Configuration.md)); each is per output.

| Key | Face |
|---|---|
| `clock` | the time and the date |
| `weather` | temperature and condition from the forecast already fetched (needs the `weather` Module) |
| `agenda` | the next event's time and countdown (needs the `calendar` Module); `agenda_titles` adds its title |
| `media` | previous, play or pause and next buttons (needs the `media` Module); `media_titles` adds the track's title and artist |
| `notes` | your notes card, newest last |

Only the media buttons, the notes card and each face's handle take the pointer; everything else passes clicks through to what lies below. A face whose switch is off reads no Service. With every face off the Desk window is hidden.

The clock draws the time as seven rows of round dots, the way Nothing draws a digit, and the date under it as `Saturday, 13 December`. It reads the hours from `clock` (`24h` by default, or `12h`), and a glyph its matrix has not got keeps the time in plain large text instead. Both lines align to the side `clock_corner` names.

`clock_corner` (default `bottom-right`) is the corner the stack of unplaced faces stands in. A face can stand elsewhere with `[desk.place]`, in whole pixels from the output's top left:

```toml
[desk.place]
clock = { x = 40, y = 40 }
```

A face with no place stands in the corner stack. On a multi-monitor setup, put a key under `[output."<name>"]` to override it for that monitor.

## Notes

Click the card to start a new note at the end and type into it. Enter starts another, Backspace takes a letter and then the note's line break, and Escape leaves editing and keeps what was typed. Clicking elsewhere, another output, the overview, or turning the face off ends editing the same way. The card never takes the keyboard on its own.

The notes are one per line in `$XDG_STATE_HOME/kanade/desk-notes` (default `~/.local/state/kanade/desk-notes`), readable by you only. The card shows the 5 newest, a long note cut to 38 characters with an ellipsis while the file keeps it whole. A note is cut to 500 characters, the file keeps at most 200 notes and 64 KiB, and a larger or unreadable file leaves the card empty. While typing the file is written at most once a second; leaving the card saves at once.

## Media buttons and keys

The buttons are previous, play or pause and next for the player `kanade media` would ask. A button the player cannot act on is faded and passes the click through.

With the pointer already over the buttons, Left or Right draws a ring on one that can act and presses nothing; a later Left or Right moves it, skipping buttons the player cannot do, Enter or Space presses the ringed one, and Escape clears the ring. No keybind focuses the Desk. A note being typed, or a face held by its handle, takes the key instead.

## Moving a face

Drag the small faded bar at a face's inner edge (the side away from the corner). Escape, or losing the keyboard, puts the face back where it stood; releasing the pointer keeps the new place, written to `desk.place` for that output. A face is kept 48 px inside the output's edges and clear of the Island when there is room. The bar takes no click, so `kanade ui` does not name it.

## Limits

The plate is a fixed dark one, with no contrast control: move the Desk or turn a face off if it is unreadable. The notes card takes ordinary keys only, with no input method and no `text-input-v3`. The media ring and the notes keyboard focus are untested against a live session in this release. See [ADR 0137](../adr/0137-the-desk.md), [ADR 0140](../adr/0140-desk-notes-edit-in-place.md), [ADR 0143](../adr/0143-desk-faces-move-by-their-handle.md) and [ADR 0148](../adr/0148-desk-keyboard-is-the-pointer-focus.md).
