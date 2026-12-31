# Wallpapers

Put pictures in `~/Pictures/Wallpapers` before you open the picker. Kanade skips subfolders. To use another directory, set `directory` under `[wallpaper]` in your [configuration](Configuration.md).

If the folder is missing or empty on first use, Kanade downloads the Favorites collection from `ItsTerm1n4l/Wallpapers` on GitHub. Emptying it after a successful download won’t trigger another one.

Run `kanade wallpaper open` and type part of a filename. Move between pictures to preview them behind the grid, sized to the monitor's physical pixels (with 6% parallax headroom when enabled). Kanade hides the preview while locked, in the overview or over a fullscreen window. To try the transition without changing the wallpaper, highlight a different picture and click **Preview** or press Ctrl+P. This requires a current wallpaper and enabled transitions. Press Ctrl+P again to replay the effect. Moving to another picture cancels the preview, and transition trials reuse the cached monitor-sized cover. Reduced motion disables transition previews. Press Enter on a picture to set it. The picker stays open so you can try another.

## Choose a monitor

```sh
kanade wallpaper status
kanade wallpaper set "$HOME/Pictures/Wallpapers/quiet.png" --output eDP-1
kanade wallpaper shuffle --output all
```

Replace `eDP-1` with an output from `status` and use an absolute image path. Check the target before running `set`.

| Action | Default target |
| --- | --- |
| `kanade wallpaper set` without `--output` | Every monitor |
| Enter in the picker | The monitor showing the picker |
| `kanade wallpaper shuffle` | The focused monitor |

Set `per_monitor = false` under `[wallpaper]` to make the picker and `shuffle` change every monitor.

Kanade uses `awww` for still images. If nothing changes, check `kanade doctor` and make sure `awww-daemon` is available. Kanade needs `setpriv` from util-linux to start the daemon itself.

## Animate a change

Click **Default** in the picker footer or press Ctrl+T to cycle through **Ripple**, **Dissolve** (crossfade), **Radial** (a circle opening from the selection) and **Default**. Ctrl+P previews the choice. Enter and Shuffle use it for this visit. Reopening the picker restores each monitor’s configured transition. The control appears only when transitions are enabled.

```toml
[wallpaper]
transition = "ripple"
transition_duration = 900
```

Choose `contagion`, `outline`, `ripple`, `liquid`, `ink`, `pixelate`, `burn` or `depth`. With `random`, each targeted monitor picks one of these eight effects independently. Two monitors may pick the same effect. Kanade also renders the classic `simple`, `fade`, `wipe`, `grow` and `outer` effects behind the open picker. Select a classic effect by name to use it.

Effects with an origin, including `grow` and `outer`, use the center of the selected thumbnail or Shuffle button. Command-line changes use the center of each monitor. The duration is in milliseconds. Transitions work with `moving = false`. Reduced motion switches images immediately.

Kanade scales both pictures to cover each monitor and starts the effects together. Select the previous picture during a change to run the effect backwards from its current position. You can also choose a third picture before the effect finishes.

If one monitor has no usable previous picture, it switches immediately while the others animate. If Kanade cannot prepare any transition, for example because the pictures exceed the decode budget, `awww` runs the selected classic effect or fades for the other effects.

## Add desktop effects

These options under `[wallpaper]` work with still pictures and moving backgrounds. Enable them separately or together.

- `parallax = true` crops the edges slightly so the picture can shift.
- `glow = true` adds a soft spot of light.
- `gradient = true` generates a moving tint from the shell colors. Its clear center drifts as the gradient rotates. You can use it over a still photo without enabling video playback.

The shift and glow follow the pointer inside the picker and the active workspace when the picker closes. [Reduced motion](Accessibility.md#reduce-motion-and-increase-contrast) disables all three effects.

## Pause desktop motion

In the wallpaper picker, click **Pause motion** or press Ctrl+M to pause playback and desktop effects on all monitors. Click **Resume motion** or press Ctrl+M again to resume. With multiple monitors, click **Pause here** or press Ctrl+D to freeze only the display showing the picker. Use **Resume here** or Ctrl+D to restart it. Resuming all monitors leaves individually paused displays frozen. Closing the picker keeps your choices until you restart Kanade.

With the power module enabled, Kanade pauses automatically in Power Saver. With the battery module enabled, it also pauses when the battery is draining at or below the configured `battery.low` percentage. The picker shows the reason beside search. Motion resumes when both conditions clear, unless you paused it yourself. The current video frame and gradient stay visible. Parallax and glow switch off during the pause.

## Play a GIF, APNG or local video

```toml
[wallpaper]
moving = true
```

Install `ffmpeg` and `ffprobe` for video. Choose a local file such as an MP4 or WebM. Set a different file on each monitor with `--output`. Changing one monitor leaves playback on the others running. Kanade plays it at up to 60 frames per second and ignores rotation metadata. If a phone video appears sideways, rotate the frames before setting it.

Check the first frame before choosing a video. Kanade uses it for `awww`, the palette, [hooks](Hooks.md), the lock screen and [SDDM](SDDM.md). Highlight a video to extract its first frame in the background without setting it. A play icon marks videos waiting for a poster. If you move through several videos, Kanade finishes the current extraction and skips ahead to the latest selection. Kanade keeps applied posters in `$XDG_CACHE_HOME/kanade/wallpaper` and previews in `$XDG_CACHE_HOME/kanade/wallpaper-previews`. Each private cache holds up to 32 posters and 256 MiB. Browsing cannot evict an applied poster.

Kanade pauses playback while locked, in the overview or behind a fullscreen or maximized window, even a transparent one. GIFs and APNGs over 64 MiB or 3,000 frames stay with `awww`. If decoding fails, Kanade leaves the still image visible.
