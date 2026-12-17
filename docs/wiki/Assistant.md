# Local assistant

Type `ask: quiet time then dim the screen` in the Launcher. Review the proposed steps and confirm to run them. The built-in matcher handles up to four actions separated by `then` without a language model.

## Optional offline classification

Install llama.cpp with `llama-completion` on the shell's PATH, or use an older `llama-cli` that supports offline raw completion. Set `KANADE_LAUNCHER_MODEL` in Kanade's startup environment to the absolute path of a trusted local GGUF file. Symlinks are skipped. Leave the variable unset to disable inference. Kanade never downloads models.

Try `ask: soften the audio please`. After a short typing pause, an unfamiliar single request goes to the local process as a command-line argument. Other local processes with access to its arguments may see the request. The model can suggest toggling Do Not Disturb, caffeine or night light, or raising or lowering volume or brightness. Check the preview carefully, especially for toggles.

Only enabled actions can appear. Changing the request cancels inference. If the program or model is missing, the reply is invalid, or inference exceeds 15 seconds, use a built-in phrase such as `ask: quieter`. Requests joined by `then` always use the built-in matcher.
