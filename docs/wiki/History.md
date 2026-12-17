# Screen Time history

Enable the optional module with `kanade module enable screen-time`, restart Kanade, then run `kanade screen-time open`.

Type parts of an app ID in any order. For example, `term org` matches `org.Terminal`. Every word must match, regardless of case. Delete clears the filter. Search skips window titles and never reads the clipboard.

Use Left and Right to cycle through Today, recorded dates, All days and Excluded. Clicking the date moves in the same direction as Left. **All days** combines matching totals by app ID across the seven most recent active days, including live time. Kanade keeps up to 48 apps per day.

## Recording controls

Use Up and Down to select an app. Press Enter or click the row, check the app ID, then repeat to confirm. **Excluding an app erases its totals and titles across all days** and stops counting its time toward the daily limit. All windows sharing that ID are affected. Kanade saves up to 48 excluded IDs in the private state file.

From Today, press Right to open **Excluded**. Select an ID and press Enter twice to allow future tracking. Erased history stays deleted.

Tab and Shift+Tab move between the list and controls. Enter activates a control. **Pause** stops counting across restarts until you select **Resume**. **Clear all** asks for confirmation, removes all daily totals and resets the limit notice. It preserves exclusions and the pause setting.

If “Changes not saved” appears, earlier data may remain on disk and new exclusions may be lost on restart. The separate [window title setting](Configuration.md) is off by default. Leave it off to keep titles out of the state file.
