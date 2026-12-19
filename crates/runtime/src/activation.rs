//! Wayland `xdg-activation-v1` token requests from UI callbacks and services.
//!
//! Callbacks run on the Wayland event loop thread once the compositor replies with a token
//! (or with `None` when the compositor lacks `xdg-activation-v1`, times out, or no Wayland
//! runtime is running).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use crate::changes;
use crate::unpoisoned::MutexExt;

pub(crate) type Callback = Box<dyn FnOnce(Option<String>) + Send>;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static PENDING: LazyLock<Mutex<VecDeque<Callback>>> = LazyLock::new(Mutex::default);

/// Requests a one-shot Wayland `xdg-activation-v1` token tied to the latest pointer or
/// keyboard input event, then invokes `then` with `Some(token)` or `None`.
///
/// When no Wayland runtime is running (for example, in unit tests), `then(None)` runs
/// synchronously on the caller's thread.
pub fn request_activation_token(then: impl FnOnce(Option<String>) + Send + 'static) {
    if !ACTIVE.load(Ordering::Acquire) {
        then(None);
        return;
    }

    let mut queue = PENDING.locked();
    if !ACTIVE.load(Ordering::Acquire) {
        drop(queue);
        then(None);
        return;
    }

    queue.push_back(Box::new(then));
    drop(queue);
    changes::wake();
}

pub(crate) fn set_active(active: bool) {
    ACTIVE.store(active, Ordering::Release);
    if !active {
        for callback in take_pending() {
            callback(None);
        }
    }
}

pub(crate) fn take_pending() -> Vec<Callback> {
    PENDING.locked().drain(..).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn inactive_runtime_runs_callback_synchronously_with_none() {
        let _guard = TEST_LOCK.lock().unwrap();
        set_active(false);
        let seen = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&seen);

        request_activation_token(move |token| {
            *slot.lock().unwrap() = Some(token);
        });

        assert_eq!(*seen.lock().unwrap(), Some(None));
    }

    #[test]
    fn deactivating_runtime_flushes_pending_callbacks_with_none() {
        let _guard = TEST_LOCK.lock().unwrap();
        set_active(true);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let slot = Arc::clone(&seen);

        request_activation_token(move |token| {
            slot.lock().unwrap().push(token);
        });

        assert!(seen.lock().unwrap().is_empty());
        set_active(false);
        assert_eq!(*seen.lock().unwrap(), vec![None]);
    }
}
