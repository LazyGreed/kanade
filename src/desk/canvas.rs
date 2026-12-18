//! Edit controls stay outside the face stack so even a covered grip can be reached.
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::Mutex;
use std::{fs, thread};

use super::*;
use crate::atomic::{self, Mode};
use kanade_runtime::MutexExt;

// Keep hidden faces in their relative order when another face moves layers.
const ORDER: [&str; 9] = [
    "plugin-1",
    "plugin-2",
    "plugin-3",
    "clock",
    "resources",
    "weather",
    "agenda",
    "notes",
    "media",
];
type Preferences = BTreeMap<String, (bool, Vec<String>)>;
type Selection = BTreeSet<&'static str>;

#[derive(Default)]
struct Canvas {
    prefs: Preferences,
    selection: BTreeMap<String, Selection>,
}

impl Service for Canvas {
    const LISTENS: bool = true;
    fn new() -> Self {
        Self::default()
    }
    fn listen() {
        refresh(None);
    }
}

#[derive(Clone, Copy)]
enum Action {
    Toggle(&'static str),
    Clear,
    Undo,
    Grid,
    Front,
    Back,
}

fn reorder(order: &mut Vec<String>, selected: &Selection, front: bool) {
    order.retain(|name| ORDER.contains(&name.as_str()));
    for face in ORDER {
        if !order.iter().any(|n| n == face) {
            order.push(face.into());
        }
    }
    order.sort_by_key(|name| selected.contains(name.as_str()) == front);
}

#[derive(Clone, Copy)]
enum PersistAction {
    Grid,
    Front,
    Back,
}

// Serialize the read-modify-write with startup and changes from other outputs.
fn refresh(change: Option<(String, PersistAction, Selection)>) {
    static FILE: Mutex<()> = Mutex::new(());
    let _guard = FILE.locked();
    let home = std::env::var("HOME").ok();
    let Some(dir) = config::base("XDG_STATE_HOME", ".local/state", home.as_deref()) else {
        return;
    };
    let path = dir.join("kanade/desk-canvas.json");
    let update = || -> io::Result<Preferences> {
        let mut prefs: Preferences = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => Preferences::new(),
            Err(err) => return Err(err),
        };
        if let Some((name, action, selected)) = change {
            let (grid, order) = prefs.entry(name).or_default();
            match action {
                PersistAction::Grid => *grid = !*grid,
                PersistAction::Front => reorder(order, &selected, true),
                PersistAction::Back => reorder(order, &selected, false),
            }
            atomic::write(&path, &serde_json::to_vec(&prefs)?, Mode::Private)?;
        }
        Ok(prefs)
    };
    match update() {
        Ok(prefs) => Canvas::write().prefs = prefs,
        Err(err) => eprintln!(
            "kanade: cannot update Desk canvas {}: {err}",
            path.display()
        ),
    }
}

#[derive(Clone, Default)]
pub(super) struct Editor {
    visible: Vec<&'static str>,
    selected: Selection,
    order: Vec<String>,
    pub grid: bool,
}

impl Editor {
    pub fn new(monitor: &str, edit: bool, visible: Vec<&'static str>) -> Self {
        let state = Canvas::read();
        let (grid, order) = state.prefs.get(monitor).cloned().unwrap_or_default();
        let mut selected = state.selection.get(monitor).cloned().unwrap_or_default();
        selected.retain(|face| edit && visible.contains(face));
        Self {
            visible,
            selected,
            order,
            grid: edit && grid,
        }
    }

    pub fn layer(&self, face: &str) -> usize {
        self.order
            .iter()
            .position(|s| s == face)
            .map_or(0, |i| i + 1)
    }
    pub fn contains(&self, face: &str) -> bool {
        self.selected.contains(face)
    }

    pub fn single(&self) -> Option<&'static str> {
        if self.selected.len() == 1 {
            self.selected.first().copied()
        } else {
            None
        }
    }

    fn act(&self, monitor: &str, action: Action) {
        if place::dragging(monitor) {
            return;
        }
        let name = monitor.to_owned();
        match action {
            Action::Toggle(face) => {
                let mut canvas = Canvas::write();
                let set = canvas.selection.entry(name).or_default();
                set.retain(|f| self.visible.contains(f));
                if !set.remove(face) {
                    set.insert(face);
                }
            }
            Action::Undo => place::undo(monitor),
            Action::Clear => {
                Canvas::write().selection.remove(monitor);
            }
            Action::Front | Action::Back if self.selected.is_empty() => {}
            Action::Grid => {
                let selected = self.selected.clone();
                thread::spawn(move || refresh(Some((name, PersistAction::Grid, selected))));
            }
            Action::Front => {
                let selected = self.selected.clone();
                thread::spawn(move || refresh(Some((name, PersistAction::Front, selected))));
            }
            Action::Back => {
                let selected = self.selected.clone();
                thread::spawn(move || refresh(Some((name, PersistAction::Back, selected))));
            }
        }
    }

    pub fn key(&self, monitor: &str, key: Key) -> bool {
        let action = match key {
            Key::Character(n @ '1'..='9') => {
                let Some(&face) = self.visible.get((n as u8 - b'1') as usize) else {
                    return false;
                };
                Action::Toggle(face)
            }
            Key::Character('g') => Action::Grid,
            Key::Character('z') => Action::Undo,
            Key::PageUp => Action::Front,
            Key::PageDown => Action::Back,
            Key::Escape => Action::Clear,
            _ => return false,
        };
        self.act(monitor, action);
        true
    }

    pub fn controls(
        &self,
        monitor: &str,
        output: (f32, f32),
        layers: &mut Vec<Box<dyn Widget>>,
        areas: &mut Vec<InputArea>,
    ) {
        let buttons: Vec<_> = self
            .visible
            .iter()
            .enumerate()
            .map(|(i, &face)| {
                (
                    format!("{} {face}", i + 1),
                    Action::Toggle(face),
                    self.contains(face),
                )
            })
            .chain([
                ("Front".into(), Action::Front, false),
                ("Back".into(), Action::Back, false),
                ("Clear".into(), Action::Clear, false),
                ("Undo".into(), Action::Undo, false),
                (
                    if self.grid { "Grid on" } else { "Grid off" }.into(),
                    Action::Grid,
                    self.grid,
                ),
            ])
            .collect();
        let columns = ((output.0 / 108.0) as usize).clamp(1, buttons.len().max(1));
        let pitch = (output.0 / columns as f32).min(108.0);
        let rows = buttons.len().div_ceil(columns);
        let top = (output.1 - rows as f32 * 40.0 - 4.0).max(0.0);
        let roles = theme::island();
        let disabled_ink = roles.faded_secondary(roles.surface, DISABLED);
        for (i, (label, action, selected)) in buttons.into_iter().enumerate() {
            let rect = Rect {
                x: (output.0 - columns as f32 * pitch) / 2.0 + (i % columns) as f32 * pitch + 2.0,
                y: top + (i / columns) as f32 * 40.0,
                width: (pitch - 4.0).max(1.0),
                height: 36.0,
            };
            let disabled = match action {
                Action::Undo => !place::can_undo(monitor),
                Action::Clear | Action::Front | Action::Back => self.selected.is_empty(),
                _ => false,
            };
            let name = monitor.to_owned();
            let over = name.clone();
            let editor = self.clone();
            let (fill, ink) = if selected {
                (roles.primary, roles.on_primary)
            } else if disabled {
                (roles.surface, disabled_ink)
            } else {
                (roles.surface, roles.on_surface)
            };
            let title = label.clone();
            areas.push(view::input_area(rect));
            layers.push(Box::new(
                Rectangle::new()
                    .width(rect.width)
                    .height(rect.height)
                    .translate(rect.x, rect.y)
                    .radius(8.0)
                    .fill(fill)
                    .identity(("desk-edit", i))
                    .cursor(Cursor::Pointer)
                    .semantics(move || {
                        Semantics::new(Role::Button, title.clone())
                            .selected(selected)
                            .disabled(disabled)
                    })
                    .on_hover(move |inside| place::hover(&over, inside))
                    .on_click(move |button| {
                        if button == Button::Left && !disabled {
                            editor.act(&name, action)
                        }
                    })
                    .align_child(Center, Center)
                    .child(Text::new(label).size(14.0).color(ink).elide()),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_a_selection_preserves_both_internal_orders() {
        let mut order = Vec::new();
        let selected = Selection::from(["notes", "clock"]);
        reorder(&mut order, &selected, true);
        assert_eq!(&order[7..], ["clock", "notes"]);
        reorder(&mut order, &selected, false);
        assert_eq!(&order[..3], ["clock", "notes", "plugin-1"]);
        assert_eq!(order.len(), ORDER.len());
    }
}
