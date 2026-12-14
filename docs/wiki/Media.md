# Media

Run `kanade media open` and select a player. If the player supports seeking, drag the timeline or focus it and press Left or Right to move five seconds.

## Synced lyrics

Lyrics start off. Search [Settings](Settings.md) for **Synced lyrics** or add this to your [configuration](Configuration.md).

```toml
[media]
lyrics = "local"
```

Put `song.lrc` beside `song.flac`. The player must report the local file URL over MPRIS. Click a timed line to jump to it, or select it with the arrows and press Enter or Space. Lines are selectable only if the player supports seeking and the timestamp falls before the track ends.

Choose `"lrclib"` to allow online lookup. While Media is open and the track is playing, a local and cache miss sends the title, artist, album and duration to LRCLIB over HTTPS. Results are cached under `$XDG_CACHE_HOME/kanade/lyrics`. Choose `"off"` to disable lookups.
