# Next: video wallpapers, occlusion pause and fades

Status: proposed. Amends [ADR 0144](0144-moving-wallpaper.md), which drew animated GIF and APNG
wallpapers and parked video, occlusion beyond fullscreen and transitions.

## Context

ADR 0144 draws a moving file the shell itself decodes, over awww's still. Three gaps remain from
the backlog item "Wallpaper owned by the shell: video or GIF wallpaper paused when occluded":

1. **Video.** Only GIF and APNG move. A video needs a decoder the shell does not have in Rust, and
   the tempting shapes (mpvpaper's own process per output, a screenshot loop, a PNG per frame) cost
   a second renderer or a per-frame encode.
2. **Occlusion.** Pacing pauses on lock, on the compositor's overview and under a *fullscreen*
   window. A window maximized to the output edges covers the wallpaper exactly as completely, and
   niri's IPC has no fullscreen bit, so ADR 0144 only catches the ones the foreign-toplevel list
   marks fullscreen.
3. **Transitions.** A new wallpaper's shots replace the old ones at once, and a still or a broken
   file hides them at once. That is a visible jump, and it ignores reduced motion.

## Decision

- **ffmpeg decodes a video into raw frames.** A file whose first bytes are a known video container
  (ISO BMFF, Matroska/WebM, AVI, Ogg, FLV, MPEG program stream) is probed once with `ffprobe` for its
  size and average frame rate, then decoded by one `ffmpeg` per pass. It writes `rawvideo` RGBA to a
  pipe: no picture is encoded, no file is written, and no second Wayland client exists. `-map 0:v:0
  -an -sn -dn` keeps only the video, `-threads 1` bounds it, and `-r 60` is added only when the file
  asks for more than 60 fps so a 240 fps file plays at its speed rather than four times slow.
- **awww is handed a still, never a video.** `awww img` cannot load an MP4, so `wallpaper::serve`
  resolves the file first: a still is itself, a video is its poster frame, the first picture, made by
  one local `ffmpeg` and cached under `$XDG_CACHE_HOME/kanade/wallpaper`. The cache is private
  (0700 directory, 0600 files), bounded (32 files, 256 MiB, oldest first) and atomic (a private
  temporary file renamed over the poster). Its key is the canonical path, size and modification
  time, so a changed file is a new poster, and it is decoded once. The CLI and the picker both pass
  the full original path; only `serve` resolves it. The moving decoder still gets the original path.
- **The listing offers videos.** `wallpaper::image` takes a video's usual extension as it takes an
  image's, so the Surface and Shuffle can pick one. The bytes still decide what is drawn.
- **Errors keep the wallpaper that was there.** A poster that cannot be made (no `ffmpeg`, an
  undecodable file) is reported and the old wallpaper stays in awww and in the moving window: nothing
  is remembered, no hook runs and no palette follows. Awww's own failure behaves as before.
- **Only stills reach the still readers.** The lock backdrop reads `Shown`, and the palette reads
  awww's query; both see the poster, which is a PNG, because awww never shows the video. Each
  poster's sidecar names the file it came from, so `showing_on` maps a shown poster back to the
  video even after a restart: the picker marks it and Shuffle leaves it out. A preview uses a
  cached poster when there is one and shows the file cannot be decoded otherwise, never waiting on
  a decode.
- **Strict local input.** The path is canonicalized and must be a regular file. The only URL given
  to `ffprobe` and `ffmpeg` is `file:<path>`, with `-protocol_whitelist file` in front of the input,
  so a file cannot make the decoder open a network, pipe or device. Arguments are passed one per
  word to `Command`, never through a shell.
- **The same bounds as a moving picture.** A video larger than `MOST_PIXELS` is refused before a
  frame is read, and the ring holds at most three frames, so memory stays bounded however long the
  file is. A file past 64 MiB is allowed, because it is streamed rather than read into memory; a
  probe or decoder that gives no answer for ten seconds is stopped, and an empty pass ends the
  decode instead of spawning forever. The file loops by starting the decoder again at its end.
- **Occlusion is a filled output, not only a fullscreen one.** `Resting.covered` also takes the
  window an output shows when its tile fills the output, read from the selected compositor's
  `shown` snapshot with the UI scale, the same size comparison `fullscreen::covers` makes. A window
  maximized to the edges therefore pauses the wallpaper too. It is still a Service change, so
  nothing polls and a paused wallpaper draws no frame.
- **A change fades, reduced motion swaps.** `Moving` keeps, per output, the shot drawn, the shot it
  fades from and the fade's progress. The first shot of a new file cross-fades over the old one
  (or fades in over awww's still when there was none), a still or a failed file fades out to awww's
  still before the window hides, and a fade takes 180 ms in ten eased steps. Under
  `island.motion = Reduced` there is one step, so every change is a swap. Each step reuses the same
  `Bitmap`, so the GPU texture is handed over once per fade, not once per step.
- **The switches stay one.** `wallpaper.moving` turns both GIF/APNG and video drawing on. No new
  setting is added.

## Consequences

- A video wallpaper costs one decoder process, one thread and up to three RGBA frames, plus one
  draw wake per shown frame. A still or paused one costs nothing.
- `-noautorotate` keeps the decoded frame's size equal to the probed size, so a phone video with a
  rotation matrix is drawn in its stored orientation rather than its display one. Handling the
  rotation would need the display matrix to be read and the size swapped.
- Encoding of the frame is ffmpeg's cost, not the shell's, but a 60 fps 4K video is still about
  33 MB per frame in the ring.
- A window that fills the output but is transparent now pauses the wallpaper too. The pause is
  invisible, so the cost is only that the animation resumes one shot late.
- The fade adds up to 180 ms of pacing-thread sleep on a wallpaper change. A new request aborts it
  between steps.

## Verification

Unit-tested: the container sniff, the frame-rate bound and its cap bit, the pace of a video's shot
at 60 and 240 fps (its own rate, not a GIF's unset one), a stalled frame read being let go, the
ffmpeg argument list (local `file:` URL, `file` protocol, no `-r` unless capped), the fade's
easing, the filled-output predicate and the picture cap. The poster cache is tested for its key, a
made-once decode, a failed decode leaving nothing, the file a poster names, its bound (which keeps
the poster just made), its privacy on a directory that already existed and its arguments.
Selection is tested end to end with a synthetic
MP4 made by the local ffmpeg and a fake awww: the poster is a cached PNG, made once, awww is handed
it and not the video, a broken video makes no poster, and the listing offers a video. E2E NOT RUN:
the video window over awww's still, the pause under a maximized window, the fade and its
reduced-motion swap on a live session.
