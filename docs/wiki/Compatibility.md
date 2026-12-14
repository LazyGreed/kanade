# Compositor compatibility

Run `kanade doctor` in the session you want to check. Look for the `wayland: required` line. Kanade needs a compositor, shared memory, a seat, an output, XDG shell and `zwlr_layer_shell_v1`. Without fractional scaling or the viewporter, windows draw at whole scales.

| Session | Capture limits |
|---|---|
| [niri](Niri.md) | Window recording follows the window. Dynamic cast switching uses niri IPC. |
| [Umbriel](Umbriel.md) | Window recording uses the initial rectangle. Moving the window leaves the recording area in place. |
| Sway without either IPC backend | Window screenshots and recording are unavailable. Output screenshots use `grim` and fall back to the first monitor. Capture omits the focused-screen recording tile. |

## Headless smoke tests

From the checkout root, run either command with a built Kanade binary as a regular user. Both need Python 3 with Pillow, `dbus-daemon`, `grim` and the selected compositor on the script’s `/usr/bin:/bin` path. Sway also needs `swaybg`. Umbriel uses `/dev/dri/renderD128`.

```sh
scripts/smoke sway target/debug/kanade
scripts/smoke umbriel target/debug/kanade
```

Each run creates a temporary home, private session bus and headless display. The script checks the required Wayland protocols through `doctor`. Unrelated diagnostics can fail because the session lacks desktop services. It compares six surfaces across three finishes and both tones on a single 1280×720 output.

On Sway the test also requests a window screenshot, checks for the specific refusal and absence of a PNG, then captures the output, decodes the PNG and checks shell status. This covers the fallback without niri or Umbriel IPC. Multi-monitor selection, interactive picking and recording need separate tests.
