use smithay_client_toolkit::reexports::calloop::{LoopHandle, ping::make_ping};

use crate::changes;

use super::WaylandState;

pub fn insert(handle: &LoopHandle<'static, WaylandState>) {
    let (ping, source) = make_ping().expect("failed to create wake ping");

    handle
        .insert_source(source, |_, _, state| {
            if crate::memory::take_trim() {
                state.release_gpu_spares();
                crate::memory::trim_caches();
            }

            let scale_changed = state.follow_ui_scale();

            state.open_requested();

            state.close_requested();

            state.follow_idle();

            state.request_changed_frames(scale_changed);
        })
        .expect("failed to insert wake ping");

    changes::set_waker(move || ping.ping());
}
