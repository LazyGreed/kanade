use kanade_runtime::{Cursor, Point, Rectangle, service::Service};

use super::{At, IslandService, Seen, Surface, Umbriel, click, niri, seen, umbriel};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Stream {
    Niri(u64),
    Umbriel(Option<u64>),
}

impl Stream {
    fn allows(self, window: u64) -> bool {
        match self {
            Self::Niri(_) => true,
            Self::Umbriel(active) => active == Some(window),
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
struct Source {
    session: Session,
    workspace: u64,
    window: u64,
}

#[derive(Clone, Copy)]
struct Drag {
    source: Source,
    start: Point,
    moved: bool,
    cancelled: bool,
    target: Option<u64>,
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
    fn motion(&mut self, source: Source, point: Point) {
        self.suppress_click = None;
        match &mut self.drag {
            Some(drag) if drag.source == source => {
                drag.moved |= (point.x - drag.start.x).hypot(point.y - drag.start.y) >= 6.0;
            }
            _ => {
                self.drag = Some(Drag {
                    source,
                    start: point,
                    moved: false,
                    cancelled: matches!(source.session.stream, Stream::Umbriel(_))
                        && Umbriel::read().drag_window() != Some(source.window),
                    target: None,
                })
            }
        }
    }

    fn cancel_scroll(&mut self, session: Session) {
        if let Some(drag) = &mut self.drag
            && drag.source.session == session
        {
            drag.cancelled = true;
            drag.target = None;
        }
    }

    fn hover(&mut self, session: Session, workspace: u64, inside: bool) {
        if let Some(drag) = &mut self.drag
            && !drag.cancelled
            && drag.source.session == session
        {
            if inside {
                drag.target = (drag.source.workspace != workspace).then_some(workspace);
            } else if drag.target == Some(workspace) {
                drag.target = None;
            }
        }
    }

    // The runtime ends a drag before dispatching the click on a same-tile release.
    fn finish(&mut self, source: Source, released: bool) -> Option<u64> {
        let drag = self.drag.filter(|drag| drag.source == source)?;
        self.drag = None;
        self.suppress_click = (drag.moved || drag.cancelled).then_some(source);
        drag.target
            .filter(|&id| released && !drag.cancelled && drag.moved && id != source.workspace)
    }
}

impl Source {
    fn valid(self, snapshot: &Seen, target: u64) -> bool {
        snapshot.stream == Some(self.session.stream)
            && self.session.stream.allows(self.window)
            && self.workspace != target
            && snapshot.workspaces.iter().any(|ws| ws.id == self.workspace)
            && snapshot.workspaces.iter().any(|ws| ws.id == target)
            && snapshot
                .windows
                .iter()
                .any(|w| w.id == self.window && w.workspace_id == Some(self.workspace))
    }

    fn end(self, released: bool) {
        let target = Pointer::write().finish(self, released);
        let Some(target) = target else { return };
        {
            let island = IslandService::read();
            if island.visit() != self.session.visit || island.surface() != Some(Surface::Strip) {
                return;
            }
        }
        let _ = std::thread::Builder::new()
            .name("strip-move".into())
            .spawn(move || {
                if !self.valid(&seen(), target) {
                    return;
                }
                if matches!(self.session.stream, Stream::Umbriel(_)) {
                    if let Err(err) =
                        umbriel::move_dragged_window(self.window, self.workspace, target)
                    {
                        eprintln!("strip: {err}");
                    }
                    return;
                }
                match niri::move_window_to_workspace(self.window, target) {
                    Ok(niri::Acted::Done) => {}
                    Ok(niri::Acted::Unknown(_)) => eprintln!("strip: window move unconfirmed"),
                    Err(_) => eprintln!("strip: window move failed"),
                }
            });
    }
}

#[derive(Clone, Copy)]
pub(super) struct Interaction {
    session: Option<Session>,
    scrolling_guard: bool,
    pub window: Option<u64>,
    pub target: Option<u64>,
}

impl Interaction {
    pub(super) fn open(self) -> bool {
        self.session.is_some()
    }

    pub fn read(session: Option<Session>) -> Self {
        let drag = Pointer::read()
            .drag
            .filter(|d| !d.cancelled && Some(d.source.session) == session);
        let scrolling_guard = drag.is_some();
        let drag = drag.filter(|d| d.moved);
        Self {
            session,
            scrolling_guard,
            window: drag.map(|d| d.source.window),
            target: drag.and_then(|d| d.target),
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

    pub fn row(self, row: Rectangle, workspace: u64) -> Rectangle {
        let Some(session) = self.session else {
            return row;
        };
        // Use the clipped row hit areas, including headers and empty workspaces.
        row.identity(("strip workspace", session, workspace))
            .on_hover(move |inside| {
                if Pointer::read().drag.is_some() {
                    Pointer::write().hover(session, workspace, inside);
                }
            })
    }

    pub fn tile(self, card: Rectangle, workspace: Option<u64>, window: u64) -> Rectangle {
        let (Some(session), Some(workspace)) =
            (self.session.filter(|s| s.stream.allows(window)), workspace)
        else {
            return card
                .cursor(Cursor::Pointer)
                .identity(("strip tile", window))
                .on_click(super::on_left(move || click(At::Window(window))));
        };
        let source = Source {
            session,
            window,
            workspace,
        };
        card.identity(("strip tile", source))
            .cursor(if self.window.is_some() {
                Cursor::Grabbing
            } else {
                Cursor::Grab
            })
            .on_drag(move |point| Pointer::write().motion(source, point))
            .on_drag_end(move |released| source.end(released))
            .on_click(super::on_left(move || {
                if Pointer::read().suppress_click != Some(source) {
                    click(At::Window(window));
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
    };

    #[test]
    fn a_small_motion_clicks_but_returning_after_a_drag_does_not() {
        let mut pointer = Pointer::default();
        pointer.motion(SOURCE, Point::default());
        pointer.motion(SOURCE, Point { x: 3.0, y: 2.0 });
        assert_eq!(pointer.finish(SOURCE, true), None);
        assert_eq!(pointer.suppress_click, None);

        pointer.motion(SOURCE, Point::default());
        pointer.motion(SOURCE, Point { x: 0.0, y: 130.0 });
        pointer.hover(SOURCE.session, 301, true);
        pointer.hover(SOURCE.session, 301, false);
        pointer.motion(SOURCE, Point::default());
        pointer.hover(SOURCE.session, SOURCE.workspace, true);
        assert_eq!(pointer.finish(SOURCE, true), None);
        assert_eq!(pointer.suppress_click, Some(SOURCE));
        pointer.motion(SOURCE, Point::default());
        assert_eq!(pointer.suppress_click, None);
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
        assert!(SOURCE.valid(&snapshot, 301));
        assert!(!SOURCE.valid(&snapshot, 103));
        assert!(!SOURCE.valid(&snapshot, 4));
        snapshot.stream = None;
        assert!(!SOURCE.valid(&snapshot, 301));
        snapshot.stream = Some(Stream::Niri(9));
        assert!(!SOURCE.valid(&snapshot, 301));
        snapshot.stream = Some(SOURCE.session.stream);
        snapshot.windows[0].workspace_id = Some(301);
        assert!(!SOURCE.valid(&snapshot, 301));
        snapshot.windows.remove(0);
        assert!(!SOURCE.valid(&snapshot, 301));
    }

    #[test]
    fn scroll_cancels_the_capture_even_if_old_hover_is_replayed() {
        let mut pointer = Pointer::default();
        pointer.motion(SOURCE, Point::default());
        pointer.motion(SOURCE, Point { x: 0.0, y: 130.0 });
        pointer.hover(SOURCE.session, 301, true);
        pointer.cancel_scroll(SOURCE.session);
        assert_eq!(pointer.drag.unwrap().target, None);
        pointer.hover(SOURCE.session, 301, true);
        assert_eq!(pointer.finish(SOURCE, true), None);
        assert_eq!(pointer.suppress_click, Some(SOURCE));

        pointer.motion(SOURCE, Point::default());
        pointer.motion(SOURCE, Point { x: 0.0, y: 130.0 });
        pointer.hover(
            Session {
                layout: 2,
                ..SOURCE.session
            },
            301,
            true,
        );
        assert_eq!(pointer.drag.unwrap().target, None);
        pointer.hover(SOURCE.session, 404, true);
        assert_eq!(pointer.finish(SOURCE, true), Some(404));
    }

    #[test]
    fn only_the_active_umbriel_tile_can_start_a_drag() {
        assert!(Stream::Umbriel(Some(712)).allows(712));
        assert!(!Stream::Umbriel(Some(808)).allows(712));
        assert!(!Stream::Umbriel(None).allows(712));
        assert!(Stream::Niri(8).allows(712));
    }

    #[test]
    fn only_a_release_over_another_row_commits_once() {
        let mut pointer = Pointer::default();
        for (released, inside, expected) in [
            (false, true, None),
            (true, false, None),
            (true, true, Some(301)),
        ] {
            pointer.motion(SOURCE, Point::default());
            pointer.motion(SOURCE, Point { x: 2.0, y: 129.0 });
            pointer.hover(SOURCE.session, 301, true);
            pointer.hover(
                Session {
                    visit: 99,
                    ..SOURCE.session
                },
                404,
                true,
            );
            if !inside {
                pointer.hover(SOURCE.session, 301, false);
            }
            assert_eq!(pointer.finish(SOURCE, released), expected);
            assert_eq!(pointer.finish(SOURCE, released), None);
        }
    }
}
