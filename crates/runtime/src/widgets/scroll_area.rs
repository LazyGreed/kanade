pub(crate) mod offsets;
mod targets;

use std::cell::Cell;
use std::time::Duration;

use super::reveal;

use crate::Size;
use crate::graphics::{Area, Renderer};
use crate::input::Target;

use super::Widget;

pub const DEFAULT_WHEEL: f32 = 48.0;

pub struct ScrollArea {
    // the view builds a fresh area on every redraw, so the offset is kept under this name
    id: &'static str,

    child: Box<dyn Widget>,

    width: Size,
    height: Size,

    pub(crate) wheel: f32,
    smooth_duration: Duration,
    // A reveal can change the next offset between drawing and collecting targets.
    painted: Cell<Option<f32>>,
}

struct ViewportRow<W> {
    child: W,
    has_reveal: bool,
}

impl<W: Widget> Widget for ViewportRow<W> {
    fn width(&self) -> Size {
        self.child.width()
    }

    fn height(&self) -> Size {
        self.child.height()
    }

    fn draw(&self, renderer: &mut Renderer, area: Area) {
        const MARGIN: f32 = 32.0;
        if !self.has_reveal
            && let Some(view) = reveal::viewport()
            && (area.y + area.height < view.y - MARGIN || area.y > view.y + view.height + MARGIN)
        {
            return;
        }
        self.child.draw(renderer, area);
    }

    fn collect_targets(&self, area: Area, targets: &mut Vec<Target>) {
        self.child.collect_targets(area, targets);
    }
}

impl ScrollArea {
    pub const DEFAULT_WHEEL: f32 = DEFAULT_WHEEL;
    pub const DEFAULT_SMOOTH_DURATION: Duration = Duration::from_millis(150);

    pub fn new(id: &'static str, child: impl Widget + 'static) -> Self {
        Self {
            id,
            child: Box::new(child),
            width: Size::Parent,
            height: Size::Parent,
            wheel: DEFAULT_WHEEL,
            smooth_duration: Duration::ZERO,
            painted: Cell::new(None),
        }
    }

    /// Skip painting distant rows while keeping their layout and input targets.
    /// Construct any Reveal inside the closure so keyboard navigation can still scroll to it.
    pub fn viewport_row<W: Widget + 'static>(build: impl FnOnce() -> W) -> impl Widget + 'static {
        let before = reveal::built();
        let child = build();
        ViewportRow {
            child,
            has_reveal: reveal::built() != before,
        }
    }

    /// Ease wheel steps over 150 ms. Disable for reduced motion.
    pub fn smooth(self, enabled: bool) -> Self {
        self.smooth_duration(if enabled {
            Self::DEFAULT_SMOOTH_DURATION
        } else {
            Duration::ZERO
        })
    }

    /// Set the duration for new wheel steps. Zero also ends any active glide.
    pub fn smooth_duration(mut self, duration: Duration) -> Self {
        self.smooth_duration = duration;
        self
    }

    pub fn wheel(mut self, wheel: f32) -> Self {
        self.wheel = wheel;

        self
    }

    pub fn width(mut self, width: impl Into<Size>) -> Self {
        self.width = width.into();

        self
    }

    pub fn height(mut self, height: impl Into<Size>) -> Self {
        self.height = height.into();

        self
    }

    // how far the child can move up before its bottom edge meets the area's
    fn farthest(&self, area: Area) -> f32 {
        let content = self.child.height().resolve(area.height);

        f32::max(content - area.height, 0.0)
    }

    // moves so `wanted`, drawn this frame, shows with some room around it, and draws once more
    fn bring_into_view(&self, wanted: Area, area: Area, current: f32) {
        const ROOM: f32 = 16.0;

        let above = area.y + ROOM - wanted.y;
        let below = wanted.y + wanted.height + ROOM - (area.y + area.height);

        let by = if above > 0.0 {
            -above
        } else if below > 0.0 {
            below
        } else {
            0.0
        };

        let next = (current + by).clamp(0.0, self.farthest(area));
        offsets::set(self.id, next);
        if next != current {
            crate::request_frame();
        }
    }

    // the child at its full size, moved up by the offset
    fn child_area(&self, area: Area, offset: f32) -> Area {
        let width = self.child.width().resolve(area.width);
        let height = self.child.height().resolve(area.height);

        Area::new(area.x, area.y - offset, width, height)
    }
}

impl Widget for ScrollArea {
    fn width(&self) -> Size {
        self.width
    }

    fn height(&self) -> Size {
        self.height
    }

    fn draw(&self, renderer: &mut Renderer, area: Area) {
        let mut inside = renderer.group();

        let (offset, moving) = offsets::sample(
            self.id,
            self.farthest(area),
            !self.smooth_duration.is_zero(),
            crate::clock::now(),
        );
        self.painted.set(Some(offset));
        let outer = reveal::enter(self.id, area);
        self.child.draw(&mut inside, self.child_area(area, offset));

        renderer.clip(inside, area, 0.0);

        if let Some(wanted) = reveal::leave(self.id, outer) {
            self.bring_into_view(wanted, area, offset);
        } else if moving {
            crate::request_frame();
        }
    }

    fn collect_targets(&self, area: Area, targets: &mut Vec<Target>) {
        targets::collect_targets(self, area, targets);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::Scroll;

    struct Tall;

    impl Widget for Tall {
        fn width(&self) -> Size {
            Size::Fixed(100.0)
        }

        fn height(&self) -> Size {
            Size::Fixed(500.0)
        }

        fn draw(&self, _: &mut Renderer, _: Area) {}
    }

    #[test]
    fn viewport_rows_skip_distant_paint_but_keep_targets_and_reveals() {
        use std::cell::Cell;

        use std::rc::Rc;

        #[derive(Clone, Default)]
        struct Probe(Rc<Cell<usize>>, Rc<Cell<usize>>);
        impl Widget for Probe {
            fn width(&self) -> Size {
                Size::Fixed(100.0)
            }
            fn height(&self) -> Size {
                Size::Fixed(20.0)
            }
            fn draw(&self, _: &mut Renderer, _: Area) {
                self.0.set(self.0.get() + 1);
            }
            fn collect_targets(&self, _: Area, _: &mut Vec<Target>) {
                self.1.set(self.1.get() + 1);
            }
        }

        let probe = Probe::default();
        let row = ScrollArea::viewport_row(|| probe.clone());
        let focused = ScrollArea::viewport_row(|| crate::Reveal::new(Tall, 1));
        let mut renderer = Renderer::new(1.0);
        let outer = reveal::enter("rows", Area::new(0.0, 100.0, 100.0, 100.0));
        for y in [0.0, 90.0, 150.0, 210.0, 500.0] {
            let area = Area::new(0.0, y, 100.0, 20.0);
            row.draw(&mut renderer, area);
            row.collect_targets(area, &mut Vec::new());
        }
        focused.draw(&mut renderer, Area::new(0.0, 600.0, 100.0, 500.0));
        let wanted = reveal::leave("rows", outer).unwrap();
        assert_eq!(wanted.y, 600.0);
        assert_eq!(probe.0.get(), 3);
        assert_eq!(probe.1.get(), 5);
    }

    #[test]
    fn keyboard_reveal_returns_from_the_bottom_to_the_first_row() {
        let id = "viewport wrap";
        let area = Area::new(0.0, 0.0, 100.0, 100.0);
        let mut renderer = Renderer::new(1.0);
        let focused = |token| ScrollArea::viewport_row(move || crate::Reveal::new(Tall, token));
        let last = crate::Column::new(vec![Box::new(Tall), Box::new(focused(1))]);
        ScrollArea::new(id, last).draw(&mut renderer, area);
        assert_eq!(offsets::get(id), 900.0);

        let first = crate::Column::new(vec![Box::new(focused(2)), Box::new(Tall)]);
        ScrollArea::new(id, first).draw(&mut renderer, area);
        assert_eq!(offsets::get(id), 0.0);
    }

    #[test]
    fn keyboard_reveal_cancels_motion_but_keeps_targets_at_the_painted_offset() {
        use std::rc::Rc;
        use std::time::{Duration, Instant};

        struct Probe(Rc<Cell<f32>>);
        impl Widget for Probe {
            fn width(&self) -> Size {
                Tall.width()
            }
            fn height(&self) -> Size {
                Tall.height()
            }
            fn draw(&self, _: &mut Renderer, area: Area) {
                self.0.set(area.y);
            }
            fn collect_targets(&self, area: Area, _: &mut Vec<Target>) {
                assert_eq!(area.y, self.0.get());
            }
        }

        let id = "reveal while scrolling";
        let y = Rc::new(Cell::new(0.0));
        let scroll = ScrollArea::new(id, crate::Reveal::new(Probe(y.clone()), 1)).smooth(true);
        let area = Area::new(0.0, 0.0, 100.0, 100.0);
        let now = Instant::now();
        offsets::scroll(id, 1.0, 48.0, 400.0, scroll.smooth_duration, now);
        crate::clock::set(now + Duration::from_millis(75));
        scroll.draw(&mut Renderer::new(1.0), area);
        crate::clock::clear();
        assert_eq!(y.get(), -42.0);
        scroll.collect_targets(area, &mut Vec::new());
        assert_eq!(
            offsets::sample(id, 400.0, true, now + Duration::from_secs(1)),
            (0.0, false)
        );
    }

    #[test]
    fn wheel_keeps_its_start_duration_until_motion_is_disabled() {
        use crate::animation::moving;
        use std::time::Instant;

        let id = "changing wheel speed";
        let area = Area::new(0.0, 0.0, 100.0, 100.0);
        let mut renderer = Renderer::new(1.0);
        let now = Instant::now();
        let duration = ScrollArea::DEFAULT_SMOOTH_DURATION;
        offsets::scroll(id, 1.0, 48.0, 400.0, duration * 2, now);
        crate::clock::set(now + duration);
        ScrollArea::new(id, Tall)
            .smooth_duration(duration / 2)
            .draw(&mut renderer, area);
        assert_eq!(offsets::get(id), 42.0);
        assert!(moving::take());
        ScrollArea::new(id, Tall)
            .smooth(false)
            .draw(&mut renderer, area);
        crate::clock::clear();
        assert_eq!(offsets::get(id), 48.0);
        assert!(!moving::take());
    }

    #[test]
    fn fractional_step_extends_a_queued_wheel_step_before_first_draw() {
        let id = "mixed wheel";
        let scroll = ScrollArea::new(id, Tall).smooth(true);
        let mut targets = Vec::new();
        scroll.collect_targets(Area::new(0.0, 0.0, 100.0, 100.0), &mut targets);
        let handler = targets[0].handlers.scroll.as_ref().unwrap();
        handler(Scroll { x: 0.0, y: 1.0 });
        handler(Scroll { x: 0.0, y: 0.25 });
        let settled = std::time::Instant::now() + std::time::Duration::from_millis(200);
        assert_eq!(offsets::sample(id, 400.0, true, settled), (60.0, false));
    }

    #[test]
    fn smooth_area_follows_fine_input_and_requests_frames_only_while_moving() {
        use crate::animation::moving;
        use std::time::{Duration, Instant};

        let id = "smooth area";
        let area = Area::new(0.0, 0.0, 100.0, 100.0);
        let scroll = ScrollArea::new(id, Tall).smooth(true);
        let mut targets = Vec::new();
        scroll.collect_targets(area, &mut targets);
        let handler = targets[0].handlers.scroll.as_ref().unwrap();
        handler(Scroll { x: 0.0, y: 0.25 });
        assert_eq!(offsets::get(id), 12.0);
        let now = Instant::now();
        handler(Scroll { x: 0.0, y: 1.0 });
        let mut renderer = Renderer::new(1.0);
        crate::clock::set(now);
        scroll.draw(&mut renderer, area);
        assert_eq!(offsets::get(id), 12.0);
        assert!(moving::take());
        crate::clock::set(Instant::now() + Duration::from_millis(200));
        scroll.draw(&mut renderer, area);
        crate::clock::clear();
        assert_eq!(offsets::get(id), 60.0);
        assert!(!moving::take());
    }

    #[test]
    fn default_wheel_delta_moves_offset_by_default_per_line() {
        let area = Area::new(0.0, 0.0, 100.0, 100.0);
        let scroll_area = ScrollArea::new("test_default_wheel", Tall);

        let mut targets = Vec::new();
        scroll_area.collect_targets(area, &mut targets);

        let scroll_handler = targets[0].handlers.scroll.as_ref().expect("scroll handler");

        assert_eq!(offsets::get("test_default_wheel"), 0.0);

        scroll_handler(Scroll { x: 0.0, y: 1.0 });
        assert_eq!(offsets::get("test_default_wheel"), DEFAULT_WHEEL);

        scroll_handler(Scroll { x: 0.0, y: 1.0 });
        assert_eq!(offsets::get("test_default_wheel"), DEFAULT_WHEEL * 2.0);
    }

    #[test]
    fn custom_wheel_delta_is_respected() {
        let area = Area::new(0.0, 0.0, 100.0, 100.0);
        let step = 32.0;
        let scroll_area = ScrollArea::new("test_custom_wheel", Tall).wheel(step);

        let mut targets = Vec::new();
        scroll_area.collect_targets(area, &mut targets);

        let scroll_handler = targets[0].handlers.scroll.as_ref().expect("scroll handler");

        assert_eq!(offsets::get("test_custom_wheel"), 0.0);

        scroll_handler(Scroll { x: 0.0, y: 1.0 });
        assert_eq!(offsets::get("test_custom_wheel"), step);

        scroll_handler(Scroll { x: 0.0, y: 2.0 });
        assert_eq!(offsets::get("test_custom_wheel"), step * 3.0);
    }
}
