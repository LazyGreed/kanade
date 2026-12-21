use kanade_runtime::{Cursor, Point, Rectangle, service::Service};

use super::{At, IslandService, Seen, Surface, click, niri, seen, umbriel};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Stream {
    Niri(u64),
    WorkspaceOnly(u64),
    Umbriel { active: Option<u64>, close: bool },
}

impl Stream {
    fn closes(self) -> bool {
        !matches!(self, Self::Umbriel { close: false, .. })
    }

    fn position(self, info: &niri::StripWindow) -> Option<niri::Position> {
        match self {
            Self::Niri(_) => niri::Position::of(info),
            Self::Umbriel { .. } if !info.is_floating => Some(niri::Position {
                id: info.id,
                workspace: info.workspace_id?,
                column: info.col?,
                row: info.row?,
            }),
            _ => None,
        }
    }

    fn moves(self, window: u64) -> bool {
        match self {
            Self::Niri(_) | Self::WorkspaceOnly(_) => true,
            Self::Umbriel { active, .. } => active == Some(window),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Session {
    pub visit: u64,
    pub stream: Stream,
    pub layout: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Source {
    session: Session,
    workspace: u64,
    window: u64,
    position: Option<niri::Position>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Workspace(u64),
    Tile(niri::Position),
    Close,
}

#[derive(Clone, Copy)]
struct Drag {
    source: Source,
    start: Point,
    moved: bool,
    cancelled: bool,
    target: Option<Target>,
    entered: std::time::Instant,
}

#[derive(Default)]
struct Pointer {
    drag: Option<Drag>,
    suppress_click: Option<Source>,
}

impl Service for Pointer {
    fn new() -> Self {
        Self::default()
    }
}

impl Pointer {
    // Once past the threshold only entering or leaving a target changes the view.
    fn motion(&mut self, source: Source, point: Point) -> bool {
        if let Some(drag) = &mut self.drag
            && drag.source == source
        {
            if drag.cancelled || drag.moved {
                return false;
            }
            drag.moved = (point.x - drag.start.x).hypot(point.y - drag.start.y) >= 6.0;
            return drag.moved;
        }
        self.suppress_click = None;
        self.drag = Some(Drag {
            source,
            start: point,
            moved: false,
            cancelled: false,
            target: None,
            entered: std::time::Instant::now(),
        });
        true
    }

    fn cancel_scroll(&mut self, session: Session) {
        if let Some(drag) = &mut self.drag
            && drag.source.session == session
        {
            drag.cancelled = true;
            drag.target = None;
        }
    }

    fn hover(&mut self, session: Session, target: Target, inside: bool) {
        if let Some(drag) = &mut self.drag
            && !drag.cancelled
            && drag.source.session == session
        {
            if inside {
                let previous = drag.target;
                drag.target = match target {
                    Target::Workspace(id)
                        if id == drag.source.workspace
                            || !session.stream.moves(drag.source.window) =>
                    {
                        None
                    }
                    Target::Tile(tile) if tile.workspace != drag.source.workspace => return,
                    Target::Tile(tile)
                        if !drag
                            .source
                            .position
                            .is_some_and(|from| from.can_move_to(tile)) =>
                    {
                        None
                    }
                    Target::Close if !session.stream.closes() => None,
                    Target::Tile(tile)
                        if !session.stream.moves(drag.source.window)
                            || (matches!(session.stream, Stream::Umbriel { .. })
                                && !drag.source.position.is_some_and(|from| {
                                    umbriel::direction(from, tile).is_some()
                                })) =>
                    {
                        None
                    }
                    _ => Some(target),
                };
                if drag.target != previous {
                    drag.entered = std::time::Instant::now();
                }
            } else if drag.target == Some(target) {
                drag.target = None;
            }
        }
    }

    // The runtime ends a drag before dispatching the click on a same-tile release.
    fn finish(&mut self, source: Source, released: bool) -> Option<Target> {
        let drag = self.drag.filter(|drag| drag.source == source)?;
        self.drag = None;
        self.suppress_click = (drag.moved || drag.cancelled).then_some(source);
        drag.target
            .filter(|_| released && !drag.cancelled && drag.moved)
    }
}

pub(super) fn cancel() -> bool {
    let mut pointer = Pointer::write();
    let Some(drag) = pointer.drag.filter(|drag| !drag.cancelled) else {
        return false;
    };
    pointer.cancel_scroll(drag.source.session);
    true
}

impl Source {
    pub(super) fn pick(visit: u64, snapshot: &Seen, at: Option<At>) -> Result<Self, &'static str> {
        let Some(At::Window(window)) = at else {
            return Err("Select a window first");
        };
        let stream = snapshot.stream.ok_or("Clear the filter to move windows")?;
        if !stream.moves(window) {
            return Err("Umbriel can move only the focused window");
        }
        let workspace = snapshot
            .windows
            .iter()
            .find(|w| w.id == window)
            .and_then(|w| w.workspace_id)
            .ok_or("Window no longer available")?;
        let source = Self {
            session: Session {
                visit,
                stream,
                layout: 0,
            },
            window,
            workspace,
            position: None,
        };
        if source
            .destinations(snapshot, &snapshot.workspaces)
            .is_empty()
        {
            return Err("No other workspace available");
        }
        Ok(source)
    }

    pub(super) fn destinations(
        self,
        snapshot: &Seen,
        rows: &[niri::WorkspaceInfo],
    ) -> Vec<Vec<(At, f32)>> {
        rows.iter()
            .filter(|ws| self.valid(snapshot, Target::Workspace(ws.id)))
            .map(|ws| {
                vec![(
                    At::MoveHere {
                        workspace: ws.id,
                        window: self.window,
                        from: self.workspace,
                    },
                    0.5,
                )]
            })
            .collect()
    }

    pub(super) fn original(self) -> At {
        At::Window(self.window)
    }

    pub(super) fn send_to(self, workspace: u64) {
        self.send(Target::Workspace(workspace))
    }

    fn valid(self, snapshot: &Seen, target: Target) -> bool {
        snapshot.stream == Some(self.session.stream)
            && (target == Target::Close || self.session.stream.moves(self.window))
            && snapshot.workspaces.iter().any(|ws| ws.id == self.workspace)
            && match target {
                Target::Workspace(id) => {
                    id != self.workspace && snapshot.workspaces.iter().any(|ws| ws.id == id)
                }
                Target::Close => self.session.stream.closes(),
                Target::Tile(tile) => {
                    tile.workspace == self.workspace
                        && tile.id != self.window
                        && snapshot
                            .windows
                            .iter()
                            .any(|w| self.session.stream.position(w) == Some(tile))
                }
            }
            && snapshot
                .windows
                .iter()
                .any(|w| w.id == self.window && w.workspace_id == Some(self.workspace))
    }

    fn end(self, released: bool) {
        let target = Pointer::write().finish(self, released);
        if let Some(target) = target {
            self.send(target);
        }
    }

    fn send(self, target: Target) {
        let visit = self.session.visit;
        let current = move || {
            let island = IslandService::read();
            island.visit() == self.session.visit && island.surface() == Some(Surface::Strip)
        };
        let _ = std::thread::Builder::new()
            .name("strip-drop".into())
            .spawn(move || {
                let snapshot = seen();
                if crate::lock::holds() || !current() {
                    return;
                }
                if !self.valid(&snapshot, target) {
                    super::notice(visit, "Layout changed. Select the window again");
                    return;
                }
                let (Stream::Niri(stream) | Stream::WorkspaceOnly(stream)) = self.session.stream
                else {
                    let target = match target {
                        Target::Workspace(id) => umbriel::DropTarget::Workspace(id),
                        Target::Close => umbriel::DropTarget::Close,
                        Target::Tile(to) => {
                            let Some(from) = self.position else { return };
                            umbriel::DropTarget::Tile(from, to)
                        }
                    };
                    if let Err(err) =
                        umbriel::drop_window(self.window, self.workspace, target, current)
                    {
                        super::notice(visit, "Umbriel could not apply this action");
                        eprintln!("strip: {err}");
                    }
                    return;
                };
                let result = match target {
                    Target::Workspace(id) => {
                        niri::move_dragged(stream, self.window, self.workspace, id, current)
                    }
                    Target::Close => {
                        niri::close_dragged(stream, self.window, self.workspace, current)
                    }
                    Target::Tile(tile) => {
                        let Some(from) = self.position else { return };
                        niri::rearrange(stream, from, tile, current)
                    }
                };
                match result {
                    Ok(niri::Acted::Done) => {}
                    Ok(niri::Acted::Unknown(_)) => {
                        super::notice(visit, "Action unconfirmed by compositor")
                    }
                    Err(_) => super::notice(visit, "Window action failed"),
                }
            });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

fn placement(from: niri::Position, to: niri::Position) -> Option<Edge> {
    if !from.can_move_to(to) {
        return None;
    }
    Some(if from.column < to.column {
        Edge::Right
    } else if from.column > to.column {
        Edge::Left
    } else if from.row < to.row {
        Edge::Bottom
    } else {
        Edge::Top
    })
}

#[derive(Clone, Copy)]
pub(super) struct Interaction {
    session: Option<Session>,
    pub preview: Option<(u64, Stream)>,
    pub picker: Option<Source>,
    scrolling_guard: bool,
    pub window: Option<u64>,
    pub target: Option<u64>,
    pub destination: Option<u64>,
    closing: bool,
    pub hint: Option<&'static str>,
    pub edge: Option<Edge>,
    pub progress: f32,
}

impl Interaction {
    pub fn read(session: Option<Session>) -> Self {
        let drag = Pointer::read()
            .drag
            .filter(|d| !d.cancelled && Some(d.source.session) == session);
        let scrolling_guard = drag.is_some();
        let drag = drag.filter(|d| d.moved);
        let target = drag.and_then(|d| d.target);
        Self {
            session,
            preview: session.map(|s| (s.visit, s.stream)),
            picker: None,
            scrolling_guard,
            window: drag.map(|d| d.source.window),
            target: match target {
                Some(Target::Workspace(id)) => Some(id),
                _ => None,
            },
            destination: match target {
                Some(Target::Tile(tile)) => Some(tile.id),
                _ => None,
            },
            closing: target == Some(Target::Close),
            edge: match (drag.and_then(|d| d.source.position), target) {
                (Some(from), Some(Target::Tile(to))) => placement(from, to),
                _ => None,
            },
            progress: match drag {
                Some(d)
                    if matches!(target, Some(Target::Workspace(_) | Target::Tile(_)))
                        && crate::config::get().animation_timings().motion
                            == crate::island::motion::Mode::Spring =>
                {
                    let t = (d.entered.elapsed().as_secs_f32() / 0.14).min(1.0);
                    if t < 1.0 {
                        kanade_runtime::request_frame();
                    }
                    1.0 - (1.0 - t).powi(3)
                }
                _ => 1.0,
            },
            hint: match (drag.and_then(|d| d.source.position), target) {
                (Some(from), Some(Target::Tile(to))) if from.column != to.column => {
                    Some("Move column here · ")
                }
                (_, Some(Target::Tile(_))) => Some("Move window here · "),
                _ => None,
            },
        }
    }

    pub fn scroll_content(self, listed: kanade_runtime::Column, height: f32) -> Rectangle {
        let content = Rectangle::new()
            .width(super::WIDTH)
            .height(height)
            .child(listed);
        // ScrollArea keeps the old hover until motion. Consume the cancelling wheel tick
        // inside the list, including row gaps. Subsequent ticks scroll normally.
        if let Some(session) = self.session
            && self.scrolling_guard
        {
            content.on_scroll(move |_| Pointer::write().cancel_scroll(session))
        } else {
            content
        }
    }

    pub fn row(self, row: Rectangle, workspace: u64, name: &str) -> Rectangle {
        if let Some(source) = self.picker {
            if source.workspace == workspace || self.preview.is_none() {
                return row;
            }
            return row
                .cursor(Cursor::Pointer)
                .identity(("strip destination", source, workspace))
                .semantics(|| {
                    kanade_runtime::ui::Semantics::new(
                        kanade_runtime::ui::Role::Button,
                        "strip_destination",
                    )
                    .label(format!("Move window to {name}"))
                    .focused(self.target == Some(workspace))
                })
                .on_click(super::on_left(move || {
                    super::finish_pick(source, Some(workspace))
                }));
        }
        let Some(session) = self.session else {
            return row;
        };
        // Use the clipped row hit areas, including headers and empty workspaces.
        row.identity(("strip workspace", session, workspace))
            .on_hover(move |inside| {
                if Pointer::read().drag.is_some() {
                    Pointer::write().hover(session, Target::Workspace(workspace), inside);
                }
            })
    }

    pub(super) fn close_zone(self) -> Option<Rectangle> {
        use crate::theme::{self, radius};
        use kanade_runtime::{
            Center, Text,
            ui::{Role, Semantics},
        };
        let session = self.session.filter(|s| s.stream.closes())?;
        let roles = theme::island();
        let critical = theme::signals().critical;
        let label = if self.closing {
            "Release to close window"
        } else {
            "Drop here to close window"
        };
        Some(
            Rectangle::new()
                .width(204.0)
                .height(super::zoom::BAR)
                .identity(("strip close", session))
                .on_scroll(move |_| Pointer::write().cancel_scroll(session))
                .semantics(|| Semantics::new(Role::Region, "strip_close").label(label))
                .radius(theme::panel_radius(radius::TILE))
                .fill(if self.closing {
                    theme::over(theme::faded(critical, 0.18), roles.surface_container_high)
                } else {
                    roles.surface_container
                })
                .border(
                    if self.closing { 2.0 } else { 1.0 },
                    if self.window.is_some() {
                        critical
                    } else {
                        roles.surface_container_high
                    },
                )
                .align_child(Center, Center)
                .child(
                    Text::new(label)
                        .size(theme::text::LABEL_SMALL)
                        .color(roles.on_surface),
                )
                .on_hover(move |inside| {
                    if Pointer::read().drag.is_some() {
                        Pointer::write().hover(session, Target::Close, inside);
                    }
                }),
        )
    }

    pub fn tile(self, card: Rectangle, info: &niri::StripWindow) -> Rectangle {
        let window = info.id;
        let Some((visit, stream)) = self.preview else {
            return card;
        };
        if self.picker.is_some() {
            return card;
        }
        let activate = move || click(At::Window(window), visit, stream);
        let (Some(session), Some(workspace)) = (self.session, info.workspace_id) else {
            return card
                .cursor(Cursor::Pointer)
                .identity(("strip tile", visit, stream, window))
                .on_click(super::on_left(activate));
        };
        let source = Source {
            session,
            window,
            workspace,
            position: session.stream.position(info),
        };
        let card = if let Some(tile) = source.position {
            card.on_hover(move |inside| {
                if Pointer::read().drag.is_some() {
                    Pointer::write().hover(session, Target::Tile(tile), inside);
                }
            })
        } else {
            card
        };
        if !session.stream.moves(window) && !session.stream.closes() {
            return card
                .cursor(Cursor::Pointer)
                .identity(("strip tile", visit, stream, window))
                .on_click(super::on_left(activate));
        }
        card.identity(("strip tile", source))
            .cursor(if self.window.is_some() {
                Cursor::Grabbing
            } else {
                Cursor::Grab
            })
            .on_drag(move |point| {
                let mut pointer = Pointer::write();
                if !pointer.motion(source, point) {
                    pointer.quiet();
                }
            })
            .on_drag_end(move |released| source.end(released))
            .on_click(super::on_left(move || {
                if Pointer::read().suppress_click != Some(source) {
                    activate();
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: Source = Source {
        session: Session {
            visit: 3,
            stream: Stream::Niri(8),
            layout: 1,
        },
        workspace: 103,
        window: 712,
        position: Some(niri::Position {
            id: 712,
            workspace: 103,
            column: 1,
            row: 1,
        }),
    };

    #[test]
    fn placement_follows_the_move_and_rejects_skipped_stack_neighbors() {
        let from = SOURCE.position.unwrap();
        let mut to = niri::Position {
            id: 808,
            column: 2,
            ..from
        };
        assert_eq!(placement(from, to), Some(Edge::Right));
        assert_eq!(placement(to, from), Some(Edge::Left));
        to.column = from.column;
        to.row = from.row + 1;
        assert_eq!(placement(from, to), Some(Edge::Bottom));
        assert_eq!(placement(to, from), Some(Edge::Top));
        to.row += 1;
        assert_eq!(placement(from, to), None);
    }

    #[test]
    fn only_press_and_threshold_crossing_need_motion_redraws() {
        let mut pointer = Pointer::default();
        assert!(pointer.motion(SOURCE, Point::default()));
        assert!(!pointer.motion(SOURCE, Point { x: 4.0, y: 2.0 }));
        assert!(pointer.motion(SOURCE, Point { x: 6.0, y: 0.0 }));
        assert!(!pointer.motion(SOURCE, Point { x: 180.0, y: 2.0 }));
    }

    #[test]
    fn a_small_motion_clicks_but_returning_after_a_drag_does_not() {
        let mut pointer = Pointer::default();
        pointer.motion(SOURCE, Point::default());
        pointer.motion(SOURCE, Point { x: 3.0, y: 2.0 });
        assert_eq!(pointer.finish(SOURCE, true), None);
        assert_eq!(pointer.suppress_click, None);

        pointer.motion(SOURCE, Point::default());
        pointer.motion(SOURCE, Point { x: 0.0, y: 130.0 });
        pointer.hover(SOURCE.session, Target::Workspace(301), true);
        pointer.hover(SOURCE.session, Target::Workspace(301), false);
        pointer.motion(SOURCE, Point::default());
        pointer.hover(SOURCE.session, Target::Workspace(SOURCE.workspace), true);
        assert_eq!(pointer.finish(SOURCE, true), None);
        assert_eq!(pointer.suppress_click, Some(SOURCE));
        pointer.motion(SOURCE, Point::default());
        assert_eq!(pointer.suppress_click, None);
    }

    #[test]
    fn keyboard_pick_targets_occupied_and_empty_rows_by_id_and_rejects_reused_ids() {
        use super::super::{
            Filter,
            tests::{info, window},
        };
        use kanade_runtime::Key;
        let mut snapshot = Seen {
            stream: Some(Stream::Niri(8)),
            workspaces: vec![info(103, 1), info(301, 2), info(404, 3)],
            windows: vec![window(712, 103, 1, 1, 600.0), window(808, 301, 1, 1, 600.0)],
            ..Seen::default()
        };
        let source = Source::pick(3, &snapshot, Some(At::Window(712))).unwrap();
        let grid = source.destinations(&snapshot, &snapshot.workspaces);
        let focus = Filter::default().selection(&grid);
        assert_eq!(
            focus.ring(&grid),
            Some(At::MoveHere {
                window: 712,
                from: 103,
                workspace: 301
            })
        );
        let (focus, action) = focus.step(Key::Down, &grid).unwrap();
        assert_eq!(action, None);
        assert_eq!(
            focus.step(Key::Enter, &grid).unwrap().1,
            Some(At::MoveHere {
                window: 712,
                from: 103,
                workspace: 404
            })
        );
        snapshot.stream = Some(Stream::Niri(9));
        assert!(
            source
                .destinations(&snapshot, &snapshot.workspaces)
                .is_empty()
        );
        snapshot.stream = Some(Stream::Umbriel {
            active: Some(808),
            close: true,
        });
        assert!(Source::pick(3, &snapshot, Some(At::Window(712))).is_err());
        let picked = Source::pick(3, &snapshot, Some(At::Window(808))).unwrap();
        snapshot.stream = Some(Stream::Umbriel {
            active: Some(712),
            close: true,
        });
        assert!(
            picked
                .destinations(&snapshot, &snapshot.workspaces)
                .is_empty()
        );
        snapshot.stream = None;
        assert!(Source::pick(3, &snapshot, Some(At::Window(712))).is_err());
    }

    #[test]
    fn ids_survive_reordering_and_focus_changes_but_not_reconnects_or_removal() {
        use super::super::tests::{info, window};

        let mut snapshot = Seen {
            stream: Some(SOURCE.session.stream),
            workspaces: vec![info(103, 1), info(301, 2)],
            windows: vec![window(712, 103, 1, 1, 600.0), window(808, 103, 2, 1, 600.0)],
            ..Seen::default()
        };
        snapshot.windows[0].is_floating = true;
        snapshot.windows[1].is_focused = true;
        snapshot.workspaces.reverse();
        snapshot.workspaces[0].index = 4;
        assert!(SOURCE.valid(&snapshot, Target::Workspace(301)));
        assert!(!SOURCE.valid(&snapshot, Target::Workspace(103)));
        assert!(!SOURCE.valid(&snapshot, Target::Workspace(4)));
        snapshot.stream = None;
        assert!(!SOURCE.valid(&snapshot, Target::Workspace(301)));
        snapshot.stream = Some(Stream::Niri(9));
        assert!(!SOURCE.valid(&snapshot, Target::Workspace(301)));
        snapshot.stream = Some(SOURCE.session.stream);
        snapshot.windows[0].workspace_id = Some(301);
        assert!(!SOURCE.valid(&snapshot, Target::Workspace(301)));
        snapshot.windows.remove(0);
        assert!(!SOURCE.valid(&snapshot, Target::Workspace(301)));
    }

    #[test]
    fn workspace_only_drag_allows_moves_and_close_but_no_local_drop() {
        use super::super::tests::{info, window};
        let mut source = SOURCE;
        source.session.stream = Stream::WorkspaceOnly(8);
        let mut snapshot = Seen {
            stream: Some(source.session.stream),
            workspaces: vec![info(103, 1), info(301, 2)],
            windows: vec![window(712, 103, 1, 1, 600.0), window(808, 103, 2, 1, 600.0)],
            ..Seen::default()
        };
        source.position = source.session.stream.position(&snapshot.windows[0]);
        assert!(source.position.is_none());
        assert!(source.valid(&snapshot, Target::Workspace(301)));
        assert!(source.valid(&snapshot, Target::Close));
        let tile = niri::Position::of(&snapshot.windows[1]).unwrap();
        assert!(!source.valid(&snapshot, Target::Tile(tile)));
        snapshot.stream = Some(Stream::WorkspaceOnly(9));
        assert!(!source.valid(&snapshot, Target::Close));
        assert!(!source.valid(&snapshot, Target::Workspace(301)));
    }

    #[test]
    fn scroll_cancels_the_capture_even_if_old_hover_is_replayed() {
        let mut pointer = Pointer::default();
        pointer.motion(SOURCE, Point::default());
        pointer.motion(SOURCE, Point { x: 0.0, y: 130.0 });
        pointer.hover(SOURCE.session, Target::Workspace(301), true);
        pointer.cancel_scroll(SOURCE.session);
        assert_eq!(pointer.drag.unwrap().target, None);
        pointer.hover(SOURCE.session, Target::Workspace(301), true);
        assert_eq!(pointer.finish(SOURCE, true), None);
        assert_eq!(pointer.suppress_click, Some(SOURCE));

        pointer.motion(SOURCE, Point::default());
        pointer.motion(SOURCE, Point { x: 0.0, y: 130.0 });
        pointer.hover(
            Session {
                layout: 2,
                ..SOURCE.session
            },
            Target::Workspace(301),
            true,
        );
        assert_eq!(pointer.drag.unwrap().target, None);
        pointer.hover(SOURCE.session, Target::Workspace(404), true);
        assert_eq!(pointer.finish(SOURCE, true), Some(Target::Workspace(404)));
    }

    #[test]
    fn tile_hover_preserves_a_cross_workspace_drop_and_rejects_stale_positions() {
        let mut pointer = Pointer::default();
        let mut tile = niri::Position {
            id: 808,
            workspace: 301,
            column: 2,
            row: 1,
        };
        pointer.motion(SOURCE, Point::default());
        pointer.motion(SOURCE, Point { x: 120.0, y: 0.0 });
        pointer.hover(SOURCE.session, Target::Workspace(301), true);
        pointer.hover(SOURCE.session, Target::Tile(tile), true);
        assert_eq!(pointer.finish(SOURCE, true), Some(Target::Workspace(301)));
        tile.workspace = 103;
        pointer.motion(SOURCE, Point::default());
        pointer.motion(SOURCE, Point { x: 120.0, y: 0.0 });
        pointer.hover(SOURCE.session, Target::Tile(tile), true);
        assert_eq!(pointer.finish(SOURCE, true), Some(Target::Tile(tile)));
        use super::super::tests::{info, window};
        let mut snapshot = Seen {
            stream: Some(SOURCE.session.stream),
            workspaces: vec![info(103, 1)],
            windows: vec![window(712, 103, 1, 1, 600.0), window(808, 103, 2, 1, 600.0)],
            ..Seen::default()
        };
        assert!(SOURCE.valid(&snapshot, Target::Tile(tile)));
        snapshot.windows[1].col = Some(3);
        assert!(!SOURCE.valid(&snapshot, Target::Tile(tile)));
    }

    #[test]
    fn close_requires_a_moved_drag_released_inside_the_zone() {
        for (moved, inside, released, expected) in [
            (false, true, true, None),
            (true, false, true, None),
            (true, true, false, None),
            (true, true, true, Some(Target::Close)),
        ] {
            let mut pointer = Pointer::default();
            pointer.motion(SOURCE, Point::default());
            if moved {
                pointer.motion(SOURCE, Point { x: 12.0, y: 0.0 });
            }
            pointer.hover(SOURCE.session, Target::Close, true);
            if !inside {
                pointer.hover(SOURCE.session, Target::Close, false);
            }
            assert_eq!(pointer.finish(SOURCE, released), expected);
            assert_eq!(pointer.finish(SOURCE, released), None);
        }
    }

    #[test]
    fn inactive_umbriel_tile_can_only_close_on_supported_peers() {
        for close in [false, true] {
            let mut source = SOURCE;
            source.session.stream = Stream::Umbriel {
                active: Some(808),
                close,
            };
            let mut pointer = Pointer::default();
            pointer.motion(source, Point::default());
            pointer.motion(source, Point { x: 20.0, y: 0.0 });
            pointer.hover(source.session, Target::Workspace(301), true);
            assert_eq!(pointer.drag.unwrap().target, None);
            pointer.hover(source.session, Target::Close, true);
            assert_eq!(pointer.finish(source, true), close.then_some(Target::Close));
        }
    }

    #[test]
    fn umbriel_moves_only_one_step_including_zero_based_positions() {
        let from = SOURCE.position.unwrap();
        let mut to = niri::Position {
            id: 808,
            column: 0,
            ..from
        };
        assert_eq!(umbriel::direction(from, to), Some("column-move-left"));
        to.column = 3;
        assert_eq!(umbriel::direction(from, to), None);
        to.column = 1;
        to.row = 0;
        assert_eq!(umbriel::direction(from, to), Some("window-move-up"));
    }

    #[test]
    fn only_a_release_over_another_row_commits_once() {
        let mut pointer = Pointer::default();
        for (released, inside, expected) in [
            (false, true, None),
            (true, false, None),
            (true, true, Some(Target::Workspace(301))),
        ] {
            pointer.motion(SOURCE, Point::default());
            pointer.motion(SOURCE, Point { x: 2.0, y: 129.0 });
            pointer.hover(SOURCE.session, Target::Workspace(301), true);
            pointer.hover(
                Session {
                    visit: 99,
                    ..SOURCE.session
                },
                Target::Workspace(404),
                true,
            );
            if !inside {
                pointer.hover(SOURCE.session, Target::Workspace(301), false);
            }
            assert_eq!(pointer.finish(SOURCE, released), expected);
            assert_eq!(pointer.finish(SOURCE, released), None);
        }
    }
}
