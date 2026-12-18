//! The password typed, checked with PAM off the lock screen's thread.

use std::ffi::CString;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use kanade_runtime::MutexExt;
use zeroize::Zeroizing;

use crate::clock::{self, Note};
use crate::config::{self, Config};

use super::who;
use super::{HEARD, awake, locker, requests, say};

// the PAM service the password is checked with unless `lock.pam_service` names another
pub const PAM: &str = "login";

// where Linux-PAM looks for a service's file, the admin's first
pub(super) const PAM_DIRS: [&str; 3] = ["/etc/pam.d", "/usr/lib/pam.d", "/usr/etc/pam.d"];

// how long a secret PAM asks for after the password is waited for before the check gives up, so a
// lock is never held by a stack waiting forever
const PATIENCE: Duration = Duration::from_secs(120);

// the check waiting for a secret, which the field sends it
struct Waiting {
    check: u64,
    send: Sender<Zeroizing<String>>,
}

static WAITING: Mutex<Option<Waiting>> = Mutex::new(None);

// the PAM service `config` names with `lock.pam_service`, which may not be a valid name (`valid`)
pub fn service_of(config: &Config) -> &str {
    config.lock_pam.as_deref().unwrap_or(PAM)
}

// the PAM service in use
pub fn service() -> String {
    service_of(&config::get()).to_owned()
}

/*
 * whether `name` is a file name in PAM's directories and no path: letters, digits, dots, dashes and
 * underscores, up to 64, not starting with a dot or a dash
 */
pub fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(['.', '-'])
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

// the file PAM reads for `service`; without it, or with a name that is no file name, no password
// unlocks, and no lock is asked
pub fn pam_file(service: &str) -> Option<PathBuf> {
    if !valid(service) {
        return None;
    }

    PAM_DIRS
        .iter()
        .map(|dir| Path::new(dir).join(service))
        .find(|path| path.is_file())
}

// the file of the service in use
pub fn pam() -> Option<PathBuf> {
    pam_file(&service())
}

/*
 * Enter pressed on the lock screen, on its thread: whether the password goes to PAM, which empties
 * the field. One try at a time: while PAM checks, or the machine is on its way to sleep, what is
 * typed waits in the field. Sleep drops a check, so one PAM ends after the machine began to sleep
 * unlocks nothing
 */
pub(super) fn submit(password: String) -> bool {
    // zeroed as it drops, however this ends
    let password = Zeroizing::new(password);
    if password.is_empty() {
        return false;
    }

    let mut requests = requests();

    // a secret PAM asked for after the password goes to the check waiting for it, never to a new
    // check as its password
    if requests.prompt.is_some() {
        requests.prompt = None;
        say(&requests);

        // put there before the prompt, under the requests, so it is found
        let waiting = WAITING.locked().take();
        drop(requests);

        let Some(waiting) = waiting else {
            // the check is gone; the field empties, so the secret is never sent as a password
            return true;
        };

        // a check that ended meanwhile takes nothing: the field empties either way, so what was
        // typed is never kept to be tried as a password
        drop(waiting.send.send(password));
        return true;
    }

    let Some(check) = requests.check() else {
        if requests.sleeping {
            awake(&mut requests);
        }
        say(&requests);
        return false;
    };
    say(&requests);

    let checking = thread::Builder::new()
        .name(String::from("lock check"))
        .spawn(move || checked(check, password));

    if let Err(error) = checking {
        eprintln!("kanade: cannot check the password: {error}");
        requests.checking = false;
        requests.pam = false;
        say(&requests);
        // kept in the field, to send again
        return false;
    }

    true
}

/*
 * A secret PAM asks for after the password, by its prompt: the lock screen shows the prompt and waits
 * for it in the field, up to `PATIENCE`. None when the check was dropped, or nothing came: the
 * conversation fails, so PAM ends and no lock is held by a stack waiting forever
 */
fn waiting(check: u64, prompt: &str) -> Option<Zeroizing<CString>> {
    let (send, recv) = mpsc::channel();

    {
        let mut requests = requests();
        if !requests.asking(check) {
            return None;
        }

        // the sender before the prompt, under the requests: a secret typed at once finds it
        *WAITING.locked() = Some(Waiting { check, send });
        requests.prompted(check, prompt);
        say(&requests);
    }

    let secret = match recv.recv_timeout(PATIENCE) {
        Ok(secret) => secret,
        Err(_) => {
            let mut requests = requests();
            let mut waiting = WAITING.locked();
            // only a wait still ours timed out: one a request, a sleep or Enter took meanwhile has
            // its prompt cleared already, and says nothing
            let expired = waiting
                .as_ref()
                .is_some_and(|waiting| waiting.check == check);
            if expired {
                *waiting = None;
            }
            if expired && requests.answered(check) {
                // not a wrong password: nothing was sent
                requests.note = Some(Note::Error(String::from("Timed out")));
                say(&requests);
            }

            return None;
        }
    };

    // a NUL cannot be in it as the lock screen types no control character; if one is, it is dropped
    // zeroed rather than handed to C
    if secret.as_bytes().contains(&0) {
        return None;
    }

    Some(Zeroizing::new(CString::new(secret.as_str()).ok()?))
}

// the secret the check waiting for one no longer gets: a new lock request or a sleep drops it
pub(super) fn cancel() {
    drop(WAITING.locked().take());
}

// runs the check `check`, and asks a lock it accepted to end, unless sleep dropped it
pub(super) fn checked(check: u64, password: Zeroizing<String>) {
    // the account shown, by the uid, not whatever the environment names
    let accepted = panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(login) = who::verified_login() else {
            return false;
        };
        let service = service();

        // the config reloads while locked: a name that is no file name in PAM's directories, or
        // whose file is gone, unlocks nothing, as when the lock was asked
        pam_file(&service).is_some()
            && clock::authenticate(
                &service,
                &login,
                &password,
                &mut |note| told(check, note),
                &mut |prompt| waiting(check, prompt),
            )
    }))
    // a check that panicked accepts nothing, and ends, so the next can begin
    .unwrap_or(false);
    drop(password);

    // under the requests, so a sleep shutting the gate or a request falls before or after
    let mut requests = requests();
    if !requests.checked(check, accepted) {
        // what was typed meanwhile can go to PAM now
        say(&requests);
        return;
    }

    if accepted && let Ok(locker) = locker() {
        locker.unlock();
    }
    say(&requests);
    drop(requests);
    HEARD.notify_all();
}

// what PAM said during the check `check`, for the lock screen to show under the field
fn told(check: u64, note: Note) {
    let mut requests = requests();

    if requests.noted(check, note) {
        say(&requests);
    }
}
