//! Presentation state lasts only while the same control is being drawn in this visit.
use std::cell::RefCell;
use std::time::Instant;

use kanade_runtime::{clock, request_frame};

use super::{Slider, Tile};
use crate::island::motion::{Mode, Spring};
use crate::island::timings::Timings;
use crate::sources::audio::Node;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Control {
    Tile(Tile),
    Thumb(Slider),
    Route(Node),
}

struct Entry {
    control: Control,
    spring: Spring<1>,
    since: Instant,
    seen: bool,
}

#[derive(Default)]
struct Motion {
    visit: Option<u64>,
    entries: Vec<Entry>,
}

impl Motion {
    fn begin(&mut self, visit: Option<u64>) {
        if visit.is_none() || self.visit != visit {
            self.entries.clear();
            self.visit = visit;
        }
        self.entries
            .retain_mut(|entry| std::mem::take(&mut entry.seen));
    }

    fn sample(
        &mut self,
        control: Control,
        target: f32,
        timings: Timings,
        now: Instant,
    ) -> (f32, bool) {
        if self.visit.is_none() {
            return (target, false);
        }
        let entry = match self
            .entries
            .iter_mut()
            .find(|entry| entry.control == control)
        {
            Some(entry) => entry,
            None => {
                // A picker can open with its disclosure already scrolled out of sight.
                let initial = if matches!(control, Control::Route(_)) {
                    0.0
                } else {
                    target
                };
                self.entries.push(Entry {
                    control,
                    spring: Spring::new([initial], timings.motion),
                    since: Instant::now(),
                    seen: true,
                });
                self.entries.last_mut().unwrap()
            }
        };
        entry.seen = true;
        let spring = &mut entry.spring;
        if timings.motion == Mode::Reduced {
            *spring = Spring::new([target], Mode::Reduced);
        } else if spring.target() != [target] {
            let response = if target > spring.target()[0] {
                timings.expand
            } else {
                timings.collapse
            };
            spring.aim([target], response, timings.motion, now);
        }
        (spring.at(now)[0].clamp(0.0, 1.0), !spring.settled(now))
    }
}

thread_local! {
    static MOTION: RefCell<Motion> = RefCell::default();
}

pub(super) fn begin(visit: Option<u64>) {
    MOTION.with_borrow_mut(|motion| motion.begin(visit));
}

pub(super) fn thumb(slider: Slider, ring: bool) -> f32 {
    // Media and the mixer share ASKED. Only pulse for input received while this capsule was visible.
    let control = Control::Thumb(slider);
    let since = MOTION.with_borrow(|motion| {
        motion
            .entries
            .iter()
            .find(|entry| entry.control == control)
            .map(|entry| entry.since)
    });
    sample(control, slider.thumb_target(ring, since))
}

pub(super) fn sample(control: Control, target: f32) -> f32 {
    let timings = crate::config::get().animation_timings();
    let (value, moving) =
        MOTION.with_borrow_mut(|motion| motion.sample(control, target, timings, clock::now()));
    if moving {
        request_frame();
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn first_draw_and_returning_controls_start_at_rest() {
        let mut motion = Motion::default();
        let now = Instant::now();
        let timings = Timings::default();
        let tile = Control::Tile(Tile::Wifi);
        motion.begin(Some(1));
        assert_eq!(motion.sample(tile, 1.0, timings, now), (1.0, false));
        motion.begin(Some(1));
        // Disabled or hidden for one draw.
        motion.begin(Some(1));
        assert_eq!(motion.sample(tile, 0.0, timings, now), (0.0, false));
        motion.begin(Some(2));
        assert_eq!(motion.sample(tile, 1.0, timings, now), (1.0, false));
        motion.begin(None);
        assert_eq!(motion.sample(tile, 0.0, timings, now), (0.0, false));
    }

    #[test]
    fn reversing_controls_keep_their_pose_and_stop_requesting_frames() {
        let timings = Timings::default();
        let start = Instant::now();
        let mid = start + Duration::from_millis(45);
        let end = start + Duration::from_secs(1);
        let mut motion = Motion::default();
        motion.begin(Some(1));
        for control in [
            Control::Tile(Tile::Dnd),
            Control::Thumb(Slider::Brightness),
            Control::Route(Node::of(1)),
        ] {
            motion.sample(control, 0.0, timings, start);
            assert_eq!(motion.sample(control, 1.0, timings, start), (0.0, true));
            let (pose, moving) = motion.sample(control, 1.0, timings, mid);
            assert!(moving && pose > 0.0 && pose < 1.0);
            assert_eq!(motion.sample(control, 0.0, timings, mid), (pose, true));
            assert_eq!(motion.sample(control, 0.0, timings, end), (0.0, false));
        }
    }

    #[test]
    fn reduced_motion_cancels_a_reveal_without_resuming_it() {
        let mut motion = Motion::default();
        motion.begin(Some(1));
        let normal = Timings::default();
        let reduced = Timings {
            motion: Mode::Reduced,
            ..normal
        };
        let route = Control::Route(Node::of(7));
        let now = Instant::now();
        assert_eq!(motion.sample(route, 1.0, normal, now), (0.0, true));
        assert_eq!(motion.sample(route, 1.0, reduced, now), (1.0, false));
        assert_eq!(motion.sample(route, 1.0, normal, now), (1.0, false));
        assert_eq!(motion.sample(route, 0.0, reduced, now), (0.0, false));
    }
}
