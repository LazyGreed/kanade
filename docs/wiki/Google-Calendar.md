# Google Calendar

Kanade reads the calendars you have selected in Google Calendar. Make changes in Google Calendar. Events you add in [Calendar](Calendar.md) stay on this computer.

## Connect an account

Install `xdg-open`, keep the `calendar` and `google-calendar` modules enabled and unlock your desktop's Secret Service keyring.

1. In [Google Cloud](https://console.cloud.google.com/), create a project and enable the Google Calendar API.
2. In Google Auth Platform, configure an External audience and add your account as a test user.
3. Create an OAuth client of type **Desktop app**. Download its JSON file and save it as `~/Downloads/calendar-client.json`.
4. Run `kanade google-calendar sign-in ~/Downloads/calendar-client.json`. Grant read-only access in the browser, then check `kanade google-calendar status`.

Kanade stores the OAuth client and refresh token in the keyring. You can delete the downloaded JSON after signing in. With an external app in Testing, expect to sign in again after seven days.

## Find a missing event

Run `kanade calendar open`. If an event is missing, check that the calendar is selected and visible in Google Calendar. Kanade syncs roughly one year back and two years ahead, at startup and every 15 minutes.

Run `kanade google-calendar sync` to request an update. Check `kanade google-calendar status` or the message under the agenda. A network failure leaves the last synced events in a private cache under `$XDG_CACHE_HOME/kanade/google-calendar`. If access expired or was revoked, sign in again.

## Disconnect

Run `kanade google-calendar sign-out` to remove the saved credentials and synced events. Kanade also asks Google to revoke the grant. If Google was unreachable, remove access in your Google account too.
