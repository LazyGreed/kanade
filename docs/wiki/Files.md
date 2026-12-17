# Files

Type `~` in [Launcher](Launcher.md) to open Files. Drop local files onto the open shelf, switch to the destination app, then drag a row from Files onto it. A click opens the file. Dragging offers a copy of the file URI over Wayland. The receiving app decides how to use it. Cancelling leaves the row in place.

Drag a file row onto a visible [Dock](Dock.md) app icon to open it with that app. The app may start if it isn’t running. To send files back, drag them from an app onto the open shelf or onto the Dock’s separator line between pinned and unpinned apps. The line opens Files and stages the drop. It appears only when both groups are present and the separator style is **Line** or **Short**.

Files keeps up to 64 staged paths in memory, above desktop recents. New drops come first. Only readable regular files qualify. Folders and Kanade’s own storage are excluded. Staging files leaves them unopened and keeps the clipboard unchanged.

With [Clipboard](Clipboard.md) enabled, choose **Clips** or press **Ctrl+V** to browse history. Click a text snippet or image, or select it and press Enter, to stage it. **Back** or **Ctrl+V** returns without adding anything. On the shelf, click a clip or press Enter to copy it for pasting. Only files support dragging.

Files remembers up to 64 clip references in memory. Removing a clip from history also removes it from Files. Search matches the first 120 characters of text or the image type and size.

**Clear** or **Ctrl+L** removes staged paths and clip references without changing clipboard history. Quitting Kanade also clears them. This leaves the original files and your desktop’s recent list intact, so a file that was already recent can still appear. Staging adds nothing to Launcher search or desktop history.

Type to search names and folders. Use the arrow keys to select a row, Enter to open it and Right to open its folder. **Refresh** or **Ctrl+R** reloads desktop recents and keeps staged rows.
