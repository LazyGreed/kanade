//! Optional llama.cpp classification for one otherwise unknown `ask:` request.
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::service::{self, Service};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

use super::super::{IslandService, Search, choose, commands, config, local::Scope, local_changed};

static MODEL: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    std::env::var_os("KANADE_LAUNCHER_MODEL")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
});

#[derive(Default)]
struct Preview {
    request: Option<(u64, String)>,
    running: bool,
    label: Option<&'static str>,
}

impl Service for Preview {
    fn new() -> Self {
        Self::default()
    }
}

pub(in super::super) fn start() {
    if MODEL.is_some() {
        service::watch::<Search>(follow);
        service::watch::<IslandService>(follow);
        service::watch::<config::Reloads>(follow);
        service::watch::<Preview>(local_changed);
    }
}

fn request() -> Option<(u64, String)> {
    let visit = {
        let island = IslandService::read();
        island.open_launcher_on()?;
        island.visit()
    };
    if !config::get().launcher_commands || choose::of(visit).is_some() {
        return None;
    }
    let search = Search::read();
    if search.visit != visit {
        return None;
    }
    let Scope::Assistant(term) = Scope::parse(&search.query)? else {
        return None;
    };
    commands::model_candidate(term).then(|| (visit, term.to_owned()))
}

fn follow() {
    let next = request();
    let mut preview = Preview::write();
    if preview.request == next {
        preview.quiet();
        return;
    }
    preview.request = next;
    preview.label = None;
    if !preview.running && preview.request.is_some() {
        preview.running = thread::Builder::new()
            .name("launcher-model".into())
            .spawn(work)
            .is_ok();
    }
}

// One worker, one replaceable request. Drop stale results even if the child
// finished between the last cancellation check and publication.
fn work() {
    loop {
        let request = {
            let mut preview = Preview::write();
            let Some(request) = preview.request.clone() else {
                preview.running = false;
                return;
            };
            preview.quiet();
            request
        };
        thread::sleep(Duration::from_millis(400));
        let current = || Preview::read().request.as_ref() == Some(&request);
        if !current() {
            continue;
        }
        let label = MODEL
            .as_ref()
            .and_then(|path| infer(path, &request.1, current));
        let mut preview = Preview::write();
        if preview.request.as_ref() == Some(&request) {
            preview.label = label;
            preview.running = false;
            return;
        }
        preview.quiet();
    }
}

impl Preview {
    fn matches(&self, term: &str) -> bool {
        self.request
            .as_ref()
            .is_some_and(|(_, query)| query == term)
    }
}

pub(in super::super) fn pending(term: &str) -> bool {
    let preview = Preview::read();
    preview.running && preview.matches(term)
}

pub(in super::super) fn label(term: &str) -> Option<&'static str> {
    let preview = Preview::read();
    preview.label.filter(|_| preview.matches(term))
}

const LABELS: [&str; 7] = [
    "dnd",
    "caffeine",
    "night light",
    "dimmer",
    "brighter",
    "quieter",
    "louder",
];

pub(in super::super) fn parse(output: &[u8]) -> Option<&'static str> {
    if output.len() > 128 {
        return None;
    }
    let reply = std::str::from_utf8(output).ok()?.trim();
    LABELS.into_iter().find(|label| *label == reply)
}

fn infer(path: &Path, term: &str, current: impl Fn() -> bool) -> Option<&'static str> {
    if !path.is_absolute() || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let prompt = format!(
        "Classify a single desktop request. Reply with exactly one label. \
        dnd silences alerts, caffeine prevents sleep, night light warms the screen, \
        dimmer or brighter changes screen brightness, quieter or louder changes audio volume. \
        For unclear, multiple, or unsupported requests reply none.\nRequest: {term}\nLabel:"
    );
    let grammar = format!("root ::= \"none\" | \"{}\"", LABELS.join("\" | \""));
    let spawn = |program: &str| {
        let mut command = Command::new(program);
        if program == "llama-cli" {
            command.arg("--no-conversation");
        }
        command.env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        command
            .arg("--offline")
            .arg("-m")
            .arg(path)
            .args([
                "--no-display-prompt",
                "--grammar",
                &grammar,
                "--temp",
                "0",
                "-c",
                "512",
                "-n",
                "8",
                "-p",
                &prompt,
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
    };
    let child = match spawn("llama-completion") {
        Err(error) if error.kind() == ErrorKind::NotFound => spawn("llama-cli"),
        result => result,
    }
    .ok()?;
    collect(child, Instant::now() + Duration::from_secs(15), current)
}

fn collect(
    mut child: Child,
    deadline: Instant,
    current: impl Fn() -> bool,
) -> Option<&'static str> {
    while current() && Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                // A valid label fits in a pipe. Never wait for inherited writers or
                // allocate for arbitrary diagnostics from an incompatible CLI.
                let stdout = child.stdout.take()?;
                fcntl_setfl(&stdout, fcntl_getfl(&stdout).ok()? | OFlags::NONBLOCK).ok()?;
                let mut output = Vec::new();
                stdout.take(129).read_to_end(&mut output).ok()?;
                return parse(&output);
            }
            Ok(Some(_)) => return None,
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_exact_label_is_accepted() {
        assert_eq!(parse(b" night light\n"), Some("night light"));
        for invalid in [
            b"".as_slice(),
            b"none",
            b"restart",
            b"dnd\nlouder",
            b"dnd;id",
            b"dnd\xff",
        ] {
            assert_eq!(parse(invalid), None);
        }
        assert_eq!(parse(format!("{:>129}", "dnd").as_bytes()), None);
    }

    #[test]
    fn only_successful_current_completions_can_return_a_label() {
        let run = |program: &str, args: &[&str], deadline, current| {
            let child = Command::new(program)
                .args(args)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            collect(child, deadline, || current)
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        assert_eq!(run("printf", &["quieter"], deadline, true), Some("quieter"));
        assert_eq!(run("false", &[], deadline, true), None);
        assert_eq!(run("printf", &["dnd"], deadline, false), None);
        assert_eq!(run("printf", &["dnd"], Instant::now(), true), None);
    }

    #[test]
    fn preview_is_specific_to_the_request() {
        let preview = Preview {
            request: Some((1, "soften audio".into())),
            running: false,
            label: Some("quieter"),
        };
        assert!(preview.matches("soften audio"));
        assert!(!preview.matches("soften audio then restart"));
    }

    #[test]
    fn rejects_remote_paths_and_directories_before_spawning() {
        for invalid in ["https://example.invalid/model.gguf", "relative.gguf", "/"] {
            assert_eq!(infer(Path::new(invalid), "soften audio", || true), None);
        }
    }
}
