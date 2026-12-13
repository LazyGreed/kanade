# Capture

Run `kanade capture open`. Use the arrows or Tab to choose a control and Enter or Space to activate it. The Island closes before capture begins.

## Take a screenshot or pick a color

```sh
kanade capture screenshot area
kanade capture screenshot window
kanade capture screenshot output
```

Drag to select an area, or capture the focused window or output. The command prints the saved path under `~/Pictures/Screenshots`. The area picker freezes the screen when possible. Otherwise it uses niri's picker or `slurp` and `grim` on Umbriel.

On Umbriel, `grim` captures the visible rectangle of the focused window, including anything covering it. Kanade also tries to copy the PNG with `wl-copy`. On niri, use the saved file.

On niri, run `kanade capture color` and click a pixel to print and copy its `#rrggbb` value. Cancelling exits with status 1.

## Mark up a screenshot

Set `annotate = true` under `[capture]` in your [configuration](Configuration.md). The editor opens after Kanade saves a screenshot. Files over 64 MiB or too large to decode stay on disk without opening.

Choose Redact for an opaque block over private text. Mark is translucent. To add text, click where it should go, type in the toolbar and press Enter. Ctrl+Z undoes the last change, including a crop. Escape leaves the text tool first, then closes the editor. Locking closes it too.

Save writes a separate `-annotated.png` beside the original. **Share the edited copy.** The original file and any clipboard copy still contain the private text.

## Record the screen

Choose one start command. The default records the focused output without audio. A successful start prints the file path under `~/Videos/Screencasts` after the first frame.

```sh
kanade capture record start
kanade capture record start area system
kanade capture record start area '100,200 800x600' mix
kanade capture record start window mic
```

- `system` records the default output, `mic` the default input, and `mix` or `both` combines them through a temporary `kanade-record-mix` sink. Audio can lag the picture, especially after resuming. The Capture menu forgets microphone choices on restart.
- Screen and area recording need `wf-recorder`. Omit the area coordinates to draw a rectangle. Kanade rounds each dimension down to an even number.
- On niri, `kanade capture record start window 12 mic` selects window ID 12. Install `ffmpeg` and `gst-launch-1.0` with PipeWire and encoder plugins. Run `kanade doctor` to check the encoder. The recording keeps the initial logical size and letterboxes resizes. Keep the window visible. Moving it off screen can interrupt the stream. Closing it ends the recording.
- On Umbriel, focus the window first and omit the ID. Kanade records a fixed rectangle. Moving the window exposes whatever is underneath.

## Pause, stop or recover a recording

```sh
kanade capture record status
kanade capture record pause
kanade capture record resume
kanade capture record stop
```

Wait for the first frame before pausing. If start or stop times out, check status before trying again. Locking stops and saves a recording. You can't start or resume while locked.

Pausing requires `ffmpeg`. Each resume begins a new segment. Stop joins them without re-encoding. If saving fails, keep the original file and the hidden `.Screencast from <timestamp>.parts` directory beside it. The first segment may already have moved into that directory. Check the failure message for the exact path.

## Change a screen share on niri

For a running share with a dynamic target, use `kanade capture cast window` or `kanade capture cast monitor` to share the focused window or output. Append a window ID or output name to choose another. `kanade capture cast clear` clears the target. These commands require niri's dynamic cast actions.

Stop sharing in Controls ends a PipeWire cast, including a niri window recording. Use the recorder's own Stop control for `wf-recorder`. Microphone and camera dots cover PipeWire clients only. Direct ALSA or camera device access can go unnoticed.

Banners can expose notification text in a share. To hide them, apply the `kanade-banners` layer rule with `kanade niri-config rules apply screencast-banners`. It leaves the Island and open Notifications visible and doesn't protect third-party screenshots.
