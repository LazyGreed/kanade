//! Damped spring, closed form, so there is no integrator to jitter. Critically damped
//! by default, `x(t) = target - (A + B t) e^(-wt)` per dimension; with a damping below 1 it is
//! underdamped, `x(t) = target - (A cos(dt) + B sin(dt)) e^(-zwt)` with `d = w sqrt(1 - z^2)`, and
//! passes its target a little and comes back, like macOS's bouncy springs. Only the body's shape
//! bounces; opacity and the Satellites stay critical. Time is always passed in, never read.
//!
//! Dimensions within a `Spring` share a response. `Body` gives width, height and corners their
//! own springs; a critical phase keeps the content handoff monotonic even when geometry bounces.
//! Each leg takes its response from the configured expand, change or collapse timing.

use std::time::{Duration, Instant};

/*
 * from rest, the share of the way still left is (1 + wt) e^(-wt); it falls to 5% at wt = 4.744,
 * so a spring with a given response covers 95% of any move in that time
 */
const RESPONSE_FACTOR: f32 = 4.744;

// Stop asking for frames once the spring is within half a logical pixel and moving slowly.
const SETTLE_DISTANCE: f32 = 0.5;
const SETTLE_SPEED: f32 = 5.0;

// and not before a move from rest would be this close, below one step of 8-bit opacity
const SETTLE_SHARE: f32 = 1.0 / 256.0;

// reduced motion: geometry snaps, only the derived opacity still fades
pub const REDUCED_FADE: Duration = Duration::from_millis(80);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Spring,
    Reduced,
}

// critically damped: the fastest settle that never passes the target
pub const CRITICAL: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring<const N: usize> {
    mode: Mode,

    // the damping ratio legs start with, CRITICAL or below; a leg keeps the one it started with
    damping: f32,

    // of the current leg, from its response; 0 under reduced motion, which never moves
    w: f32,

    // the current leg's damping ratio
    z: f32,

    // the current leg's response; in Reduced mode this is the content fade duration
    response: Duration,

    target: [f32; N],

    // Carried state is returned exactly at the leg's start, without reconstructing it.
    initial_position: [f32; N],
    initial_velocity: [f32; N],

    // the current leg: x(t) = target - (a + b t) e^(-wt), t counted from `start`
    a: [f32; N],
    b: [f32; N],

    // none until the first `to`, a new spring is at rest
    start: Option<Instant>,
}

impl<const N: usize> Spring<N> {
    // at rest on `value`, nothing moves until `to`
    pub fn new(value: [f32; N], mode: Mode) -> Self {
        Self {
            mode,
            damping: CRITICAL,
            w: 0.0,
            z: CRITICAL,
            response: REDUCED_FADE,
            target: value,
            initial_position: value,
            initial_velocity: [0.0; N],
            a: [0.0; N],
            b: [0.0; N],
            start: None,
        }
    }

    // the damping ratio of legs from the next `to` on, clamped to (0.2, CRITICAL)
    pub fn damp(&mut self, damping: f32) {
        self.damping = damping.clamp(0.2, CRITICAL);
    }

    /*
     * each leg starts at the current position and velocity, so retargeting never jumps. reversals
     * do not overshoot, but a closer same-direction target may; a leg aimed at the same target still
     * starts, so content changing in place tracks the motion. `response` covers 95% of the leg, while
     * Reduced snaps geometry and uses it for opacity
     */
    pub fn to(&mut self, target: [f32; N], response: Duration, now: Instant) {
        self.aim(target, response, self.mode, now);
    }

    // Retarget while changing motion mode; sample the old leg before applying the new mode.
    pub fn aim(&mut self, target: [f32; N], response: Duration, mode: Mode, now: Instant) {
        let (position, velocity) = self.sample_in(self.mode, now);
        self.mode = mode;

        self.response = response;
        self.w = if self.mode == Mode::Spring && !response.is_zero() {
            RESPONSE_FACTOR / response.as_secs_f32()
        } else {
            0.0
        };
        self.z = self.damping;

        for i in 0..N {
            self.a[i] = target[i] - position[i];

            self.b[i] = if self.w == 0.0 {
                0.0
            } else if self.critical() {
                // x(0) = target - a, x'(0) = w a - b
                self.w * self.a[i] - velocity[i]
            } else {
                // x(0) = target - a, x'(0) = z w a - d b
                (self.z * self.w * self.a[i] - velocity[i]) / self.damped()
            };
        }

        self.target = target;
        self.initial_position = position;
        self.initial_velocity = velocity;
        self.start = Some(now);
    }

    fn critical(&self) -> bool {
        self.z >= CRITICAL
    }

    // the underdamped leg's angular frequency
    fn damped(&self) -> f32 {
        self.w * (1.0 - self.z * self.z).max(0.0).sqrt()
    }

    // dimension i's way still to go at t, and how fast that shrinks
    fn left(&self, i: usize, t: f32) -> (f32, f32) {
        let (a, b, w, z) = (self.a[i], self.b[i], self.w, self.z);

        if self.critical() {
            let decay = (-w * t).exp();

            // d/dt of -(a + b t) e^(-wt)
            ((a + b * t) * decay, (w * (a + b * t) - b) * decay)
        } else {
            let d = self.damped();
            let decay = (-z * w * t).exp();
            let (sin, cos) = (d * t).sin_cos();

            (
                (a * cos + b * sin) * decay,
                ((z * w * a - b * d) * cos + (z * w * b + a * d) * sin) * decay,
            )
        }
    }

    // at most the share of a move from rest still to go at t
    fn envelope(&self, t: f32) -> f32 {
        if self.critical() {
            (1.0 + self.w * t) * (-self.w * t).exp()
        } else {
            (-self.z * self.w * t).exp() / (1.0 - self.z * self.z).max(1e-4).sqrt()
        }
    }

    // where the current leg is going
    pub fn target(&self) -> [f32; N] {
        self.target
    }

    // the damping ratio the next leg starts with
    pub fn damping(&self) -> f32 {
        self.damping
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn at(&self, now: Instant) -> [f32; N] {
        self.at_in(self.mode, now)
    }

    // the pose this leg shows at `now` if the motion mode were `mode`, without changing the leg;
    // a mode switched mid-leg takes effect on the very next sample, and a leg begun under reduced
    // motion has no trajectory to resume, so it shows its target
    pub fn at_in(&self, mode: Mode, now: Instant) -> [f32; N] {
        self.sample_in(mode, now).0
    }

    pub fn velocity(&self, now: Instant) -> [f32; N] {
        self.velocity_in(self.mode, now)
    }

    pub fn velocity_in(&self, mode: Mode, now: Instant) -> [f32; N] {
        self.sample_in(mode, now).1
    }

    fn sample_in(&self, mode: Mode, now: Instant) -> ([f32; N], [f32; N]) {
        if mode == Mode::Reduced || self.response.is_zero() {
            return (self.target, [0.0; N]);
        }

        // a leg begun under reduced motion has no trajectory to resume: it shows its target
        if self.w == 0.0 {
            return (self.target, [0.0; N]);
        }

        let t = self.elapsed(now);
        if t == 0.0 {
            return (self.initial_position, self.initial_velocity);
        }
        if self.settled_in(mode, now) {
            return (self.target, [0.0; N]);
        }

        let mut position = [0.0; N];
        let mut velocity = [0.0; N];
        for i in 0..N {
            let (left, speed) = self.left(i, t);
            position[i] = self.target[i] - left;
            velocity[i] = speed;
        }
        (position, velocity)
    }

    // false while the view should keep asking for frames
    pub fn settled(&self, now: Instant) -> bool {
        self.settled_in(self.mode, now)
    }

    // whether this leg needs no more frames if the motion mode were `mode`
    pub fn settled_in(&self, mode: Mode, now: Instant) -> bool {
        if self.start.is_none() || self.response.is_zero() {
            return true;
        }

        let t = self.elapsed(now);

        if mode == Mode::Reduced {
            return t >= self.response.as_secs_f32();
        }

        // a leg begun under reduced motion is at its target already, nothing moves until the next aim
        if self.w == 0.0 {
            return true;
        }

        if self.envelope(t) > SETTLE_SHARE {
            return false;
        }

        (0..N).all(|i| {
            let (left, speed) = self.left(i, t);

            left.abs() <= SETTLE_DISTANCE && speed.abs() <= SETTLE_SPEED
        })
    }

    /*
     * Visually at rest: inside half a logical pixel of the target and moving slowly, with no
     * whole-leg envelope. A shape property can stop asking for frames as soon as it is still,
     * while a content phase, whose range is 0 to 1, keeps `settled_in`'s relative gate
     */
    pub fn resting_in(&self, mode: Mode, now: Instant) -> bool {
        if self.start.is_none() || self.response.is_zero() {
            return true;
        }

        let t = self.elapsed(now);

        if mode == Mode::Reduced {
            return t >= self.response.as_secs_f32();
        }

        if self.w == 0.0 {
            return true;
        }

        (0..N).all(|i| {
            let (left, speed) = self.left(i, t);

            left.abs() <= SETTLE_DISTANCE && speed.abs() <= SETTLE_SPEED
        })
    }

    /*
     * 0 when the current leg starts, 1 once it arrives; measured on the dimension that has the
     * furthest to go, and starting over at 0 on every `to`, when the content changes anyway.
     * A leg that goes nowhere runs as a move from rest would, so content still fades in step.
     * Reduced motion: geometry is already there, this fades linearly over the response
     */
    pub fn progress(&self, now: Instant) -> f32 {
        self.progress_in(self.mode, now)
    }

    pub fn progress_in(&self, mode: Mode, now: Instant) -> f32 {
        if self.settled_in(mode, now) {
            return 1.0;
        }

        let t = self.elapsed(now);

        if mode == Mode::Reduced {
            return (t / self.response.as_secs_f32()).clamp(0.0, 1.0);
        }

        // a leg begun under reduced motion has no shape progress to show
        if self.w == 0.0 {
            return 1.0;
        }

        let furthest = (0..N)
            .max_by(|&i, &j| self.a[i].abs().total_cmp(&self.a[j].abs()))
            .filter(|&i| self.a[i] != 0.0);

        let Some(i) = furthest else {
            return (1.0 - self.envelope(t)).clamp(0.0, 1.0);
        };

        (1.0 - self.left(i, t).0 / self.a[i]).clamp(0.0, 1.0)
    }

    fn elapsed(&self, now: Instant) -> f32 {
        self.start.map_or(0.0, |start| {
            now.saturating_duration_since(start).as_secs_f32()
        })
    }
}

impl Spring<1> {
    /// Follow an interactive target without crossing it. Keep compatible velocity,
    /// cover 95% by halfway from rest, and stop at the deadline even after a frame gap.
    pub fn follow_bounded(&mut self, target: f32, duration: Duration, now: Instant) -> f32 {
        let response = duration / 2;
        if self.mode == Mode::Reduced || response.is_zero() {
            *self = Self::new([target], self.mode);
            return target;
        }
        if self
            .start
            .is_some_and(|start| now.saturating_duration_since(start) / 2 >= self.response)
        {
            self.arrive();
        }
        if self.target != [target] || (self.start.is_some() && self.response != response) {
            self.damp(CRITICAL);
            self.to([target], response, now);
            // A critical leg is monotone when velocity lies between zero and w * distance.
            let limit = self.w * self.a[0];
            let velocity = self.initial_velocity[0].clamp(limit.min(0.0), limit.max(0.0));
            self.initial_velocity[0] = velocity;
            self.b[0] = limit - velocity;
            return self.initial_position[0];
        }
        self.at(now)[0]
    }

    // Express a blend from its other endpoint, including its velocity, when two segments trade.
    pub fn complement(&mut self) {
        self.target[0] = 1.0 - self.target[0];
        self.initial_position[0] = 1.0 - self.initial_position[0];
        self.initial_velocity[0] = -self.initial_velocity[0];
        self.a[0] = -self.a[0];
        self.b[0] = -self.b[0];
    }

    /*
     * Ends the leg at its target, at rest, as a spring that never started. A mode change makes
     * the leg describe a trajectory no longer on screen; arriving keeps the pose that shows and
     * lets the next aim start from it, instead of resuming from where the old leg would be
     */
    pub fn arrive(&mut self) {
        *self = Self::new(self.target, self.mode);
    }
}

// Body geometry has separate responses without changing shared Spring consumers such as the Dock.
#[derive(Debug, Clone)]
pub struct Body {
    axes: [Spring<1>; 3],
    phase: Spring<1>,
    mode: Mode,
    settle: Option<Settle>,
}

#[derive(Debug, Clone)]
struct Settle {
    at: Instant,
    axes: [Spring<1>; 3],
}

impl Body {
    pub fn new(value: [f32; 3], mode: Mode) -> Self {
        Self {
            axes: value.map(|value| Spring::new([value], mode)),
            phase: Spring::new([1.0], mode),
            mode,
            settle: None,
        }
    }

    pub fn configure(&mut self, damping: f32, mode: Mode) {
        if self.mode != mode {
            /*
             * the trajectory on screen is no longer the one the legs describe: end them at
             * their targets, so reduced motion snaps now and leaving it starts from what shows
             * rather than resuming from behind it. The next `to` aims from there
             */
            if let Some(settle) = self.settle.take() {
                self.axes = settle.axes;
            }
            for axis in &mut self.axes {
                axis.arrive();
            }
            self.phase.arrive();
        }

        self.mode = mode;
        for axis in &mut self.axes {
            axis.damp(damping);
        }
        if let Some(settle) = &mut self.settle {
            for axis in &mut settle.axes {
                axis.damp(damping);
            }
        }
    }

    pub fn to(&mut self, target: [f32; 3], response: Duration, now: Instant) {
        // A new form supersedes the old waist. First adopt any settle already on screen.
        self.tick(now);
        self.settle = None;
        self.resize(target, response, now);
        self.phase = Spring::new([0.0], self.mode);
        self.phase.to([1.0], response, now);
    }

    // Measurement changes can arrive every frame. Keep the content clock running.
    pub(super) fn resize(&mut self, target: [f32; 3], response: Duration, now: Instant) {
        self.tick(now);
        if self.settled(now) {
            // Start from the exact pose shown at rest, discarding any fractional tail.
            for axis in &mut self.axes {
                let damping = axis.damping();
                axis.arrive();
                axis.damp(damping);
            }
        }
        if response.is_zero() {
            self.settle = None;
        }
        let previous = self.target();
        // Lead along the narrower form's long axis. A side pill opens vertically
        // before pushing inward. Larger changes in depth bend the path more.
        let [width, height, radius] = self.at(now);
        let [w, h, next_radius] = target;
        let upright = if width.min(height) < w.min(h) {
            height > width
        } else {
            h > w
        };
        let (depth, next_depth) = if upright { (width, w) } else { (height, h) };
        let travel = (depth - next_depth).abs() / depth.max(next_depth).max(1.0);
        let lead = 0.92 - 0.10 * travel;
        // Matching spring responses keep a capsule's radius proportional to its
        // depth, including carried velocity. Let card corners trail independently.
        let corners = if radius * 2.0 == depth && next_radius * 2.0 == next_depth {
            1.0
        } else {
            1.06
        };
        let pace = if upright {
            [1.0, lead, corners]
        } else {
            [lead, 1.0, corners]
        };
        for (i, axis) in self.axes.iter_mut().enumerate() {
            if previous[i] == target[i] && !response.is_zero() {
                continue;
            }
            // Reduced geometry snaps, but its heading lasts one unscaled response.
            let duration = match self.mode {
                Mode::Reduced => response,
                Mode::Spring => response.mul_f32(pace[i]),
            };
            axis.aim([target[i]], duration, self.mode, now);
            if let Some(settle) = &mut self.settle {
                // Carry this measurement through the deadline without replacing
                // the prepared trajectories for the untouched dimensions.
                settle.axes[i] = *axis;
            }
        }
    }

    // One content phase, two geometry aims. The settle is prepared at its exact deadline,
    // so skipped frames and an offline replay sample the same trajectory.
    pub fn collapse(&mut self, target: [f32; 3], response: Duration, now: Instant) {
        if self.mode != Mode::Spring || response.is_zero() {
            self.to(target, response, now);
            return;
        }
        let mut waist = target;
        let along = usize::from(target[1] > target[0]);
        waist[along] -= (target[along] * 0.025).min(5.0);
        self.to(waist, response, now);
        let at = now + response.mul_f32(0.68);
        let mut axes = self.axes;
        for (axis, target) in axes.iter_mut().zip(target) {
            axis.damp(CRITICAL);
            axis.aim([target], response.mul_f32(0.58), self.mode, at);
        }
        self.settle = Some(Settle { at, axes });
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.settle.as_ref().map(|settle| settle.at)
    }

    pub fn tick(&mut self, now: Instant) {
        if let Some(settle) = self.settle.take_if(|settle| settle.at <= now) {
            self.axes = settle.axes;
        }
    }

    fn axes(&self, now: Instant) -> &[Spring<1>; 3] {
        self.settle
            .as_ref()
            .filter(|settle| settle.at <= now)
            .map_or(&self.axes, |settle| &settle.axes)
    }

    pub fn at(&self, now: Instant) -> [f32; 3] {
        // A fractional spring tail would round the input area outward by a pixel.
        if self.settled(now) {
            return self.target();
        }

        std::array::from_fn(|i| self.axes(now)[i].at_in(self.mode, now)[0])
    }

    pub fn target(&self) -> [f32; 3] {
        let axes = self
            .settle
            .as_ref()
            .map_or(&self.axes, |settle| &settle.axes);
        std::array::from_fn(|i| axes[i].target()[0])
    }

    pub fn velocity(&self, now: Instant) -> [f32; 3] {
        if self.settled(now) {
            return [0.0; 3];
        }

        std::array::from_fn(|i| self.axes(now)[i].velocity_in(self.mode, now)[0])
    }

    pub fn progress(&self, now: Instant) -> f32 {
        // At one response the critical phase has reached 95%, past the last
        // fade stop. Only moving geometry should request frames after that.
        if self.phase.elapsed(now) >= self.phase.response.as_secs_f32() {
            1.0
        } else {
            self.phase.progress_in(self.mode, now)
        }
    }

    pub fn settled(&self, now: Instant) -> bool {
        self.next_due().is_none_or(|due| due <= now)
            && self.progress(now) >= 1.0
            && self
                .axes(now)
                .iter()
                .all(|axis| axis.resting_in(self.mode, now))
    }
}

/// Tactile press-scale spring: compresses cleanly toward `PRESS_COMPRESS` on pointer down
/// (critically damped for immediate grounded feel) and rebounds to `1.0` on release with
/// subtle elastic pop, preserving velocity across mid-flight interrupts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Press {
    scale: Spring<1>,
}

#[allow(dead_code)]
impl Press {
    pub fn new(mode: Mode) -> Self {
        Self {
            scale: Spring::new([1.0], mode),
        }
    }

    #[allow(dead_code)]
    pub fn set_mode(&mut self, mode: Mode, now: Instant) {
        if self.scale.mode() != mode {
            let target = if mode == Mode::Reduced {
                [1.0]
            } else {
                self.scale.target()
            };
            self.scale.damp(CRITICAL);
            self.scale.aim(target, Duration::ZERO, mode, now);
        }
    }

    pub fn press(&mut self, now: Instant) {
        if self.scale.mode() == Mode::Reduced {
            return;
        }
        self.scale.damp(CRITICAL);
        self.scale.to(
            [super::timings::PRESS_COMPRESS],
            super::timings::PRESS_DOWN,
            now,
        );
    }

    pub fn release(&mut self, now: Instant) {
        if self.scale.mode() == Mode::Reduced {
            return;
        }
        self.scale.damp(super::timings::PRESS_RELEASE_DAMPING);
        self.scale.to([1.0], super::timings::PRESS_RELEASE, now);
    }

    pub fn scale(&self, now: Instant) -> f32 {
        if self.scale.mode() == Mode::Reduced {
            1.0
        } else {
            self.scale.at(now)[0]
        }
    }

    pub fn velocity(&self, now: Instant) -> f32 {
        if self.scale.mode() == Mode::Reduced {
            0.0
        } else {
            self.scale.velocity(now)[0]
        }
    }

    pub fn settled(&self, now: Instant) -> bool {
        self.scale.mode() == Mode::Reduced || self.scale.settled(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn bounded_retarget_preserves_safe_velocity_and_limits_shorter_moves() {
        let now = Instant::now();
        let mut spring = Spring::new([0.0], Mode::Spring);
        spring.follow_bounded(100.0, ms(180), now);
        let mid = now + ms(20);
        let [speed] = spring.velocity(mid);
        assert!(speed > 0.0);
        let shown = spring.follow_bounded(200.0, ms(180), mid);
        assert_eq!(spring.velocity(mid), [speed]);
        let closer = shown + 1.0;
        assert_eq!(spring.follow_bounded(closer, ms(180), mid), shown);
        let mut last = shown;
        for tick in 1..=180 {
            let value = spring.follow_bounded(closer, ms(180), mid + ms(tick));
            assert!((last..=closer).contains(&value));
            last = value;
        }
        assert_eq!(last, closer);
    }

    #[test]
    fn bounded_opacity_reverses_monotonically_and_respects_speed() {
        let now = Instant::now();
        let mut spring = Spring::new([0.0], Mode::Spring);
        spring.follow_bounded(1.0, ms(180), now);
        let mid = now + ms(45);
        let mut last = spring.follow_bounded(1.0, ms(180), mid);
        assert!(last > 0.0 && last < 1.0);
        assert_eq!(spring.follow_bounded(0.0, ms(90), mid), last);
        for tick in 1..=90 {
            let value = spring.follow_bounded(0.0, ms(90), mid + ms(tick));
            assert!((0.0..=last).contains(&value));
            last = value;
        }
        assert_eq!(last, 0.0);
    }

    #[test]
    fn a_content_only_change_stops_asking_for_frames_at_the_response() {
        for mode in [Mode::Spring, Mode::Reduced] {
            let now = Instant::now();
            let target = [220.0, 38.0, 19.0];
            let mut body = Body::new(target, mode);
            body.to(target, ms(120), now);
            assert!(!body.settled(now + ms(50)));
            assert!(body.settled(now + ms(120)));
            assert_eq!(body.progress(now + ms(120)), 1.0);
        }
    }

    #[test]
    fn a_settled_body_shows_the_exact_target_before_the_axis_finishes() {
        let start = Instant::now();
        let target = [220.0, 38.0, 19.0];
        let mut body = Body::new([220.0, 39.0, 19.0], Mode::Spring);
        body.to(target, ms(120), start);

        let before = start + ms(119);
        assert!(!body.settled(before));
        assert_eq!(body.at(before)[1], body.axes[1].at(before)[0]);

        let rest = start + ms(120);
        assert!(body.settled(rest));
        assert!(body.axes[1].at(rest)[0] > target[1]);
        assert_eq!(body.at(rest), target);
        let velocity = body.velocity(rest);

        body.configure(0.72, Mode::Spring);
        body.to([300.0, 38.0, 19.0], ms(120), rest);
        assert_eq!(body.at(rest), target);
        assert_eq!(velocity, [0.0; 3]);
        assert_eq!(body.velocity(rest), velocity);
        assert!(body.axes.iter().all(|axis| axis.damping() == 0.72));
        for elapsed in 1..=240 {
            assert_eq!(body.at(rest + ms(elapsed))[1], target[1]);
        }
    }

    #[test]
    fn repeated_measurements_keep_the_original_content_clock() {
        for mode in [Mode::Spring, Mode::Reduced] {
            let start = Instant::now();
            let mut body = Body::new([100.0, 30.0, 12.0], mode);
            body.to([220.0, 60.0, 18.0], ms(100), start);
            let reference = body.clone();
            for step in 1..=12 {
                let at = start + ms(step * 10);
                body.resize([220.0 + step as f32, 60.0, 18.0], ms(100), at);
                assert_eq!(body.progress(at), reference.progress(at));
            }
            assert!(body.settled(start + ms(1000)));
        }
    }

    #[test]
    fn width_measurements_leave_the_other_axes_on_their_original_trajectory() {
        let start = Instant::now();
        let mut body = Body::new([100.0, 30.0, 12.0], Mode::Spring);
        body.to([220.0, 60.0, 18.0], ms(150), start);
        let reference = body.clone();
        body.resize([240.0, 60.0, 18.0], ms(80), start + ms(40));
        let at = start + ms(100);
        assert_eq!(body.at(at)[1..], reference.at(at)[1..]);
        assert_eq!(body.velocity(at)[1..], reference.velocity(at)[1..]);
    }

    #[test]
    fn reduced_measurements_snap_without_extending_the_fade() {
        let start = Instant::now();
        let mut body = Body::new([100.0, 30.0, 12.0], Mode::Reduced);
        body.to([220.0, 60.0, 18.0], ms(80), start);
        let at = start + ms(60);
        let target = [280.0, 60.0, 18.0];
        body.resize(target, ms(80), at);
        assert_eq!(body.at(at), target);
        assert_eq!(body.velocity(at), [0.0; 3]);
        assert_eq!(body.progress(start + ms(80)), 1.0);

        // The heading lasts one response from the last changed measurement.
        body.resize(target, ms(80), at + ms(40));
        assert!(!body.settled(at + ms(79)));
        assert!(body.settled(at + ms(80)));
    }

    // a leg turned around, or aimed elsewhere, at any point of its way starts from where it is, as fast as it moves
    #[test]
    fn a_new_leg_keeps_position_and_velocity() {
        for damping in [CRITICAL, 0.72] {
            for share in [25, 50, 75] {
                let start = Instant::now();
                let mut spring = Spring::new([0.0, 0.0], Mode::Spring);

                spring.damp(damping);
                spring.to([200.0, 100.0], ms(180), start);

                let now = start + ms(180 * share / 100);
                let (position, velocity) = (spring.at(now), spring.velocity(now));

                spring.to([0.0, 0.0], ms(180), now);

                for i in 0..2 {
                    assert!((spring.at(now)[i] - position[i]).abs() < 1e-3);
                    assert!((spring.velocity(now)[i] - velocity[i]).abs() < 1e-2);
                }
            }
        }
    }

    #[test]
    fn body_retarget_preserves_every_axis_and_settles() {
        let start = Instant::now();
        let mut body = Body::new([100.0, 30.0, 15.0], Mode::Spring);
        body.configure(0.72, Mode::Spring);
        body.to([500.0, 400.0, 28.0], ms(180), start);
        for elapsed in [40, 80, 120] {
            let now = start + ms(elapsed);
            let position = body.at(now);
            let velocity = body.velocity(now);
            body.to([200.0, 50.0, 25.0], ms(140), now);
            for i in 0..3 {
                assert!((body.at(now)[i] - position[i]).abs() < 1e-3);
                assert!((body.velocity(now)[i] - velocity[i]).abs() < 1e-2);
            }
        }
        let settled = start + ms(2000);
        assert!(body.settled(settled));
        assert_eq!(body.at(settled), body.target());
        assert_eq!(body.velocity(settled), [0.0; 3]);
    }

    #[test]
    fn a_motion_mode_switch_takes_effect_on_the_leg_in_flight() {
        let start = Instant::now();
        let target = [400.0, 200.0, 28.0];
        let mut body = Body::new([100.0, 30.0, 15.0], Mode::Spring);
        body.configure(0.72, Mode::Spring);
        body.to(target, ms(200), start);

        let mid = start + ms(60);
        assert_ne!(body.at(mid), target);
        assert!(!body.settled(mid));

        // reduced motion applies now, not at the next morph
        body.configure(0.72, Mode::Reduced);
        assert_eq!(body.at(mid), target);
        assert_eq!(body.velocity(mid), [0.0; 3]);
        assert_eq!(body.progress(mid), 1.0);

        // and leaving it starts from what shows, not from where the old leg would be
        body.configure(0.72, Mode::Spring);
        assert_eq!(body.at(mid), target);
        assert!(body.settled(mid));

        // a later change springs again from there
        let next = [120.0, 40.0, 19.0];
        body.to(next, ms(200), mid);
        assert_ne!(body.at(mid + ms(20)), next);
        assert_eq!(body.at(mid + ms(2000)), next);
        assert!(body.settled(mid + ms(2000)));
    }

    #[test]
    fn a_shape_property_rests_before_its_whole_leg_envelope_does() {
        let start = Instant::now();
        let mut spring = Spring::new([0.0], Mode::Spring);
        spring.to([10.0], ms(200), start);

        let first = |rest: &dyn Fn(Instant) -> bool| {
            (0..2000)
                .map(|elapsed| start + ms(elapsed))
                .find(|&now| rest(now))
                .expect("settles within 2 s")
        };

        let resting = first(&|now| spring.resting_in(Mode::Spring, now));
        let settled = first(&|now| spring.settled_in(Mode::Spring, now));

        assert!(resting < settled, "{resting:?} vs {settled:?}");

        // where it rests it is subpixel and slow, so stopping cannot show a jump
        let elapsed = resting.saturating_duration_since(start).as_secs_f32();
        let (left, speed) = spring.left(0, elapsed);
        assert!(left.abs() <= SETTLE_DISTANCE && speed.abs() <= SETTLE_SPEED);
    }

    #[test]
    fn switching_motion_during_collapse_reaches_the_final_shape() {
        let now = Instant::now();
        let target = [120.0, 38.0, 19.0];
        let mut body = Body::new([400.0, 250.0, 32.0], Mode::Spring);
        body.collapse(target, ms(200), now);
        let mid = now + ms(60);
        assert!(mid < body.next_due().unwrap());

        body.configure(0.94, Mode::Reduced);
        assert_eq!(body.target(), target);
        assert_eq!(body.at(mid), target);
        assert!(body.settled(mid));
        assert!(body.next_due().is_none());
    }

    #[test]
    fn collapse_handoff_is_clock_exact_and_interruptible() {
        let start = Instant::now();
        let target = [120.0, 38.0, 19.0];
        let mut body = Body::new([400.0, 250.0, 32.0], Mode::Spring);
        body.configure(0.94, Mode::Spring);
        body.collapse(target, ms(200), start);
        let due = body.next_due().unwrap();
        assert_eq!(body.target(), target);
        assert!(!body.settled(start));
        let mut replay = body.clone();
        replay.tick(due);
        for now in [due - ms(1), due, due + ms(1), start + ms(220)] {
            let mut interrupted = body.clone();
            let pose = interrupted.at(now);
            let speed = interrupted.velocity(now);
            interrupted.configure(0.72, Mode::Spring);
            interrupted.to([280.0, 52.0, 26.0], ms(180), now);
            assert_eq!(interrupted.next_due(), None);
            assert_eq!(interrupted.target(), [280.0, 52.0, 26.0]);
            for i in 0..3 {
                assert!((interrupted.at(now)[i] - pose[i]).abs() < 1e-3);
                assert!((interrupted.velocity(now)[i] - speed[i]).abs() < 1e-2);
            }
        }
        let mut phase = 0.0;
        for elapsed in 0..1000 {
            let now = start + ms(elapsed);
            assert!(body.progress(now) >= phase);
            phase = body.progress(now);
            if now >= due {
                assert_eq!(body.at(now), replay.at(now));
            }
        }
        body.tick(start + ms(1000));
        assert_eq!(body.next_due(), None);
        assert!(body.settled(start + ms(1000)));
        assert_eq!(body.at(start + ms(1000)), target);
        for (mode, response) in [(Mode::Reduced, ms(200)), (Mode::Spring, Duration::ZERO)] {
            let mut body = Body::new([400.0, 250.0, 32.0], mode);
            body.collapse(target, response, start);
            assert_eq!(body.next_due(), None);
            assert_eq!(body.at(start), target);
        }
    }

    #[test]
    fn upright_and_horizontal_openings_mirror_and_keep_momentum_on_reversal() {
        let start = Instant::now();
        let mut flat = Body::new([148.0, 34.0, 17.0], Mode::Spring);
        let mut side = Body::new([34.0, 148.0, 17.0], Mode::Spring);
        flat.to([440.0, 330.0, 32.0], ms(150), start);
        side.to([330.0, 440.0, 32.0], ms(150), start);
        let at = start + ms(45);
        let [w, h, r] = flat.at(at);
        assert_eq!(side.at(at), [h, w, r]);
        assert!((w - 148.0) / 292.0 > (h - 34.0) / 296.0 + 0.08);
        let velocity = side.velocity(at);
        let rest = [34.0, 148.0, 17.0];
        side.collapse(rest, ms(136), at);
        assert_eq!(side.at(at), [h, w, r]);
        assert_eq!(side.velocity(at), velocity);
        let end = at + ms(750);
        assert!(side.settled(end));
        assert_eq!(side.at(end), rest);
        assert_eq!(side.velocity(end), [0.0; 3]);
    }

    #[test]
    fn pill_corners_follow_the_short_axis_through_a_reversal() {
        let start = Instant::now();
        for upright in [false, true] {
            let pill = |length, depth| {
                if upright {
                    [depth, length, depth * 0.5]
                } else {
                    [length, depth, depth * 0.5]
                }
            };
            let compact = pill(220.0, 38.0);
            let mut body = Body::new(compact, Mode::Spring);
            body.configure(0.69, Mode::Spring);
            body.to(pill(300.0, 54.0), ms(150), start);
            for elapsed in 0..=600 {
                let now = start + ms(elapsed);
                let pose = body.at(now);
                let velocity = body.velocity(now);
                if elapsed == 42 {
                    body.to(pill(300.0, 38.0), ms(150), now);
                    assert_eq!(body.at(now), pose);
                    assert_eq!(body.velocity(now), velocity);
                }
                assert!((pose[2] - pose[0].min(pose[1]) * 0.5).abs() < 0.01);
            }
            assert_eq!(body.at(start + ms(600))[2], 19.0);
        }
    }

    #[test]
    fn measurements_during_collapse_keep_the_other_axes_settling_on_schedule() {
        let start = Instant::now();
        let mut body = Body::new([440.0, 330.0, 32.0], Mode::Spring);
        body.configure(0.97, Mode::Spring);
        body.collapse([220.0, 38.0, 19.0], ms(136), start);
        let original = body.clone();
        let due = body.next_due().unwrap();
        let target = [260.0, 38.0, 19.0];
        let change = due - ms(20);
        body.resize(target, ms(150), change);
        assert_eq!(body.at(change), original.at(change));
        assert_eq!(body.velocity(change), original.velocity(change));
        assert_eq!(body.target(), target);
        assert_eq!(body.next_due(), Some(due));
        let mut snap = body.clone();
        snap.resize(target, Duration::ZERO, change);
        assert_eq!(snap.next_due(), None);
        assert_eq!(snap.at(change), target);
        assert_eq!(snap.velocity(due), [0.0; 3]);

        let replay = body.clone();
        body.tick(due);
        for now in [due, due + ms(20), due + ms(65)] {
            assert_eq!(body.at(now), replay.at(now));
            assert_eq!(body.at(now)[1..], original.at(now)[1..]);
            assert_eq!(body.velocity(now)[1..], original.velocity(now)[1..]);
            assert_eq!(body.progress(now), original.progress(now));
        }
        assert_eq!(body.at(start + ms(800)), target);
    }

    #[test]
    fn body_axes_arrive_in_order_while_content_progress_stays_monotonic() {
        let start = Instant::now();
        let mut body = Body::new([0.0; 3], Mode::Spring);
        body.to([1.0; 3], ms(180), start);
        let position = body.at(start + ms(60));
        assert!(position[0] > position[1] && position[1] > position[2]);
        body.configure(0.72, Mode::Spring);
        body.to([0.0; 3], ms(180), start + ms(60));
        let mut last = 0.0;
        for elapsed in 60..1000 {
            let progress = body.progress(start + ms(elapsed));
            assert!(progress >= last);
            last = progress;
        }
        assert_eq!(last, 1.0);
    }

    #[test]
    fn swapping_segment_endpoints_preserves_pose_and_speed() {
        let start = Instant::now();
        let mut swap = Spring::new([1.0], Mode::Spring);
        swap.to([0.0], ms(180), start);
        let now = start + ms(60);
        let position = swap.at(now)[0];
        let velocity = swap.velocity(now)[0];
        swap.complement();
        swap.aim([0.0], ms(180), Mode::Spring, now);
        assert!((swap.at(now)[0] - (1.0 - position)).abs() < 1e-6);
        assert!((swap.velocity(now)[0] + velocity).abs() < 1e-5);
    }

    #[test]
    fn expand_spring_has_dynamic_island_overshoot_and_settles_subpixel() {
        let start = Instant::now();
        let timings = super::super::timings::Timings::default();
        let mut spring = Spring::new([148.0], Mode::Spring);
        spring.damp(timings.damping);
        let target = 440.0;
        let delta = target - 148.0;
        spring.to([target], timings.expand, start);

        let mut peak = 148.0_f32;
        let mut settled_at = None;
        for elapsed in 1..=800 {
            let now = start + ms(elapsed);
            let value = spring.at(now)[0];
            peak = peak.max(value);
            if settled_at.is_none() && spring.settled(now) {
                settled_at = Some(elapsed);
            }
        }

        let overshoot = (peak - target) / delta;
        assert!(
            (0.04..=0.06).contains(&overshoot),
            "expected 4-6% Dynamic Island overshoot, got {:.2}%",
            overshoot * 100.0
        );
        let settled_ms = settled_at.expect("spring should settle within 800ms");
        assert!(settled_ms <= 600, "settled too slowly at {settled_ms}ms");
        assert_eq!(spring.at(start + ms(settled_ms)), [target]);
        assert_eq!(spring.velocity(start + ms(settled_ms)), [0.0]);
    }

    #[test]
    fn collapse_settles_critically_without_secondary_overshoot() {
        let start = Instant::now();
        let timings = super::super::timings::Timings::default();
        let target = [148.0, 34.0, 17.0];
        let mut body = Body::new([440.0, 330.0, 38.0], Mode::Spring);
        body.configure(timings.closing_damping(), Mode::Spring);
        body.collapse(target, timings.collapse, start);

        let due = body.next_due().unwrap();
        let mut crossed_target = false;
        let mut max_after_cross = target[0];
        for elapsed in 0..=800 {
            let now = start + ms(elapsed);
            let width = body.at(now)[0];
            if now >= due && width <= target[0] {
                crossed_target = true;
            }
            if crossed_target {
                max_after_cross = max_after_cross.max(width);
            }
        }
        assert!(
            max_after_cross <= target[0] + 0.5,
            "collapse should settle critically without bouncing back past target, peaked at {max_after_cross}"
        );
        assert!(body.settled(start + ms(700)));
        assert_eq!(body.at(start + ms(700)), target);
    }

    #[test]
    fn press_compresses_tactilely_and_rebounds_with_velocity_preservation() {
        let start = Instant::now();
        let mut press = Press::new(Mode::Spring);
        assert!(press.settled(start));
        assert_eq!(press.scale(start), 1.0);

        press.press(start);
        let mid_down = start + ms(25);
        let down_scale = press.scale(mid_down);
        let down_vel = press.velocity(mid_down);
        assert!(down_scale < 1.0 && down_scale > super::super::timings::PRESS_COMPRESS);
        assert!(down_vel < 0.0);

        // Release mid-compression: position and velocity must be preserved at handoff.
        press.release(mid_down);
        assert!((press.scale(mid_down) - down_scale).abs() < 1e-6);
        assert!((press.velocity(mid_down) - down_vel).abs() < 1e-5);

        let mut peak = 0.0_f32;
        for elapsed in 1..=600 {
            peak = peak.max(press.scale(mid_down + ms(elapsed)));
        }
        assert!(peak > 1.0, "release should rebound slightly past 1.0");
        assert!(press.settled(mid_down + ms(600)));
        assert_eq!(press.scale(mid_down + ms(600)), 1.0);

        // Reduced motion never scales.
        let mut reduced = Press::new(Mode::Reduced);
        reduced.press(start);
        assert_eq!(reduced.scale(start + ms(25)), 1.0);
        assert!(reduced.settled(start + ms(25)));
    }
}
