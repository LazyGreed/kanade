# Dock

Hover over a running app to see its windows. Each row shows the window title and, when available, a thumbnail of the window’s contents. If the preview is unavailable, the Dock shows the app icon or initial. Titles and thumbnails may reveal private information during screen sharing.

Click a row to focus that window. Scroll the list to reach more windows. Clicking the app icon cycles through its windows. Right-click the icon for pinning and app actions. In the window list, untitled windows use the app name or **Window**. Numbers distinguish them when the app has several windows.

By default, a dot marks a running app. The mark smoothly widens for multiple windows and widens further for the focused app. The warning color means a window needs attention. A pinned app with no windows has no mark.

## Dock design

Right-click any Dock icon and scroll to the last four rows. Each shows the current choice. Click a row or select it with the arrow keys and press Enter to cycle through its choices. Changes apply to every output.

| Menu row | Choices |
| --- | --- |
| Dock curve | Classic gives a smooth wave. Focused concentrates growth near the pointer. Broad grows more neighbors. |
| Indicator | Adaptive varies with focus and window count. Dot keeps a fixed width. Bar lengthens each mark. |
| Separator | Line and Short draw different lengths between pinned and unpinned apps. Gap leaves the space empty. |
| Dock icons | Original uses the app artwork. Tile and Circle add a themed background. |

Kanade saves these choices in `$XDG_STATE_HOME/kanade/dock-design.json` (usually `~/.local/state/kanade/dock-design.json`). Missing, invalid or oversized files (over 1 KiB) fall back to the first choice in each row at startup.

## Window feedback

Launching an app from its icon makes it bounce and shrink slightly at the top of each hop. The running mark waits for a window report. When the compositor reports the first window, the icon and adaptive running mark expand together. Closing a window briefly shrinks its icon. An unpinned app’s last window leaves a fading icon that accepts no clicks. Focus changes alone trigger neither effect.

Thumbnails unfold from the Dock edge when the preview opens. On Umbriel, a minimized window’s thumbnail narrows, draws toward that edge and dims. Restoring the window reverses the motion. The app icon contracts briefly and stays smaller and dimmer when all its windows report that they are minimized. These effects appear in the Dock. The compositor controls how the windows themselves move. Reduced motion applies these changes immediately. Missing reports leave the state unknown, and disconnecting clears it. The niri feed has no minimize reports.

Kanade adjusts [glass highlights](HDR.md) separately for each display. When Umbriel reports HDR active on one display, its highlights soften while SDR displays keep the usual highlight.

## Magnification

Set `dock.magnification` to `subtle`, `classic`, `large` or `off`. Move the pointer along the row. The nearest icon grows most, and neighboring icons shift aside as they grow. The preview sits clear of the enlarged row. Set `reduced_motion = true` to disable magnification and launch bounces while keeping window previews.
