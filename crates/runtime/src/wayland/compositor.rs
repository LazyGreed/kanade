use std::time::Instant;

use smithay_client_toolkit::{
    compositor::{CompositorHandler, FrameCallbackData},
    dispatch2::Dispatch2,
};
use wayland_client::{
    Connection, QueueHandle,
    protocol::{wl_callback, wl_output::Transform, wl_output::WlOutput, wl_surface::WlSurface},
};

use super::{WaylandState, scale};

// A callback can outlive a hide and a fresh request on the same surface.
pub(super) struct TimedFrame {
    pub callback: FrameCallbackData,
    pub requested: Instant,
    pub name: &'static str,
}

impl Dispatch2<wl_callback::WlCallback, WaylandState> for TimedFrame {
    fn event(
        &self,
        state: &mut WaylandState,
        proxy: &wl_callback::WlCallback,
        event: wl_callback::Event,
        conn: &Connection,
        qh: &QueueHandle<WaylandState>,
    ) {
        let elapsed = self.requested.elapsed();
        eprintln!("{}", crate::timing::Pacing::Callback(self.name, elapsed));
        self.callback.event(state, proxy, event, conn, qh);
    }
}

impl CompositorHandler for WaylandState {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &WlSurface,
        new_factor: i32,
    ) {
        let Some(window) = self.window(surface) else {
            return;
        };

        // a fractional scale, when there is one, already says the exact scale
        if window.fractional.is_some() {
            return;
        }

        // a scale the compositor cannot be told leaves the last one, which draws a sane surface
        let Some(scale) = scale::sane(new_factor as f32) else {
            return;
        };

        window.scale = scale;
        self.redraw_on(surface);
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        let Some(window) = self.window(surface) else {
            return;
        };

        window.frame_requested = false;

        self.redraw_on(surface);
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}
