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

## Check a budget

For idle checks add `--max-cpu` in percent or `--max-rss` in MiB. For frames add `--hz 120 --max-misses 2` to allow two overruns at 120 Hz. With `--hz` alone the allowance is zero. Exit 1 means a budget was exceeded, exit 2 means invalid arguments or unavailable measurements.
