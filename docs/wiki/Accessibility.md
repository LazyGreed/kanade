# Accessibility

## Connect a screen reader

Enable the `ui` module and set `KANADE_ATSPI=1` in the environment that starts Kanade. If you start Kanade by hand, use `KANADE_ATSPI=1 kanade`. If you use the user service, run `systemctl --user edit kanade.service` and add this override.

```ini
[Service]
Environment=KANADE_ATSPI=1
```

Restart the service with `systemctl --user restart kanade.service`, then run `kanade status`. Look for `at-spi: serving`. If it says `off`, check the startup environment. If it says `unavailable`, make sure the accessibility bus and registry are running, then restart Kanade. The bridge retries for only a few seconds at startup.

## Check what the reader can reach

Run `kanade ui describe` to inspect the same controls as JSON. Each window appears as a frame. Controls expose names, roles, states and window-relative bounds. Clickable controls offer a `click` action. A tap cannot complete a hold, such as removing a calendar event.

Clients must reread the tree to notice changes. Kanade caches it for up to a second and sends no object events. Controls missing from the tree are unavailable to the reader. AT-SPI text editing, text reading and slider value interfaces are unavailable.

The default `ui.describe = "structure"` hides user content. Switching to `"content"` exposes that content to both AT-SPI clients and `kanade ui describe`. Password text stays hidden in both modes. While locked, Kanade exposes no child windows.

## Reduce motion and increase contrast

With `appearance.accessibility = true`, Kanade follows the desktop settings portal. Higher contrast makes translucent Island, Dock and Banner backgrounds opaque. To reduce motion independently, set `reduced_motion = true` at the top of your [configuration](Configuration.md). Setting it to `false` still honors the desktop preference. `KANADE_REDUCED_MOTION=1` or `0` overrides both settings.

For input methods such as fcitx5 or IBus, the compositor must support `text-input-v3`. The lock screen and [Desk notes](Desk.md) accept keyboard input only.
