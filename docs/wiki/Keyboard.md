# Keyboard

Run `kanade keys open` and type part of an action, such as `launcher`. Keys searches both compositor bindings and the shortcuts in this guide. Set global bindings in [niri](Niri.md#key-bindings) or [Umbriel](Umbriel.md#key-bindings).

## niri keybinds

Kanade’s sample niri config uses **Mod+Space** for the Launcher. The examples below use **Mod+Alt** so you can add more shortcuts as a group. Copy the ones you want into the `binds` block in `~/.config/niri/config.kdl`. Replace conflicting bindings, then run `niri validate`. To change just a chord, use [Settings](Settings.md#key-bindings) or `kanade niri-config rebind`.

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

If your shortcut tool supports separate press and release actions, pair `kanade peek down` with `kanade peek up`. [Dictation](Dictation.md) uses `dictate down` and `dictate up` the same way.

## Screenshots, recording and caffeine

Kanade’s niri config already binds Ctrl+Print and Alt+Print to niri’s own screenshot commands. Replace those entries if you want Kanade to open its editor.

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

- To use Kanade, run `kanade module enable idle`, restart Kanade and stop your other idle daemon. Set `idle.dim`, `idle.lock`, `idle.screen_off` and `idle.suspend` in seconds since the last input. Zero disables a stage. Check `kanade idle status` for inhibitors. **With `lock.grace` above zero, anyone can dismiss an idle lock without a password during that interval.**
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

### Launcher commands

Type `reboot` and press Enter to start a 60-second countdown. Cancel it on the Island or with `kanade session cancel`. Use `session` or `power` to open the Session menu.

With `launcher.commands` and the corresponding Module enabled, these exact names take priority over apps. They also work after `?`. Partial names and empty searches leave these actions out.

| Launcher search | Enter |
|---|---|
| `reboot`, `restart` | Restart after 60 seconds |
| `shutdown`, `shut down`, `poweroff`, `power off` | Power off after 60 seconds |
| `logout`, `log out`, `sign out` | Log out after 60 seconds |
| `sleep`, `suspend` | Suspend immediately |
| `lock` | Lock the screen immediately |

### Shortcut reference

| Where | Keys |
|---|---|
| Any Surface | Escape collapses the Island. A pinned Island returns focus to the window beneath. Use the collapse shortcut to close it. |
| Text fields | Left/Right move one character. Ctrl+Left/Right move one word. Home and End jump to either end. Hold Shift to select or press Ctrl+A for all. Typing replaces the selection. |
| Text editing | Backspace and Delete remove a character, or a word with Ctrl. Ctrl+C copies and Ctrl+X cuts except in password fields. Ctrl+V pastes one line, up to 64 KiB. |
| Dock menu | Up/Down select a row. Enter or Space activates it. Delete or Backspace closes the selected window on niri. Escape closes the menu. |
| Media | Arrows and Tab select a player, timeline, playback button, speaker or Controls. Enter or Space activates it. Left/Right seek five seconds on the timeline or adjust volume on the speaker. |
| Notifications | Arrows and Tab select a card or stack. Enter or Space activates it. Backspace dismisses the card or entire stack. Ctrl+Z outside text fields undoes a dismissal within five seconds. Click a reply field, type and press Enter to send or Escape to leave. |
| Launcher | Type to search. Up/Down, Home and End select a result. Enter activates it. Ctrl+1 through Ctrl+9 activate a result by number. Drag to select query text. Ctrl+C copies, Ctrl+V pastes and Ctrl+X leaves the query alone. |
| Launcher actions | Ctrl+K opens actions for the selected result. Up/Down select one. Enter, Space or Ctrl+1 through Ctrl+9 run it. Escape or Ctrl+K returns to the results. |
| Launcher shortcuts | Type `@` for Wallpapers, `:` for Emoji, `>` for Clipboard or `?` for commands. Try `?lock` for Lock Screen. |
| Clipboard | Type to search. Arrows, Tab, Home and End move between entries, pins, delete buttons and Clear all. Ctrl+N cycles through collections and all pins. Enter uses the selected control. Hold Enter on Clear all for 0.7 seconds to clear unpinned history. |
| Wallpapers | Type a filename. Arrows, Tab, Home and End select a picture or Shuffle. Page Up/Down move a page without wrapping. Enter sets the wallpaper and keeps the picker open. |
| Keys | Type to search compositor and Kanade shortcuts. Up/Down, Tab, Home and End move through matches. |
| Calendar | Left/Right move a day, Up/Down a week, n/p a month. Home or t jumps to today. Tab or Enter opens the agenda. Up/Down select an event. Tab, Enter or Escape returns to the month. |
| Calendar events | Press a to add an event or e to edit a local one. Enter saves, Escape cancels. Hold d for 0.7 seconds to delete. Removing a repeating event deletes the series. |
| Timer | Arrows and Tab select Pause, Resume, Skip or Cancel. Enter or Space activates the selection. |
| Capture | Arrows and Tab select a capture mode, audio source or recording control. Enter or Space activates it. The audio selector cycles through none, system, mic and mix. |
| Window | Arrows and Tab select Consume right, Expel bottom, Maximize, Float, a width (⅓, ½, ⅔ or Preset) or a workspace. Enter or Space applies it. |
| Strip | Type to filter by app ID or window title. Arrows and Tab move between matches. Enter focuses a window. Escape clears the filter or closes the overview. |
| Emoji | Type a name or shortcode. Space adds a space. Arrows and Tab select a tile. Page Up/Down move a page. Enter copies and closes. If you see Not copied, the picker stays open. |
| Annotate | Drag to draw with the selected tool. Undo or Ctrl+Z reverses the last edit. Save writes a copy. Escape leaves the text tool or closes without saving. |
| Screen time | Up/Down, Tab, Home and End select an app in today’s list. The wheel scrolls. Enable the screen-time module first. |
| Files | Type a filename or folder. Arrows, Tab, Home and End select a recent file. Enter opens it with xdg-open. Right opens its folder. Ctrl+R or Refresh reloads the list. |
| Session | Arrows and Tab select an action. Enter or Space starts it. Focus moves to Cancel during a restart, shutdown or logout countdown. |
| Auth | Type your password and press Enter. Backspace erases. Tab, Shift+Tab and arrows select controls. Enter or Space activates a button. Escape cancels even while checking or viewing Details. |
| Auth details | Tab into the request. Scroll with Up/Down, Page Up/Down, Home, End or Space. Back returns to the password field. |
| Settings | Tab and Shift+Tab move between pages, controls, Undo, Discard and Save. Enter or Space activates a control. Arrows change choices and pages. Up/Down adjust numbers. Escape leaves the field or clears focus. |
| Tray | Arrows and Tab select an item. Enter or Space activates it. Right opens a submenu. Left or Escape returns one level. |
| Controls | Up/Down and Tab select controls. Left/Right move or adjust sliders. Enter or Space activates a control. Look above the tiles for Stop sharing and the layout pencil. Escape discards layout edits. |
| Desk notes | Click the card to type. Enter starts another note. Backspace deletes a character or line break. Escape saves and leaves the card. |
| Desk media | Point at the buttons. Left or Right shows focus, then moves between available actions. Enter or Space activates one. Escape clears focus. |
| Desk faces | Drag the handle and release to save. Escape or losing keyboard focus restores the old position. |
| Media, Controls, Weather, Session | If a shortcut opened the Island, typing a character closes it and sends the character to the window below. |

### Search the Launcher

With the search field empty, you’ll see frequently used apps in Recents, then quicklinks in config order, commands, windows and apps. When matches tie, the apps you use most come first.

- Type `private` to find a browser’s New Private Window action with `launcher.actions` enabled. Search by window title or app and press Enter to focus it with the `windows` module enabled.
- Try `2+2*3`, `20% of 50`, `50 + 10%`, `0xff`, `0b101`, `255 to hex`, `10 cm to in`, `60 mph to km/h` or `100 f to c`. Enter copies the result.
- Search for a panel such as `wifi`, `bluetooth`, `notifications`, `controls`, `weather`, `tray`, `session`, `timer`, `capture`, `clipboard`, `calendar`, `wallpapers`, `keys`, `screen time` or `files`. Try `magnification` for a setting or `dock settings` for a page.
- With `launcher.commands` enabled, search for `caffeine`, `night light`, `focus`, `dnd`, `wifi`, `bluetooth`, `power profile`, `screenshot area`, `record`, `lock`, `shuffle` or `dictate`. Each command needs its module. A leading `?` limits results to commands and never offers the web. A lone `@`, `:` or `>` becomes a normal search if its panel is off.

Ctrl+K also lets you copy a path or ID, run an app’s desktop action or pin and unpin Dock icons. Disabled rows explain why. Look below the list for errors saving pins. If you see `Not run`, check the reason. If you see `Not confirmed, may have run`, check the result before retrying.

With no matches, choose **Search Google** to send the query to Google or **Open** to treat it as an address. Both use the default browser. If you see `Needs xdg-open`, install it to enable those choices.

### Clipboard and private text

Pinned entries come first and survive restarts. They count toward the 50-entry, 64 MiB history limit. Kanade drops the oldest unpinned entries first and limits pins to 20 entries and 16 MiB. Pictures appear as thumbnails. Hold Clear all by mouse or keyboard until the button fills. Releasing early cancels. [Remove sensitive pins separately](CLI.md#notifications-and-clipboard).

Text fields support inline composition through `text-input-v3`. The polkit prompt takes all keyboard input. Only a nonempty password can submit. During verification you can still cancel. After a failed attempt Kanade clears and refocuses the field. Details shows the sanitized request and action ID. The Caps Lock indicator depends on the keyboard reporting its state.
