use smithay_client_toolkit::seat::pointer::{
    AxisScroll, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, CursorIcon, PointerEvent, PointerEventKind,
    PointerHandler,
};
use wayland_client::{Connection, QueueHandle, protocol::wl_pointer::WlPointer};

use crate::input::PIXELS_PER_LINE;
use crate::{Button, Cursor, Scroll};

use super::WaylandState;

impl PointerHandler for WaylandState {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        let mut handled_on = Vec::new();

        for event in events {
            self.track_gestures(event);
            let surface = &event.surface;
            if self.handle_pointer(event) && !handled_on.contains(&surface) {
                handled_on.push(surface);
            }
        }

        /*
         * a service a handler changed already wakes the windows that read it;
         * only the window the pointer is on redraws for its own state, like a
         * scroll offset, so hovering never redraws every window
         */
        for surface in handled_on {
            self.request_frame_on(surface);
        }

        self.process_activation_requests();
    }
}

impl WaylandState {
    // Returns whether this surface still needs a frame request after dispatch.
    fn handle_pointer(&mut self, event: &PointerEvent) -> bool {
        // every event names the surface it happened on
        let Some(window) = self.window(&event.surface) else {
            return false;
        };

        let pointer = &mut window.pointer;

        // the surface speaks the compositor's logical pixels, targets the virtual space
        let ui = window.ui_scale;

        let (x, y) = (event.position.0 as f32 / ui, event.position.1 as f32 / ui);

        match &event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                let hovered = pointer.move_to(x, y);
                if matches!(&event.kind, PointerEventKind::Motion { .. })
                    && let Some((serial, path)) = pointer.take_file_drag()
                {
                    self.start_file_drag(&event.surface, serial, &path);
                    return true;
                }
                let dragged = pointer.drag();
                let moved = pointer.report_motion();

                let cursor = pointer.cursor();
                let request = motion_needs_frame(
                    hovered,
                    dragged || moved,
                    window.frame_requested,
                    (window.width, window.height),
                );
                if !request && (dragged || moved) {
                    // No visibility probe, but keep pacing the next motion batch.
                    window.queue_input();
                }
                self.show_cursor(cursor);

                request
            }

            PointerEventKind::Leave { .. } => {
                let left = pointer.leave();

                self.forget_cursor();

                left
            }

            PointerEventKind::Press { button, serial, .. } => {
                self.record_pointer_input(*serial, &event.surface);
                let Some(window) = self.window(&event.surface) else {
                    return false;
                };
                let pointer = &mut window.pointer;
                pointer.press();

                // only the left button drags
                if to_button(*button) != Some(Button::Left) {
                    return false;
                }

                let held = pointer.start_hold();

                pointer.arm_file(*serial) || pointer.start_drag() || held
            }

            PointerEventKind::Release { button, serial, .. } => {
                self.record_pointer_input(*serial, &event.surface);
                let Some(window) = self.window(&event.surface) else {
                    return false;
                };
                let pointer = &mut window.pointer;
                // side buttons like back and forward have no runtime button yet
                let Some(button) = to_button(*button) else {
                    return false;
                };

                let mut held = false;

                if button == Button::Left {
                    let stopped_drag = pointer.stop_drag(true);
                    held = pointer.stop_hold() || stopped_drag;
                }

                pointer.release(button) || held
            }

            PointerEventKind::Axis {
                horizontal,
                vertical,
                ..
            } => pointer.scroll(to_scroll(horizontal, vertical)),
        }
    }

    /*
     * uses cursor-shape when the compositor has it,
     * otherwise the pointer draws the icon from the cursor theme
     */
    pub fn show_cursor(&mut self, cursor: Cursor) {
        if self.cursor_shown == Some(cursor) {
            return;
        }

        let Some((_, pointer)) = &self.pointer_device else {
            return;
        };

        // a missing icon in the theme leaves the last cursor in place
        if pointer.set_cursor(&self.connection, icon(cursor)).is_err() {
            return;
        }

        self.cursor_shown = Some(cursor);
    }

    // the compositor puts its own cursor back once the pointer leaves
    pub fn forget_cursor(&mut self) {
        self.cursor_shown = None;
    }
}

// The pending callback reads the latest position. Hover transitions still
// probe visibility immediately, and service writes have their own wake.
fn motion_needs_frame(hover_changed: bool, handled: bool, pending: bool, size: (u32, u32)) -> bool {
    hover_changed || (handled && (!pending || size.0 == 0 || size.1 == 0))
}

fn to_button(code: u32) -> Option<Button> {
    match code {
        BTN_LEFT => Some(Button::Left),
        BTN_RIGHT => Some(Button::Right),
        BTN_MIDDLE => Some(Button::Middle),
        _ => None,
    }
}

fn to_scroll(horizontal: &AxisScroll, vertical: &AxisScroll) -> Scroll {
    Scroll {
        x: lines(horizontal),
        y: lines(vertical),
    }
}

fn lines(axis: &AxisScroll) -> f32 {
    // a wheel reports its steps in 120ths, which is exact
    if axis.value120 != 0 {
        return axis.value120 as f32 / 120.0;
    }

    // older compositors report whole steps instead
    if axis.discrete != 0 {
        return axis.discrete as f32;
    }

    // a touchpad only reports pixels
    let pixels = axis.absolute as f32;

    pixels / PIXELS_PER_LINE
}

fn icon(cursor: Cursor) -> CursorIcon {
    match cursor {
        Cursor::Default => CursorIcon::Default,
        Cursor::Pointer => CursorIcon::Pointer,
        Cursor::Text => CursorIcon::Text,
        Cursor::Grab => CursorIcon::Grab,
        Cursor::Grabbing => CursorIcon::Grabbing,
        Cursor::Move => CursorIcon::Move,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
        Cursor::Wait => CursorIcon::Wait,
        Cursor::Crosshair => CursorIcon::Crosshair,

        Cursor::ResizeTop => CursorIcon::NResize,
        Cursor::ResizeBottom => CursorIcon::SResize,
        Cursor::ResizeLeft => CursorIcon::WResize,
        Cursor::ResizeRight => CursorIcon::EResize,
        Cursor::ResizeTopLeft => CursorIcon::NwResize,
        Cursor::ResizeTopRight => CursorIcon::NeResize,
        Cursor::ResizeBottomLeft => CursorIcon::SwResize,
        Cursor::ResizeBottomRight => CursorIcon::SeResize,
        Cursor::ResizeHorizontal => CursorIcon::EwResize,
        Cursor::ResizeVertical => CursorIcon::NsResize,
    }
}

#[cfg(test)]
mod tests {
    use super::motion_needs_frame;

    #[test]
    fn kilohertz_motion_requests_one_probe_per_refresh() {
        for hz in [60, 144, 240] {
            let mut probes = 0;
            let mut pending = false;
            for ms in 0..1000 {
                if ms > 0 && ms * hz / 1000 != (ms - 1) * hz / 1000 {
                    pending = false;
                }
                if motion_needs_frame(false, true, pending, (800, 600)) {
                    probes += 1;
                    pending = true;
                }
            }
            assert_eq!(probes, hz);
        }
    }

    #[test]
    fn hover_changes_and_unconfigured_surfaces_still_probe() {
        assert!(motion_needs_frame(true, false, true, (800, 600)));
        assert!(motion_needs_frame(false, true, true, (0, 0)));
        assert!(!motion_needs_frame(false, false, false, (800, 600)));
    }
}
