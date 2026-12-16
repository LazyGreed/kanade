# Lock screen

Set the clock and top-right widgets in the existing `[lock]` section of your [configuration](Configuration.md).

```toml
[lock]
placement = "left"
clock_layout = "stacked"
clock_size = 96
widgets = "both"
```

Choose `left`, `center` or `right` for `placement` to move the clock, player, account and password field together. `auto` (the default) keeps the centered layout. On narrow screens the column moves toward the center to fit. The notification count and widgets stay in the top-right corner.

Choose a clock layout with `clock_layout`.

- `classic` puts the date above the time.
- `stacked` puts hours above minutes, with AM or PM beside the minutes in 12-hour mode.
- `compact` puts a smaller clock above the date.

`clock_size` accepts 64 to 112 logical pixels. The clock shrinks to fit narrow screens.

Choose `none`, `battery`, `weather` or `both` for `widgets`. The notification count stays independent. Widgets disappear when there is too little room or no reading.

Weather shows only the temperature in `weather.units`. The Weather module must be enabled and have a fresh forecast for `weather.location`. The lock screen reads the in-memory forecast without requesting an update. The settings preview uses sample readings.

## Clock and background effects

These switches under `[lock]` are off by default.

- `depth = true` lets a wallpaper subject cover the bottom fifth of each row of clock digits.
- `animated = true` moves a band of accent color across the backdrop. The wallpaper itself stays still.
- `spectrum = true` shows audio levels while the visible player is playing. The bars reflect the default PipeWire output. Setting `media = "off"` hides the player and bars.

To mark a foreground subject, save a transparent PNG beside your wallpaper. For `ridge.jpg`, use `ridge.jpg.depth.png` with the same pixel dimensions. Leave the sky transparent and the ridge opaque. Only alpha matters. Kanade crops the two images together and keeps the date and AM/PM visible. If the mask is missing, unreadable, fully opaque or the wrong size, the clock stays unobstructed. A solid backdrop has no depth effect.

[Reduced motion](Accessibility.md#reduce-motion-and-increase-contrast) keeps clock depth but disables the moving color and spectrum. Settings uses sample hills and a matching mask for its still preview.

The clock holds its opening size until the compositor confirms the lock, then settles to your chosen size over 240 milliseconds. After the compositor confirms the unlock, a tint drawn from your theme fades away over 240 milliseconds. Reduced motion skips both animations.
