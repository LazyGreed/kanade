# Notifications

Run `kanade notifications open`. Search matches the app name, summary or body regardless of case. Combine a search with **Critical only** to narrow the results.

| Key | Action |
| --- | --- |
| Ctrl+F, `/` or Shift+Tab | Focus search. |
| Down or Tab in search | Move to the results. |
| Ctrl+K | Toggle Critical only. |
| Ctrl+R | Reset active filters. |
| Up / Down | Move between rows. |
| Left / Right or Tab | Move between controls. Left on an expanded group heading or a card body inside it collapses the group and focuses the stack. |
| Enter or Space | Activate the focused control. |
| Backspace on a card | Dismiss it, except while editing a reply. |

## Grouped history

Notifications from the same app appear in a stack with the newest message on top. Click the stack or press Enter on its body to expand it. Activate the group heading to collapse it. Stacks start closed each time you open the center.

The dismiss button or Backspace on a stack or group heading dismisses the whole group. With filters active, this affects only matching notifications. Expand the group to dismiss a single card.

Filtering hides Live Activities and replaces **Clear all** with **Reset filters**. Resetting keeps your history. `kanade notifications clear` dismisses all notifications even when a filter is active.

## Actions and replies

Expand a stack to see each card's controls. A card shows up to three action buttons supplied by the app. Activating the card body runs its default action or dismisses the card if there is no default.

If the app supports inline replies, click the reply field or focus it and press Enter. Type your reply and press Enter to send it to the app. Blank replies are ignored.

## Do Not Disturb

For an hour of quiet, run `kanade notifications dnd on 1h`. Critical notifications and matching [rules](Configuration.md#notification-rules) can still show banners. Do Not Disturb mutes all notification sounds. See [sound settings](Settings.md#notifications-and-sounds) to silence one app.
