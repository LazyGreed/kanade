//! Local window placements and reusable app templates. Never persist titles or launch commands.
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::atomic::{self, Mode};
use crate::sources::{
    compositor::{self, Compositor},
    niri, umbriel,
};

mod templates;
#[cfg(test)]
mod tests;

const LIMIT: u64 = 256 * 1024;
const STALE: &str = "scene no longer matches the session, window or workspace";

fn path(name: &str) -> Result<PathBuf, String> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(
            "use 1–64 letters (ASCII), digits, hyphens or underscores for a scene name".into(),
        );
    }
    let home = std::env::var("HOME").ok();
    crate::config::base("XDG_STATE_HOME", ".local/state", home.as_deref())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("kanade/scenes").join(format!("{name}.json")))
        .ok_or_else(|| "expected absolute XDG_STATE_HOME or HOME".into())
}

// Window IDs may be reused after the compositor restarts.
fn session(backend: Compositor) -> Result<Value, String> {
    let socket = match backend {
        Compositor::Umbriel => umbriel::socket_path(),
        Compositor::Niri => std::env::var_os("NIRI_SOCKET").map(PathBuf::from),
        Compositor::None => None,
    }
    .ok_or("scenes require Umbriel or niri")?;
    let meta = fs::metadata(socket).map_err(|e| e.to_string())?;
    Ok(json!([
        format!("{backend:?}"),
        meta.dev(),
        meta.ino(),
        meta.ctime(),
        meta.ctime_nsec()
    ]))
}

struct Desktop {
    backend: Compositor,
    workspaces: Vec<Value>,
    windows: Vec<Value>,
}

fn rows(mut reply: Value, key: &str) -> Result<Vec<Value>, String> {
    if reply["err"].is_null()
        && let Some(Value::Array(rows)) = reply.get_mut(key).map(Value::take)
    {
        return Ok(rows);
    }
    Err("invalid compositor response".into())
}

fn unique<'a>(mut candidates: impl Iterator<Item = &'a Value>) -> Result<&'a Value, String> {
    let row = candidates.next().ok_or(STALE)?;
    if candidates.next().is_some() {
        return Err(STALE.into());
    }
    Ok(row)
}

fn label(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
        .ok_or_else(|| STALE.into())
}

impl Desktop {
    fn query(backend: Compositor, expected: &Value) -> Result<Self, String> {
        let (workspaces, windows) = match backend {
            Compositor::Umbriel => (
                rows(umbriel::request(r#"{"cmd":"workspaces"}"#)?, "ok")?,
                rows(umbriel::windows()?, "ok")?,
            ),
            Compositor::Niri => (
                rows(
                    niri::ask("\"Workspaces\"").map_err(|e| e.to_string())?,
                    "Workspaces",
                )?,
                rows(
                    niri::ask("\"Windows\"").map_err(|e| e.to_string())?,
                    "Windows",
                )?,
            ),
            Compositor::None => return Err(STALE.into()),
        };
        if session(backend)? != *expected {
            return Err(STALE.into());
        }
        Ok(Self {
            backend,
            workspaces,
            windows,
        })
    }

    fn source<'a>(&self, window: &'a Value) -> &'a Value {
        &window[if self.backend == Compositor::Niri {
            "workspace_id"
        } else {
            "workspace"
        }]
    }

    fn by_id<'a>(&self, rows: &'a [Value], id: &Value) -> Result<&'a Value, String> {
        if self.backend == Compositor::Niri {
            id.as_u64().ok_or(STALE)?;
        } else {
            label(id)?;
        }
        unique(rows.iter().filter(|row| row["id"] == *id))
    }

    fn index_key(&self) -> &'static str {
        if self.backend == Compositor::Niri {
            "idx"
        } else {
            "index"
        }
    }

    fn workspace(&self, id: &Value) -> Result<&Value, String> {
        let ws = self.by_id(&self.workspaces, id)?;
        label(&ws["output"])?;
        let key = self.index_key();
        let index = ws[key].as_u64().ok_or(STALE)?;
        if !(1..=u64::from(u32::MAX)).contains(&index) {
            return Err(STALE.into());
        }
        unique(
            self.workspaces
                .iter()
                .filter(|row| row["output"] == ws["output"] && row[key] == index),
        )
    }

    fn placement(&self, window: &Value, target: &Value) -> Result<Value, String> {
        label(&window["app_id"])?;
        let ws = self.workspace(target)?;
        let mut placement = json!({"window":window["id"],"app":window["app_id"],"workspace":target,"output":ws["output"]});
        // Niri renumbers workspaces as empty ones disappear. It accepts stable IDs directly.
        if self.backend == Compositor::Umbriel {
            placement["index"] = ws["index"].clone();
        }
        Ok(placement)
    }

    fn capture(&self, session: &Value) -> Result<Value, String> {
        let mut placements = Vec::new();
        for window in &self.windows {
            if window["app_id"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
                || self.source(window).is_null()
            {
                continue;
            }
            self.by_id(&self.windows, &window["id"])?;
            placements.push(self.placement(window, self.source(window))?);
        }
        if placements.is_empty() {
            return Err("no open windows with app and workspace IDs".into());
        }
        Ok(json!({"version":1,"session":session,"placements":placements}))
    }

    fn check(&self, placement: &Value) -> Result<&Value, String> {
        let window = self.by_id(&self.windows, &placement["window"])?;
        if self.placement(window, &placement["workspace"])? != *placement {
            return Err(STALE.into());
        }
        self.workspace(self.source(window))?;
        Ok(window)
    }

    fn plan(&self, scene: &Value, session: &Value) -> Result<Vec<Step>, String> {
        if scene["version"] != 1
            || scene["session"] != *session
            || scene.as_object().is_none_or(|o| o.len() != 3)
        {
            return Err(STALE.into());
        }
        let placements = scene["placements"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("empty or invalid scene")?;
        let mut steps = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for placement in placements {
            let window = self.check(placement)?;
            if !seen.insert(window["id"].to_string()) {
                return Err("duplicate scene window".into());
            }
            steps.push(Step {
                placement: placement.clone(),
                from: self.source(window).clone(),
            });
        }
        Ok(steps)
    }

    fn organize(&self, steps: &mut Vec<Step>) -> Result<(), String> {
        let mut targets = std::collections::HashMap::new();
        let mut saved = std::collections::HashSet::new();
        for step in steps.iter() {
            let p = &step.placement;
            saved.insert(p["window"].to_string());
            let target = targets
                .entry(label(&p["app"])?.to_owned())
                .or_insert_with(|| Some(p["workspace"].clone()));
            if target.as_ref() != Some(&p["workspace"]) {
                *target = None;
            }
        }
        for window in &self.windows {
            let Some(app) = window["app_id"].as_str() else {
                continue;
            };
            let Some(Some(target)) = targets.get(app) else {
                continue;
            };
            if saved.contains(&window["id"].to_string()) || self.source(window).is_null() {
                continue;
            }
            let placement = self.placement(window, target)?;
            self.check(&placement)?;
            steps.push(Step {
                placement,
                from: self.source(window).clone(),
            });
        }
        Ok(())
    }

    // Umbriel moves the focused window. Verify both focus reports after the focus request.
    fn confirm_focus(&self, step: &Step) -> Result<(), String> {
        let window = self.check(&step.placement)?;
        let focused = unique(
            self.workspaces
                .iter()
                .filter(|ws| ws.get("is_focused").unwrap_or(&ws["focused"]) == true),
        )?;
        let active = unique(self.windows.iter().filter(|w| {
            w["active"] == true || (w["workspace"] == step.from && w["focused"] == true)
        }))?;
        if focused["id"] != step.from
            || focused["focused_window"] != window["id"]
            || window["workspace"] != step.from
            || active["id"] != window["id"]
            || !window["active"].is_boolean()
        {
            return Err(STALE.into());
        }
        Ok(())
    }
}

struct Step {
    placement: Value,
    from: Value,
}

impl Step {
    fn needed(&self) -> bool {
        self.from != self.placement["workspace"]
    }

    fn restore(&self, backend: Compositor, session: &Value) -> Result<(), String> {
        let p = &self.placement;
        let live = Desktop::query(backend, session)?;
        if *live.source(live.check(p)?) != self.from {
            return Err(STALE.into());
        }
        match backend {
            Compositor::Niri => match niri::move_window_to_workspace(
                p["window"].as_u64().ok_or(STALE)?,
                p["workspace"].as_u64().ok_or(STALE)?,
            )
            .map_err(|e| e.to_string())?
            {
                niri::Acted::Done => (),
                niri::Acted::Unknown(why) => return Err(format!("move outcome unknown: {why}")),
            },
            Compositor::Umbriel => {
                umbriel::focus_window(label(&p["window"])?)?;
                Desktop::query(backend, session)?.confirm_focus(self)?;
                let action = json!({
                    "cmd": "action",
                    "action": "window-move-to-workspace-silent",
                    "workspace": p["index"],
                    "output": p["output"],
                });
                umbriel::request_action(&action.to_string())?;
            }
            Compositor::None => return Err(STALE.into()),
        }
        let after = Desktop::query(backend, session)?;
        if *after.source(after.check(p)?) != p["workspace"] {
            return Err("move not confirmed".into());
        }
        Ok(())
    }
}

pub(super) fn run(args: &[&str]) -> Result<String, String> {
    let (verb, name, preview) = match args {
        [verb @ ("save" | "preview" | "restore" | "organize"), name] => (*verb, *name, *verb != "restore"),
        ["organize", name, "--apply"] => ("organize", *name, false),
        ["template-save", name, _, ..] => ("template-save", *name, true),
        ["template", name] => ("template", *name, true),
        ["template", name, "--apply"] => ("template", *name, false),
        _ => return Err("usage: kanade scene save|preview|restore <name>, organize|template <name> [--apply] (preview by default), or template-save <name> <id.desktop>...".into()),
    };
    let mut file = path(name)?;
    let kind = if matches!(verb, "template-save" | "template") {
        file.set_extension("template.json");
        "template"
    } else {
        "scene"
    };
    let backend = compositor::active();
    let session = session(backend)?;
    let desktop = Desktop::query(backend, &session)?;
    if matches!(verb, "save" | "template-save") {
        let scene = if verb == "template-save" {
            templates::capture(&desktop, &args[2..])?
        } else {
            desktop.capture(&session)?
        };
        let bytes = scene.to_string();
        if bytes.len() as u64 > LIMIT {
            return Err("scene exceeds 256 KiB".into());
        }
        atomic::write(&file, bytes.as_bytes(), Mode::Private).map_err(|e| e.to_string())?;
        return Ok(format!("Saved {kind} {name} to {}\n", file.display()));
    }
    let input = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(&file)
    {
        Ok(input) => input,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("missing {kind} {name}"));
        }
        Err(e) => return Err(e.to_string()),
    };
    if !input.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err(format!("expected a regular {kind} file"));
    }
    let mut bytes = Vec::new();
    input
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("scene exceeds 256 KiB".into());
    }
    let scene = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if verb == "template" {
        return templates::run(&desktop, &session, &scene, preview);
    }
    let mut steps = desktop.plan(&scene, &session)?;
    if verb == "organize" {
        desktop.organize(&mut steps)?;
    }
    apply(&steps, preview, |step| step.restore(backend, &session))
}

fn apply(
    steps: &[Step],
    preview: bool,
    mut restore: impl FnMut(&Step) -> Result<(), String>,
) -> Result<String, String> {
    let mut report = String::new();
    for step in steps {
        let p = &step.placement;
        let action = if !step.needed() {
            "keep"
        } else if preview {
            "move"
        } else {
            restore(step)
                .map_err(|why| format!("{report}restore stopped at {}: {why}", p["app"]))?;
            "moved"
        };
        report.push_str(&format!(
            "{action} {} ({}) to {} workspace {}\n",
            p["app"], p["window"], p["output"], p["workspace"]
        ));
    }
    Ok(report)
}
