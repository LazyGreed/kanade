# Wallpapers

Run `kanade wallpaper open`, type part of a filename, then select a picture and press Enter. The picker reads `~/Pictures/Wallpapers` by default and skips subfolders. To change the folder, set `directory` under `[wallpaper]` in your [configuration](Configuration.md).

If the folder is missing or empty on first use, Kanade downloads the Favorites collection from `ItsTerm1n4l/Wallpapers` on GitHub. Put your own images in the folder first to skip the download. Emptying it after a successful download won't trigger another one.

## Choose a monitor

```sh
kanade wallpaper status
kanade wallpaper set "$HOME/Pictures/Wallpapers/quiet.png" --output eDP-1
kanade wallpaper shuffle --output all
```

Use an absolute path and an output name from `status`. Without `--output`, `set` changes every monitor. By default the picker changes its own monitor and `shuffle` changes the focused monitor. Set `per_monitor = false` under `[wallpaper]` to change all monitors with either action.

Kanade uses `awww` for still images. If nothing changes, check `kanade doctor` and make sure `awww-daemon` is available. Kanade needs `setpriv` from util-linux to start the daemon itself.

## Play a GIF, APNG or local video

```toml
[wallpaper]
moving = true
```

Install `ffmpeg` and `ffprobe` for video. Choose a local file such as an MP4 or WebM. Kanade plays it at up to 60 frames per second and ignores rotation metadata. If a phone video appears sideways, rotate the frames before setting it.

The first video frame becomes the still image for `awww`, the palette, [Hooks](Hooks.md), the lock screen and [SDDM](SDDM.md). A preview may be blank until Kanade makes this image. The private cache under `$XDG_CACHE_HOME/kanade/wallpaper` holds up to 32 posters and 256 MiB.

Kanade pauses playback while locked, in the overview or behind a fullscreen or maximized window, even a transparent one. GIFs and APNGs over 64 MiB or 3,000 frames stay with `awww`. If decoding fails, Kanade leaves the still image visible.
