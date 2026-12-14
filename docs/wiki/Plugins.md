# Plugins

A plugin is a program you run yourself. It sends plain data through `kanade activity plugin v1`. Kanade never loads the program or executes commands from its messages. Review any script before running it with your account’s permissions.

With Kanade running and the `live` and `desk` modules enabled, try the ten-second [countdown](../../examples/plugins/countdown.sh) from the repository root.

```sh
sh examples/plugins/countdown.sh
```

## Publish a desktop widget

```sh
kanade activity plugin v1 widget show org.example.disk 60 'Home disk' '42 GB used' 42%
kanade activity plugin v1 widget update org.example.disk 60 'Home disk' '43 GB used' 43%
kanade activity plugin v1 widget remove org.example.disk
```

`show` creates a widget. `update` replaces all its fields and restarts expiry. Both take an ID, a lifetime in whole seconds from 1 to 3600, required text, an optional value, then optional progress. Quote each field as a single argument. Pass `''` for an empty value to show progress alone. `42`, `42%` and `0.42` all mean 42 percent.

Kanade collapses whitespace and limits text and value to 48 and 24 characters. Long lines may be elided. Omit optional fields on update to clear them. Refresh before expiry. Kanade coalesces changes within 250 ms. Widgets disappear on shell restart.

The Desk fits up to three passive widgets per session in ID order, starting at its configured corner on each output. Built-in faces take priority. Widgets without room stay hidden. They take no keyboard or pointer input. No built-in face needs to be enabled.

## Post to the Island

```sh
kanade activity plugin v1 island start org.example.export 'Exporting'
kanade activity plugin v1 island actions org.example.export pause=Pause
kanade activity plugin v1 island wait org.example.export --timeout 10
kanade activity plugin v1 island end org.example.export 'Exported'
```

The Island needs only `live`. Use `start`, `detail`, `progress`, `touch`, `actions`, `pressed`, `wait`, `end`, `fail` and `list` as described in [Live Activities](Live-Activities.md). The same eight Activity slots, action queue and stale timeout apply. Handle button keys in your program. `run` is outside the plugin API.

## Identity and failures

IDs use 1–64 ASCII letters, digits, periods, underscores or hyphens. `notification.` and `launcher.` are reserved prefixes. Widget and Island IDs are independent. Pick a unique ID per producer or run. IDs are shared within the session and provide no authentication. Avoid sensitive data in arguments or on screen.

Check exit status. Unknown versions, invalid input, disabled modules and a locked session cause requests to fail. `show` fails on duplicates or a full Desk. `update` and `remove` fail for missing or expired IDs. A failed update leaves an existing widget unchanged. Desk widgets hide during lock and continue to expire. After unlocking, recreate an expired widget with `show`.
