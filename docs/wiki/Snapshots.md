# Desktop snapshots

Save a local setup before changing your desktop. Use a fresh name for each snapshot (1–64 ASCII letters, digits, underscores or hyphens).

```sh
kanade snapshot save work
kanade snapshot preview work
kanade snapshot restore work
```

Preview lists affected files without showing values or writing files. Restore prints an undo name. Run `kanade snapshot rollback undo-0` with the name printed by your restore. Both commands accept `--dry-run`. Restart Kanade after restoring. Avoid simultaneous edits. Each replacement is atomic, but an interruption can leave a partial restore. Preview the undo snapshot before recovery.

## Move a profile to another machine

Export a saved snapshot to a new file. The JSON contains private desktop preferences in plain text. Transfer it privately and review its contents before sharing.

```sh
kanade snapshot export work "$HOME/work.json"
```

On the destination machine, import under a fresh name. Import only saves a local snapshot. Preview lists the files that would change, including removals.

```sh
kanade snapshot import "$HOME/work.json" travel
kanade snapshot preview travel
```

Run `kanade snapshot restore travel` to apply the profile. Keep the printed rollback name.

Use an existing directory you own outside Kanade’s state and automation directories. It must be free of symlinks and only you may write to it. Avoid `..` in paths. Import requires a private regular file you own (mode 0600, no links). The limit is 16 MiB per profile and 1 MiB per embedded file. Export and import refuse to overwrite existing files.

## Contents and privacy

Snapshots capture transferable settings from user TOML layers and Settings, including per-output overrides, Desk positions and notification rules. Restore writes them to Settings. Hand-written layers stay in place and can supply values absent from the snapshot. Desk canvas order, backgrounds, Dock design, context rules and workflows are replaced, including removal of files absent when saved. Comments and formatting may change.

Hooks, gesture commands, quicklinks, PAM settings, clipboard exclusions and subscription URLs stay local. Credentials, notes, plugins, scripts, session windows and referenced assets are excluded. Snapshots can contain private app IDs, paths and locations. Keep them private under `$XDG_STATE_HOME/kanade/snapshots` (default `~/.local/state/kanade/snapshots`). Files use mode 0600 and the snapshot directory uses 0700. Remove old snapshots there when no longer needed.
