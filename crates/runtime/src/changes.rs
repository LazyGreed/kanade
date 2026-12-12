use std::any::TypeId;
use std::cell::RefCell;
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use crate::timing;
use crate::unpoisoned::MutexExt;

/*
 * One runtime's pending redraws: which services changed since its windows last looked, and
 * whether something changed that no service names, which every window may show. A process can
 * run more than one runtime (tests, a second shell), so this is owned by `service::Runtime`
 * rather than shared by every instance.
 */
pub(crate) struct Invalidation {
    // the backend sets this once per runtime, so services never name the event loop's types
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    state: Mutex<Changes>,
}

impl Invalidation {
    pub(crate) const fn new() -> Self {
        Self {
            wake: Mutex::new(None),
            state: Mutex::new(Changes {
                changed: None,
                everything: false,
                notified: false,
            }),
        }
    }

    pub(crate) fn set_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        let mut slot = self.wake.locked();

        if slot.is_some() {
            panic!("failed to set wake: already set");
        }

        *slot = Some(Arc::new(wake));
    }

    // asks this runtime to draw every window again, from any thread
    pub(crate) fn mark_all(&self) {
        let should_ping = {
            let mut changes = self.state.locked();
            changes.everything = true;
            self.claim_wake(&mut changes)
        };

        if should_ping {
            self.ping();
        }
    }

    // only the windows that read this service are drawn again
    pub(crate) fn mark(&self, service: TypeId) {
        let should_ping = {
            let mut changes = self.state.locked();
            if !changes.everything {
                changes
                    .changed
                    .get_or_insert_default()
                    .services
                    .insert(service);
            }
            self.claim_wake(&mut changes)
        };

        if should_ping {
            self.ping();
        }
    }

    // only the windows that read these parts, or the whole service, are drawn again
    pub(crate) fn mark_scopes(&self, scopes: impl IntoIterator<Item = Scope>) {
        let mut iter = scopes.into_iter();
        let Some(first) = iter.next() else {
            return;
        };

        let should_ping = {
            let mut changes = self.state.locked();
            if !changes.everything {
                let set = &mut changes.changed.get_or_insert_default().scopes;
                set.insert(first);
                set.extend(iter);
            }
            self.claim_wake(&mut changes)
        };

        if should_ping {
            self.ping();
        }
    }

    // coalesces repeated wakeups while a previous change ping is still unread by the event loop
    fn claim_wake(&self, changes: &mut Changes) -> bool {
        if self.wake.locked().is_none() || changes.notified {
            return false;
        }
        changes.notified = true;
        true
    }

    // none means every window should draw
    pub(crate) fn take(&self) -> Option<Changed> {
        let mut changes = self.state.locked();
        changes.notified = false;

        let changed = changes.changed.take().unwrap_or_default();

        if std::mem::take(&mut changes.everything) {
            return None;
        }

        Some(changed)
    }

    // wakes the event loop, from any thread, to pick up what was asked of it without drawing
    pub(crate) fn wake(&self) {
        self.ping();
    }

    fn ping(&self) {
        let wake = self.wake.locked().clone();

        // a write before the loop exists is picked up by the first frame anyway
        if let Some(wake) = wake {
            wake();
        }
    }
}

struct Changes {
    changed: Option<Changed>,
    everything: bool,
    // coalesces redundant wakeups until the event loop consumes the pending change set in `take`
    notified: bool,
}

/*
 * a part of a service some windows show and others do not, like one pane's copy of the screen:
 * a hash of whatever names it, so two names that collide only draw a window needlessly
 */
pub type Scope = (TypeId, u64);

// the part of a service a key names
pub fn scope<S: 'static>(key: &impl Hash) -> Scope {
    let mut hasher = DefaultHasher::new();

    key.hash(&mut hasher);

    (TypeId::of::<S>(), hasher.finish())
}

/// What a window's view and widgets read: whole services, and parts of them.
#[derive(Debug, Default, Clone)]
pub struct Reads {
    services: HashSet<TypeId>,
    scopes: HashSet<Scope>,
}

impl Reads {
    pub fn extend(&mut self, more: Reads) {
        if self.services.is_empty() {
            self.services = more.services;
        } else if !more.services.is_empty() {
            self.services.extend(more.services);
        }

        if self.scopes.is_empty() {
            self.scopes = more.scopes;
        } else if !more.scopes.is_empty() {
            self.scopes.extend(more.scopes);
        }
    }

    #[cfg(test)]
    pub fn contains_service<S: 'static>(&self) -> bool {
        self.services.contains(&TypeId::of::<S>())
    }
}

/// What changed since the windows last looked.
#[derive(Debug, Default)]
pub struct Changed {
    services: HashSet<TypeId>,
    scopes: HashSet<Scope>,
}

impl Changed {
    #[allow(dead_code)]
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.services.is_empty() && self.scopes.is_empty()
    }

    // whether a window that read `reads` shows something that changed
    pub fn touches(&self, reads: &Reads) -> bool {
        if self.is_empty() || (reads.services.is_empty() && reads.scopes.is_empty()) {
            return false;
        }

        // a whole service changed, or a part of one that a whole read includes
        if (!self.services.is_empty()
            && !reads.services.is_empty()
            && !self.services.is_disjoint(&reads.services))
            || (!self.scopes.is_empty()
                && !reads.services.is_empty()
                && self
                    .scopes
                    .iter()
                    .any(|(service, _)| reads.services.contains(service)))
        {
            return true;
        }

        // a part read changed, or its whole service did
        (!self.scopes.is_empty()
            && !reads.scopes.is_empty()
            && !self.scopes.is_disjoint(&reads.scopes))
            || (!self.services.is_empty()
                && !reads.scopes.is_empty()
                && reads
                    .scopes
                    .iter()
                    .any(|(service, _)| self.services.contains(service)))
    }
}

// what the window being drawn right now has read
thread_local! {
    static READ: RefCell<Reads> = RefCell::new(Reads::default());
}

pub fn set_waker(wake: impl Fn() + Send + Sync + 'static) {
    crate::service::Runtime::current().changes.set_waker(wake);
}

// asks the event loop to draw every window again, from any thread
pub fn mark_all() {
    if timing::enabled() {
        eprintln!("change everything");
    }

    for runtime in crate::service::Runtime::targets() {
        runtime.changes.mark_all();
    }
}

// only the windows that read this service are drawn again
pub fn mark(service: TypeId) {
    for runtime in crate::service::Runtime::targets() {
        runtime.changes.mark(service);
    }
}

// none means every window should draw
pub fn take() -> Option<Changed> {
    crate::service::Runtime::current().changes.take()
}

pub fn note_read(service: TypeId) {
    READ.with_borrow_mut(|read| read.services.insert(service));
}

// notes reads that were recorded earlier, e.g. when opening a normal window
pub fn note_reads(reads: Reads) {
    READ.with_borrow_mut(|read| read.extend(reads));
}

// a read of one part of a service: only a change to it, or to the whole service, draws again
pub fn note_read_scope(scope: Scope) {
    READ.with_borrow_mut(|read| read.scopes.insert(scope));
}

// discards any recorded reads in place, keeping the thread-local sets' capacity for the next view
pub fn clear_read() {
    READ.with_borrow_mut(|read| {
        read.services.clear();
        read.scopes.clear();
    });
}

// what was read since the last call, which starts a fresh list
pub fn take_read() -> Reads {
    READ.take()
}

// wakes the event loop, from any thread, to pick up what was asked of it without drawing
pub fn wake() {
    for runtime in crate::service::Runtime::targets() {
        runtime.changes.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Panes;
    struct Other;

    fn reads(services: &[TypeId], scopes: &[Scope]) -> Reads {
        Reads {
            services: services.iter().copied().collect(),
            scopes: scopes.iter().copied().collect(),
        }
    }

    fn changed(services: &[TypeId], scopes: &[Scope]) -> Changed {
        Changed {
            services: services.iter().copied().collect(),
            scopes: scopes.iter().copied().collect(),
        }
    }

    // a key names the same part whether it is held as a String or a str, as a monitor's name is
    #[test]
    fn a_part_is_the_same_for_a_string_and_a_str() {
        assert_eq!(
            scope::<Panes>(&String::from("eDP-1")),
            scope::<Panes>(&"eDP-1")
        );
    }

    // a part's change draws the windows that read that part or the whole, and no other
    #[test]
    fn a_part_changed_draws_only_who_read_it() {
        let (island, dock) = (scope::<Panes>(&"island"), scope::<Panes>(&"dock"));
        let change = changed(&[], &[island]);

        assert!(change.touches(&reads(&[], &[island])));
        assert!(change.touches(&reads(&[TypeId::of::<Panes>()], &[])));
        assert!(!change.touches(&reads(&[], &[dock])));
        assert!(!change.touches(&reads(
            &[TypeId::of::<Other>()],
            &[scope::<Other>(&"island")]
        )));
    }

    #[test]
    fn a_whole_service_changed_draws_who_read_a_part() {
        let change = changed(&[TypeId::of::<Panes>()], &[]);

        assert!(change.touches(&reads(&[], &[scope::<Panes>(&"dock")])));
        assert!(!change.touches(&reads(&[], &[scope::<Other>(&"dock")])));
    }

    #[test]
    fn empty_changes_or_reads_never_touch() {
        let empty_change = Changed::default();
        let empty_reads = Reads::default();
        let some_reads = reads(&[TypeId::of::<Panes>()], &[scope::<Panes>(&"island")]);
        let some_change = changed(&[TypeId::of::<Panes>()], &[]);

        assert!(empty_change.is_empty());
        assert!(!empty_change.touches(&some_reads));
        assert!(!some_change.touches(&empty_reads));
    }

    #[test]
    fn clear_read_resets_thread_local_reads_without_dropping_subsequent_notes() {
        clear_read();
        note_read(TypeId::of::<Panes>());
        clear_read();

        let empty = take_read();
        assert!(!empty.contains_service::<Panes>());

        note_read(TypeId::of::<Other>());
        let after = take_read();
        assert!(after.contains_service::<Other>());
    }

    #[test]
    fn reads_extend_handles_empty_and_non_empty_sets() {
        let mut target = Reads::default();
        target.extend(reads(&[TypeId::of::<Panes>()], &[scope::<Panes>(&"dock")]));
        assert!(target.contains_service::<Panes>());

        target.extend(reads(&[TypeId::of::<Other>()], &[scope::<Other>(&"bar")]));
        assert!(target.contains_service::<Panes>());
        assert!(target.contains_service::<Other>());
        assert_eq!(target.scopes.len(), 2);
    }
}
