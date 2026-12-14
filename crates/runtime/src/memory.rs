use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::allocator;
use crate::changes;

// optional app-level cache cleanup hook invoked once per visit trim on the UI thread
static RELEASE_HOOK: OnceLock<fn()> = OnceLock::new();

pub(crate) fn set_release_hook(hook: fn()) {
    let _ = RELEASE_HOOK.set(hook);
}

// a collapse has faded; the next frames drop what the visit cached, then one trim
static AFTER_FRAME: AtomicBool = AtomicBool::new(false);

// set by that frame; the event loop trims once, not per frame
static TRIM: AtomicBool = AtomicBool::new(false);

// windows drop glyph pictures from a visit when this moves, once, not on every frame
static GENERATION: AtomicU64 = AtomicU64::new(0);

/*
 * a Surface visit ended at Rest and has faded out. the next frame drops vello
 * encodings and glyph pictures that visit left; the event loop then trims once.
 * the Rest clock's letters stay in the atlas
 */
pub fn release_visit() {
    GENERATION.fetch_add(1, Ordering::Release);

    vello::low_level::vello_encoding::release_cold();

    AFTER_FRAME.store(true, Ordering::Release);

    // Share one redraw with any service writes already pending for this visit.
    changes::mark_all();
}

pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

// called after a frame, once the visit's pictures and the view's tree are dropped
pub(crate) fn note_drawn() {
    if !AFTER_FRAME.swap(false, Ordering::AcqRel) {
        return;
    }

    TRIM.store(true, Ordering::Release);

    changes::wake();
}

// true the first time a visit's trim is taken, so a later wake does not trim again
pub(crate) fn take_trim() -> bool {
    TRIM.swap(false, Ordering::AcqRel)
}

pub(crate) fn trim_caches() {
    crate::graphics::image::forget_unheld();
    crate::graphics::shape::forget_cold();
    crate::graphics::emoji::forget_cold();
    if !crate::window::window_open("settings") {
        crate::widgets::text_input::fields::forget_prefixed("settings ");
        crate::widgets::scroll_area::offsets::forget_prefixed("settings ");
    }
    crate::graphics::release_pool();
    if let Some(hook) = RELEASE_HOOK.get() {
        hook();
    }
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
    fn a_visit_trims_once_after_its_frame() {
        let _turn = crate::graphics::image::TEST_TURN.locked();
        let runtime = crate::service::Runtime::current();
        runtime.changes.mark(std::any::TypeId::of::<u8>());
        release_visit();
        assert!(changes::take().is_none());
        assert!(changes::take().is_some_and(|changed| changed.is_empty()));

        assert!(!trim_if_due());

        note_drawn();
        note_drawn();

        assert!(trim_if_due());
        assert!(!trim_if_due());
    }
}
