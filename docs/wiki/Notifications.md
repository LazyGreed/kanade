# Notifications

Run `kanade notifications open`. Search matches the app name, summary or body regardless of case. Combine a search with **Critical only** to narrow the results.

| Key | Action |
| --- | --- |
| Ctrl+F, `/` or Shift+Tab | Focus search. |
| Down or Tab in search | Move to the results. |
| Ctrl+K | Toggle Critical only. |
| Ctrl+R | Reset active filters. |
| Up / Down | Move between rows. |
| Left / Right or Tab | Move between controls. |
| Enter or Space | Activate the focused control. |
| Backspace on a card | Dismiss it, except while editing a reply. |

Filtering hides Live Activities and replaces **Clear all** with **Reset filters**. Resetting keeps your history. `kanade notifications clear` dismisses all notifications even when a filter is active.

For an hour of quiet, run `kanade notifications dnd on 1h`. Critical notifications and matching [rules](Configuration.md#notification-rules) can still show banners. Do Not Disturb mutes all notification sounds. See [sound settings](Settings.md#notifications-and-sounds) to silence one app.
