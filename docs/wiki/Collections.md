# Rotate wallpapers per monitor

Run `kanade wallpaper status` to find the output names. In `~/.config/kanade/config.toml`, add the absolute path of a local manifest under `[wallpaper]`. Replace `/home/ana` with your home directory.

~~~toml
[wallpaper]
collections = "/home/ana/.config/kanade/collections/rotation.toml"
~~~

Create that file in the subdirectory. Kanade treats top-level TOML files in the config directory as shell settings.

~~~toml
[outputs."eDP-1"]
interval_seconds = 900
folder = "/home/ana/Pictures/Landscapes"

[outputs."DP-1"]
interval_seconds = 3600
files = ["morning.png", "evening.jpg", "/home/ana/Pictures/night.webp"]
~~~

Use one table per output, up to 16. Each requires an integer interval from 10 to 86400 seconds and exactly one source. Paths can be absolute or relative to the manifest. Use literal paths without shell variables or tildes.

- `folder` scans up to 4096 entries at each turn, skips subdirectories and sorts by filename.
- `files` takes 1 to 512 paths in playback order. Repeated paths count once.

Kanade skips hidden and missing files. Supported extensions are jpg, jpeg, png, webp, gif, bmp, svg, tif and tiff, in any case. Each turn skips the current image and prefers a path unused by other monitors. An empty collection leaves the wallpaper in place.

Rotation starts about five seconds after the output connects or its collection changes. Unlisted monitors keep their wallpapers. Collections target named monitors even with `per_monitor = false`. Kanade pauses new requests while locked and skips missed turns. A manual choice lasts until the next turn.

Keep the manifest within 64 KiB. Kanade checks for changes every 30 seconds or sooner. An unreadable or invalid manifest pauses all rotations and logs the error. Remove `collections` from the shell settings to stop rotation. The [wallpaper module and awww](Wallpapers.md) must be available.
