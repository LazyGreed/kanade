# 163. The audio visualizer captures the default sink's monitor in process

Status: accepted. Supersedes [ADR 0056](0056-audio-visualizer-through-cava.md).

## Context

`media.visualizer = "audio"` followed the music through `cava`: Kanade wrote a cava config and ran
`cava -p` as a child, reading its ASCII bars. That worked, but it kept an external program, its
config and its parse in the audio path, needed a cava built with PulseAudio support, and woke both
cava and Kanade about 30 times a second while it played.

The shell already reads PipeWire's graph for privacy ([ADR 0003](0003-privacy-from-pipewire-graph.md)),
and [ADR 0011](0011-kanade-adapters-where-amane-lacks-a-capability.md) allows a normal Rust crate
when an external tool is not sound and the crate deepens Kanade. `libpipewire` is on every distro
Kanade supports, so the capture can be a PipeWire stream in Kanade's own process.

## Decision

- **Cava is dropped.** `src/sources/cava.rs`, its generated config and the `cava` lookup in
  `kanade doctor` go. The PipeWire reachability check `kanade doctor` already makes stays.
- **`src/sources/spectrum.rs` owns the capture.** It opens a PipeWire stream with
  `media.type = Audio`, `media.category = Capture` and `stream.capture.sink = true`, and never sets
  `stream.capture.source`. WirePlumber reads the sink flag as a request for the default `Audio/Sink`
  target and links the stream to that sink's monitor ports; with no default sink it links nothing
  rather than falling back to a source. So the visualizer can never capture a microphone, whatever
  the graph looks like.
- **Privacy is the graph's answer, not the stream's claim.** The stream is a `Stream/Input/Audio`
  linked from an `Audio/Sink`, which `privacy.rs` does not count as a sensor
  ([ADR 0003](0003-privacy-from-pipewire-graph.md), [ADR 0005](0005-privacy-indicator-outside-arbiter.md)).
  Kanade does not set `stream.monitor = true` on it: if it were ever linked to a source by mistake,
  the microphone indicator would still light.
- **The samples are read in process.** The stream asks for f32 interleaved samples at the sink's
  own rate and channels. `src/sources/spectrum/analyzer.rs` averages them to mono, windows 2048
  samples with Hann, transforms them with its own radix-2 FFT, reads four log-spaced bands
  (20–250 Hz, 250 Hz–1 kHz, 1–4 kHz, 4–16 kHz) and maps each band's strongest bin from −60 dB to 0 dB
  as a height 0–100. Levels rise faster than they fall, and a frame is posted only when a bar moves
  by 2 or more, or settles to silence.
- **On demand, bounded.** The visualizer calls `want()` as it draws. The first ask starts one
  worker thread; each run connects a stream only while the last ask is under 1.5 s old, checked
  every 0.5 s, then disconnects and quits its loop. A run that gets no audio for 15 s (an idle or
  suspended sink, or no target) is ended, and a failed run is not tried again for 30 s. Between
  runs the thread waits with no wakeup, and no stream exists.
- **Fallback.** Until the first frame, and whenever the capture is unavailable, the view draws the
  synthetic bars as before. A failure is logged once per retry.

## Alternatives

**Keep cava.** It is a working implementation, but it is another process, another config and
another parser in a path Kanade already understands through PipeWire, and it wakes more often than
the stream does.

**Capture the monitor through `libpulse-binding`**, already a dependency, under `pipewire-pulse`.
It avoids the new crate, but adds a second protocol stack for audio, only sees the Pulse server
(when `pipewire-pulse` runs), and gives no graph-level guarantee about the target. It stays the
fallback only if `libpipewire` headers cannot be built.

**Run `pw-record` as a child** and parse its output. That is cava again with a different program:
a process, a pipe and a parser instead of a stream.

## Consequences

- `pipewire` (with `libspa`) is a new crate dependency, and building it needs `pkg-config`
  `libpipewire-0.3` and clang's libclang for bindgen. Packaging adds PipeWire headers and clang, and
  WirePlumber is recommended at runtime for linking.
- No helper process: the shell itself captures, and the stream exists only while the visualizer is
  shown and playing.
- The visualizer follows the default sink as a whole, not one player, and a sink that is idle or
  suspended for 15 s is let go until the next retry, exactly as the fallback bars show.
- [ADR 0056](0056-audio-visualizer-through-cava.md) is superseded; the wiki's cava lines are
  replaced with the stream's.
