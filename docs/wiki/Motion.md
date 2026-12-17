# Motion by display

In Settings, open **Displays** and choose a monitor. Set **Animation speed**, **Spring character**, or **Reduce motion**. Choose **Inherit** to return that setting to its shared value.

For example, this configuration gives the external display a quicker, smoother Island and keeps the laptop display on short fades.

```toml
[output."DP-1"]
animation.speed = 150
appearance.motion = "smooth"

[output."eDP-1"]
reduced_motion = true
```

Speed is a percentage. At 200%, transitions take half as long. Hover delays, collapse grace periods and countdowns stay the same. The `custom` spring uses the shared `animation.damping` value.

Reduced motion snaps the Island to its new shape and fades its content. A display cannot turn motion back on when shared settings or desktop accessibility request reduced motion. `KANADE_REDUCED_MOTION=1` forces reduced motion on all displays, and `KANADE_REDUCED_MOTION=0` forces it off.
