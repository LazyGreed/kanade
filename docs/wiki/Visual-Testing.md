# Visual regression tests

Compare a known-good Kanade binary with a candidate on the same machine. Keep fonts, renderer, compositor and scale fixed. Capture needs Python 3.10+, Pillow, Sway, swaybg, grim and dbus-daemon. Run as a regular user from the repository root.

```sh
run=$(mktemp -d)
scripts/visual capture "$run/base" --binary /path/to/known-good/kanade
scripts/visual capture "$run/current" --binary target/debug/kanade
scripts/visual compare "$run/base" "$run/current" --diffs "$run/diffs"
```

Each capture creates a new directory. It uses the private bus, temporary home and 1280×720 headless Sway session from `scripts/smoke`. It checks geometry and colors before saving settled crops of the island, dock, controls, timer, notifications and settings for each finish in both tones. A surface that fails to settle leaves a full `*.failed.png` screenshot. Stop on capture failure.

`compare` checks all 36 crops. Missing images, size changes and excessive pixel changes return a nonzero exit code. A pixel counts when any RGB channel changes by more than `--tolerance` (default 8). A crop fails when the changed fraction exceeds `--max-changed` (default 0.01). This allows small changes such as clock digits. For an exact comparison set both options to zero.

Inspect the named PNGs side by side. White pixels in `diff-*.png` mark changes above tolerance. Use a fresh diff directory each time. Keep reviewed baselines as external artifacts and replace them only after inspecting intended changes.

## Niri window previews

Run [scripts/niri-preview-smoke](../../scripts/niri-preview-smoke) from the repository root with a built Kanade binary. It starts Niri inside a virtual KWin display with a private D-Bus and PipeWire session. Install Niri, KWin Wayland, dbus-daemon, PipeWire, WirePlumber, wl-clipboard, GTK 3, PyGObject and Pillow. The live preview check also needs `gst-launch-1.0` with the GL and PipeWire plugins.

```sh
scripts/niri-preview-smoke --fallback target/debug/kanade
scripts/niri-preview-smoke target/debug/kanade
```

The first command hides the encoder from Kanade and checks for an icon and title in the [overview](Overview.md). The second checks that a window on another workspace changes from red to green in its thumbnail. Both check that preview capture preserves the test clipboard and that no casts remain after dismissal.

Stock Niri 26.04 lacks a GBM device in nested mode. Only the fallback is expected to pass there. A fallback pass leaves live capture unverified.

## Wallpaper picker motion

Add `--picker` to the candidate capture with `awww`, `awww-daemon` and `setpriv` installed. Kanade starts its own private daemon. Before opening the picker, the check samples the desktop as it changes from orange to navy using `outline`. This catches a backing image that hides Kanade's transition on Sway.

The check switches to `random` for two picker transitions from navy to orange. It runs `wallpaper set` with the grid open, then resets the wallpaper and runs `ui press` on the picture. All three two-second transitions must show at least four distinct frames outside the grid and settle on the expected color. A static image, abrupt cut or wrong final color leaves samples named `picker-desktop-*.png`, `picker-preview-*.png` or `picker-press-*.png`.

Run `scripts/visual-test` for the comparison and motion tests with Python and Pillow alone.
