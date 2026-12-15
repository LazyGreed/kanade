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

Notifications from the same app appear in a stack with the newest message on top. Choose **Expand** or press Enter on the stack to see its cards. Choose **Collapse** in the heading to return to the stack. The number beside each label counts the cards that match your filters. Stacks start closed each time you open the center.

The dismiss button or Backspace on a stack or group heading dismisses the whole group. With filters active, this affects only matching notifications. Expand the group to dismiss a single card.

Filtering hides Live Activities and replaces **Clear all** with **Reset filters**. Resetting keeps your history. `kanade notifications clear` dismisses all notifications even when a filter is active.

## Snooze or swipe a card

Expand a stack first. Choose **Snooze 10m** to hide one card and its banner for ten minutes. You can also reach Snooze with Tab and press Enter. The latest update from the same app returns with its actions and original timestamp. Banner and sound settings still apply.

Snoozed cards count toward the history limits. Clearing all notifications, closing one from the sending app or reaching the history limit can remove a card before it returns. Snooze timers live in memory and end when Kanade exits.

Drag a card’s picture or text left or right. A cross appears as you drag. Release inside the window once the cross changes to **Dismiss**. Move at least 64 logical pixels horizontally and at least twice as far sideways as vertically. Drag back until the label disappears to cancel. A swipe never dismisses a whole stack.

## Filter by app

Choose **Silence** on a card or stack to keep that app’s notifications in history without banners or sound. **Unsilence** restores alerts for future notifications. To find an app in history, type its name in search.

For finer control, put rules in `~/.config/kanade/config.toml` or `$XDG_CONFIG_HOME/kanade/config.toml`. This example keeps Chat quiet and drops Build Monitor notifications entirely.

```toml
[[notifications.rules]]
app = "Chat"
banner = false
sound = "off"

[[notifications.rules]]
app = "Build Monitor"
banner = false
sound = "off"
history = false
```

Use the app name shown on the card. Matching ignores case. The first matching [rule](Configuration.md#notification-rules) wins over Silence. Save the file and run `kanade config validate`. Changes apply to new notifications and replacements.

## Actions and replies

Expand a stack to see each card's controls. A card shows up to three action buttons supplied by the app. Activating the card body runs its default action or dismisses the card if there is no default.

If the app supports inline replies, click the reply field or focus it and press Enter. Type your reply and press Enter to send it to the app. Blank replies are ignored.

If an app replaces a card, Kanade clears its reply draft and ignores actions, replies and dismissals aimed at the old version. If the selected card or group changes, the first activation key can reveal the updated selection. Check the focus ring before pressing again.

## Do Not Disturb

For an hour of quiet, run `kanade notifications dnd on 1h`. Critical notifications and matching [rules](Configuration.md#notification-rules) can still show banners. Do Not Disturb mutes all notification sounds. See [sound settings](Settings.md#notifications-and-sounds) to silence one app.
