# SDDM login screen

If SDDM already handles login, use this guide to install the Kanade theme. You need a Qt greeter and root access. The setup commands work even when the shell is stopped.

If you’re switching display managers, read the [installer options](Installation.md#installer-options) first. The `--sddm` option can replace your current display manager.

## Install the theme

**Check your wallpaper before setup.** The login screen uses it by default. The greeter account and anyone with read access to the backdrop can see the image. To keep it private, set `background = "none"` under `[sddm]` before you begin.

1. Run `kanade sddm enable` as your normal user. Follow the printed steps in order. Kanade prints the commands that need root and leaves them for you to run.
2. Run the directory preparation and `kanade sddm setup` steps as root when prompted. Setup installs the executable theme under `/usr/local/share/kanade-sddm/themes/`. Keep that tree root-owned. Only `/usr/local/share/kanade-sddm-data/` needs to be writable by your desktop user.
3. Run `kanade sddm sync` as your normal user when prompted. Then run the printed root command that writes `/etc/sddm.conf.d/zz-kanade.conf`.
4. Run `kanade sddm status` to check which theme SDDM will load. If another file wins, check `/etc/sddm.conf` and later entries in `/etc/sddm.conf.d/`. `kanade doctor` checks the greeter and file permissions.

`kanade sddm theme list` and `kanade sddm theme info kanade` inspect themes. Only the root-installed `kanade` theme supports selection and backdrop sync.

## Repair before logging out

Run `kanade sddm status` as your desktop user after an upgrade. Read the report even if the command succeeds. SDDM can read the overlay while the selected theme is missing or outdated.

Follow the printed steps in order. Stop if a step fails.

1. If the report names stale theme files or a missing or stale `theme.conf.user`, run `kanade sddm setup` as root using the same Kanade version as your desktop. Both manual and automatic sync wait for a current installation.
2. If the data directory is missing, run the printed `install -d` command as root. It uses the desktop user's numeric IDs. Inspect an existing directory before changing ownership. If the directory or backdrop is a link, inspect it and move the link aside before rerunning status.
3. Run `kanade sddm sync` as your desktop user. This replaces or removes only the backdrop. An old image can remain visible after switching to a solid background until sync succeeds.
4. If another config overrides the theme, edit the file the report names. Recheck status before logging out.

## Change the backdrop

To use a separate picture, add this to your [configuration](Configuration.md) and run `kanade sddm sync`.

```toml
[sddm]
background = "path"
background_path = "~/Pictures/login.png"
```

For automatic updates, use `background = "wallpaper"` and `sync = true`. Sync starts off. If no wallpaper is available, the greeter renders a layered atmospheric aurora gradient matched to your `finish` and `tone`. If you chose `"path"` and the file is unreadable, `kanade sddm sync` reports an error.

Kanade applies `sddm.blur` and `sddm.dim`, removes metadata and limits the picture to 16 MiB. Pointing the theme directly at a large file bypasses that check and can stall the greeter.

## Return to the previous theme

Run `kanade sddm disable` as your normal user. It stops wallpaper sync, removes the backdrop and prints the root commands to remove Kanade's SDDM configuration and theme files.

If you can't reach the graphical login, switch to a text console with Ctrl+Alt+F3 and log in. **Restarting SDDM logs out everyone using the graphical desktop.** Save any open work before running these commands.

```sh
sudo mv -n /etc/sddm.conf.d/zz-kanade.conf /etc/sddm.conf.d/zz-kanade.conf.disabled
sudo systemctl restart sddm
```
