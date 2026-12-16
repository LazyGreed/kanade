use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use kanade_runtime::{Rectangle, clock, request_frame};

use crate::config;
use crate::island::motion::{CRITICAL, Mode, Spring};
use crate::island::timings::{
    PRESS_COMPRESS, PRESS_DOWN, PRESS_RELEASE, PRESS_RELEASE_DAMPING, Timings,
};

#[derive(Default)]
struct Motion {
    hover: HashMap<String, Spring<1>>,
    values: HashMap<String, Spring<1>>,
    presses: HashMap<String, Spring<1>>,
    focus: Option<(u64, Spring<1>)>,
}

thread_local! {
    static MOTION: RefCell<Motion> = RefCell::default();
}

pub(super) fn clear() {
    MOTION.take();
}

fn sample(spring: &mut Spring<1>, target: f32, timings: Timings, now: Instant) -> (f32, bool) {
    if timings.motion == Mode::Reduced {
        *spring = Spring::new([target], Mode::Reduced);
    } else if spring.target() != [target] {
        let response = if target > spring.target()[0] {
            timings.expand
        } else {
            timings.collapse
        };
        spring.damp(timings.damping);
        spring.aim([target], response, timings.motion, now);
    }
    if spring.settled(now) {
        (target, false)
    } else {
        (spring.at(now)[0].clamp(0.0, 1.0), true)
    }
}

fn draw(spring: &mut Spring<1>, target: f32) -> f32 {
    let (pose, moving) = sample(
        spring,
        target,
        config::get().animation_timings(),
        clock::now(),
    );
    if moving {
        request_frame();
    }
    pose
}

pub(super) fn hover(id: &str, inside: bool) -> f32 {
    MOTION.with_borrow_mut(|motion| {
        let spring = match motion.hover.get_mut(id) {
            Some(spring) => spring,
            None if !inside => return 0.0,
            None => motion
                .hover
                .entry(id.to_owned())
                .or_insert_with(|| Spring::new([0.0], Mode::Spring)),
        };
        let pose = draw(spring, f32::from(inside));
        if !inside && spring.settled(clock::now()) {
            motion.hover.remove(id);
        }
        pose
    })
}

pub(super) fn value(id: &str, target: f32) -> f32 {
    MOTION.with_borrow_mut(|motion| {
        let spring = motion
            .values
            .entry(id.to_owned())
            .or_insert_with(|| Spring::new([target], Mode::Spring));
        draw(spring, target)
    })
}

pub(super) fn focus(token: u64) -> f32 {
    MOTION.with_borrow_mut(|motion| {
        let (arrival, spring) = motion
            .focus
            .get_or_insert_with(|| (token, Spring::new([0.0], Mode::Spring)));
        if *arrival != token {
            *arrival = token;
            *spring = Spring::new([0.0], Mode::Spring);
        }
        draw(spring, 1.0)
    })
}

fn aim_press(spring: &mut Spring<1>, down: bool, config: &config::Config, now: Instant) {
    let (target, duration, damping) = if down {
        (PRESS_COMPRESS, PRESS_DOWN, CRITICAL)
    } else {
        (1.0, PRESS_RELEASE, PRESS_RELEASE_DAMPING)
    };
    if spring.target() != [target] {
        spring.damp(damping);
        spring.aim(
            [target],
            config.animation_duration(duration),
            config.island.motion,
            now,
        );
    }
}

fn press(id: &str, down: bool) {
    MOTION.with_borrow_mut(|motion| {
        let config = config::get();
        if config.island.motion == Mode::Reduced {
            motion.presses.remove(id);
            return;
        }
        let spring = match motion.presses.get_mut(id) {
            Some(spring) => spring,
            None if !down => return,
            None => motion
                .presses
                .entry(id.to_owned())
                .or_insert_with(|| Spring::new([1.0], config.island.motion)),
        };
        aim_press(spring, down, &config, clock::now());
        request_frame();
    });
}

// A transform on the click target would shrink its hit area under the pointer.
pub(super) fn tactile(control: Rectangle, id: &str) -> Rectangle {
    let opacity = MOTION.with_borrow_mut(|motion| {
        let press = motion.presses.get_mut(id)?;
        let now = clock::now();
        if config::get().island.motion == Mode::Reduced {
            motion.presses.remove(id);
            return None;
        }
        let scale = press.at(now)[0];
        if !press.settled(now) {
            request_frame();
        } else if press.target() == [1.0] {
            motion.presses.remove(id);
        }
        Some((1.0 - (1.0 - scale) * 5.0).clamp(0.0, 1.0))
    });
    let control = if let Some(alpha) = opacity {
        control.opacity(alpha)
    } else {
        control
    };
    let start = std::rc::Rc::<str>::from(id);
    let end = start.clone();
    control.on_click_drag(
        move || press(&start, true),
        |_, _| {},
        move |_| {
            press(&end, false);
            false
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn press_and_release_follow_animation_speed() {
        let start = Instant::now();
        let poses = |animation_speed, elapsed| {
            let config = config::Config {
                animation_speed,
                ..Default::default()
            };
            let mut spring = Spring::new([1.0], config.island.motion);
            aim_press(&mut spring, true, &config, start);
            let mid = start + Duration::from_millis(elapsed);
            let pressed = spring.at(mid)[0];
            aim_press(&mut spring, false, &config, mid);
            assert_eq!(spring.at(mid)[0], pressed);
            let released = spring.at(mid + Duration::from_millis(elapsed))[0];
            [pressed, released]
        };
        let normal = poses(100, 40);
        let fast = poses(200, 20);
        for (a, b) in normal.into_iter().zip(fast) {
            assert!((a - b).abs() < 1e-6);
        }
        assert!(normal[0] < 1.0 && normal[1] > normal[0]);
    }

    #[test]
    fn controls_reverse_from_the_displayed_position_and_rest() {
        let start = Instant::now();
        let mid = start + Duration::from_millis(40);
        let timings = Timings::default();
        let mut spring = Spring::new([0.0], timings.motion);
        assert_eq!(sample(&mut spring, 0.0, timings, start), (0.0, false));
        assert_eq!(sample(&mut spring, 1.0, timings, start), (0.0, true));
        let (pose, moving) = sample(&mut spring, 1.0, timings, mid);
        assert!(moving && pose > 0.0 && pose < 1.0);
        assert_eq!(sample(&mut spring, 0.0, timings, mid), (pose, true));
        assert_eq!(
            sample(&mut spring, 0.0, timings, mid + Duration::from_secs(1)),
            (0.0, false)
        );
    }

    #[test]
    fn reduced_motion_cancels_an_interrupted_change() {
        let now = Instant::now();
        let timings = Timings::default();
        let mut spring = Spring::new([1.0], timings.motion);
        assert!(sample(&mut spring, 0.0, timings, now).1);
        let reduced = Timings {
            motion: Mode::Reduced,
            ..timings
        };
        assert_eq!(sample(&mut spring, 0.4, reduced, now), (0.4, false));
        assert_eq!(sample(&mut spring, 0.4, timings, now), (0.4, false));
    }
}
