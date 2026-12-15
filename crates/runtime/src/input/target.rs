use std::path::PathBuf;
use std::rc::Rc;

use crate::graphics::{Area, Transform};
use crate::ui::Semantics;
use crate::{Button, Cursor, Key, Point, Scroll};

use super::ime::Caret;

/*
 * shared, so the hit areas kept after a redraw
 * still work once the widget tree they came from is dropped
 */
pub type ClickHandler = Rc<dyn Fn(Button)>;
pub type HoverHandler = Rc<dyn Fn(bool)>;
pub type ScrollHandler = Rc<dyn Fn(Scroll)>;
pub type KeyHandler = Rc<dyn Fn(Key)>;
// a drawn window can receive keys through its current handler and owns the keyboard
pub type ReadyHandler = Rc<dyn Fn()>;
// the keyboard focus left the window, for what only stands while it is there
pub type LostHandler = Rc<dyn Fn()>;
pub type PointHandler = Rc<dyn Fn(Point)>;
pub type DragEndHandler = Rc<dyn Fn(bool)>;
pub type DropHandler = Rc<dyn Fn(Vec<PathBuf>)>;
pub type HoldHandler = Rc<dyn Fn(bool)>;

#[derive(Clone)]
pub struct ClickDrag {
    pub start: Rc<dyn Fn()>,
    pub motion: Rc<dyn Fn(f32, f32)>,
    pub end: Rc<dyn Fn(bool) -> bool>,
}

#[derive(Clone, Default)]
pub struct Handlers {
    pub click: Option<ClickHandler>,
    pub hover: Option<HoverHandler>,
    pub scroll: Option<ScrollHandler>,
    pub drag: Option<PointHandler>,
    pub click_drag: Option<ClickDrag>,
    pub drag_end: Option<DragEndHandler>,
    pub motion: Option<PointHandler>,
    pub drop: Option<DropHandler>,
    pub drag_file: Option<Rc<PathBuf>>,
    pub hold: Option<HoldHandler>,

    // not a handler, but it belongs to the same spot the pointer is over
    pub cursor: Option<Cursor>,
}

// where a widget was drawn, and what it does when the pointer uses that spot
pub struct Target {
    pub area: Area,
    // Clipping changes the visible area, never the origin of a drag.
    origin: (f32, f32),
    // A rotated clip cannot be expressed by narrowing an upright local area.
    rotated_clips: Vec<(Area, Transform)>,
    pub handlers: Handlers,
    pub(crate) inert: bool,

    // turns a window position into the area's own space, undoing rotated, scaled or moved parents
    pub inverse: Transform,

    /*
     * what names it across frames: the places of its widget and its parents among their siblings,
     * so it stays the same target when the widgets before it come or go inside a container of
     * their own, as one form gives way to another, and not when a sibling is added or removed
     * before its container: a container that varies keeps a fixed place (see `nest`)
     */
    pub key: u64,

    // a text input's caret, for its input method; the area above is where it sits
    pub caret: Option<Caret>,

    // what the target is, for `kanade ui`; none for the targets no view said anything of
    pub semantics: Option<Semantics>,

    // one past the last target collected inside this one, set where there are semantics, so a node
    // finds its parent: the targets from the next one to here are in it
    pub end: usize,

    // named by what it is (see `anchor`), so the places above it no longer change its key
    anchored: bool,
}

impl Target {
    pub fn new(area: Area, handlers: Handlers) -> Self {
        Self {
            area,
            origin: (area.x, area.y),
            rotated_clips: Vec::new(),
            handlers,
            inert: false,
            inverse: Transform::IDENTITY,
            key: 0,
            caret: None,
            semantics: None,
            end: 0,
            anchored: false,
        }
    }

    pub(crate) fn make_inert(&mut self) {
        self.inert = true;
        self.handlers = Handlers::default();
        if let Some(semantics) = &mut self.semantics {
            semantics.disabled = true;
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        let (local_x, local_y) = self.inverse.map(x, y);

        self.area.contains(local_x, local_y)
            && self.rotated_clips.iter().all(|(area, into_clip)| {
                let (x, y) = into_clip.map(local_x, local_y);
                area.contains(x, y)
            })
    }

    // the caret's box in the window, where parents have moved, scaled or turned it
    pub fn caret_in_window(&self) -> Option<(f32, f32, f32, f32)> {
        self.in_window(self.caret?.area)
    }

    // the target's own area in the window
    pub fn bounds_in_window(&self) -> Option<(f32, f32, f32, f32)> {
        let into_window = self.inverse.invert()?;
        let mut visible = Self::bounds(self.area, into_window);
        for &(area, into_clip) in &self.rotated_clips {
            visible = visible.intersect(Self::bounds(
                area,
                into_clip.invert()?.post_concat(into_window),
            ));
        }
        Some((visible.x, visible.y, visible.width, visible.height))
    }

    // a box of the target's space as the smallest upright box around it in the window
    fn in_window(&self, area: Area) -> Option<(f32, f32, f32, f32)> {
        let bounds = Self::bounds(area, self.inverse.invert()?);
        Some((bounds.x, bounds.y, bounds.width, bounds.height))
    }

    fn bounds(area: Area, into_window: Transform) -> Area {
        let Area {
            x,
            y,
            width,
            height,
        } = area;

        let corners = [
            into_window.map(x, y),
            into_window.map(x + width, y),
            into_window.map(x, y + height),
            into_window.map(x + width, y + height),
        ];

        let left = corners
            .iter()
            .map(|corner| corner.0)
            .fold(f32::MAX, f32::min);
        let top = corners
            .iter()
            .map(|corner| corner.1)
            .fold(f32::MAX, f32::min);
        let right = corners
            .iter()
            .map(|corner| corner.0)
            .fold(f32::MIN, f32::max);
        let bottom = corners
            .iter()
            .map(|corner| corner.1)
            .fold(f32::MIN, f32::max);

        Area::new(left, top, right - left, bottom - top)
    }

    // the position measured from the area's top-left corner
    pub fn point(&self, x: f32, y: f32) -> Point {
        let (local_x, local_y) = self.inverse.map(x, y);

        Point {
            x: local_x - self.origin.0,
            y: local_y - self.origin.1,
        }
    }
}

// the targets a parent's child at `place` collected are named by that place too
pub fn nest(targets: &mut [Target], place: usize) {
    for target in targets.iter_mut().filter(|target| !target.anchored) {
        target.key = (target.key ^ (place as u64 + 1)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/*
 * the targets a widget collected are named by `identity`, what it stands for, and not by the
 * places of its parents: of a list that gains and loses items, an item keeps its key as the ones
 * before it change. Two items with one identity in a frame are told apart by their order
 */
pub fn anchor(targets: &mut [Target], identity: u64) {
    for target in targets.iter_mut().filter(|target| !target.anchored) {
        target.key = (target.key ^ identity).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        target.anchored = true;
    }
}

/*
 * a target that is clipped only reacts where it still shows,
 * the ones fully clipped out stay in the list so positions don't shift
 */
pub fn clip(targets: &mut [Target], area: Area) {
    for target in targets {
        let inverse = target.inverse;
        if inverse.kx == 0.0 && inverse.ky == 0.0 && inverse.sx > 0.0 && inverse.sy > 0.0 {
            let (x, y) = inverse.map(area.x, area.y);
            target.area = target.area.intersect(Area::new(
                x,
                y,
                area.width * inverse.sx,
                area.height * inverse.sy,
            ));
        } else if let Some(into_clip) = inverse.invert() {
            target.rotated_clips.push((area, into_clip));
        } else {
            target.area = Area::new(0.0, 0.0, 0.0, 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rectangle, ScrollArea, Start, Widget};

    #[test]
    fn a_zero_scale_clip_cannot_receive_hits() {
        let area = Area::new(0.0, 0.0, 40.0, 40.0);
        let mut targets = [Target::new(area, Handlers::default())];
        targets[0].inverse = Transform::from_scale(0.0, 1.0);
        assert!(targets[0].inverse.invert().is_none());
        clip(&mut targets, area);
        assert!(!targets[0].contains(80.0, 20.0));
    }

    #[test]
    fn nested_clips_follow_outer_transforms() {
        let mut targets = vec![Target::new(
            Area::new(-80.0, -80.0, 160.0, 160.0),
            Handlers::default(),
        )];
        targets[0].inverse = Transform::from_rotate(-45.0);
        clip(&mut targets, Area::new(0.0, 0.0, 40.0, 40.0));
        targets[0].inverse = Transform::from_scale(0.5, 0.5).post_concat(targets[0].inverse);
        clip(&mut targets, Area::new(-20.0, 10.0, 90.0, 80.0));
        let target = &targets[0];
        assert!(target.contains(50.0, 75.0));
        assert!(!target.contains(-1.0, 25.0));
        assert!(!target.contains(30.0, 9.0));
        assert!(!target.contains(30.0, 81.0));
    }

    #[test]
    fn translated_clips_keep_visible_bottom_and_drag_origin() {
        let child = || {
            Rectangle::new()
                .width(80.0)
                .height(144.0)
                .translate(0.0, -44.0)
        };
        let views: [Box<dyn Widget>; 2] = [
            Box::new(
                Rectangle::new()
                    .width(80.0)
                    .height(100.0)
                    .clip()
                    .align_child(Start, Start)
                    .child(child()),
            ),
            Box::new(ScrollArea::new("translated-clip", child())),
        ];
        for view in views {
            let mut targets = vec![];
            view.collect_targets(Area::new(10.0, 60.0, 80.0, 100.0), &mut targets);
            let target = targets.last().unwrap();
            assert!(!target.contains(12.0, 59.0));
            assert!(target.contains(12.0, 159.0));
            assert!(!target.contains(12.0, 160.0));
            assert_eq!(target.point(12.0, 60.0).y, 44.0);
            assert_eq!(target.bounds_in_window(), Some((10.0, 60.0, 80.0, 100.0)));
        }
    }
}
