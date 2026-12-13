# Dictation

**Dictation sends audio to Google's Gemini API.** Kanade keeps the recording in memory and sends it in one request when you stop. On the free tier, Google may use submissions to improve its products and human reviewers may see them. Keep passwords and confidential material out of dictation. Check the terms for your key before enabling it.

## Set up the microphone and key

You'll need PipeWire's `pw-record`, a Secret Service keyring, `wl-copy` from wl-clipboard and a network connection. Install `wtype` for automatic typing or pasting.

1. Create a key in [Google AI Studio](https://aistudio.google.com/apikey). Run `kanade dictate key` and enter it at the hidden prompt. Kanade also accepts the key on standard input and stores it in the keyring.
2. Run `kanade dictate consent` in a terminal. Read the disclosure and type `I agree` to accept it.
3. Set `dictation = true` under `[modules]` in your [configuration](Configuration.md) and restart Kanade. Run `kanade dictate status` and check for `ready`.

## Record and cancel

Run `kanade dictate toggle` once to start and again to stop and send. For a niri shortcut, add this inside `binds`.

```kdl
Mod+Alt+Y { spawn "kanade" "dictate" "toggle"; }
```

For push-to-talk, send `kanade dictate down` on press and `kanade dictate up` on release. A release only stops a recording started with `down`. The Island shows elapsed time. The microphone dot also requires the `privacy` module and `privacy.indicators = true`.

At 120 seconds, Kanade stops and sends automatically. Run `kanade dictate cancel` before stopping to discard the audio. Locking also cancels an active recording. Once transcription starts, Cancel or Discard drops the result. It can't recall audio already sent. Wait for the result or discard it before starting again.

## Choose where the text goes

The default `copy` mode leaves the transcript on the clipboard. Clipboard history may keep a copy. To type into the original window instead, add this configuration.

```toml
[dictate]
insert = "type"
never_in = ["org.keepassxc.KeePassXC"]
```

`type` sends one line with control characters replaced by spaces. `paste` copies that line and sends Ctrl+V. For terminals that require Ctrl+Shift+V, choose `type` or paste manually.

Use app IDs from `niri msg windows` for `never_in`. For both automatic modes, a listed app, a changed or unknown window, a locked session or a missing `wtype` causes Kanade to copy the text with a sensitive flag instead. Clipboard managers can ignore that flag. Focus can still move after the final check, so use `copy` if you need to choose the destination yourself.

Run `kanade dictate forget` to delete the key and withdraw consent.
