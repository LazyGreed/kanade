# Media

Run `kanade media open` and select a player. If the player supports seeking, drag the timeline or focus it and press Left or Right to move five seconds.

## Album art and visualizer

While a track plays, the cover in the Island and Media controls pulses with the bass. The meter follows the default PipeWire output, including sound from other apps. It uses the output monitor and never opens a microphone. If capture is unavailable, the cover and meter hold still.

Search Settings for **Media visualizer**. Choose `bars` or `audio` for four frequency bands, `wave` for a wave, or `dots` for bass, mids and treble. Choose `off` or enable [reduced motion](Accessibility.md) to stop the pulse and meter capture.

## Synced lyrics

Lyrics start off. Search [Settings](Settings.md) for **Synced lyrics** or add this to your [configuration](Configuration.md).

```toml
[media]
lyrics = "local"
```

Put `song.lrc` beside `song.flac`. The player must report the local file URL over MPRIS. Click a timed line to jump to it, or select it with the arrows and press Enter or Space. Lines are selectable only if the player supports seeking and the timestamp falls before the track ends.

Choose `"lrclib"` to allow online lookup. While Media is open and the track is playing, a local and cache miss sends the title, artist, album and duration to LRCLIB over HTTPS. Results are cached under `$XDG_CACHE_HOME/kanade/lyrics`. Choose `"off"` to disable lookups.
