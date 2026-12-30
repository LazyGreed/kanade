//! BlueZ for the Controls Surface: the adapter and its devices, for the Bluetooth switch and the
//! Bluetooth sub-surface, which pairs, connects, disconnects and forgets them.
//!
//! `system::follow` reads the adapter and every device again on each change BlueZ announces. The
//! devices nearby are known only while the adapter discovers: `watch` has the scanner start
//! discovering as the sub-surface opens, and it stops once the sub-surface closes, the island
//! closing too, which the scanner notices within a `TICK`. Closed, nothing discovers and the scanner
//! sleeps without waking.
//!
//! A pairing asked from here that needs the user, a code to compare or to type, asks this shell's
//! own agent (`agent`), which shows it in the sub-surface as the `Prompt`.

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use crate::bus::{Argument, Bus, Value};
use kanade_runtime::{MutexExt, service::Service};

use super::osd::UPOWER;
use super::system::{self, Radio, Switch, Watched};
use crate::later::Later;
use crate::supervise;

mod agent;

pub use agent::{Prompt, confirm, type_pin};

pub const BLUEZ: &str = "org.bluez";

const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const UPOWER_ROOT: &str = "/org/freedesktop/UPower";
const UPOWER_DEVICE: &str = "org.freedesktop.UPower.Device";
const UPOWER_DEVICES: &str = "/org/freedesktop/UPower/devices/";

// how often the scanner looks whether the sub-surface still shows, only while it does
const TICK: Duration = Duration::from_secs(1);

// a Bluetooth device the adapter knows, like a headset
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    // BlueZ's object for it, stable across renames, so it keys the device
    pub path: String,

    // its alias, or the address when it names none
    pub name: String,

    pub paired: bool,
    pub connected: bool,

    // 0 to 100, only for devices that report it
    pub battery: Option<u8>,
}

// Bluetooth as the Controls Surface shows it; written only by `system::follow`
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Adapter {
    pub radio: Radio,

    // BlueZ's object for it, empty while Missing
    pub path: String,

    // looking for devices nearby, for this shell or another program
    pub discovering: bool,

    // connected first, then paired, then nearby, each by name
    pub devices: Vec<Device>,
}

impl Service for Adapter {
    fn new() -> Self {
        Adapter::default()
    }

    fn listen() {}
}

// what is asked of a device
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Pair,
    Connect,
    Disconnect,
    Forget,
}

/*
 * the last thing asked of a device from here, until another. What is under way, `Doing` or
 * `Cancelling`, lasts until the thread doing it ends, and only one is at a time
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Request {
    #[default]
    Idle,
    Doing(String, Task),

    // a pairing cancelled, still running until BlueZ gives it up, which says nothing of itself
    Cancelling,

    Failed(String, Task),
}

impl Service for Request {
    fn new() -> Self {
        Request::default()
    }

    fn listen() {}
}

impl Request {
    // something is under way, so nothing else may be asked until it ends
    pub fn busy(&self) -> bool {
        matches!(self, Request::Doing(..) | Request::Cancelling)
    }

    // where its thread ending unfinished leaves it: what it was doing failed
    fn ended(&self) -> Option<Request> {
        match self {
            Request::Doing(path, task) => Some(Request::Failed(path.clone(), *task)),
            Request::Cancelling => Some(Request::Idle),
            Request::Idle | Request::Failed(..) => None,
        }
    }

    // what is being done to the device at `path`, if it was the last one asked
    pub fn doing(&self, path: &str) -> Option<Task> {
        match self {
            Request::Doing(doing, task) if doing == path => Some(*task),
            _ => None,
        }
    }

    // what failed for the device at `path`, if it was the last one asked
    pub fn failed(&self, path: &str) -> Option<Task> {
        match self {
            Request::Failed(failed, task) if failed == path => Some(*task),
            _ => None,
        }
    }
}

static WATCHED: Watched = Watched::new();

// held while `Request` is checked and written, so nothing is asked between the two
static ASKING: Mutex<()> = Mutex::new(());

/*
 * the one thing under way, held by the thread doing it until it `finish`es. Dropped unfinished, as
 * by a panic, it is no longer under way. Finished, it touches nothing asked after, though its
 * thread may hold it a while longer
 */
struct Working {
    finished: bool,
}

impl Working {
    // how it goes on, still under way; a cancelled one says nothing more
    fn update(&self, request: Request) {
        let _asking = ASKING.locked();

        if !self.finished && matches!(*Request::read(), Request::Doing(..)) {
            write(request);
        }
    }

    // its outcome, no longer under way; a cancelled one's says nothing
    fn finish(&mut self, outcome: Request) {
        let _asking = ASKING.locked();

        if self.finished {
            return;
        }

        self.finished = true;

        let ended = match *Request::read() {
            Request::Doing(..) => Some(outcome),
            Request::Cancelling => Some(Request::Idle),
            Request::Idle | Request::Failed(..) => None,
        };

        if let Some(ended) = ended {
            write(ended);
        }
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        let _asking = ASKING.locked();

        if self.finished {
            return;
        }

        let ended = Request::read().ended();

        if let Some(ended) = ended {
            write(ended);
        }
    }
}

// the scanner, told to look again; none until the sub-surface first opens
static SCANNER: Mutex<Option<Sender<()>>> = Mutex::new(None);

// the sub-surface opening in `visit`: the adapter discovers from now until it closes
pub fn watch(visit: u64) {
    if WATCHED.watch(visit) {
        nudge();
    }
}

// the sub-surface closing; the island closing ends a watch too, see `wanted`
pub fn unwatch() {
    if WATCHED.unwatch() {
        nudge();
    }
}

// while the sub-surface shows; it lasts one visit of the Controls Surface
pub fn wanted() -> bool {
    WATCHED.wanted()
}

// the adapter powering, discovering, a device found, connecting, renamed, or its battery
pub fn concerns(path: &str, interface: &str) -> bool {
    object(path) && matches!(interface, ADAPTER | DEVICE | BATTERY)
}

// one of BlueZ's adapters or devices
pub fn object(path: &str) -> bool {
    path.starts_with("/org/bluez/")
}

// a UPower peripheral device whose battery can back a Classic HID Bluetooth device
pub fn upower_object(path: &str) -> bool {
    path.starts_with(UPOWER_DEVICES)
        && !path.ends_with("/DisplayDevice")
        && !path.contains("/line_power_")
        && (path.contains("hid")
            || path.contains("bluez")
            || path.contains("mouse")
            || path.contains("keyboard")
            || path.contains("headset")
            || path.contains("gaming_input"))
}

pub fn upower_concerns(path: &str, interface: &str) -> bool {
    upower_object(path) && interface == UPOWER_DEVICE
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PeripheralBattery {
    serial: String,
    native_path: String,
    percentage: u8,
}

fn normalize_mac(text: &str) -> Option<String> {
    let mut digits = String::with_capacity(12);
    for ch in text.chars() {
        if ch.is_ascii_hexdigit() {
            digits.push(ch.to_ascii_lowercase());
        } else if !matches!(ch, ':' | '-' | '_') {
            return None;
        }
    }
    (digits.len() == 12).then_some(digits)
}

fn text_contains_mac(haystack: &str, mac: &str) -> bool {
    if mac.len() != 12 || !mac.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }

    let lower = haystack.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let octets = [
        &mac[0..2],
        &mac[2..4],
        &mac[4..6],
        &mac[6..8],
        &mac[8..10],
        &mac[10..12],
    ];

    for sep in [":", "-", "_"] {
        let needle = octets.join(sep);
        let mut start = 0;
        while let Some(found) = lower[start..].find(&needle) {
            let index = start + found;
            let end = index + needle.len();
            let before_ok = index == 0 || !bytes[index - 1].is_ascii_hexdigit();
            let after_ok = end == bytes.len() || !bytes[end].is_ascii_hexdigit();
            if before_ok && after_ok {
                return true;
            }
            start = index + 1;
        }
    }

    false
}

fn upower_battery_from_props(props: &Value) -> Option<PeripheralBattery> {
    if props == &Value::Nothing || props.get("PowerSupply").bool() {
        return None;
    }

    if props.get("IsPresent") == &Value::Bool(false) {
        return None;
    }

    let percentage = match props.get("Percentage") {
        Value::Nothing => return None,
        value => {
            let percent = value.number();
            if !percent.is_finite() {
                return None;
            }
            percent.round().clamp(0.0, 100.0) as u8
        }
    };

    let serial = props.get("Serial").text().to_owned();
    let native_path = props.get("NativePath").text().to_owned();
    if serial.is_empty() && native_path.is_empty() {
        return None;
    }

    Some(PeripheralBattery {
        serial,
        native_path,
        percentage,
    })
}

fn match_upower_battery(address: &str, batteries: &[PeripheralBattery]) -> Option<u8> {
    let target = normalize_mac(address)?;
    batteries
        .iter()
        .find(|entry| {
            normalize_mac(&entry.serial).as_deref() == Some(target.as_str())
                || text_contains_mac(&entry.native_path, &target)
        })
        .map(|entry| entry.percentage)
}

fn resolve_battery(
    bluez_battery: Option<u8>,
    address: &str,
    batteries: &[PeripheralBattery],
) -> Option<u8> {
    bluez_battery.or_else(|| match_upower_battery(address, batteries))
}

fn read_upower_batteries() -> Vec<PeripheralBattery> {
    let bus = Bus::system();
    let devices = bus.call(UPOWER, UPOWER_ROOT, UPOWER, "EnumerateDevices", &[]);

    devices
        .list()
        .iter()
        .map(Value::text)
        .filter(|path| path.starts_with(UPOWER_DEVICES) && !path.ends_with("/DisplayDevice") && !path.contains("/line_power_"))
        .filter_map(|path| {
            let props = bus.call(
                UPOWER,
                path,
                "org.freedesktop.DBus.Properties",
                "GetAll",
                &[Argument::from(UPOWER_DEVICE)],
            );
            upower_battery_from_props(&props)
        })
        .collect()
}

// one call lists the adapter and every device at once; nothing when BlueZ is not running
pub fn read() -> Adapter {
    let objects = Bus::system().call(
        BLUEZ,
        "/",
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
        &[],
    );

    let mut adapter = Adapter::default();

    let Value::Map(objects) = objects else {
        return adapter;
    };

    let mut devices = Vec::new();

    for (path, interfaces) in &objects {
        let properties = interfaces.get(ADAPTER);

        // the first wins, most machines have one
        if properties != &Value::Nothing && adapter.radio == Radio::Missing {
            adapter.radio = Radio::of(true, properties.get("Powered").bool());
            adapter.discovering = properties.get("Discovering").bool();
            adapter.path.clone_from(path);
        }

        if let Some(entry) = device(path, interfaces) {
            devices.push(entry);
        }
    }

    // Only query UPower when a connected device lacks org.bluez.Battery1 (e.g. Classic BR/EDR HID).
    if devices
        .iter()
        .any(|(device, _)| device.connected && device.battery.is_none())
    {
        let upower = read_upower_batteries();
        for (device, address) in &mut devices {
            if device.connected {
                device.battery = resolve_battery(device.battery, address, &upower);
            }
        }
    }

    adapter.devices = sorted(
        devices.into_iter().map(|(device, _)| device).collect(),
        &adapter.path,
    );
    adapter
}

// the devices of the adapter at `adapter`, connected first, then paired, then nearby, each by name
fn sorted(devices: Vec<Device>, adapter: &str) -> Vec<Device> {
    let mut devices: Vec<Device> = devices
        .into_iter()
        .filter(|device| {
            device
                .path
                .strip_prefix(adapter)
                .is_some_and(|rest| rest.starts_with('/'))
        })
        .collect();

    devices.sort_by_key(|device| {
        (
            !device.connected,
            !device.paired,
            device.name.to_lowercase(),
        )
    });

    devices
}

/*
 * a device worth showing: one only seen nearby shows by the name it gives itself, and nameless
 * ones, mostly beacons, not at all
 */
fn device(path: &str, interfaces: &Value) -> Option<(Device, String)> {
    let device = interfaces.get(DEVICE);

    if device == &Value::Nothing {
        return None;
    }

    let paired = device.get("Paired").bool();
    let connected = device.get("Connected").bool();

    if !paired && !connected && device.get("Name").text().is_empty() {
        return None;
    }

    let address = device.get("Address").text();
    let battery = match interfaces.get(BATTERY).get("Percentage") {
        Value::Nothing => None,
        percent => Some(percent.number() as u8),
    };

    // unnamed devices go by their address, as other Bluetooth menus show them
    let name = match device.get("Alias").text() {
        "" => address,
        alias => alias,
    };

    Some((
        Device {
            path: path.to_owned(),
            name: name.to_owned(),
            paired,
            connected,
            battery,
        },
        address.to_owned(),
    ))
}

fn powered(adapter: &str) -> bool {
    Bus::system()
        .property(BLUEZ, adapter, ADAPTER, "Powered")
        .bool()
}

fn set_powered(adapter: &str, on: bool) {
    Bus::system().set_property(BLUEZ, adapter, ADAPTER, "Powered", Argument::from(on));
}

// BlueZ answers with the change, which `system::follow` reads back
pub fn power(adapter: String, on: bool) {
    thread::spawn(move || set_powered(&adapter, on));
}

// `kanade bluetooth`, answered once BlueZ has the adapter as asked
pub fn request(switch: Switch, later: Later) {
    later.unsettled("BlueZ got the call; Bluetooth may still have changed");

    let adapter = Adapter::read().clone();
    let (set, read) = (adapter.path.clone(), adapter.path.clone());

    system::flip(
        "no Bluetooth adapter, or BlueZ is not running",
        switch,
        adapter.radio,
        move |on| set_powered(&set, on),
        move || powered(&read),
        later,
    );
}

/*
 * pairs a device nearby, then connects it, trusted so it may connect again on its own. BlueZ says
 * nothing of why a pairing failed, so whether it did is read back
 */
pub fn pair(device: &str) {
    let path = device.to_owned();
    let Some(mut working) = ask(Request::Doing(path.clone(), Task::Pair)) else {
        return;
    };

    thread::spawn(move || {
        let bus = Bus::system();

        agent::register();
        bus.call(BLUEZ, &path, DEVICE, "Pair", &[]);
        agent::over(&path);

        if !bus.property(BLUEZ, &path, DEVICE, "Paired").bool() {
            working.finish(Request::Failed(path, Task::Pair));
            return;
        }

        bus.set_property(BLUEZ, &path, DEVICE, "Trusted", Argument::from(true));

        working.update(Request::Doing(path.clone(), Task::Connect));
        working.finish(connected(&path));
    });
}

pub fn connect(device: &str) {
    let path = device.to_owned();
    let Some(mut working) = ask(Request::Doing(path.clone(), Task::Connect)) else {
        return;
    };

    thread::spawn(move || {
        working.finish(connected(&path));
    });
}

// connects the device at `path`, saying whether it did
fn connected(path: &str) -> Request {
    let bus = Bus::system();

    bus.call(BLUEZ, path, DEVICE, "Connect", &[]);

    if bus.property(BLUEZ, path, DEVICE, "Connected").bool() {
        Request::Idle
    } else {
        Request::Failed(path.to_owned(), Task::Connect)
    }
}

pub fn disconnect(device: &str) {
    let path = device.to_owned();
    let Some(mut working) = ask(Request::Doing(path.clone(), Task::Disconnect)) else {
        return;
    };

    thread::spawn(move || {
        let bus = Bus::system();

        bus.call(BLUEZ, &path, DEVICE, "Disconnect", &[]);

        let outcome = if bus.property(BLUEZ, &path, DEVICE, "Connected").bool() {
            Request::Failed(path, Task::Disconnect)
        } else {
            Request::Idle
        };

        working.finish(outcome);
    });
}

// unpairs the device and drops it from the adapter, as if never paired
pub fn forget(adapter: &str, device: &str) {
    let adapter = adapter.to_owned();
    let path = device.to_owned();
    let Some(mut working) = ask(Request::Doing(path.clone(), Task::Forget)) else {
        return;
    };

    thread::spawn(move || {
        let bus = Bus::system();

        bus.call(
            BLUEZ,
            &adapter,
            ADAPTER,
            "RemoveDevice",
            &[Argument::Path(path.clone())],
        );

        // a device forgotten is gone, and has no address left to read
        let outcome = if bus.property(BLUEZ, &path, DEVICE, "Address") == Value::Nothing {
            Request::Idle
        } else {
            Request::Failed(path, Task::Forget)
        };

        working.finish(outcome);
    });
}

/*
 * stops the pairing asked from here, by Cancel on its prompt or the sub-surface closing: it ends
 * with nothing said of it failing
 */
pub fn cancel() {
    let pairing = match &*Request::read() {
        Request::Doing(path, Task::Pair) => Some(path.clone()),
        _ => None,
    };

    let Some(device) = pairing.or_else(|| Prompt::read().device().map(str::to_owned)) else {
        return;
    };

    abandon();
    agent::over(&device);

    thread::spawn(move || {
        Bus::system().call(BLUEZ, &device, DEVICE, "CancelPairing", &[]);
    });
}

/*
 * `request` asked, under way until the thread given `Working` ends. One at a time, so none while
 * another is: BlueZ's answers say nothing of which call they end, and a pairing's agent asks the
 * user about one device
 */
fn ask(request: Request) -> Option<Working> {
    let _asking = ASKING.locked();

    if Request::read().busy() {
        return None;
    }

    write(request);

    Some(Working { finished: false })
}

// what is under way says nothing more of itself, though it runs until it ends
fn abandon() {
    let _asking = ASKING.locked();

    if matches!(*Request::read(), Request::Doing(..)) {
        write(Request::Cancelling);
    }
}

fn write(request: Request) {
    if *Request::read() != request {
        *Request::write() = request;
    }
}

// has the scanner look again at whether to discover, starting it the first time
pub fn nudge() {
    let mut scanner = SCANNER.locked();

    let scanner = scanner.get_or_insert_with(|| {
        let (sender, nudged) = mpsc::channel();

        supervise::spawn("bluetooth scan", move || scan(&nudged));

        sender
    });

    let _ = scanner.send(());
}

/*
 * discovers on the adapter while the sub-surface shows and the adapter is on, and stops once it
 * does not; BlueZ stops it too when the adapter goes off. Closing the sub-surface cancels a pairing
 * still waiting on its prompt, since nothing could answer it. Runs for good, waking only while the
 * sub-surface shows
 */
fn scan(nudged: &Receiver<()>) {
    let bus = Bus::system();

    // the adapter this asked to discover
    let mut discovering: Option<String> = None;

    loop {
        let wanted = wanted();
        let adapter = Adapter::read().clone();
        let want = (wanted && adapter.radio == Radio::On).then_some(adapter.path);

        if discovering != want || (want.is_some() && !adapter.discovering) {
            if let Some(path) = discovering.take() {
                bus.call(BLUEZ, &path, ADAPTER, "StopDiscovery", &[]);
            }

            if let Some(path) = &want {
                bus.call(BLUEZ, path, ADAPTER, "StartDiscovery", &[]);
            }

            discovering = want;
        }

        if !wanted && Prompt::read().device().is_some() {
            cancel();
        }

        let next = if wanted {
            nudged.recv_timeout(TICK)
        } else {
            nudged.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };

        if next == Err(RecvTimeoutError::Disconnected) {
            return;
        }

        // a burst asks once
        nudged.try_iter().for_each(drop);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn upower_props(
        native_path: &str,
        serial: &str,
        power_supply: bool,
        is_present: bool,
        percentage: Option<f64>,
    ) -> Value {
        let mut map = BTreeMap::new();
        map.insert("NativePath".into(), Value::Text(native_path.into()));
        map.insert("Serial".into(), Value::Text(serial.into()));
        map.insert("PowerSupply".into(), Value::Bool(power_supply));
        map.insert("IsPresent".into(), Value::Bool(is_present));
        if let Some(percentage) = percentage {
            map.insert("Percentage".into(), Value::Number(percentage));
        }
        Value::Map(map)
    }

    #[test]
    fn normalizes_and_matches_mac_variants() {
        assert_eq!(normalize_mac("02:11:22:33:44:55").as_deref(), Some("021122334455"));
        assert_eq!(normalize_mac("02-11-22-33-44-55").as_deref(), Some("021122334455"));
        assert_eq!(normalize_mac("02_11_22_33_44_55").as_deref(), Some("021122334455"));
        assert_eq!(normalize_mac("not-a-mac"), None);

        assert!(text_contains_mac("hid-02:11:22:33:44:55-battery-144", "021122334455"));
        assert!(text_contains_mac("hid-02-11-22-33-44-55-battery", "021122334455"));
        assert!(!text_contains_mac("hid-a02:11:22:33:44:55-battery", "021122334455"));
        assert!(!text_contains_mac("hid-02:11:22:33:44:55b-battery", "021122334455"));
    }

    #[test]
    fn bluez_wins_and_upower_fills_missing_including_zero() {
        let apple_mouse = upower_battery_from_props(&upower_props(
            "hid-02:11:22:33:44:55-battery-144",
            "02:11:22:33:44:55",
            false,
            true,
            Some(7.0),
        ))
        .unwrap();
        let zero_battery = upower_battery_from_props(&upower_props(
            "hid-aa-bb-cc-dd-ee-ff-battery",
            "",
            false,
            true,
            Some(0.0),
        ))
        .unwrap();
        let batteries = vec![apple_mouse, zero_battery];

        // BlueZ org.bluez.Battery1 wins when present.
        assert_eq!(resolve_battery(Some(85), "02:11:22:33:44:55", &batteries), Some(85));
        // UPower fallback fills missing Battery1 percentage.
        assert_eq!(resolve_battery(None, "02:11:22:33:44:55", &batteries), Some(7));
        // 0% is a valid reading, not treated as absent.
        assert_eq!(resolve_battery(None, "AA:BB:CC:DD:EE:FF", &batteries), Some(0));
        // Unknown or disconnected devices without a UPower entry remain None.
        assert_eq!(resolve_battery(None, "11:22:33:44:55:66", &batteries), None);
    }

    #[test]
    fn filters_machine_power_supply_and_absent_or_invalid_entries() {
        assert_eq!(
            upower_battery_from_props(&upower_props("BAT1", "2588", true, true, Some(65.0))),
            None
        );
        assert_eq!(
            upower_battery_from_props(&upower_props(
                "hid-02:11:22:33:44:55-battery-144",
                "02:11:22:33:44:55",
                false,
                false,
                Some(7.0),
            )),
            None
        );
        assert_eq!(
            upower_battery_from_props(&upower_props(
                "hid-02:11:22:33:44:55-battery-144",
                "02:11:22:33:44:55",
                false,
                true,
                None,
            )),
            None
        );
    }

    #[test]
    fn upower_signal_filter_ignores_machine_power_supplies() {
        assert!(upower_object(
            "/org/freedesktop/UPower/devices/mouse_hid_02o3a11o3a22o3a33o3a44o3a55_battery_144"
        ));
        assert!(upower_concerns(
            "/org/freedesktop/UPower/devices/battery_hid_02o3a11o3a22o3a33o3a44o3a55_battery_144",
            UPOWER_DEVICE
        ));
        assert!(!upower_object("/org/freedesktop/UPower/devices/battery_BAT1"));
        assert!(!upower_object("/org/freedesktop/UPower/devices/line_power_ACAD"));
        assert!(!upower_object("/org/freedesktop/UPower/devices/DisplayDevice"));
    }
}
