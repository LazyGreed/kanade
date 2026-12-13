# Wallpapers

Kanade picks the wallpaper; awww draws it. The Wallpapers Surface, `kanade wallpaper set` and `kanade wallpaper shuffle` all go through the same path, so the palette, the hooks and the lock screen's backdrop follow whichever one you use.

## Setting one

```sh
kanade wallpaper set ~/Pictures/Wallpapers/quiet.png
kanade wallpaper set ~/Pictures/Wallpapers/quiet.png --output eDP-1
kanade wallpaper shuffle            # one not showing, from the folder
kanade wallpaper status             # what each output shows
```

`--output` takes an output's name, or `all`; without it every output is set. `kanade wallpaper shuffle` picks a wallpaper of the folder none of the outputs show, from the focused output when `wallpaper.per_monitor` is on.

The Wallpapers Surface lists the folder, searches by file name, previews the picture the ring is on and sets it with Enter. It opens from IPC, a keybind or the Launcher.

The folder is `wallpaper.directory`, else `~/Pictures/Wallpapers`. It is filled once from the Favorites list when it is empty, and left alone after that.

## Stills and moving files

A still image (`bmp`, `gif`, `jpeg`, `jpg`, `pbm`, `pgm`, `png`, `pnm`, `ppm`, `svg`, `tga`, `tif`, `tiff`, `webp`) is decoded and drawn by awww.

A GIF, an APNG or a video can move. With `wallpaper.moving = true` (off by default) Kanade draws it itself, on a window of its own per output over awww's still. The name never decides: the first bytes do. Anything that is not a moving file stays with awww exactly as before.

A video is shown by awww as its poster frame, its first picture, while Kanade plays the video itself. The poster is made once by the local `ffmpeg` and kept in `$XDG_CACHE_HOME/kanade/wallpaper` (default `~/.cache/kanade/wallpaper`), readable by you only and bounded to 32 pictures and 256 MiB. The palette, hooks, the login screen's sync and the lock screen's backdrop get the poster, since they cannot read a video; the moving window gets the video's own path. A poster names the video it came from, so the picker still marks the video after a restart. Install `ffmpeg` to use videos.

Moving files are bounded before a picture is drawn: an in-memory GIF or APNG over 64 MiB or with more than 3000 pictures stays with awww, and any picture larger than the runtime draws is refused. Videos are streamed, not read whole, and only the local file is ever given to the decoder: no network address, no pipe, no shell.

## While it is not looked at

A moving wallpaper pauses, keeping the picture on screen, while the session is locked, while the compositor's overview is open, and on an output covered by a fullscreen or maximized window. It draws no frame at all while paused.

With reduced motion (`reduced_motion = true`, or the desktop's preference when `appearance.accessibility` is on) a wallpaper change swaps at once instead of fading.

## Limits

Only GIF, APNG and video containers ffmpeg reads move. A video plays at its own rate, up to 60 frames a second; a faster file is capped there rather than slowed. A video with a rotation flag is drawn as stored, not as a phone would show it. A video's tile and preview show its cached poster; before one is cached they show as a picture that cannot be decoded. A window that fills an output but is transparent pauses the moving wallpaper too, which costs one late picture, not a visible change.

A file that cannot be decoded leaves the wallpaper that was there, in awww and in the moving window, and is reported once. The path is never printed in the moving wallpaper's notice.

See [ADR 0144](../adr/0144-moving-wallpaper.md).
