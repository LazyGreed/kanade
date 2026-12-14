# Files

Type `~` in [Launcher](Launcher.md) to open Files. Drop local files onto the open shelf, switch to the destination app, then drag a row from Files onto it. A click opens the file. Dragging offers a copy of the file URI over Wayland. The receiving app decides how to use it. Cancelling leaves the row in place.

Files keeps up to 64 staged paths in memory, above desktop recents. New drops come first. Only readable regular files qualify. Folders and Kanade’s own storage are excluded. Dropping files never opens them or changes the clipboard.

**Clear** or **Ctrl+L** removes staged paths. Quitting Kanade also clears them. This leaves the original files and your desktop’s recent list intact, so a file that was already recent can still appear. Staging adds nothing to Launcher search or desktop history.

Type to search names and folders. Use the arrow keys to select a row, Enter to open it and Right to open its folder. **Refresh** or **Ctrl+R** reloads desktop recents and keeps staged rows.
