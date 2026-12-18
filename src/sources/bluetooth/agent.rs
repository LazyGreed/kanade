//! This shell's own BlueZ agent: what a pairing asked from the Bluetooth sub-surface needs from the
//! user, a code to compare, one to type on the device or the device's own PIN, shown there as the
//! `Prompt`. BlueZ asks
//! the agent of the program that asked to pair, so pairings other programs ask, or devices ask,
//! still go to theirs.
//!
//! BlueZ is the only program that may ask, and it is root: every call is taken only from the unique
//! name that owns `org.bluez`, as `system` takes the daemons' own signals. Any process on the bus
//! can call this path, and the system bus's policy is not Kanade's to rely on.

use std::fmt;
use std::mem;
use std::sync::{Mutex, Once};

use ring::rand::{SecureRandom, SystemRandom};

use crate::bus::{Argument, Bus, Method, MethodEvent, Value};
use kanade_runtime::{MutexExt, service::Service};

use super::BLUEZ;
use crate::sources::bus::name_owner;
use crate::supervise;

const PATH: &str = "/org/kanade/bluetooth/agent";
const AGENT: &str = "org.bluez.Agent1";
const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";

// shows codes and answers yes or no, typing none: a keyboard pairs by typing the code shown
const CAPABILITY: &str = "DisplayYesNo";

// what the pairing under way needs from the user
#[derive(Clone, Default, PartialEq, Eq)]
pub enum Prompt {
    #[default]
    None,

    // the device at `device` shows `passkey` too; the user says whether they match
    Confirm {
        device: String,
        passkey: String,
    },

    // the user types `code` on the device at `device`
    Show {
        device: String,
        code: String,
    },

    // the device at `device` has a PIN of its own, mostly in its manual; `pin` is what is typed of it
    Pin {
        device: String,
        pin: String,
    },
}

impl fmt::Debug for Prompt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        struct Redacted;
        impl fmt::Debug for Redacted {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("<redacted>")
            }
        }

        match self {
            Prompt::None => formatter.write_str("None"),
            Prompt::Confirm { device, passkey } => formatter
                .debug_struct("Confirm")
                .field("device", device)
                .field("passkey", passkey)
                .finish(),
            Prompt::Show { device, code } => formatter
                .debug_struct("Show")
                .field("device", device)
                .field("code", code)
                .finish(),
            Prompt::Pin { device, .. } => formatter
                .debug_struct("Pin")
                .field("device", device)
                .field("pin", &Redacted)
                .finish(),
        }
    }
}

impl Service for Prompt {
    fn new() -> Self {
        Prompt::default()
    }

    fn listen() {}
}

impl Prompt {
    pub fn device(&self) -> Option<&str> {
        match self {
            Prompt::None => None,
            Prompt::Confirm { device, .. }
            | Prompt::Show { device, .. }
            | Prompt::Pin { device, .. } => Some(device),
        }
    }
}

// a PIN is at most 16 bytes
const LONGEST_PIN: usize = 16;

// BlueZ's question and matching prompt, updated together so `confirm` cannot race `answer`/`clear`
static PENDING: Mutex<Option<Method>> = Mutex::new(None);

// the unique name BlueZ runs as, empty when it is not running or the bus did not say
static OWNER: Mutex<Option<String>> = Mutex::new(None);

static ANSWERING: Once = Once::new();

/*
 * answers BlueZ from now on, and registers again before each pairing: BlueZ forgets the agent when
 * it restarts, and says AlreadyExists, harmlessly, when it has not
 */
pub fn register() {
    ANSWERING.call_once(|| {
        // before registering, so BlueZ's first question is not missed: the iterator subscribes
        // before it is spawned, so the match is set up by the time `register_bluez` runs
        let mut methods = Bus::system().methods_with_reconnect(PATH, AGENT);

        supervise::spawn("bluetooth agent", move || {
            for event in &mut methods {
                match event {
                    MethodEvent::Attached(_, _) => register_bluez(),
                    MethodEvent::Method(method) => answer(method),
                }
            }
        });

        // Track BlueZ restarts so a new unique name is accepted without waiting for a bus drop.
        supervise::spawn("bluetooth owner", move || {
            let mut owners = Bus::system().signals_from(DBUS_PATH, DBUS, "NameOwnerChanged");

            for signal in &mut owners {
                let [name, _, new] = signal.arguments() else {
                    continue;
                };
                if name.text() == BLUEZ {
                    update_owner(new.text());
                }
            }
        });
    });

    // on every call, not only the first: a pairing that starts now must not race the answering
    // thread's own Attached, and BlueZ says AlreadyExists harmlessly when it already has us
    register_bluez();
}

fn register_bluez() {
    // A replacement BlueZ process has a new unique name.
    *OWNER.locked() = None;

    Bus::system().call(
        BLUEZ,
        "/org/bluez",
        "org.bluez.AgentManager1",
        "RegisterAgent",
        &[Argument::Path(PATH.into()), Argument::from(CAPABILITY)],
    );
}

fn answer(method: Method) {
    if !from_bluez(&method.sender()) {
        return;
    }

    let arguments = method.arguments();
    let device = arguments.first().map_or("", Value::text).to_owned();
    let number = |at: usize| arguments.get(at).map_or(0.0, Value::number) as u32;

    match method.name() {
        "RequestConfirmation" => {
            let passkey = format!("{:06}", number(1));

            replace_pending(Some(method), Prompt::Confirm { device, passkey });
        }

        "DisplayPasskey" => {
            method.reply(&[]);
            show(Prompt::Show {
                device,
                code: format!("{:06}", number(1)),
            });
        }

        "DisplayPinCode" => {
            method.reply(&[]);

            let code = arguments.get(1).map_or("", Value::text).to_owned();
            show(Prompt::Show { device, code });
        }

        // a device of the old kind: a keyboard types a code, the rest have one fixed, never guessed
        "RequestPinCode" => {
            if keyboard(&device) {
                let code = format!("{:06}", random());

                method.reply(&[Argument::from(code.as_str())]);
                show(Prompt::Show { device, code });
            } else {
                replace_pending(
                    Some(method),
                    Prompt::Pin {
                        device,
                        pin: String::new(),
                    },
                );
            }
        }

        "RequestPasskey" => {
            let passkey = random();

            method.reply(&[Argument::from(passkey)]);
            show(Prompt::Show {
                device,
                code: format!("{passkey:06}"),
            });
        }

        // Only authorize when Kanade itself has an active pairing for this exact device.
        "RequestAuthorization" => {
            if pairing_active(&device) {
                method.reply(&[]);
            } else {
                method.fail(
                    "org.bluez.Error.Rejected",
                    "no active pairing for this device",
                );
            }
        }

        "Release" => method.reply(&[]),

        "Cancel" => {
            method.reply(&[]);
            clear();
        }

        // never asked of an agent that is not the default; unanswered, BlueZ refuses in time
        _ => {}
    }
}

fn pairing_active(device: &str) -> bool {
    !device.is_empty()
        && matches!(
            &*super::Request::read(),
            super::Request::Doing(path, super::Task::Pair) if path == device
        )
}

fn update_owner(new_owner: &str) {
    *OWNER.locked() = (!new_owner.is_empty()).then(|| new_owner.to_owned());
}

// the unique name BlueZ runs as, asked of the bus once and refreshed on NameOwnerChanged;
// never caches an empty owner while BlueZ is stopped
fn owner_with(lookup: impl FnOnce() -> String) -> String {
    let mut owner = OWNER.locked();
    if let Some(cached) = owner.as_ref().filter(|name| !name.is_empty()) {
        return cached.clone();
    }
    let current = lookup();
    *owner = (!current.is_empty()).then(|| current.clone());
    current
}

// whether a call came from BlueZ itself: anyone on the bus can name this path, and only the owner
// of `org.bluez` is the pairing agent's to answer
fn from_bluez(sender: &str) -> bool {
    from_bluez_with(sender, || name_owner(Bus::system(), BLUEZ))
}

fn from_bluez_with(sender: &str, lookup: impl FnOnce() -> String) -> bool {
    if sender.is_empty() {
        return false;
    }
    let owner = owner_with(lookup);

    !owner.is_empty() && owner == sender
}

// the user saw the same passkey on the device, or typed its PIN; an empty PIN answers nothing
pub fn confirm() {
    let (pending, pin) = {
        let mut pending = PENDING.locked();
        let pin = match &*Prompt::read() {
            Prompt::Confirm { .. } => None,
            Prompt::Pin { pin, .. } if !pin.is_empty() => Some(pin.clone()),
            _ => return,
        };
        let method = pending.take();
        show(Prompt::None);
        (method, pin)
    };

    if let Some(method) = pending {
        match &pin {
            Some(pin) => method.reply(&[Argument::from(pin.as_str())]),
            None => method.reply(&[]),
        }
    }
}

fn replace_pending(next: Option<Method>, prompt: Prompt) {
    let old = {
        let mut pending = PENDING.locked();
        let old = mem::replace(&mut *pending, next);
        show(prompt);
        old
    };
    if let Some(method) = old {
        method.fail("org.bluez.Error.Canceled", "pairing request canceled");
    }
}

/*
 * a letter typed on the Pin prompt, or the last one erased for none. Written in one go, so a
 * pairing ending meanwhile is not brought back
 */
pub fn type_pin(letter: Option<char>) {
    if let Prompt::Pin { pin, .. } = &mut *Prompt::write() {
        *pin = typed(mem::take(pin), letter);
    }
}

// `pin` with `letter` typed, or its last one erased; spaces and what does not fit are not typed
fn typed(mut pin: String, letter: Option<char>) -> String {
    match letter {
        Some(letter) if letter.is_whitespace() || letter.is_control() => {}
        Some(letter) if pin.len() + letter.len_utf8() <= LONGEST_PIN => pin.push(letter),
        Some(_) => {}
        None => {
            pin.pop();
        }
    }

    pin
}

// the pairing of the device at `device` ended, or was cancelled: nothing more to ask of the user
pub fn over(device: &str) {
    if Prompt::read().device() == Some(device) {
        clear();
    }
}

// cancel any pending BlueZ question immediately instead of letting it time out
fn clear() {
    replace_pending(None, Prompt::None);
}

fn show(prompt: Prompt) {
    if *Prompt::read() != prompt {
        *Prompt::write() = prompt;
    }
}

fn keyboard(device: &str) -> bool {
    let icon = Bus::system().property(BLUEZ, device, "org.bluez.Device1", "Icon");

    icon.text().starts_with("input-keyboard")
}

// unbiased six-digit pairing code from OS CSPRNG via rejection sampling
fn random() -> u32 {
    const RANGE: u32 = 1_000_000;
    const LIMIT: u32 = u32::MAX - (u32::MAX % RANGE);
    let rng = SystemRandom::new();
    let mut buf = [0u8; 4];
    loop {
        if rng.fill(&mut buf).is_err() {
            return 0;
        }
        let value = u32::from_ne_bytes(buf);
        if value < LIMIT {
            return value % RANGE;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_is_typed_and_erased_up_to_16_bytes() {
        let pin = "123"
            .chars()
            .fold(String::new(), |pin, letter| typed(pin, Some(letter)));
        assert_eq!(pin, "123");

        assert_eq!(typed(pin.clone(), None), "12");
        assert_eq!(typed(pin.clone(), Some(' ')), "123");
        assert_eq!(typed(String::new(), None), "");

        let full = "0".repeat(15);
        assert_eq!(typed(full.clone(), Some('\u{e9}')), full);
        assert_eq!(typed(full.clone(), Some('9')).len(), 16);
    }

    // a pairing agent that answers a stranger is a safety matter: anyone on the bus can call its
    // path, and only BlueZ itself may be answered
    #[test]
    fn only_bluezs_own_unique_name_may_ask() {
        *OWNER.locked() = Some(String::from(":1.7"));

        assert!(from_bluez_with(":1.7", String::new));
        assert!(!from_bluez_with(":1.8", String::new));
        assert!(!from_bluez_with("", String::new));

        // BlueZ not running: empty owner is never cached, so a later restart is picked up
        *OWNER.locked() = None;
        assert!(!from_bluez_with(":1.7", String::new));
        assert!(OWNER.locked().is_none());
        assert!(from_bluez_with(":1.9", || String::from(":1.9")));

        // NameOwnerChanged updates the cached owner across bluetoothd restarts
        update_owner(":1.12");
        assert!(!from_bluez_with(":1.9", String::new));
        assert!(from_bluez_with(":1.12", String::new));
        update_owner("");
        assert!(OWNER.locked().is_none());
    }

    #[test]
    fn request_authorization_requires_active_pairing_for_matching_device() {
        *super::super::Request::write() = super::super::Request::Idle;
        assert!(!pairing_active("/org/bluez/hci0/dev_AA_BB"));

        *super::super::Request::write() = super::super::Request::Doing(
            String::from("/org/bluez/hci0/dev_AA_BB"),
            super::super::Task::Connect,
        );
        assert!(!pairing_active("/org/bluez/hci0/dev_AA_BB"));

        *super::super::Request::write() = super::super::Request::Doing(
            String::from("/org/bluez/hci0/dev_AA_BB"),
            super::super::Task::Pair,
        );
        assert!(pairing_active("/org/bluez/hci0/dev_AA_BB"));
        assert!(!pairing_active("/org/bluez/hci0/dev_CC_DD"));
        assert!(!pairing_active(""));

        *super::super::Request::write() = super::super::Request::Idle;
    }

    #[test]
    fn pin_prompt_debug_redacts_pin() {
        let prompt = Prompt::Pin {
            device: String::from("/org/bluez/hci0/dev_AA_BB"),
            pin: String::from("0492"),
        };
        let debug = format!("{prompt:?}");

        assert!(debug.contains("<redacted>"), "{debug}");
        assert!(!debug.contains("0492"), "{debug}");
    }

    #[test]
    fn random_passkey_is_always_six_digits() {
        for _ in 0..128 {
            assert!(random() < 1_000_000);
        }
    }
}
