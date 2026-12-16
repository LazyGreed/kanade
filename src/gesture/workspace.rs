use kanade_runtime::service::Service;

use crate::sources::compositor::{self, Compositor};
use crate::sources::niri::{self, Niri, WorkspaceInfo};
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

#[derive(PartialEq)]
struct Step {
    backend: Compositor,
    stream: u64,
    from: u64,
    to: u64,
}

fn step(next: bool) -> Option<Step> {
    let backend = compositor::active();
    match backend {
        Compositor::Niri => (),
        Compositor::None if compositor::workspace_backend().is_some() => (),
        _ => return None,
    }
    let state = Niri::read();
    if !state.is_connected() {
        return None;
    }
    let (from, to) = neighbor(&state.seen.workspaces, next)?;
    Some(Step {
        backend,
        stream: state.stream_id,
        from,
        to,
    })
}

pub(super) fn switch(name: &str, next: bool) -> Result<(), String> {
    let target = step(next).ok_or("No adjacent workspace on the focused output")?;
    let name = name.to_owned();
    std::thread::Builder::new()
        .name("gesture-workspace".into())
        .spawn(move || {
            if step(next).as_ref() != Some(&target) || super::drawing() || lock::holds() {
                return;
            }
            let result = if target.backend == Compositor::Niri {
                let request =
                    serde_json::json!({"Action":{"FocusWorkspace":{"reference":{"Id":target.to}}}});
                niri::act(&request.to_string())
            } else {
                compositor::focus_workspace(target.to)
            };
            if !matches!(result, Ok(niri::Acted::Done)) && !lock::holds() {
                live::gesture(&name, "Workspace focus unconfirmed");
            }
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
