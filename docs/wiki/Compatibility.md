# Compositor compatibility

Run `kanade doctor` in the session you want to check. Look for the `wayland: required` line. Kanade needs a compositor, shared memory, a seat, an output, XDG shell and `zwlr_layer_shell_v1`. Without fractional scaling or the viewporter, windows draw at whole scales.

| Session | Capture limits |
|---|---|
| [niri](Niri.md) | Window recording follows the window. Dynamic cast switching uses niri IPC. |
| [Umbriel](Umbriel.md) | Window recording uses the initial rectangle. Moving the window leaves the recording area in place. |
| Sway and Hyprland | Window screenshots and recording are unavailable. Output screenshots use `grim` and fall back to the first monitor. Capture omits the focused-screen recording tile. |

## Sway and Hyprland workspaces

Start Kanade inside the compositor session. Sway exposes `SWAYSOCK`. Hyprland uses `HYPRLAND_INSTANCE_SIGNATURE` and both sockets under `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/`. Reachable Umbriel and niri sockets take precedence.

Open `kanade strip open` to see workspaces by output. Select a window to focus it. Drag a window to another workspace to move it or to the close zone to request closure. The Window surface also lets you move the focused window. The Dock lists running windows. Kanade clears the list on disconnect and retries the same socket paths. Restart Kanade if the compositor changes its socket path.

The Strip lists windows in compositor order. It omits Sway’s scratchpad and Hyprland’s special workspaces. Column controls, tile rearrangement and workspace reordering are unavailable. Moves to named workspaces with command delimiters are refused. This integration does not add compositor settings or window capture.

## Headless smoke tests

From the checkout root, run either command with a built Kanade binary as a regular user. Both need Python 3 with Pillow, `dbus-daemon`, `grim` and the selected compositor on the script’s `/usr/bin:/bin` path. Sway also needs `swaybg`. Umbriel uses `/dev/dri/renderD128`.

```sh
scripts/smoke sway target/debug/kanade
scripts/smoke umbriel target/debug/kanade
```

Each run creates a temporary home, private session bus and headless display. The script checks the required Wayland protocols through `doctor`. Unrelated diagnostics can fail because the session lacks desktop services. It compares six surfaces across three finishes and both tones on a single 1280×720 output.

On Sway the test also requests a window screenshot, checks for the specific refusal and absence of a PNG, then captures the output, decodes the PNG and checks shell status. This covers the fallback without niri or Umbriel IPC. Multi-monitor selection, interactive picking and recording need separate tests.
