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

The script reports p50, p95 and p99 for submitted frames across all windows. `work_misses` counts redraws whose CPU work through submission exceeded one refresh period at 60, 120 or 144 Hz. GPU completion and compositor presentation are unknown, so these counts cannot tell you how many frames the display dropped.

The [runtime diagnostics](../../crates/runtime/src/diagnostics.rs) keep only the last 512 successful redraws. Their GPU estimate counts retained image textures, spare textures and the glyph atlas. It excludes padding, driver allocations, Vello and in-flight work.

## Stress a headless session

Run [scripts/stress](../../scripts/stress) from the repository root with a built Kanade binary, headless Umbriel, dbus-daemon and Python 3 with Pillow.

```sh
scripts/stress target/debug/kanade --rounds 20 --seconds 5
```

After a warm-up round, the script samples idle behavior before and after the requested rounds. Each round adds an output, removes it while Quick Settings is open and cycles through Timer, Notifications, Calendar and Settings. A renderer restart or missing Island or Dock layer fails the check.

`--seconds` sets each idle interval. Optional limits apply to final idle CPU (`--max-cpu`, percent of one core), final RSS (`--max-rss`, MiB), RSS change since baseline (`--max-growth`, MiB) and final idle redraw attempts per second (`--max-redraws`). Attempts include redraws without a submission. `--max-p95` limits the 95th percentile of submitted frame work during the rounds in milliseconds.

With dbus-python and PyGObject, the script also simulates logind sleep and wake on a private bus and checks that Kanade reacquires its sleep inhibitor. A **SKIP** means that check did not run. Run [scripts/stress-test](../../scripts/stress-test) to test the measurements and failure handling without a compositor.

## Check a budget

For idle checks add `--max-cpu` in percent or `--max-rss` in MiB. For frames add `--hz 120 --max-misses 2` to allow two overruns at 120 Hz. With `--hz` alone the allowance is zero. Exit 1 means a budget was exceeded, exit 2 means invalid arguments or unavailable measurements.
