# 163. The interface scale is per output

Status: accepted. Refines [ADR 0091](0091-ui-scale-at-the-runtime-seam.md) (the UI scale is applied once, at the runtime's scale seam), which left a per-output scale for when a window carried its own.

## Context

ADR 0091 gave the shell one `appearance.scale` for every output, on top of each output's own compositor scale. A desk with a small laptop panel beside a large monitor wants different sizes on each: a scale that makes text readable on the television is cramped on the laptop. Every key the config can set per output already reaches a view through `Config::on(output)`; the scale is the one that stopped at the runtime's single global.

## Decision

- `appearance.scale` is a per-output key: `[output."<name>"] appearance.scale = 125` overrides the global one for that output, as any other per-output key does. An output with no override takes the global scale.
- The runtime keeps a global scale and a scale per output name (`ui_scale`, `ui_scale_on`, `set_ui_scales`). A window takes the scale of the output it is on; a context tied to no output, like a normal xdg window, takes the global one. `set_ui_scales` replaces the whole per-output map, so an override removed from the config stops applying on the next reload.
- Everything ADR 0091 routed through the seam is per window: drawing, the virtual size the view lays out in, layer sizes, margins, exclusive zone, input and blur regions, the pointer and drag positions, the text input's caret, and the `Monitor` a per-monitor view gets. The output's own compositor scale is unchanged.
- Startup sets the global and per-output scales before the runtime opens its first window. A reload compares the resolved scales and, when any changed, replaces them; the event loop adopts the whole map at its next wake, republishes the monitors, and draws every window again, so one frame never mixes two scales.
- Fullscreen tile comparison and the area capture picker ask for the scale of the monitor they are about, not the global one.
- The lock screen crate still does not read the scale.

## Consequences

- A normal window keeps the global scale; it belongs to no output.
- The `Monitors` Service and each `Monitor` stay in the virtual space of their own output, so a per-monitor view lays out against the output it is on.
- Checked by unit tests for the runtime's scale resolution and the config's per-output routing; the look, the pointer and the live resize are for a live session.
