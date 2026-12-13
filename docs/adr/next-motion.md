# Next: render-thread per-property springs

Status: proposed. The morph half is implemented; the render thread is not, and needs edits in
files this workstream does not own. Amends [ADR 0150](0150-continuous-island-shape-and-content-motion.md)
and [ADR 0154](0154-animation-samples-at-presentation-time.md).

## Context

The backlog item is "Render-thread per-property springs, so a logic stall never blocks morph
frames and an interrupt turns without a jolt. Keep as a morph invariant." Two things are being
asked for:

1. **Per-property springs, sampled once per frame.** Width, height, corners and the content
   phase each own their spring, and every property of one frame is sampled at one instant.
2. **A render thread.** A stall in logic must not stop morph frames from being paced.

ADR 0150 already gives the Island's body separate width, height and corner springs plus one
content phase, and ADR 0154 already samples them at the frame's predicted presentation instant,
so a long gap samples the exact closed-form pose instead of an accumulated step. What was
missing was the *mode*: `Body::configure` changed how the next leg would be aimed but not how
the leg in flight was read. A reduced-motion switch therefore did not take effect until the
next morph, and the shape's frame need was decided by the content phase's whole-leg envelope
rather than by whether the shape was still visibly moving.

There is no render thread in Kanade today: `crates/runtime/src/wayland/redraw.rs` runs the view,
drawing and presentation in order on the Wayland event-loop thread (`graphics/gpu/shared.rs`
says as much). The runtime's `animation.rs` still carried scalar helpers (`damp`,
`step_spring`, easing curves, `clamp_dt`) with no caller; the Island's `Spring` is the one
motion model.

## Decision

- **The motion mode is read, not only written.** `Spring` samples by a *given* mode
  (`at_in`, `velocity_in`, `progress_in`, `settled_in`, `resting_in`) and its existing
  methods pass its own. `Body` samples every property through `Body::mode`, so a mode change
  applies to the leg in flight on the very next frame.
- **A mode change ends the leg where it shows.** On an actual change, `Body::configure` calls
  `Spring::arrive` on each axis, on the content phase and on a pending collapse settle, which
  leaves them at their target at rest. Reduced motion therefore snaps geometry now, and leaving
  it starts from the pose on screen instead of resuming a trajectory from behind it. The next
  `to` aims from there with zero velocity. Damping is applied after arriving, as before.
- **Each property settles on its own criterion.** `Body::settled` keeps the content phase's
  relative envelope gate (`settled_in`), because its range 0 to 1 has no pixel meaning, and uses
  `resting_in` for the shape axes: within half a logical pixel and 5 px/s. A shape that is
  visually still stops asking for frames even while the content phase is still fading, which is
  the frame-pacing half of the item that does not need a render thread.
- **Dead scalar helpers are removed.** `crates/runtime/src/animation.rs` keeps only
  `request_frame` and `moving`; the unused `damp`, `step_spring`, easing and `clamp_dt`
  helpers and their tests are gone, so the runtime has no second, unused motion framework
  beside the Island's.

## Not landed: the render thread

Moving frame pacing off the logic thread is not done. It cannot be done inside this
workstream's write ownership, which covers `crates/runtime/src/{animation,frame,worker,timing}.rs`,
`graphics/renderer/command.rs`, `src/island/{motion,timings}.rs` and `src/scene.rs`, while the
frame pipeline lives in files owned elsewhere. A render thread needs these shared edits:

- `crates/runtime/src/clock.rs` (unowned): the `FrameClock` interval smoothing must ignore a gap
  that is a logic stall, not a refresh. Today one 100 ms stall moves the smoothed interval from
  16.7 ms to 33 ms (weight 0.2) and it takes about ten frames to decay, so every sample after the
  stall is drawn ahead of the present for that time. A gap far from the current interval should
  teach nothing, the way a hidden or unconfigured frame already resets the chain.
- `crates/runtime/src/wayland/redraw.rs` and `surface.rs` (`scale` stream): split the frame into a
  logic step (`run_view`, command building) and a present step, and let a render thread own the
  present step and the next frame request.
- `crates/runtime/src/graphics/gpu*` (`memory` stream): the `Gpu` is not `Send` (it holds `Rc`,
  `RefCell` and the window's `Surface`), so the present half has to become thread-safe and keep
  the Wayland commit on the connection's thread.

Until those land, `Frame` still paces one frame per requested frame callback, and a stall in the
view delays the next morph frame. No live frame-gap improvement is claimed.

## Consequences

- A reduced-motion switch takes effect during a morph, and switching back does not jump.
- A shape stops requesting frames when it is still, while content keeps its own fade guarantee.
- One motion model remains in the runtime; a render-thread spring bank must be wired, not parked
  as helpers.

## Files

`src/island/motion.rs`, `crates/runtime/src/animation.rs`, `docs/adr/next-motion.md`.
