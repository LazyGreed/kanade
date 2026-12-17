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

## Compare output scales

Pass the same list to both captures and the comparison. Each scale gets a fresh Sway session and a separate directory such as `scale-1.25`. Omit `--scales` for the original flat directory at scale 1.

```sh
run=$(mktemp -d)
scripts/visual capture "$run/base" --binary /path/to/known-good/kanade --scales 1 1.25 1.5 1.75 2 --audit
scripts/visual capture "$run/current" --scales 1 1.25 1.5 1.75 2 --audit
scripts/visual compare "$run/base" "$run/current" --diffs "$run/diffs" --scales 1 1.25 1.5 1.75 2 --audit
```

The logical desktop stays at 1280×720. At scale 1.25, Sway renders 1600×900. Standard crops and picker samples use logical pixels. Add `--audit` to retain full-resolution frames for inspecting text and fractional edges. Inspect masks in each scale’s diff directory.

## Audit full screens in both tones

Add `--audit` to both captures and the comparison. Use fresh directories.

```sh
run=$(mktemp -d)
scripts/visual capture "$run/base" --audit --binary /path/to/known-good/kanade
scripts/visual capture "$run/current" --audit --binary target/debug/kanade
scripts/visual compare "$run/base" "$run/current" --audit --diffs "$run/diffs"
```

This adds 72 full-screen Mono images to the 36 standard crops. The audit uses `wtype` to provide a virtual keyboard for panels that request focus under headless Sway. It uses `busctl` to send a fixed notification on the private bus and checks for its card in `kanade-banners`. Each tone covers the desktop, the banner, all 18 [command-opened panels](CLI.md#surfaces) including the session menu, the detached Launcher and all 15 Settings pages visible on Sway. The private configuration enables screen time, session, weather and wallpaper. Weather has no location and the wallpaper folder starts empty. Window controls and the workspace overview show their Sway fallback states.

The capture checks the UI tree and waits for the image to settle. If the selected Settings tab is outside the visible sidebar, the check relies on the page changing. Inspect `audit-dark-*.png` and `audit-light-*.png` for clipping, contrast and missing content. Pixel thresholds apply to the whole image, so small changes can pass. Clock digits, calendar dates and Health diagnostics can vary.

The Sway run excludes the first-start tour, authentication prompts, lock screen and compositor-specific Settings pages. It does not exercise real system actions or populate external services.

## Stress mixed outputs and renderer memory

Use the [headless stress prerequisites](Performance.md#stress-a-headless-session). This run exercises 400 hotplug cycles and 2,000 panel open/close pairs after warm-up.

```sh
scripts/stress target/release/kanade --mixed-outputs --rounds 400 --rss-every 50
```

The extra output alternates between 120 Hz at scale 1.25 and 60 Hz at scale 1.5. The script checks Umbriel’s current mode and scale before removing the output with Quick Settings or Calendar open. Checkpoints show renderer RSS, file descriptors, threads and GPU allocations. The `late_growth` row compares rounds 300 and 400 before the final single-output interactions.

Choose MiB limits from repeated runs on the same driver. Use `--max-growth` and `--max-gpu-growth` for warm baseline to final idle, or `--max-late-growth` and `--max-late-gpu-growth` for the last quarter. Late limits enable both checkpoints automatically and require at least two rounds. GPU samples sum Linux DRM `drm-total-*` memory counters once per client and device. Missing or unreadable counters print `unavailable` and fail any budget that needs that sample. Run `scripts/stress-test` for offline checks.

## Niri window previews

Run [scripts/niri-preview-smoke](../../scripts/niri-preview-smoke) from the repository root with a built Kanade binary. It starts Niri inside a virtual KWin display with a private D-Bus and PipeWire session. Install Niri, KWin Wayland, dbus-daemon, PipeWire, WirePlumber, wl-clipboard, GTK 3, PyGObject and Pillow. The live preview check also needs `gst-launch-1.0` with the GL and PipeWire plugins.

```sh
scripts/niri-preview-smoke --fallback target/debug/kanade
scripts/niri-preview-smoke target/debug/kanade
```

The first command hides the encoder from Kanade and checks for an icon and title in the [overview](Overview.md). The second checks that a window on another workspace changes from red to green in its thumbnail. Both check that preview capture preserves the test clipboard and that no casts remain after dismissal.

Stock Niri 26.04 lacks a GBM device in nested mode. Only the fallback is expected to pass there. A fallback pass leaves live capture unverified.

## Inspect a running shell

Run `kanade ui inspect` for one compact JSON line. To follow a resize or an island transition, collect a short trace while interacting with the shell in another window.

```sh
for i in $(seq 1 40); do
    kanade ui inspect --window kanade || break
    sleep 0.05
done | jq --unbuffered -c '{t_ns, layout: .windows[0].size, motion, cpu_submission}'
```

Remove the pipe to see every node. The window filter works like `ui describe` and only affects layout. Each window reports its last drawn size, scale and node roles. Bounds are left, top, width and height in logical pixels. Parent indices refer to the same sample's node array. The inspector omits node IDs, labels, values, monitor names and activity keys even in content mode. The shell refuses requests while locked or when `ui.describe = "off"`.

`t_ns` counts nanoseconds since the shell's first inspection. Polling can skip frames. Each entry in `motion` samples one monitor in runtime order at request time. Compare `shape` with `target` and follow the width, height and radius velocities in logical pixels per second. For repeatable sampling at exact times use `kanade motion inspect interruptions --at 75` offline.

`cpu_submission` summarizes up to 512 successful redraws across all windows. It is null before the first redraw. The percentiles and maximum measure CPU submission time in milliseconds. Budget counts indicate redraws taking longer than one refresh period at each listed rate. GPU completion and compositor presentation times are unknown. Stopping the loop ends inspection. No sampler remains running.

## Wallpaper picker motion

Add `--picker` to the candidate capture with `awww`, `awww-daemon` and `setpriv` installed. Kanade starts its own private daemon. Before opening the picker, the check samples the desktop as it changes from orange to navy using `outline`. This catches a backing image that hides Kanade's transition on Sway.

The check switches to `random` for two picker transitions from navy to orange. It runs `wallpaper set` with the grid open, then resets the wallpaper and runs `ui press` on the picture. All three two-second transitions must show at least four distinct frames outside the grid and settle on the expected color. A static image, abrupt cut or wrong final color leaves samples named `picker-desktop-*.png`, `picker-preview-*.png` or `picker-press-*.png`.

Run `scripts/visual-test` for the comparison and motion tests with Python and Pillow alone.
