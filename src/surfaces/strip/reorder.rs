use super::*;
use kanade_runtime::Cursor;

fn neighbor<'a>(seen: &'a Seen, from: &WorkspaceInfo, up: bool) -> Option<&'a WorkspaceInfo> {
    match seen.stream? {
        drag::Stream::WorkspaceOnly(_) => return None,
        drag::Stream::Umbriel { .. } if !from.is_focused => return None,
        _ => {}
    }
    if from.output.as_deref().is_none_or(str::is_empty) || from.index == 0 {
        return None;
    }
    let index = if up {
        from.index.checked_sub(1)?
    } else {
        from.index.checked_add(1)?
    };
    if index == 0 || index > u32::from(u8::MAX) {
        return None;
    }
    let mut adjacent = seen
        .workspaces
        .iter()
        .filter(|ws| ws.output == from.output && ws.index == index);
    let to = adjacent.next()?;
    if !up && seen.trailing_empty.contains(&to.id) {
        return None;
    }
    (to.id != from.id && adjacent.next().is_none()).then_some(to)
}

pub(super) fn moves<'a>(seen: &'a Seen, from: &'a WorkspaceInfo) -> impl Iterator<Item = At> + 'a {
    [true, false].into_iter().filter_map(move |up| {
        let to = neighbor(seen, from, up)?;
        Some(At::Move {
            workspace: from.id,
            target: to.id,
            up,
        })
    })
}

pub(super) fn button(at: At, ring: Option<At>, name: &str, seen: &Seen, visit: u64) -> Rectangle {
    let roles = theme::island();
    let direction = if matches!(at, At::Move { up: true, .. }) {
        "Up"
    } else {
        "Down"
    };
    let label = format!("Move {name} {}", direction.to_lowercase());
    let action = plan(seen, at);
    Rectangle::new()
        .width(48.0)
        .height(HEADER)
        .radius(theme::panel_radius(radius::TILE))
        .fill(roles.surface_container_high)
        .border_if(ring == Some(at))
        .cursor(Cursor::Pointer)
        .identity(("strip reorder", at))
        .semantics(|| Semantics::new(Role::Button, "strip_reorder").label(label))
        .on_click(on_left(move || {
            if let Some(action) = action.clone() {
                action.send(visit);
            }
        }))
        .align_child(Center, Center)
        .child(
            Text::new(direction)
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface),
        )
}

#[derive(Clone, PartialEq)]
pub(super) struct Move {
    stream: drag::Stream,
    at: At,
    from: WorkspaceInfo,
    to: WorkspaceInfo,
}

pub(super) fn plan(seen: &Seen, at: At) -> Option<Move> {
    let At::Move {
        workspace,
        target,
        up,
    } = at
    else {
        return None;
    };
    let from = seen.workspaces.iter().find(|ws| ws.id == workspace)?;
    let to = neighbor(seen, from, up)?;
    (to.id == target).then_some(Move {
        stream: seen.stream?,
        at,
        from: from.clone(),
        to: to.clone(),
    })
}

impl Move {
    pub(super) fn send(self, visit: u64) {
        let current = move || {
            let island = IslandService::read();
            island.visit() == visit && island.surface() == Some(Surface::Strip)
        };
        if !current() {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("strip-reorder".into())
            .spawn(move || {
                if crate::lock::holds() || !current() {
                    return;
                }
                if plan(&seen(), self.at).as_ref() != Some(&self) {
                    notice(visit, "Workspace order or focus changed");
                    return;
                }
                match self.stream {
                    drag::Stream::WorkspaceOnly(_) => {}
                    drag::Stream::Niri(_) => {
                        match niri::move_workspace(self.from.id, self.to.index as u8) {
                            Ok(niri::Acted::Done) => {}
                            Ok(niri::Acted::Unknown(_)) => {
                                notice(visit, "Workspace move unconfirmed")
                            }
                            Err(_) => notice(visit, "Workspace move failed"),
                        }
                    }
                    drag::Stream::Umbriel { .. } => {
                        if let Err(error) = umbriel::reorder_workspace(&self.from, &self.to) {
                            notice(visit, "Umbriel could not reorder this workspace");
                            eprintln!("strip: {error}");
                        }
                    }
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::info;
    use super::*;

    #[test]
    fn controls_follow_output_focus_and_neighbor_identity() {
        let mut seen = Seen {
            stream: Some(drag::Stream::Niri(1)),
            workspaces: vec![info(70, 1), info(20, 2)],
            ..Seen::default()
        };
        let up = moves(&seen, &seen.workspaces[1]).next().unwrap();
        let old = plan(&seen, up).unwrap();
        seen.stream = Some(drag::Stream::WorkspaceOnly(1));
        assert_eq!(moves(&seen, &seen.workspaces[1]).count(), 0);
        assert!(plan(&seen, up).is_none());
        seen.stream = Some(drag::Stream::Niri(2));
        assert!(plan(&seen, up).unwrap() != old);
        seen.stream = Some(drag::Stream::Umbriel {
            active: None,
            close: false,
        });
        assert!(plan(&seen, up).is_none());
        assert_eq!(moves(&seen, &seen.workspaces[0]).count(), 1);
        let down = moves(&seen, &seen.workspaces[0]).next().unwrap();
        seen.trailing_empty.push(20);
        assert_eq!(moves(&seen, &seen.workspaces[0]).count(), 0);
        assert!(plan(&seen, down).is_none());
        seen.trailing_empty.clear();
        seen.workspaces[1].output = Some("other".into());
        assert_eq!(moves(&seen, &seen.workspaces[0]).count(), 0);
    }
}
