# PAM asks again, and the lock screen shows a little more

Status: accepted. Amends [ADR 0065](0065-pam-service-messages-and-the-waking-key.md) (what a
PAM conversation answers) and [ADR 0025](0025-the-lock-screen-over-its-own-connection.md) (what
the lock screen draws).

## Context

A stack with a second factor asks twice: a password, then a one-time code, a PIN, or a
fingerprint. ADR 0065 answered the first hidden prompt with the password and failed the
conversation on any second one, so such a stack never unlocked. The lock screen also showed
nothing but the clock, the field and PAM's status, where the rest of the machine already has a
battery reading, a notification count and a player the shell follows.

## Decision

- **Up to `SECRETS` (4) hidden prompts are answered in one PAM transaction, in order.** The first
  is the password typed before the check; each one after it is typed into the same field, which
  empties as it is sent, and the lock screen shows PAM's own prompt text (`Verification code: `)
  as the status while it waits. An echoed prompt, an unknown style, or a fifth hidden prompt
  still fails the conversation (`PAM_CONV_ERR`), so nothing is guessed at.
- **No prompt is answered after the authentication.** `pam_acct_mgmt` runs with the conversation
  closed: an expired password's "new password" prompt is refused rather than answered from the
  lock screen, which must never change an account.
- **Every secret is zeroed.** The field's buffer, the shell's copy, the channel between them and
  each `CString` the conversation keeps are `Zeroizing`; the copy Linux-PAM frees is out of
  reach, as before.
- **A waiting check ends.** The field's next Enter goes to the check waiting for it, never to a
  new check as a password; a new lock request or a sleep drops the wait, and 120 s without an
  answer fails the conversation. Only `pam_authenticate` returning `PAM_SUCCESS` (and
  `pam_acct_mgmt` succeeding) asks the lock to end, as before.
- **The lock screen shows the battery, the notification count and media controls.** The battery's
  percent and charger, and how many notifications wait, sit in the top right corner: numbers
  only, never a notification's words. The media controls (previous, play-pause, next) are drawn
  as glyphs with no track, artist or artwork; pressing one asks the shell's media source with a
  `Transport` verb, as the Media Surface's buttons do. A press on a control is still input for
  the grace (ADR 0066), which unlocks first: the control is not pressed then.
- **Fingerprint status is PAM's own.** `pam_fprintd`'s info messages ("Place your finger on the
  reader") already show under the field, and a second hidden prompt is now answered instead of
  failing the stack. The lock opens no connection to fprintd and reads no reader state of its
  own.

## Consequences

- The lock's scene reads three more Services: `BatteryLevel`, `Notifications` (its list's length
  only) and `Remote` (what the player can do, never `Caption` or `Playback`). Reading them
  subscribes the hidden scene window, so a change redraws the lock screen as the clock does.
- A stack that asks for a secret the user cannot type (a PIN pad with no field) simply waits
  out the 120 s, where before it failed at once; the prompt text says what is wanted.
- The media controls act while the session is locked, as macOS's do. They can only send
  transport verbs to whatever player is open, and reveal nothing about it.
- The wiki has no Lock page to update; `docs/wiki/Configuration.md` and `docs/wiki/CLI.md` still
  describe `lock.pam_service` and the `kanade lock` verb.
