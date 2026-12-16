# Screen Time history

Enable the optional module with `kanade module enable screen-time`, restart Kanade, then run `kanade screen-time open`.

Type part of an app ID to filter daily totals. Use Left and Right to cycle through recorded dates, or click the date to go back one day. Delete clears the filter. Up and Down select apps. Tab and Shift+Tab move between the list and controls. Enter activates a control.

**Pause** stops counting until you select **Resume**, even across restarts. **Clear all** asks for confirmation, removes all daily totals, and resets the daily limit notice. Recording continues unless paused. If “Changes not saved” appears, the private state file may still contain earlier data.

History uses the existing seven most recent active days, up to 48 apps per day. It adds no activity log. Searches use app IDs only and never read the clipboard. The separate [window title setting](Configuration.md) is off by default. Leave it off to keep titles out of the state file.
