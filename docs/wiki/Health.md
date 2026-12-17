# Health

Run `kanade doctor` or open **Settings → Health**. A stopped source appears as a warning. An earlier panic appears as information because the worker may have recovered. `kanade status` shows the panic count, latest message and any stop reason for the current shell.

Most supervised sources wait five seconds after a panic and retry up to three times. A run lasting at least one minute resets that worker’s count. After four short failed runs, only that worker stops. Its data may be stale until the next shell start. Check the last message and resolve any missing dependency before starting a new session. A normal return never triggers a restart.

Compositor, idle, sleep, session, seat, clock and shared bus workers keep retrying after panics. Runtime services and source-specific connection retries have their own policies.

On Umbriel, the recovery parent keeps restarting an exited shell while the compositor runs. Its log records the child PID, exit status, uptime, delay and attempt number. The delay starts at 250 ms and doubles up to eight seconds. A run lasting 30 seconds resets the delay and count. If doctor cannot verify the parent, avoid stopping the shell while locked. A crash could leave the session blank.
