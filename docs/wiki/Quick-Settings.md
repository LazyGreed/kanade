# Quick Settings

Run `kanade controls open`. Use Tab or the arrow keys to move the focus ring. Enter or Space activates the selected control. Escape goes back one level or closes Quick Settings.

The header shows the battery level and time left or time to full when available. On external power it can also show **Charging**, **Full** or **Plugged in**. Privacy indicators take priority. When the microphone is in use, choose **Mute default microphone** to mute the system’s default input.

## Wi-Fi and Bluetooth

Press the round icon to turn a radio on or off. Press the name beside it to open the list without changing the radio.

- Select **Connect** for a saved or open network. **Join…** asks for a password. If a saved password fails, select the network again to enter a new one.
- Select **Pair** for a nearby Bluetooth device or **Connect** for a paired one. **Disconnect** keeps the pairing. **Forget** removes it.

## Sound and brightness

Drag a slider, scroll over its row, or use Left and Right with the row focused. Press the speaker icon to mute or unmute. A display without a controllable backlight shows **N/A**.

Open **Mixer** beside Volume. **Playback** lists outputs and playing apps. **Recording** lists microphones and recording apps. Select a device to make it the system default. **Apps only** hides device controls for the current tab. Each tab remembers its filter while the mixer is open.

Use Home to reach Back, then Tab to move through Playback, Recording and Apps only. Press Enter to activate a control. Scroll to see more rows. On a level, Left and Right adjust volume and Enter toggles mute.

Each app’s streams appear together. Select **Output** or **Mic** below a stream and choose a device to pin that stream to it. Choose **System default** to follow future default changes. Escape closes the picker without changing the route.

To match several playback streams from the same app, set one stream’s volume and output first. Open **Output** again and select **Copy volume and output** at the end of the list. This copies the displayed settings once to the app’s other current playback streams. Each stream keeps its mute setting. The action is unavailable for volume above 100%.

## Arrange tiles

Select the pencil in the header. Choose **Default**, **Focus**, **Power** or **Studio** to replace the draft with an editable layout. **Focus** groups Focus and Do Not Disturb. **Power** puts the power profile and charge limit first. **Studio** adds shortcuts to [Media](Media.md) and [Capture](Capture.md) when their modules are enabled. **Restore** brings back the layout you opened the editor with.

**Suggest** previews a layout once. It picks **Power** at 20% battery or less while discharging, then **Focus** during a focus session, then **Studio** during playback. It skips disabled modules and falls back to **Default**. Later changes in activity leave the draft and saved order alone.

**Compact** shrinks all tiles to their smallest size without changing their order. To group two tiles, select the first, choose **Pair**, then select the second. They move to the front as two half-width tiles. Other tiles keep their sizes and relative order. You can still move either tile independently. Escape cancels a pending pair.

Drag a tile onto another tile to move it to that position. Drag the handle at its right edge right or down to grow it, left or up to shrink it. The header previews the new size. Release to apply the change to the draft. Escape during a drag cancels just that move or resize.

You can also select a tile with the keyboard and use the toolbar to move, resize or hide it. Select a hidden tile to restore it. Wi-Fi and Bluetooth need at least half a row. Changes that would require a fourth row are unavailable.

To exchange positions, select a tile, choose **Swap**, then select another tile. Dimmed targets cannot accept the swap. **Cancel**, Escape or selecting the first tile again cancels the pending swap and keeps earlier edits.

**Save** writes the draft to `controls.tiles`. **Cancel** or Escape in the editor discards the draft. See [Configuration](Configuration.md) for layout limits.
