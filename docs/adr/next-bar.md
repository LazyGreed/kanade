# 163. The bar is a presentation of the one Island core

Status: proposed. Amends ADR 0001 (one window, the body morphs in a fixed canvas) in how wide that body may be, and ADR 0031 (the Dock merges where it shares an edge) in which merge a bar keeps.

## Context

CONTEXT.md fixes the shape of the shell for v0.1: the Island is the one core, and a core is where Activities, Surfaces, the Dock, Banners, the OSD and the privacy dots are drawn. A user will be able to pick another core, a bar among them, but v0.1 has only the Island and no core switch. The Island at Rest is a pill around its content, 148 px wide, whatever the output: a clock, a battery, and the time's Peek on hover.

A bar is a different way for the same shell to stand along an edge: long across the output, one line tall, the clock at one end and the state of things at the other, with the same Activities, Surfaces, Dock and dots inside it. Building it as a second core would duplicate the Island's scene, its input and its merge with the Dock for a look that is a different body shape. It is a presentation of the Island instead.

## Decision

- **`bar.on`, off by default**, makes the Island's small forms draw as a bar along its edge. `bar.width`, whole percent 30 to 100, default 100, is how much of the output's width it spans, on each output it is set for (`per_output`). Off, nothing changes: the pill is the shell as it was.
- **Only along a top or bottom edge.** Along a left or right edge the upright forms stand as they are; the bar is a horizontal form.
- **The body is the bar.** Rest and the Tray strip stretch the Island's own spring pose to the bar's width, by how much of the form has arrived: the bar grows out of the pill and back into it with the existing morph, no second spring and no new Presentation. The widened body is what the pane, the input region, the dismiss backdrop and the Dock's merge are computed from, through the one `Scene` that already answers for them. Surfaces and the Compact forms of Activities keep their own shapes.
- **Content, one line:** the time, a dot rhythm and the date at the leading end; the battery at the trailing one; the privacy cluster at the trailing end of the body as always, its room taken from the form as it is from the pill. The rhythm is three small dots, all muted but for one accent at most, which marks a battery charging, low or critical. Nothing-inspired: dots carry the rhythm, color is scarce.
- **The canvas widens with the bar**, no wider than the output, so the Island is still one window per output (ADR 0001, ADR 0030) and the body sits in it as `island.align` says.
- **Merged with the Dock, the bar keeps the Dock's whole row under it**: the merge is a Crown, or a Fold while the Dock autohides, whatever `dock.merge` named. A Keystone parts the icons around the Island's body, which a bar as wide as the output would push off it. The plate, the pane's union and the icons are the Dock's own code path, re-laid each frame from the body, so the transition between the bar and the Dock is the spring already there.
- Interaction is the Island's: the pointer on the bar peeks the Tray, a click opens Controls, a right click pins or peeks, the wheel is the Island's. No target is added.

## Consequences

- `bar.on` and `bar.width` join the Island's settings, the Settings window's registry and `kanade config defaults`; the Configuration wiki page shows them.
- The merged window is as wide as the output while a bar is in it, and its plate is the Dock's row under a much wider body: a T, united by the same smooth minimum.
- A bar reserves the same strip as the pill (its thickness), not its width.
- The registry tests in `src/config/tests.rs` and `src/settings/layout.rs` list every key, so they need the two new keys and their Settings rows in the same change as any new setting.
- E2E on a real session is what proves the look; the unit tests cover the width's bounds and the merge choice.

## Alternatives

**A second core drawing a bar.** The core switch is out of scope for v0.1, and it would duplicate the scene, input and merge for a different body shape.

**A separate bar window beside the Island.** Two panes in one place read as a clash, the reason ADR 0031 merged the Island and the Dock; one body that stretches keeps one pane.
