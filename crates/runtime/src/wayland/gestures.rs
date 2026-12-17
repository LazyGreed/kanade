use std::sync::OnceLock;
use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use smithay_client_toolkit::reexports::protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_swipe_v1::{Event, ZwpPointerGestureSwipeV1},
    zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::GlobalList,
    protocol::{wl_pointer::WlPointer, wl_surface::WlSurface},
};

use super::WaylandState;

static HANDLER: OnceLock<fn(&str, f64, f64)> = OnceLock::new();

/// Register once before starting the event loop. Receives `(name, dx, dy)`: a completed swipe or
/// edge dwell name, `"swipe"` while a swipe is in progress with its accumulated logical-pixel
/// delta, or `"swipe-cancel"` when it ends without a completed direction.
pub fn on_pointer_gesture(handler: fn(&str, f64, f64)) {
    let _ = HANDLER.set(handler);
}

#[derive(Default)]
pub(super) struct Gestures {
    manager: Option<ZwpPointerGesturesV1>,
    device: Option<ZwpPointerGestureSwipeV1>,
    swipe: Option<(WlSurface, Swipe)>,
    buttons: u32,
    fired_edge: Option<&'static str>,
    timer: Option<(&'static str, RegistrationToken)>,
}

impl Gestures {
    // a swipe that ends without an End event still reverts its preview
    fn drop_swipe(&mut self) {
        if let Some((_, swipe)) = self.swipe.take()
            && let Some(handler) = HANDLER.get()
        {
            handler("swipe-cancel", swipe.x, swipe.y);
        }
    }

    fn dwell_target(
        &mut self,
        kind: &PointerEventKind,
        next: Option<&'static str>,
    ) -> Option<&'static str> {
        match kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Leave { .. } => {
                self.buttons = 0;
                self.drop_swipe();
                self.fired_edge = None;
                if matches!(kind, PointerEventKind::Leave { .. }) {
                    return None;
                }
            }
            PointerEventKind::Motion { .. } => {
                if next == self.fired_edge {
                    return None;
                }
                self.fired_edge = None;
            }
            PointerEventKind::Press { .. } => {
                self.buttons += 1;
                self.drop_swipe();
                return None;
            }
            PointerEventKind::Release { .. } => {
                self.buttons = self.buttons.saturating_sub(1);
                return None;
            }
            PointerEventKind::Axis { .. } => return None,
        }
        next.filter(|_| self.buttons == 0 && self.swipe.is_none())
    }

    pub(super) fn bind(globals: &GlobalList, qh: &QueueHandle<WaylandState>) -> Self {
        let mut gestures = Self::default();
        if HANDLER.get().is_some() {
            gestures.manager = globals.bind(qh, 1..=1, ()).ok();
        }
        gestures
    }

    pub(super) fn follow(&mut self, pointer: &WlPointer, qh: &QueueHandle<WaylandState>) {
        if let Some(manager) = &self.manager {
            self.device = Some(manager.get_swipe_gesture(pointer, qh, ()));
        }
    }
}

#[derive(Default)]
struct Swipe {
    x: f64,
    y: f64,
    time: u32,
    velocity: (f64, f64),
}

impl Swipe {
    fn update(&mut self, time: u32, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
        // Wayland timestamps wrap every 2^32 milliseconds.
        let dt = time.wrapping_sub(self.time);
        self.time = time;
        self.velocity = if (1..=80).contains(&dt) {
            let dt = f64::from(dt);
            let smooth = |old: f64, delta: f64| old + (delta - old * dt) / (dt + 16.);
            (smooth(self.velocity.0, dx), smooth(self.velocity.1, dy))
        } else {
            (0., 0.)
        };
    }

    fn release(&mut self, time: u32) {
        let weight = (1.0 - f64::from(time.wrapping_sub(self.time)) / 80.).max(0.);
        self.velocity.0 *= weight;
        self.velocity.1 *= weight;
    }

    fn event(&self, cancelled: bool, has_window: bool) -> (&'static str, f64, f64) {
        (
            self.finish(cancelled || !has_window)
                .unwrap_or("swipe-cancel"),
            self.x,
            self.y,
        )
    }

    fn finish(&self, cancelled: bool) -> Option<&'static str> {
        if cancelled || !self.x.is_finite() || !self.y.is_finite() {
            return None;
        }
        let (x, y) = (self.x.abs(), self.y.abs());
        // Project 40 ms ahead. Require deliberate travel even for a fast flick.
        let commits = |distance: f64, speed: f64| {
            distance.abs() >= 36.
                && distance.abs() + (speed * distance.signum() * 40.).clamp(-24., 24.) >= 60.
        };
        if x >= 1.5 * y && commits(self.x, self.velocity.0) {
            Some(if self.x < 0.0 {
                "swipe-left"
            } else {
                "swipe-right"
            })
        } else if y >= 1.5 * x && commits(self.y, self.velocity.1) {
            Some(if self.y < 0.0 {
                "swipe-up"
            } else {
                "swipe-down"
            })
        } else {
            None
        }
    }
}

wayland_client::delegate_noop!(WaylandState: ignore ZwpPointerGesturesV1);

impl Dispatch<ZwpPointerGestureSwipeV1, ()> for WaylandState {
    fn event(
        state: &mut Self,
        device: &ZwpPointerGestureSwipeV1,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.gestures.device.as_ref() != Some(device) {
            return;
        }
        match event {
            Event::Begin {
                surface,
                fingers,
                time,
                ..
            } => {
                state.cancel_dwell_timer();
                state.gestures.drop_swipe();
                state.gestures.swipe = (fingers == 3
                    && state.gestures.buttons == 0
                    && state.window(&surface).is_some())
                .then(|| {
                    (
                        surface,
                        Swipe {
                            time,
                            ..Default::default()
                        },
                    )
                });
            }
            Event::Update { time, dx, dy, .. } => {
                if let Some((_, swipe)) = &mut state.gestures.swipe {
                    swipe.update(time, dx, dy);
                    if let Some(handler) = HANDLER.get() {
                        handler("swipe", swipe.x, swipe.y);
                    }
                }
            }
            Event::End {
                time, cancelled, ..
            } => {
                if let Some((surface, mut swipe)) = state.gestures.swipe.take()
                    && let Some(handler) = HANDLER.get()
                {
                    swipe.release(time);
                    let (name, x, y) =
                        swipe.event(cancelled != 0, state.window(&surface).is_some());
                    handler(name, x, y);
                }
            }
            _ => {}
        }
    }
}

// Surface coordinates are already logical pixels, independent of the UI scale.
fn edge((x, y): (f64, f64), width: u32, height: u32) -> Option<&'static str> {
    let (w, h) = (f64::from(width), f64::from(height));
    if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
        return None;
    }
    match (x < 3.0, x >= w - 3.0, y < 3.0, y >= h - 3.0) {
        (true, false, false, false) => Some("edge-left"),
        (false, true, false, false) => Some("edge-right"),
        (false, false, true, false) => Some("edge-top"),
        (false, false, false, true) => Some("edge-bottom"),
        _ => None,
    }
}

impl WaylandState {
    pub(super) fn drop_gestures(&mut self) {
        self.cancel_dwell_timer();
        self.gestures.fired_edge = None;
        self.gestures.buttons = 0;
        self.gestures.drop_swipe();
        if let Some(device) = self.gestures.device.take() {
            device.destroy();
        }
    }

    fn cancel_dwell_timer(&mut self) {
        if let Some((_, timer)) = self.gestures.timer.take() {
            self.loop_handle.remove(timer);
        }
    }

    pub(super) fn track_gestures(&mut self, event: &PointerEvent) {
        let Some(handler) = HANDLER.get() else { return };
        let next = match event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => self
                .window(&event.surface)
                .and_then(|window| edge(event.position, window.width, window.height)),
            _ => None,
        };
        let target = self.gestures.dwell_target(&event.kind, next);
        if !matches!(event.kind, PointerEventKind::Enter { .. })
            && self.gestures.timer.as_ref().map(|(name, _)| *name) == target
        {
            return;
        }
        self.cancel_dwell_timer();
        let Some(name) = target else { return };
        let surface = event.surface.clone();
        let position = event.position;
        let dwell = Timer::from_duration(Duration::from_millis(500));
        self.gestures.timer = self
            .loop_handle
            .insert_source(dwell, move |_, _, state| {
                state.gestures.timer = None;
                if let Some(window) = state.window(&surface)
                    && window.pointer.position().2
                    && edge(position, window.width, window.height) == Some(name)
                {
                    state.gestures.fired_edge = Some(name);
                    handler(name, 0.0, 0.0);
                }
                TimeoutAction::Drop
            })
            .ok()
            .map(|timer| (name, timer));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_completed_directional_swipes_fire() {
        for (x, y, expected) in [
            (-60., 10., Some("swipe-left")),
            (70., -20., Some("swipe-right")),
            (0., -90., Some("swipe-up")),
            (10., 60., Some("swipe-down")),
            (59., 0., None),
            (80., 75., None),
        ] {
            let swipe = Swipe {
                x,
                y,
                ..Default::default()
            };
            assert_eq!(swipe.finish(false), expected);
            assert_eq!(swipe.finish(true), None);
        }
    }

    #[test]
    fn flick_requires_recent_motion_and_reversal_can_cancel() {
        let mut swipe = Swipe {
            time: u32::MAX - 7,
            ..Default::default()
        };
        swipe.update(8, 0., -30.);
        assert_eq!(swipe.finish(false), None);
        swipe.update(24, 0., -12.);
        swipe.release(28);
        assert_eq!(swipe.finish(false), Some("swipe-up"));
        assert_eq!(swipe.finish(true), None);
        swipe.release(120);
        assert_eq!(swipe.finish(false), None);
        swipe.update(200, 0., -40.);
        swipe.update(216, 0., 20.);
        assert_eq!(swipe.finish(false), None);
        swipe.release(310);
        assert_eq!(swipe.finish(false), Some("swipe-up"));
    }

    #[test]
    fn a_swipe_reports_its_delta_and_cancels_without_a_direction() {
        let swipe = Swipe {
            x: 70.,
            y: -20.,
            ..Default::default()
        };
        assert_eq!(swipe.event(false, true), ("swipe-right", 70., -20.));
        assert_eq!(swipe.event(true, true), ("swipe-cancel", 70., -20.));
        assert_eq!(
            Swipe {
                x: 59.,
                y: 0.,
                ..Default::default()
            }
            .event(false, true),
            ("swipe-cancel", 59., 0.)
        );
    }

    #[test]
    fn a_swipe_ending_after_its_window_disappears_cancels_the_preview() {
        let swipe = Swipe {
            x: 70.,
            y: -20.,
            ..Default::default()
        };
        assert_eq!(swipe.event(false, false), ("swipe-cancel", 70., -20.));
    }

    #[test]
    fn direct_entry_arms_dwell_and_input_preserves_a_fired_edge() {
        use PointerEventKind::*;
        let mut gestures = Gestures::default();
        let left = edge((0., 20.), 100, 40);
        let motion = Motion { time: 1 };
        assert_eq!(
            gestures.dwell_target(&Enter { serial: 1 }, left),
            Some("edge-left")
        );
        gestures.fired_edge = left;
        for event in [
            Press {
                time: 2,
                button: 1,
                serial: 2,
            },
            Release {
                time: 3,
                button: 1,
                serial: 3,
            },
            Axis {
                time: 4,
                horizontal: Default::default(),
                vertical: Default::default(),
                source: None,
            },
        ] {
            assert_eq!(gestures.dwell_target(&event, None), None);
            assert_eq!(gestures.dwell_target(&motion, left), None);
        }
        assert_eq!(gestures.dwell_target(&motion, None), None);
        assert_eq!(gestures.dwell_target(&motion, left), left);
    }

    #[test]
    fn edges_exclude_corners_interior_and_outside_motion() {
        let at = |x, y| edge((x, y), 100, 40);
        assert_eq!(at(0., 20.), Some("edge-left"));
        assert_eq!(at(97., 20.), Some("edge-right"));
        assert_eq!(at(50., 2.), Some("edge-top"));
        assert_eq!(at(50., 39.), Some("edge-bottom"));
        assert_eq!(at(2., 2.), None);
        assert_eq!(at(3., 20.), None);
        assert_eq!(at(50., 40.), None);
    }
}
