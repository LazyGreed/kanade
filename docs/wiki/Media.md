# Media

Run `kanade media open` and select a player. If the player supports seeking, drag the timeline or focus it and press Left or Right to move five seconds.

With Audio enabled, choose **Output →** beside the volume slider to cycle through system playback devices. This changes the default for all apps that follow it. To route one stream, use the [Quick Settings mixer](Quick-Settings.md#sound-and-brightness).

In the [Island](Island.md) Peek, drag the timeline to seek in the active track, even if you selected another player in Media. The player must support seeking and report a duration. When there’s room and Audio is enabled, click the speaker to mute or unmute system sound.

## Queue

Choose **Queue** to browse two tracks at a time. Use **Earlier** and **Later** to change pages. Select a track to ask the player to jump to it. **Back** returns to the player list.

The button appears only when the player reports an MPRIS track list and allows control. **Queue unavailable** means Kanade couldn’t read the list. **Queue empty** means the player returned no tracks.

## Album art and visualizer

With the Blur finish, the play button and current lyric use the cover’s accent. Kanade adjusts the color for contrast and uses a neutral color for gray or missing artwork. When you switch players, the previous cover and accent clear without a fade.

While a track plays, the cover in the Island and Media controls pulses with the bass. The meter appears in the compact Island and in the full player. Media Peek omits it so the track title gets full width. It follows the default PipeWire output, including sound from other apps. It uses the output monitor and never opens a microphone. During silence or while Kanade reconnects, the meter rests at its minimum height.

Search Settings for **Media visualizer**. Choose `bars` or `audio` for four frequency bands, `wave` for a wave, or `dots` for bass, mids and treble. Choose `off` or enable [reduced motion](Accessibility.md) to stop the pulse and meter capture.

## Synced lyrics

Lyrics start off. Search [Settings](Settings.md) for **Synced lyrics** or add this to your [configuration](Configuration.md).

```toml
[media]
lyrics = "local"
```

Put `song.lrc` beside `song.flac`. The player must report the local file URL over MPRIS. Kanade highlights the current line. When live audio is available, the visualizer sits beside that line and shares its color. During pauses and lyric gaps, the playback indicator returns to the title. A thin line underneath shows how far playback has advanced toward the next timestamp. It freezes on pause and disappears during timed gaps, after the final timestamp, or with reduced motion enabled.

Click a timed line to jump to it, or select it with the arrows and press Enter or Space. Lines are selectable only if the player supports seeking and the timestamp falls before the track ends. Switching players clears lyric focus, even if both songs have a line at the same time.

Choose `"lrclib"` to allow online lookup. While Media is open and the track is playing, a local and cache miss sends the title, artist, album and duration to LRCLIB over HTTPS. Results are cached under `$XDG_CACHE_HOME/kanade/lyrics`. Choose `"off"` to disable lookups.
