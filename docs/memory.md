# Measure Kanade’s memory use

Run [scripts/memory](../scripts/memory) from the repository root. It reads Linux process, GPU and cgroup counters for a running systemd user unit.

For a renderer outside systemd, use [scripts/perf](wiki/Performance.md) with its PID to sample idle CPU and RSS. It also analyzes frame logs.

## Take one sample

For the [niri user service](wiki/Niri.md#startup), wait until the Island shows the clock. Take a baseline, open Controls, then sample again while Controls is still visible. The last word labels each row.

```sh
UNIT=kanade.service scripts/memory sample rest
kanade controls open
UNIT=kanade.service scripts/memory sample controls
```

`sample` only reads counters. If it reports that the unit runs no shell, check `systemctl --user status kanade.service`. Set `UNIT` to the unit running the build you want to measure. The default is `kanade-memory`.

## Compare a full session

**This run locks your session.** Make sure you can unlock it with your password. Close any open panels first and enable the modules you want to measure.

The script opens Controls, Media, Notifications, Launcher, Tray, Clipboard, Calendar and Weather in turn. It then collapses the Island, opens and closes Settings, locks the session and waits for you to unlock it.

```sh
UNIT=kanade.service KANADE="$HOME/.local/bin/kanade" scripts/memory
```

`UNIT` picks the process to measure. `KANADE` picks the CLI that drives it (default `target/debug/kanade`). Changing only the CLI still measures the same running build.

When comparing builds, record the revision, monitor layout, GPU driver, enabled modules and visible content. Repeat each run under the same conditions and compare matching rows.

## Read the columns

[The sampler](../scripts/memory.awk) reports MiB. The columns overlap, so adding them double-counts memory.

| Columns | What they measure |
| --- | --- |
| `rss`, `pss`, `anon`, `swap`, `file` | Renderer resident memory, its proportional share of resident pages, anonymous memory, swapped pages and file-backed PSS. Read `anon` alongside `swap`. |
| `gpu`, `gpu-res` | Total and resident GPU buffers reported by DRM clients. RSS can miss these buffers. At rest or on CPU-rendered frames (<= 524,288 drawn px via `tiny-skia`/`wl_shm`), Kanade tears down Vulkan so `0.0` MiB is expected (`KANADE_FORCE_GPU=1` bypasses CPU routing); a zero during GPU rendering can also mean the driver lacks these counters. |
| `cgroup`, `peak` | Current and peak memory charged to the whole unit. A dash means the peak is unavailable. |
| Second `anon`, `cache`, `shmem`, `slab-r` | The unit’s anonymous memory, file cache excluding shared memory, shared memory and reclaimable kernel slab. |
| `others` | Combined PSS of other readable processes in the unit, including the Umbriel recovery parent when present. |

Idle background sources share a single reactor and supervised source threads use 512 KiB stacks, keeping idle `anon` low. If a unit runs `kanade-recover`, the sampler follows its renderer child. If the renderer changes mid-sample, wait for the shell to settle and try again.
