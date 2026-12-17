use std::collections::HashMap;
use std::path::PathBuf;

use crate::{Button, Cursor, Scroll};

use super::Target;
use super::target::{DragEndHandler, HoldHandler, HoverHandler};

/*
 * a target across frames: its key and, among the targets of the frame that share it, its order.
 * A position in the list would point at another target once widgets before it come or go
 */
type Id = (u64, u32);
type Dragged = (Id, Option<DragEndHandler>);

struct ClickDrag {
    id: Id,
    x: f32,
    y: f32,
    handlers: super::ClickDrag,
}

struct FilePress {
    serial: u32,
    x: f32,
    y: f32,
    path: std::rc::Rc<PathBuf>,
}

#[derive(Default)]
pub struct Pointer {
    // the hit areas of the last drawn frame, and the id of each
    targets: Vec<Target>,
    ids: Vec<Id>,

    // scratch map reused across set_targets() calls to avoid per-frame HashMap allocs
    seen: HashMap<u64, u32>,

    x: f32,
    y: f32,

    // whether the pointer is over the window, and not left it since
    inside: bool,

    // the handler is the one the target had when last seen, so a target that turned inert or
    // went away still hears the pointer leave
    hovered: Vec<(Id, HoverHandler)>,
    pressed: Option<Id>,
    file_press: Option<FilePress>,
    dragged: Option<Dragged>,
    click_drag: Option<ClickDrag>,

    // the target a press is held on, with the handler it was told by, which a redraw may not have
    held: Option<(Id, HoldHandler)>,
}

impl Pointer {
    // the hit areas of a new frame replace the last frame's
    pub fn set_targets(&mut self, targets: Vec<Target>) {
        self.seen.clear();
        self.ids.clear();
        self.ids.reserve(targets.len());

        for target in &targets {
            let order = self.seen.entry(target.key).or_default();
            self.ids.push((target.key, *order));
            *order += 1;
        }
        self.targets = targets;

        if self.pressed.is_some_and(|id| {
            self.index(id).is_none_or(|index| {
                let target = &self.targets[index];
                target.inert || target.handlers.click.is_none()
            })
        }) {
            self.pressed = None;
        }

        if let Some(press) = &self.file_press
            && self
                .pressed_index()
                .and_then(|i| self.targets[i].handlers.drag_file.as_ref())
                != Some(&press.path)
        {
            self.file_press = None;
            self.pressed = None;
        }

        // Losing eligibility cancels a capture permanently, even if the same target returns.
        if self.held.as_ref().is_some_and(|(id, _)| {
            self.index(*id)
                .is_none_or(|index| self.targets[index].handlers.hold.is_none())
        }) {
            self.stop_hold();
        }

        if let Some(capture) = &self.click_drag
            && (self.pressed != Some(capture.id)
                || self
                    .pressed_index()
                    .is_none_or(|i| self.targets[i].handlers.click_drag.is_none()))
        {
            self.stop_drag(false);
        }

        // End an invalidated drag using its captured completion handler, while still pressed.
        if self.dragged.as_ref().is_some_and(|(id, _)| {
            self.index(*id)
                .is_none_or(|index| self.targets[index].handlers.drag.is_none())
        }) {
            self.stop_drag(false);
        }

        // the new frame's handler for each hovered target still there that has one
        for (id, handler) in &mut self.hovered {
            if let Some(new) = self
                .ids
                .iter()
                .position(|other| other == id)
                .and_then(|index| self.targets[index].handlers.hover.clone())
            {
                *handler = new;
            }
        }
    }

    // where the caret of the text input `id` was drawn, in the window: left, top, width, height
    pub fn caret(&self, id: &str) -> Option<(f32, f32, f32, f32)> {
        self.targets
            .iter()
            .find(|target| target.caret.is_some_and(|caret| caret.id == id))
            .and_then(Target::caret_in_window)
    }

    // the last frame's targets, in the order they were collected
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    // the target a press began on and the release has not come for
    pub fn pressed_index(&self) -> Option<usize> {
        self.pressed.and_then(|id| self.index(id))
    }

    // where the pointer last was in the window, and whether it is over the window
    pub fn position(&self) -> (f32, f32, bool) {
        (self.x, self.y, self.inside)
    }

    // the innermost target at a spot that a press would reach: one that takes a click, or a drag
    // (a slider's bar takes only a drag, and a click on a parent behind it does not cover it)
    pub fn pressed_at(&self, x: f32, y: f32) -> Option<usize> {
        self.find_topmost_at(x, y, |target| {
            target.inert || target.handlers.click.is_some() || target.handlers.drag.is_some()
        })
    }

    // where in the last frame an id is, if it still is
    fn index(&self, id: Id) -> Option<usize> {
        self.ids.iter().position(|other| *other == id)
    }

    // the look under a pointer that is over the window, for after a redraw changed what is there
    pub fn cursor_inside(&self) -> Option<Cursor> {
        self.inside.then(|| self.cursor())
    }

    // the innermost target under the pointer that has the handler asked for
    fn find_topmost(&self, has_handler: fn(&Target) -> bool) -> Option<usize> {
        self.find_topmost_at(self.x, self.y, has_handler)
    }

    fn find_topmost_at(&self, x: f32, y: f32, has_handler: fn(&Target) -> bool) -> Option<usize> {
        let mut topmost = None;

        // children are collected after their parents, so the last match is the innermost
        for (index, target) in self.targets.iter().enumerate() {
            if target.contains(x, y) && has_handler(target) {
                topmost = Some(index);
            }
        }

        topmost
    }

    // hover

    pub fn move_to(&mut self, x: f32, y: f32) -> bool {
        self.x = x;
        self.y = y;
        self.inside = true;

        // a press held on a target ends where the pointer leaves it
        if let Some((id, _)) = &self.held
            && !self
                .index(*id)
                .is_some_and(|index| self.targets[index].contains(x, y))
        {
            self.stop_hold();
        }

        let mut inside = Vec::new();

        for (index, target) in self.targets.iter().enumerate() {
            if let Some(hover) = &target.handlers.hover
                && target.contains(x, y)
            {
                inside.push((self.ids[index], hover.clone()));
            }
        }

        self.update_hovered(inside)
    }

    pub fn leave(&mut self) -> bool {
        // a button let go outside the window is not a click
        self.pressed = None;
        self.inside = false;
        self.file_press = None;

        // the release will not reach this window, so the drag and the hold end here, unreleased
        self.stop_drag(false);
        self.stop_hold();

        self.update_hovered(Vec::new())
    }

    // tells the targets the pointer entered or left, and returns whether any were told
    fn update_hovered(&mut self, inside: Vec<(Id, HoverHandler)>) -> bool {
        let mut changed = false;

        for (id, hover) in &self.hovered {
            if !inside.iter().any(|(other, _)| other == id) {
                hover(false);

                changed = true;
            }
        }

        for (id, hover) in &inside {
            if !self.hovered.iter().any(|(other, _)| other == id) {
                hover(true);

                changed = true;
            }
        }

        self.hovered = inside;

        changed
    }

    // motion

    // tells the innermost target under the pointer where the pointer is on it
    pub fn report_motion(&self) -> bool {
        let Some(index) = self.find_topmost(|target| target.handlers.motion.is_some()) else {
            return false;
        };

        let target = &self.targets[index];

        let Some(motion) = &target.handlers.motion else {
            return false;
        };

        let point = target.point(self.x, self.y);

        motion(point);

        true
    }

    // the look asked for by the innermost target under the pointer
    pub fn cursor(&self) -> Cursor {
        let Some(index) = self.find_topmost(|target| target.handlers.cursor.is_some()) else {
            return Cursor::Default;
        };

        self.targets[index]
            .handlers
            .cursor
            .unwrap_or(Cursor::Default)
    }

    // click

    pub fn press(&mut self) {
        // Until the left grab ends, another button cannot replace its click owner.
        if self.click_drag.is_some() {
            return;
        }
        self.file_press = None;
        self.pressed = self
            .find_topmost(|target| target.inert || target.handlers.click.is_some())
            .filter(|&index| !self.targets[index].inert)
            .map(|index| self.ids[index]);
    }

    // a click only counts when the button is let go over the widget it was pressed on
    pub fn release(&mut self, button: Button) -> bool {
        if self.click_drag.is_some() && button != Button::Left {
            return false;
        }
        self.file_press = None;
        let Some(pressed) = self.pressed.take() else {
            return false;
        };

        let released = self.find_topmost(|target| target.inert || target.handlers.click.is_some());

        // a redraw since the press may have removed this target
        let Some(index) = self.index(pressed) else {
            return false;
        };

        if released != Some(index) {
            return false;
        }

        let Some(click) = &self.targets[index].handlers.click else {
            return false;
        };

        click(button);

        true
    }

    // Native transfers use the serial of the button grab, never a keyboard or enter serial.
    pub(crate) fn arm_file(&mut self, serial: u32) -> bool {
        let Some(path) = self
            .pressed_index()
            .and_then(|i| self.targets[i].handlers.drag_file.clone())
        else {
            return false;
        };
        self.file_press = Some(FilePress {
            serial,
            x: self.x,
            y: self.y,
            path,
        });
        true
    }

    pub(crate) fn take_file_drag(&mut self) -> Option<(u32, std::rc::Rc<PathBuf>)> {
        let press = self.file_press.as_ref()?;
        if (self.x - press.x).hypot(self.y - press.y) < 6.0 {
            return None;
        }
        let press = self.file_press.take()?;
        self.pressed = None;
        self.stop_hold();
        Some((press.serial, press.path))
    }

    // drag

    pub fn start_drag(&mut self) -> bool {
        if let Some(index) = self.pressed_index()
            && self.pressed_at(self.x, self.y) == Some(index)
            && let Some(handlers) = self.targets[index].handlers.click_drag.clone()
        {
            (handlers.start)();
            self.click_drag = Some(ClickDrag {
                id: self.ids[index],
                x: self.x,
                y: self.y,
                handlers,
            });
            return true;
        }
        self.dragged = self
            .find_topmost(|target| target.handlers.drag.is_some())
            .map(|index| {
                let id = self.ids[index];
                let drag_end = self.targets[index].handlers.drag_end.clone();

                (id, drag_end)
            });

        self.drag()
    }

    // the drag is over: `released` when the button came up over the window, false when the pointer
    // left it or the target went away, so the button is still down
    pub fn stop_drag(&mut self, released: bool) -> bool {
        if let Some(capture) = self.click_drag.take() {
            let consumed = (capture.handlers.end)(released);
            if (!released || consumed) && self.pressed == Some(capture.id) {
                self.pressed = None;
            }
            return true;
        }
        let Some((id, captured_end)) = self.dragged.take() else {
            return false;
        };

        let handler = self
            .index(id)
            .and_then(|index| self.targets[index].handlers.drag_end.clone())
            .or(captured_end);

        if let Some(end) = handler {
            end(released);
        }

        true
    }

    // keeps reporting to the target pressed on, even after the pointer leaves it
    pub fn drag(&self) -> bool {
        if let Some(capture) = &self.click_drag {
            (capture.handlers.motion)(self.x - capture.x, self.y - capture.y);
            return true;
        }
        let Some((id, _)) = self.dragged else {
            return false;
        };

        // a redraw since the press may have removed this target
        let Some(target) = self.index(id).map(|index| &self.targets[index]) else {
            return false;
        };

        let Some(drag) = &target.handlers.drag else {
            return false;
        };

        let point = target.point(self.x, self.y);

        drag(point);

        true
    }

    // hold

    // tells the innermost target under the pointer with a hold handler that a press is on it
    pub fn start_hold(&mut self) -> bool {
        self.stop_hold();

        let Some(index) = self.find_topmost(|target| target.handlers.hold.is_some()) else {
            return false;
        };

        let Some(hold) = self.targets[index].handlers.hold.clone() else {
            return false;
        };

        hold(true);
        self.held = Some((self.ids[index], hold));

        true
    }

    // tells the target held that the press is over; false when none was held
    pub fn stop_hold(&mut self) -> bool {
        let Some((_, hold)) = self.held.take() else {
            return false;
        };

        hold(false);

        true
    }

    // scroll

    pub fn scroll(&self, scroll: Scroll) -> bool {
        let Some(topmost) = self.find_topmost(|target| target.handlers.scroll.is_some()) else {
            return false;
        };

        let Some(handler) = &self.targets[topmost].handlers.scroll else {
            return false;
        };

        handler(scroll);

        true
    }

    // drop

    // whether files let go at this spot would be taken; the offer's position is in window space
    pub fn accepts_drop(&self, x: f32, y: f32) -> bool {
        self.drop_target(x, y).is_some()
    }

    pub(crate) fn drop_target(&self, x: f32, y: f32) -> Option<Id> {
        self.find_topmost_at(x, y, |target| target.handlers.drop.is_some())
            .map(|index| self.ids[index])
    }

    // returns whether a handler ran
    pub fn drop_files(&self, x: f32, y: f32, files: Vec<PathBuf>) -> bool {
        let Some(index) = self.find_topmost_at(x, y, |target| target.handlers.drop.is_some())
        else {
            return false;
        };

        let Some(drop) = &self.targets[index].handlers.drop else {
            return false;
        };

        drop(files);

        true
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use crate::graphics::Area;
    use crate::input::target::Handlers;

    #[test]
    fn click_drag_preserves_taps_and_child_clicks_and_can_consume_a_reversal() {
        use std::cell::Cell;
        let delta = Rc::new(Cell::new(0.0));
        let moved = delta.clone();
        let consumed = Rc::new(Cell::new(false));
        let drag = consumed.clone();
        let end = consumed.clone();
        let click = Handlers {
            click: Some(Rc::new(|_| {})),
            ..Handlers::default()
        };
        let body = Handlers {
            click_drag: Some(super::super::ClickDrag {
                start: Rc::new(|| {}),
                motion: Rc::new(move |_, y| {
                    moved.set(y);
                    drag.set(true);
                }),
                end: Rc::new(move |_| end.get()),
            }),
            ..click.clone()
        };
        let mut pointer = Pointer::default();
        let area = Area::new(0., 0., 50., 30.);
        pointer.set_targets(vec![
            Target::new(area, body.clone()),
            Target::new(area, click),
        ]);
        pointer.move_to(10., 10.);
        pointer.press();
        assert!(!pointer.start_drag());
        assert!(pointer.release(Button::Left));
        pointer.set_targets(vec![Target::new(area, body.clone())]);
        pointer.press();
        assert!(pointer.start_drag());
        pointer.stop_drag(true);
        assert!(pointer.release(Button::Left));
        pointer.press();
        assert!(pointer.start_drag());
        pointer.set_targets(vec![Target::new(Area::new(0., 5., 50., 40.), body)]);
        pointer.move_to(10., 82.);
        assert!(pointer.drag());
        assert_eq!(delta.get(), 72.0);
        pointer.move_to(10., 10.);
        pointer.drag();
        pointer.stop_drag(true);
        assert!(!pointer.release(Button::Left));
    }

    #[test]
    fn secondary_buttons_cannot_steal_a_left_click_drag() {
        for secondary_first in [false, true] {
            for consumed in [false, true] {
                let mut pointer = Pointer::default();
                let click = Handlers {
                    click: Some(Rc::new(|_| {})),
                    ..Handlers::default()
                };
                let body = Handlers {
                    click_drag: Some(super::super::ClickDrag {
                        start: Rc::new(|| {}),
                        motion: Rc::new(|_, _| {}),
                        end: Rc::new(move |released| {
                            assert!(released);
                            consumed
                        }),
                    }),
                    ..click.clone()
                };
                pointer.set_targets(vec![
                    Target::new(Area::new(0., 0., 50., 30.), body),
                    Target::new(Area::new(0., 50., 50., 30.), click),
                ]);
                pointer.move_to(10., 10.);
                pointer.press();
                assert!(pointer.start_drag());
                pointer.move_to(10., 60.);
                pointer.press(); // right button over a different target
                assert_eq!(pointer.pressed_index(), Some(0));
                if secondary_first {
                    assert!(!pointer.release(Button::Right));
                    assert_eq!(pointer.pressed_index(), Some(0));
                }
                if !consumed {
                    pointer.move_to(10., 10.);
                }
                assert!(pointer.stop_drag(true));
                assert_eq!(pointer.release(Button::Left), !consumed);
                if !secondary_first {
                    assert!(!pointer.release(Button::Right));
                }
                pointer.press();
                assert!(pointer.release(Button::Right));
            }
        }
    }

    #[test]
    fn a_delayed_drop_cannot_switch_targets() {
        let target = |key| {
            let mut target = Target::new(
                Area::new(0., 0., 50., 50.),
                Handlers {
                    drop: Some(Rc::new(|_| {})),
                    ..Handlers::default()
                },
            );
            target.key = key;
            target
        };
        let mut p = Pointer::default();
        p.set_targets(vec![target(1)]);
        let original = p.drop_target(10., 10.).unwrap();
        p.set_targets(vec![target(1)]);
        assert_eq!(p.drop_target(10., 10.), Some(original));
        p.set_targets(vec![target(2)]);
        assert_ne!(p.drop_target(10., 10.), Some(original));
    }

    #[test]
    fn file_motion_consumes_only_the_original_press_once() {
        let area = Area::new(0.0, 0.0, 100.0, 100.0);
        let row = |path: &str| {
            Target::new(
                area,
                Handlers {
                    click: Some(Rc::new(|_| {})),
                    drag_file: Some(Rc::new(PathBuf::from(path))),
                    ..Handlers::default()
                },
            )
        };
        let mut p = Pointer::default();
        p.set_targets(vec![row("/a")]);
        p.move_to(2., 2.);
        p.press();
        assert!(p.arm_file(5));
        p.move_to(4., 4.);
        assert!(p.take_file_drag().is_none());
        assert!(p.release(Button::Left));
        p.press();
        assert!(p.arm_file(7));
        p.set_targets(vec![row("/a")]);
        p.move_to(20., 20.);
        assert_eq!(p.take_file_drag(), Some((7, Rc::new(PathBuf::from("/a")))));
        assert!(p.take_file_drag().is_none());
        assert!(!p.release(Button::Left));
        p.press();
        assert!(p.arm_file(8));
        p.set_targets(vec![row("/b")]);
        p.move_to(40., 40.);
        assert!(p.take_file_drag().is_none());
        p.press();
        assert!(p.arm_file(9));
        p.leave();
        p.move_to(10., 10.);
        assert!(p.take_file_drag().is_none());
    }

    // a bar that takes only a drag, in a parent that takes a click: `kanade ui press` reaches the
    // bar, since a real press drags it, and not what lies over it
    #[test]
    fn a_drag_only_target_is_reached_by_a_press() {
        let click = Handlers {
            click: Some(Rc::new(|_| {})),
            ..Handlers::default()
        };
        let drag = Handlers {
            drag: Some(Rc::new(|_| {})),
            ..Handlers::default()
        };

        let mut pointer = Pointer::default();

        pointer.set_targets(vec![
            Target::new(Area::new(0.0, 0.0, 100.0, 100.0), click.clone()),
            Target::new(Area::new(10.0, 10.0, 50.0, 10.0), drag),
            Target::new(Area::new(10.0, 50.0, 50.0, 10.0), Handlers::default()),
            Target::new(Area::new(30.0, 10.0, 10.0, 10.0), click),
        ]);

        // the bar's left part; the parent's click is behind it
        assert_eq!(pointer.pressed_at(15.0, 15.0), Some(1));

        // a click-taking target over the bar covers it
        assert_eq!(pointer.pressed_at(35.0, 15.0), Some(3));

        // no handler of a press: the parent
        assert_eq!(pointer.pressed_at(15.0, 55.0), Some(0));
        assert_eq!(pointer.pressed_at(200.0, 200.0), None);
    }
}
