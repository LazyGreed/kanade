# Measure Kanade’s memory use

Run [scripts/memory](../scripts/memory) from the repository root. It reads Linux process, GPU and cgroup counters for a running systemd user unit.

## Take one sample

For the [installed niri service](wiki/Installation.md), wait for the Island to return to Rest, then run the following command. The last word labels the row.

```sh
UNIT=kanade.service scripts/memory sample rest
```

Open a Surface and repeat with a different label. A single sample leaves the session alone. If the script says the unit runs no shell, check `systemctl --user status kanade.service`. Set `UNIT` to the unit that actually runs Kanade. The default is `kanade-memory`.

## Compare a full session

**This run locks your session.** Be ready to unlock it with your password. Start at Rest with the relevant Modules enabled. The script opens Controls, Media, Notifications, Launcher, Tray, Clipboard, Calendar and Weather in turn. It then collapses the Island, opens and closes Settings, locks the session and waits for you to unlock it.

```sh
UNIT=kanade.service KANADE="$HOME/.cargo/bin/kanade" scripts/memory
```

`KANADE` selects the CLI that drives the running shell. Changing it alone leaves the measured process unchanged. For a before-and-after comparison, run each build under the same conditions. Record the revision, monitor layout, GPU driver, enabled Modules and visible content. Repeat each run and compare matching rows.

## Read the columns

[The sampler](../scripts/memory.awk) reports MiB. The columns overlap, so adding them double-counts memory.

| Columns | What they measure |
| --- | --- |
| `rss`, `pss`, `anon`, `swap`, `file` | Renderer resident memory, its proportional share of resident pages, anonymous memory, swapped pages and file-backed PSS. Read `anon` alongside `swap`. |
| `gpu`, `gpu-res` | Total and resident GPU buffers reported by DRM clients. RSS can miss these buffers. A zero can mean the driver lacks these counters. |
| `cgroup`, `peak` | Current and peak memory charged to the whole unit. A dash means the peak is unavailable. |
| Second `anon`, `cache`, `shmem`, `slab-r` | The unit’s anonymous memory, file cache excluding shared memory, shared memory and reclaimable kernel slab. |
| `others` | Combined PSS of other readable processes in the unit, including the Umbriel recovery parent when present. |

If a unit runs `kanade-recover`, the sampler follows its renderer child. If the renderer changes mid-sample, wait for the shell to settle and try again.
