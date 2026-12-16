use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::{PAGES, Settings, content};
use crate::island::motion::Mode;

thread_local! {
    static MOTION: RefCell<Option<Motion>> = const { RefCell::new(None) };
}

struct Motion {
    now: Instant,
    duration: Duration,
    page: usize,
    width: f32,
    slide: Tween,
    selection: HashMap<&'static str, Tween>,
    heights: HashMap<usize, Tween>,
}

struct Tween {
    start: Instant,
    from: f32,
    to: f32,
}

impl Tween {
    fn settled(value: f32, now: Instant) -> Self {
        Self {
            start: now,
            from: value,
            to: value,
        }
    }

    fn sample(&mut self, target: f32, now: Instant, duration: Duration) -> f32 {
        if self.from == target && self.to == target {
            return target;
        }
        let elapsed = now.saturating_duration_since(self.start);
        let shown = if duration.is_zero() {
            target
        } else if elapsed >= duration || self.from == self.to {
            self.to
        } else {
            let remaining = 1.0 - elapsed.as_secs_f32() / duration.as_secs_f32();
            self.to + (self.from - self.to) * remaining.powi(3)
        };
        if self.to != target || shown == target {
            self.start = now;
            self.from = shown;
            self.to = target;
        }
        shown
    }
}

fn animate(tween: &mut Tween, target: f32, now: Instant, duration: Duration) -> f32 {
    let value = tween.sample(target, now, duration);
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
            slide: Tween::settled(0.0, now),
            selection: HashMap::new(),
            heights: HashMap::new(),
        }
    }

    fn navigate(&mut self, page: usize, width: f32, now: Instant) {
        if self.page != page || self.width != width {
            self.heights.clear();
        }
        if self.page != page {
            let offset = if page > self.page { 16.0 } else { -16.0 };
            self.slide = Tween::settled(offset, now);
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
        motion.duration = config.animation_duration(Duration::from_millis(180));
        animate(&mut motion.slide, 0.0, now, motion.duration)
    })
}

pub(super) fn selection(name: &'static str, selected: bool) -> f32 {
    let target = if selected { 1.0 } else { 0.0 };
    MOTION.with_borrow_mut(|state| {
        let Some(motion) = state else { return target };
        let tween = motion
            .selection
            .entry(name)
            .or_insert_with(|| Tween::settled(target, motion.now));
        animate(tween, target, motion.now, motion.duration)
    })
}

pub(super) fn height(index: usize, target: f32) -> f32 {
    MOTION.with_borrow_mut(|state| {
        let Some(motion) = state else { return target };
        let tween = motion
            .heights
            .entry(index)
            .or_insert_with(|| Tween::settled(target, motion.now));
        animate(tween, target, motion.now, motion.duration)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_follows_order_and_discards_old_section_sizes() {
        let now = Instant::now();
        let mut motion = Motion::new(1, 500.0, now);
        assert_eq!(motion.slide.to, 0.0);
        motion.heights.insert(0, Tween::settled(100.0, now));
        motion.navigate(3, 500.0, now);
        assert!(motion.slide.from > 0.0 && motion.heights.is_empty());
        motion.navigate(0, 500.0, now);
        assert!(motion.slide.from < 0.0);
        motion.heights.insert(0, Tween::settled(200.0, now));
        motion.navigate(0, 600.0, now);
        assert!(motion.heights.is_empty());
    }

    #[test]
    fn interruption_continues_from_visible_height_and_reduced_motion_settles() {
        let now = Instant::now();
        let duration = Duration::from_millis(180);
        let mut tween = Tween::settled(100.0, now);
        assert_eq!(tween.sample(200.0, now, duration), 100.0);
        let mid = now + duration / 2;
        let shown = tween.sample(200.0, mid, duration);
        assert!((100.0..200.0).contains(&shown));
        assert_eq!(tween.sample(100.0, mid, duration), shown);
        assert_eq!(tween.sample(100.0, mid + duration, duration), 100.0);
        assert_eq!(tween.sample(200.0, mid + duration, Duration::ZERO), 200.0);
        assert_eq!(tween.sample(200.0, mid + duration, duration), 200.0);
    }
}
