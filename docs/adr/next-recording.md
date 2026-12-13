# Recording validation: quality, first frame, HiDPI, A/V sync, lock

Status: findings of the recording validation stream. Fixes are in this tree; the
limits below are documented, not resolved.

## Encoder quality flags

`recording.quality` is one number for every encoder (ADR 0116). The wf-recorder
path gives libx264 `-crf`, VA-API `rc_mode=CQP`, NVENC `rc=constqp`. The window
path (GStreamer) gave x264enc `pass=quant`, which `gst-inspect-1.0 x264enc`
(1.28) calls Constant Quantizer, while `pass=qual` is Constant Quality and reads
the same `quantizer` property as CRF. `vah264enc` and `nvh264enc` use their
constant-QP properties on both paths.

Measured locally (no session needed):

- `videotestsrc` 1920x1080, 150 frames, x264enc `speed-preset=veryfast
  quantizer=19`: `pass=quant` 23,933,906 bytes; `pass=qual` 1,305,233 bytes.
- `testsrc2` 1920x1080p30, 5 s, libx264 veryfast: `-crf 19` 5,114,878 bytes at
  PSNR 46.2; `-qp 19` 8,510,554 bytes at PSNR 53.1.

So a window recorded at the same quality setting was much larger and sharper
than a screen recorded with the same setting, contrary to the ADR's one choice
for every encoder. Fixed: `pass=qual`, matching `-crf` and the other encoders'
constant-QP steps.

ADR 0116 still says "`pass=qual` ignores the quantizer", which is not what
GStreamer 1.28 does; it needs correcting, but it is outside this stream's write
ownership.

## First frame after resume

A muxer writes its header before its first frame. With the window muxer's flags
(`empty_moov`, `default_base_moof`), 20 KB of H.264 fed to the exact command left
a 783-byte file holding only `ftyp` and `moov`; `ffprobe -count_frames` read no
packets from it. The first-frame wait (`runtime::watch`) and the pause check
tested only that the file exists, so a resume was answered at once with no
frame, and a pause right after it could take a header for "framed". The
segment's end likewise counted a header as written.

Fixed: `segment::media` walks the file's top-level MP4 boxes and separates
what it proves from what it does not. A frame is positive evidence: an `mdat`
with payload (a size of 0 reads to the end of the file), or an `mdat` cut short
by the end of the file, which holds samples all the same. `ftyp`/`moov` alone is
no frame, and neither is a `moof`: it only names the samples of the `mdat` after
it. A file that does not start with `ftyp` or `styp`, a box that runs past the
end of the file, a half-written header, a `moof` whose `mdat` is not there, or an
unreadable file is unknown.

Readiness (`framed`) counts only a frame, so an unknown file is not one to call
recorded. Deletion (`discard_unframed`) counts only positive proof of emptiness:
a whole file of boxes with no `mdat` payload and no fragment. It keeps everything
unknown, partial or unreadable, and never deletes a file it could not read.
Readiness is used by the first-frame wait, the pause check, `status` (Starting vs
Recording) and the window segment's classification; both decide the deletion of
a segment.

Unit tests cover the synthetic box files. It has not been run against a live
recording here.

## HiDPI

`niri-ipc`'s `WindowLayout.window_size` is in logical pixels (the niri types are
`Logical`). A window cast delivers the window's buffers, which are physical, at
the output's scale. The window chain caps the picture at the logical size
(`Encoding::chain(size)` with `add-borders=true`), so on a scale-2 output a
1280x720 window is recorded at 1280x720 from a 2560x1440 cast: every encoder
gets a downscaled picture, and text is half its resolution.

The area path gives `slurp`'s logical geometry to wf-recorder, whose handling
of output scale is outside Kanade and was not verified here.

A fix would multiply the window size by the scale of its output (niri's
`Workspaces` names the output, `Outputs` its scale), rounded, and keep the
letterbox for later scale changes. It was not made: it cannot be checked on a
HiDPI session from this checkout, and a wrong guess (a cast that is logical)
would upscale instead of downscale. Needs one E2E run on a scaled output.

## A/V sync

The muxer stamps the video stdin with the wall clock and asks the audio input for
the same, then `-shortest` ends the file at the video's end. A segment's duration
is therefore the video's, and a join does not accumulate audio drift across
pauses. What is not compensated is the audio's capture-to-read latency (for a
mix, two 20 ms loopbacks plus the sink's buffer; for a monitor or source, the
server's buffer): audio can lag the picture by tens of milliseconds, and each
resumed segment starts a new recorder and a new audio stream.

Observed locally with the muxer's flags on file inputs: ffmpeg rebased each
input to zero (video and audio both `start_time=0`, even with the audio fed 0.5 s
late), so relative input start offsets are not preserved by the muxer itself.
Sync rests on both streams being stamped from the same clock while capturing.

No change: measuring the real offset needs a live audio session (a clap or a
flashed frame), which this stream may not use. Capture.md already says sync is
not guaranteed; the useful next step is one measured run.

## Lock and the failure Activity

`lock` is one event: a running recording is stopped and saved, a paused one is
joined, a pick is cancelled, and `start`/`resume` are refused while locked
(`a_locked_session_starts_and_resumes_nothing`). An immediate start failure posts
a Failed Activity that preempts; a later failure does not, so a Surface being
typed in is not collapsed.

Limits seen in the code, not fixed here:

- A Saved or Failed Activity is `Transient(10 s)` on the focused output. The lock
  screen covers it, and the recording module has no unlock hook (the lock only
  calls `recording::locked()`), so a save caused by locking can expire unseen.
  Fixing it means a decision on what to show after unlock, and a lock-side call,
  which is outside this stream's ownership.
- A start refused while locked shows only the CLI's error, no Activity.
