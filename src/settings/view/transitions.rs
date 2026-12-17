use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::{PAGES, Settings, content, studio};
use crate::island::motion::{Mode, Spring};

thread_local! {
    static MOTION: RefCell<Option<Motion>> = const { RefCell::new(None) };
}

struct Motion {
    now: Instant,
    duration: Duration,
    page: usize,
    width: f32,
    easing: Easing,
    slide: Leg,
    selection: HashMap<&'static str, Leg>,
    heights: HashMap<usize, Leg>,
    displays: HashMap<String, Leg>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Easing {
    Spring(f32),
    Bezier([f32; 4]),
}

fn bezier([x1, y1, x2, y2]: [f32; 4], time: f32) -> f32 {
    if time <= 0.0 || time >= 1.0 {
        return time.clamp(0.0, 1.0);
    }
    let axis = |t: f32, a, b| 3.0 * t * (1.0 - t) * ((1.0 - t) * a + t * b) + t * t * t;
    // Solve x(t) for elapsed time before sampling y, including vertical tangents.
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..20 {
        let t = (lo + hi) * 0.5;
        if axis(t, x1, x2) < time {
            lo = t;
        } else {
            hi = t;
        }
    }
    axis((lo + hi) * 0.5, y1, y2)
}

#[derive(Clone, Copy)]
pub(super) enum Leg {
    Spring(Spring<1>),
    Bezier {
        handles: [f32; 4],
        from: f32,
        to: f32,
        start: Instant,
        duration: Duration,
    },
}

impl Leg {
    fn new(value: f32) -> Self {
        Self::Spring(Spring::new([value], Mode::Spring))
    }

    pub(super) fn preview(easing: Easing, duration: Duration, now: Instant) -> Self {
        let mut leg = Self::new(0.0);
        leg.retarget(1.0, easing, duration, now);
        leg
    }

    fn retarget(&mut self, target: f32, easing: Easing, duration: Duration, now: Instant) {
        if duration.is_zero() {
            *self = Self::new(target);
            return;
        }
        if self.target() == target {
            return;
        }
        let from = self.at(now);
        *self = match easing {
            Easing::Spring(damping) => {
                let mut spring = match *self {
                    Self::Spring(spring) => spring,
                    _ => Spring::new([from], Mode::Spring),
                };
                spring.damp(damping);
                spring.to([target], duration / 2, now);
                Self::Spring(spring)
            }
            Easing::Bezier(handles) => Self::Bezier {
                handles,
                from,
                to: target,
                start: now,
                duration,
            },
        };
    }

    fn target(self) -> f32 {
        match self {
            Self::Spring(s) => s.target()[0],
            Self::Bezier { to, .. } => to,
        }
    }

    pub(super) fn settled(self, now: Instant) -> bool {
        match self {
            Self::Spring(s) => s.settled(now),
            Self::Bezier {
                start, duration, ..
            } => now.saturating_duration_since(start) >= duration,
        }
    }

    pub(super) fn at(self, now: Instant) -> f32 {
        match self {
            Self::Spring(s) => s.at(now)[0],
            Self::Bezier {
                handles,
                from,
                to,
                start,
                duration,
            } => {
                let elapsed = now.saturating_duration_since(start);
                if elapsed >= duration {
                    return to;
                }
                from + (to - from) * bezier(handles, elapsed.as_secs_f32() / duration.as_secs_f32())
            }
        }
    }
}

fn animate(leg: &mut Leg, target: f32, now: Instant, duration: Duration, easing: Easing) -> f32 {
    leg.retarget(target, easing, duration, now);
    if leg.settled(now) {
        return target;
    }
    kanade_runtime::request_frame();
    leg.at(now)
}

impl Motion {
    fn new(page: usize, width: f32, now: Instant) -> Self {
        Self {
            now,
            duration: Duration::ZERO,
            page,
            width,
            easing: Easing::Spring(1.0),
            slide: Leg::new(0.0),
            selection: HashMap::new(),
            heights: HashMap::new(),
            displays: HashMap::new(),
        }
    }

    fn navigate(&mut self, page: usize, width: f32, now: Instant) {
        if self.page != page || self.width != width {
            self.heights.clear();
        }
        // Rapid navigation keeps the incoming page moving from its visible offset.
        if self.page != page && self.slide.settled(now) {
            let offset = if page > self.page { 16.0 } else { -16.0 };
            self.slide = Leg::new(offset);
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
        motion.displays.retain(|name, _| {
            settings.page == super::outputs_page::PAGE && settings.outputs.monitor(name).is_some()
        });
        if settings.theme_pack.is_some() {
            motion.heights.clear();
        }
        motion.duration = config.animation_timings().surface_change;
        motion.easing = studio::easing(config.island.damping);
        animate(&mut motion.slide, 0.0, now, motion.duration, motion.easing)
    })
}

pub(super) fn display_expansion(name: &str, config: &crate::config::Config) -> f32 {
    let target = match config.island_layout {
        "expanded" | "media" | "timers" => 1.0,
        _ => 0.0,
    };
    MOTION.with_borrow_mut(|state| {
        let Some(motion) = state else { return target };
        if config.island.motion == Mode::Reduced {
            motion.displays.remove(name);
            return target;
        }
        let leg = motion
            .displays
            .entry(name.into())
            .or_insert_with(|| Leg::new(target));
        animate(
            leg,
            target,
            motion.now,
            config.animation_timings().surface_change,
            Easing::Spring(config.island.damping),
        )
        .clamp(0.0, 1.0)
    })
}

pub(super) fn selection(name: &'static str, selected: bool) -> f32 {
    let target = if selected { 1.0 } else { 0.0 };
    MOTION.with_borrow_mut(|state| {
        let Some(motion) = state else { return target };
        let leg = motion
            .selection
            .entry(name)
            .or_insert_with(|| Leg::new(target));
        animate(leg, target, motion.now, motion.duration, motion.easing).clamp(0.0, 1.0)
    })
}

pub(super) fn height(index: usize, target: f32) -> f32 {
    MOTION.with_borrow_mut(|state| {
        let Some(motion) = state else { return target };
        let leg = motion
            .heights
            .entry(index)
            .or_insert_with(|| Leg::new(target));
        animate(leg, target, motion.now, motion.duration, motion.easing).max(0.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_preview_snaps_when_motion_is_reduced() {
        let mut config = crate::config::Config {
            island_layout: "media",
            ..Default::default()
        };
        config.island.motion = Mode::Reduced;
        let mut motion = Motion::new(1, 500.0, Instant::now());
        motion.displays.insert("DP-1".into(), Leg::new(0.0));
        MOTION.replace(Some(motion));
        assert_eq!(display_expansion("DP-1", &config), 1.0);
        assert!(MOTION.take().unwrap().displays.is_empty());
        config.island_layout = "compact";
        assert_eq!(display_expansion("DP-1", &config), 0.0);
    }

    #[test]
    fn navigation_follows_order_and_discards_old_section_sizes() {
        let now = Instant::now();
        let mut motion = Motion::new(1, 500.0, now);
        assert_eq!(motion.slide.target(), 0.0);
        motion.heights.insert(0, Leg::new(100.0));
        motion.navigate(3, 500.0, now);
        assert!(motion.slide.at(now) > 0.0 && motion.heights.is_empty());
        motion.navigate(0, 500.0, now);
        assert!(motion.slide.at(now) < 0.0);
        motion.heights.insert(0, Leg::new(200.0));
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
            .retarget(0.0, Easing::Spring(0.8), Duration::from_millis(180), now);
        let mid = now + Duration::from_millis(40);
        let Leg::Spring(before) = motion.slide else {
            panic!()
        };
        motion.navigate(1, 500.0, mid);
        let Leg::Spring(after) = motion.slide else {
            panic!()
        };
        assert_eq!(after.at(mid), before.at(mid));
        assert_eq!(after.velocity(mid), before.velocity(mid));
    }

    #[test]
    fn cubic_uses_time_axis_and_retargets_from_visible_position() {
        let now = Instant::now();
        let duration = Duration::from_millis(180);
        let mid = now + duration / 2;
        let linear = Easing::Bezier([0.1, 0.1, 0.2, 0.2]);
        let mut leg = Leg::preview(linear, duration, now);
        assert!((leg.at(mid) - 0.5).abs() < 0.00001);
        assert!(bezier([0.0, 0.5, 0.2, 1.0], 0.5) > 0.8);
        let shown = leg.at(mid);
        leg.retarget(0.0, linear, duration, mid);
        assert_eq!(leg.at(mid), shown);
        assert_eq!(leg.at(mid + duration), 0.0);
        leg.retarget(1.0, linear, Duration::ZERO, mid);
        assert_eq!(leg.at(mid), 1.0);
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
