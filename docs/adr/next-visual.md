# The dot matrix carries Controls' and the Launcher's numbers

Status: proposed. The visual slice of the next release's Surface polish; reviewed with this
stream.

## Context

The Desk's clock already draws its time as seven rows of round dots, a Nothing-inspired matrix
(`src/desk.rs`): a digit is a 5x7 bitmap, a dot a circle on a fixed pitch. Nothing else in the
shell used it. Controls read its levels out as small tabular text, and the Launcher drew a
calculator's answer as an ordinary row title. The clock's matrix was private to `desk.rs`, so no
other Surface could draw in the same language without copying it.

The shell is one visual language across Surfaces: monochrome ink from the theme roles, a strict
grid, dots where a value or a state is small. Controls and the Launcher were the two Surfaces
where a number is the point, and they were the two that did not speak it.

## Decision

- **`theme::dots` is the matrix.** It holds the glyphs the Surfaces read out (the digits, a
  decimal point, a percent, a sign, an exponent's `e`, a degree) as `[u8; 7]` rows, `draw` turning
  text into dot positions and a column count, and `text` building the `Canvas` of circles at a
  pitch and radius in an ink. It is a design token like the type sizes and radii, not a widget.
- **A glyph it has not got is none.** `draw` and `text` return `None` for a character outside the
  matrix, and every caller keeps its text in that case. Nothing is silently cut or replaced by a
  box, so a unit name, a letter or a future format still reads.
- **Controls reads its levels out in it.** The speaker, screen and microphone levels, and each
  app's, draw their percent as dots right-aligned in one 17-column room (the width of "100"), so
  one, two and three digits keep their edge lined up as tabular text did. The capsule slider, its
  drag, the wheel and the semantics are unchanged; the room it leaves the slider is the only
  layout change.
- **The Launcher reads a calculator's answer out in it.** `Mark::Dots` says an answer is a value:
  its tile keeps the `=` sign, and its title is drawn as dots at a larger pitch while every glyph
  is in the matrix and the dots fit the row past the mark and the return keycap. Otherwise the
  title is the elided text it was. The row's semantics still carry the value as its content.
- **Accessibility is not the dots' job.** A dot readout is decoration over what already says the
  value: the slider's level, the row's content. It adds no animation, keeps the theme's contrast
  (`on_surface_variant`, `on_surface`), and falls back to text rather than showing less.
- **The Desk's clock keeps its own matrix for now.** `src/desk.rs` is outside this stream's
  ownership; it should move onto `theme::dots` in a follow-up, and the two tables are identical
  for the digits they share.

## Alternatives

**A dot alphabet, for headings and titles too.** A 5x7 uppercase set would let section headings
and the Controls title speak the language fully, but small dot letters read worse than the text
they replace, and headings carry meaning a low-vision reader needs. Rejected: the matrix stays
where it shows a number, which the text or the slider also gives.

**Keep the matrix private in each Surface.** Two or three copies of the same digit table drift,
and a fix to one glyph would miss the others. Rejected.

**Move the clock's table into `theme` in this change.** It is the right end state, but it edits a
file another stream owns. Deferred, recorded above.

**Draw the dot readout at the text's size to keep the slider wide.** At 12 px the dots would be
sub-pixel and mushy. The readout takes its room from the slider instead, which still has most of
the row.

## Consequences

- Controls' number room grows from 24 px to 42.5 px, so its sliders are narrower by that much;
  the Audio sub-surface's bar follows.
- A dot readout is less crisp than text on a 1x output. It was not run on the user's session in
  this stream: the matrix's geometry, its boundaries and the fallbacks are unit-tested, but the
  look at 1x and 2x is E2E and unverified here.
- `Mark::Dots` is a rendering hint, not a new kind of answer: ranking, actions and copying are
  unchanged, and a provider that never sets it draws as before.
- The clock and the Surfaces can diverge until the clock moves onto the shared table.
