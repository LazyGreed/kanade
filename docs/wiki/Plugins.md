# Plugins

Use `kanade plugin run` to run a local shell script once in a sandbox and show one passive Desk widget or start one Island Activity. Importing a community file never starts a producer. Programs you run directly can also send data through `kanade activity plugin v1`.

## Try a sandboxed producer

From the repository root, inspect the [reading example](../../examples/plugins/focus.sh), then run it with Kanade open and the `live` and `desk` modules enabled.

~~~sh
kanade plugin inspect examples/plugins/focus.sh
kanade plugin run examples/plugins/focus.sh
~~~

`inspect` prints the ID prefix, byte count and escaped source without executing it. Each command reads the file anew. `run` takes a regular UTF-8 file up to 16 KiB. The final path component cannot be a symlink. Keep secrets out of the source, which is passed as a shell argument and may be visible to other local processes.

Use shell builtins and arithmetic. Write exactly one UTF-8 JSON object or TOML document to stdout, then exit successfully. The example prints JSON. Its TOML equivalent is

~~~toml
version = 1
[widget]
id = "reading"
seconds = 30
text = "Reading"
value = "18 of 30 pages"
percent = 60
~~~

Only `value` and `percent` are optional. Use 1–32 ASCII letters, digits, periods, underscores or hyphens for `id`. Supply whole numbers for `seconds` (1–3600) and `percent` (0–100). Keep `text` nonempty and within 48 characters, and `value` within 24. Control characters, unknown fields and actions are rejected.

For this widget, Kanade prefixes the ID with `local.` and a hash of the source, then sends one v1 `widget show` request. Identical scripts share a prefix. The command prints the full ID on success. The Desk expires the widget automatically. Wait for expiry before reusing the same ID or remove it with the v1 command below.

## Shell SDK

The [practice example](../../examples/plugins/practice.sh) calculates progress and shows a widget for one minute. From the repository root, inspect its permission and source before running it.

~~~sh
kanade plugin inspect examples/plugins/practice.sh
kanade plugin run examples/plugins/practice.sh
~~~

Add one comment line, `# kanade-sdk v1 widget` or `# kanade-sdk v1 island`, to load the built-in shell helpers. Call one helper once. Kanade supplies the functions inside the existing sandbox. They quote strings for JSON and write to stdout. The usual field limits apply. Pass decimal numbers without leading zeros.

~~~sh
# kanade-sdk v1 widget
kanade_widget practice 60 'Piano practice' '3 of 5 pieces' 60
~~~

The last two arguments are optional. Pass `''` for an empty value when showing only a percentage. To start an Activity instead, use a separate script.

~~~sh
# kanade-sdk v1 island
kanade_island practice 'Piano practice'
~~~

Both `inspect` and `run` reject unknown versions, unsupported permissions and repeated SDK declarations. Kanade checks the actual output against the declaration before publishing, even for handwritten JSON or TOML. A named producer's SDK permission must also match its manifest. Scripts without an SDK declaration keep their original behavior and receive no helpers.

## Named plugins

Save this example as `reading.toml` outside the config directory. A manifest has four required fields and an optional `permissions` list. The producer is inline shell source. Keep the whole file within the same 16 KiB limit as a script.

~~~toml
version = 1
name = "reading"
output = "island"
permissions = ["island"]
producer = '''
printf '%s\n' '{"version":1,"island":{"id":"book","title":"Reading"}}'
'''
~~~

Choose a name of 1–64 ASCII letters, digits, periods, underscores or hyphens. A leading period is forbidden. Use `output = "widget"` for the widget format above or `"island"` for an Activity. A named producer must match its declaration or nothing is published.

~~~sh
kanade plugin inspect-manifest reading.toml
kanade plugin enable reading.toml --grant island
kanade plugin list
kanade plugin inspect-named reading
~~~

`permissions` must contain exactly the declared output. Grant it once with `--grant island` or `--grant widget`. Older manifests without `permissions` still grant just their declared output when enabled. Extra or mismatched grants fail. Neither permission gives the producer access to the network, host files or other commands.

Inspection prints the name, output permission, SHA-256 of the entire manifest, ID prefix and escaped source. Enabling rereads the file and saves a private copy in `$XDG_STATE_HOME/kanade/plugins/reading.toml` (normally `~/.local/state/kanade/plugins/reading.toml`). Neither step executes code. `kanade plugin list` shows each enabled name and output type without running the producers. Check the saved copy with `inspect-named` before running it. Enabling and updating require Linux `openat2` and a regular file you own with no symlinks in its path and no group or other write access. The state directory and saved file must belong to you and deny all group and other permissions. Keep secrets out of both files.

With Kanade running and `live` enabled, run `kanade plugin run-named reading`. This runs the saved producer once in the sandbox. Island output sends only `island start`, with a 1–32 character ID as above and a nonempty, single-line title of up to 80 characters. Use the full ID printed after `Started` in `kanade activity plugin v1 island end <id>` to finish it.

Editing the original file leaves the saved copy unchanged. Enabling twice fails. `kanade plugin revoke reading` (also `disable reading`) deletes the saved copy, rollback copy and pending update. Existing widgets and Activities remain until removed or expired.

## Update or roll back a named plugin

Review the new file with `kanade plugin inspect-manifest /absolute/path/reading.toml`. Compare its SHA-256 with a digest from a trusted source or pin the exact bytes you reviewed. Set `$hash` to that 64-digit hexadecimal digest. Choose one of these commands.

~~~sh
# Replace the saved copy now without running it
kanade plugin update reading /absolute/path/reading.toml --sha256 "$hash"

# Or approve one automatic replacement on the next explicit run
kanade plugin trust-update reading /absolute/path/reading.toml --sha256 "$hash"
~~~

Both commands require the same name and output permission. To change permissions, revoke the old plugin and explicitly enable the new one. Updates also require an absolute path without `..`. Kanade never fetches updates.

`inspect-named` shows any pending pin. With a pin, `run-named` rereads and verifies the candidate before installing and running those bytes. Failure to verify stops the run and keeps the current copy and pin. Cancel the pin with `kanade plugin revoke-update reading`. A successful install clears the pin even if the producer later fails.

`kanade plugin rollback reading` restores the previous distinct copy once, checks its stored digest and clears pending trust without executing it. The private state file holds both snapshots and their checksums. Anyone able to rewrite that file can also rewrite the checksums.

## Sandbox requirements and failures

The runner supports x86-64 Linux with `/usr/bin/prlimit`, `/usr/bin/bwrap`, unprivileged user namespaces, seccomp and a compatible dynamically linked `/bin/sh`. It mounts the shell, loader and selected libraries read-only. The producer receives no host environment, home, display, session sockets, network access or external utilities. The syscall filter blocks creating sockets and child processes. Extra inherited descriptors that could survive exec cause the runner to refuse startup.

Limits are 1 CPU second, 3 seconds elapsed, 128 MiB of address space, 32 file descriptors and 8 KiB of stdout. Producer stderr is discarded. A setup error, failed exit, timeout or invalid output publishes nothing. If the example fails before publication, check both tools and support for Bubblewrap’s `--disable-userns` and `--as-pid-1` options. There is no unsandboxed fallback.

## Run a trusted external client

The following command runs with your account’s permissions outside the sandbox. Review the script first.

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
