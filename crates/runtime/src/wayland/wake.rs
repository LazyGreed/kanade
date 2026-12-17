use std::time::{Duration, Instant};

use smithay_client_toolkit::reexports::calloop::{
    LoopHandle,
    ping::make_ping,
    timer::{TimeoutAction, Timer},
};

use crate::changes;

use super::WaylandState;

pub fn insert(handle: &LoopHandle<'static, WaylandState>) {
    let (ping, source) = make_ping().expect("failed to create wake ping");

    handle
        .insert_source(source, |_, _, state| {
            if crate::memory::take_trim() {
                for gpu in state.window_gpus() {
                    gpu.release_spares();
                }
                crate::memory::trim_caches();
                crate::memory::defer_pool_release(|deadline| {
                    pool_timer(&state.loop_handle, deadline)
                });
            }

            let scale_changed = state.follow_ui_scale();

            state.open_requested();

            state.close_requested();

            state.follow_idle();

            state.request_changed_frames(scale_changed);
        })
        .expect("failed to insert wake ping");

    let handle = handle.downgrade();
    crate::graphics::Gpu::on_prewarm(move || {
        if let Some(handle) = handle.upgrade() {
            let timer = Timer::from_duration(Duration::from_secs(3));
            handle
                .insert_source(timer, |_, _, _| {
                    if crate::graphics::Gpu::discard_prewarm() {
                        crate::graphics::Gpu::poll_device();
                        crate::allocator::trim_heap();
                    }
                    TimeoutAction::Drop
                })
                .expect("failed to insert paths prewarm timer");
        }
    });
    changes::set_waker(move || ping.ping());
}

fn pool_timer(
    handle: &LoopHandle<'static, WaylandState>,
    deadline: Instant,
) -> crate::memory::PoolTimer {
    let timer = Timer::from_deadline(deadline);
    let token = handle
        .insert_source(timer, |_, _, state| {
            if let Some(deadline) = crate::memory::pool_timeout(Instant::now()) {
                return TimeoutAction::ToInstant(deadline);
            }
            // Closing redraws can refill the caches after the visit wake.
            for gpu in state.window_gpus() {
                gpu.release_idle_resources();
            }
            crate::graphics::release_pool();
            crate::allocator::trim_heap();
            TimeoutAction::Drop
        })
        .expect("failed to insert renderer idle timer");
    let handle = handle.downgrade();
    Box::new(move || {
        if let Some(handle) = handle.upgrade() {
            handle.remove(token);
        }
    })
}
