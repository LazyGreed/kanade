# Live Activities

## Show a command on the Island

Run this from a Rust project to put the build on the Island.

```sh
kanade activity run build "Building Kanade" --action cancel=Abort -- cargo build
```

The Activity stays live while the command runs. Kanade reports success for exit code 0 and failure otherwise, then returns the command's exit status. If the `live` module is off, the command still runs.

Hover over the Island and choose Abort. If the button doesn’t fit, run `kanade notifications open`. Activities with buttons sit above notification history, oldest first.

Use Up and Down to choose a row, Left and Right to choose a button, or Tab to move through the controls. Press Enter or Space to activate it.

`activity run` handles the `cancel` key by sending SIGTERM to the command. Its children may keep running. Use `cancel` alone with `run`. For custom actions, read the presses yourself.

## Track downloads, builds and transfers

Send a sample each time your program has new counts. Quote the title as a single argument. Downloads and transfers count bytes. Builds count steps.

```sh
kanade activity job download iso 512 2048 "Installer" pause=Pause cancel=Abort
kanade activity job build app 3 12 "Compile app" cancel=Abort
kanade activity job transfer photos 50 100 "Copy photos" pause=Pause
```

Each command starts an Activity or updates the one with that ID. Use a separate ID for each job. The completed count must be between zero and the positive total. The Island shows the counts and progress. Open Notifications to see the percentage next to the title of a job with buttons.

The program posting the job handles each button. For example, press Pause on Installer, then read the key and have the downloader pause. Send a new sample to offer Resume.

```sh
kanade activity pressed iso
kanade activity job download iso 512 2048 "Installer paused" resume=Resume cancel=Abort
```

Each sample replaces all buttons and preserves unread presses. Omit buttons to clear them. Reporting 100% leaves the job open until you report its outcome or it goes stale.

```sh
kanade activity end iso "Downloaded"
kanade activity end app "Built"
kanade activity fail photos "Destination disconnected"
```

For a persistent Desk display, see [Widget Packs](Widget-Packs.md).

## Report progress from a script

These commands simulate a photo export. They update the Island only. In your script, send `progress` and `detail` as the export runs.

```sh
kanade activity start export "Exporting photos"
kanade activity progress export 40
kanade activity detail export "40 of 100 photos"
kanade activity actions export pause=Pause skip=Skip
kanade activity wait export --timeout 30
```

Press Pause or Skip within 30 seconds. `wait` prints `pause` or `skip`, or exits 1 on timeout. Your script must handle that choice.

For agent-controlled or cancellable runs, pass `--stop` to `start` (`kanade activity start agent --stop "Computer use"`) to attach a shell-owned critical **Stop** pill; clicking it queues `stop` for `wait` or `pressed`.

To poll instead, use `kanade activity pressed export`. It returns the oldest waiting key or exits 1 if none is waiting. The queue holds four presses and drops the oldest when full.

When the export finishes, clear the buttons and report the result.

```sh
kanade activity actions export
kanade activity progress export 100
kanade activity end export "Photos exported"
```

- `actions` replaces the buttons. Give no buttons to clear them. Use up to three unique keys of 1 to 32 lowercase ASCII letters, digits, `_` or `-`. Labels are limited to 24 characters. Kanade reserves Cancel, Now, Dismiss, Stop and Confirm.
- `progress` accepts `40`, `40%` or `0.4` for 40 percent. Use `end` to finish or `kanade activity fail export "Disk full"` on error.
- `kanade activity list` prints IDs, progress and titles. Use `kanade activity touch export` during long quiet steps. After 30 minutes without an update, Kanade withdraws the Activity. Change `live.stale` in [Configuration](Configuration.md) to adjust that interval.

IDs accept 1 to 64 ASCII letters, digits, `.`, `_` or `-`. The prefixes `notification.` and `launcher.` are reserved. Starting the same ID again resets the Activity. Titles and details fit one line each, up to 80 and 160 characters respectively.

For a versioned CLI and a desktop widget example, see [Plugins](Plugins.md).

## Progress from other apps

Kanade can show up to eight live Activities. If all slots are full, end one before starting another. Notifications with a `value` progress hint can use three slots and follow Banner rules, including Do Not Disturb. Unity launcher entries can use two. If an app reports a visible item count alongside transfer progress, the Activity shows it up to **999+ items**. A count alone doesn’t start an Activity. Any app on the session bus can claim a launcher entry's identity.

To run a command when Kanade locks or changes wallpaper, configure [Hooks](Hooks.md).
