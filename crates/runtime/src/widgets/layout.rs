pub mod measure;

use std::cell::RefCell;

use crate::graphics::{Area, Renderer};
use crate::input::{Target, nest};
use crate::{Align, Justify, Size};

use super::Widget;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Row,
    Column,
}

type CachedPlacement = (Area, Justify, Align, Vec<Area>);

pub struct Layout {
    direction: Direction,
    children: Vec<Box<dyn Widget>>,

    // what the children need, used when no size was given
    measured_width: Size,
    measured_height: Size,

    pub width: Option<Size>,
    pub height: Option<Size>,

    pub justify: Justify,
    pub align: Align,

    // the empty space between each pair of children
    gap: f32,

    // cached child placements so draw() and collect_targets() share one layout pass
    placement: RefCell<Option<CachedPlacement>>,
}

impl Layout {
    pub fn new(direction: Direction, children: Vec<Box<dyn Widget>>) -> Self {
        // children never change after this, so their size can be worked out once
        let measured_width = measure::width(direction, &children, 0.0);
        let measured_height = measure::height(direction, &children, 0.0);

        Self {
            direction,
            children,
            measured_width,
            measured_height,
            width: None,
            height: None,
            justify: Justify::default(),
            align: Align::default(),
            gap: 0.0,
            placement: RefCell::new(None),
        }
    }

    // gaps change how much room the children need, so they are measured again
    pub fn set_gap(&mut self, gap: f32) {
        self.gap = gap;

        self.measured_width = measure::width(self.direction, &self.children, gap);
        self.measured_height = measure::height(self.direction, &self.children, gap);
        *self.placement.get_mut() = None;
    }

    // the size of a child along the direction the layout grows in
    fn along(&self, child: &dyn Widget) -> Size {
        match self.direction {
            Direction::Row => child.width(),
            Direction::Column => child.height(),
        }
    }

    // the size of a child across the direction the layout grows in
    fn across(&self, child: &dyn Widget) -> Size {
        match self.direction {
            Direction::Row => child.height(),
            Direction::Column => child.width(),
        }
    }

    // the area's length along the direction, then its length across it
    fn span(&self, area: Area) -> (f32, f32) {
        match self.direction {
            Direction::Row => (area.width, area.height),
            Direction::Column => (area.height, area.width),
        }
    }

    // the space each Parent-sized child gets, and total used length along the direction
    fn share_and_used(&self, available: f32) -> (f32, f32) {
        let mut fixed_used = measure::gaps(&self.children, self.gap);
        let mut filling = 0usize;

        for child in &self.children {
            match self.along(child.as_ref()) {
                Size::Fixed(pixels) => fixed_used += pixels,
                Size::Parent => filling += 1,
            }
        }

        if filling == 0 {
            return (0.0, fixed_used);
        }

        let share = f32::max(available - fixed_used, 0.0) / filling as f32;
        (share, fixed_used + share * filling as f32)
    }

    // where each child goes, one after another along the direction, reusing `child_areas`
    fn place_into(&self, area: Area, child_areas: &mut Vec<Area>) {
        let (available, room) = self.span(area);
        let (share, used) = self.share_and_used(available);

        /*
         * Parent-sized children already took the free space, so this is 0 when there are any;
         * negative when the children overflow, which center and end spill past the start
         */
        let free = available - used;
        let (lead, spread) = self.justify.spread(free, self.children.len());

        // justify's spacing comes on top of the fixed gap
        let gap = spread + self.gap;

        let mut current = lead;
        child_areas.clear();
        child_areas.reserve(self.children.len());

        for child in &self.children {
            let length = self.along(child.as_ref()).resolve(share);
            let thickness = self.across(child.as_ref()).resolve(room);
            let offset = self.align.offset(room - thickness);

            let (x, y, width, height) = match self.direction {
                Direction::Row => (area.x + current, area.y + offset, length, thickness),
                Direction::Column => (area.x + offset, area.y + current, thickness, length),
            };

            child_areas.push(Area::new(x, y, width, height));

            current += length + gap;
        }
    }

    fn ensure_placement(&self, area: Area) {
        let mut cached = self.placement.borrow_mut();
        if let Some((cached_area, cached_justify, cached_align, _)) = cached.as_ref()
            && *cached_area == area
            && *cached_justify == self.justify
            && *cached_align == self.align
        {
            return;
        }

        let mut areas = cached
            .take()
            .map_or_else(Vec::new, |(_, _, _, areas)| areas);
        self.place_into(area, &mut areas);
        *cached = Some((area, self.justify, self.align, areas));
    }
}

impl Widget for Layout {
    fn width(&self) -> Size {
        self.width.unwrap_or(self.measured_width)
    }

    fn height(&self) -> Size {
        self.height.unwrap_or(self.measured_height)
    }

    fn draw(&self, renderer: &mut Renderer, area: Area) {
        self.ensure_placement(area);
        let cached = self.placement.borrow();
        let (_, _, _, child_areas) = cached.as_ref().expect("placement cached");

        for (child, &child_area) in self.children.iter().zip(child_areas.iter()) {
            child.draw(renderer, child_area);
        }
    }

    fn collect_targets(&self, area: Area, targets: &mut Vec<Target>) {
        self.ensure_placement(area);
        let cached = self.placement.borrow();
        let (_, _, _, child_areas) = cached.as_ref().expect("placement cached");

        for (place, (child, &child_area)) in
            self.children.iter().zip(child_areas.iter()).enumerate()
        {
            let first = targets.len();

            child.collect_targets(child_area, targets);

            nest(&mut targets[first..], place);
        }
    }
}
