//! `island.autohide`: an idle Island slides out past its edge, as macOS's autohidden menu bar, and
//! back as the pointer touches the edge under it or anything shows on it. Idle is at Rest, with no
//! Satellite or Banner, nothing pinned, outside niri's overview, and the pointer away a moment. The
//! Island does not hide while something captures. The slide is a spring of the Island's
//! motion, so it bounces as the body does and snaps under reduced motion. The Dock autohides alike,
//! and shares how long it takes.

use std::collections::HashMap;
use std::sync::{Condvar, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::service::Service;
use kanade_runtime::{Monitors, MutexExt};

use crate::config;
use crate::island::geometry::{self, Canvas, Edge, Hang, Rect};
use crate::island::motion::{CRITICAL, Mode, Spring};

// it comes out after a brief edge dwell, and goes once the pointer has been away DELAY
pub const SHOW: Duration = Duration::from_millis(320);
pub const HIDE: Duration = Duration::from_millis(260);
pub const DELAY: Duration = Duration::from_millis(380);

// brief dwell on the screen edge while hidden so accidental cursor brushes do not pop it out
pub const REVEAL_DWELL: Duration = Duration::from_millis(90);

// how thick the strip on the edge is that brings it back
pub const TRIGGER: f32 = 2.0;

// on the 0..100 spring scale, at or below this counts as fully hidden and requires edge dwell
const HIDDEN_EPSILON: f32 = 2.0;

// reveal spring damping floor for crisp macOS-style glide without excessive bounce
const REVEAL_MIN_DAMPING: f32 = 0.78;

// smooth macOS-style cubic ease-out curve (0..=1 -> 0..=1)
#[allow(dead_code)]
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

// symmetric sine ease-in-out curve (0..=1 -> 0..=1)
#[allow(dead_code)]
pub fn ease_in_out_sine(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    0.5 * (1.0 - (t * std::f32::consts::PI).cos())
}

/*
 * written as an idle Island's DELAY ends, so it starts to hide having drawn nothing while it
 * waited, and as it starts to slide either way, so what hangs from it, as the Banners, follows; it
 * holds nothing, as the Island reads when it went idle from its own record
 */
pub struct Wakes;

impl Service for Wakes {
    fn new() -> Self {
        Wakes
    }

    fn listen() {}
}

// how far out the Island is on one output, 0 to 100
struct Out {
    spring: Spring<1>,

    // since when it has been idle, none while it is not
    idle: Option<Instant>,

    // since when the pointer has dwelled on the edge while hidden, for accidental-brush suppression
    reveal: Option<Instant>,
}

/*
 * where an Island is now, whether it still moves, when to wake it, should it have just gone idle
 * or started an edge dwell, and whether it just started to slide
 */
#[derive(Debug, PartialEq)]
struct Step {
    out: f32,
    moving: bool,
    wake: Option<Instant>,
    slides: bool,
}

impl Out {
    // out when turned on, so it shows where it went before it hides
    fn new(motion: Mode) -> Self {
        Self {
            spring: Spring::new([100.0], motion),
            idle: None,
            reveal: None,
        }
    }

    fn step(
        &mut self,
        idle: bool,
        now: Instant,
        motion: Mode,
        damping: f32,
        animation_speed: u32,
    ) -> Step {
        // a reload may have changed the motion: taken from where it stands
        if self.spring.mode() != motion {
            self.spring = Spring::new(self.spring.at(now), motion);
        }

        let current = self.spring.at(now)[0];
        let currently_hidden = self.spring.target() == [0.0] && current <= HIDDEN_EPSILON;

        let (target, wake) = if idle {
            // pointer left before reveal dwell completed -> suppress accidental edge brush
            self.reveal = None;

            let already_hiding = self.spring.target() == [0.0];
            let went = self.idle.is_none() && !already_hiding;
            self.idle = self.idle.or(Some(now));

            let hides = already_hiding || self.idle.is_some_and(|since| now >= since + DELAY);
            (if hides { 0.0 } else { 100.0 }, went.then(|| now + DELAY))
        } else {
            self.idle = None;

            if currently_hidden {
                let started_dwell = self.reveal.is_none();
                let since = *self.reveal.get_or_insert(now);

                if now >= since + REVEAL_DWELL {
                    self.reveal = None;
                    (100.0, None)
                } else {
                    (0.0, started_dwell.then(|| since + REVEAL_DWELL))
                }
            } else {
                // already visible or mid-hide: catch immediately with zero dwell
                self.reveal = None;
                (100.0, None)
            }
        };

        let slides = self.spring.target() != [target];

        if slides {
            if target == 0.0 {
                // going, it never passes the edge and swings back into view
                self.spring.damp(CRITICAL);
                self.spring.to(
                    [target],
                    config::scale_animation(HIDE, animation_speed),
                    now,
                );
            } else {
                self.spring
                    .damp(damping.clamp(REVEAL_MIN_DAMPING, CRITICAL));
                self.spring.to(
                    [target],
                    config::scale_animation(SHOW, animation_speed),
                    now,
                );
            }
        }

        Step {
            out: (self.spring.at(now)[0] / 100.0).max(0.0),
            moving: self.spring.mode() == Mode::Spring && !self.spring.settled(now),
            wake,
            slides,
        }
    }

    // Earliest pending delay/dwell deadline still awaiting completion on this output.
    fn pending_deadline(&self) -> Option<Instant> {
        if let Some(since) = self.idle
            && self.spring.target() != [0.0]
        {
            return Some(since + DELAY);
        }
        self.reveal.map(|since| since + REVEAL_DWELL)
    }
}

#[derive(Default)]
struct Outs {
    by: HashMap<String, Out>,
}

impl Outs {
    fn earliest_deadline(&self) -> Option<Instant> {
        self.by.values().filter_map(Out::pending_deadline).min()
    }
}

#[derive(Default, PartialEq, Eq)]
struct TimerState {
    deadline: Option<Instant>,
    notify_now: bool,
}

impl TimerState {
    fn update(&mut self, deadline: Option<Instant>, immediate: bool) -> bool {
        let changed = self.deadline != deadline || (immediate && !self.notify_now);
        self.deadline = deadline;
        self.notify_now |= immediate;
        changed
    }
}

struct WakeTimer {
    state: Mutex<TimerState>,
    wake: Condvar,
}

impl WakeTimer {
    fn start() -> Self {
        let timer = Self {
            state: Mutex::new(TimerState::default()),
            wake: Condvar::new(),
        };
        let _ = thread::Builder::new()
            .name(String::from("autohide-timer"))
            .spawn(timer_loop);
        timer
    }

    fn schedule(&self, deadline: Option<Instant>, immediate: bool) {
        let notify = self.state.locked().update(deadline, immediate);
        if notify {
            self.wake.notify_one();
        }
    }
}

static TIMER: LazyLock<WakeTimer> = LazyLock::new(WakeTimer::start);

fn timer_loop() {
    loop {
        let fire = {
            let mut state = TIMER.state.locked();
            loop {
                if state.notify_now {
                    state.notify_now = false;
                    break true;
                }
                if let Some(deadline) = state.deadline {
                    let now = Instant::now();
                    if now >= deadline {
                        state.deadline = None;
                        break true;
                    }
                    let wait = deadline.saturating_duration_since(now);
                    let (next, _) = TIMER
                        .wake
                        .wait_timeout(state, wait)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    state = next;
                } else {
                    state = TIMER
                        .wake
                        .wait(state)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            }
        };

        if fire {
            drop(Wakes::write());
        }
    }
}

static OUT: Mutex<Option<Outs>> = Mutex::new(None);

/*
 * how far out the Island on `monitor` is, 0 hidden to 1 out, and whether it still moves; called
 * each time it draws, `idle` or not. A wake redraws every output's Island, each a step that
 * changes nothing but on the one it was for. `forced` hides it as autohide does, when the Island at
 * Rest has nothing to show
 */
pub fn out(monitor: &str, idle: bool, forced: bool, now: Instant) -> (f32, bool) {
    // reading subscribes the Island to its wakes
    drop(Wakes::read());

    let config = config::get();

    let (step, earliest) = {
        let mut outs = OUT.locked();

        if !(config.island_placement().autohide || forced) {
            // forgets this output, not the others, which may be hiding for lack of a Rest to show
            let earliest = if let Some(outs) = outs.as_mut() {
                outs.by.remove(monitor);
                outs.earliest_deadline()
            } else {
                None
            };
            drop(outs);
            if earliest.is_some() {
                TIMER.schedule(earliest, false);
            }
            return (1.0, false);
        }

        let outs = outs.get_or_insert_with(Outs::default);

        let step = outs
            .by
            .entry(monitor.to_owned())
            .or_insert_with(|| Out::new(config.island.motion))
            .step(
                idle,
                now,
                config.island.motion,
                config.island.damping,
                config.animation_speed,
            );
        let earliest = outs.earliest_deadline();
        (step, earliest)
    };

    // Always drop OUT before signalling the timer worker. Re-arming on `earliest` guarantees
    // an early frame/sleep wakeup before `since + DELAY` or `since + REVEAL_DWELL` cannot stall.
    if earliest.is_some() || step.slides {
        TIMER.schedule(earliest, step.slides);
    }

    (step.out, step.moving)
}

// how far out the Island on `monitor` will be `at` a time to come, as far as it is heading now
pub fn at(monitor: &str, at: Instant) -> f32 {
    OUT.locked()
        .as_ref()
        .and_then(|outs| outs.by.get(monitor))
        .map_or(1.0, |out| (out.spring.at(at)[0] / 100.0).max(0.0))
}

// whether the Island on `monitor` still slides, so what hangs from it follows it frame by frame
pub fn moving(monitor: &str, now: Instant) -> bool {
    OUT.locked()
        .as_ref()
        .and_then(|outs| outs.by.get(monitor))
        .is_some_and(|out| out.spring.mode() == Mode::Spring && !out.spring.settled(now))
}

// an output that left keeps no slide, so one replugged under its name starts out and idle afresh
pub fn forget_gone() {
    let monitors = Monitors::read();

    if let Some(outs) = OUT.locked().as_mut() {
        outs.by.retain(|monitor, _| monitors.has(monitor));
    }
}

/*
 * the body `out` of the way out, slid past its edge the rest: hidden, it just clears the screen, so
 * it shows from the start of the way back. Its shadow, which reaches further, the Island fades
 */
pub fn slide(body: Rect, hang: Hang, out: f32, edge_offset: f32) -> Rect {
    let thickness = if hang.sideways() {
        body.width
    } else {
        body.height
    };
    let away = (geometry::TOP + thickness + edge_offset) * (1.0 - out);

    match hang.edge {
        Edge::Top => Rect {
            y: body.y - away,
            ..body
        },
        Edge::Bottom => Rect {
            y: body.y + away,
            ..body
        },
        Edge::Left => Rect {
            x: body.x - away,
            ..body
        },
        Edge::Right => Rect {
            x: body.x + away,
            ..body
        },
    }
}

// the strip on the edge beside a body, which takes the pointer that brings it back
pub fn trigger(body: Rect, hang: Hang, canvas: Canvas, edge_offset: f32) -> Rect {
    match hang.edge {
        Edge::Top => Rect {
            y: -edge_offset,
            height: TRIGGER,
            ..body
        },
        Edge::Bottom => Rect {
            y: canvas.height - TRIGGER + edge_offset,
            height: TRIGGER,
            ..body
        },
        Edge::Left => Rect {
            x: -edge_offset,
            width: TRIGGER,
            ..body
        },
        Edge::Right => Rect {
            x: canvas.width - TRIGGER + edge_offset,
            width: TRIGGER,
            ..body
        },
    }
}

/*
 * what takes the pointer, the body `out` of the way out: hidden, only the strip on the edge beside
 * it; else its area, and never less than that strip, so an Island just coming out, its area still
 * past the window, keeps the pointer that brought it
 */
pub fn area(body: Rect, hang: Hang, canvas: Canvas, out: f32, edge_offset: f32) -> Rect {
    let strip = trigger(body, hang, canvas, edge_offset);

    if out <= 0.0 {
        return strip;
    }

    let area = geometry::input_area(slide(body, hang, out, edge_offset), canvas);

    let x = area.x.min(strip.x);
    let y = area.y.min(strip.y);

    Rect {
        x,
        y,
        width: (area.x + area.width).max(strip.x + strip.width) - x,
        height: (area.y + area.height).max(strip.y + strip.height) - y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden_out(t0: Instant) -> (Out, Instant) {
        let mut out = Out::new(Mode::Spring);
        let step = out.step(true, t0, Mode::Spring, 0.82, 100);
        assert_eq!(step.wake, Some(t0 + DELAY));
        assert!(!step.slides);

        let hide_at = t0 + DELAY;
        let step = out.step(true, hide_at, Mode::Spring, 0.82, 100);
        assert!(step.slides);

        let settled_at = hide_at + Duration::from_secs(2);
        let step = out.step(true, settled_at, Mode::Spring, 0.82, 100);
        assert_eq!(step.out, 0.0);
        assert!(!step.moving);
        (out, settled_at)
    }

    #[test]
    fn accidental_edge_brush_does_not_reveal_hidden_bar() {
        let t0 = Instant::now();
        let (mut out, hidden_at) = hidden_out(t0);

        // brief brush onto the edge for less than REVEAL_DWELL
        let brush_in = hidden_at + Duration::from_millis(50);
        let enter = out.step(false, brush_in, Mode::Spring, 0.82, 100);
        assert!(!enter.slides);
        assert_eq!(enter.out, 0.0);
        assert_eq!(enter.wake, Some(brush_in + REVEAL_DWELL));

        // pointer leaves before dwell completes
        let brush_out = brush_in + REVEAL_DWELL / 2;
        let leave = out.step(true, brush_out, Mode::Spring, 0.82, 100);
        assert!(!leave.slides);
        assert_eq!(leave.out, 0.0);
        assert_eq!(leave.wake, None);

        // even past the original dwell deadline, it stays hidden
        let after = brush_in + REVEAL_DWELL + Duration::from_millis(50);
        let stayed = out.step(true, after, Mode::Spring, 0.82, 100);
        assert!(!stayed.slides);
        assert_eq!(stayed.out, 0.0);
    }

    #[test]
    fn sustained_edge_dwell_reveals_after_hysteresis() {
        let t0 = Instant::now();
        let (mut out, hidden_at) = hidden_out(t0);

        let touch = hidden_at + Duration::from_millis(20);
        let first = out.step(false, touch, Mode::Spring, 0.82, 100);
        assert!(!first.slides);
        assert_eq!(first.wake, Some(touch + REVEAL_DWELL));

        // mid-dwell: still suppressed, no duplicate wake
        let mid = touch + REVEAL_DWELL / 2;
        let waiting = out.step(false, mid, Mode::Spring, 0.82, 100);
        assert!(!waiting.slides);
        assert_eq!(waiting.out, 0.0);
        assert_eq!(waiting.wake, None);

        // once REVEAL_DWELL elapses, slides open smoothly
        let reveal_at = touch + REVEAL_DWELL;
        let reveal = out.step(false, reveal_at, Mode::Spring, 0.82, 100);
        assert!(reveal.slides);
        assert!(reveal.moving);

        let settled = out.step(
            false,
            reveal_at + Duration::from_secs(2),
            Mode::Spring,
            0.82,
            100,
        );
        assert!((settled.out - 1.0).abs() < 0.01);
        assert!(!settled.moving);
    }

    #[test]
    fn reentering_during_hide_delay_or_mid_hide_cancels_hide_immediately() {
        let t0 = Instant::now();
        let mut out = Out::new(Mode::Spring);

        // goes idle, then returns before DELAY -> stays visible, never slides
        let _ = out.step(true, t0, Mode::Spring, 0.82, 100);
        let back = out.step(false, t0 + DELAY / 2, Mode::Spring, 0.82, 100);
        assert!(!back.slides);
        assert!((back.out - 1.0).abs() < 0.01);

        // goes idle past DELAY so hide begins, then pointer re-enters mid-hide -> catches immediately
        let t1 = t0 + Duration::from_secs(1);
        let _ = out.step(true, t1, Mode::Spring, 0.82, 100);
        let start_hide = t1 + DELAY;
        let hiding = out.step(true, start_hide, Mode::Spring, 0.82, 100);
        assert!(hiding.slides);

        let mid_hide = start_hide + Duration::from_millis(60);
        let catch = out.step(false, mid_hide, Mode::Spring, 0.82, 100);
        assert!(
            catch.slides,
            "re-entering mid-hide must immediately reverse without dwell"
        );
        assert!(catch.out > 0.0);
        assert_eq!(catch.wake, None);
    }

    #[test]
    fn hide_spring_is_critically_damped_and_never_overshoots() {
        let t0 = Instant::now();
        let mut out = Out::new(Mode::Spring);
        let _ = out.step(true, t0, Mode::Spring, 0.72, 100);
        let hide_at = t0 + DELAY;
        let _ = out.step(true, hide_at, Mode::Spring, 0.72, 100);

        let mut prev = 1.0_f32;
        for ms in (10..=1000).step_by(10) {
            let step = out.step(
                true,
                hide_at + Duration::from_millis(ms),
                Mode::Spring,
                0.72,
                100,
            );
            assert!(step.out <= prev + 1e-4, "hide must decrease monotonically");
            assert!(step.out >= 0.0);
            prev = step.out;
        }
        assert!(prev <= 0.01);
    }

    #[test]
    fn early_wakeup_before_delay_or_dwell_keeps_pending_deadline_for_rearming() {
        let t0 = Instant::now();
        let mut out = Out::new(Mode::Spring);

        let first = out.step(true, t0, Mode::Spring, 0.82, 100);
        assert_eq!(first.wake, Some(t0 + DELAY));
        assert_eq!(out.pending_deadline(), Some(t0 + DELAY));

        // Simulate an early wakeup 1ms before DELAY elapses.
        let early = t0 + DELAY - Duration::from_millis(1);
        let premature = out.step(true, early, Mode::Spring, 0.82, 100);
        assert!(!premature.slides);
        assert_eq!(premature.wake, None);
        assert_eq!(
            out.pending_deadline(),
            Some(t0 + DELAY),
            "pending hide deadline must remain armed after a premature wakeup"
        );

        let mut timer = TimerState::default();
        assert!(timer.update(out.pending_deadline(), false));
        // Timer fires early and clears its deadline; next frame re-arms it.
        timer.deadline = None;
        assert!(timer.update(out.pending_deadline(), false));
        assert_eq!(timer.deadline, Some(t0 + DELAY));

        // Once DELAY elapses, hide begins and pending_deadline clears.
        let hide = out.step(true, t0 + DELAY, Mode::Spring, 0.82, 100);
        assert!(hide.slides);
        assert_eq!(out.pending_deadline(), None);

        // Settle hidden, then verify premature wakeup during REVEAL_DWELL also stays armed.
        let hidden_at = t0 + DELAY + Duration::from_secs(2);
        let _ = out.step(true, hidden_at, Mode::Spring, 0.82, 100);

        let touch = hidden_at + Duration::from_millis(20);
        let _ = out.step(false, touch, Mode::Spring, 0.82, 100);
        assert_eq!(out.pending_deadline(), Some(touch + REVEAL_DWELL));

        let early_dwell = touch + REVEAL_DWELL - Duration::from_millis(1);
        let _ = out.step(false, early_dwell, Mode::Spring, 0.82, 100);
        assert_eq!(
            out.pending_deadline(),
            Some(touch + REVEAL_DWELL),
            "pending reveal dwell deadline must remain armed after a premature wakeup"
        );

        let revealed = out.step(false, touch + REVEAL_DWELL, Mode::Spring, 0.82, 100);
        assert!(revealed.slides);
        assert_eq!(out.pending_deadline(), None);
    }

    #[test]
    fn easing_curves_are_bounded_and_monotonic() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_in_out_sine(0.0), 0.0);
        assert!((ease_in_out_sine(0.5) - 0.5).abs() < 1e-5);
        assert!((ease_in_out_sine(1.0) - 1.0).abs() < 1e-5);

        let mut prev_cubic = 0.0;
        let mut prev_sine = 0.0;
        for i in 1..=20 {
            let t = i as f32 / 20.0;
            let c = ease_out_cubic(t);
            let s = ease_in_out_sine(t);
            assert!(c >= prev_cubic && c <= 1.0);
            assert!(s >= prev_sine && s <= 1.0);
            prev_cubic = c;
            prev_sine = s;
        }
    }
}
