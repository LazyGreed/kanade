use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::{Desktop, STALE, Step, Value, apply, json, label, unique};
use crate::sources::{desktop, launch::Launch};

fn app_id(id: &str) -> Result<&str, String> {
    id.strip_suffix(".desktop")
        .filter(|app| {
            id.len() <= 255
                && app
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && app
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        })
        .ok_or_else(|| format!("invalid desktop ID {id:?}"))
}

fn window<'a>(live: &'a Desktop, app: &str) -> Result<Option<&'a Value>, String> {
    let mut matches = live.windows.iter().filter(|w| w["app_id"] == app);
    let found = matches.next();
    if matches.next().is_some() {
        return Err(format!("multiple windows for {app}, expected one"));
    }
    Ok(found)
}

#[cfg(test)]
mod tests;

pub(super) fn capture(live: &Desktop, ids: &[&str]) -> Result<Value, String> {
    capture_with(live, ids, &desktop::scan(&desktop::dirs()))
}

fn capture_with(live: &Desktop, ids: &[&str], entries: &[desktop::Entry]) -> Result<Value, String> {
    let mut apps = Vec::new();
    for id in ids {
        let app = app_id(id)?;
        let w = window(live, app)?.ok_or_else(|| format!("no open window for {app}"))?;
        let ws = live.workspace(live.source(w))?;
        apps.push(json!({"desktop":id,"output":ws["output"],"index":ws[live.index_key()]}));
    }
    let template = json!({"version":1,"apps":apps});
    plan(live, &template, entries)?;
    Ok(template)
}

struct Target<'a> {
    app: &'a str,
    launch: &'a Launch,
    workspace: &'a Value,
    step: Option<Step>,
}

impl Target<'_> {
    fn resolve(&self, live: &Desktop) -> Result<Option<Step>, String> {
        let ws = live.workspace(&self.workspace["id"])?;
        let key = live.index_key();
        if ws["output"] != self.workspace["output"] || ws[key] != self.workspace[key] {
            return Err(STALE.into());
        }
        let Some(w) = window(live, self.app)? else {
            return Ok(None);
        };
        let placement = live.placement(w, &ws["id"])?;
        live.check(&placement)?;
        Ok(Some(Step {
            placement,
            from: live.source(w).clone(),
        }))
    }
}

fn plan<'a>(
    live: &'a Desktop,
    template: &'a Value,
    entries: &'a [desktop::Entry],
) -> Result<Vec<Target<'a>>, String> {
    if template["version"] != 1 || template.as_object().is_none_or(|o| o.len() != 2) {
        return Err("invalid template".into());
    }
    let apps = template["apps"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("empty or invalid template")?;
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    for row in apps {
        let id = label(&row["desktop"])?;
        let app = app_id(id)?;
        if row.as_object().is_none_or(|o| o.len() != 3) || !seen.insert(id) {
            return Err(format!("invalid or duplicate template entry for {id}"));
        }
        let launch = entries
            .iter()
            .find(|entry| entry.id == id && !entry.no_display)
            .and_then(|entry| entry.launch.as_ref())
            .ok_or_else(|| format!("no installed launcher for {id}"))?;
        launch.validate()?;
        let workspace =
            unique(live.workspaces.iter().filter(|ws| {
                ws["output"] == row["output"] && ws[live.index_key()] == row["index"]
            }))
            .map_err(|_| format!("missing or ambiguous workspace for {id}"))?;
        let mut target = Target {
            app,
            launch,
            workspace,
            step: None,
        };
        target.step = target.resolve(live)?;
        targets.push(target);
    }
    Ok(targets)
}

pub(super) fn run(
    live: &Desktop,
    session: &Value,
    template: &Value,
    preview: bool,
) -> Result<String, String> {
    let entries = desktop::scan(&desktop::dirs());
    let targets = plan(live, template, &entries)?;
    execute(
        targets,
        preview,
        || Desktop::query(live.backend, session),
        Launch::run,
        |step| step.restore(live.backend, session),
    )
}

fn execute(
    mut targets: Vec<Target<'_>>,
    preview: bool,
    mut query: impl FnMut() -> Result<Desktop, String>,
    mut launch: impl FnMut(&Launch) -> Result<(), String>,
    restore: impl FnMut(&Step) -> Result<(), String>,
) -> Result<String, String> {
    let mut report = String::new();
    for target in targets.iter().filter(|t| t.step.is_none()) {
        let app = target.app;
        if !preview {
            let live = query().map_err(|e| format!("{report}{e}"))?;
            if target
                .resolve(&live)
                .map_err(|e| format!("{report}{e}"))?
                .is_some()
            {
                return Err(format!("{report}{app} opened meanwhile, preview again"));
            }
            launch(target.launch)
                .map_err(|e| format!("{report}launch stopped at {app}.desktop: {e}"))?;
        }
        let action = if preview { "launch" } else { "requested" };
        let ws = target.workspace;
        report.push_str(&format!(
            "{action} {app}.desktop to {} workspace {}\n",
            ws["output"], ws["id"]
        ));
    }
    if !preview && !report.is_empty() {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let live = query().map_err(|e| format!("{report}{e}"))?;
            let mut waiting = None;
            for target in &mut targets {
                let current = target.resolve(&live).map_err(|e| format!("{report}{e}"))?;
                if let Some(saved) = &target.step {
                    if current
                        .as_ref()
                        .is_none_or(|s| s.placement != saved.placement || s.from != saved.from)
                    {
                        return Err(format!("{report}{STALE}"));
                    }
                } else if current.is_none() {
                    waiting = Some(target.app);
                } else {
                    target.step = current;
                }
            }
            let Some(app) = waiting else { break };
            if Instant::now() >= deadline {
                return Err(format!(
                    "{report}no window appeared for {app}, preview again"
                ));
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    let steps: Vec<_> = targets.into_iter().filter_map(|t| t.step).collect();
    let moves = apply(&steps, preview, restore).map_err(|e| format!("{report}{e}"))?;
    report.push_str(&moves);
    Ok(report)
}
