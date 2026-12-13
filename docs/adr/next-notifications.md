# Next: notification sounds in Settings, and live actions from the Notifications Surface

Status: proposed.

## Context

`notifications.sound_low`, `sound_normal`, `sound_critical` and `notifications.rules` were config-file only: Settings listed the page but sent them to `EXTERNAL_KEYS`, so a user had to edit TOML to change what a notification plays. ADR 0118 already fixes the sound layers, and ADR 0110 gives a live Activity up to three action pills on Peek, pointer-only, and names a Live Surface as the way to make them reachable by keyboard.

The Notifications Surface is already the keyboard home of notification cards and their actions: a ring moves over every part and Enter presses what it is on. A live Activity's actions belong beside them, and the history is the surface a person opens to deal with what arrived.

## Decision

- **Per-urgency sounds are ordinary Settings rows.** `notifications.sound_low`, `sound_normal` and `sound_critical` leave `EXTERNAL_KEYS` and join `notifications.sound_file` and `sound_volume` under Sound. They are paths, written through the settings file like every other key; the config route does not change.
- **Rules are edited in Settings, not only in a file.** The Notifications page lists each rule as what it matches and the sound it gives. Selecting a rule gives one field for its sound (`off`, `default`, a file or a theme name, empty for the urgency). A last field adds a rule or changes one by app (`Slack = off`). A change writes the whole list back through `notifications.rules`, keeping every other field of every rule, and is one Undo step.
- **Live actions join the Notifications Surface.** Live Activities that carry actions are rows above the notification history, one card each with a pill per action. The Surface's existing ring reaches each pill; Enter and Space queue the press for the poster through the same `live::act` the pointer uses. The shell still runs nothing for it (ADR 0110).
- **A live card is not a notification.** It has no dismiss, no silence and no reply field, and it does not count in the header or enable Clear all. Its body is the first ring column and opens Controls, where a live Activity with no Surface of its own belongs.
- **Restraint.** The page groups its rows as Sound, Rules, Quiet, Privacy, Live Activities and Capture, and a live card is one title line over neutral pills, with the same card face as the history but no accent of its own. The urgency rows and the rule list carry no decoration beyond their names and values.

## Consequences

- The keyboard reaches every shown action of every live Activity, up to `MOST` live Activities (ADR 0042) and `ACTIONS` pills each (ADR 0110). A live Activity with more pills than the card's width holds elides labels, never drops a pill.
- A pending pill (`...`) is drawn faded, is still a ring stop and does nothing when pressed.
- The rule editor edits sounds only. Adding or removing match fields, timeouts, bypass and urgency stays a config-file edit, and a rule with no app is reached by selecting it, not by the app field.
- `docs/wiki/Configuration.md` still says Settings does not show these keys; it is outside this change's ownership and needs the sentence updated.
