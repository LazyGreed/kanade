use kanade_runtime::service::Service;

use crate::sources::compositor;
use crate::sources::niri::{self, Niri, StripWindow, WorkspaceInfo};
use crate::sources::umbriel::Umbriel;
use crate::{lock, sources::live};

fn neighbor(rows: &[WorkspaceInfo], next: bool) -> Option<(u64, u64)> {
    let mut focused = rows.iter().filter(|row| row.is_focused);
    let current = focused.next()?;
    if focused.next().is_some() || current.output.as_deref()?.is_empty() {
        return None;
    }
    let target = rows
        .iter()
        .filter(|row| {
            row.output == current.output
                && if next {
                    row.index > current.index
                } else {
                    row.index < current.index
                }
        })
        .min_by_key(|row| row.index.abs_diff(current.index))?;
    Some((current.id, target.id))
}

#[derive(PartialEq, Debug)]
struct Step {
    // Sway and Hyprland also publish through the Niri stream.
    stream: Option<u64>,
    from: u64,
    to: u64,
    output: String,
    index: u32,
}

fn plan(rows: &[WorkspaceInfo], next: bool, stream: Option<u64>) -> Option<Step> {
    let (from, to) = neighbor(rows, next)?;
    let target = rows.iter().find(|row| row.id == to)?;
    let output = target.output.clone()?;
    let index = target.index;
    if stream.is_none()
        && (!(1..=64).contains(&index)
            || rows
                .iter()
                .filter(|row| row.output == target.output && row.index == index)
                .count()
                != 1)
    {
        return None;
    }
    Some(Step {
        stream,
        from,
        to,
        output,
        index,
    })
}

fn with_target<T>(next: bool, build: impl FnOnce(Step, &[StripWindow]) -> T) -> Option<T> {
    {
        let state = Umbriel::read();
        if state.connected {
            let target = plan(&state.seen.workspaces, next, None)?;
            return Some(build(target, &state.seen.windows));
        }
    }
    let state = Niri::read();
    if !state.is_connected() {
        return None;
    }
    let target = plan(&state.seen.workspaces, next, Some(state.stream_id))?;
    Some(build(target, &state.seen.windows))
}

fn step(next: bool) -> Option<Step> {
    with_target(next, |target, _| target)
}

// Only show known windows. Some backends publish workspace indices alone.
fn contents(id: u64, windows: &[StripWindow]) -> String {
    let mut matching = windows.iter().filter(|w| w.workspace_id == Some(id));
    let Some(first) = matching.next() else {
        return String::new();
    };
    let more = matching.count();
    let app: String = first
        .app_id
        .as_deref()
        .unwrap_or_default()
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        .take(14)
        .collect();
    match (app.is_empty(), more) {
        (false, 0) => app,
        (false, _) => format!("{app} +{more}"),
        (true, 0) => "1 window".into(),
        (true, _) => format!("{} windows", more + 1),
    }
}

pub(super) fn preview(next: bool) -> Option<(String, u32, String)> {
    with_target(next, |target, windows| {
        (target.output, target.index, contents(target.to, windows))
    })
}

fn focus(target: &Step) -> bool {
    if target.stream.is_none() {
        return std::process::Command::new("umbriel")
            .args([
                "msg",
                "workspace-switch",
                "--index",
                &target.index.to_string(),
                "--output",
                &target.output,
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
    }
    let result = if compositor::workspace_backend().is_some() {
        compositor::focus_workspace(target.to)
    } else {
        let request =
            serde_json::json!({"Action":{"FocusWorkspace":{"reference":{"Id":target.to}}}});
        niri::act(&request.to_string())
    };
    matches!(result, Ok(niri::Acted::Done))
}

pub(super) fn switch(name: &str, next: bool) -> Result<(), String> {
    let target = step(next).ok_or("No adjacent workspace on the focused output")?;
    let ticket = super::switch_ticket()?;
    let name = name.to_owned();
    std::thread::Builder::new()
        .name("gesture-workspace".into())
        .spawn(move || {
            if step(next).as_ref() != Some(&target)
                || super::Gesture::read().ticket != ticket
                || lock::holds()
            {
                super::preview_clear(ticket);
                return;
            }
            if focus(&target) {
                super::settle(ticket, target.output, target.index);
            } else {
                super::preview_clear(ticket);
                if !lock::holds() && super::Gesture::read().ticket == ticket {
                    live::gesture(&name, "Workspace focus unconfirmed");
                }
            }
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contents_exclude_other_workspaces_and_private_titles() {
        let window = |workspace_id, app: &str| StripWindow {
            id: 1,
            title: "private".into(),
            app_id: Some(app.into()),
            workspace_id,
            is_floating: false,
            is_focused: false,
            is_urgent: false,
            col: None,
            row: None,
            tile_width: None,
            tile_height: None,
        };
        let windows = [
            window(None, "unknown"),
            window(Some(1), "elsewhere"),
            window(Some(2), "org.example.Editor"),
            window(Some(2), "browser"),
        ];
        assert_eq!(contents(2, &windows), "Editor +1");
        assert_eq!(contents(3, &windows), "");
        assert_eq!(contents(1, &[window(Some(1), "\n")]), "1 window");
    }

    #[test]
    fn umbriel_rejects_ambiguous_or_out_of_range_destinations_and_detects_reindexing() {
        let row = |id, index| WorkspaceInfo {
            id,
            index,
            output: Some("A".into()),
            name: None,
            is_active: id == 1,
            is_focused: id == 1,
        };
        let mut rows = [row(1, 1), row(2, 64), row(3, 64)];
        assert_eq!(plan(&rows, true, None), None);
        let before = plan(&rows[..2], true, None).unwrap();
        assert_eq!((before.to, before.index), (2, 64));
        rows[1].index = 3;
        assert_ne!(plan(&rows[..2], true, None), Some(before));
        rows[1].index = 65;
        assert_eq!(plan(&rows[..2], true, None), None);
        assert!(plan(&rows[..2], true, Some(1)).is_some());
    }

    #[test]
    fn sparse_indices_stay_on_the_focused_output_without_wrapping() {
        let row = |id, index, output: &str| WorkspaceInfo {
            id,
            index,
            output: Some(output.into()),
            name: None,
            is_active: id == 7,
            is_focused: id == 7,
        };
        let mut rows = [
            row(1, 11, "A"),
            row(9, 1, "A"),
            row(7, 5, "A"),
            row(3, 6, "B"),
            row(8, 9, "A"),
        ];
        assert_eq!(neighbor(&rows, true), Some((7, 8)));
        assert_eq!(neighbor(&rows, false), Some((7, 9)));
        assert_eq!(neighbor(&rows[2..], false), None);
        rows[2].output = None;
        assert_eq!(neighbor(&rows, true), None);
        rows[2].output = Some("A".into());
        rows[0].is_focused = true;
        assert_eq!(neighbor(&rows, true), None);
        rows[2].is_focused = false;
        assert_eq!(neighbor(&rows, true), None);
        assert_eq!(neighbor(&rows[1..], false), None);
    }
}
