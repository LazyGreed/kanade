# Automation

In Settings, open Automation, choose an event and an action, then select **Save rule**. New rules go to the end of the list. Use **Edit** to change a rule in place or **Remove rule** to delete it immediately. **Reload rules** discards the current edit and reads the file again.

A temporary Focus profile takes priority. When Focus ends, Kanade checks `contexts.toml` first, then applies the first matching Automation rule. When no rule matches, the current manual or scheduled appearance returns. Actions affect the shell only. They do not run commands, change CPU settings or write to the selected appearance profile.

| Event | Condition |
| --- | --- |
| Workspace | Exact name or positive workspace number on the focused output |
| App | Exact focused app ID, including case |
| Time | Local 24-hour range, including the start and excluding the end. Ranges can cross midnight. |
| Power | Discharging at or below a percentage from 0 to 100, or plugged in, including a full battery. Requires the battery module. |

**Profile** selects Custom, Studio, Notebook or Glass. **Save energy** disables shell blur and uses solid surfaces. **Performance** disables shell blur and keeps the selected finish.

## Editing the file

Settings saves rules in `$XDG_CONFIG_HOME/kanade/automation/workflows.toml`, normally `~/.config/kanade/automation/workflows.toml`. To change priority, move whole tables in the file. This example gives a low battery priority over the evening profile.

```toml
[[rule]]
when = "battery"
value = "20"
action = "saver"

[[rule]]
when = "time"
value = "22:00-07:00"
action = "notebook"
```

Use `workspace`, `index`, `app`, `time`, `battery` or `charging` for `when`. Quote every value, including numbers. Use an empty string for `charging`. Actions are `custom`, `studio`, `notebook`, `glass`, `saver` and `performance`.

The file size limit is 16 KiB. Kanade refuses symbolic links, unknown fields and invalid rules. A failed live reload leaves the previous configuration active. If another editor changed the file, reload the rules before repeating your edit.
