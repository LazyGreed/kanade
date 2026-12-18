//! `kanade doctor`: read-only diagnostics of what Kanade runs on, a line
//! each: versions, the shell, niri, the Wayland protocols, the buses and PipeWire, the config, the
//! Modules it turns on and what each needs outside Kanade. Runs without a shell, which may be what
//! is wrong, so it reads everything itself. A failure means Kanade, or a Module that is on, cannot work; a
//! warning, that it runs worse. There is no fix mode yet: Kanade owns no state a fix could touch.
//! Settings' Health page shows the same checks from inside the shell (`in_shell`), read-only too.

mod wayland;

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::bus::{Argument, Bus};

use crate::cli::{self, Reply};
use crate::config::{self, Config, Preference};
use crate::lock;
use crate::look::Finish;
use crate::modules::{self, Module, Provider};
use crate::sddm;
use crate::sources::json::Json;
use crate::sources::{
    binds, bus, compositor, keys, niri, pipewire, radios, recording, sound,
    umbriel as umbriel_source, wake, wallpaper,
};

// the oldest niri Kanade follows
const NIRI: (u32, u32) = (26, 4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Info,
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub verdict: Verdict,
    pub text: String,

    // lines under it, like each config problem
    pub detail: Vec<String>,
}

impl Check {
    fn info(text: String) -> Check {
        Check::new(Verdict::Info, text)
    }

    fn ok(text: String) -> Check {
        Check::new(Verdict::Ok, text)
    }

    fn warn(text: String) -> Check {
        Check::new(Verdict::Warn, text)
    }

    fn fail(text: String) -> Check {
        Check::new(Verdict::Fail, text)
    }

    fn new(verdict: Verdict, text: String) -> Check {
        Check {
            verdict,
            text,
            detail: Vec::new(),
        }
    }

    fn render(&self) -> String {
        let verdict = match self.verdict {
            Verdict::Info => "info",
            Verdict::Ok => "ok",
            Verdict::Warn => "warn",
            Verdict::Fail => "fail",
        };

        std::iter::once(format!("{verdict:<4} {}", self.text))
            .chain(self.detail.iter().map(|line| format!("       {line}")))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// fails when any check does
pub fn run() -> ExitCode {
    let reply = cli::call(&[String::from("status")]);
    let (shell, pid) = shell(&reply);
    let status = match &reply {
        Ok(Reply::Done(status)) if pid.is_some() => status.as_str(),
        _ => "",
    };
    let checks = gather(shell, pid, status);

    let report: String = checks
        .iter()
        .map(|check| format!("{}\n", check.render()))
        .collect();

    cli::print(
        &report,
        match checks.iter().any(|check| check.verdict == Verdict::Fail) {
            true => ExitCode::FAILURE,
            false => ExitCode::SUCCESS,
        },
    )
}

/*
 * the checks of the shell this runs in, for Settings' Health page: the same as
 * `kanade doctor`, which would only ask this shell about itself. Slow and blocking, so off the draw
 * thread
 */
pub fn in_shell() -> Vec<Check> {
    let pid = std::process::id();
    let shell = Check::ok(format!(
        "shell: running kanade {}, protocol {}, pid {pid}",
        env!("CARGO_PKG_VERSION"),
        cli::PROTOCOL
    ));

    let mut lines = crate::supervise::status();
    lines.extend(crate::recovery::status());
    gather(shell, Some(pid), &lines.join("\n"))
}

// every check, with `shell` the check of the shell and `pid` its pid when it runs and is talked to
fn gather(shell: Check, pid: Option<u32>, status: &str) -> Vec<Check> {
    let (config, problems) = config::read();
    let running = pid.is_some();

    let mut checks = vec![
        Check::ok(format!(
            "kanade {}, protocol {}",
            env!("CARGO_PKG_VERSION"),
            cli::PROTOCOL
        )),
        shell,
        unit(pid, status),
    ];
    checks.extend(status.lines().filter_map(source_check));

    let blur = uses_blur(&config);
    checks.extend(compositor(blur));

    // Umbriel has no background-effect protocol; its layer rule is what blurs behind a pane
    let protocol_blur = blur && compositor::active() != compositor::Compositor::Umbriel;

    checks.extend(wayland::check(protocol_blur));
    checks.extend(sockets());
    checks.push(config_check(problems));
    checks.extend(modules(&config, running));
    checks.extend(backdrop(&config));
    checks.extend(login_screen(&config));
    checks.extend(protocol_blur.then(blur_check).flatten());
    checks.extend(screencast_check(&config));
    checks.extend(recording_check(&config));
    checks.extend(sounds(&config));

    checks
}

/*
 * a shell that is not running is no fault of doctor's to fix; one that cannot be talked to is.
 * With the pid of one that runs and is talked to
 */
fn shell(reply: &Result<Reply, String>) -> (Check, Option<u32>) {
    match reply {
        Ok(Reply::Done(status)) => shell_status(status.lines().next().unwrap_or_default()),
        Ok(Reply::Refused(refused)) => (
            Check::fail(format!("shell: refused status: {refused}")),
            None,
        ),
        Ok(Reply::Unknown(unknown)) => (
            Check::fail(format!("shell: status unclear: {unknown}")),
            None,
        ),
        Err(problem) if problem.starts_with("no shell is running") => {
            (Check::warn(format!("shell: {problem}")), None)
        }
        Err(problem) => (Check::fail(format!("shell: {problem}")), None),
    }
}

// A past panic can belong to a worker that has since recovered. Only stops need attention.
fn source_check(line: &str) -> Option<Check> {
    let source = line.strip_prefix("source ")?;
    let (heading, _) = source.split_once(':')?;
    if heading.ends_with(" stopped") {
        Some(Check::warn(line.to_owned()))
    } else if heading.ends_with(" panicked once")
        || heading.ends_with(" times, last") && heading.contains(" panicked ")
    {
        Some(Check::info(line.to_owned()))
    } else {
        None
    }
}

// from the first line of its status, like "kanade 0.1.0, protocol 4, pid 1234"
fn shell_status(first: &str) -> (Check, Option<u32>) {
    let said = first
        .rsplit_once(", protocol ")
        .and_then(|(_, rest)| rest.split_once(", pid "))
        .and_then(|(protocol, pid)| {
            Some((protocol.parse::<u32>().ok()?, pid.parse::<u32>().ok()?))
        });

    match said {
        Some((cli::PROTOCOL, pid)) => (Check::ok(format!("shell: running {first}")), Some(pid)),
        _ => (
            Check::fail(format!(
                "shell: running {first}, not protocol {}; restart it",
                cli::PROTOCOL
            )),
            None,
        ),
    }
}

const SYSTEMD: &str = "org.freedesktop.systemd1";

// what systemd says of the unit
#[derive(Default)]
struct Unit {
    load: String,
    active: String,
    // UnitFileState: whether the next session starts it
    file: String,
    // MainPID, 0 when it runs nothing
    pid: u32,
}

/*
 * the user unit that restarts a crashed shell, which a locked session needs, with
 * `shell` the pid of the shell doctor talked to
 */
fn unit(shell: Option<u32>, status: &str) -> Check {
    if compositor::active() == compositor::Compositor::Umbriel {
        return recovery(shell, status);
    }
    let bus = Bus::session();

    if !bus::reachable(bus) {
        return Check::warn(format!(
            "unit {}: unknown, the session bus is unreachable",
            lock::UNIT
        ));
    }

    // GetUnit, not LoadUnit, so doctor loads nothing; it fails for a unit systemd has not
    // loaded, like one not enabled
    let path = bus.call(
        SYSTEMD,
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
        "GetUnit",
        &[Argument::from(lock::UNIT)],
    );
    if path.text().is_empty() {
        return unit_check(
            shell,
            &Unit {
                load: String::from("not loaded"),
                ..Unit::default()
            },
        );
    }

    let property = |interface, name| bus.property(SYSTEMD, path.text(), interface, name);
    let state = |name| {
        let value = property("org.freedesktop.systemd1.Unit", name);
        value.text().to_owned()
    };
    let pid = property("org.freedesktop.systemd1.Service", "MainPID").number();

    unit_check(
        shell,
        &Unit {
            load: state("LoadState"),
            active: state("ActiveState"),
            file: state("UnitFileState"),
            pid: pid as u32,
        },
    )
}

// Umbriel owns startup. Report the recovery parent of the shell we actually talked to, rather
// than recommending a systemd ownership change because an unrelated niri unit is inactive.
fn recovery(shell: Option<u32>, status: &str) -> Check {
    let Some(shell) = shell else {
        return Check::warn(String::from("recovery: no running Umbriel shell observed"));
    };
    let parent = status
        .lines()
        .find_map(|line| line.strip_prefix("recovery: Umbriel parent pid "))
        .and_then(|pid| pid.parse::<u32>().ok());
    if let Some(parent) = parent {
        let child = std::fs::read_to_string(format!("/proc/{shell}/status")).unwrap_or_default();
        let ppid = child
            .lines()
            .find_map(|line| line.strip_prefix("PPid:")?.trim().parse::<u32>().ok());
        let name = std::fs::read_to_string(format!("/proc/{parent}/comm")).unwrap_or_default();
        if ppid == Some(parent) && name.trim() == "kanade-recover" {
            return Check::ok(format!(
                "recovery: Umbriel parent pid {parent}, runs shell pid {shell}"
            ));
        }
    }
    Check::warn(String::from(
        "recovery: Umbriel shell has no verified recovery parent; restart bare kanade through Umbriel after updating; a crash while locked can leave the session blank",
    ))
}

/*
 * whether the unit runs the shell doctor talked to, `shell` its pid, and the next session starts
 * it again
 */
fn unit_check(shell: Option<u32>, state: &Unit) -> Check {
    let unit = lock::UNIT;
    let unrestarted = "a crashed shell is not restarted, which leaves a locked session on \
                       niri's red screen";
    let (load, active, file) = (&*state.load, &*state.active, &*state.file);
    let enabled = matches!(file, "enabled" | "enabled-runtime");

    match (load, active) {
        ("loaded", "active" | "activating" | "reloading")
            if let Some(pid) = shell
                && pid != state.pid =>
        {
            Check::warn(format!(
                "unit {unit}: {active}, but its pid {} is not the shell's {pid}, so the shell \
                 running is not its: {unrestarted}",
                state.pid
            ))
        }
        ("loaded", "active" | "activating" | "reloading") if !enabled => Check {
            detail: vec![format!("systemctl --user enable {unit}")],
            ..Check::warn(format!(
                "unit {unit}: {active} but {file}, so the next session starts no shell"
            ))
        },
        ("loaded", "active" | "activating" | "reloading") => match shell {
            Some(pid) => Check::ok(format!(
                "unit {unit}: {active}, {file}, runs the shell, pid {pid}"
            )),
            None => Check::ok(format!("unit {unit}: {active}, {file}")),
        },
        ("loaded", "failed") => Check {
            detail: vec![
                String::from("once its cause is fixed:"),
                format!("systemctl --user reset-failed {unit}"),
                format!("systemctl --user restart {unit}"),
            ],
            ..Check::warn(format!(
                "unit {unit}: failed, maybe its start limit: {unrestarted}"
            ))
        },
        ("loaded", _) if shell.is_some() => Check::warn(format!(
            "unit {unit}: {active}, so the shell running is not its: {unrestarted}"
        )),
        ("loaded", _) => Check::warn(format!("unit {unit}: {active}")),
        ("", _) => Check::warn(format!("unit {unit}: unknown, systemd did not answer")),
        _ => Check::warn(format!(
            "unit {unit}: {load}, see docs/wiki/Installation.md to install it: {unrestarted}"
        )),
    }
}

fn uses_blur(config: &Config) -> bool {
    let enabled =
        |a: &config::Appearance| a.finish == Finish::Blur && crate::theme::blur_enabled_for(a);
    enabled(&config.appearance)
        || config
            .outputs
            .keys()
            .any(|name| enabled(&config.on(name).appearance))
}

fn umbriel(blur: bool) -> Vec<Check> {
    let binary = match Command::new("umbriel").arg("--version").output() {
        Ok(output) if output.status.success() => {
            let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if version.is_empty() {
                Check::warn(String::from("umbriel: version command returned no output"))
            } else {
                Check::ok(version.to_string())
            }
        }
        Ok(output) => Check::warn(format!("umbriel: --version exited with {}", output.status)),
        Err(error) => Check::warn(format!("umbriel: not available ({error})")),
    };

    let socket = match umbriel_source::socket_path() {
        Some(path) => Check::ok(format!("umbriel socket: {}", path.display())),
        None => Check::warn(String::from("umbriel socket: not found")),
    };

    let config_path = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".config")
        })
        .join("umbriel/config.toml");
    let config_check = match fs::read_to_string(&config_path) {
        Ok(_text) => {
            let validation = Command::new("umbriel")
                .args(["config", "validate", "-c"])
                .arg(&config_path)
                .output();
            match validation {
                Ok(output) if output.status.success() => Check::ok(format!(
                    "umbriel config: {} validates",
                    config_path.display()
                )),
                Ok(output) => Check::warn(format!(
                    "umbriel config: validation failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )),
                Err(error) => Check::warn(format!("umbriel config: cannot validate ({error})")),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Check::warn(format!(
            "umbriel config: {} not found",
            config_path.display()
        )),
        Err(error) => Check::warn(format!("umbriel config: {error}")),
    };

    vec![binary, socket, config_check, umbriel_blur_check(blur)]
}

// the compositor Kanade is following: Umbriel when its socket answers, else niri
fn compositor(blur: bool) -> Vec<Check> {
    match compositor::active() {
        compositor::Compositor::Umbriel => umbriel(blur),
        _ => niri(),
    }
}

fn niri() -> Vec<Check> {
    match niri_version() {
        Ok(version) => {
            let mut checks = vec![niri_check(&version)];
            checks.extend(niri_windows());
            checks.extend(niri_layers());
            checks
        }
        Err(problem) => vec![Check::fail(format!("niri: {problem}"))],
    }
}

fn niri_version() -> Result<String, String> {
    let reply = niri::ask("\"Version\"").map_err(|error| error.to_string())?;

    reply
        .get("Version")
        .and_then(Json::as_str)
        .map(String::from)
        .ok_or_else(|| String::from("unexpected reply to Version"))
}

// like "26.04 (8ed0da4)", or "26.04.1 (...)" for a patch release, which leaves the minimum alone
fn niri_check(version: &str) -> Check {
    let mut parts = version
        .split(|character: char| !character.is_ascii_digit() && character != '.')
        .next()
        .unwrap_or_default()
        .split('.')
        .map(str::parse::<u32>);

    let release = match (parts.next(), parts.next()) {
        (Some(Ok(year)), Some(Ok(month))) => Some((year, month)),
        _ => None,
    };

    match release {
        Some(release) if release >= NIRI => Check::ok(format!("niri {version}")),
        Some(_) => Check::fail(format!(
            "niri {version}, Kanade needs {}.{:02} or later",
            NIRI.0, NIRI.1
        )),
        None => Check::warn(format!("niri {version}: cannot tell the release")),
    }
}

// how many windows or layers doctor lists before cutting the rest
const NIRI_LIST: usize = 64;

fn niri_windows() -> Vec<Check> {
    match niri::ask("\"Windows\"") {
        Ok(reply) => match windows_check(&reply) {
            Some(check) => vec![check],
            None => vec![Check::warn(String::from("niri windows: unexpected reply"))],
        },
        Err(problem) => vec![Check::warn(format!("niri windows: {problem}"))],
    }
}

fn niri_layers() -> Vec<Check> {
    match niri::ask("\"Layers\"") {
        Ok(reply) => match layers_check(&reply) {
            Some(check) => vec![check],
            None => vec![Check::warn(String::from("niri layers: unexpected reply"))],
        },
        Err(problem) => vec![Check::warn(format!("niri layers: {problem}"))],
    }
}

fn windows_check(reply: &Json) -> Option<Check> {
    let windows = reply.get("Windows").and_then(Json::as_array)?;
    Some(niri_list(
        "niri windows",
        windows.len(),
        windows.iter().take(NIRI_LIST).filter_map(window_line),
    ))
}

fn layers_check(reply: &Json) -> Option<Check> {
    let layers = reply.get("Layers").and_then(Json::as_array)?;
    Some(niri_list(
        "niri layers",
        layers.len(),
        layers.iter().take(NIRI_LIST).filter_map(layer_line),
    ))
}

fn niri_list(name: &str, total: usize, lines: impl IntoIterator<Item = String>) -> Check {
    let mut detail: Vec<String> = lines.into_iter().collect();
    let omitted = total.saturating_sub(NIRI_LIST);

    if omitted > 0 {
        detail.push(format!("{omitted} omitted"));
        Check {
            detail,
            ..Check::warn(format!("{name}: {total}"))
        }
    } else {
        Check {
            detail,
            ..Check::ok(format!("{name}: {total}"))
        }
    }
}

fn window_line(window: &Json) -> Option<String> {
    let id = window.get("id").and_then(Json::as_u64)?;
    let app_id = window
        .get("app_id")
        .and_then(Json::as_str)
        .filter(|app_id| !app_id.is_empty())
        .unwrap_or("?");
    let focused = window
        .get("is_focused")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    let urgent = window
        .get("is_urgent")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    let workspace = window
        .get("workspace_id")
        .and_then(Json::as_u64)
        .map(|id| id.to_string())
        .unwrap_or_else(|| String::from("?"));

    let mut line = format!("id {id} app_id {app_id}");
    if focused {
        line.push_str(" focused");
    }
    if urgent {
        line.push_str(" urgent");
    }
    line.push_str(&format!(" workspace {workspace}"));
    Some(line)
}

fn layer_line(layer: &Json) -> Option<String> {
    let namespace = layer.get("namespace").and_then(Json::as_str)?;
    let output = layer
        .get("output")
        .and_then(Json::as_str)
        .filter(|output| !output.is_empty())
        .unwrap_or("?");
    let kind = layer.get("layer").and_then(Json::as_str).unwrap_or("?");
    let keyboard = layer
        .get("keyboard_interactivity")
        .and_then(Json::as_str)
        .unwrap_or("?");

    Some(format!(
        "{namespace} on {output} {kind} keyboard {keyboard}"
    ))
}

// the buses Modules read, and the PipeWire and PulseAudio servers the audio and privacy ones do
fn sockets() -> Vec<Check> {
    let bus = |name: &str, bus: Bus| match bus::reachable(bus) {
        true => Check::ok(format!("{name} bus reachable")),
        false => Check::warn(format!(
            "{name} bus unreachable: the Modules that read it see nothing"
        )),
    };

    vec![
        bus("session", Bus::session()),
        bus("system", Bus::system()),
        pipewire(),
        pulseaudio(),
    ]
}

const NO_INDICATORS: &str =
    "microphone and camera indicators, audio devices and app streams will not show";
const NO_VOLUME: &str = "volume level and OSD will not show";

// libpipewire finds its socket from PIPEWIRE_REMOTE (a name, a path, an abstract socket or a list of
// them), its runtime dirs and the system socket, so pw-dump, the client privacy and audio run, is asked
fn pipewire() -> Check {
    match ask(pipewire::DUMP, &[]) {
        Asked::Answered(_) => Check::ok(String::from("PipeWire reachable")),
        Asked::Refused(error) => Check::warn(format!(
            "PipeWire: {}: {error}: {NO_INDICATORS}",
            pipewire::DUMP
        )),
        Asked::Absent => default_socket(
            "PipeWire",
            pipewire::DUMP,
            env::var_os("PIPEWIRE_RUNTIME_DIR")
                .or_else(|| env::var_os("XDG_RUNTIME_DIR"))
                .map(|dir| Path::new(&dir).join("pipewire-0")),
            NO_INDICATORS,
        ),
    }
}

// libpulse finds its server from PULSE_SERVER, client.conf, X11 or the default socket, so `pactl
// info`, which resolves it the same way the runtime does, is asked
fn pulseaudio() -> Check {
    match ask("pactl", &["info"]) {
        Asked::Answered(info) => {
            let server = info
                .lines()
                .find_map(|line| line.strip_prefix("Server String: "))
                .unwrap_or("its server");
            Check::ok(format!("PulseAudio at {server}"))
        }
        Asked::Refused(error) => {
            Check::warn(format!("PulseAudio: pactl info: {error}: {NO_VOLUME}"))
        }
        Asked::Absent => default_socket(
            "PulseAudio",
            "pactl",
            env::var_os("PULSE_RUNTIME_PATH")
                .map(PathBuf::from)
                .or_else(|| env::var_os("XDG_RUNTIME_DIR").map(|dir| Path::new(&dir).join("pulse")))
                .map(|dir| dir.join("native")),
            NO_VOLUME,
        ),
    }
}

enum Asked {
    Answered(String),
    // the first line of what it said went wrong
    Refused(String),
    Absent,
}

// a client that resolves its server the way the Modules' do, so doctor need not
fn ask(program: &str, arguments: &[&str]) -> Asked {
    match Command::new(program).args(arguments).output() {
        Ok(output) if output.status.success() => {
            Asked::Answered(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Ok(output) => Asked::Refused(
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .next()
                .unwrap_or("failed")
                .to_owned(),
        ),
        Err(_) => Asked::Absent,
    }
}

// without its client only the default local socket can be looked at, and its absence proves nothing
fn default_socket(name: &str, client: &str, socket: Option<PathBuf>, without: &str) -> Check {
    match socket {
        Some(path) if UnixStream::connect(&path).is_ok() => {
            Check::ok(format!("{name} at {}", path.display()))
        }
        _ => Check::warn(format!(
            "{name}: {client} is missing to ask, and the default local socket answers nothing: \
             maybe {without}"
        )),
    }
}

fn config_check(problems: Vec<String>) -> Check {
    if problems.is_empty() {
        return Check::ok(String::from("config valid"));
    }

    Check {
        detail: problems,
        ..Check::fail(String::from(
            "config invalid; each problem is skipped alone",
        ))
    }
}

fn module_need(
    module: &str,
    need: &modules::Need,
    window: compositor::WindowCapture,
) -> Option<&'static str> {
    if module == "capture" && window == compositor::WindowCapture::FixedRegion {
        match need.on {
            Provider::Program(recording::ENCODER) => return None,
            Provider::Program(recording::JOINER) => return Some("no pausing a recording"),
            Provider::Program(recording::RECORDER) => {
                return Some("no screen, area or focused window recording");
            }
            _ => {}
        }
    }
    Some(need.without)
}

// which Modules run with this config, why one is not as asked, and what each that runs needs
fn modules(config: &Config, running: bool) -> Vec<Check> {
    let resolved = modules::resolve(modules::ALL, |name| config.off(name));

    let mut checks: Vec<Check> = modules::ALL
        .iter()
        .filter_map(|module| {
            let state = resolved.state(module.name)?;

            match (state.problem(module.name), module.warns) {
                (Some(problem), _) => Some(Check::warn(problem)),
                (None, Some(warning)) if !resolved.on(module.name) => Some(Check::warn(format!(
                    "module {} is off: {warning}",
                    module.name
                ))),
                _ => None,
            }
        })
        .collect();

    let on: Vec<&Module> = modules::ALL
        .iter()
        .filter(|module| resolved.on(module.name))
        .collect();

    checks.insert(
        0,
        Check::ok(format!(
            "modules on: {}",
            on.iter()
                .map(|module| module.name)
                .collect::<Vec<_>>()
                .join(", ")
        )),
    );

    let session = bus::reachable(Bus::session());
    let system = bus::reachable(Bus::system());

    let window = compositor::active().capture().window;
    for module in on {
        for need in module.needs {
            let Some(without) = module_need(module.name, need, window) else {
                continue;
            };
            let found = match need.on {
                Provider::Program(program) => program_found(program, env::var_os("PATH")),
                Provider::SystemService(name) if system => service_found(Bus::system(), name),
                Provider::SessionService(name) if session => service_found(Bus::session(), name),
                Provider::SessionName(name) if session => holder(
                    name,
                    bus::owner(Bus::session(), name).map(bus::process),
                    running,
                ),
                Provider::Pam => {
                    let service = lock::service_of(config);
                    pam_found(service, lock::pam_file(service))
                }
                Provider::Compositor => compositor_found(),
                Provider::Keyboards => match keys::found() {
                    Ok(found) => Found::Present(found),
                    Err(why) => Found::Missing(why),
                },
                Provider::Rfkill => match radios::found() {
                    Ok(found) => Found::Present(found),
                    Err(why) => Found::Missing(why),
                },
                Provider::SystemService(name)
                | Provider::SessionName(name)
                | Provider::SessionService(name) => {
                    Found::Missing(format!("{name} unknown, its bus is unreachable"))
                }
            };

            checks.push(found.check(module.name, without));
        }
        if module.name == "capture" {
            checks.extend(capture_limits());
        }
    }

    // two idle daemons would each lock, dim and suspend on their own timers
    if resolved.on("idle") {
        for daemon in IDLE_DAEMONS.iter().filter(|daemon| process_running(daemon)) {
            checks.push(Check::warn(format!(
                "{daemon} runs while module idle is on, so both act on idle; stop {daemon} or set `[modules] idle = false`"
            )));
        }
    }

    // a grace is a window with no password, so it is said where the lock is checked
    if resolved.on("lock")
        && let Some(grace) = lock::grace_of(config)
    {
        checks.push(Check::warn(format!(
            "lock.grace is {} s: any input unlocks without a password for that long after a lock the idle Module asked for{}",
            grace.as_secs(),
            if resolved.on("idle") {
                ""
            } else {
                " (module idle is off, so it never applies)"
            }
        )));
    }

    checks
}

// idle daemons that would act beside the idle Module
const IDLE_DAEMONS: &[&str] = &["hypridle", "swayidle"];

// notification sounds play through a helper, so say whether one is found; Kanade works without. A
// chosen sound file that is missing, or name no player can find, is named too: it is skipped for the next sound
fn sounds(config: &Config) -> Vec<Check> {
    if !modules::resolve(modules::ALL, |name| config.off(name)).on("notifications") {
        return Vec::new();
    }

    let mut checks = vec![match (sound::player(), config.notification_sound) {
        (Some(player), true) => Check::ok(format!("notifications.sound: {player} plays them")),
        (Some(player), false) => Check::ok(format!(
            "notifications.sound is off; {player} would play them"
        )),
        (None, true) => Check::warn(format!(
            "notifications.sound is on, but none of {} is on PATH: no sound plays",
            sound::PLAYERS.join(", ")
        )),
        (None, false) => Check::ok(format!(
            "notifications.sound is off; none of {} is on PATH",
            sound::PLAYERS.join(", ")
        )),
    }];

    if config.notification_sound {
        checks.extend(
            sound::unusable(&config.notification_sounds)
                .into_iter()
                .map(Check::warn),
        );
    }

    checks
}

// the login screen: Kanade writes an overlay SDDM reads, so say whether it is made, read and
// readable by the sddm user, and whether a Qt greeter exists to draw it. Silent when the Module is
// off; one line when the overlay is not made, which is how it starts
fn login_screen(config: &Config) -> Vec<Check> {
    if !modules::resolve(modules::ALL, |name| config.off(name)).on("sddm") {
        return Vec::new();
    }

    let mut checks: Vec<Check> = sddm::findings(config)
        .into_iter()
        .map(|finding| {
            let mut check = if finding.ok {
                Check::ok(finding.text)
            } else {
                Check::warn(finding.text)
            };
            check.detail = finding.detail;
            check
        })
        .collect();

    let path = env::var_os("PATH");
    let qt6_found = greeter_found("sddm-greeter-qt6", path.as_ref());
    let qt5_found = greeter_found("sddm-greeter", path.as_ref());
    let theme_qt = sddm::configured_qt_version(config);
    // A blocked or unsafe installation can produce a single warning. Only a lone
    // successful finding means SDDM is still using its own theme.
    let needed = !matches!(
        checks.as_slice(),
        [Check {
            verdict: Verdict::Ok,
            ..
        }]
    );
    checks.push(greeter_check(qt6_found, qt5_found, theme_qt, needed));
    checks
}

fn greeter_check(
    qt6_found: Option<String>,
    qt5_found: Option<String>,
    theme_qt: u8,
    needed: bool,
) -> Check {
    match (qt6_found, qt5_found) {
        (Some(qt6), _) if theme_qt == 6 => Check::ok(format!("sddm: greeter {qt6}")),
        (_, Some(qt5)) if theme_qt == 5 => Check::ok(format!("sddm: greeter {qt5}")),
        (None, Some(qt5)) if needed && theme_qt == 6 => Check::warn(format!(
            "sddm: theme requests QtVersion=6, but only {qt5} (Qt5) was found (install sddm-greeter-qt6)"
        )),
        (Some(qt6), None) if needed && theme_qt == 5 => Check::warn(format!(
            "sddm: theme requests QtVersion=5, but only {qt6} (Qt6) was found (install sddm-greeter)"
        )),
        (Some(qt6), _) => Check::ok(format!("sddm: greeter {qt6}")),
        (_, Some(qt5)) => Check::ok(format!("sddm: greeter {qt5}")),
        (None, None) if needed => Check::warn(format!(
            "sddm: none of {} was found, so there is no Qt greeter to draw the theme",
            SDDM_GREETERS.join(", ")
        )),
        (None, None) => Check::info(format!(
            "sddm: no Kanade overlay configured and no greeter found ({})",
            SDDM_GREETERS.join(", ")
        )),
    }
}

const SDDM_GREETERS: &[&str] = &["sddm-greeter-qt6", "sddm-greeter"];
const SDDM_GREETER_DIRS: &[&str] = &["/usr/libexec", "/usr/lib/sddm", "/usr/lib64/sddm"];

fn greeter_found(program: &str, path: Option<impl AsRef<OsStr>>) -> Option<String> {
    greeter_found_in(program, path, SDDM_GREETER_DIRS)
}

fn greeter_found_in(
    program: &str,
    path: Option<impl AsRef<OsStr>>,
    system_dirs: &[impl AsRef<Path>],
) -> Option<String> {
    if let Found::Present(found) = program_found(program, path) {
        return Some(found);
    }
    for dir in system_dirs {
        let candidate = dir.as_ref().join(program);
        if executable(&candidate) {
            return Some(format!("{program} at {}", candidate.display()));
        }
    }
    None
}

// whether a process of this name runs, as `/proc/<pid>/comm` names it
fn process_running(name: &str) -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };

    entries.flatten().any(|entry| {
        fs::read_to_string(entry.path().join("comm")).is_ok_and(|comm| comm.trim_end() == name)
    })
}

// what doctor found of a Need
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Present(String),

    // the Module runs without what it gives
    Missing(String),

    // another program has it, so the Module gets nothing until it is stopped
    Taken(String),

    // the Module cannot work without it
    Absent(String),
}

impl Found {
    fn check(self, module: &str, without: &str) -> Check {
        match self {
            Found::Present(found) => Check::ok(format!("module {module}: {found}")),
            Found::Missing(missing) => {
                Check::warn(format!("module {module}: {missing}: {without}"))
            }
            Found::Taken(taken) => Check::fail(format!(
                "module {module}: {taken}: {without}; stop it and restart Kanade"
            )),
            Found::Absent(absent) => Check::fail(format!("module {module}: {absent}: {without}")),
        }
    }
}

fn program_found(program: &str, path: Option<impl AsRef<OsStr>>) -> Found {
    match path.and_then(|path| find(program, path.as_ref())) {
        Some(found) => Found::Present(format!("{program} at {}", found.display())),
        None => Found::Missing(format!("{program} missing from PATH")),
    }
}

// without the service's file PAM falls back to `other`, which usually refuses every password
fn pam_found(service: &str, file: Option<PathBuf>) -> Found {
    match file {
        Some(file) => Found::Present(format!("PAM service {service} at {}", file.display())),
        None if !lock::valid(service) => Found::Absent(format!(
            "lock.pam_service {service:?} is no PAM service file name (letters, digits, dots, dashes and underscores)"
        )),
        None => Found::Absent(format!("no PAM service {service}")),
    }
}

/*
 * whether niri's overview shows the wallpaper: it draws a Background layer in the overview only
 * under a layer rule with `place-within-backdrop`, in niri's config (edited by Kanade only on request). Asked only
 * while the `wallpaper` Module runs awww, whose layers are named `awww-daemon`. Kanade's own
 * layers are Top, Bottom or Overlay, which the rule does not apply to
 */
fn backdrop(config: &Config) -> Option<Check> {
    if compositor::active() == compositor::Compositor::Umbriel {
        return None;
    }
    if modules::resolve(modules::ALL, |name| config.off(name)).on("wallpaper") {
        let path = binds::config()?;
        let found = binds::places_within_backdrop(&path, wallpaper::DAEMON, &mut |file| {
            fs::read_to_string(file)
        });

        Some(backdrop_check(found))
    } else {
        None
    }
}

fn backdrop_check(found: Result<bool, binds::Unread>) -> Check {
    match found {
        Ok(true) => Check::ok(String::from(
            "niri: a layer rule places the wallpaper in the overview backdrop",
        )),
        Ok(false) => Check {
            detail: vec![
                String::from(
                    "apply with `kanade niri-config rules apply overview-backdrop`, or add to niri's config.kdl:",
                ),
                format!(
                    "layer-rule {{ match namespace=\"^{}\"; place-within-backdrop true; }}",
                    wallpaper::DAEMON
                ),
            ],
            ..Check::warn(String::from(
                "niri: no layer rule places the wallpaper in the overview backdrop, so the \
                 overview shows niri's background color behind the windows",
            ))
        },
        Err(unread) => Check::warn(format!(
            "niri: cannot tell whether the wallpaper is in the overview backdrop: {}: {}",
            unread.file.display(),
            unread.why
        )),
    }
}

// the layers whose panes show a Blur finish: the Island, Dock and its menus, Banners and Launcher
const BLURRED: [&str; 5] = binds::PANE_NAMESPACES;

/*
 * whether the compositor blurs the windows behind Kanade's panes, not only the wallpaper: under
 * niri it blurs what a layer asks for xray, the wallpaper alone, unless a layer rule in niri's
 * config (edited by Kanade only on request) sets `background-effect { xray false }`.
 * Umbriel's compositor check already reports layer rules for every finish.
 */
fn blur_check() -> Option<Check> {
    let path = binds::config()?;
    let found = binds::xrayed(&path, &BLURRED, &mut |file| fs::read_to_string(file));

    Some(match found {
        Ok(xrayed) if xrayed.is_empty() => Check::ok(String::from(
            "niri: a layer rule blurs the windows behind the panes, not only the wallpaper",
        )),
        Ok(xrayed) => Check {
            detail: vec![
                String::from(
                    "apply with `kanade niri-config rules apply blur-xray`, or add to niri's config.kdl:",
                ),
                format!(
                    "layer-rule {{ match namespace=\"{}\"; background-effect {{ xray false; }}; }}",
                    binds::PANE_PATTERN
                ),
            ],
            ..Check::warn(format!(
                "niri: no layer rule sets xray false on {}, so the finish blur blurs only the \
                 wallpaper behind those panes, and windows show through them sharp",
                xrayed.join(", ")
            ))
        },
        Err(unread) => Check::warn(format!(
            "niri: cannot tell whether the finish blur blurs the windows behind the panes: {}: {}",
            unread.file.display(),
            unread.why
        )),
    })
}

fn umbriel_blur_status(text: &str, active: bool) -> Check {
    use crate::umbriel_config::rules::{Coverage, blur_rules};
    let blur = blur_rules(text);
    let message = format!("umbriel layer rule: blur-kanade {}", blur.summary());
    let mut check = if !active {
        Check::info(format!("{message} (Blur is off)"))
    } else if blur.surfaces.into_iter().all(Coverage::enabled) {
        Check::ok(message)
    } else {
        Check::warn(message)
    };
    check.detail.extend(
        blur.surface_statuses()
            .map(|(id, status)| format!("{id}: {status}")),
    );
    if !active {
        return check;
    }
    if blur.surfaces.contains(&Coverage::Missing) {
        check.detail.push(
            "apply missing rules with `kanade umbriel-config rules apply blur-kanade`".into(),
        );
    }
    if blur.surfaces.contains(&Coverage::Custom(false)) {
        check
            .detail
            .push("edit disabled custom rules in Umbriel's config.toml".into());
    }
    check
}

/*
 * whether Umbriel's own layer rule blurs behind Kanade's panes: with `blur-kanade` the pane's
 * translucent fill shows Umbriel's blur, without it the pane draws an opaque wallpaper tint.
 * Umbriel blurs the layer surface where its alpha passes `blur_ignore_alpha`, not a region Kanade
 * sends
 */
fn umbriel_blur_check(active: bool) -> Check {
    let unknown = |reason: String| {
        if active {
            Check::warn(format!(
                "umbriel: {reason}, so panes draw an opaque wallpaper tint"
            ))
        } else {
            Check::info(format!("umbriel: {reason} (Blur is off)"))
        }
    };
    let path = match crate::umbriel_config::target(None) {
        Ok(path) => path,
        Err(problem) => return unknown(format!("cannot find its config ({problem})")),
    };

    match fs::read_to_string(&path) {
        Ok(text) => umbriel_blur_status(&text, active),
        Err(error) => unknown(format!("cannot read {} ({error})", path.display())),
    }
}

/*
 * whether Banners, which show a notification's text, are hidden from screencasts: only by an
 * opt-in layer rule in niri's config (edited by Kanade only on request), never a warning. Asked only
 * while the `banners` Module runs
 */
fn screencast_check(config: &Config) -> Option<Check> {
    if compositor::active() == compositor::Compositor::Umbriel {
        return None;
    }
    if !modules::resolve(modules::ALL, |name| config.off(name)).on("banners") {
        return None;
    }

    let path = binds::config()?;
    let found = binds::blocked_from_screencasts(&path, "kanade-banners", &mut |file| {
        fs::read_to_string(file)
    });

    Some(match found {
        Ok(true) => Check::ok(String::from(
            "niri: a layer rule blocks Banners out of screencasts",
        )),
        Ok(false) => Check {
            detail: vec![
                String::from(
                    "opt in with `kanade niri-config rules apply screencast-banners`, or add to niri's config.kdl:",
                ),
                String::from(
                    "layer-rule { match namespace=\"^kanade-banners$\"; block-out-from \"screencast\"; }",
                ),
            ],
            ..Check::ok(String::from(
                "niri: Banners show on screencasts (opt-in layer rule not set)",
            ))
        },
        Err(unread) => Check::warn(format!(
            "niri: cannot tell whether Banners are blocked out of screencasts: {}: {}",
            unread.file.display(),
            unread.why
        )),
    })
}

/*
 * the encoder a recording would use, which encodes a frame to find out: ok on a
 * GPU's, a warning on the CPU's, which costs processor time, unless `encoder = software` asked
 * for it, and a failure with none. Always tried afresh, not as a recording remembers. Why, and
 * what to install for a GPU that is not used. Asked only while the `capture` Module runs and
 * `wf-recorder` is there
 */
fn recording_check(config: &Config) -> Option<Check> {
    if !modules::resolve(modules::ALL, |name| config.off(name)).on("capture")
        || !wake::found(recording::RECORDER)
    {
        return None;
    }

    Some(recording_result(
        config,
        recording::report(&config.recording),
        compositor::active().capture().window,
    ))
}

fn recording_result(
    config: &Config,
    report: recording::Report,
    window: compositor::WindowCapture,
) -> Check {
    let mut detail = report.notes;
    let window_failed = match &report.window {
        _ if window != compositor::WindowCapture::Tracked => false,
        Some(Ok(line)) => {
            detail.push(line.clone());
            false
        }
        Some(Err(line)) => {
            detail.push(line.clone());
            true
        }
        None => false,
    };

    detail.extend(
        report
            .hints
            .iter()
            .map(|hint| format!("install {hint} to record on the GPU")),
    );

    let quality = config.recording.quality.name();

    let check = match (report.encoder, report.gpu) {
        (Some(encoder), true) => Check {
            detail,
            ..Check::ok(format!(
                "recording: {encoder}, quality {quality} (quantizer {})",
                report.quantizer.unwrap_or_default()
            ))
        },
        (Some(encoder), false) if config.recording.encoder == Preference::Software => Check {
            detail,
            ..Check::ok(format!(
                "recording: {encoder}, as set, quality {quality} (crf {})",
                report.quantizer.unwrap_or_default()
            ))
        },
        (Some(encoder), false) => Check {
            detail,
            ..Check::warn(format!(
                "recording: {encoder} on the CPU, quality {quality} (crf {})",
                report.quantizer.unwrap_or_default()
            ))
        },
        (None, _) => Check {
            detail,
            ..Check::fail(String::from(
                "recording: no encoder works; install ffmpeg with libx264, or a GPU driver",
            ))
        },
    };

    // recording a screen or an area does not need GStreamer: only a window's chain is in doubt
    match check.verdict {
        Verdict::Ok if window_failed => Check {
            verdict: Verdict::Warn,
            ..check
        },
        _ => check,
    }
}

fn compositor_found() -> Found {
    match compositor::active() {
        compositor::Compositor::Umbriel => match umbriel_source::socket_path() {
            Some(path) => Found::Present(format!("umbriel socket: {}", path.display())),
            None => Found::Absent(String::from("umbriel: socket not found")),
        },
        compositor::Compositor::Niri => niri_found(niri_version()),
        compositor::Compositor::None => match compositor::workspace_backend() {
            Some(name) => Found::Present(format!("{name}: workspace IPC only")),
            None => Found::Absent(String::from(
                "No reachable Umbriel, niri (NIRI_SOCKET), Sway or Hyprland socket",
            )),
        },
    }
}

fn capture_limits() -> Vec<Check> {
    if compositor::active().capture().window != compositor::WindowCapture::FixedRegion {
        return Vec::new();
    }

    let mut checks = Vec::new();
    for program in ["grim", "slurp", "umbriel"] {
        let found = program_found(program, env::var_os("PATH"));
        let without = match program {
            "grim" => {
                "no output or focused window screenshots, color picking or fallback area shots"
            }
            "slurp" => "no color picking or fallback area shots",
            _ => "no focused window screenshots or window recordings",
        };
        checks.push(found.check("capture", without));
    }
    checks.push(Check::info(String::from(
        "module capture: recording the focused window captures a fixed region, including anything covering it. Window IDs, dynamic cast targets and Stop sharing need niri.",
    )));
    checks
}

// niri as a Module needs it: reachable, and new enough for what Kanade asks of it
fn niri_found(version: Result<String, String>) -> Found {
    match version {
        Ok(version) if niri_check(&version).verdict != Verdict::Fail => {
            Found::Present(format!("niri {version}"))
        }
        Ok(version) => Found::Absent(format!("niri {version} is too old")),
        Err(problem) => Found::Absent(format!("niri: {problem}")),
    }
}

// the first executable `program` on `path`, as a shell finds it
fn find(program: &str, path: &OsStr) -> Option<PathBuf> {
    env::split_paths(path)
        .map(|dir| dir.join(program))
        .find(|candidate| executable(candidate))
}

fn executable(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

fn service_found(bus: Bus, name: &str) -> Found {
    if bus::owner(bus, name).is_some() {
        Found::Present(format!("{name} running"))
    } else if bus::activatable(bus, name) {
        Found::Present(format!("{name} starts on demand"))
    } else {
        Found::Missing(format!("{name} not running"))
    }
}

/*
 * who holds a session name Kanade takes: no one is fine before the shell takes it, Kanade is fine,
 * anyone else keeps it from Kanade for as long as it runs
 */
fn holder(name: &str, holder: Option<String>, running: bool) -> Found {
    match holder.as_deref() {
        Some("kanade") => Found::Present(format!("{name} held by Kanade")),
        Some(other) => Found::Taken(format!("{other} holds {name}")),
        None if running => Found::Missing(format!("{name} held by no one")),
        None => Found::Present(format!("{name} free, Kanade takes it at start")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_checks_distinguish_a_stop_from_panic_history_and_notes() {
        let stopped = "source bluetooth scan stopped: exhausted 3 restarts after repeated panics";
        assert_eq!(source_check(stopped), Some(Check::warn(stopped.to_owned())));
        for line in [
            "source media panicked once: stopped: bad sample",
            "source media panicked 2 times, last: bad sample",
        ] {
            assert_eq!(source_check(line), Some(Check::info(line.to_owned())));
        }
        assert_eq!(source_check("source battery: no hardware"), None);
        assert_eq!(source_check("module media stopped: disabled"), None);
    }

    #[test]
    fn umbriel_blur_warns_on_partial_coverage() {
        let full = crate::umbriel_config::rules::preset("blur-kanade")
            .unwrap()
            .toml_body;
        assert_eq!(umbriel_blur_status(full, true).verdict, Verdict::Ok);
        let text =
            format!("{full}\n[[layer_rule]]\nmatch.namespace = '^kanade-dock$'\nblur = false\n");
        let inactive = umbriel_blur_status(&text, false);
        assert_eq!(inactive.verdict, Verdict::Info);
        assert!(inactive.render().starts_with("info "));
        let partial = umbriel_blur_status(&text, true);
        assert_eq!(partial.verdict, Verdict::Warn);
        assert!(partial.text.ends_with("partial 4/5"));
        assert!(
            partial
                .detail
                .iter()
                .any(|s| s == "blur-dock: custom (off)")
        );
        assert!(partial.detail.iter().any(|s| s == "blur-island: managed"));
    }

    #[test]
    fn capture_diagnostics_only_require_gstreamer_for_tracked_windows() {
        use compositor::WindowCapture::{FixedRegion, Tracked};
        let capture = modules::ALL
            .iter()
            .find(|module| module.name == "capture")
            .unwrap();
        let missing = |program: &'static str, window| {
            let need = capture
                .needs
                .iter()
                .find(|need| matches!(need.on, Provider::Program(name) if name == program))
                .unwrap();
            module_need(capture.name, need, window).map(|without| {
                program_found(program, None::<&str>)
                    .check(capture.name, without)
                    .text
            })
        };
        assert!(missing(recording::ENCODER, FixedRegion).is_none());
        assert!(
            missing(recording::ENCODER, Tracked)
                .unwrap()
                .contains("window")
        );
        assert!(
            !missing(recording::JOINER, FixedRegion)
                .unwrap()
                .contains("window")
        );
        assert!(
            missing(recording::JOINER, Tracked)
                .unwrap()
                .contains("window")
        );
        assert!(
            missing(recording::RECORDER, FixedRegion)
                .unwrap()
                .contains("window")
        );

        let check = |window| {
            recording_result(
                &Config::default(),
                recording::Report {
                    encoder: Some(String::from("gpu")),
                    gpu: true,
                    quantizer: Some(20),
                    notes: vec![],
                    hints: vec![],
                    window: Some(Err(String::from("GStreamer failed"))),
                },
                window,
            )
        };
        let fixed = check(FixedRegion);
        assert_eq!(fixed.verdict, Verdict::Ok);
        assert!(fixed.detail.is_empty());
        let tracked = check(Tracked);
        assert_eq!(tracked.verdict, Verdict::Warn);
        assert_eq!(tracked.detail, ["GStreamer failed"]);
    }

    #[test]
    fn doctor_follows_the_selected_compositor_for_windows_dock_and_capture() {
        use std::os::unix::net::UnixListener;
        use std::process::Command;

        let dir = std::env::temp_dir().join(format!("kanade-doctor-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let niri = dir.join("niri.sock");
        let umbriel = dir.join("umbriel.sock");
        let check = |expected: &str| {
            assert!(
                Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "doctor::tests::doctor_selection_child",])
                    .env("NIRI_SOCKET", &niri)
                    .env("UMBRIEL_SOCKET", &umbriel)
                    .env("XDG_RUNTIME_DIR", &dir)
                    .env("SWAYSOCK", dir.join("sway.sock"))
                    .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
                    .env("KANADE_TEST_DOCTOR", expected)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        check("none");
        let _sway = UnixListener::bind(dir.join("sway.sock")).unwrap();
        check("sway");
        let umbriel_listener = UnixListener::bind(&umbriel).unwrap();
        let niri_listener = UnixListener::bind(&niri).unwrap();
        // both sockets answer; Umbriel is preferred over niri
        check("umbriel");
        drop(umbriel_listener);
        check("niri");
        drop(niri_listener);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn doctor_selection_child() {
        let Ok(expected) = std::env::var("KANADE_TEST_DOCTOR") else {
            return;
        };
        let selected = match expected.as_str() {
            "niri" => compositor::Compositor::Niri,
            "umbriel" => compositor::Compositor::Umbriel,
            _ => compositor::Compositor::None,
        };
        assert_eq!(compositor::active(), selected);

        let found = compositor_found();
        match selected {
            compositor::Compositor::Umbriel => {
                assert!(matches!(found, Found::Present(ref text) if text.starts_with("umbriel")));
            }
            compositor::Compositor::Niri => {
                assert!(matches!(found, Found::Absent(ref text) if text.starts_with("niri:")));
            }
            compositor::Compositor::None if expected == "sway" => {
                assert!(matches!(found, Found::Present(ref text) if text.starts_with("sway:")));
            }
            compositor::Compositor::None => {
                assert!(matches!(found, Found::Absent(ref text) if text.contains("NIRI_SOCKET")));
            }
        }

        let limits = capture_limits();
        let layer = backdrop(&Config::default()).is_some()
            || screencast_check(&Config::default()).is_some();
        if selected == compositor::Compositor::Umbriel {
            assert!(limits.iter().any(|check| check.text.contains("grim")));
            assert!(limits.iter().any(|check| check.text.contains("slurp")));
            assert!(limits.iter().any(|check| {
                check.verdict == Verdict::Info && check.text.contains("fixed region")
            }));
            assert!(!limits.iter().any(|check| check.verdict == Verdict::Fail));
            assert!(!layer);
        } else {
            assert!(limits.is_empty());
        }
    }

    #[test]
    fn doctor_formats_niri_windows_and_layers() {
        let windows = serde_json::json!({
            "Windows": [
                {
                    "id": 5,
                    "title": "secret\ntitle",
                    "app_id": "kitty",
                    "is_focused": true,
                    "is_urgent": false,
                    "workspace_id": 3
                },
                {
                    "id": 9,
                    "app_id": null,
                    "is_focused": false,
                    "is_urgent": true,
                    "workspace_id": null
                }
            ]
        });
        let layers = serde_json::json!({
            "Layers": [
                {
                    "namespace": "kanade",
                    "output": "eDP-1",
                    "layer": "Top",
                    "keyboard_interactivity": "None"
                }
            ]
        });

        let windows = windows_check(&windows).unwrap();
        assert_eq!(windows.verdict, Verdict::Ok);
        assert_eq!(windows.text, "niri windows: 2");
        assert_eq!(
            windows.detail,
            [
                "id 5 app_id kitty focused workspace 3",
                "id 9 app_id ? urgent workspace ?",
            ]
        );
        assert!(!windows.detail.iter().any(|line| line.contains("secret")));

        let layers = layers_check(&layers).unwrap();
        assert_eq!(layers.verdict, Verdict::Ok);
        assert_eq!(layers.text, "niri layers: 1");
        assert_eq!(layers.detail, ["kanade on eDP-1 Top keyboard None"]);
    }

    #[test]
    fn blur_follows_profiles_display_overrides_and_accessibility() {
        let mut config = Config::default();
        let apply = |config: &mut Config, text: &str| {
            let table = text.parse().unwrap();
            assert_eq!(config::apply_table(config, &table), Vec::<String>::new());
            config.refresh_tone(0);
        };
        apply(
            &mut config,
            "appearance.profile='studio'\nappearance.finish='blur'",
        );
        assert!(!uses_blur(&config));
        apply(&mut config, "output.external.appearance.finish='blur'");
        assert!(uses_blur(&config));
        config.appearance.blur_enabled = false;
        assert!(!uses_blur(&config));
        config.appearance.blur_enabled = true;
        config.appearance.high_contrast = true;
        assert!(!uses_blur(&config));
        let mut glass = Config::default();
        apply(
            &mut glass,
            "appearance.profile='glass'\nappearance.finish='paper'",
        );
        assert!(uses_blur(&glass));
    }

    #[test]
    fn greeter_version_mismatch_only_warns_when_needed() {
        for (needed, expected) in [(false, Verdict::Ok), (true, Verdict::Warn)] {
            let qt5 = greeter_check(None, Some("sddm-greeter".into()), 6, needed);
            let qt6 = greeter_check(Some("sddm-greeter-qt6".into()), None, 5, needed);
            assert_eq!(qt5.verdict, expected);
            assert_eq!(qt6.verdict, expected);
        }
    }

    #[test]
    fn missing_greeter_only_warns_when_needed() {
        assert_eq!(greeter_check(None, None, 6, false).verdict, Verdict::Info);
        assert_eq!(greeter_check(None, None, 6, true).verdict, Verdict::Warn);
    }

    #[test]
    fn doctor_checks_sddm_greeter_qt_version_compatibility() {
        let temp = std::env::temp_dir().join(format!("kanade-doctor-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).unwrap();

        // Create only sddm-greeter (Qt5)
        let qt5 = temp.join("sddm-greeter");
        fs::write(&qt5, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&qt5, fs::Permissions::from_mode(0o755)).unwrap();

        let new_path = std::env::join_paths(std::iter::once(temp.clone())).unwrap();

        let _config = Config {
            off: vec![],
            ..Config::default()
        };

        // Kanade default theme requires QtVersion 6
        let qt6_found = match program_found("sddm-greeter-qt6", Some(&new_path)) {
            Found::Present(found) => Some(found),
            _ => None,
        };
        let qt5_found = match program_found("sddm-greeter", Some(&new_path)) {
            Found::Present(found) => Some(found),
            _ => None,
        };
        assert!(qt6_found.is_none());
        assert!(qt5_found.is_some());

        let theme_qt = 6;
        let mismatch = matches!(
            (qt6_found.as_ref(), qt5_found.as_ref()),
            (None, Some(_)) if theme_qt == 6
        );
        assert!(
            mismatch,
            "mismatch detected when only Qt5 greeter is present for Qt6 theme"
        );

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn doctor_finds_greeter_in_candidate_system_dirs() {
        let temp =
            std::env::temp_dir().join(format!("kanade-doctor-sysdir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let lib_dir = temp.join("usr/lib/sddm");
        fs::create_dir_all(&lib_dir).unwrap();

        let greeter = lib_dir.join("sddm-greeter-qt6");
        fs::write(&greeter, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&greeter, fs::Permissions::from_mode(0o755)).unwrap();

        let empty_path: Option<&std::ffi::OsStr> = None;
        let found = greeter_found_in("sddm-greeter-qt6", empty_path, &[&lib_dir]);
        assert!(found.is_some());
        assert!(found.unwrap().contains(&greeter.display().to_string()));

        let _ = fs::remove_dir_all(&temp);
    }
}
