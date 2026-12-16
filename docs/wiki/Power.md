# Power menu

Run `kanade session menu` to open the full-screen menu on the focused monitor. Click an action or use Left, Right or Tab to move the focus ring. Enter or Space selects the focused action. If the ring is hidden, the first navigation or selection key reveals it.

**Lock** appears when the lock module is on. **Sleep** requests suspend immediately. Check [idle and locking](Keyboard.md#idle-and-locking) before relying on suspend to lock your screen.

**Restart**, **Power off** and **Log out** start a 60-second countdown. Save your work and check any warnings. Keyboard focus starts on **Cancel**. Choose the action marked **now** to finish early.

**Escape and clicking the backdrop close the menu while the countdown continues.** To stop it, choose **Cancel** or run `kanade session cancel`. Reopen the menu to check the remaining time.

See [Session and power](CLI.md#session-and-power) for commands and refusal handling.

## Battery and app activity

While discharging, Controls prefers UPower’s time to empty. If it is unavailable, Kanade divides remaining energy (Wh) by the current discharge rate (W). The estimate changes with load and stays hidden without usable data.

Enable `desk.resources` to see the busiest matched app alongside CPU and RAM. Kanade samples up to 64 app scopes in your systemd user `app.slice` every ten seconds and matches scopes to open desktop apps. App CPU is a proxy for activity. A full logical CPU reads 100%, and multiple cores can exceed that. It does not measure app watts. The app label stays hidden until two samples show at least 1% CPU.

## After waking

With the lock module enabled, Kanade checks with logind if the wake signal goes missing. It waits for logind to confirm that sleep has ended before treating the session as awake. Run `kanade status` to check whether Kanade holds the delay inhibitor for the next suspend.

External brightness controls can disappear briefly while a monitor wakes. Kanade scans again after a wake or display change and retries failed DDC/CI reads on later scans. If audio controls stop updating during a sound server restart, Kanade retries the Pulse connection every five seconds and rereads the default speaker and microphone.
