//! Kanade's shared state: one value per type, read by views, written by
//! Sources and input handlers.
//!
//! Each Service lives until the program exits and listens on its own thread,
//! started on first use and started again 5 s after a panic. A view's read is
//! noted, and a finished write draws again the windows whose last view read it; a
//! Service read and written by part (`read_part`, `Write::part`) draws only the windows that read
//! the part written.
//! What `watch`es a Service is derived from it by the runtime, in order, before
//! the next draw (`derive`), not by the writer.
use std::any::{self, Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::panic;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};
use std::thread;
use std::time::Duration;

use crate::unpoisoned::{MutexExt, RwLockExt};
use crate::{changes, timing};

pub trait Service: Send + Sync + Sized + 'static {
    fn new() -> Self;

    fn interval() -> Duration {
        Duration::from_secs(1)
    }

    /// Reads the source again and says whether anything a window shows changed.
    fn update(&mut self) -> bool {
        false
    }

    /// Runs on the Service's own thread, so waiting here never stalls drawing.
    /// Services changed only by events or input leave this empty; polling Services
    /// override it with their own loop and set `LISTENS = true`.
    const LISTENS: bool = false;

    fn listen() {}

    fn read() -> RwLockReadGuard<'static, Self> {
        changes::note_read(TypeId::of::<Self>());

        find::<Self>().reading()
    }

    /// Reads one part of the Service that `key` names. A write of that part
    /// (`Write::part`) draws the window again, and so does one that names no
    /// part, as it may have changed any; a write of another part does not.
    fn read_part(key: &impl Hash) -> RwLockReadGuard<'static, Self> {
        changes::note_read_scope(changes::scope::<Self>(key));

        find::<Self>().reading()
    }

    /// For Sources and input handlers. Inside a view a read of the same
    /// Service is still held, so this would wait forever.
    fn write() -> Write<Self> {
        let guard = find::<Self>().writing();

        Write {
            guard,
            notify: WriteNotify {
                quiet: false,
                parts: Vec::new(),
                _service: PhantomData,
            },
        }
    }
}

pub struct Write<S: 'static> {
    // dropped before `notify`, so what watches the Service may read it without deadlocking
    guard: RwLockWriteGuard<'static, S>,
    notify: WriteNotify<S>,
}

struct WriteNotify<S: 'static> {
    // the write changed nothing a window shows
    quiet: bool,

    // the parts it changed, as far as it says: it draws only the windows that read those
    parts: Vec<changes::Scope>,

    _service: PhantomData<fn() -> S>,
}

impl<S: 'static> Write<S> {
    /// This write changed what `key` names, which windows read with
    /// `read_part`. A write that names parts, and only those, draws the
    /// windows that read them and the ones that read the whole Service.
    pub fn part(&mut self, key: &impl Hash) {
        self.notify.parts.push(changes::scope::<S>(key));
    }
}

impl<S> Write<S> {
    /// This write changed nothing a window shows, so it redraws nothing.
    pub fn quiet(&mut self) {
        self.notify.quiet = true;
    }
}

impl<S> Deref for Write<S> {
    type Target = S;

    fn deref(&self) -> &S {
        &self.guard
    }
}

impl<S> DerefMut for Write<S> {
    fn deref_mut(&mut self) -> &mut S {
        &mut self.guard
    }
}

impl<S: 'static> Drop for WriteNotify<S> {
    fn drop(&mut self) {
        if self.quiet {
            return;
        }

        // with KANADE_FRAMES, the frame log also says which Service woke the windows
        if timing::enabled() {
            eprintln!("change {}", any::type_name::<S>());
        }

        // a write that panicked halfway leaves the rest to the restart
        let derive = !thread::panicking();

        for runtime in Runtime::targets() {
            runtime.mark_write(TypeId::of::<S>(), &self.parts, derive);
        }

        self.parts.clear();
    }
}

type Watcher = (TypeId, fn());

/*
 * One runtime's invalidation state: the watchers it runs, the services written since its last
 * derive, and what its windows have read since they last looked (in `changes`). A process can run
 * more than one runtime (tests, a second shell), so none of it is shared: a thread uses the
 * runtime installed on it, a source thread reaches the one its shell activated, and a write
 * reaches that runtime whichever thread made it.
 */
pub(crate) struct Runtime {
    pub(crate) changes: changes::Invalidation,
    watchers: Mutex<Vec<Watcher>>,
    pending: Mutex<Vec<TypeId>>,
}

impl Runtime {
    fn new() -> Self {
        Self {
            changes: changes::Invalidation::new(),
            watchers: Mutex::new(Vec::new()),
            pending: Mutex::new(Vec::new()),
        }
    }

    fn local() -> Option<Arc<Self>> {
        CURRENT.with(|current| current.borrow().clone())
    }

    // the runtime this thread works for, if it has one or a shell activated one
    fn existing() -> Option<Arc<Self>> {
        Self::local().or_else(active)
    }

    // the runtime this thread works for: its own, else the one a shell activated, else a new one
    pub(crate) fn current() -> Arc<Self> {
        if let Some(runtime) = Self::existing() {
            return runtime;
        }

        Self::install(Arc::new(Self::new()))
    }

    pub(crate) fn install(runtime: Arc<Self>) -> Arc<Self> {
        {
            let mut runtimes = RUNTIMES.locked();

            if !runtimes
                .iter()
                .any(|each| each.ptr_eq(&Arc::downgrade(&runtime)))
            {
                runtimes.push(Arc::downgrade(&runtime));
            }
        }

        CURRENT.with(|current| *current.borrow_mut() = Some(Arc::clone(&runtime)));

        runtime
    }

    // makes this the runtime threads without one of their own work for
    pub(crate) fn activate(runtime: Arc<Self>) {
        let runtime = Self::install(runtime);
        *ACTIVE.writing() = Arc::downgrade(&runtime);
    }

    pub(crate) fn live() -> Vec<Arc<Self>> {
        let mut runtimes = RUNTIMES.locked();
        runtimes.retain(|runtime| runtime.strong_count() > 0);
        runtimes.iter().filter_map(Weak::upgrade).collect()
    }

    // the runtimes a write or wake reaches
    pub(crate) fn targets() -> Vec<Arc<Self>> {
        if let Some(runtime) = Self::local() {
            return vec![runtime];
        }

        if let Some(runtime) = active() {
            return vec![runtime];
        }

        let live = Self::live();

        if !live.is_empty() {
            return live;
        }

        vec![Self::current()]
    }

    fn mark_write(&self, service: TypeId, parts: &[changes::Scope], derive: bool) {
        if derive {
            let mut pending = self.pending.locked();

            if !pending.contains(&service) {
                pending.push(service);
            }
        }

        if parts.is_empty() {
            self.changes.mark(service);
        } else {
            self.changes.mark_scopes(parts.iter().copied());
        }
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Runtime>>> = const { RefCell::new(None) };
}

// every runtime made in this process, so a thread without one of its own can reach it
static RUNTIMES: Mutex<Vec<Weak<Runtime>>> = Mutex::new(Vec::new());

// the runtime a shell activated, for its threads and sources that have no runtime of their own
static ACTIVE: RwLock<Weak<Runtime>> = RwLock::new(Weak::new());

fn active() -> Option<Arc<Runtime>> {
    ACTIVE.reading().upgrade()
}

// how many rounds of derived writes `derive` follows before it leaves the rest to the next wake
const PASSES: usize = 16;

/// Runs `then` before the next draw after any write of `S` that changed
/// something a window shows, on the runtime's thread, so what follows from a
/// Service's change is worked out once, wherever it was written, by code the
/// writer does not know. Derived updates run in the order they were watched,
/// so one that reads what another derives asks to come after it. `then` may
/// write Services, which derives again, and must not block.
pub fn watch<S: Service>(then: fn()) {
    Runtime::current()
        .watchers
        .locked()
        .push((TypeId::of::<S>(), then));
}

/// Runs what `watch`es each Service written since it last ran, until the
/// derived writes settle. The runtime calls it before it looks at what
/// changed and before a window's view reads, so a draw shows every derived
/// value. A derived update that panics is reported and the shell goes on.
pub fn derive() {
    // nothing can watch a Service in a runtime this thread has not made or been given
    let Some(runtime) = Runtime::existing() else {
        return;
    };

    for _ in 0..PASSES {
        let written = std::mem::take(&mut *runtime.pending.locked());

        if written.is_empty() {
            return;
        }

        let then: Vec<fn()> = runtime
            .watchers
            .locked()
            .iter()
            .filter(|(service, _)| written.contains(service))
            .map(|&(_, then)| then)
            .collect();

        for then in then {
            if panic::catch_unwind(then).is_err() {
                eprintln!("kanade: a derived update panicked, going on without it");
            }
        }
    }

    // a cycle of watchers: what is left runs after the next write, the shell stays responsive
    eprintln!("kanade: derived updates did not settle in {PASSES} rounds");
}

type Store = HashMap<TypeId, &'static (dyn Any + Send + Sync)>;

static SERVICES: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(HashMap::new()));

thread_local! {
    // Services live for `'static`, so each thread caches its looked-up pointers without locking SERVICES.
    static LOCAL_SERVICES: RefCell<Store> = RefCell::new(HashMap::new());
}

// how long a Service that panicked waits before it listens again
pub const RESTART_DELAY: Duration = Duration::from_secs(5);

type Report = fn(&str, &(dyn Any + Send));

static REPORT: OnceLock<Report> = OnceLock::new();

/// `report` hears each panic of a Service's `listen`, with the Service's name and the payload, so
/// a program can say which Service went wrong. Set once, before the first Service is used.
pub fn on_panic(report: Report) {
    let _ = REPORT.set(report);
}

fn find<S: Service>() -> &'static RwLock<S> {
    let id = TypeId::of::<S>();

    if let Some(service) = LOCAL_SERVICES.with_borrow(|local| {
        local
            .get(&id)
            .copied()
            .and_then(|service| service.downcast_ref::<RwLock<S>>())
    }) {
        return service;
    }

    let existing = SERVICES
        .locked()
        .get(&id)
        .copied()
        .and_then(|service| service.downcast_ref::<RwLock<S>>());
    if let Some(service) = existing {
        LOCAL_SERVICES.with_borrow_mut(|local| {
            local.insert(id, service);
        });
        return service;
    }

    // made outside the lock, as a Service's new may read another Service
    let made = RwLock::new(S::new());

    let mut services = SERVICES.locked();

    // another thread made it meanwhile: theirs is the one, listening already
    if let Some(service) = services
        .get(&id)
        .copied()
        .and_then(|service| service.downcast_ref::<RwLock<S>>())
    {
        drop(services);
        LOCAL_SERVICES.with_borrow_mut(|local| {
            local.insert(id, service);
        });
        return service;
    }

    // Services stay until the program exits, so leaking gives a reference valid forever
    let service: &'static RwLock<S> = Box::leak(Box::new(made));

    services.insert(id, service);

    drop(services);

    LOCAL_SERVICES.with_borrow_mut(|local| {
        local.insert(id, service);
    });

    // stored first, so the thread's own reads and writes find this same Service
    if S::LISTENS
        && let Err(error) = thread::Builder::new()
            .name(String::from("service-listen"))
            .spawn(keep_listening::<S>)
    {
        let name = any::type_name::<S>();
        eprintln!("kanade: failed to start service listener for {name}: {error}");
    }

    service
}

// a listen that panics, like on a bus that went away, starts again after a
// pause instead of leaving the Service frozen; one that returns is done
fn keep_listening<S: Service>() {
    while let Err(payload) = panic::catch_unwind(S::listen) {
        let name = any::type_name::<S>();

        if let Some(report) = REPORT.get() {
            report(name.rsplit("::").next().unwrap_or(name), &*payload);
        }

        eprintln!("kanade: {name} stopped, starting it again");

        thread::sleep(RESTART_DELAY);
    }
}

/*
 * `derive` takes every pending write, and running a view calls it and clears the moving status, so
 * the tests that call either take turns: one that derives while another has writes pending would
 * run their watchers on its own thread and return before they were done
 */
#[cfg(test)]
pub(crate) static DERIVING: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[derive(Default)]
    struct Counter(u32);

    impl Service for Counter {
        fn new() -> Self {
            Self::default()
        }

        fn listen() {}
    }

    #[derive(Default)]
    struct Watched(u32);

    impl Service for Watched {
        fn new() -> Self {
            Self::default()
        }

        fn listen() {}
    }

    static SEEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());

    // reads what was written, once the write let go of it
    fn seen() {
        SEEN.locked().push(Watched::read().0);
    }

    #[test]
    fn a_watcher_runs_on_derive_after_a_write_but_not_a_quiet_one() {
        let _turn = DERIVING.locked();

        watch::<Watched>(seen);

        Watched::write().0 = 1;

        // nothing runs in the writer
        assert!(SEEN.locked().is_empty());

        // the writes since the last derive run it once, seeing the latest
        Watched::write().0 = 2;
        derive();
        derive();

        assert_eq!(*SEEN.locked(), [2]);

        let mut quiet = Watched::write();
        quiet.0 = 3;
        quiet.quiet();
        drop(quiet);
        derive();

        assert_eq!(*SEEN.locked(), [2]);
    }

    #[derive(Default)]
    struct Source(u32);

    impl Service for Source {
        fn new() -> Self {
            Self::default()
        }

        fn listen() {}
    }

    #[derive(Default)]
    struct Middle(u32);

    impl Service for Middle {
        fn new() -> Self {
            Self::default()
        }

        fn listen() {}
    }

    #[derive(Default)]
    struct Last(u32);

    impl Service for Last {
        fn new() -> Self {
            Self::default()
        }

        fn listen() {}
    }

    // each derived value comes from the one before it, in the order watched, however it is written
    #[test]
    fn derived_writes_settle_in_order() {
        let _turn = DERIVING.locked();

        watch::<Source>(|| Middle::write().0 = Source::read().0 * 2);
        watch::<Middle>(|| Last::write().0 = Middle::read().0 + 1);

        Source::write().0 = 5;
        derive();

        assert_eq!(Middle::read().0, 10);
        assert_eq!(Last::read().0, 11);
    }

    #[derive(Default)]
    struct Isolated(u32);

    impl Service for Isolated {
        fn new() -> Self {
            Self::default()
        }

        fn listen() {}
    }

    static ISOLATED_RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn isolated_ran() {
        ISOLATED_RUNS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    // a write and a watcher belong to the runtime that made them, not to the process
    #[test]
    fn runtimes_keep_their_own_watchers_and_changes() {
        let _turn = DERIVING.locked();
        let original = Runtime::current();
        let first = Runtime::install(Arc::new(Runtime::new()));

        watch::<Isolated>(isolated_ran);
        Isolated::write().0 = 1;

        let second = Runtime::install(Arc::new(Runtime::new()));
        derive();
        assert_eq!(ISOLATED_RUNS.load(std::sync::atomic::Ordering::SeqCst), 0);

        let _ = changes::take();
        Runtime::install(Arc::clone(&first));
        derive();
        assert_eq!(ISOLATED_RUNS.load(std::sync::atomic::Ordering::SeqCst), 1);

        let _ = changes::take();
        drop(second);
        Runtime::install(original);
    }

    #[derive(Default)]
    struct Broken(u32);

    impl Service for Broken {
        fn new() -> Self {
            Self::default()
        }

        fn listen() {}
    }

    #[derive(Default)]
    struct After(u32);

    impl Service for After {
        fn new() -> Self {
            Self::default()
        }

        fn listen() {}
    }

    // a derived update that panics must not take the runtime's thread down with it
    #[test]
    fn a_derived_update_that_panics_leaves_the_rest() {
        let _turn = DERIVING.locked();

        watch::<Broken>(|| panic!("a derived update that fails"));
        watch::<Broken>(|| After::write().0 = 7);

        Broken::write().0 = 1;
        derive();

        assert_eq!(After::read().0, 7);
    }

    #[test]
    fn reads_after_a_write_panicked() {
        let failed = thread::spawn(|| {
            let _counter = Counter::write();

            panic!("a write that fails halfway");
        });

        assert!(failed.join().is_err());

        assert_eq!(Counter::read().0, 0);
    }

    struct Flaky;

    static LISTENS: Mutex<u32> = Mutex::new(0);

    impl Service for Flaky {
        const LISTENS: bool = true;

        fn new() -> Self {
            Self
        }

        fn listen() {
            let mut listens = LISTENS.locked();
            *listens += 1;

            if *listens == 1 {
                drop(listens);
                panic!("a bus that went away");
            }
        }
    }

    static REPORTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    #[test]
    fn a_listen_that_panicked_starts_again() {
        on_panic(|name, payload| {
            let message = payload.downcast_ref::<&str>().copied().unwrap_or_default();

            REPORTED.locked().push(format!("{name}: {message}"));
        });

        let (done, wait) = mpsc::channel();

        thread::spawn(move || {
            keep_listening::<Flaky>();
            done.send(()).expect("failed to report");
        });

        wait.recv_timeout(RESTART_DELAY * 2)
            .expect("listen did not start again");

        assert_eq!(*LISTENS.locked(), 2);
        assert_eq!(*REPORTED.locked(), ["Flaky: a bus that went away"]);
    }

    static DEFAULT_UPDATES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    struct NoPoll;

    impl Service for NoPoll {
        fn new() -> Self {
            Self
        }

        fn update(&mut self) -> bool {
            DEFAULT_UPDATES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            true
        }
    }

    #[test]
    fn default_listen_does_not_poll() {
        keep_listening::<NoPoll>();
        assert_eq!(DEFAULT_UPDATES.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
}
