//! Shared timer/polling reactor and bounded blocking worker pool.
//!
//! Replaces dozens of mostly-idle sleeping/polling source threads with one lazily-started
//! `"kanade-reactor"` thread (`256 KiB` stack) backed by a `BinaryHeap` + `Mutex` + `Condvar`
//! (zero busy-wait; sleeps until the exact next deadline and wakes immediately on any new task
//! or nudge). Blocking I/O (HTTP fetches, D-Bus calls, process spawns) is dispatched to a
//! bounded 4-thread worker pool (`512 KiB` stacks) so the reactor never stalls.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kanade_runtime::MutexExt;

use crate::supervise;

/// Stack size for the shared reactor thread (`256 KiB`).
pub const REACTOR_STACK_SIZE: usize = 256 * 1024;

/// Stack size for each worker thread in the bounded blocking pool (`512 KiB`).
pub const WORKER_STACK_SIZE: usize = 512 * 1024;

/// Maximum number of threads in the shared blocking worker pool.
const WORKER_POOL_SIZE: usize = 4;

/// Panic-safe RAII guard that resets an [`AtomicBool`] to `false` on drop and optionally invokes
/// a wakeup callback so in-flight state never wedges after a worker panic.
pub struct AtomicGuard {
    flag: Arc<AtomicBool>,
    on_drop: Option<Box<dyn FnOnce() + Send>>,
}

impl AtomicGuard {
    pub fn new(flag: Arc<AtomicBool>) -> Self {
        Self {
            flag,
            on_drop: None,
        }
    }

    pub fn with_wake(flag: Arc<AtomicBool>, wake: impl FnOnce() + Send + 'static) -> Self {
        Self {
            flag,
            on_drop: Some(Box::new(wake)),
        }
    }
}

impl Drop for AtomicGuard {
    fn drop(&mut self) {
        self.flag.store(false, AtomicOrdering::Release);
        if let Some(wake) = self.on_drop.take() {
            wake();
        }
    }
}

/// When a reactor task should run next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Run again at this monotonic instant (or earlier if nudged).
    At(Instant),
    /// Run again after this duration from now (or earlier if nudged).
    After(Duration),
    /// Sleep until explicitly nudged via [`WakeHandle::wake`] or [`WakeHandle::wake_at`].
    Wait,
    /// Remove the task from the reactor permanently.
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TaskId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    when: Instant,
    id: TaskId,
    generation: u64,
}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reverse ordering so BinaryHeap pops the earliest deadline first.
        other
            .when
            .cmp(&self.when)
            .then_with(|| other.id.0.cmp(&self.id.0))
            .then_with(|| other.generation.cmp(&self.generation))
    }
}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct TaskSlot {
    name: &'static str,
    task: Option<Box<dyn FnMut() -> Next + Send>>,
    generation: u64,
    pending_wake: Option<Instant>,
    canceled: bool,
    restarts: u32,
    last_panic: Option<Instant>,
}

struct State {
    next_id: u64,
    tasks: HashMap<TaskId, TaskSlot>,
    heap: BinaryHeap<Entry>,
    shutdown: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// Handle to wake, reschedule, or cancel a task registered on a [`Reactor`].
#[derive(Clone)]
pub struct WakeHandle {
    shared: Arc<Shared>,
    id: TaskId,
}

impl WakeHandle {
    /// Wakes the task immediately (schedules it at `Instant::now()`).
    pub fn wake(&self) {
        self.wake_at(Instant::now());
    }

    /// Reschedules the task to run at `at`.
    pub fn wake_at(&self, at: Instant) {
        let mut state = self.shared.state.locked();
        let Some(slot) = state.tasks.get_mut(&self.id) else {
            return;
        };
        if slot.canceled {
            return;
        }

        if slot.task.is_none() {
            // Task is currently executing; record earliest requested wakeup so it is never lost.
            slot.pending_wake = Some(slot.pending_wake.map_or(at, |prev| prev.min(at)));
            return;
        }

        slot.generation = slot.generation.wrapping_add(1);
        let generation = slot.generation;
        state.heap.push(Entry {
            when: at,
            id: self.id,
            generation,
        });
        self.shared.wake.notify_one();
    }

    /// Cancels and removes the task from the reactor.
    pub fn cancel(&self) {
        let mut state = self.shared.state.locked();
        let remove_now = if let Some(slot) = state.tasks.get_mut(&self.id) {
            slot.canceled = true;
            slot.generation = slot.generation.wrapping_add(1);
            slot.task.is_some()
        } else {
            false
        };

        if remove_now {
            state.tasks.remove(&self.id);
        }
        self.shared.wake.notify_one();
    }
}

/// A single-threaded timer/nudge scheduler backed by a min-heap and condvar.
pub struct Reactor {
    shared: Arc<Shared>,
    _thread: Mutex<Option<JoinHandle<()>>>,
}

impl Reactor {
    /// Starts a new reactor thread with a `256 KiB` stack.
    pub fn new(thread_name: &str) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                next_id: 1,
                tasks: HashMap::new(),
                heap: BinaryHeap::new(),
                shutdown: false,
            }),
            wake: Condvar::new(),
        });

        let loop_shared = Arc::clone(&shared);
        let handle = match thread::Builder::new()
            .name(thread_name.to_owned())
            .stack_size(REACTOR_STACK_SIZE)
            .spawn(move || run_loop(&loop_shared))
        {
            Ok(handle) => Some(handle),
            Err(error) => {
                let why = format!("cannot start a thread: {error}");
                eprintln!("kanade: {thread_name} {why}");
                supervise::stopped(thread_name, why);
                None
            }
        };

        Self {
            shared,
            _thread: Mutex::new(handle),
        }
    }

    /// Registers `task` on this reactor with an initial schedule and returns its [`WakeHandle`].
    pub fn schedule(
        &self,
        name: &'static str,
        initial: Next,
        task: impl FnMut() -> Next + Send + 'static,
    ) -> WakeHandle {
        let now = Instant::now();
        let initial_at = match initial {
            Next::At(at) => Some(at),
            Next::After(delay) => Some(now + delay),
            Next::Wait => None,
            Next::Stop => {
                return WakeHandle {
                    shared: Arc::clone(&self.shared),
                    id: TaskId(0),
                };
            }
        };

        let mut state = self.shared.state.locked();
        let id = TaskId(state.next_id);
        state.next_id = state.next_id.wrapping_add(1);

        state.tasks.insert(
            id,
            TaskSlot {
                name,
                task: Some(Box::new(task)),
                generation: 1,
                pending_wake: None,
                canceled: false,
                restarts: 0,
                last_panic: None,
            },
        );

        if let Some(when) = initial_at {
            state.heap.push(Entry {
                when,
                id,
                generation: 1,
            });
            self.shared.wake.notify_one();
        }

        WakeHandle {
            shared: Arc::clone(&self.shared),
            id,
        }
    }

    #[cfg(test)]
    fn shutdown(&self) {
        {
            let mut state = self.shared.state.locked();
            state.shutdown = true;
            state.tasks.clear();
            state.heap.clear();
            self.shared.wake.notify_all();
        }
        if let Some(handle) = self._thread.locked().take() {
            let _ = handle.join();
        }
    }
}

fn run_loop(shared: &Shared) {
    loop {
        let (id, name, mut task) = {
            let mut state = shared.state.locked();

            loop {
                if state.shutdown {
                    return;
                }

                // Discard stale, canceled, or currently-running entries.
                while let Some(top) = state.heap.peek().copied() {
                    let valid = state.tasks.get(&top.id).is_some_and(|slot| {
                        !slot.canceled && slot.generation == top.generation && slot.task.is_some()
                    });
                    if valid {
                        break;
                    }
                    state.heap.pop();
                }

                let Some(top) = state.heap.peek().copied() else {
                    state = shared
                        .wake
                        .wait(state)
                        .unwrap_or_else(|poison| poison.into_inner());
                    continue;
                };

                let now = Instant::now();
                if top.when > now {
                    let wait = top.when.saturating_duration_since(now);
                    let (guard, _) = shared
                        .wake
                        .wait_timeout(state, wait)
                        .unwrap_or_else(|poison| poison.into_inner());
                    state = guard;
                    continue;
                }

                state.heap.pop();
                let Some(slot) = state.tasks.get_mut(&top.id) else {
                    continue;
                };
                let Some(task) = slot.task.take() else {
                    continue;
                };
                slot.pending_wake = None;
                break (top.id, slot.name, task);
            }
        };

        let outcome = panic::catch_unwind(AssertUnwindSafe(&mut task));

        let mut panicked_payload = None;
        let next = match outcome {
            Ok(next) => Some(next),
            Err(payload) => {
                panicked_payload = Some(payload);
                None
            }
        };

        if let Some(payload) = panicked_payload {
            supervise::panicked(name, payload.as_ref());
        }

        let mut state = shared.state.locked();
        if state.shutdown {
            return;
        }

        let Some(slot) = state.tasks.get_mut(&id) else {
            continue;
        };

        if slot.canceled {
            state.tasks.remove(&id);
            continue;
        }

        let desired = match next {
            Some(Next::At(at)) => Some(at),
            Some(Next::After(delay)) => Some(Instant::now() + delay),
            Some(Next::Wait) => None,
            Some(Next::Stop) => {
                state.tasks.remove(&id);
                continue;
            }
            None => {
                let now = Instant::now();
                let limit = supervise::restart_limit(name);
                if slot
                    .last_panic
                    .is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_secs(60))
                {
                    slot.restarts = 0;
                }
                slot.last_panic = Some(now);
                if limit == Some(slot.restarts) {
                    let why = format!("exhausted {} restarts after repeated panics", slot.restarts);
                    eprintln!("kanade: {name} stopped: {why}");
                    state.tasks.remove(&id);
                    drop(state);
                    supervise::stopped(name, why);
                    continue;
                }
                slot.restarts = slot.restarts.saturating_add(1);
                eprintln!(
                    "kanade: {name} panicked, restart {} in {:?}",
                    slot.restarts,
                    supervise::RESTART
                );
                Some(now + supervise::RESTART)
            }
        };

        slot.task = Some(task);
        let pending = slot.pending_wake.take();
        let when = match (desired, pending) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };

        if let Some(when) = when {
            slot.generation = slot.generation.wrapping_add(1);
            let generation = slot.generation;
            state.heap.push(Entry {
                when,
                id,
                generation,
            });
        }
    }
}

static GLOBAL_REACTOR: OnceLock<Reactor> = OnceLock::new();

fn global_reactor() -> &'static Reactor {
    GLOBAL_REACTOR.get_or_init(|| Reactor::new("kanade-reactor"))
}

/// Schedules a task on Kanade's lazily-started global reactor thread (`"kanade-reactor"`).
pub fn schedule(
    name: &'static str,
    initial: Next,
    task: impl FnMut() -> Next + Send + 'static,
) -> WakeHandle {
    global_reactor().schedule(name, initial, task)
}

type BlockingJob = Box<dyn FnOnce() + Send + 'static>;

struct PoolState {
    queue: VecDeque<BlockingJob>,
    shutdown: bool,
}

struct WorkerPool {
    shared: Arc<(Mutex<PoolState>, Condvar)>,
    #[cfg(test)]
    workers: Mutex<Vec<JoinHandle<()>>>,
}

impl WorkerPool {
    fn new(size: usize, prefix: &str) -> Self {
        let shared = Arc::new((
            Mutex::new(PoolState {
                queue: VecDeque::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));

        #[cfg(test)]
        let mut workers = Vec::with_capacity(size);

        for index in 0..size {
            let shared = Arc::clone(&shared);
            let name = format!("{prefix}-{}", index + 1);
            let spawn_name = name.clone();
            match thread::Builder::new()
                .name(name.clone())
                .stack_size(WORKER_STACK_SIZE)
                .spawn(move || worker_loop(&shared, &spawn_name))
            {
                Ok(handle) => {
                    #[cfg(test)]
                    workers.push(handle);
                    #[cfg(not(test))]
                    drop(handle);
                }
                Err(error) => {
                    let why = format!("cannot start a thread: {error}");
                    eprintln!("kanade: {name} {why}");
                    supervise::stopped(&name, why);
                }
            }
        }

        Self {
            shared,
            #[cfg(test)]
            workers: Mutex::new(workers),
        }
    }

    fn spawn(&self, job: impl FnOnce() + Send + 'static) {
        let (lock, wake) = &*self.shared;
        lock.locked().queue.push_back(Box::new(job));
        wake.notify_one();
    }

    #[cfg(test)]
    fn shutdown(&self) {
        let (lock, wake) = &*self.shared;
        {
            let mut state = lock.locked();
            state.shutdown = true;
            wake.notify_all();
        }
        for handle in self.workers.locked().drain(..) {
            let _ = handle.join();
        }
    }
}

fn worker_loop(shared: &(Mutex<PoolState>, Condvar), name: &str) {
    let (lock, wake) = shared;
    loop {
        let job = {
            let mut state = lock.locked();
            loop {
                if let Some(job) = state.queue.pop_front() {
                    break job;
                }
                if state.shutdown {
                    return;
                }
                state = wake
                    .wait(state)
                    .unwrap_or_else(|poison| poison.into_inner());
            }
        };

        if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(job)) {
            supervise::panicked(name, payload.as_ref());
        }
    }
}

static WORKER_POOL: OnceLock<WorkerPool> = OnceLock::new();

/// Dispatches a blocking I/O job to Kanade's lazily-started bounded 4-thread worker pool
/// (`512 KiB` stacks), keeping the reactor thread non-blocking.
pub fn spawn_blocking(job: impl FnOnce() + Send + 'static) {
    WORKER_POOL
        .get_or_init(|| WorkerPool::new(WORKER_POOL_SIZE, "kanade-pool"))
        .spawn(job);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    #[test]
    fn tasks_fire_in_deadline_order() {
        let reactor = Reactor::new("test-reactor-order");
        let (tx, rx) = mpsc::channel();
        let now = Instant::now();

        let tx3 = tx.clone();
        reactor.schedule(
            "third",
            Next::At(now + Duration::from_millis(60)),
            move || {
                let _ = tx3.send(3);
                Next::Stop
            },
        );

        let tx1 = tx.clone();
        reactor.schedule(
            "first",
            Next::At(now + Duration::from_millis(10)),
            move || {
                let _ = tx1.send(1);
                Next::Stop
            },
        );

        let tx2 = tx;
        reactor.schedule(
            "second",
            Next::At(now + Duration::from_millis(35)),
            move || {
                let _ = tx2.send(2);
                Next::Stop
            },
        );

        let got = vec![
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        ];
        assert_eq!(got, vec![1, 2, 3]);
        reactor.shutdown();
    }

    #[test]
    fn nudge_wakes_waiting_task_immediately() {
        let reactor = Reactor::new("test-reactor-nudge");
        let (tx, rx) = mpsc::channel();

        let handle = reactor.schedule("waiter", Next::Wait, move || {
            let _ = tx.send(Instant::now());
            Next::Wait
        });

        // Should not fire on its own while waiting.
        assert!(rx.recv_timeout(Duration::from_millis(40)).is_err());

        let nudged = Instant::now();
        handle.wake();
        let fired = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(
            fired.saturating_duration_since(nudged) < Duration::from_millis(200),
            "nudge wakeup took too long"
        );

        reactor.shutdown();
    }

    #[test]
    fn reschedule_and_cancel_work_cleanly() {
        let reactor = Reactor::new("test-reactor-cancel");
        let runs = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();

        let runs_a = Arc::clone(&runs);
        let handle = reactor.schedule("resched", Next::After(Duration::from_secs(60)), move || {
            let n = runs_a.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = tx.send(n);
            Next::After(Duration::from_secs(60))
        });

        // Reschedule from 60s down to 15ms.
        handle.wake_at(Instant::now() + Duration::from_millis(15));
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), 1);

        // Cancel and verify subsequent wake does nothing.
        handle.cancel();
        handle.wake();
        assert!(rx.recv_timeout(Duration::from_millis(60)).is_err());
        assert_eq!(runs.load(Ordering::SeqCst), 1);

        reactor.shutdown();
    }

    #[test]
    fn waiting_reactor_does_not_spin() {
        let reactor = Reactor::new("test-reactor-nospin");
        let ticks = Arc::new(AtomicUsize::new(0));
        let ticks_clone = Arc::clone(&ticks);

        let _handle = reactor.schedule(
            "far-future",
            Next::After(Duration::from_secs(3600)),
            move || {
                ticks_clone.fetch_add(1, Ordering::SeqCst);
                Next::Wait
            },
        );

        thread::sleep(Duration::from_millis(60));
        assert_eq!(ticks.load(Ordering::SeqCst), 0);
        reactor.shutdown();
    }

    #[test]
    fn nudge_during_task_execution_is_not_lost() {
        let reactor = Reactor::new("test-reactor-in-flight-nudge");
        let (started_tx, started_rx) = mpsc::channel();
        let (gate_tx, gate_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let count = Arc::new(AtomicUsize::new(0));
        let count_c = Arc::clone(&count);

        let handle = reactor.schedule("in-flight", Next::Wait, move || {
            let n = count_c.fetch_add(1, Ordering::SeqCst) + 1;
            if n == 1 {
                let _ = started_tx.send(());
                let _ = gate_rx.recv_timeout(Duration::from_secs(2));
            }
            let _ = done_tx.send(n);
            Next::Wait
        });

        handle.wake();
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();

        // Nudge while the first run is still executing.
        handle.wake();
        let _ = gate_tx.send(());

        assert_eq!(done_rx.recv_timeout(Duration::from_secs(1)).unwrap(), 1);
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(1)).unwrap(), 2);
        reactor.shutdown();
    }

    #[test]
    fn worker_pool_runs_jobs_and_survives_panics() {
        let pool = WorkerPool::new(2, "test-pool");
        let (tx, rx) = mpsc::channel();

        pool.spawn(|| panic!("expected worker test panic"));
        pool.spawn(move || {
            let _ = tx.send(42);
        });

        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 42);
        pool.shutdown();
    }

    #[test]
    fn atomic_guard_resets_flag_and_wakes_on_panic() {
        let flag = Arc::new(AtomicBool::new(true));
        let woke = Arc::new(AtomicBool::new(false));
        let flag_c = Arc::clone(&flag);
        let woke_c = Arc::clone(&woke);

        let result = panic::catch_unwind(AssertUnwindSafe(move || {
            let _guard = AtomicGuard::with_wake(flag_c, move || {
                woke_c.store(true, AtomicOrdering::Release);
            });
            panic!("simulated worker panic");
        }));

        assert!(result.is_err());
        assert!(!flag.load(AtomicOrdering::Acquire));
        assert!(woke.load(AtomicOrdering::Acquire));
    }

    #[test]
    fn worker_pool_config_has_tls_headroom() {
        const {
            assert!(WORKER_STACK_SIZE >= 512 * 1024);
            assert!(WORKER_POOL_SIZE >= 4);
        }
    }
}
