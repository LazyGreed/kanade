# Automation

In Settings, open Automation, choose an event, one or more actions and a priority, then select **Save rule**. New rules go to the end of the list. Use **Edit** to change a rule in place or **Remove rule** to delete it immediately. **Reload rules** discards the current edit and reads the file again.

Select **If…** to check a second condition while the event matches. Choose actions under **Then** and **Else**. Leave every Else step on **Keep** to try the next rule when the condition is false. Missing weather, time or battery data skips the corresponding condition and both branches. Select **Always** to remove the condition and Else actions.

A temporary Focus profile takes priority. When Focus ends, Kanade checks `contexts.toml` first, then applies the highest priority matching Automation rule. High beats Normal (the default), then Low. Ties go to the first match. When the winner stops matching, Kanade checks the remaining rules again. When no rule matches, the current manual or scheduled appearance returns. Actions affect the shell only. They do not run commands, change CPU settings or write to the selected appearance profile.

| Event | Condition |
| --- | --- |
| Workspace | Exact name or positive workspace number on the focused output |
| App | Exact focused app ID, including case |
| Time | Local 24-hour range, including the start and excluding the end. Ranges can cross midnight. |
| Weather | Clear, cloudy, fog, rain, snow or storm. Requires Weather and a fresh forecast for the configured location. Rain includes drizzle and rain showers. Snow includes snow showers. |
| Power | Discharging at or below a percentage from 0 to 100, or plugged in, including a full battery. Requires the battery module. |

Steps run in this order. Select **Keep** to skip a step.

1. **Profile** selects Custom, Studio, Notebook or Glass.
2. **Corners** overrides the profile’s shape. Finish follows the selected material.
3. **Power mode** adjusts shell effects. Performance disables blur. Save energy also makes surfaces solid. Adaptive uses Performance while discharging above 20% and Save energy at 20% or below. With no discharge reading, it leaves effects unchanged. Adaptive needs the battery module. Dynamic uses Save energy while discharging at 20% or below, Performance during fullscreen or casting otherwise, and the selected effects at other times. Casting detection requires Privacy.

## Editing the file

Settings saves rules in `$XDG_CONFIG_HOME/kanade/automation/workflows.toml`, normally `~/.config/kanade/automation/workflows.toml`. This example gives the editor priority. Overnight, rain selects Notebook with Dynamic effects. Other known weather selects Glass.

```toml
[[rule]]
when = "app"
value = "editor"
priority = "high"
action = ["glass", "square", "adaptive"]

[[rule]]
when = "time"
value = "22:00-07:00"
if = "weather"
if_value = "rain"
action = ["notebook", "dynamic"]
else = "glass"
```

Use `workspace`, `index`, `app`, `time`, `weather`, `battery` or `charging` for `when` or `if`. Pair `if` with `if_value`. Only a conditional rule accepts `else`, which uses the same format as `action`. Weather accepts `clear`, `cloudy`, `fog`, `rain`, `snow` or `storm`. Quote every value, including numbers. Use an empty string for `charging`. Set `priority` to `high`, `normal` or `low`. Use one action string or an array with at most one selection per step, in order. Profiles are `custom`, `studio`, `notebook` and `glass`. Corners are `finish`, `rounded`, `balanced` and `square`. Power modes are `saver`, `performance`, `adaptive` and `dynamic`. Omit skipped steps.

The file size limit is 16 KiB. Kanade refuses symbolic links, unknown fields and invalid rules. A failed live reload leaves the previous configuration active. If another editor changed the file, reload the rules before repeating your edit.
