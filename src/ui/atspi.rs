//! The AT-SPI bridge: the semantic tree served as a real
//! `org.a11y.atspi` application on the accessibility bus, so a screen reader can find it.
//!
//! The tree is not copied here. Every D-Bus request asks `kanade ui describe` over Kanade's own IPC
//! socket, so the AT-SPI tree is the same one the `ui` Module serves, under the same
//! `ui.describe` mode, the same lock gate and the same scrubbing: content is
//! redacted outside `content` mode, a password's text is never in the tree at all, and while the
//! session is locked the application has no children. The answer is reused for a second, so a
//! client enumerating a window makes one call, not one per property, and nothing is read or built
//! while no client asks: the bridge idles on the D-Bus connection.
//!
//! Opt-in: `KANADE_ATSPI=1` starts it; without it no thread and no bus connection is made. The
//! accessibility bus is found the way every toolkit finds it: `org.a11y.Bus.GetAddress` on the
//! session bus (`AT_SPI_BUS_ADDRESS` overrides it for a test bus), then the application registers
//! with `org.a11y.atspi.Socket.Embed` on the registry.
//!
//! Served interfaces: `Accessible`, `Component`, `Action` (a node that takes a click),
//! `Application` on the root, and `Cache` for bulk reads. Not served: `Text`, `EditableText`,
//! `Value`, `Selection`, `Table`, and no object events; a client re-reads the cache instead. See
//! the wiki's Accessibility page for what that costs.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, Once, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::ui::Role;
use serde_json::Value as Json;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, Structure, Type};

// how long one `ui describe` answer is reused: long enough that a client walking a window makes one
// call, short enough that a Surface opening or closing is seen a second later
const FRESH: Duration = Duration::from_secs(1);

// how long a request waits for the tree before answering with what it has; tightly bounded so
// zbus handler threads never stall for seconds when Kanade IPC is slow
const WAIT: Duration = Duration::from_millis(500);

// defunct exported slots are unexported and pruned past this cap or TTL
const MAX_DEFUNCT_SLOTS: usize = 256;
const DEFUNCT_TTL: Duration = Duration::from_secs(60);

// bring-up attempts while the accessibility bus or registry may still be starting, and the first
// pause between them (doubled up to `RETRY_MOST`)
const ATTEMPTS: u32 = 4;
const RETRY: Duration = Duration::from_secs(1);
const RETRY_MOST: Duration = Duration::from_secs(8);

const ROOT: &str = "/org/a11y/atspi/accessible/root";
const CACHE: &str = "/org/a11y/atspi/cache";
const NULL: &str = "/org/a11y/atspi/null";

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const APPLICATION: &str = "org.a11y.atspi.Application";
const COMPONENT: &str = "org.a11y.atspi.Component";
const ACTION: &str = "org.a11y.atspi.Action";

// AT-SPI roles (atspi-constants.h, AtspiRole)
const ROLE_INVALID: u32 = 0;
const ROLE_FRAME: u32 = 23;
const ROLE_LIST: u32 = 31;
const ROLE_LIST_ITEM: u32 = 32;
const ROLE_MENU: u32 = 33;
const ROLE_MENU_ITEM: u32 = 35;
const ROLE_PAGE_TAB: u32 = 37;
const ROLE_PANEL: u32 = 39;
const ROLE_PASSWORD_TEXT: u32 = 40;
const ROLE_BUTTON: u32 = 43;
const ROLE_SLIDER: u32 = 51;
const ROLE_TOGGLE_BUTTON: u32 = 62;
const ROLE_UNKNOWN: u32 = 67;
const ROLE_APPLICATION: u32 = 75;
const ROLE_ENTRY: u32 = 79;

// AT-SPI states (atspi-constants.h, AtspiStateType): the bit is the enum's place
const STATE_CHECKED: u32 = 4;
const STATE_DEFUNCT: u32 = 6;
const STATE_EDITABLE: u32 = 7;
const STATE_ENABLED: u32 = 8;
const STATE_FOCUSABLE: u32 = 11;
const STATE_FOCUSED: u32 = 12;
const STATE_PRESSED: u32 = 20;
const STATE_SELECTABLE: u32 = 22;
const STATE_SELECTED: u32 = 23;
const STATE_SENSITIVE: u32 = 24;
const STATE_SHOWING: u32 = 25;
const STATE_VISIBLE: u32 = 30;
const STATE_CHECKABLE: u32 = 41;

// what `start` did, for `kanade status`
const OFF: u8 = 0;
const STARTING: u8 = 1;
const SERVING: u8 = 2;
const UNAVAILABLE: u8 = 3;

static STATE: AtomicU8 = AtomicU8::new(OFF);
static BRIDGE: OnceLock<Arc<Shared>> = OnceLock::new();

pub fn status() -> &'static str {
    match STATE.load(Ordering::Relaxed) {
        STARTING => "starting",
        SERVING => "serving",
        UNAVAILABLE => "unavailable",
        _ => "off",
    }
}

// whether `KANADE_ATSPI=1` asked for it; the Module's start calls this once
pub fn start() {
    if std::env::var("KANADE_ATSPI").as_deref() != Ok("1") {
        return;
    }

    static ONCE: Once = Once::new();

    ONCE.call_once(|| {
        STATE.store(STARTING, Ordering::Relaxed);

        let spawned = thread::Builder::new()
            .name(String::from("atspi"))
            .spawn(|| {
                let state = match bring_up() {
                    Ok(()) => SERVING,
                    Err(why) => {
                        eprintln!("kanade: atspi bridge unavailable: {why}");
                        UNAVAILABLE
                    }
                };

                STATE.store(state, Ordering::Relaxed);
            });

        // a thread that never started must not leave `kanade status` saying `starting` forever
        if spawned.is_err() {
            STATE.store(UNAVAILABLE, Ordering::Relaxed);
        }
    });
}

// the bus or the registry may start a moment after the shell, so a failure is retried a few times
fn bring_up() -> Result<(), String> {
    let mut pause = RETRY;

    for attempt in 1..=ATTEMPTS {
        match run() {
            Ok(()) => return Ok(()),
            Err(error) => {
                if attempt == ATTEMPTS {
                    return Err(error);
                }
            }
        }

        thread::sleep(pause);
        pause = (pause * 2).min(RETRY_MOST);
    }

    Err(String::from("the accessibility bus was not reachable"))
}

// brings the bridge up on the accessibility bus; the connection then lives in `BRIDGE` for the
// rest of the process, served by zbus's own executor thread
fn run() -> Result<(), String> {
    let address = bus_address()?;
    let connection = zbus::blocking::connection::Builder::address(address.as_str())
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| error.to_string())?;
    let name = connection
        .unique_name()
        .map(ToString::to_string)
        .ok_or_else(|| String::from("the accessibility bus gave no name"))?;

    let root = OwnedObjectPath::try_from(String::from(ROOT)).map_err(|e| e.to_string())?;
    let shared = Shared::new(
        connection.clone(),
        name,
        root.clone(),
        address,
        Source::default(),
    )?;

    let object_server = connection.object_server();

    object_server
        .at(
            ROOT,
            RootAccessible {
                shared: shared.clone(),
            },
        )
        .map_err(|error| error.to_string())?;
    object_server
        .at(
            ROOT,
            RootApplication {
                shared: shared.clone(),
            },
        )
        .map_err(|error| error.to_string())?;
    object_server
        .at(ROOT, RootComponent)
        .map_err(|error| error.to_string())?;
    object_server
        .at(
            CACHE,
            CacheInterface {
                shared: shared.clone(),
            },
        )
        .map_err(|error| error.to_string())?;

    // the registry hands back the object to report as the root's parent
    let answer = register(&connection, &shared.name, &shared.root)?;

    *shared
        .parent
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = answer;

    let _ = BRIDGE.set(shared);

    Ok(())
}

// hands the registry this application's root and keeps the object it says is the parent
fn register(connection: &Connection, name: &str, root: &OwnedObjectPath) -> Result<Ref, String> {
    let registry = Proxy::new(
        connection,
        "org.a11y.atspi.Registry",
        ROOT,
        "org.a11y.atspi.Socket",
    )
    .map_err(|error| error.to_string())?;
    let plug = Ref::new(String::from(name), root.clone());

    registry
        .call("Embed", &(plug,))
        .map_err(|error| error.to_string())
}

fn bus_address() -> Result<String, String> {
    if let Ok(address) = std::env::var("AT_SPI_BUS_ADDRESS")
        && !address.is_empty()
    {
        return Ok(address);
    }

    let session = Connection::session().map_err(|error| error.to_string())?;
    let bus = Proxy::new(&session, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus")
        .map_err(|error| error.to_string())?;
    bus.call("GetAddress", &())
        .map_err(|error| error.to_string())
}

fn path(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(String::from(path)).unwrap_or_default()
}

fn node_path(slot: usize) -> OwnedObjectPath {
    path(&format!("/org/a11y/atspi/accessible/n/{slot}"))
}

/// An object reference: the bus name that owns it and its path, AT-SPI's `(so)`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, Type)]
struct Ref(String, OwnedObjectPath);

impl Ref {
    fn new(name: String, path: OwnedObjectPath) -> Self {
        Self(name, path)
    }

    fn null() -> Self {
        Self(String::new(), path(NULL))
    }
}

// a struct property is read as a `Structure`, which zvariant converts only from tuples
impl<'a> From<Ref> for Structure<'a> {
    fn from(reference: Ref) -> Self {
        (reference.0, reference.1).into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Root,
    Frame(String),
    Node(String, String),
}

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    key: Key,
    slot: usize,
    parent: Option<usize>,
    children: Vec<usize>,
    role: u32,
    name: String,
    description: String,
    id: String,
    bounds: [i32; 4],
    states: Vec<u32>,
    interfaces: Vec<String>,
    action: Option<(String, String)>,
}

impl Entry {
    fn defunct(key: Key, slot: usize) -> Self {
        Self {
            key,
            slot,
            parent: None,
            children: Vec::new(),
            role: ROLE_INVALID,
            name: String::new(),
            description: String::new(),
            id: String::new(),
            bounds: [0; 4],
            states: vec![1 << STATE_DEFUNCT],
            interfaces: Vec::new(),
            action: None,
        }
    }
}

#[derive(Default)]
struct State {
    entries: Vec<Entry>,
    by_slot: HashMap<usize, usize>,
    slots: HashMap<Key, usize>,
    keys: HashMap<usize, Key>,
    defunct_since: HashMap<usize, Instant>,
    next: usize,
    fetched: Option<Instant>,
}

impl State {
    // Keep slots stable across unlock, but expose only the application while locked.
    fn truncate(&mut self) {
        if self.entries.is_empty() {
            self.entries = entries(&[]);
        }
        self.entries.truncate(1);
        self.entries[0].children.clear();
        self.by_slot.clear();
        self.by_slot.insert(0, 0);
        self.fetched = None;
    }

    // Track defunct slots and evict those past `ttl` or exceeding `max_defunct` (oldest first).
    fn prune_defunct(&mut self, now: Instant, max_defunct: usize, ttl: Duration) -> Vec<usize> {
        for &slot in self.keys.keys() {
            if slot == 0 {
                continue;
            }
            if self.by_slot.contains_key(&slot) {
                self.defunct_since.remove(&slot);
            } else {
                self.defunct_since.entry(slot).or_insert(now);
            }
        }

        let mut evicted: Vec<usize> = self
            .defunct_since
            .iter()
            .filter_map(|(&slot, &since)| {
                (now.saturating_duration_since(since) >= ttl).then_some(slot)
            })
            .collect();

        for &slot in &evicted {
            self.defunct_since.remove(&slot);
        }

        if self.defunct_since.len() > max_defunct {
            let excess = self.defunct_since.len() - max_defunct;
            let mut oldest: Vec<(Instant, usize)> = self
                .defunct_since
                .iter()
                .map(|(&slot, &since)| (since, slot))
                .collect();
            oldest.sort_unstable();
            for (_, slot) in oldest.into_iter().take(excess) {
                self.defunct_since.remove(&slot);
                evicted.push(slot);
            }
        }

        for &slot in &evicted {
            if let Some(key) = self.keys.remove(&slot) {
                self.slots.remove(&key);
            }
        }

        evicted
    }
}

struct Shared {
    connection: Connection,
    name: String,
    root: OwnedObjectPath,
    parent: Mutex<Ref>,
    application: AtomicI32,
    address: String,
    state: Mutex<State>,
    requests: mpsc::Sender<()>,
    // (completed fetch generation, whether a fetch is currently in flight)
    done: Mutex<(u64, bool)>,
    settled: Condvar,
    source: Source,
}

// what the bridge reads its tree from, and whether the session is locked: function pointers, so a
// test serves its own answer instead of a shell
#[derive(Clone, Copy)]
struct Source {
    describe: fn() -> Vec<TreeWindow>,
    locked: fn() -> bool,
    act: fn(&[String]) -> bool,
}

impl Default for Source {
    fn default() -> Self {
        Self {
            describe,
            locked: crate::lock::holds,
            act: |arguments| matches!(crate::cli::call(arguments), Ok(crate::cli::Reply::Done(_))),
        }
    }
}

impl Shared {
    fn new(
        connection: Connection,
        name: String,
        root: OwnedObjectPath,
        address: String,
        source: Source,
    ) -> Result<Arc<Self>, String> {
        let (requests, receiver) = mpsc::channel();
        let shared = Arc::new(Self {
            connection,
            name,
            root,
            parent: Mutex::new(Ref::null()),
            application: AtomicI32::new(0),
            address,
            state: Mutex::new(State::default()),
            requests,
            done: Mutex::new((0, false)),
            settled: Condvar::new(),
            source,
        });

        // `ui describe` blocks on Kanade's IPC, and exporting a node takes the object server's
        // lock: neither may run on zbus's executor, which is where an interface method runs
        let weak = Arc::downgrade(&shared);

        thread::Builder::new()
            .name(String::from("atspi tree"))
            .spawn(move || {
                while receiver.recv().is_ok() {
                    let Some(shared) = weak.upgrade() else {
                        break;
                    };

                    shared.work();
                }
            })
            .map_err(|error| format!("cannot start atspi tree thread: {error}"))?;

        Ok(shared)
    }

    // one fetch, off the executor: the answer is dropped if the session locked while it was made
    fn work(self: &Arc<Self>) {
        if !self.fresh_or_locked() {
            let windows = (self.source.describe)();

            if (self.source.locked)() {
                self.truncate();
            } else {
                self.rebuild(windows);
            }
        }

        let mut done = self
            .done
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        done.0 += 1;
        done.1 = false;
        self.settled.notify_all();
    }
    fn reference(&self, slot: usize) -> Ref {
        let path = if slot == 0 {
            self.root.clone()
        } else {
            node_path(slot)
        };

        Ref::new(self.name.clone(), path)
    }

    fn parent_reference(&self) -> Ref {
        self.parent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    // the entries as of now, asked again when the last answer is a second old
    fn ensure(self: &Arc<Self>) {
        if self.fresh_or_locked() {
            return;
        }

        let deadline = Instant::now() + WAIT;
        let mut done = self
            .done
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let before = done.0;
        if !done.1 {
            done.1 = true;
            if self.requests.send(()).is_err() {
                done.1 = false;
                return;
            }
        }

        while done.0 == before && done.1 {
            let left = deadline.saturating_duration_since(Instant::now());

            if left.is_zero() {
                break;
            }

            let (next, waited) = self
                .settled
                .wait_timeout(done, left)
                .unwrap_or_else(|poisoned| poisoned.into_inner());

            done = next;

            if waited.timed_out() && done.0 == before {
                break;
            }
        }
        drop(done);
        if (self.source.locked)() {
            self.truncate();
        }
    }

    fn fresh_or_locked(&self) -> bool {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if (self.source.locked)() {
            state.truncate();
            return true;
        }
        state.fetched.is_some_and(|at| at.elapsed() < FRESH)
    }

    fn truncate(&self) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .truncate();
    }

    fn rebuild(self: &Arc<Self>, windows: Vec<TreeWindow>) {
        let entries = entries(&windows);

        let (pending, slotted, by_slot) = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut slotted = Vec::with_capacity(entries.len());
            let mut by_slot = HashMap::with_capacity(entries.len());
            let mut pending = Vec::new();

            for (at, mut entry) in entries.into_iter().enumerate() {
                let slot = match state.slots.get(&entry.key) {
                    Some(&slot) => slot,
                    None => {
                        let slot = state.next;

                        state.next += 1;
                        state.slots.insert(entry.key.clone(), slot);
                        state.keys.insert(slot, entry.key.clone());
                        pending.push(slot);
                        slot
                    }
                };

                entry.slot = slot;
                by_slot.insert(slot, at);
                slotted.push(entry);
            }

            (pending, slotted, by_slot)
        };

        // the new entries are published only once their objects exist, so a reference a client
        // reads from the cache always resolves
        let mut failed = Vec::new();
        for slot in pending {
            if !self.export(slot) {
                failed.push(slot);
            }
        }

        let evicted = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());

            for slot in &failed {
                if let Some(key) = state.keys.remove(slot) {
                    state.slots.remove(&key);
                }
            }

            if (self.source.locked)() {
                state.truncate();
                return;
            }
            let now = Instant::now();
            if failed.is_empty() {
                state.entries = slotted;
                state.by_slot = by_slot;
            } else {
                let mut filtered = Vec::with_capacity(slotted.len());
                let mut filtered_by_slot = HashMap::with_capacity(by_slot.len());
                for entry in slotted {
                    if failed.contains(&entry.slot) {
                        continue;
                    }
                    filtered_by_slot.insert(entry.slot, filtered.len());
                    filtered.push(entry);
                }
                state.entries = filtered;
                state.by_slot = filtered_by_slot;
            }
            state.fetched = Some(now);
            state.prune_defunct(now, MAX_DEFUNCT_SLOTS, DEFUNCT_TTL)
        };

        for slot in evicted {
            self.unexport(slot);
        }
    }

    fn unexport(&self, slot: usize) {
        if slot == 0 {
            return;
        }

        let path = node_path(slot);
        let object_server = self.connection.object_server();

        let _ = object_server.remove::<NodeAccessible, _>(&path);
        let _ = object_server.remove::<NodeComponent, _>(&path);
        let _ = object_server.remove::<NodeAction, _>(&path);
    }

    // one node's object on the bus, once; a path is never reused for another node, so a reference
    // a client holds stays the node it named, or turns defunct
    fn export(self: &Arc<Self>, slot: usize) -> bool {
        if slot == 0 {
            return true;
        }

        let path = node_path(slot);
        let object_server = self.connection.object_server();

        let ok = object_server
            .at(
                path.clone(),
                NodeAccessible {
                    shared: self.clone(),
                    slot,
                },
            )
            .and_then(|_| {
                object_server.at(
                    path.clone(),
                    NodeComponent {
                        shared: self.clone(),
                        slot,
                    },
                )
            })
            .and_then(|_| {
                object_server.at(
                    path,
                    NodeAction {
                        shared: self.clone(),
                        slot,
                    },
                )
            });

        if let Err(error) = ok {
            eprintln!("kanade: atspi export slot {slot} failed: {error}");
            self.unexport(slot);
            return false;
        }
        true
    }

    fn entry(&self, slot: usize) -> Entry {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        state
            .by_slot
            .get(&slot)
            .and_then(|&at| state.entries.get(at))
            .cloned()
            .unwrap_or_else(|| {
                let key = state.keys.get(&slot).cloned().unwrap_or(Key::Root);

                Entry::defunct(key, slot)
            })
    }

    fn reference_at(&self, at: usize) -> Ref {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        state
            .entries
            .get(at)
            .map_or_else(Ref::null, |entry| self.reference(entry.slot))
    }

    fn entry_at(&self, at: usize) -> Option<Entry> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        state.entries.get(at).cloned()
    }

    fn index_in_parent(&self, slot: usize) -> i32 {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(&at) = state.by_slot.get(&slot) else {
            return -1;
        };
        let Some(parent) = state.entries.get(at).and_then(|entry| entry.parent) else {
            return -1;
        };

        state
            .entries
            .get(parent)
            .and_then(|parent| parent.children.iter().position(|&child| child == at))
            .map_or(-1, |at| at as i32)
    }

    fn act(&self, verb: &str, action: &(String, String)) -> bool {
        let arguments = [
            String::from("ui"),
            String::from(verb),
            action.1.clone(),
            String::from("--window"),
            action.0.clone(),
        ];

        (self.source.act)(&arguments)
    }

    fn cache_items(&self) -> Vec<CacheItem> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = Ref::new(self.name.clone(), self.root.clone());
        let parent = self.parent_reference();

        state
            .entries
            .iter()
            .enumerate()
            .map(|(at, entry)| {
                let accessible = self.reference(entry.slot);
                let parent = match entry.parent {
                    Some(parent) => state
                        .entries
                        .get(parent)
                        .map_or_else(Ref::null, |parent| self.reference(parent.slot)),
                    None if at == 0 => parent.clone(),
                    None => root.clone(),
                };
                let index = entry
                    .parent
                    .and_then(|parent| state.entries.get(parent))
                    .and_then(|parent| parent.children.iter().position(|&child| child == at))
                    .map_or(-1, |at| at as i32);

                CacheItem(
                    accessible,
                    root.clone(),
                    parent,
                    index,
                    entry.children.len() as i32,
                    entry.interfaces.clone(),
                    entry.name.clone(),
                    entry.role,
                    entry.description.clone(),
                    entry.states.clone(),
                )
            })
            .collect()
    }
}

fn describe() -> Vec<TreeWindow> {
    let arguments = vec![String::from("ui"), String::from("describe")];

    match crate::cli::call_within(&arguments, WAIT) {
        Ok(crate::cli::Reply::Done(json)) => windows(&json),
        _ => Vec::new(),
    }
}

/// A window as `ui describe` gave it, and one of its nodes: the same fields, without the
/// runtime's private ones.
#[derive(Debug, Clone, PartialEq)]
struct TreeWindow {
    name: String,
    width: f32,
    height: f32,
    nodes: Vec<TreeNode>,
}

#[derive(Debug, Clone, PartialEq)]
struct TreeNode {
    id: String,
    parent: Option<usize>,
    role: Role,
    label: Option<String>,
    bounds: [f32; 4],
    disabled: bool,
    selected: bool,
    checked: Option<bool>,
    focused: bool,
    pressed: bool,
    secret: bool,
}

fn windows(json: &str) -> Vec<TreeWindow> {
    let Ok(parsed) = serde_json::from_str::<Json>(json) else {
        return Vec::new();
    };

    let Some(list) = parsed.get("windows").and_then(Json::as_array) else {
        return Vec::new();
    };

    list.iter().filter_map(window).collect()
}

fn window(json: &Json) -> Option<TreeWindow> {
    let name = json.get("name")?.as_str()?.to_owned();
    let size = json.get("size").and_then(Json::as_array);
    let width = size
        .and_then(|size| size.first())
        .and_then(Json::as_f64)
        .unwrap_or(0.0) as f32;
    let height = size
        .and_then(|size| size.get(1))
        .and_then(Json::as_f64)
        .unwrap_or(0.0) as f32;
    let nodes = json.get("nodes").and_then(Json::as_array);
    let nodes: Vec<ParsedNode> =
        nodes.map_or_else(Vec::new, |nodes| nodes.iter().filter_map(node).collect());
    let by_id: HashMap<String, usize> = nodes
        .iter()
        .enumerate()
        .map(|(at, node)| (node.id.clone(), at))
        .collect();
    let nodes = nodes
        .into_iter()
        .map(|node| TreeNode {
            parent: node
                .parent_id
                .as_ref()
                .and_then(|parent| by_id.get(parent).copied()),
            id: node.id,
            role: node.role,
            label: node.label,
            bounds: node.bounds,
            disabled: node.disabled,
            selected: node.selected,
            checked: node.checked,
            focused: node.focused,
            pressed: node.pressed,
            secret: node.secret,
        })
        .collect();

    Some(TreeWindow {
        name,
        width,
        height,
        nodes,
    })
}

// a node with its parent still an id, as the JSON says it
struct ParsedNode {
    id: String,
    parent_id: Option<String>,
    role: Role,
    label: Option<String>,
    bounds: [f32; 4],
    disabled: bool,
    selected: bool,
    checked: Option<bool>,
    focused: bool,
    pressed: bool,
    secret: bool,
}

fn node(json: &Json) -> Option<ParsedNode> {
    let id = json.get("id")?.as_str()?.to_owned();
    let role = role_from_name(json.get("role")?.as_str()?)?;
    let bounds = json.get("bounds").and_then(Json::as_array)?;
    let number = |at: usize| bounds.get(at).and_then(Json::as_f64).unwrap_or(0.0) as f32;
    let parent_id = json.get("parent").and_then(Json::as_str).map(str::to_owned);

    Some(ParsedNode {
        id,
        parent_id,
        role,
        label: json.get("label").and_then(Json::as_str).map(str::to_owned),
        bounds: [number(0), number(1), number(2), number(3)],
        disabled: json
            .get("disabled")
            .and_then(Json::as_bool)
            .unwrap_or(false),
        selected: json
            .get("selected")
            .and_then(Json::as_bool)
            .unwrap_or(false),
        checked: json.get("checked").and_then(Json::as_bool),
        focused: json.get("focused").and_then(Json::as_bool).unwrap_or(false),
        pressed: json.get("pressed").and_then(Json::as_bool).unwrap_or(false),
        secret: json.get("secret").and_then(Json::as_bool).unwrap_or(false),
    })
}

fn role_from_name(name: &str) -> Option<Role> {
    Some(match name {
        "region" => Role::Region,
        "button" => Role::Button,
        "toggle" => Role::Toggle,
        "slider" => Role::Slider,
        "textinput" => Role::TextInput,
        "list" => Role::List,
        "item" => Role::Item,
        "menu" => Role::Menu,
        "menuitem" => Role::MenuItem,
        "tab" => Role::Tab,
        _ => return None,
    })
}

// the AT-SPI role of a semantic role; a password field is never an ordinary entry
fn role(role: Role, secret: bool) -> u32 {
    match role {
        Role::Region => ROLE_PANEL,
        Role::Button => ROLE_BUTTON,
        Role::Toggle => ROLE_TOGGLE_BUTTON,
        Role::Slider => ROLE_SLIDER,
        Role::TextInput if secret => ROLE_PASSWORD_TEXT,
        Role::TextInput => ROLE_ENTRY,
        Role::List => ROLE_LIST,
        Role::Item => ROLE_LIST_ITEM,
        Role::Menu => ROLE_MENU,
        Role::MenuItem => ROLE_MENU_ITEM,
        Role::Tab => ROLE_PAGE_TAB,
    }
}

fn role_name(role: u32) -> &'static str {
    match role {
        ROLE_FRAME => "frame",
        ROLE_LIST => "list",
        ROLE_LIST_ITEM => "list item",
        ROLE_MENU => "menu",
        ROLE_MENU_ITEM => "menu item",
        ROLE_PAGE_TAB => "page tab",
        ROLE_PANEL => "panel",
        ROLE_PASSWORD_TEXT => "password text",
        ROLE_BUTTON => "push button",
        ROLE_SLIDER => "slider",
        ROLE_TOGGLE_BUTTON => "toggle button",
        ROLE_APPLICATION => "application",
        ROLE_ENTRY => "entry",
        ROLE_INVALID => "invalid",
        ROLE_UNKNOWN => "unknown",
        _ => "unknown",
    }
}

#[derive(Default)]
struct States {
    disabled: bool,
    focused: bool,
    focusable: bool,
    editable: bool,
    checked: Option<bool>,
    selectable: bool,
    selected: bool,
    pressed: bool,
}

// the state word of an entry, each bit the place of an AT-SPI state
fn states(entry: &States) -> Vec<u32> {
    let mut bits = [0u32; 2];
    let mut set = |state: u32| bits[(state / 32) as usize] |= 1 << (state % 32);

    if !entry.disabled {
        set(STATE_ENABLED);
        set(STATE_SENSITIVE);
    }

    set(STATE_SHOWING);
    set(STATE_VISIBLE);

    if entry.focused {
        set(STATE_FOCUSED);
    }

    if entry.focusable {
        set(STATE_FOCUSABLE);
    }

    if entry.editable {
        set(STATE_EDITABLE);
    }

    if let Some(checked) = entry.checked {
        set(STATE_CHECKABLE);

        if checked {
            set(STATE_CHECKED);
        }
    }

    if entry.selectable {
        set(STATE_SELECTABLE);
    }

    if entry.selected {
        set(STATE_SELECTED);
    }

    if entry.pressed {
        set(STATE_PRESSED);
    }

    let mut words = bits.len();

    while words > 0 && bits[words - 1] == 0 {
        words -= 1;
    }

    bits[..words].to_vec()
}

// a node's name for AT-SPI: its public label, else the end of its id, which is source text. A
// redacted label is never said, and content never becomes a name here
fn name(node: &TreeNode) -> String {
    if let Some(label) = node.label.as_deref().map(str::trim)
        && !label.is_empty()
        && label != kanade_runtime::ui::REDACTED
    {
        return label.to_owned();
    }

    let end = node.id.rsplit('/').next().unwrap_or(&node.id);

    match end.rsplit_once('#') {
        Some((base, suffix)) if !base.is_empty() && suffix.parse::<u32>().is_ok_and(|n| n >= 2) => {
            base.to_owned()
        }
        _ => end.to_owned(),
    }
}

// a node's accessible id: the window's name in front of the node's own id, which is only unique
// inside one window, and a frame's own marker so it cannot be the application root. The key is
// stable per slot, so a client sees the same id for the same node
fn accessible(entry: &Entry) -> String {
    match &entry.key {
        Key::Root => entry.id.clone(),
        Key::Frame(window) => format!("{window}#window"),
        Key::Node(window, id) => format!("{window}/{id}"),
    }
}

fn bounds(bounds: [f32; 4]) -> [i32; 4] {
    bounds.map(|value| value.round() as i32)
}

// the whole tree flat, root first: one frame per window, then the window's nodes in drawing order
fn entries(windows: &[TreeWindow]) -> Vec<Entry> {
    let mut entries = vec![Entry {
        key: Key::Root,
        slot: 0,
        parent: None,
        children: Vec::new(),
        role: ROLE_APPLICATION,
        name: String::from("Kanade"),
        description: String::new(),
        id: String::from("kanade"),
        bounds: [0; 4],
        states: states(&States::default()),
        interfaces: vec![
            String::from(ACCESSIBLE),
            String::from(APPLICATION),
            String::from(COMPONENT),
        ],
        action: None,
    }];

    for window in windows {
        let frame = entries.len();

        entries.push(Entry {
            key: Key::Frame(window.name.clone()),
            slot: 0,
            parent: Some(0),
            children: Vec::new(),
            role: ROLE_FRAME,
            name: window.name.clone(),
            description: String::new(),
            id: window.name.clone(),
            bounds: bounds([0.0, 0.0, window.width, window.height]),
            states: states(&States::default()),
            interfaces: vec![String::from(ACCESSIBLE), String::from(COMPONENT)],
            action: None,
        });
        entries[0].children.push(frame);

        // whose node is at which entry, so a parent id finds its node
        let mut placed: HashMap<&str, usize> = HashMap::new();

        for node in &window.nodes {
            let at = entries.len();
            let parent = node
                .parent
                .and_then(|parent| window.nodes.get(parent))
                .and_then(|parent| placed.get(parent.id.as_str()).copied())
                .unwrap_or(frame);
            let role = role(node.role, node.secret);
            // A press targets the center, which can activate an unrelated child of a container.
            let interactive = !node.disabled
                && node.bounds[2] > 0.0
                && node.bounds[3] > 0.0
                && node.id != "authentication"
                && !node.id.starts_with("authentication/")
                && !matches!(node.role, Role::Region | Role::List | Role::Menu);
            let mut interfaces = vec![String::from(ACCESSIBLE), String::from(COMPONENT)];

            if interactive {
                interfaces.push(String::from(ACTION));
            }

            let said = States {
                disabled: node.disabled,
                focused: node.focused,
                focusable: !node.disabled && (node.focused || node.role == Role::TextInput),
                editable: !node.disabled && node.role == Role::TextInput,
                checked: node.checked,
                selectable: matches!(node.role, Role::Item | Role::Tab | Role::MenuItem),
                selected: node.selected,
                pressed: node.pressed,
            };

            entries.push(Entry {
                key: Key::Node(window.name.clone(), node.id.clone()),
                slot: 0,
                parent: Some(parent),
                children: Vec::new(),
                role,
                name: name(node),
                description: String::new(),
                id: node.id.clone(),
                bounds: bounds(node.bounds),
                states: states(&said),
                interfaces,
                action: interactive.then(|| (window.name.clone(), node.id.clone())),
            });
            entries[parent].children.push(at);
            placed.insert(&node.id, at);
        }
    }

    entries
}

/// One object of the cache, as `org.a11y.atspi.Cache.GetItems` says it.
#[derive(serde::Serialize, serde::Deserialize, Type)]
struct CacheItem(
    Ref,
    Ref,
    Ref,
    i32,
    i32,
    Vec<String>,
    String,
    u32,
    String,
    Vec<u32>,
);

// one node's entry as of now
fn entry(shared: &Arc<Shared>, slot: usize) -> Entry {
    shared.ensure();
    shared.entry(slot)
}

struct RootAccessible {
    shared: Arc<Shared>,
}

#[zbus::interface(name = "org.a11y.atspi.Accessible")]
impl RootAccessible {
    #[zbus(property)]
    fn name(&self) -> String {
        String::from("Kanade")
    }

    #[zbus(property)]
    fn description(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn parent(&self) -> Ref {
        self.shared.parent_reference()
    }

    #[zbus(property)]
    fn child_count(&self) -> i32 {
        self.shared.ensure();

        self.shared.entry(0).children.len() as i32
    }

    #[zbus(property)]
    fn locale(&self) -> String {
        String::from("C")
    }

    #[zbus(property)]
    fn accessible_id(&self) -> String {
        String::from("kanade")
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }

    fn get_child_at_index(&self, index: i32) -> Ref {
        self.shared.ensure();

        if index < 0 {
            return Ref::null();
        }

        self.shared
            .entry(0)
            .children
            .get(index as usize)
            .map_or_else(Ref::null, |&child| self.shared.reference_at(child))
    }

    fn get_children(&self) -> Vec<Ref> {
        self.shared.ensure();

        self.shared
            .entry(0)
            .children
            .iter()
            .map(|&child| self.shared.reference_at(child))
            .collect()
    }

    fn get_index_in_parent(&self) -> i32 {
        -1
    }

    fn get_role(&self) -> u32 {
        ROLE_APPLICATION
    }

    fn get_role_name(&self) -> String {
        String::from(role_name(ROLE_APPLICATION))
    }

    fn get_localized_role_name(&self) -> String {
        self.get_role_name()
    }

    fn get_state(&self) -> Vec<u32> {
        states(&States::default())
    }

    fn get_attributes(&self) -> HashMap<String, String> {
        HashMap::new()
    }

    fn get_relation_set(&self) -> Vec<(u32, Vec<Ref>)> {
        Vec::new()
    }

    fn get_interfaces(&self) -> Vec<String> {
        vec![
            String::from(ACCESSIBLE),
            String::from(APPLICATION),
            String::from(COMPONENT),
        ]
    }
}

struct RootApplication {
    shared: Arc<Shared>,
}

#[zbus::interface(name = "org.a11y.atspi.Application")]
impl RootApplication {
    #[zbus(property)]
    fn toolkit_name(&self) -> String {
        String::from("kanade")
    }

    #[zbus(property)]
    fn toolkit_version(&self) -> String {
        String::from(env!("CARGO_PKG_VERSION"))
    }

    #[zbus(property)]
    fn version(&self) -> String {
        String::from(env!("CARGO_PKG_VERSION"))
    }

    #[zbus(property)]
    fn atspi_version(&self) -> String {
        String::from("2.1")
    }

    #[zbus(property)]
    fn interface_version(&self) -> u32 {
        1
    }

    #[zbus(property)]
    fn id(&self) -> i32 {
        self.shared.application.load(Ordering::Relaxed)
    }

    #[zbus(property)]
    fn set_id(&self, id: i32) {
        self.shared.application.store(id, Ordering::Relaxed);
    }

    fn get_locale(&self, _lctype: u32) -> String {
        String::from("C")
    }

    fn get_application_bus_address(&self) -> String {
        self.shared.address.clone()
    }
}

struct RootComponent;

#[zbus::interface(name = "org.a11y.atspi.Component")]
impl RootComponent {
    fn contains(&self, _x: i32, _y: i32, _coord_type: u32) -> bool {
        false
    }

    fn get_accessible_at_point(&self, _x: i32, _y: i32, _coord_type: u32) -> Ref {
        Ref::null()
    }

    fn get_extents(&self, _coord_type: u32) -> (i32, i32, i32, i32) {
        (0, 0, 0, 0)
    }

    fn get_position(&self, _coord_type: u32) -> (i32, i32) {
        (0, 0)
    }

    fn get_size(&self) -> (i32, i32) {
        (0, 0)
    }

    fn get_layer(&self) -> u32 {
        7
    }

    fn get_mdi_z_order(&self) -> i16 {
        -1
    }

    fn grab_focus(&self) -> bool {
        false
    }

    fn get_alpha(&self) -> f64 {
        1.0
    }

    fn set_extents(&self, _x: i32, _y: i32, _width: i32, _height: i32, _coord_type: u32) -> bool {
        false
    }

    fn set_position(&self, _x: i32, _y: i32, _coord_type: u32) -> bool {
        false
    }

    fn set_size(&self, _width: i32, _height: i32) -> bool {
        false
    }

    fn scroll_to(&self, _kind: u32) -> bool {
        false
    }

    fn scroll_to_point(&self, _coord_type: u32, _x: i32, _y: i32) -> bool {
        false
    }
}

struct NodeAccessible {
    shared: Arc<Shared>,
    slot: usize,
}

#[zbus::interface(name = "org.a11y.atspi.Accessible")]
impl NodeAccessible {
    #[zbus(property)]
    fn name(&self) -> String {
        entry(&self.shared, self.slot).name
    }

    #[zbus(property)]
    fn description(&self) -> String {
        entry(&self.shared, self.slot).description
    }

    #[zbus(property)]
    fn parent(&self) -> Ref {
        let entry = entry(&self.shared, self.slot);

        match entry.parent {
            Some(parent) => self.shared.reference_at(parent),
            None => self.shared.parent_reference(),
        }
    }

    #[zbus(property)]
    fn child_count(&self) -> i32 {
        entry(&self.shared, self.slot).children.len() as i32
    }

    #[zbus(property)]
    fn locale(&self) -> String {
        String::from("C")
    }

    #[zbus(property)]
    fn accessible_id(&self) -> String {
        accessible(&entry(&self.shared, self.slot))
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }

    fn get_child_at_index(&self, index: i32) -> Ref {
        if index < 0 {
            return Ref::null();
        }

        entry(&self.shared, self.slot)
            .children
            .get(index as usize)
            .map_or_else(Ref::null, |&child| self.shared.reference_at(child))
    }

    fn get_children(&self) -> Vec<Ref> {
        let entry = entry(&self.shared, self.slot);

        entry
            .children
            .iter()
            .map(|&child| self.shared.reference_at(child))
            .collect()
    }

    fn get_index_in_parent(&self) -> i32 {
        self.shared.index_in_parent(self.slot)
    }

    fn get_role(&self) -> u32 {
        entry(&self.shared, self.slot).role
    }

    fn get_role_name(&self) -> String {
        String::from(role_name(entry(&self.shared, self.slot).role))
    }

    fn get_localized_role_name(&self) -> String {
        self.get_role_name()
    }

    fn get_state(&self) -> Vec<u32> {
        entry(&self.shared, self.slot).states
    }

    fn get_attributes(&self) -> HashMap<String, String> {
        HashMap::new()
    }

    fn get_relation_set(&self) -> Vec<(u32, Vec<Ref>)> {
        Vec::new()
    }

    fn get_interfaces(&self) -> Vec<String> {
        entry(&self.shared, self.slot).interfaces
    }
}

struct NodeComponent {
    shared: Arc<Shared>,
    slot: usize,
}

#[zbus::interface(name = "org.a11y.atspi.Component")]
impl NodeComponent {
    fn contains(&self, x: i32, y: i32, _coord_type: u32) -> bool {
        let [left, top, width, height] = entry(&self.shared, self.slot).bounds;

        x >= left && x < left + width && y >= top && y < top + height
    }

    fn get_accessible_at_point(&self, x: i32, y: i32, coord_type: u32) -> Ref {
        let entry = entry(&self.shared, self.slot);

        for &child in &entry.children {
            let Some(child_entry) = self.shared.entry_at(child) else {
                continue;
            };
            let [left, top, width, height] = child_entry.bounds;

            if x >= left && x < left + width && y >= top && y < top + height {
                return self.shared.reference_at(child);
            }
        }

        if self.contains(x, y, coord_type) {
            self.shared.reference(entry.slot)
        } else {
            Ref::null()
        }
    }

    fn get_extents(&self, _coord_type: u32) -> (i32, i32, i32, i32) {
        let [x, y, width, height] = entry(&self.shared, self.slot).bounds;

        (x, y, width, height)
    }

    fn get_position(&self, _coord_type: u32) -> (i32, i32) {
        let [x, y, _, _] = entry(&self.shared, self.slot).bounds;

        (x, y)
    }

    fn get_size(&self) -> (i32, i32) {
        let [_, _, width, height] = entry(&self.shared, self.slot).bounds;

        (width, height)
    }

    fn get_layer(&self) -> u32 {
        if entry(&self.shared, self.slot).role == ROLE_FRAME {
            7
        } else {
            3
        }
    }

    fn get_mdi_z_order(&self) -> i16 {
        -1
    }

    fn grab_focus(&self) -> bool {
        let entry = entry(&self.shared, self.slot);

        if entry.role != ROLE_ENTRY && entry.role != ROLE_PASSWORD_TEXT {
            return false;
        }

        entry
            .action
            .is_some_and(|action| self.shared.act("focus", &action))
    }

    fn get_alpha(&self) -> f64 {
        1.0
    }

    fn set_extents(&self, _x: i32, _y: i32, _width: i32, _height: i32, _coord_type: u32) -> bool {
        false
    }

    fn set_position(&self, _x: i32, _y: i32, _coord_type: u32) -> bool {
        false
    }

    fn set_size(&self, _width: i32, _height: i32) -> bool {
        false
    }

    fn scroll_to(&self, _kind: u32) -> bool {
        false
    }

    fn scroll_to_point(&self, _coord_type: u32, _x: i32, _y: i32) -> bool {
        false
    }
}

struct NodeAction {
    shared: Arc<Shared>,
    slot: usize,
}

#[zbus::interface(name = "org.a11y.atspi.Action")]
impl NodeAction {
    #[zbus(property)]
    fn n_actions(&self) -> i32 {
        i32::from(entry(&self.shared, self.slot).action.is_some())
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }

    fn get_actions(&self) -> Vec<(String, String, String)> {
        match entry(&self.shared, self.slot).action {
            Some(_) => vec![(
                String::from("Click"),
                String::from("Presses the control"),
                String::new(),
            )],
            None => Vec::new(),
        }
    }

    fn get_name(&self, index: i32) -> String {
        match (index, entry(&self.shared, self.slot).action) {
            (0, Some(_)) => String::from("click"),
            _ => String::new(),
        }
    }

    fn get_localized_name(&self, index: i32) -> String {
        match (index, entry(&self.shared, self.slot).action) {
            (0, Some(_)) => String::from("Click"),
            _ => String::new(),
        }
    }

    fn get_description(&self, index: i32) -> String {
        match (index, entry(&self.shared, self.slot).action) {
            (0, Some(_)) => String::from("Presses the control"),
            _ => String::new(),
        }
    }

    fn get_key_binding(&self, _index: i32) -> String {
        String::new()
    }

    fn do_action(&self, index: i32) -> bool {
        match (index, entry(&self.shared, self.slot).action) {
            (0, Some(action)) => self.shared.act("press", &action),
            _ => false,
        }
    }
}

struct CacheInterface {
    shared: Arc<Shared>,
}

#[zbus::interface(name = "org.a11y.atspi.Cache")]
impl CacheInterface {
    // Cache version 2 adds only the `Ready` signal (at-spi2-core, xml/Cache.xml); this bridge
    // emits no signals, so it says 1 and a client calls GetItems directly instead of waiting
    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }

    fn get_items(&self) -> Vec<CacheItem> {
        self.shared.ensure();
        self.shared.cache_items()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    fn node(id: &str, parent: Option<usize>, role: Role) -> TreeNode {
        TreeNode {
            id: String::from(id),
            parent,
            role,
            label: None,
            bounds: [0.0, 0.0, 10.0, 10.0],
            disabled: false,
            selected: false,
            checked: None,
            focused: false,
            pressed: false,
            secret: false,
        }
    }

    // a real pair of D-Bus connections, the server built on a thread while this one builds the
    // client: the p2p server waits for the client's handshake
    #[allow(deprecated)]
    fn linked() -> (zbus::blocking::Connection, zbus::blocking::Connection) {
        let (server_stream, client_stream) = std::os::unix::net::UnixStream::pair().unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        let building = thread::spawn(move || {
            let server = zbus::blocking::connection::Builder::unix_stream(server_stream)
                .server(zbus::Guid::generate())
                .unwrap()
                .p2p()
                .serve_at(ROOT, MockRegistry)
                .unwrap()
                .build()
                .unwrap();

            sender.send(server).unwrap();
        });
        let client = zbus::blocking::connection::Builder::unix_stream(client_stream)
            .p2p()
            .method_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let server = receiver.recv().unwrap();

        building.join().unwrap();

        (server, client)
    }

    fn window(nodes: Vec<TreeNode>) -> TreeWindow {
        TreeWindow {
            name: String::from("kanade"),
            width: 100.0,
            height: 50.0,
            nodes,
        }
    }

    fn unlocked() -> bool {
        false
    }

    fn no_windows() -> Vec<TreeWindow> {
        Vec::new()
    }

    fn bridge(connection: &Connection) -> Arc<Shared> {
        Shared::new(
            connection.clone(),
            String::from(":test"),
            path(ROOT),
            String::new(),
            Source {
                describe: no_windows,
                locked: unlocked,
                act: |_| panic!("unexpected shell action"),
            },
        )
        .unwrap()
    }

    #[test]
    fn roles_are_real_atspi_roles_and_a_password_is_never_an_entry() {
        assert_eq!(role(Role::Region, false), 39);
        assert_eq!(role(Role::Button, false), 43);
        assert_eq!(role(Role::Toggle, false), 62);
        assert_eq!(role(Role::Slider, false), 51);
        assert_eq!(role(Role::TextInput, false), 79);
        assert_eq!(role(Role::TextInput, true), 40);
        assert_eq!(role(Role::List, false), 31);
        assert_eq!(role(Role::Item, false), 32);
        assert_eq!(role(Role::Menu, false), 33);
        assert_eq!(role(Role::MenuItem, false), 35);
        assert_eq!(role(Role::Tab, false), 37);

        assert_eq!(role_name(43), "push button");
        assert_eq!(role_name(40), "password text");
    }

    #[test]
    fn a_state_word_sets_the_bits_atspi_names() {
        let said = states(&States {
            disabled: true,
            focused: true,
            checked: Some(true),
            ..States::default()
        });

        // ENABLED and SENSITIVE are absent while disabled; FOCUSED, CHECKED and SHOWING are set
        assert_eq!(said[0] & (1 << STATE_ENABLED), 0);
        assert_eq!(said[0] & (1 << STATE_SENSITIVE), 0);
        assert_eq!(said[0] & (1 << STATE_FOCUSED), 1 << STATE_FOCUSED);
        assert_eq!(said[0] & (1 << STATE_CHECKED), 1 << STATE_CHECKED);
        assert_eq!(said[0] & (1 << STATE_SHOWING), 1 << STATE_SHOWING);
        // CHECKABLE is bit 41, in the second word
        assert_eq!(
            said[1] & (1 << (STATE_CHECKABLE - 32)),
            1 << (STATE_CHECKABLE - 32)
        );
    }

    #[test]
    fn a_redacted_label_is_never_the_name_and_a_password_keeps_no_text() {
        let mut secret = node("authentication/password", None, Role::TextInput);
        secret.label = Some(String::from(kanade_runtime::ui::REDACTED));
        secret.secret = true;

        let tree = entries(&[window(vec![secret])]);
        let password = tree
            .iter()
            .find(|entry| entry.id == "authentication/password")
            .unwrap();

        assert_eq!(password.name, "password");
        assert_eq!(password.role, 40);
        assert!(
            !password
                .interfaces
                .contains(&String::from("org.a11y.atspi.Text"))
        );
    }

    #[test]
    fn actions_and_focus_states_follow_the_control() {
        let mut tab = node("audio/playback", None, Role::Tab);
        tab.focused = true;
        tab.selected = true;
        let mut disabled = node("search", None, Role::TextInput);
        disabled.disabled = true;
        let mut hidden = node("hidden", None, Role::Button);
        hidden.bounds[2] = 0.0;
        let tree = entries(&[window(vec![
            tab,
            disabled,
            hidden,
            node("panel", None, Role::Region),
            node("results", None, Role::List),
            node("actions", None, Role::Menu),
            node("authentication/submit", None, Role::Button),
        ])]);
        let tab = &tree[2];
        for bit in [
            STATE_FOCUSED,
            STATE_FOCUSABLE,
            STATE_SELECTED,
            STATE_SELECTABLE,
        ] {
            assert_ne!(tab.states[0] & (1 << bit), 0);
        }
        assert!(tab.action.is_some());
        assert!(tab.interfaces.iter().any(|interface| interface == ACTION));
        for bit in [STATE_ENABLED, STATE_FOCUSABLE, STATE_EDITABLE] {
            assert_eq!(tree[3].states[0] & (1 << bit), 0);
        }
        for entry in &tree[3..] {
            assert!(entry.action.is_none(), "{}", entry.id);
            assert!(!entry.interfaces.iter().any(|interface| interface == ACTION));
        }
    }

    #[test]
    fn focus_uses_the_role_checked_command_and_stale_nodes_cannot_act() {
        static PRESSES: AtomicUsize = AtomicUsize::new(0);
        let (server, _client) = linked();
        let shared = Shared::new(
            server,
            String::from(":test"),
            path(ROOT),
            String::new(),
            Source {
                describe: no_windows,
                locked: unlocked,
                act: |args| {
                    if args[1] == "press" {
                        assert_eq!(args, ["ui", "press", "search", "--window", "kanade"]);
                        return PRESSES.fetch_add(1, Ordering::SeqCst) == 0;
                    }
                    assert_eq!(args, ["ui", "focus", "search", "--window", "kanade"]);
                    true
                },
            },
        )
        .unwrap();
        shared.rebuild(vec![window(vec![node("search", None, Role::TextInput)])]);
        let slot = shared.state.lock().unwrap().entries[2].slot;
        let component = NodeComponent {
            shared: shared.clone(),
            slot,
        };
        let action = NodeAction {
            shared: shared.clone(),
            slot,
        };
        assert!(component.grab_focus());
        assert!(action.do_action(0));
        assert!(!action.do_action(0)); // the shell refused the second press
        assert!(!action.do_action(-1));
        assert!(!action.do_action(1));
        assert_eq!(
            action.get_actions(),
            vec![(
                action.get_localized_name(0),
                action.get_description(0),
                action.get_key_binding(0)
            )]
        );

        shared.rebuild(vec![window(vec![node("search", None, Role::Button)])]);
        assert!(!component.grab_focus());
        shared.rebuild(Vec::new());
        assert_eq!(shared.entry(slot).states, [1 << STATE_DEFUNCT]);
        assert_eq!(action.n_actions(), 0);
        assert!(!action.do_action(0));
        assert!(!component.grab_focus());
        assert_eq!(PRESSES.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn windows_are_frames_and_parents_are_kept() {
        let tree = entries(&[window(vec![
            node("panel", None, Role::Region),
            node("panel/item", Some(0), Role::Button),
            node("panel/item#2", Some(0), Role::Button),
        ])]);

        assert_eq!(tree[0].role, ROLE_APPLICATION);
        assert_eq!(tree[0].children, [1]);
        assert_eq!(tree[1].role, ROLE_FRAME);
        assert_eq!(tree[1].name, "kanade");
        assert_eq!(tree[1].parent, Some(0));
        assert_eq!(tree[2].id, "panel");
        assert_eq!(tree[2].parent, Some(1));
        assert_eq!(tree[3].parent, Some(2));
        assert_eq!(tree[4].parent, Some(2));
        assert_eq!(tree[2].children, [3, 4]);
        assert_eq!(tree[3].bounds, [0, 0, 10, 10]);
        assert!(tree[3].action.is_some());
    }

    #[test]
    fn the_describe_json_is_read_back_into_windows() {
        let json = r#"{"windows":[{"name":"kanade","size":[320.0,48.0],"scale":1.0,"nodes":[
            {"id":"panel","parent":null,"role":"region","bounds":[0.0,0.0,320.0,48.0],"label":"Island"},
            {"id":"panel/button","parent":"panel","role":"button","bounds":[4.0,4.0,20.0,20.0],"disabled":true}
        ]}]}"#;

        let windows = windows(json);

        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].name, "kanade");
        assert_eq!(windows[0].width, 320.0);
        assert_eq!(windows[0].nodes.len(), 2);
        assert_eq!(windows[0].nodes[0].label.as_deref(), Some("Island"));
        assert!(windows[0].nodes[1].disabled);
        assert_eq!(windows[0].nodes[1].role, Role::Button);
        assert_eq!(windows[0].nodes[1].parent, Some(0));
    }

    #[test]
    fn no_tree_means_no_children_but_the_application_stays() {
        let tree = entries(&[]);

        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].children, Vec::<usize>::new());
        assert_eq!(tree[0].role, ROLE_APPLICATION);
    }

    // a real D-Bus connection, so the interface's signatures, properties and the cache tuple are
    // checked by the wire and not only by the Rust types
    #[test]
    // the blocking builder's std UnixStream form, which this build has no tokio feature to clash with
    #[allow(deprecated)]
    fn a_node_answers_over_a_real_dbus_connection() {
        let (server, client) = linked();

        let shared = bridge(&server);

        server
            .object_server()
            .at(
                ROOT,
                RootAccessible {
                    shared: shared.clone(),
                },
            )
            .unwrap();
        shared.rebuild(vec![window(vec![
            node("panel", None, Role::Region),
            node("panel/button", Some(0), Role::Button),
        ])]);

        let (button, frame) = {
            let state = shared.state.lock().unwrap();
            let find = |id: &str| {
                state
                    .entries
                    .iter()
                    .find(|entry| entry.id == id)
                    .unwrap()
                    .slot
            };

            let frame = state
                .entries
                .iter()
                .find(|entry| matches!(entry.key, Key::Frame(_)))
                .unwrap()
                .slot;

            (find("panel/button"), frame)
        };

        let call = |path: &OwnedObjectPath, interface: &str, method: &str| {
            client
                .call_method(None::<&str>, path.as_str(), Some(interface), method, &())
                .unwrap()
        };

        let button_path = node_path(button);
        let role: u32 = call(&button_path, ACCESSIBLE, "GetRole")
            .body()
            .deserialize()
            .unwrap();

        assert_eq!(role, ROLE_BUTTON);

        let role_name: String = call(&button_path, ACCESSIBLE, "GetRoleName")
            .body()
            .deserialize()
            .unwrap();

        assert_eq!(role_name, "push button");

        let children: Vec<Ref> = call(&button_path, ACCESSIBLE, "GetChildren")
            .body()
            .deserialize()
            .unwrap();

        assert!(children.is_empty());

        // the frame holds the panel, and the root holds the frame
        let frame_path = node_path(frame);
        let children: Vec<Ref> = call(&frame_path, ACCESSIBLE, "GetChildren")
            .body()
            .deserialize()
            .unwrap();

        assert_eq!(children.len(), 1);

        let child: Ref = client
            .call_method(
                None::<&str>,
                path(ROOT).as_str(),
                Some(ACCESSIBLE),
                "GetChildAtIndex",
                &(0i32,),
            )
            .unwrap()
            .body()
            .deserialize()
            .unwrap();

        assert_eq!(child.1, frame_path);

        // a property goes through org.freedesktop.DBus.Properties
        let reply = client
            .call_method(
                None::<&str>,
                button_path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(ACCESSIBLE, "Name"),
            )
            .unwrap();
        let name: zbus::zvariant::OwnedValue = reply.body().deserialize().unwrap();

        assert_eq!(String::try_from(name).unwrap(), "button");

        server
            .object_server()
            .at(
                CACHE,
                CacheInterface {
                    shared: shared.clone(),
                },
            )
            .unwrap();

        let items: Vec<CacheItem> = call(&path(CACHE), "org.a11y.atspi.Cache", "GetItems")
            .body()
            .deserialize()
            .unwrap();

        assert_eq!(items.len(), 4);
        assert!(
            items
                .iter()
                .any(|item| item.7 == ROLE_BUTTON && item.6 == "button")
        );
        assert_eq!(
            items
                .iter()
                .any(|item| item.7 == ROLE_FRAME && item.6 == "kanade"),
            true
        );
    }

    #[test]
    fn defunct_slots_are_pruned_and_unexported_past_cap_and_ttl() {
        let (server, client) = linked();
        let shared = bridge(&server);

        shared.rebuild(vec![window(vec![
            node("live", None, Role::Button),
            node("old-1", None, Role::Button),
            node("old-2", None, Role::Button),
            node("old-3", None, Role::Button),
        ])]);

        let (live_slot, old1_slot, old2_slot, old3_slot) = {
            let state = shared.state.lock().unwrap();
            let slot_of = |id: &str| {
                state
                    .entries
                    .iter()
                    .find(|entry| entry.id == id)
                    .unwrap()
                    .slot
            };
            (
                slot_of("live"),
                slot_of("old-1"),
                slot_of("old-2"),
                slot_of("old-3"),
            )
        };

        // Drop old-1, old-2, old-3 while keeping `live` active.
        shared.rebuild(vec![window(vec![node("live", None, Role::Button)])]);

        let evicted = {
            let mut state = shared.state.lock().unwrap();
            let now = Instant::now();
            // Cap at 1 defunct slot so 2 of the 3 defunct slots are pruned immediately.
            let evicted = state.prune_defunct(now, 1, DEFUNCT_TTL);
            assert_eq!(evicted.len(), 2);
            assert!(state.keys.contains_key(&live_slot));
            assert!(
                state
                    .slots
                    .contains_key(&Key::Node(String::from("kanade"), String::from("live"),))
            );
            evicted
        };
        for slot in &evicted {
            shared.unexport(*slot);
        }

        // Unexported paths must no longer answer on D-Bus, while the live node still does.
        for slot in &evicted {
            let err = client.call_method(
                None::<&str>,
                node_path(*slot).as_str(),
                Some(ACCESSIBLE),
                "GetRole",
                &(),
            );
            assert!(err.is_err(), "evicted slot {slot} must be unexported");
        }
        let role: u32 = client
            .call_method(
                None::<&str>,
                node_path(live_slot).as_str(),
                Some(ACCESSIBLE),
                "GetRole",
                &(),
            )
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        assert_eq!(role, ROLE_BUTTON);

        // Advancing past DEFUNCT_TTL prunes the remaining defunct slot as well.
        let remaining = {
            let mut state = shared.state.lock().unwrap();
            state.prune_defunct(
                Instant::now() + DEFUNCT_TTL + Duration::from_secs(1),
                1,
                DEFUNCT_TTL,
            )
        };
        assert_eq!(remaining.len(), 1);
        assert!([old1_slot, old2_slot, old3_slot].contains(&remaining[0]));
        shared.unexport(remaining[0]);
        assert!(
            !shared
                .state
                .lock()
                .unwrap()
                .keys
                .contains_key(&remaining[0])
        );
    }

    struct MockRegistry;

    #[zbus::interface(name = "org.a11y.atspi.Socket")]
    impl MockRegistry {
        fn embed(&self, plug: Ref) -> Ref {
            assert_eq!(plug.0, ":test");
            assert_eq!(plug.1, path(ROOT));

            Ref::new(
                String::from(":registry"),
                path("/org/a11y/atspi/accessible/root"),
            )
        }
    }

    // the Embed call and its answer, the one step that makes an exported application discoverable
    #[test]
    fn embed_hands_the_registry_the_root_and_keeps_its_answer() {
        let (_server, client) = linked();

        let parent = register(&client, ":test", &path(ROOT)).unwrap();

        assert_eq!(parent.0, ":registry");
        assert_eq!(parent.1, path("/org/a11y/atspi/accessible/root"));
    }

    #[test]
    fn a_name_is_the_label_else_the_static_id() {
        let mut labelled = node("controls/wifi", None, Role::Toggle);
        labelled.label = Some(String::from("Wi-Fi"));

        let mut redacted = node("controls/wifi#2", None, Role::Toggle);
        redacted.label = Some(String::from(kanade_runtime::ui::REDACTED));

        assert_eq!(name(&labelled), "Wi-Fi");
        assert_eq!(name(&redacted), "wifi");
        assert_eq!(name(&node("item#2", None, Role::Item)), "item");
        assert_eq!(name(&node("workspace/2", None, Role::Item)), "2");
        assert_eq!(name(&node("wifi6#2", None, Role::Toggle)), "wifi6");
        labelled.label = Some(String::from("  "));
        assert_eq!(name(&labelled), "wifi");
    }

    // the accessible id is unique across windows, where a node id alone is not
    #[test]
    fn accessible_ids_are_window_qualified() {
        let mut first = window(vec![
            node("panel", None, Role::Region),
            node("panel/button", Some(0), Role::Button),
        ]);
        first.name = String::from("kanade");
        let mut second = window(vec![node("panel", None, Role::Region)]);
        second.name = String::from("kanade-dock");

        let tree = entries(&[first, second]);
        let ids: Vec<String> = tree.iter().map(accessible).collect();
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();

        assert_eq!(ids[0], "kanade");
        assert_eq!(ids.len(), unique.len());
        assert!(ids.contains(&String::from("kanade#window")));
        assert!(ids.contains(&String::from("kanade/panel")));
        assert!(ids.contains(&String::from("kanade-dock/panel")));
    }

    static LOCKED: AtomicBool = AtomicBool::new(false);
    static FETCHES: AtomicUsize = AtomicUsize::new(0);
    static LOCK_ON_FETCH: AtomicBool = AtomicBool::new(false);

    fn mock_locked() -> bool {
        LOCKED.load(Ordering::SeqCst)
    }

    fn mock_describe() -> Vec<TreeWindow> {
        FETCHES.fetch_add(1, Ordering::SeqCst);

        if LOCK_ON_FETCH.swap(false, Ordering::SeqCst) {
            LOCKED.store(true, Ordering::SeqCst);
        }

        vec![window(vec![
            node("panel", None, Role::Region),
            node("panel/button", Some(0), Role::Button),
        ])]
    }

    #[test]
    fn locking_after_describe_discards_the_tree_at_publication() {
        let (server, _client) = linked();
        static CHECKS: AtomicUsize = AtomicUsize::new(0);
        let shared = Shared::new(
            server,
            String::from(":test"),
            path(ROOT),
            String::new(),
            Source {
                describe: || vec![window(vec![node("panel", None, Role::Region)])],
                // Unlocked before and after describe, locked when registration finishes.
                locked: || CHECKS.fetch_add(1, Ordering::SeqCst) >= 2,
                act: |_| panic!("unexpected shell action"),
            },
        )
        .unwrap();
        shared.work();

        let state = shared.state.lock().unwrap();
        assert!(state.slots.len() > 1);
        assert_eq!(state.entries.len(), 1);
        assert!(state.entries[0].children.is_empty());
        assert_eq!(state.by_slot, HashMap::from([(0, 0)]));
        assert!(state.fetched.is_none());
    }

    #[test]
    fn a_cold_read_fetches_once_and_a_locked_session_is_never_served_the_old_tree() {
        let (server, _client) = linked();

        LOCKED.store(false, Ordering::SeqCst);
        FETCHES.store(0, Ordering::SeqCst);
        LOCK_ON_FETCH.store(false, Ordering::SeqCst);

        let shared = Shared::new(
            server,
            String::from(":test"),
            path(ROOT),
            String::new(),
            Source {
                describe: mock_describe,
                locked: mock_locked,
                act: |_| panic!("unexpected shell action"),
            },
        )
        .unwrap();

        // cold: nothing is built, and the first read waits for one fetch
        shared.ensure();
        assert_eq!(FETCHES.load(Ordering::SeqCst), 1);
        assert_eq!(shared.entry(0).children.len(), 1);

        let slots: Vec<usize> = {
            let state = shared.state.lock().unwrap();
            state.entries.iter().map(|entry| entry.slot).collect()
        };

        // the answer is reused for a second
        shared.ensure();
        assert_eq!(FETCHES.load(Ordering::SeqCst), 1);

        // locked: no children, and nothing is fetched
        LOCKED.store(true, Ordering::SeqCst);
        shared.ensure();
        assert_eq!(shared.entry(0).children.len(), 0);
        assert_eq!(FETCHES.load(Ordering::SeqCst), 1);

        // an answer that arrives after the lock is dropped, not published
        LOCKED.store(false, Ordering::SeqCst);
        LOCK_ON_FETCH.store(true, Ordering::SeqCst);
        shared.state.lock().unwrap().fetched = None;
        shared.ensure();
        assert!(mock_locked());
        assert_eq!(FETCHES.load(Ordering::SeqCst), 2);
        assert_eq!(shared.entry(0).children.len(), 0);

        // unlocking fetches again, and the same nodes keep their slots
        LOCKED.store(false, Ordering::SeqCst);
        shared.state.lock().unwrap().fetched = None;
        shared.ensure();

        let again: Vec<usize> = {
            let state = shared.state.lock().unwrap();
            state.entries.iter().map(|entry| entry.slot).collect()
        };

        assert_eq!(again, slots);
    }
}
