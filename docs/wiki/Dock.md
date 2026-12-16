# Dock

Hover over a running app to see its windows. Each row shows the window title and, when available, a thumbnail of the window’s contents. If the preview is unavailable, the Dock shows the app icon or initial. Titles and thumbnails may reveal private information during screen sharing.

Click a row to focus that window. Scroll the list to reach more windows. Clicking the app icon cycles through its windows. Right-click the icon for pinning and app actions. In the window list, untitled windows use the app name or **Window**. Numbers distinguish them when the app has several windows.

A dot marks a running app. The mark gets wider for multiple windows and wider still for the focused app. The warning color means a window needs attention. A pinned app with no windows has no mark.

## Magnification

Set `dock.magnification` to `subtle`, `classic`, `large` or `off`. Move the pointer along the row. The nearest icon grows most, and neighboring icons shift aside as they grow. The preview sits clear of the enlarged row. Set `reduced_motion = true` to disable magnification and launch bounces while keeping window previews.
