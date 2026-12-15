use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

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
    crate::graphics::Gpu::poll_device();
    allocator::trim_heap();
}

const POOL_IDLE: Duration = Duration::from_secs(3);

pub(crate) type PoolTimer = Box<dyn FnMut(Option<Instant>)>;

// The two Vello renderers share a lifetime on the UI thread. Only a visit trim
// arms eviction. Subsequent draws move that one deadline until rendering stops.
#[derive(Default)]
struct PoolIdle {
    deadline: Option<Instant>,
    timer: Option<PoolTimer>,
}

impl PoolIdle {
    fn used(&mut self, now: Instant) {
        self.deadline = Some(now + POOL_IDLE);
        if let Some(update) = &mut self.timer {
            update(self.deadline);
        }
    }

    fn arm(&mut self, schedule: impl FnOnce(Instant) -> PoolTimer) {
        if self.timer.is_none()
            && let Some(deadline) = self.deadline
        {
            self.timer = Some(schedule(deadline));
        }
    }

    fn released(&mut self) {
        self.deadline = None;
        if let Some(mut cancel) = self.timer.take() {
            cancel(None);
        }
    }
}

thread_local! {
    static POOL: RefCell<PoolIdle> = RefCell::default();
}

pub(crate) fn pool_used() {
    POOL.with_borrow_mut(|pool| pool.used(Instant::now()));
}

pub(crate) fn pool_released() {
    POOL.with_borrow_mut(PoolIdle::released);
}

pub(crate) fn defer_pool_release(schedule: impl FnOnce(Instant) -> PoolTimer) {
    POOL.with_borrow_mut(|pool| pool.arm(schedule));
}

// The loop removes the expired source itself. Only explicit teardown cancels it.
pub(crate) fn pool_timeout() {
    POOL.with_borrow_mut(|pool| pool.timer = None);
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
mod pool_tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn reopening_and_continuous_use_move_one_deadline() {
        let mut pool = PoolIdle::default();
        pool.arm(|_| panic!("no renderer to evict"));
        let start = Instant::now();
        pool.used(start);
        let updates = Rc::new(RefCell::new(Vec::new()));
        pool.arm(|deadline| {
            assert_eq!(deadline, start + Duration::from_secs(3));
            let updates = Rc::clone(&updates);
            Box::new(move |next| updates.borrow_mut().push(next))
        });
        for second in 1..=10 {
            let now = start + Duration::from_secs(second);
            pool.used(now);
            assert_eq!(updates.borrow()[second as usize - 1], Some(now + POOL_IDLE));
            pool.arm(|_| panic!("duplicate timer"));
        }
        pool.released();
        pool.released();
        assert_eq!(updates.borrow().len(), 11);
        assert_eq!(updates.borrow().last(), Some(&None));
        pool.arm(|_| panic!("explicit teardown left a deadline"));
    }

    #[test]
    fn expiration_disarms_until_another_visit_trim() {
        pool_used();
        defer_pool_release(|_| Box::new(|_| panic!("expired timer was updated")));
        pool_timeout();
        pool_released();
        pool_used();
        POOL.with_borrow(|pool| assert!(pool.timer.is_none()));
        defer_pool_release(|_| Box::new(|next| assert!(next.is_none())));
        POOL.with_borrow(|pool| assert!(pool.timer.is_some()));
        pool_released();
    }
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
