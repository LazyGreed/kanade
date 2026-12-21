# Performance

Run [scripts/perf](../../scripts/perf) from the repository root with Python 3. Compare builds with the same monitors, content and open panels.

## Idle CPU and memory

Close the panels and wait for the clock. Replace `1234` with the running renderer PID. On Umbriel, choose the child of `kanade-recover`.

```sh
scripts/perf idle 1234 --seconds 30
```

CPU is the mean over the interval, with one core at 100%. Peak RSS is the highest one-second sample and can miss short spikes. For GPU buffers, other processes and cgroup totals, see [memory sampling](../memory.md).

## Redraw time

For a manual session, start the shell once with frame logging. Reproduce the interaction, then analyze the log from another terminal in the same directory.

```sh
KANADE_FRAMES=1 kanade 2>frames.log
scripts/perf frames frames.log
```

The first line gives p50, p95 and p99 CPU time from redraw start through submission. The second gives gaps between the starts of redraws that submitted, including time spent on intervening skipped redraws. The renderer logs each interval to 0.1 ms. The analyzer drops the first interval per namespace and resets on zero. A log without usable intervals reports gaps as unavailable.

Use `--window kanade` for the Island on one output. Multiple outputs can share a namespace. A whole-session log includes startup and idle pauses, so use a single interaction or the stress script's active sample to judge pacing. At 60, 120 and 144 Hz, `work_misses` and `gap_misses` count samples longer than one refresh period. These are comparisons against budgets. They cannot establish the display refresh rate, GPU completion time or dropped frames.

At 240 Hz each refresh takes about 4.17 ms. A configured window with no pending callback redraws immediately after handled input and requests a callback with that frame. Further input shares the pending redraw. Callbacks stop once a redraw has no new input or animation.

Pointer motion and drag handlers still receive every event. While a Wayland frame callback is pending, repeated motion over the same target skips redundant layer visibility checks. Hover transitions and service changes still trigger checks.

## Hybrid CPU/GPU rendering and idle memory

Kanade routes frames whose drawn area is at most 524,288 physical pixels (such as the idle Island and small popups) to its CPU renderer (`tiny-skia` over `wl_shm`, 0 MiB GPU GEM). Larger surfaces route to the Vulkan/Vello GPU backend. Set `KANADE_FORCE_GPU=1` to force GPU rendering for all windows. When no GPU-rendered windows remain open, Kanade persists its Vulkan `wgpu::PipelineCache` (keyed per adapter/driver under `$XDG_CACHE_HOME/kanade/gpu/` with checksum validation and a 16 MiB cap) and tears down the Vulkan device completely so idle GPU memory drops to zero while keeping subsequent GPU wake-ups fast.

Idle background sources share a single reactor, and supervised source threads run on 512 KiB stacks to keep resident anonymous memory low.

## GPU buffer uploads

Run `grep '^gpu uploads ' frames.log` on the manual log above. The [GPU renderer](../../crates/runtime/src/graphics/gpu/upload.rs) logs one row per GPU-submitted frame (CPU-rendered frames do not emit `gpu uploads` lines). Rows have no window name, so a log with several windows mixes their samples.

- `created` counts new draw-input buffers, including replacements when an input grows.
- `reused` counts uploads into existing buffers, including reuse within the same frame.
- `bytes` sums the input data copied during that frame.
- `destination_bytes` is the capacity retained for future uploads at frame end. It excludes staging memory and temporary buffers larger than 512 KiB. Compare this value across frames without adding it up.

The [runtime diagnostics](../../crates/runtime/src/diagnostics.rs) keep only the last 512 successful redraws. Their GPU estimate counts retained image textures, spare textures and the glyph atlas. It excludes padding, driver allocations, Vello and in-flight work.

## Stress a headless session

Run [scripts/stress](../../scripts/stress) from the repository root with a built Kanade binary, headless Umbriel, dbus-daemon and Python 3 with Pillow.

```sh
scripts/stress target/debug/kanade --rounds 20 --seconds 5
```

The cold sample measures process launch to the first poll that sees a submission in the renderer log. Polling every 100 ms makes this an upper bound. It includes process setup and leaves OS caches intact. The accompanying maximum CPU time covers all submissions already logged at that poll.

After a warm-up round, the script samples idle behavior before and after stress. Each round adds an output, removes it while Quick Settings is open and cycles through Timer, Notifications, Calendar and Settings. A renderer restart or missing Island or Dock layer fails the check.

`--seconds` sets each idle interval. Optional limits apply to final idle CPU (`--max-cpu`, percent of one core), final RSS (`--max-rss`, MiB), RSS change since baseline (`--max-growth`, MiB) and final idle redraw attempts per second (`--max-redraws`). Attempts include redraws without a submission. `--max-p95` limits the 95th percentile of submitted frame work during the rounds in milliseconds.

After the rounds, the script measures six interactions on one output with motion enabled. Quick Settings, Calendar and Notifications each open and close. Each command starts a separate sample so the first gap after a pause is excluded. The script treats 100 ms without an Island redraw as completion. A stall that long can end a sample early, and an update inside that interval can extend it. Missing submission intervals or a failure to settle within five seconds fail the run. Use `--max-gap-p95` to bound the pooled active p95 gap in milliseconds. The final idle sample follows these transitions and a one-second settling period. Its RSS is a renderer snapshot at the end of the interval.

With dbus-python and PyGObject, the script also simulates logind sleep and wake on a private bus and checks that Kanade reacquires its sleep inhibitor. A **SKIP** means that check did not run. Run [scripts/stress-test](../../scripts/stress-test) to test the measurements and failure handling without a compositor.

## Compare Quick Settings reopen paths

Use the stress script’s prerequisites, Bubblewrap (`bwrap`) with user namespaces and a release build. [scripts/reopen](../../scripts/reopen) starts a fresh temporary home and private bus with motion enabled. It verifies that Umbriel reports one 1280×720 headless output at the requested refresh rate.

```sh
scripts/reopen-test && (
    for hz in 60 120 144 240; do
        scripts/reopen target/release/kanade --hz "$hz" --rounds 5 || exit 1
    done
)
```

The loop stops at the first failure, including a mismatch between the requested and current mode. Omit `--hz` for 120 Hz. The 240 Hz option applies to `scripts/reopen` only.

The session uses light Paper with appearance sync off. The Dock starts without pinned apps so its icons do not warm the renderer. Quick Settings shows both numeric readouts. Volume defaults to 0 with Pulse pointed at an absent private socket. Bubblewrap mounts a read-only fixture at `/sys/class/backlight` for 65% brightness. The script sends no level changes.

`startup` covers shell launch. `cold` is the first Quick Settings visit in that process. OS caches remain intact. Each round opens Quick Settings after collapse (`reopen`), collapses it again, opens Calendar (`calendar`), switches directly to Quick Settings (`switch`) and closes it. Compare matching round numbers on the same machine and build profile.

The first and last observed times run from process or CLI launch to the poll that sees each Island submission. These upper bounds include process startup and scheduling. The script polls every millisecond for at least 400 ms after the first observed submission to cover the opening animation. It also requires 150 ms without Island redraws and checks renderer status for work still in progress. Neither wait counts toward the last submission time unless more frames arrive. A delayed callback can outlast that check, and an unrelated Island update during a transition can extend it.

Work includes the first submitted redraw and reports each transition’s peak. Gaps start fresh per command and include intervening skipped redraws. Misses compare CPU work and redraw intervals to the configured period. Headless timing cannot establish physical presentation. RSS is a renderer snapshot. Baseline and final idle rows count all windows over three seconds after one second to settle.

## Check a budget

For idle checks add `--max-cpu` in percent or `--max-rss` in MiB. For frames add `--hz 120 --max-misses 2` to allow two overruns at 120 Hz. With `--hz` alone the CPU allowance is zero. Add `--max-gap-misses 2` to allow up to two long gaps separately. This check requires measured intervals. Exit 1 means a budget was exceeded, exit 2 means invalid arguments or unavailable measurements.
