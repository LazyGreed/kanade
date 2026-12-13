# Keyboard

Run `kanade keys open` to search compositor bindings and the keys below. Set global shortcuts in your compositor. For Umbriel, see [Key bindings](Umbriel.md#key-bindings).

## niri keybinds

Add the shortcuts you want inside the existing `binds` block in `~/.config/niri/config.kdl`. Replace conflicting bindings, then run `niri validate`. To change just a chord, use [Settings](Settings.md#key-bindings) or `kanade niri-config rebind`.

```kdl
Mod+Alt+Space hotkey-overlay-title="Island: Launcher" { spawn "kanade" "launcher" "toggle"; }
Mod+Alt+N hotkey-overlay-title="Island: Notifications" { spawn "kanade" "notifications" "toggle"; }
Mod+Alt+M hotkey-overlay-title="Island: Media" { spawn "kanade" "media" "toggle"; }
Mod+Alt+C hotkey-overlay-title="Island: Controls" { spawn "kanade" "controls" "toggle"; }
Mod+Alt+T hotkey-overlay-title="Island: Tray" { spawn "kanade" "tray" "toggle"; }
Mod+Alt+V hotkey-overlay-title="Island: Clipboard" { spawn "kanade" "clipboard" "toggle"; }
Mod+Alt+D hotkey-overlay-title="Island: Calendar" { spawn "kanade" "calendar" "toggle"; }
Mod+Alt+W hotkey-overlay-title="Island: Weather" { spawn "kanade" "weather" "toggle"; }
Mod+Alt+B hotkey-overlay-title="Island: Wallpapers" { spawn "kanade" "wallpaper" "toggle"; }
Mod+Alt+Slash hotkey-overlay-title="Island: Keys" { spawn "kanade" "keys" "toggle"; }
Mod+Alt+P hotkey-overlay-title="Island: Session" { spawn "kanade" "session" "menu"; }
Mod+Alt+Escape hotkey-overlay-title="Island: Collapse" { spawn "kanade" "island" "collapse"; }
```

For a shortcut you hold, pair `kanade peek down` on press with `kanade peek up` on release. [Dictation](Dictation.md) uses `dictate down` and `dictate up` the same way.

## Screenshots, recording and caffeine

```kdl
Print hotkey-overlay-title="Screenshot: Area" { spawn "kanade" "capture" "screenshot" "area"; }
Ctrl+Print hotkey-overlay-title="Screenshot: Output" { spawn "kanade" "capture" "screenshot" "output"; }
Alt+Print hotkey-overlay-title="Screenshot: Window" { spawn "kanade" "capture" "screenshot" "window"; }
Shift+Print hotkey-overlay-title="Recording: Start" { spawn "kanade" "capture" "record" "start"; }
Shift+Ctrl+Print hotkey-overlay-title="Recording: Stop" { spawn "kanade" "capture" "record" "stop"; }
Shift+Alt+Print hotkey-overlay-title="Recording: Area" { spawn "kanade" "capture" "record" "start" "area"; }
Mod+Shift+Alt+Print hotkey-overlay-title="Recording: Window" { spawn "kanade" "capture" "record" "start" "window"; }
Mod+Alt+K hotkey-overlay-title="Caffeine" { spawn "kanade" "caffeine" "toggle"; }
Mod+Alt+L hotkey-overlay-title="Lock" { spawn "kanade" "lock"; }
```

Check the [capture requirements](Capture.md) before binding a recording shortcut. To edit screenshots, enable `capture.annotate` under Notifications & privacy. Save writes `<stem>-annotated.png` beside the original. Escape discards the edits.

## Gestures

[Record a gesture](Gestures.md) before using this shortcut.

```kdl
Mod+G hotkey-overlay-title="Gesture" { spawn "kanade" "gesture"; }
```

## Idle and locking

Run `kanade doctor` before relying on automatic locking. Kanade needs a PAM service (`login` by default) that uses hidden prompts. You can answer up to four, including the password. A prompt that echoes input causes authentication to fail. If the service file is missing, Kanade refuses to lock and the machine can wake unlocked.

In Settings → Lock screen → Media player, choose what anyone at the screen can see and use. The default `controls` shows playback buttons only. Set `lock.media = "details"` to show the title, artist and available cover art on every output. Click the progress bar to seek when the player supports it. Choose `"off"` to hide the player and its buttons. The Media Module must be enabled.

Choose one idle manager.

- To use Kanade, run `kanade module enable idle`, restart Kanade and stop your other idle daemon. Set `idle.dim`, `idle.lock`, `idle.screen_off` and `idle.suspend` in seconds since the last input. Zero disables a stage. Check `kanade idle status` for inhibitors. With `lock.grace` above zero, anyone can dismiss an idle lock without a password during that interval.
- To keep hypridle, leave Kanade's `idle` Module off and add the following to `~/.config/hypr/hypridle.conf`.

```ini
general {
    lock_cmd = kanade lock
}

listener {
    timeout = 300
    on-timeout = loginctl lock-session
}
```

Caffeine holds idle actions in Kanade and daemons that honor logind inhibitors. An explicit suspend still triggers a lock request. Kanade delays sleep only up to logind's deadline. If the lock misses that deadline, Kanade retries on wake.

For scripts, `kanade lock` exits 0 once the compositor confirms the lock for this request, 1 on refusal or 3 if confirmation times out or an unlock is in progress or just succeeded. Check `kanade lock status` before proceeding. To unlock, type your password and press Enter.

## Keys in Kanade's Surfaces

A shortcut gives the Island keyboard focus. If you leave the pointer outside and stop using the keyboard for five seconds, it collapses. Click the Island to use the keyboard after opening it with the pointer.

With `launcher.style = "detached"`, the Launcher holds focus in its own window without the timeout. Escape closes the actions list first, then the window. Clicking outside or losing keyboard focus also closes it.

In the Launcher, type `reboot` and press Enter to start a 60-second countdown. Cancel it on the island or with `kanade session cancel`. Use `session` or `power` to open the Session menu.

With `launcher.commands` and the corresponding Module enabled, these exact names take priority over apps. They also work after `?`. Partial names and empty searches leave these actions out.

| Launcher search | Enter |
|---|---|
| `reboot`, `restart` | Restart after 60 seconds |
| `shutdown`, `shut down`, `poweroff`, `power off` | Power off after 60 seconds |
| `logout`, `log out`, `sign out` | Log out after 60 seconds |
| `sleep`, `suspend` | Suspend immediately |
| `lock` | Lock the screen immediately |

| Where | Keys |
|---|---|
| Any Surface | Escape collapses. A pinned island gives the keyboard back, so the `collapse` bind closes it |
| Text fields | Left/Right/Home/End move, with Shift they select, Ctrl+Left/Right jump a word, Ctrl+A selects all, typing replaces the selection, Backspace and Delete remove a letter (with Ctrl a word), Ctrl+V pastes the clipboard's text as one line (up to 64 KiB), Ctrl+C copies the selection and Ctrl+X cuts it (a password field does neither), and an input method composes inline through the compositor's `text-input-v3`. The Launcher's own query field pastes the same way, supports mouse drag to select text, copies the selection with Ctrl+C, and cuts nothing |
| Dock menu | Up/Down move, Enter or Space press, Delete or Backspace closes the selected window, Escape closes the menu |
| Media | arrows and Tab move the ring over the player chips, the timeline, the transport, the speaker and Controls, Enter or Space presses what it is on; Left/Right seek 5 s on the timeline (a player that cannot seek has none) and set the volume on the speaker |
| Notifications | arrows and Tab move the ring, Enter or Space presses what it is on (a stack of an app's notifications opens or closes), Backspace dismisses the card or the whole stack. A click on a card's reply field types in it, Enter sends the reply and Escape leaves the field |
| Launcher | typing searches apps (nothing typed lists sections instead: the Recents, which are the ones you use most, then your quicklinks in config order, ordinary commands, open windows and apps, each under a heading; among alike matches the ones you start most come first), an app's own actions (`private` finds a browser's New Private Window; `launcher.actions`), open windows by title or app (Enter focuses it; needs the `windows` Module), a sum like `2+2*3`, a percentage (`20% of 50`, `50 + 10%`), a number in a base (`0xff`, `0b101`, `255 to hex`), a unit conversion (`10 cm to in`, `60 mph to km/h`, `100 f to c`), or where Kanade goes (`wifi`, `bluetooth`, `notifications`, `controls`, `weather`, `tray`, `session`, `timer`, `capture`, `clipboard`, `calendar`, `wallpapers`, `keys`, `screen time`, `files`, a setting like `magnification` or a page like `dock settings`), or one of Kanade's own commands (`caffeine`, `night light`, `focus`, `dnd`, `wifi`, `bluetooth`, `power profile`, `screenshot area`, `record`, `lock`, `shuffle`, `dictate`; a row shows while its Module is on, and `launcher.commands` switches them all off); a lone `@` opens Wallpapers, `:` opens Emoji, `>` opens Clipboard, each at once and only while its Surface's Module is on (otherwise the key is a plain search), and `?` lists ordinary commands and accepts exact session commands (`?lock` finds Lock Screen) filtered by what follows it, never other answers and never the web; Up/Down/Home/End move the selection, Enter starts the app, copies the value, opens Controls, another Surface or Settings, or runs the command and closes the island, or says `Not run: <why>` (or `Not confirmed, may have run: <why>` when the answer was unclear or late). Ctrl+K opens the selected answer's actions in the list's place: press it, its app's own Desktop Actions, copy the path or id that names it, pin it to the Dock or unpin it; Up/Down move the ring, Enter or Space presses the ringed row, Ctrl+1 through Ctrl+9 press the nth, Escape or Ctrl+K closes it for the list. A row that cannot act says why and takes no press, and a pin the settings file refused is said under the rows. Ctrl+1 through Ctrl+9 press the nth answer of the list without moving the selection, and Enter keeps its meaning. A query nothing answers offers `Search Google for <query>` and `Open <query>` in the browser instead of a list: the first sends the query to Google, the second opens it as an address, both in the default browser through `xdg-open`, and each says so on its row. Without `xdg-open` neither is offered, and the row says `Needs xdg-open` |
| Clipboard | typing searches, arrows, Tab, Home and End move the ring over each entry, its pin and its delete (Right or Tab goes on, Left back), then Clear all; Enter copies the entry, pins it or unpins it (a pinned entry stays first and the history's 50-entry and 64 MiB bounds skip it when they drop the oldest; pins count in those bounds, and are held to 20 and 16 MiB; they survive a restart), deletes it or clears the history, whichever the ring is on; clearing keeps the pinned and is held: keep Enter down, or the pointer pressed on the button, for 0.7 s while it fills, and an early release does nothing. A picture shows as a thumbnail |
| Wallpapers | typing searches file names, arrows, Tab, Home and End move the ring over the pictures and Shuffle, Page Up/Down move it a screenful of whole rows without wrapping, Enter sets the one the ring is on, or one at random, on the monitor the Surface is on only; it stays open to try another, with the focused picture shown full-resolution behind the grid (hidden under the lock, over a fullscreen window and in the overview) |
| Keys | typing searches niri's keybinds and the keys on this page, Up/Down, Tab, Home and End move the ring through them |
| Calendar | Left/Right move a day, Up/Down a week, `n`/`p` a month, Home or `t` go to today; Tab or Enter enters the day's agenda, where Up/Down move through its events; Tab, Enter or Escape leave it; `a` adds an event to the day: type `14:30 Title`, `9:00-10:30 Title` or just a title for all day, with a date first (`2026-10-15 14:30 Title`) for another day, Enter saves, Escape drops it; with the ring on an event you added, `e` changes it (its date is first in the field, so changing it moves the event; what else its file holds stays) and holding `d` for 0.7 s removes it, its row filling meanwhile; the row's Edit and Remove do the same by pointer, Remove held. An event changed elsewhere since it showed is not written over: the field says `Changed elsewhere` and keeps its text. Others are read-only |
| Timer, Capture | arrows and Tab move the ring over the tiles (a running timer: Pause or Resume, Skip, Cancel; Capture: below its tiles, Rec Area, Rec Window and the audio choice, or while recording Pause or Resume), Enter or Space presses what it is on; the audio choice cycles none, system, mic, mix and stays open, and mic/mix is forgotten when Kanade restarts; a screenshot, color pick or recording starts as the island closes |
| Window | arrows and Tab move the ring over the column controls (Consume right, Expel bottom, Maximize, Float), width presets (⅓, ½, ⅔, Preset) and workspace pills, Enter or Space presses what it is on |
| Strip | arrows and Tab move the ring across columns and stacked tiles across workspaces on the focused monitor, Enter or Space focuses the window and collapses the island |
| Emoji | typing searches by name or shortcode, arrows and Tab move the ring over the tiles and scroll to it, Page Up/Down move it a screenful of rows, Enter copies the ringed emoji and collapses the island once it is on the clipboard, or says `Not copied` and stays open; Space types |
| Annotate | drag draws the chosen tool from press to release, Rectangle and Arrow choose it, Undo or Ctrl+Z takes back the last shape, Save writes the copy and closes, Escape closes without writing |
| Screen time | Up, Down, Tab, Home and End move the ring through today's apps and scroll to it; the wheel scrolls. Off unless the `screen-time` Module is turned on |
| Files | typing searches the desktop's recent files by name and by folder, arrows, Tab, Home and End move the ring and scroll to it, Enter opens the file with `xdg-open`, Right opens the folder it is in, Ctrl+R reads the shelf again (the footer's Refresh does the same by pointer); the wheel scrolls. A shelf, not a manager: nothing is deleted, renamed, moved, copied or dragged out |
| Session | arrows and Tab move the ring, Enter or Space presses what it is on; a restart, power off or log out keeps it open on its countdown, the ring on Cancel |
| Auth | polkit's prompt keeps every key from the window beneath. The password starts focused: characters and Space type, Backspace erases, Enter submits only a nonempty password. Tab/Shift+Tab and arrows move focus through the password, enabled Cancel/Authenticate and Details; Enter or Space presses a focused control. While checking, input and Authenticate are unavailable; Cancel/Enter and Escape still cancel. A failed try clears and refocuses the password. Details shows the sanitized actual request and action ID; Tab reaches its scroll region, Up/Down, Page Up/Down, Home/End and Space scroll it, and Back returns to input. Escape cancels the whole request from every state, including Details. Caps Lock is shown only when the keyboard reports it active |
| Settings | Tab and Shift+Tab move the ring through the pages, the controls, Undo and, while changes are staged, Discard and Save, Enter or Space presses what it is on, arrows step a choice, a number or the page list (Up/Down in a number field), Escape leaves a field or the ring |
| Tray | arrows and Tab move the ring, Enter or Space presses what it is on, Right enters a submenu, Left or Escape goes back a level |
| Controls | Up/Down and Tab move the ring, Left/Right move it or adjust a slider, Enter or Space presses what it is on (Stop sharing, while a screen share runs, and the pencil that arranges the tiles are the first targets, above the tiles; in the arrangement every button is a target, Escape drops the draft) |
| Desk notes | a click on the card starts a note and takes the keyboard; typing writes into it, Enter starts another note, Backspace takes a letter and then the note's line break, Escape leaves editing and saves; a click elsewhere, another output, the overview or the face turning off ends editing the same way. Left, Right, Tab and the shortcuts are left alone; the card never takes the keyboard on its own |
| Desk media | with the pointer already over the buttons, Left or Right draws a ring on one that can act and presses nothing; the next Left or Right moves it, skipping a button the player cannot do, and Enter or Space presses the one it shows. Escape clears the ring and presses nothing, and the next character goes to the window below. A note being typed, or a face held by its handle, takes the key instead. No keybind focuses the Desk |
| Desk faces | a drag on a face's handle takes the pointer and asks for the keyboard on demand so Escape can put the face back where it stood. Losing the keyboard cancels the drag and restores that position too; releasing the pointer keeps the new place. The bar is the only part of a face that moves it, so a click anywhere else on the card still types into it |
| Media, Controls, Weather, Session | a typed character collapses an island opened from a keybind, so it goes to the window beneath |
