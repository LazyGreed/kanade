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

static HANDLER: OnceLock<fn(&str)> = OnceLock::new();

/// Register once before starting the event loop. Receives completed swipes and edge dwells.
pub fn on_pointer_gesture(handler: fn(&str)) {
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
    fn dwell_target(
        &mut self,
        kind: &PointerEventKind,
        next: Option<&'static str>,
    ) -> Option<&'static str> {
        match kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Leave { .. } => {
                self.buttons = 0;
                self.swipe = None;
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
                self.swipe = None;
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
}

impl Swipe {
    fn finish(self, cancelled: bool) -> Option<&'static str> {
        if cancelled {
            return None;
        }
        let (x, y) = (self.x.abs(), self.y.abs());
        if x >= 60.0 && x >= 1.5 * y {
            Some(if self.x < 0.0 {
                "swipe-left"
            } else {
                "swipe-right"
            })
        } else if y >= 60.0 && y >= 1.5 * x {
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
                surface, fingers, ..
            } => {
                state.cancel_dwell_timer();
                state.gestures.swipe = (fingers == 3
                    && state.gestures.buttons == 0
                    && state.window(&surface).is_some())
                .then(|| (surface, Swipe::default()));
            }
            Event::Update { dx, dy, .. } => {
                if let Some((_, swipe)) = &mut state.gestures.swipe {
                    swipe.x += dx;
                    swipe.y += dy;
                }
            }
            Event::End { cancelled, .. } => {
                if let Some((surface, swipe)) = state.gestures.swipe.take()
                    && let Some(name) = swipe.finish(cancelled != 0)
                    && state.window(&surface).is_some()
                    && let Some(handler) = HANDLER.get()
                {
                    handler(name);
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
        self.gestures.swipe = None;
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
                    handler(name);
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
            assert_eq!(Swipe { x, y }.finish(false), expected);
            assert_eq!(Swipe { x, y }.finish(true), None);
        }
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
