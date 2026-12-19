use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::RegistrationToken;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::{wl_seat::WlSeat, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{
    self, XdgActivationTokenV1,
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

use crate::activation::{self, Callback};

use super::WaylandState;

// If the compositor never answers `done`, release the callback so notification actions never stall.
const TOKEN_TIMEOUT: Duration = Duration::from_millis(500);

pub(super) struct InputOrigin {
    pub(super) seat: WlSeat,
    pub(super) serial: u32,
    pub(super) surface: WlSurface,
}

pub(super) struct PendingActivation {
    proxy: XdgActivationTokenV1,
    callback: Option<Callback>,
    timer: Option<RegistrationToken>,
}

pub(super) fn bind(
    globals: &GlobalList,
    qh: &QueueHandle<WaylandState>,
) -> Option<XdgActivationV1> {
    globals.bind::<XdgActivationV1, _, _>(qh, 1..=1, ()).ok()
}

impl WaylandState {
    pub(super) fn record_pointer_input(&mut self, serial: u32, surface: &WlSurface) {
        if let Some((seat, _)) = &self.pointer_device {
            self.last_input = Some(InputOrigin {
                seat: seat.clone(),
                serial,
                surface: surface.clone(),
            });
        }
    }

    pub(super) fn record_keyboard_input(&mut self, serial: u32) {
        if let (Some((seat, _)), Some(surface)) = (&self.keyboard_device, &self.keyboard_focus) {
            self.last_input = Some(InputOrigin {
                seat: seat.clone(),
                serial,
                surface: surface.clone(),
            });
        }
    }

    pub(super) fn forget_input_seat(&mut self, seat: &WlSeat) {
        if self
            .last_input
            .as_ref()
            .is_some_and(|origin| &origin.seat == seat)
        {
            self.last_input = None;
        }
    }

    pub(super) fn forget_input_surface(&mut self, surface: &WlSurface) {
        if self
            .last_input
            .as_ref()
            .is_some_and(|origin| &origin.surface == surface)
        {
            self.last_input = None;
        }
    }

    pub(super) fn process_activation_requests(&mut self) {
        let requests = activation::take_pending();
        if requests.is_empty() {
            return;
        }

        let Some(manager) = self.activation.clone() else {
            for callback in requests {
                callback(None);
            }
            return;
        };

        for callback in requests {
            let id = self.next_activation_id;
            self.next_activation_id = self.next_activation_id.wrapping_add(1);

            let proxy = manager.get_activation_token(&self.qh, id);
            if let Some(origin) = &self.last_input {
                proxy.set_serial(origin.serial, &origin.seat);
                proxy.set_surface(&origin.surface);
            }
            proxy.commit();

            let timer = self
                .loop_handle
                .insert_source(Timer::from_duration(TOKEN_TIMEOUT), move |_, _, state| {
                    state.finish_activation(id, None);
                    TimeoutAction::Drop
                })
                .ok();

            self.pending_activations.insert(
                id,
                PendingActivation {
                    proxy,
                    callback: Some(callback),
                    timer,
                },
            );
        }

        let _ = self.connection.flush();
    }

    pub(super) fn finish_activation(&mut self, id: u64, token: Option<String>) {
        let Some(mut pending) = self.pending_activations.remove(&id) else {
            return;
        };

        if let Some(timer) = pending.timer.take() {
            self.loop_handle.remove(timer);
        }
        pending.proxy.destroy();

        if let Some(callback) = pending.callback.take() {
            callback(token);
        }
    }

    pub(super) fn drop_pending_activations(&mut self) {
        let pending: Vec<PendingActivation> = self
            .pending_activations
            .drain()
            .map(|(_, entry)| entry)
            .collect();
        for mut entry in pending {
            if let Some(timer) = entry.timer.take() {
                self.loop_handle.remove(timer);
            }
            entry.proxy.destroy();
            if let Some(callback) = entry.callback.take() {
                callback(None);
            }
        }
    }
}

impl Dispatch<XdgActivationV1, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &XdgActivationV1,
        _: <XdgActivationV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgActivationTokenV1, u64> for WaylandState {
    fn event(
        state: &mut Self,
        _: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.finish_activation(*id, Some(token));
        }
    }
}
