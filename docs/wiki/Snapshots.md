# Desktop snapshots

Save a local setup before changing your desktop. Use a fresh name for each snapshot (1–64 ASCII letters, digits, underscores or hyphens).

```sh
kanade snapshot save work
kanade snapshot preview work
kanade snapshot restore work
```

Preview lists affected files without showing values or writing files. Restore prints an undo name. Run `kanade snapshot rollback undo-0` with the name printed by your restore. Both commands accept `--dry-run`. Restart Kanade after restoring. Avoid simultaneous edits. Each replacement is atomic, but an interruption can leave a partial restore. Preview the undo snapshot before recovery.

Snapshots capture transferable settings from user TOML layers and Settings, including per-output overrides, Desk positions and notification rules. Restore writes them to Settings. Hand-written layers stay in place and can supply values absent from the snapshot. Desk canvas order, backgrounds, Dock design, context rules and workflows are replaced, including removal of files absent when saved. Comments and formatting may change.

Hooks, gesture commands, quicklinks, PAM settings, clipboard exclusions and subscription URLs stay local. Credentials, notes, plugins, scripts, session windows and referenced assets are excluded. Snapshots can contain private app IDs, paths and locations. Keep them private under `$XDG_STATE_HOME/kanade/snapshots` (default `~/.local/state/kanade/snapshots`). Files use mode 0600 and the snapshot directory uses 0700. Remove old snapshots there when no longer needed.
