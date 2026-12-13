# Desk

## Put a clock and notes on the desktop

Add these settings to your [configuration](Configuration.md). The Desk module is on by default, with all faces hidden. Faces sit behind windows and disappear in the compositor's overview.

```toml
[desk]
clock = true
notes = true
clock_corner = "bottom-right"

[output."eDP-1"]
desk.notes = false
```

This hides notes on `eDP-1`. Replace it with your output name or omit the output section to show notes everywhere.

Under `[desk]`, enable `weather` for the current forecast, `agenda` for the next event or `media` for playback controls. Each needs the corresponding module (`weather`, `calendar` or `media`). Set `agenda_titles = true` to show event titles or `media_titles = true` for the track and artist. Leave those off if you share your screen.

## Move a face

Drag the faded bar on the edge facing away from the corner. Release to save the position for that output, or press Escape to put it back. The Desk keeps faces clear of the Island when space allows.

To place a face by hand, set its top-left position in pixels from the output's top left. Faces without a position stack in `clock_corner`.

```toml
[desk.place]
clock = { x = 48, y = 48 }
```

## Take notes

Click the card to append a note. Enter starts another line. Backspace removes the last character or line break. Escape or a click elsewhere saves and leaves the card. The card takes ordinary keys only, so you can't compose text with an input method.

The card shows the five newest notes. Longer lines appear shortened. Kanade saves the full notes to `$XDG_STATE_HOME/kanade/desk-notes`, normally `~/.local/state/kanade/desk-notes`, with access restricted to your user. It saves about once a second while you type and immediately when you finish. Each note holds up to 500 characters. When the file reaches 200 notes or 64 KiB, the oldest notes drop off.

## Control playback

Point at an enabled media button. Left or Right first shows the focus ring, then moves it. Enter or Space activates the selected button. Escape clears the ring. There is no keyboard shortcut to focus the Desk directly. A click on a faded button passes through.
