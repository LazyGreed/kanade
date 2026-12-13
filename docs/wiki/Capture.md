# Capture

Screenshots, the color picker, screen sharing targets and screen recording. Everything here is `kanade capture ...` ([CLI](CLI.md)) and the Capture Surface (`kanade capture open`).

## Capture Surface

The tiles are Area, Window and Screen screenshots, Color, and Record (Stop while one records). The pills below start a recording of an area or the focused window, choose its audio, and pause or resume it. Arrows and Tab move the ring, Enter or Space presses it. A screenshot, color pick or recording starts once the Island has left the screen, so it is not in the picture.

The audio choice cycles none, system, mic, mix and stays open; mic or mix is forgotten when Kanade restarts.

## Screenshots

```sh
kanade capture screenshot area
kanade capture screenshot window
kanade capture screenshot output
```

The shot is saved under `~/Pictures/Screenshots` (from `HOME`) and its path printed.

- **Area** is Kanade's own frozen picker when the runtime can copy the outputs, under niri and Umbriel: every output is captured once, you drag over that frozen picture, and only the crop is written. When it cannot, niri's own picker or Umbriel's `slurp`/`grim` takes the area.
- **Window** and **output** are the compositor's: niri captures the focused window or output; Umbriel uses `grim` for the output, and window screenshots are unsupported.
- Under Umbriel the saved PNG is offered to `wl-copy`; under niri it is not copied. A clipboard failure leaves the saved file intact.

With `capture.annotate` on, a saved shot opens in the annotation editor on the focused output instead of only showing its notice.

### Annotation editor

The toolbar holds Rect, Arrow, Mark, Redact, Crop and Text, six colors, Undo and Save, with the tool and whether the shot is unsaved, saving or failed. The pointer draws the chosen tool in the chosen color: rectangles, arrows, a see-through highlighter stroke, an opaque redaction, or text. Crop cuts the picture to the drawn box, moving every mark with it; a box under 4×4 px is refused. Text is typed in the toolbar's field, after a click sets where it lands, and Enter places it; Escape leaves the text tool without closing the editor. Undo or Ctrl+Z takes back the last mark, and a crop is undone whole. Save writes `<stem>-annotated.png` beside the original and Escape closes without writing, though a save already under way finishes; locking the session closes it too. It opens only for a screenshot `capture screenshot` itself saved, and refuses a file over 64 MiB or an image past the runtime's pixel limit, with a line on the Island. It has no layers or selection.

## Color picker

`kanade capture color` lets you pick a pixel with niri's picker, copies `#rrggbb` to the clipboard, shows it on the Island and prints it. It waits for you and exits 1 with `no color picked` if you leave the picker.

## Sharing targets

`kanade capture cast window [<id>] | monitor [<output>] | clear` changes what a screen share with a dynamic cast target shows, through niri's `set-dynamic-cast-*` actions. A window is named by niri id, else the focused one; an output by name, else the focused one. It is refused while no running cast has a dynamic target, and by a niri without those actions.

## Recording

```sh
kanade capture record start                    # focused output, no sound
kanade capture record start area system        # draw an area, record its audio
kanade capture record start window 12 mic      # niri window id 12, microphone
kanade capture record pause | resume
kanade capture record stop
kanade capture record status
```

- `start` records the focused output (`screen`, the default), an area (drawn, or given as `x,y WxH`), or a window (the focused one or a niri id) with `wf-recorder`, encoded on the GPU, to `~/Videos/Screencasts` (from `HOME`). It prints the file's path once the first frame is written.
- An area's sides are rounded down to even numbers. A recorded window keeps its size from the start, and a resize is letterboxed. That size is niri's logical window size, so on a scaled output the window is recorded at its logical resolution, not the output's pixels. Closing the window ends the recording and saves what exists.
- The sound is `none` (default), `system` (the speakers), `mic`, or `both`/`mix` (a managed virtual sink, `kanade-record-mix`). The microphone is recorded only when you ask for it here.
- Sound and picture are not guaranteed to be in sync: audio is stamped when it is read, so its capture latency (the mix's loopbacks, the audio server's buffer) can make it lag the picture, and each resumed segment starts a new audio stream.
- `pause` ends the current segment and `resume` starts the next; it needs `ffmpeg`, and a pause is refused until the first frame was recorded.
- `stop` joins the segments of a resumed recording (the Island says Saving meanwhile) and prints the path. A recording you never paused is already that file.
- Locking the session while recording stops and saves it; a start or resume is refused while locked. The notice of a recording saved by the lock is shown for 10 s and can pass behind the lock screen.

`[recording]` sets `quality`, `encoder` (`auto`, `vaapi`, `nvenc`, `software`) and `device`; `kanade doctor` says what it chose and why ([Configuration](Configuration.md)).

## Limits

Under Umbriel, window screenshots, the color picker, dynamic cast targets and Stop sharing through niri IPC are unavailable, and recording of the focused output or a window still needs niri IPC (area recording under Umbriel is unverified). See [Limitations](Limitations.md), [ADR 0013](../adr/0013-screen-recording-with-wf-recorder.md), [ADR 0117](../adr/0117-window-recording-through-nirs-screen-cast.md) and [ADR 0162](../adr/0162-frozen-region-screenshot.md).
