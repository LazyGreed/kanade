use super::*;
use crate::config::{Config, Kind, Setting};
use crate::look::ShellMode;
use crate::settings::path;
use toml::Value;

type Position = (&'static str, &'static str);

#[derive(Clone, Copy)]
struct Cell {
    to: Position,
    x: f32,
    y: f32,
}

impl Cell {
    fn size(self) -> (f32, f32) {
        if sideways(self.to) {
            (24.0, 44.0)
        } else {
            (48.0, 24.0)
        }
    }

    fn contains(self, x: f32, y: f32) -> bool {
        let (width, height) = self.size();
        (self.x..self.x + width).contains(&x) && (self.y..self.y + height).contains(&y)
    }
}

fn sideways((edge, _): Position) -> bool {
    matches!(edge, "left" | "right")
}

// Drawing and drop detection use the same rectangles. Side edges retain the last alignment.
fn cells(align: &'static str) -> [Cell; 8] {
    let at = |edge, along, x, y| Cell {
        to: (edge, along),
        x,
        y,
    };
    [
        at("top", "left", 6.0, 6.0),
        at("top", "center", 64.0, 6.0),
        at("top", "right", 122.0, 6.0),
        at("left", align, 6.0, 36.0),
        at("right", align, 146.0, 36.0),
        at("bottom", "left", 6.0, 86.0),
        at("bottom", "center", 64.0, 86.0),
        at("bottom", "right", 122.0, 86.0),
    ]
}

#[derive(Clone, Copy, PartialEq)]
struct Diagram {
    edge: &'static str,
    align: &'static str,
    from: Position,
    mode: ShellMode,
}

impl Diagram {
    fn read(config: &Config, edge: &'static Setting, align: &'static Setting) -> Self {
        let (Kind::Choice(_, e), Kind::Choice(_, a)) = (&edge.kind, &align.kind) else {
            unreachable!("placement uses two choices")
        };
        Self {
            edge: edge.key,
            align: align.key,
            from: ((e.get)(config), (a.get)(config)),
            mode: config.shell.mode,
        }
    }

    fn available(self, to: Position) -> bool {
        match self.edge {
            "shell.edge" => self.mode == ShellMode::Combined && !sideways(to),
            "island.edge" | "dock.edge" => self.mode == ShellMode::Separate,
            _ => false,
        }
    }

    fn target(self, x: f32, y: f32) -> Option<Position> {
        cells(self.from.1)
            .into_iter()
            .find(|cell| cell.contains(x, y) && self.available(cell.to))
            .map(|cell| cell.to)
    }

    fn changes(self, to: Position) -> Vec<(Vec<String>, Option<Value>)> {
        let mut changes = Vec::new();
        if self.available(to) {
            if to.0 != self.from.0 {
                changes.push((path(self.edge, None), Some(Value::String(to.0.into()))));
            }
            if !sideways(to) && to.1 != self.from.1 {
                changes.push((path(self.align, None), Some(Value::String(to.1.into()))));
            }
        }
        changes
    }
}

#[derive(Clone, Copy)]
pub(in crate::settings) struct Drag {
    diagram: Diagram,
    target: Option<Position>,
    cancelled: bool,
}

impl Drag {
    fn destination(self, current: Diagram, released: bool) -> Option<Position> {
        self.target.filter(|&to| {
            released && !self.cancelled && self.diagram == current && current.available(to)
        })
    }
}

pub(super) fn cancel() -> bool {
    let mut settings = Settings::write();
    let Some(drag) = &mut settings.placement_drag else {
        return false;
    };
    // Motion keeps arriving after Escape until the runtime releases capture.
    drag.cancelled = true;
    true
}

pub(super) fn position(
    settings: &Settings,
    edge: &'static Setting,
    align: &'static Setting,
    roles: &Palette,
) -> Rectangle {
    let diagram = Diagram::read(&settings.read, edge, align);
    let drag = settings
        .placement_drag
        .filter(|drag| drag.diagram == diagram && !drag.cancelled);
    let commit = move |to| {
        if Diagram::read(&Settings::read().read, edge, align) == diagram {
            let changes = diagram.changes(to);
            if !changes.is_empty() {
                change_all(changes);
            }
        }
    };
    let mut places: Vec<Box<dyn Widget>> = Vec::new();
    for cell in cells(diagram.from.1) {
        let to = cell.to;
        let here = to == diagram.from;
        let enabled = diagram.available(to);
        let target = drag.is_some_and(|drag| drag.target == Some(to));
        let thick = if here || target { 10.0 } else { 4.0 };
        let (width, height) = cell.size();
        let id = format!("place {} {} {}", edge.key, to.0, to.1);
        let bar = Rectangle::new()
            .width(if sideways(to) { thick } else { 34.0 })
            .height(if sideways(to) { 30.0 } else { thick })
            .fill(if target || (here && drag.is_none()) {
                roles.cobalt
            } else {
                roles.graphite
            });
        let control = Rectangle::new()
            .width(width)
            .height(height)
            .translate(cell.x, cell.y)
            .semantics(|| {
                Semantics::new(Role::Button, spot(to))
                    .selected(here)
                    .disabled(!enabled)
            })
            .align_child(Center, Center)
            .child(bar);
        let press = move || commit(to);
        if !enabled {
            places.push(Box::new(control.opacity(theme::DISABLED)));
        } else if here {
            // The generic button captures click motion for its press animation. Keep this target's drag instead.
            let token = ring::register(Stop::new(id.clone()).press(press));
            let handle = control
                .identity(id)
                .cursor(if drag.is_some() {
                    Cursor::Grabbing
                } else {
                    Cursor::Grab
                })
                .on_click(left(press))
                .on_drag(move |point| {
                    let mut settings = Settings::write();
                    let drag = settings.placement_drag.get_or_insert(Drag {
                        diagram,
                        target: None,
                        cancelled: false,
                    });
                    drag.target = diagram.target(cell.x + point.x, cell.y + point.y);
                })
                .on_drag_end(move |released| {
                    let drag = Settings::write().placement_drag.take();
                    if let Some(to) = drag.and_then(|drag| drag.destination(diagram, released)) {
                        commit(to);
                    }
                });
            places.push(outlined(handle, token, None, roles));
        } else {
            places.push(button(control, id, press, None, settings, roles));
        }
    }
    Rectangle::new()
        .width(176.0)
        .height(116.0)
        .fill(roles.inset)
        .border(1.0, roles.graphite)
        .child(Stack::new(places).width(Parent).height(Parent))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagram(edge: &'static str, align: &'static str, mode: ShellMode) -> Diagram {
        Diagram {
            edge,
            align,
            from: ("top", "left"),
            mode,
        }
    }

    #[test]
    fn keyboard_stops_follow_the_active_diagrams() {
        let roles = Palette::for_tone(crate::look::Tone::Dark);
        let mut settings = Settings::default();
        for mode in [ShellMode::Separate, ShellMode::Combined] {
            settings.read.shell.mode = mode;
            for (edge, align) in [
                ("shell.edge", "shell.align"),
                ("island.edge", "island.align"),
                ("dock.edge", "dock.align"),
            ] {
                ring::begin();
                let _ = position(
                    &settings,
                    crate::config::setting(edge).unwrap(),
                    crate::config::setting(align).unwrap(),
                    &roles,
                );
                let expected = match (mode, edge) {
                    (ShellMode::Combined, "shell.edge") => 6,
                    (ShellMode::Separate, "island.edge" | "dock.edge") => 8,
                    _ => 0,
                };
                assert_eq!(ring::stop_ids().len(), expected);
            }
        }
    }

    #[test]
    fn one_drop_pairs_edge_and_alignment_but_side_edges_keep_alignment() {
        for (edge, align) in [("island.edge", "island.align"), ("dock.edge", "dock.align")] {
            let d = diagram(edge, align, ShellMode::Separate);
            assert_eq!(
                d.changes(d.target(150.0, 96.0).unwrap()),
                vec![
                    (path(edge, None), Some(Value::from("bottom"))),
                    (path(align, None), Some(Value::from("right"))),
                ]
            );
            assert_eq!(
                d.changes(d.target(156.0, 50.0).unwrap()),
                vec![(path(edge, None), Some(Value::from("right")))]
            );
            assert!(d.changes(d.from).is_empty());
            assert!(
                Diagram {
                    mode: ShellMode::Combined,
                    ..d
                }
                .target(150.0, 96.0)
                .is_none()
            );
        }
    }

    #[test]
    fn combined_rejects_sides_empty_space_and_cancelled_or_stale_drops() {
        let d = diagram("shell.edge", "shell.align", ShellMode::Combined);
        for (x, y) in [(10.0, 60.0), (150.0, 60.0), (80.0, 50.0), (-1.0, 6.0)] {
            assert_eq!(d.target(x, y), None);
        }
        let drag = Drag {
            diagram: d,
            target: d.target(80.0, 100.0),
            cancelled: false,
        };
        assert_eq!(drag.destination(d, true), Some(("bottom", "center")));
        assert_eq!(drag.destination(d, false), None);
        assert_eq!(
            drag.destination(
                Diagram {
                    mode: ShellMode::Separate,
                    ..d
                },
                true
            ),
            None
        );
        assert_eq!(
            Drag {
                cancelled: true,
                ..drag
            }
            .destination(d, true),
            None
        );
    }
}
