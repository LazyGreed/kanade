# Lock screen

Set the clock and top-right widgets in the existing `[lock]` section of your [configuration](Configuration.md).

```toml
[lock]
clock_layout = "stacked"
clock_size = 96
widgets = "both"
```

- `classic` puts the date above the time.
- `stacked` puts hours above minutes, with AM or PM beside the minutes in 12-hour mode.
- `compact` puts a smaller clock above the date.

`clock_size` accepts 64 to 112 logical pixels. The clock shrinks to fit narrow screens.

Choose `none`, `battery`, `weather` or `both` for `widgets`. The notification count stays independent. Widgets disappear when there is too little room or no reading.

Weather shows only the temperature in `weather.units`. The Weather module must be enabled and have a fresh forecast for `weather.location`. The lock screen reads the in-memory forecast without requesting an update. The settings preview uses sample readings.
