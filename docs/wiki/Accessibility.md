# Accessibility

## Connect a screen reader

Enable the `ui` module and set `KANADE_ATSPI=1` where you start Kanade. For a manual launch, run `KANADE_ATSPI=1 kanade`.

For the [niri user service](Niri.md#startup), run `systemctl --user edit kanade.service` and add this override.

```ini
[Service]
Environment=KANADE_ATSPI=1
```

While unlocked, restart the service with `systemctl --user restart kanade.service`. Run `kanade status` and check the `at-spi` line.

| Status | What to do |
| --- | --- |
| `serving` | Check which controls your reader can reach. |
| `off` | Check the environment of the process that starts Kanade. Setting the variable in a different terminal won’t affect the service. |
| `unavailable` | Start the accessibility bus and registry, then restart Kanade. The bridge retries for only a few seconds at startup. |

## Check what the reader can reach

Run `kanade ui describe` to inspect the same controls as JSON. Each window appears as a frame. Controls expose names, roles, states and window-relative bounds.

Use `GrabFocus` on an enabled text field to request keyboard focus. Other controls can report keyboard focus, but `GrabFocus` won’t activate them. Use the `click` action on an enabled control to tap it. Panels, lists, menus and authentication controls offer no click action. A tap cannot complete a hold, such as removing a calendar event.

Clients must reread the tree to notice changes. Kanade caches it for up to a second and sends no object events. Controls missing from the tree are unavailable to the reader. AT-SPI text editing, text reading and slider value interfaces are unavailable.

The default `ui.describe = "structure"` hides user content. Switching to `"content"` exposes that content to both AT-SPI clients and `kanade ui describe`. Password text stays hidden in both modes. While locked, Kanade exposes no child windows.

## Navigate with the keyboard

Use Ctrl+F to search [Settings](Settings.md) or [Notifications](Notifications.md). In [Calendar](Calendar.md), press Tab to focus the day’s events. See [Keyboard](Keyboard.md) for more controls.

## Reduce motion and increase contrast

With `appearance.accessibility = true`, Kanade follows the desktop settings portal. Higher contrast makes the Island, Dock and banner backgrounds opaque, even with [Glass or a monitor-specific Blur finish](Appearance.md).

To reduce motion just in Kanade, set `reduced_motion = true` at the top of your [configuration](Configuration.md). A value of `false` still honors the desktop preference. To force either choice at startup, set `KANADE_REDUCED_MOTION=1` or `0`.

For input methods such as fcitx5 or IBus, the compositor must support `text-input-v3`. The lock screen and [Desk notes](Desk.md) accept keyboard input only.
