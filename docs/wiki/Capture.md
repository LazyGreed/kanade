# Capture

Run `kanade capture open` to choose a screenshot or recording. Move with the arrow keys or Tab, then press Enter or Space. The Island closes before capture begins. To bind a key directly to a capture mode, see [Keyboard](Keyboard.md#screenshots-recording-and-caffeine).

## Take a screenshot or pick a color

```sh
kanade capture screenshot area
kanade capture screenshot window
kanade capture screenshot output
```

Drag to select an area, or capture the focused window or output. The command prints the saved path under `~/Pictures/Screenshots`. The area picker freezes the screen when possible. Otherwise it uses niri's picker or `slurp` and `grim` on Umbriel.

On [Umbriel](Umbriel.md#capture-and-windows), `grim` captures the visible rectangle of the focused window, including anything covering it. Kanade also tries to copy the PNG with `wl-copy`. On [niri](Niri.md#capture-and-windows), use the saved file.

Run `kanade capture color` and click a pixel to print and copy its `#rrggbb` value. Both compositors need `wl-copy`. Umbriel also needs `slurp` and `grim`. Cancelling exits with status 1.

## Mark up a screenshot

Set `annotate = true` under `[capture]` in your [configuration](Configuration.md). The editor opens after Kanade saves a screenshot. Files over 64 MiB or too large to decode stay on disk without opening.

Choose **Crop** and drag around the area to keep. Drag with **Rect** or **Arrow** to point something out. **Mark** adds a translucent highlight. To add text, choose **Text**, click where it should go, type in the toolbar and press Enter.

For private text, drag **Redact** over the entire area. Save permanently replaces every pixel the block touches in the edited PNG. Before saving, use **Undo** or Ctrl+Z repeatedly to reverse marks and crops in order. Escape leaves the text tool first, then closes the editor. Locking closes it too.

Save writes a separate `-annotated.png` beside the original. **Share the edited copy.** The original file and any clipboard copy still contain the private text.

## Record the screen

Choose one start command. The default records the focused output without audio. Once Kanade detects output, it prints the file path under `~/Videos/Screencasts`.

On Umbriel, starting or resuming can return **First frame pending** while the recorder buffers output. This confirms the request only. Check `kanade capture record status` or run `kanade capture record stop`. On a still screen, the file may stay buffered until you stop.

```sh
kanade capture record start
kanade capture record start area system
kanade capture record start area '100,200 800x600' mix
kanade capture record start window mic
```

- `system` records the default output, `mic` the default input, and `mix` or `both` combines them through a temporary `kanade-record-mix` sink. Mixing requires `pactl` and a PulseAudio-compatible server. Audio can lag the picture, especially after resuming. The Capture menu forgets microphone choices on restart.
- Screen and area recording need `wf-recorder`. Install `ffmpeg` for encoder probes and pause/resume. Omit the area coordinates to draw a rectangle. Kanade rounds each dimension down to an even number.
- On niri, run `niri msg windows` to find a window ID. For example, `kanade capture record start window 12 mic` records window 12 and the microphone. Install `ffmpeg` and `gst-launch-1.0` with PipeWire and encoder plugins. Check the encoder with `kanade doctor`.
- Keep the niri window visible. The recording keeps its initial logical size and adds bars when you resize. Moving the window off screen can interrupt the stream. Closing it ends the recording.
- On Umbriel, focus the window first and omit the ID. The `umbriel` executable supplies the rectangle and `wf-recorder` records it in place. This path needs no GStreamer. **Moving the window exposes whatever is underneath.** In Capture, **Rec Window** asks you to confirm with **Record region**. Anything covering the region also appears in the recording. The CLI starts without this prompt.

## Mark a moment

While recording, reopen Capture and choose **Add marker** with the mouse or Tab and Enter. Capture closes after each mark. Open [Markers](Recording.md) before stopping to rename a marker (up to 32 characters) or remove it. When the video saves, open the matching `.vtt` file beside it as a subtitle track. Each mark displays its label (or number) for two seconds. Times follow the recording clock and skip pauses. Encoder startup can shift them slightly.

Kanade writes marker labels and times to the `.vtt` track. It skips the track when there are no marks and never replaces an existing track. If export fails, the video stays saved and Kanade logs the error.

## Pause, stop or recover a recording

Reopen Capture to check elapsed recording time and choose **Stop**. **Pause** and **Resume** appear when Kanade found `ffmpeg` at the start. The timer excludes pauses. While **Saving recording…** is visible, recording controls are unavailable.

```sh
kanade capture record status
kanade capture record pause
kanade capture record resume
kanade capture record stop
```

Wait for the first frame before pausing. If start or stop times out, check status before trying again. Locking stops and saves a recording. You can't start or resume while locked.

Pausing requires `ffmpeg`. Each resume begins a new segment. Stop joins them without re-encoding.

**If saving fails, keep the original file and the hidden `.Screencast from <timestamp>.parts` directory beside it.** The first segment may already have moved into that directory. Check the failure message for the exact path.

## Change a screen share on niri

For a running share with a dynamic target, use `kanade capture cast window` or `kanade capture cast monitor` to share the focused window or output. Append a window ID or output name to choose another. `kanade capture cast clear` clears the target. These commands require niri's dynamic cast actions.

Stop sharing in Controls ends a PipeWire cast, including a niri window recording. Use the recorder's own Stop control for `wf-recorder`. Microphone and camera dots cover PipeWire clients only. Direct ALSA or camera device access can go unnoticed.

Banners can expose notification text in a share. To hide them, apply the `kanade-banners` layer rule with `kanade niri-config rules apply screencast-banners`. It leaves the Island and open Notifications visible and doesn't protect third-party screenshots.
