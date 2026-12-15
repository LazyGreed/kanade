use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::allocator;
use crate::changes;

// optional app-level cache cleanup hook invoked once per visit trim on the UI thread
static RELEASE_HOOK: OnceLock<fn()> = OnceLock::new();

pub(crate) fn set_release_hook(hook: fn()) {
    let _ = RELEASE_HOOK.set(hook);
}

// The event loop consumes one request even if several visits ended before the wake.
static TRIM: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Release visit caches on the UI thread after a collapse has faded.
/// This does not invalidate any window or require another frame to be submitted.
pub fn release_visit() {
    if !TRIM.swap(true, Ordering::AcqRel) {
        changes::wake();
    }
}

pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

// true the first time a visit's trim is taken, so a later wake does not trim again
pub(crate) fn take_trim() -> bool {
    if !TRIM.swap(false, Ordering::AcqRel) {
        return false;
    }
    GENERATION.fetch_add(1, Ordering::Release);
    vello::low_level::vello_encoding::release_cold();
    true
}

pub(crate) fn trim_caches() {
    if let Some(hook) = RELEASE_HOOK.get() {
        hook();
    }
    crate::graphics::image::forget_unheld();
    crate::graphics::shape::forget_cold();
    crate::graphics::Renderer::release_outlines();
    crate::graphics::emoji::forget_cold();
    if !crate::window::window_open("settings") {
        crate::widgets::text_input::fields::forget_prefixed("settings ");
        crate::widgets::scroll_area::offsets::forget_prefixed("settings ");
    }
    crate::graphics::release_pool();
    allocator::trim_heap();
}

#[cfg(test)]
pub(crate) fn trim_if_due() -> bool {
    if !take_trim() {
        return false;
    }

    trim_caches();

    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unpoisoned::MutexExt;

    #[test]
    fn visits_trim_once_without_a_frame_or_broadening_pending_changes() {
        let _turn = crate::graphics::image::TEST_TURN.locked();
        let runtime = crate::service::Runtime::current();
        let service = std::any::TypeId::of::<u8>();
        runtime.changes.mark(service);
        release_visit();
        release_visit();
        changes::clear_read();
        changes::note_read(service);
        let pending = changes::take().expect("cleanup must not invalidate every window");
        assert!(pending.touches(&changes::take_read()));
        changes::note_read(std::any::TypeId::of::<u16>());
        assert!(!pending.touches(&changes::take_read()));
        assert!(trim_if_due());
        assert!(!trim_if_due());

        release_visit();
        assert!(changes::take().is_some_and(|changed| changed.is_empty()));
        assert!(trim_if_due());
        assert!(!trim_if_due());
    }
}
