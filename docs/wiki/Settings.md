# Settings

Run `kanade settings open` to return to the last page. Search for an option and use **Technical details** to find its [configuration key](Configuration.md). For example, if you want to silence one app, open Notifications directly.

```sh
kanade settings open notifications
kanade settings open displays
kanade settings open compositor
```

**Everyday** starts with Appearance and Displays. **Desktop** groups wallpaper, calendar and weather with layout, Island, Dock and motion. **Focus** covers Timer and Screen time. **Sign-in** pairs the lock and login screens. **Advanced** includes the active compositor, Modules and Health & Doctor.

In narrow windows, page names wrap and replace the icons. Tab from Search to the page list, then press Up or Down to switch pages. The list scrolls to the selected page.

Press Ctrl+F or `/` to search by label, section, description, alias or configuration key. Results update as you type. Try `tone dark` to combine words or `appearance.finish` to find a key. Down and Up move between result headings. Enter opens the selected destination. Escape from a heading returns to search. Escape in search clears the query. Tab reaches inline controls and links to individual settings. Search for `lock.clock_size` to adjust the clock alongside the lock screen preview.

Search for **Install from file** to open Marketplace, **Save energy** to find Automation rules, or **Cubic Bézier** to open Animation Studio. Opening a search result leaves the control unchanged.

Run `kanade settings open appearance`. Under **Tone and schedule**, choose when to change [profiles and tones](Appearance.md#automatic-tone). **Shell** controls corners, opacity and blur. **Type and size** adjusts spacing. **Desktop** syncs [icons and cursors](Icons.md). See [Umbriel](Umbriel.md#blur-behind-kanade) for per-surface blur.

If a search finds nothing, **Did you mean** can suggest a page for a typo in a page or section title. For example, search for `Notifcations` and choose **Notifications**.

Search for **palette** to [edit colors and gradients](Appearance.md#edit-the-palette). Changes save immediately. Check [per-app overrides](App-Overrides.md) before sharing a [preset](Presets.md).

| What you change | When it takes effect |
|---|---|
| Kanade settings | Immediately, unless marked Restart. Kanade stores overrides in `$XDG_STATE_HOME/kanade/settings.toml`. |
| Compositor options and shortcuts | Save writes staged changes. Discard drops them. |
| Recommended compositor rules | Each switch writes immediately. |
| Monitor layout and modes | A live trial starts immediately. Keep saves the changes. |

Search for **Animation speed** to adjust page slides and button presses. [Reduce motion](Accessibility.md#reduce-motion-and-increase-contrast) skips both effects.

Under **Motion & timing** → **Response**, choose **Custom** (`appearance.motion = "custom"`) to adjust **Custom damping** (`animation.damping`). Use a whole percentage from 20 to 100. Lower values give the Island and Dock more bounce. At 100% they settle without overshooting.

## Position the Island and Dock

Choose a mode in **Desktop layout**. In **Combined**, place the shared bar along the top or bottom edge on that page. In **Separate**, use the **Island** and **Dock** pages to position each bar independently. Kanade remembers both layouts.

Drag the selected bar in the diagram and release it over a highlighted position to save. Press Escape before releasing to cancel. You can also click a position.

## Arrange Island activities

Search for **Activity priority**. Drag a row to its new position or use its **Up** and **Down** buttons. Choose **Automatic** to clear the custom order. The order applies across monitors. You can [choose a layout](Island.md#layout) separately for each one.

## Reset and undo

**Reset** removes one override from Kanade’s settings file. The value in your own configuration takes effect again, or Kanade uses its default if you haven’t set one. Edge and alignment have separate reset buttons. Use **Technical details** to check where a value comes from.

Use **Undo** to reverse the last saved change, including a reset. A group of settings saved together counts as one change. For Kanade settings, press Ctrl+Z outside text fields when the shortcut appears in the footer. You can undo earlier changes until you close the window. If another edit changed a value since you saved it, Undo skips that group and explains why in the footer. Compositor edits have their own Save, Discard and Undo controls.

## Health

Open **Health & Doctor** with `kanade settings open health`. **Check again** reruns the same diagnostics as `kanade doctor`. Failures and warnings appear first and count toward the attention total. Informational notes and rendering statistics appear separately and don’t count as checks.

## Notifications and sounds

For history search and filters see [Notifications](Notifications.md). Under Notifications & privacy, enable Sound and pick a file or a freedesktop sound name. Volume changes only the notification stream. For each urgency (Low, Normal or Critical), enter a sound, leave the field empty to inherit the default or use `off`. Do Not Disturb mutes even Critical notifications.

To mute Slack, enter `Slack = off` in the last field under Rules. To change an existing rule, press **sound** beside it.

| Value | Result |
| --- | --- |
| `off` | Silence matching notifications. |
| `default` | Use normal sound handling. |
| A file or theme sound name | Override the sender’s choice. |
| Empty field | Remove the sound override. |

Each edit saves the full rule list as an override, preserving the other fields. Undo reverses the edit. See [rule matching](Configuration.md#notification-rules) for ordering and Banner behavior.

## Compositor settings

Settings shows the active compositor. `kanade settings open compositor`, `niri` and `umbriel` all open that same page. For startup and bindings, see [niri](Niri.md) or [Umbriel](Umbriel.md). For monitors, use [Displays](#displays).

### niri

Kanade edits `$NIRI_CONFIG` or `$XDG_CONFIG_HOME/niri/config.kdl` (normally `~/.config/niri/config.kdl`). The page covers layout, focus ring, border, shadow, input devices, keyboard layouts, cursor and selected overview and animation options. Edit window rules, startup commands and environment variables by hand.

- Rows marked `default` use niri's fallback. Reset removes an option. For a border block, Reset writes `off` because a block without a switch enables the border.
- `Not saved` marks a proposed value. Save checks the original file and the changes with `niri validate`.
- Kanade backs up the options as a batch, then saves each shortcut rename separately. If a later rename fails, earlier changes remain on disk. The rest stay staged.
- Discard reloads the file. With no edits pending, Undo restores the last write from this window if the file still matches it. For older backups use `kanade niri-config backups` and [restore](CLI.md#compositor-config).
- A successful write can precede niri's reload. Check the footer for the result. If niri rejects the file, it keeps its previous configuration.

Kanade edits writable KDL v1 files. Symlinks, hard links and `/etc/niri/config.kdl` are read-only. If an include owns a setting, edit that file. For colors in `kanade.kdl`, use Appearance. Avoid saving in another editor during a change.

### Umbriel

Save writes options and shortcut renames together and requests a reload. Closing the window discards unsaved changes. If the reload fails, the file still contains the edits. Use Undo while it matches the saved copy. See [Umbriel](Umbriel.md#editing-the-config) for validation, backups and symlinks.

### Key bindings

Find an existing shortcut on the compositor page, enter the replacement chord and press Enter. Check the pending change, then press Save. To cancel a rename, clear the field or enter the original chord. Kanade keeps the action and its properties. Edit the file directly to add or delete a binding or change its action.

Only shortcuts in the main file can be renamed. Kanade refuses duplicate chords. Under niri, `Mod` resolves through `input { mod-key }` and defaults to Super, so `Mod+Q` usually conflicts with `Super+Q`. Disabled `/-` bindings stay out of the list.

## Displays

Run `kanade settings open displays`. Under **Kanade appearance** on a monitor card, choose **Studio**, **Notebook** or **Glass**. Kanade immediately saves the finish, corner shape and accent source from that [profile](Appearance.md) for this monitor. **Inherit profile** clears those three Settings overrides. Tone and other overrides stay as they are.

On the same card, set **Island layout** to **Compact** to show a single activity on this monitor. Choose **Inherit** beside the setting to remove its Settings override. **From config** means a per-output value in a configuration file still applies.

Drop a monitor on the left or right half of another monitor to place it against that edge. With two active monitors, you can also use **Move left** or **Move right**. For precise placement, enter both coordinates and press Apply. Negative coordinates work. Each monitor card also lets you change the mode, scale, rotation, reflection and variable refresh rate where supported.

1. Change one monitor. Check the live result, including any scale rounding. The 15-second timer restarts with each change to that monitor.
2. Press **Keep** to save the trial in the compositor config and request a reload. Check the footer for reload failures or differences between the saved and applied settings.
3. To cancel, press **Revert** or Escape, leave the page, close Settings or let the timer expire. Kanade restores the state from before the trial, which may differ from the file.

You cannot disable the last active monitor. Enable a disabled monitor before adjusting it. Under niri, change custom modelines by hand. A monitor with multiple matching blocks or a block in an include is read-only. Reset removes the managed output keys. On Umbriel versions without `output-set`, Kanade uses temporary position, mode, scale, transform, enabled, and variable refresh rate overrides. If moving one monitor would shift the other automatically, **Keep** saves both positions together. Reverting a mode, transform, or variable refresh rate change reapplies the previous value before clearing the temporary override. Under Umbriel, `vrr = "fullscreen_any"` is shown as On demand and preserved if a VRR change is cancelled. Variable refresh rate stays hidden on Umbriel 1.1.0 while disabled because it does not report hardware VRR support. Kanade leaves existing runtime overrides alone.

If a revert fails, Kanade retries every five seconds. After a crash, it checks `$XDG_STATE_HOME/kanade/` for `outputs-pending.json` or `umbriel-outputs-pending.json` at startup.

Kanade skips saved changes. For a trial older than five minutes, it restores the previous state only if the monitor still matches the trial.
