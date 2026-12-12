# Gestures

Draw a stroke on screen, run a Kanade verb. `kanade gesture` covers the focused output with a layer that takes the pointer; draw one stroke with the left button held, and on release the stroke is matched against your recorded gestures. A match runs the verb `gestures.<name>` maps it to. The `gesture` Module is on by default.

Escape, a right click, 8 seconds without a stroke, or the session locking closes the overlay. Running `kanade gesture` again while it is open closes it too. It is refused while locked, and before any gesture is recorded.

## Record a gesture

```sh
kanade gesture record check     # draw the same gesture three times
kanade gesture list             # each recorded gesture and the verb it runs
kanade gesture forget check     # remove it
```

`record` opens the overlay and asks for the same stroke three times, each within 8 seconds. It stores the three strokes in `$XDG_STATE_HOME/kanade/gestures.toml` (default `~/.local/state/kanade/gestures.toml`), readable by you only, replacing a gesture of that name. Up to 64 gestures are kept. A name is 1 to 32 letters, digits, `-` or `_`. When the gesture has no action yet, `record` prints what to add to the config.

The file is outside input: Kanade reads it whole or refuses it with the reason, and never writes over a refused file.

## What a gesture runs

```toml
[gestures]
check = "island collapse"
circle = "launcher open"
```

`gestures.<name>` is a Kanade verb, never a shell command ([Configuration](Configuration.md)). It is set in config files only: `kanade config set` and Settings refuse it. Verbs that wait on you (`dmenu`, `capture color`), run a program (`activity run`), belong to a program's own Activity, or end the session are refused when the config is read. To run your own command, use a [hook](Live-Activities.md) or a verb that does.

## Matching

Recognition is the $1 unistroke recognizer: one stroke, 64 resampled points, compared at the best rotation within 45°. A stroke under 60 px long matches nothing.

- Start and direction matter: a circle drawn clockwise is not one drawn counterclockwise.
- Turning is forgiven, so a line drawn in any direction matches a line; one gesture cannot be a line up and another a line across.
- A gesture of several strokes is not supported.
- A match must score at least 0.85 and lead the next best by 0.04. Two near-equal gestures are ambiguous, and a stroke that matches nothing shows `No gesture` on the Island.

The trail fades over 350 ms, or 80 ms with reduced motion, after the overlay hands the pointer and keyboard back. A verb that needs keyboard focus runs just after that, which is untested on every compositor setup.

See [ADR 0105](../adr/0105-gesture-recognizer.md), [ADR 0106](../adr/0106-gesture-templates-in-state-actions-in-config.md) and [ADR 0107](../adr/0107-gesture-verbs-run-through-the-socket.md).
