use std::time::Instant;

use smithay_client_toolkit::reexports::calloop::{
    Dispatcher, LoopHandle,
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
                state.release_gpu_spares();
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

    changes::set_waker(move || ping.ping());
}

fn pool_timer(
    handle: &LoopHandle<'static, WaylandState>,
    deadline: Instant,
) -> crate::memory::PoolTimer {
    let timer = Dispatcher::new(Timer::from_deadline(deadline), |_, _, _| {
        crate::memory::pool_timeout();
        crate::graphics::release_pool();
        crate::allocator::trim_heap();
        TimeoutAction::Drop
    });
    let mut token = handle
        .register_dispatcher(timer.clone())
        .expect("failed to insert renderer idle timer");
    let handle = handle.downgrade();
    Box::new(move |deadline| {
        let Some(handle) = handle.upgrade() else {
            return;
        };
        // A timeout already queued in this dispatch must not see the new deadline.
        // Reuse the dispatcher with a fresh registration token.
        handle.remove(token);
        if let Some(deadline) = deadline {
            timer.as_source_mut().set_deadline(deadline);
            token = handle
                .register_dispatcher(timer.clone())
                .expect("failed to move renderer idle timer");
        }
    })
}
