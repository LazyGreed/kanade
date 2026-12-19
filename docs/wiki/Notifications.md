# Notifications

Run `kanade notifications open`. Search matches the app name, summary or body regardless of case. Combine a search with **Critical only** to narrow the results.

| Key | Action |
| --- | --- |
| Ctrl+F, `/` or Shift+Tab | Focus search. |
| Down or Tab in search | Move to the results. |
| Ctrl+T outside search and reply fields | Switch between Timeline and Stacks. |
| Ctrl+K | Toggle Critical only. |
| Ctrl+R | Reset active filters. |
| Up / Down | Move between rows. |
| Left / Right or Tab | Move between controls. Left on an expanded group heading or a card body inside it collapses the group and focuses the stack. |
| Enter or Space | Activate the focused control. |
| Backspace on a card | Dismiss it, except while editing a reply. |

## Save titles across restarts

Saving is off by default. Choose **Save titles** or press Ctrl+H to save eligible cards already in the center and subsequent updates. Kanade stores the app name, plain title, timestamp and critical flag in the owner-only file `$XDG_STATE_HOME/kanade/notification-history`. Restored cards have no message body, images, replies or app actions.

Kanade skips notifications marked private or transient, progress updates and some likely security codes. **Titles can still contain personal information.** Choose **Saving titles** or press Ctrl+H again to stop saving and delete the file. **Clear all** empties history but keeps saving enabled.

## Timeline

Choose **Timeline** to see individual cards newest first, grouped by local date. You can reply, snooze or dismiss each card directly. Choose **Stacks** to group by app again. Switching views keeps your filters. Kanade remembers the view until restart.

## Grouped history

Notifications from the same app appear in a stack with the newest message on top. Choose **Expand** or press Enter on the stack to see its cards. Choose **Collapse** in the heading to return to the stack. The stack counts cards that match your filters, marks critical alerts and shows how many cards share the latest preview and critical status. Expand it to read every original message and use its own actions. Stacks start closed each time you open the center.

The dismiss button or Backspace on a stack or group heading dismisses the whole group. With filters active, this affects only matching notifications. Expand the group to dismiss a single card.

For five seconds after dismissing a card or stack, click **Undo** or press Ctrl+Z outside search and reply fields. Undo restores the most recent dismissal first. Each dismissal has its own deadline. **Clear all** and `kanade notifications clear` cannot be undone.

Filtering hides Live Activities and replaces **Clear all** with **Reset filters**. Resetting keeps your history. `kanade notifications clear` dismisses all notifications even when a filter is active.

During a ten-second burst, identical alerts from the same sender share one banner and sound while the first card remains active. Each stays in history. Different actions, replacements, critical alerts, DND exceptions, progress updates and alerts excluded from history keep their usual delivery.

## Snooze or swipe a card

Choose **Snooze 1h** on a closed stack to bring back all matching cards together in an hour. New arrivals stay visible. If a selected card changed before the click, try again on the updated stack.

For one card, expand the stack and choose **Snooze 10m** to hide one card and its banner for ten minutes. You can also reach Snooze with Tab and press Enter. The latest update from the same app returns with its actions and original timestamp. Banner and sound settings still apply.

Snoozed cards count toward the history limits. Clearing all notifications, closing one from the sending app or reaching the history limit can remove a card before it returns. Kanade saves only the deadlines in the owner-only file `$XDG_STATE_HOME/kanade/notification-snoozes` (normally `~/.local/state/kanade/notification-snoozes`). After a restart, each reminder returns as **Snoozed notification** from Kanade, without the original message or actions.

Drag a card’s picture or text left or right, moving at least twice as far sideways as vertically. Release inside the window when **Dismiss** appears at 64 logical pixels, or flick at least 36 logical pixels at an average of 800 logical pixels per second or faster. A pause of 50 milliseconds or more rules out a short flick. Reverse direction to cancel. A swipe dismisses only that card.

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

Expand a stack to see each card's controls. A card shows up to three action buttons supplied by the app. Activating the card body sends a Wayland `xdg-activation-v1` token before running its default action (or dismisses the card if there is no default) and focuses the app's open window when it does not raise itself.

When an app supplies a `value` hint, the card shows a progress bar and percentage. Updates replace the reading, including at 100%. A replacement without a value removes the bar.

Play, Pause, Previous and Next buttons send the app’s own action, even when another player is active.

If the app supports inline replies, click the reply field or focus it and press Enter. Type your reply and press Enter to send it to the app. Blank replies are ignored.

If an app replaces a card, Kanade clears its reply draft and ignores actions, replies and dismissals aimed at the old version. If the selected card or group changes, the first activation key can reveal the updated selection. Check the focus ring before pressing again.

## Do Not Disturb

For an hour of quiet, run `kanade notifications dnd on 1h`. Critical notifications and matching [rules](Configuration.md#notification-rules) can still show banners. Do Not Disturb mutes all notification sounds. See [sound settings](Settings.md#notifications-and-sounds) to silence one app.
