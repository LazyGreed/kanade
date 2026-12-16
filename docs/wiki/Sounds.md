# Interaction sounds

The shell can play a short rising tone when a surface opens, a falling tone when it closes and a shorter tick when a switch changes. Interaction sounds start muted. To try a low volume, set this key in the existing `[shell]` section of your config.

```toml
[shell]
interaction_volume = 25
```

Use a whole percentage from 0 to 100. Set it to 0 to mute the cues. This setting leaves notification sounds and system volume unchanged.

Kanade generates each tone in memory and sends it to `pw-play`. Without that helper, during Do Not Disturb or while the session is locked, interactions stay silent. Within 150 ms of a cue, Kanade skips further cues.
