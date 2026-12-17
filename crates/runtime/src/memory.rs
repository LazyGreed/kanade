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

pub(crate) type PoolTimer = Box<dyn FnOnce()>;
type PoolScheduler = Box<dyn Fn(Instant) -> Option<PoolTimer>>;

// Both cold-start renders and visit trims arm full idle eviction once a scheduler is registered.
// Draws move the single deadline forward until rendering stops.
#[derive(Default)]
struct PoolIdle {
    deadline: Option<Instant>,
    timer: Option<PoolTimer>,
    scheduler: Option<PoolScheduler>,
}

impl PoolIdle {
    fn used(&mut self, now: Instant) {
        self.deadline = Some(now + POOL_IDLE);
        self.arm_with_scheduler();
    }

    fn timeout(&mut self, now: Instant) -> Option<Instant> {
        if let Some(deadline) = self.deadline.filter(|deadline| *deadline > now) {
            return Some(deadline);
        }
        self.deadline = None;
        self.timer = None;
        None
    }

    fn arm(&mut self, schedule: impl FnOnce(Instant) -> PoolTimer) {
        if self.timer.is_none()
            && let Some(deadline) = self.deadline
        {
            self.timer = Some(schedule(deadline));
        }
    }

    fn arm_with_scheduler(&mut self) {
        if self.timer.is_none()
            && let Some(deadline) = self.deadline
            && let Some(scheduler) = &self.scheduler
        {
            self.timer = scheduler(deadline);
        }
    }

    fn set_scheduler(&mut self, schedule: impl Fn(Instant) -> Option<PoolTimer> + 'static) {
        self.scheduler = Some(Box::new(schedule));
        self.arm_with_scheduler();
    }

    fn released(&mut self) {
        self.deadline = None;
        if let Some(cancel) = self.timer.take() {
            cancel();
        }
    }
}

thread_local! {
    static POOL: RefCell<PoolIdle> = RefCell::default();
}

pub(crate) fn set_pool_scheduler(schedule: impl Fn(Instant) -> Option<PoolTimer> + 'static) {
    POOL.with_borrow_mut(|pool| pool.set_scheduler(schedule));
}

pub(crate) fn pool_used() {
    POOL.with_borrow_mut(|pool| pool.used(Instant::now()));
}

pub(crate) fn pool_released() {
    POOL.with_borrow_mut(PoolIdle::released);
}

pub(crate) fn defer_pool_release(schedule: impl FnOnce(Instant) -> PoolTimer) {
    POOL.with_borrow_mut(|pool| {
        // Normal window close already released Vello and cancelled its deadline.
        // Surviving windows still own uploads, even if none of them redraw.
        pool.deadline = Some(Instant::now() + POOL_IDLE);
        pool.arm(schedule);
    });
}

// The loop removes the expired source itself. Only explicit teardown cancels it.
pub(crate) fn pool_timeout(now: Instant) -> Option<Instant> {
    POOL.with_borrow_mut(|pool| pool.timeout(now))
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
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn motionless_visit_does_not_arm_full_pool_eviction() {
        let mut pool = PoolIdle::default();
        pool.used(Instant::now());
        assert!(pool.timer.is_none());
    }

    #[test]
    fn reopening_and_continuous_use_move_one_deadline() {
        let mut pool = PoolIdle::default();
        pool.arm(|_| panic!("no renderer to evict"));
        let start = Instant::now();
        pool.used(start);
        let cancelled = Rc::new(Cell::new(0));
        pool.arm(|deadline| {
            assert_eq!(deadline, start + Duration::from_secs(3));
            let cancelled = Rc::clone(&cancelled);
            Box::new(move || cancelled.set(cancelled.get() + 1))
        });
        for second in 1..=10 {
            let now = start + Duration::from_secs(second);
            pool.used(now);
            assert_eq!(pool.deadline, Some(now + POOL_IDLE));
            assert_eq!(cancelled.get(), 0);
            pool.arm(|_| panic!("duplicate timer"));
        }
        pool.released();
        pool.released();
        assert_eq!(cancelled.get(), 1);
        pool.arm(|_| panic!("explicit teardown left a deadline"));
    }

    #[test]
    fn hiding_one_window_does_not_evict_another_windows_active_pool() {
        let mut pool = PoolIdle::default();
        let start = Instant::now();
        pool.used(start);
        pool.arm(|_| Box::new(|| panic!("idle timeout cancelled explicitly")));
        let next_draw = start + Duration::from_secs(2);
        pool.used(next_draw);
        pool.arm(|_| panic!("second hide registered another timer"));
        assert_eq!(pool.timeout(start + POOL_IDLE), Some(next_draw + POOL_IDLE));
        assert!(pool.timer.is_some());
        assert_eq!(pool.timeout(next_draw + POOL_IDLE), None);
        assert!(pool.timer.is_none());
        pool.released();
    }

    #[test]
    fn normal_close_rearms_cleanup_without_another_draw() {
        pool_used();
        defer_pool_release(|_| Box::new(|| {}));
        pool_released();

        let closed = Instant::now();
        defer_pool_release(|deadline| {
            assert!(deadline >= closed + POOL_IDLE);
            Box::new(|| panic!("expired timer was cancelled"))
        });
        let deadline = pool_timeout(closed).expect("surviving windows still need cleanup");
        assert_eq!(pool_timeout(deadline), None);
        pool_released();
    }

    #[test]
    fn expiration_disarms_until_another_visit_trim() {
        pool_used();
        defer_pool_release(|_| Box::new(|| panic!("expired timer was cancelled")));
        assert_eq!(pool_timeout(Instant::now() + POOL_IDLE), None);
        pool_released();
        pool_used();
        POOL.with_borrow(|pool| assert!(pool.timer.is_none()));
        defer_pool_release(|_| Box::new(|| {}));
        POOL.with_borrow(|pool| assert!(pool.timer.is_some()));
        pool_released();
    }

    #[test]
    fn cold_start_render_arms_idle_pool_eviction_and_rearms_after_expiry() {
        let mut pool = PoolIdle::default();
        let scheduled = Rc::new(Cell::new(0usize));
        let scheduled_cb = Rc::clone(&scheduled);
        pool.set_scheduler(move |_| {
            scheduled_cb.set(scheduled_cb.get() + 1);
            Some(Box::new(|| {}))
        });

        let start = Instant::now();
        // Cold-start render arms the timer without any release_visit().
        pool.used(start);
        assert_eq!(scheduled.get(), 1);
        assert!(pool.timer.is_some());

        // Subsequent renders move the deadline without registering duplicate timers.
        let second = start + Duration::from_secs(1);
        pool.used(second);
        assert_eq!(scheduled.get(), 1);
        assert_eq!(pool.timeout(start + POOL_IDLE), Some(second + POOL_IDLE));
        assert!(pool.timer.is_some());

        // Reaching the moved deadline fires eviction and clears the timer.
        assert_eq!(pool.timeout(second + POOL_IDLE), None);
        assert!(pool.timer.is_none());

        // A later render re-arms idle eviction automatically.
        let later = second + POOL_IDLE + Duration::from_secs(5);
        pool.used(later);
        assert_eq!(scheduled.get(), 2);
        assert!(pool.timer.is_some());
        pool.released();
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
