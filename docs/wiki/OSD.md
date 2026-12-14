# On-screen display

The Island on the focused output shows volume, microphone mute, screen brightness and keyboard backlight changes. Hold a level key to update the same readout. A muted speaker or microphone keeps its saved level. Automatic microphone gain changes stay quiet.

While a Peek or panel is open, a floating readout leaves it in place. If a shortcut sets a level outside Kanade, run `kanade osd volume` or `kanade osd brightness` after the shortcut. The corresponding audio or brightness module must be enabled.

## Device changes

Connecting or disconnecting power or a Bluetooth device, switching sound output or joining Wi-Fi shows a brief message. Hover for details such as a reported battery percentage or the previous audio output. Kanade treats the first reading as a baseline. A device already connected at startup stays quiet.

## Settings

| [Configuration key](Configuration.md) | Effect |
| --- | --- |
| `timings.osd` | Sets the readout duration in milliseconds. Device messages last three times as long. |
| `island.device_events` | Set to `false` to hide device messages while keeping level feedback. |
| `osd.layout` | Set to `false` to hide keyboard layout switches. |
| `reduced_motion` | Set to `true` to skip the device animation and snap levels into place. See [Accessibility](Accessibility.md). |
