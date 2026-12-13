# SDDM login screen

Use this theme if SDDM already handles login. You'll need a Qt greeter and root access for installation. You can run the setup commands without a running Kanade shell.

## Install the theme

The default backdrop uses your wallpaper. The login screen user and anyone with read access to the backdrop file can see it. To avoid publishing your wallpaper, set `background = "none"` under `[sddm]` before setup.

1. Run `kanade sddm enable` as your normal user. Follow the printed steps in order. Kanade prints the commands that need root and leaves them for you to run.
2. Run the directory preparation and `kanade sddm setup` steps as root when prompted. Setup installs the executable theme under `/usr/local/share/kanade-sddm/themes/`. Keep that tree root-owned. Only `/usr/local/share/kanade-sddm-data/` needs to be writable by your desktop user.
3. Run `kanade sddm sync` as your normal user when prompted. Then run the printed root command that writes `/etc/sddm.conf.d/zz-kanade.conf`.
4. Run `kanade sddm status` to check which theme SDDM will load. If another file wins, check `/etc/sddm.conf` and later entries in `/etc/sddm.conf.d/`. `kanade doctor` checks the greeter and file permissions.

`kanade sddm theme list` and `kanade sddm theme info kanade` inspect themes. Only the root-installed `kanade` theme supports selection and backdrop sync.

## Change the backdrop

To use a separate picture, add this to your [configuration](Configuration.md) and run `kanade sddm sync`.

```toml
[sddm]
background = "path"
background_path = "~/Pictures/login.png"
```

For automatic updates, use `background = "wallpaper"` and `sync = true`. Automatic sync is off by default. If there's no wallpaper, the theme uses its solid background. An unreadable explicit path causes an error.

Kanade applies `sddm.blur` and `sddm.dim`, removes metadata and limits the picture to 16 MiB. Pointing the theme directly at a large file bypasses that check and can stall the greeter.

## Return to the previous theme

Run `kanade sddm disable` as your normal user. It stops wallpaper sync, removes the backdrop and prints the root commands to remove Kanade's SDDM configuration and theme files.

If you can't reach the graphical login, switch to a text console with Ctrl+Alt+F3 and log in. **Restarting SDDM logs out everyone using the graphical desktop.** Save any open work before running these commands.

```sh
sudo rm /etc/sddm.conf.d/zz-kanade.conf
sudo systemctl restart sddm
```
