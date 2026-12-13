# Google Calendar

Kanade shows the calendars you select in Google Calendar. To change a synced event, edit it in Google Calendar. Events you add in [Kanade’s calendar](Calendar.md) stay on this computer.

## Connect an account

Install `xdg-open`, keep the `calendar` and `google-calendar` modules enabled and unlock your desktop's Secret Service keyring.

1. In [Google Cloud](https://console.cloud.google.com/), create a project and enable the Google Calendar API.
2. In Google Auth Platform, configure an External audience and add your account as a test user.
3. Create an OAuth client of type **Desktop app**. Download its JSON file and save it as `~/Downloads/calendar-client.json`.
4. Run `kanade google-calendar sign-in ~/Downloads/calendar-client.json`. Grant read-only access in the browser, then check `kanade google-calendar status`.

Kanade stores the OAuth client and refresh token in the keyring. You can delete the downloaded JSON after signing in. With an external app in Testing, expect to sign in again after seven days.

## Find a missing event

Run `kanade calendar open` and check the message under the agenda. Then work through these checks.

1. Make sure you selected the calendar in Google Calendar and left it visible. Check the date too. Kanade fetches roughly one year back and two years ahead.
2. Kanade syncs at startup and every 15 minutes. Run `kanade google-calendar sync` to refresh now, then `kanade google-calendar status`.
3. If access expired or you revoked it, sign in again. If the network failed, the events you see come from the last successful sync. Kanade keeps that private cache in `$XDG_CACHE_HOME/kanade/google-calendar`.

## Disconnect

Run `kanade google-calendar sign-out` to remove the saved credentials and synced events. Kanade also asks Google to revoke the grant. If Google was unreachable, remove access in your Google account too.
