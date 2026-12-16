use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::{PAGES, Settings, content};
use crate::island::motion::{Mode, Spring};

thread_local! {
    static MOTION: RefCell<Option<Motion>> = const { RefCell::new(None) };
}

struct Motion {
    now: Instant,
    duration: Duration,
    page: usize,
    width: f32,
    slide: Spring<1>,
    selection: HashMap<&'static str, Spring<1>>,
    heights: HashMap<usize, Spring<1>>,
}

fn animate(spring: &mut Spring<1>, target: f32, now: Instant, duration: Duration) -> f32 {
    let value = spring.follow_bounded(target, duration, now);
    if value != target {
        kanade_runtime::request_frame();
    }
    value
}

impl Motion {
    fn new(page: usize, width: f32, now: Instant) -> Self {
        Self {
            now,
            duration: Duration::ZERO,
            page,
            width,
            slide: Spring::new([0.0], Mode::Spring),
            selection: HashMap::new(),
            heights: HashMap::new(),
        }
    }

    fn navigate(&mut self, page: usize, width: f32, now: Instant) {
        if self.page != page || self.width != width {
            self.heights.clear();
        }
        // Rapid navigation keeps the incoming page moving from its visible offset.
        if self.page != page && self.slide.settled(now) {
            let offset = if page > self.page { 16.0 } else { -16.0 };
            self.slide = Spring::new([offset], Mode::Spring);
        }
        self.page = page;
        self.width = width;
        self.now = now;
    }
}

pub(super) fn begin(settings: &Settings) -> f32 {
    let config = crate::config::get();
    if config.island.motion == Mode::Reduced {
        MOTION.replace(None);
        return 0.0;
    }
    // Search precedes the pages in the sidebar. Editing a query keeps the same destination.
    let page = if settings.searching() {
        0
    } else {
        1 + PAGES
            .iter()
            .position(|p| p.name == settings.page)
            .unwrap_or_default()
    };
    let now = kanade_runtime::clock::now();
    let width = content();
    MOTION.with_borrow_mut(|state| {
        let motion = state.get_or_insert_with(|| Motion::new(page, width, now));
        motion.navigate(page, width, now);
        if settings.theme_pack.is_some() {
            motion.heights.clear();
        }
        motion.duration = config.animation_timings().surface_change;
        animate(&mut motion.slide, 0.0, now, motion.duration)
    })
}

pub(super) fn selection(name: &'static str, selected: bool) -> f32 {
    let target = if selected { 1.0 } else { 0.0 };
    MOTION.with_borrow_mut(|state| {
        let Some(motion) = state else { return target };
        let spring = motion
            .selection
            .entry(name)
            .or_insert_with(|| Spring::new([target], Mode::Spring));
        animate(spring, target, motion.now, motion.duration)
    })
}

pub(super) fn height(index: usize, target: f32) -> f32 {
    MOTION.with_borrow_mut(|state| {
        let Some(motion) = state else { return target };
        let spring = motion
            .heights
            .entry(index)
            .or_insert_with(|| Spring::new([target], Mode::Spring));
        animate(spring, target, motion.now, motion.duration)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_follows_order_and_discards_old_section_sizes() {
        let now = Instant::now();
        let mut motion = Motion::new(1, 500.0, now);
        assert_eq!(motion.slide.target()[0], 0.0);
        motion.heights.insert(0, Spring::new([100.0], Mode::Spring));
        motion.navigate(3, 500.0, now);
        assert!(motion.slide.at(now)[0] > 0.0 && motion.heights.is_empty());
        motion.navigate(0, 500.0, now);
        assert!(motion.slide.at(now)[0] < 0.0);
        motion.heights.insert(0, Spring::new([200.0], Mode::Spring));
        motion.navigate(0, 600.0, now);
        assert!(motion.heights.is_empty());
    }

    #[test]
    fn navigation_during_a_slide_keeps_position_and_velocity() {
        let now = Instant::now();
        let mut motion = Motion::new(1, 500.0, now);
        motion.navigate(2, 500.0, now);
        motion
            .slide
            .follow_bounded(0.0, Duration::from_millis(180), now);
        let mid = now + Duration::from_millis(40);
        let slide = motion.slide;
        motion.navigate(1, 500.0, mid);
        assert_eq!(motion.slide.at(mid), slide.at(mid));
        assert_eq!(motion.slide.velocity(mid), slide.velocity(mid));
    }

    #[test]
    fn interruption_continues_from_visible_height_and_reduced_motion_settles() {
        let now = Instant::now();
        let duration = Duration::from_millis(180);
        let mut spring = Spring::new([100.0], Mode::Spring);
        assert_eq!(spring.follow_bounded(200.0, duration, now), 100.0);
        let mid = now + duration / 2;
        let shown = spring.follow_bounded(200.0, duration, mid);
        assert!((100.0..200.0).contains(&shown));
        assert_eq!(spring.follow_bounded(100.0, duration, mid), shown);
        assert_eq!(
            spring.follow_bounded(100.0, duration, mid + duration),
            100.0
        );
        assert_eq!(
            spring.follow_bounded(200.0, Duration::ZERO, mid + duration),
            200.0
        );
        assert_eq!(
            spring.follow_bounded(200.0, duration, mid + duration),
            200.0
        );
    }
}
