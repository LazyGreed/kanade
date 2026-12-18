//! `pw-dump --monitor`, shared across `audio` and `privacy`:
//! it prints PipeWire's graph, then every object that changes, so a reader blocks on its output and
//! wakes only when the graph does. What an object means stays with the Module reading it.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use kanade_runtime::MutexExt;

use super::json::{self, Json};
use super::wake;
use crate::supervise;

// prints the PipeWire graph, and each change to it
pub const DUMP: &str = "pw-dump";

// what `wake::run` runs it with
pub const MONITOR: &[&str] = &["--monitor", "--no-colors"];

// sets one key of a metadata, like the defaults
pub const SET_METADATA: &str = "pw-metadata";

pub const NODE: &str = "PipeWire:Interface:Node";
pub const LINK: &str = "PipeWire:Interface:Link";
pub const METADATA: &str = "PipeWire:Interface:Metadata";

const TEXT_SHRINK_THRESHOLD: usize = 32 * 1024;
const TEXT_SHRINK_TARGET: usize = 16 * 1024;

fn clear_text(text: &mut String) {
    text.clear();
    if text.capacity() > TEXT_SHRINK_THRESHOLD {
        text.shrink_to(TEXT_SHRINK_TARGET);
    }
}

/*
 * hands `print` the objects of each print until the output ends, and says why it ended. Each print
 * is a JSON array whose closing bracket alone on a line ends it, the objects inside being indented
 */
pub fn prints(lines: impl BufRead, mut print: impl FnMut(&[Json])) -> io::Error {
    let mut text = String::new();

    for line in lines.lines() {
        let line = match line {
            Ok(line) => line,
            Err(error) => return error,
        };

        text.push_str(&line);
        text.push('\n');

        if line != "]" {
            continue;
        }

        // a print this reader cannot follow is skipped, the next one still counts
        let Some(objects) = json::parse(&text) else {
            eprintln!("kanade: skipped a pw-dump print that is not JSON");
            clear_text(&mut text);
            continue;
        };

        clear_text(&mut text);
        print(json::array(&objects).unwrap_or_default());
    }

    io::ErrorKind::UnexpectedEof.into()
}

const NODE_PROPS: &[&str] = &[
    "object.serial",
    "media.class",
    "node.virtual",
    "stream.capture.sink",
    "stream.monitor",
    "node.name",
    "node.description",
    "application.name",
    "media.name",
];

// Prunes a PipeWire object to the subset of fields read by `audio` and `privacy`,
// avoiding retaining full `pw-dump` JSON trees (Format/EnumFormat/Route/alsa.* etc.) in RAM.
fn compact(object: &Json) -> Json {
    let parsed = Object(object);
    let mut out = serde_json::Map::new();

    if let Some(id) = object.get("id") {
        out.insert("id".into(), id.clone());
    }

    if parsed.removed() {
        out.insert("info".into(), Json::Null);
        return Json::Object(out);
    }

    let Some(kind) = parsed.kind() else {
        return Json::Object(out);
    };
    out.insert("type".into(), Json::String(kind.into()));

    match kind {
        NODE => {
            if let Some(info) = parsed.info() {
                let mut compact_info = serde_json::Map::new();

                if let Some(props) = info.get("props").and_then(Json::as_object) {
                    let mut compact_props = serde_json::Map::new();
                    for &key in NODE_PROPS {
                        if let Some(value) = props.get(key) {
                            compact_props.insert(key.into(), value.clone());
                        }
                    }
                    if !compact_props.is_empty() {
                        compact_info.insert("props".into(), Json::Object(compact_props));
                    }
                }

                if let Some(prop_entry) = info
                    .get("params")
                    .and_then(|params| params.get("Props"))
                    .and_then(json::array)
                    .and_then(|entries| {
                        entries
                            .iter()
                            .find(|entry| entry.get("channelVolumes").is_some())
                    })
                {
                    let mut compact_entry = serde_json::Map::new();
                    if let Some(volumes) = prop_entry.get("channelVolumes") {
                        compact_entry.insert("channelVolumes".into(), volumes.clone());
                    }
                    if let Some(mute) = prop_entry.get("mute") {
                        compact_entry.insert("mute".into(), mute.clone());
                    }
                    let mut compact_params = serde_json::Map::new();
                    compact_params.insert(
                        "Props".into(),
                        Json::Array(vec![Json::Object(compact_entry)]),
                    );
                    compact_info.insert("params".into(), Json::Object(compact_params));
                }

                out.insert("info".into(), Json::Object(compact_info));
            }
        }
        LINK => {
            if let Some(info) = parsed.info() {
                let mut compact_info = serde_json::Map::new();
                for key in ["state", "output-node-id", "input-node-id"] {
                    if let Some(value) = info.get(key) {
                        compact_info.insert(key.into(), value.clone());
                    }
                }
                out.insert("info".into(), Json::Object(compact_info));
            }
        }
        METADATA => {
            if let Some(name) = object
                .get("props")
                .and_then(|props| props.get("metadata.name"))
            {
                let mut compact_props = serde_json::Map::new();
                compact_props.insert("metadata.name".into(), name.clone());
                out.insert("props".into(), Json::Object(compact_props));
            }

            if let Some(entries) = object.get("metadata").and_then(json::array) {
                let compact_entries: Vec<Json> = entries
                    .iter()
                    .filter_map(|entry| {
                        let subject = entry.get("subject")?.as_u64()?;
                        let key = entry.get("key")?.as_str()?;
                        let keep = (subject == 0
                            && matches!(key, "default.audio.sink" | "default.audio.source"))
                            || (subject != 0 && key == "target.object");
                        if !keep {
                            return None;
                        }
                        let mut item = serde_json::Map::new();
                        item.insert("subject".into(), Json::from(subject));
                        item.insert("key".into(), Json::String(key.into()));
                        if let Some(value) = entry.get("value") {
                            item.insert("value".into(), value.clone());
                        }
                        Some(Json::Object(item))
                    })
                    .collect();
                out.insert("metadata".into(), Json::Array(compact_entries));
            }
        }
        _ => {}
    }

    Json::Object(out)
}

// keeps only Node, Link, Metadata, and removal (`info: null` or missing) objects used by `audio` and `privacy`
pub fn relevant(object: &Json) -> bool {
    let parsed = Object(object);

    parsed.removed()
        || object.get("info").is_none()
        || matches!(parsed.kind(), Some(NODE | LINK | METADATA))
}

pub(super) enum BatchEvent {
    Objects(Arc<Vec<Json>>),
    Lost,
    Error(String),
}

struct Hub {
    started: bool,
    connected: bool,
    snapshot: Option<HashMap<u64, Json>>,
    partial_metadata: Option<HashSet<u64>>,
    error: Option<String>,
    subscribers: Vec<Sender<BatchEvent>>,
}

impl Hub {
    fn disconnect(&mut self) {
        self.clear_snapshot();
        if std::mem::take(&mut self.connected) {
            self.subscribers
                .retain(|send| send.send(BatchEvent::Lost).is_ok());
        }
    }

    fn clear_snapshot(&mut self) {
        self.snapshot = None;
        self.partial_metadata = None;
    }
}

static HUB: Mutex<Hub> = Mutex::new(Hub {
    started: false,
    connected: false,
    snapshot: None,
    partial_metadata: None,
    error: None,
    subscribers: Vec::new(),
});

pub(super) fn follow(mut handle: impl FnMut(Option<&[Json]>)) -> Option<String> {
    let recv = subscribe();

    while let Ok(event) = recv.recv() {
        match event {
            BatchEvent::Objects(objects) => handle(Some(&objects)),
            BatchEvent::Lost => handle(None),
            BatchEvent::Error(why) => return Some(why),
        }
    }

    None
}

fn subscribe() -> Receiver<BatchEvent> {
    let (send, recv) = mpsc::channel();

    let should_spawn = {
        let mut hub = HUB.locked();

        if let Some(error) = &hub.error {
            let _ = send.send(BatchEvent::Error(error.clone()));
            return recv;
        }

        if hub.connected
            && let Some(snapshot) = &hub.snapshot
            && !snapshot.is_empty()
        {
            let initial = initial_batch(snapshot, hub.partial_metadata.as_ref());
            let _ = send.send(BatchEvent::Objects(Arc::new(initial)));
        }

        hub.subscribers.push(send);
        let should_spawn = !hub.started;
        if should_spawn {
            hub.started = true;
        }
        should_spawn
    };

    if should_spawn {
        supervise::spawn_once("pipewire", run);
    }

    recv
}

// wake::run catches panics inside the reader and retries it in place.
// Consumers must discard the previous graph even on that path.
struct MonitorRun;

impl Drop for MonitorRun {
    fn drop(&mut self) {
        HUB.locked().disconnect();
    }
}

fn run() {
    HUB.locked().disconnect();
    let stop = wake::Stop::default();

    let error = wake::run(DUMP, MONITOR, &stop, |output| {
        {
            let mut hub = HUB.locked();
            hub.connected = true;
            hub.clear_snapshot();
        }

        let _run = MonitorRun;
        prints(output, |objects| {
            let filtered: Vec<Json> = objects
                .iter()
                .filter(|object| relevant(object))
                .map(compact)
                .collect();

            if filtered.is_empty() {
                return;
            }

            let batch = Arc::new(filtered);
            let mut hub = HUB.locked();
            let Hub {
                snapshot,
                partial_metadata,
                subscribers,
                ..
            } = &mut *hub;
            let snapshot = snapshot.get_or_insert_with(HashMap::new);
            let partial_metadata = partial_metadata.get_or_insert_with(HashSet::new);
            update_snapshot(snapshot, partial_metadata, &batch);
            subscribers.retain(|send| send.send(BatchEvent::Objects(Arc::clone(&batch))).is_ok());
        })
    });

    let Some(error) = error else { return };
    let why = error.to_string();

    let mut hub = HUB.locked();
    hub.connected = false;
    hub.clear_snapshot();
    hub.error = Some(why.clone());
    hub.subscribers
        .retain(|send| send.send(BatchEvent::Error(why.clone())).is_ok());
}

fn initial_batch(
    snapshot: &HashMap<u64, Json>,
    partial_metadata: Option<&HashSet<u64>>,
) -> Vec<Json> {
    let mut initial = Vec::with_capacity(snapshot.len() + partial_metadata.map_or(0, HashSet::len));

    for (&id, object) in snapshot {
        initial.push(object.clone());
        if partial_metadata.is_some_and(|partial| partial.contains(&id)) {
            initial.push(object.clone());
        }
    }

    initial
}

fn update_snapshot(
    snapshot: &mut HashMap<u64, Json>,
    partial_metadata: &mut HashSet<u64>,
    objects: &[Json],
) {
    for object in objects {
        let parsed = Object(object);
        let Some(id) = parsed.id() else {
            continue;
        };

        if parsed.removed() || (object.get("info").is_none() && parsed.kind() != Some(METADATA)) {
            snapshot.remove(&id);
            partial_metadata.remove(&id);
        } else if matches!(parsed.kind(), Some(NODE | LINK | METADATA)) {
            if parsed.kind() == Some(METADATA) && snapshot.contains_key(&id) {
                partial_metadata.insert(id);
            }
            snapshot.insert(id, compact(object));
        }
    }
}

// an object as pw-dump prints it
pub struct Object<'a>(pub &'a Json);

impl Object<'_> {
    // ids are unique across types
    pub fn id(&self) -> Option<u64> {
        self.0.get("id").and_then(Json::as_u64)
    }

    // removed objects print only their id and a null info, naming no type
    pub fn removed(&self) -> bool {
        self.0.get("info") == Some(&Json::Null)
    }

    pub fn kind(&self) -> Option<&str> {
        self.0.get("type").and_then(Json::as_str)
    }

    pub fn info(&self) -> Option<&Json> {
        self.0.get("info").filter(|info| **info != Json::Null)
    }

    // a text property of a node
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.info()?.get("props")?.get(key)?.as_str()
    }

    // the serial PipeWire gives the object, which unlike its id it never gives another; printed as
    // a number, or as text by older pw-dump
    pub fn serial(&self) -> Option<u64> {
        let serial = self.info()?.get("props")?.get("object.serial")?;

        serial.as_u64().or_else(|| serial.as_str()?.parse().ok())
    }

    // a property of a node that is true, not false or missing
    pub fn flag(&self, key: &str) -> bool {
        let flag = || self.info()?.get("props")?.get(key)?.as_bool();

        flag() == Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(text: &str) -> (Vec<Vec<u64>>, io::ErrorKind) {
        let mut prints = Vec::new();

        let lost = super::prints(text.as_bytes(), |objects| {
            prints.push(
                objects
                    .iter()
                    .filter_map(|object| Object(object).id())
                    .collect(),
            )
        });

        (prints, lost.kind())
    }

    #[test]
    fn a_lost_monitor_discards_the_graph_and_notifies_once() {
        let (send, recv) = mpsc::channel();
        let mut hub = Hub {
            started: true,
            connected: true,
            snapshot: Some(HashMap::new()),
            partial_metadata: Some(HashSet::from([7])),
            error: None,
            subscribers: vec![send],
        };
        hub.disconnect();
        hub.disconnect();
        assert!(hub.snapshot.is_none() && hub.partial_metadata.is_none());
        assert!(matches!(recv.try_recv(), Ok(BatchEvent::Lost)));
        assert!(recv.try_recv().is_err());
    }

    #[test]
    fn each_print_ends_at_its_closing_bracket() {
        let text = "[\n  {\n    \"id\": 1\n  },\n  {\n    \"id\": 2\n  }\n]\n[\n  {\n    \"id\": 3\n  }\n]\n";

        assert_eq!(
            ids(text),
            (vec![vec![1, 2], vec![3]], io::ErrorKind::UnexpectedEof)
        );
    }

    #[test]
    fn a_print_that_is_not_json_is_skipped() {
        let text = "[\n  {\n]\n[\n  {\n    \"id\": 3\n  }\n]\n";

        assert_eq!(ids(text).0, vec![vec![3]]);
    }

    #[test]
    fn only_a_null_info_is_a_removal() {
        let removed = json::parse(r#"{"id": 4, "info": null}"#).unwrap();
        let metadata = json::parse(r#"{"id": 4, "type": "x", "metadata": []}"#).unwrap();

        assert!(Object(&removed).removed());
        assert!(!Object(&metadata).removed());
    }

    #[test]
    fn filters_to_nodes_links_metadata_and_removals() {
        let node =
            json::parse(r#"{"id": 1, "type": "PipeWire:Interface:Node", "info": {}}"#).unwrap();
        let link =
            json::parse(r#"{"id": 2, "type": "PipeWire:Interface:Link", "info": {}}"#).unwrap();
        let metadata =
            json::parse(r#"{"id": 3, "type": "PipeWire:Interface:Metadata", "metadata": []}"#)
                .unwrap();
        let port =
            json::parse(r#"{"id": 4, "type": "PipeWire:Interface:Port", "info": {}}"#).unwrap();
        let device =
            json::parse(r#"{"id": 5, "type": "PipeWire:Interface:Device", "info": {}}"#).unwrap();
        let removed = json::parse(r#"{"id": 1, "info": null}"#).unwrap();
        let missing_info = json::parse(r#"{"id": 2}"#).unwrap();

        assert!(relevant(&node));
        assert!(relevant(&link));
        assert!(relevant(&metadata));
        assert!(!relevant(&port));
        assert!(!relevant(&device));
        assert!(relevant(&removed));
        assert!(relevant(&missing_info));

        let mut snapshot = HashMap::new();
        let mut partial_metadata = HashSet::new();
        update_snapshot(
            &mut snapshot,
            &mut partial_metadata,
            &[node, link, metadata, port, device],
        );
        assert_eq!(snapshot.len(), 3);
        assert!(snapshot.contains_key(&1));
        assert!(snapshot.contains_key(&2));
        assert!(snapshot.contains_key(&3));
        assert!(partial_metadata.is_empty());

        update_snapshot(
            &mut snapshot,
            &mut partial_metadata,
            &[removed, missing_info],
        );
        assert_eq!(snapshot.len(), 1);
        assert!(snapshot.contains_key(&3));
    }

    #[test]
    fn partial_metadata_delta_replays_twice_so_audio_rereads_defaults() {
        let initial_metadata = json::parse(
            r#"{"id": 3, "type": "PipeWire:Interface:Metadata", "props": {"metadata.name": "default"}, "metadata": [{"subject": 0, "key": "default.audio.sink", "value": {"name": "a"}}, {"subject": 0, "key": "default.audio.source", "value": {"name": "b"}}]}"#,
        )
        .unwrap();
        let delta_metadata = json::parse(
            r#"{"id": 3, "type": "PipeWire:Interface:Metadata", "props": {"metadata.name": "default"}, "metadata": [{"subject": 0, "key": "default.audio.sink", "value": {"name": "c"}}]}"#,
        )
        .unwrap();
        let removed_metadata = json::parse(r#"{"id": 3, "info": null}"#).unwrap();

        let mut snapshot = HashMap::new();
        let mut partial_metadata = HashSet::new();

        update_snapshot(&mut snapshot, &mut partial_metadata, &[initial_metadata]);
        assert!(!partial_metadata.contains(&3));
        assert_eq!(initial_batch(&snapshot, Some(&partial_metadata)).len(), 1);

        update_snapshot(&mut snapshot, &mut partial_metadata, &[delta_metadata]);
        assert!(partial_metadata.contains(&3));
        let replayed = initial_batch(&snapshot, Some(&partial_metadata));
        assert_eq!(
            replayed
                .iter()
                .filter(|object| Object(object).id() == Some(3))
                .count(),
            2
        );

        update_snapshot(&mut snapshot, &mut partial_metadata, &[removed_metadata]);
        assert!(!partial_metadata.contains(&3));
        assert!(initial_batch(&snapshot, Some(&partial_metadata)).is_empty());
    }

    #[test]
    fn snapshot_prunes_unused_node_link_and_metadata_fields() {
        let raw_node = json::parse(
            r#"{
                "id": 10,
                "type": "PipeWire:Interface:Node",
                "version": 3,
                "permissions": ["r", "w", "x"],
                "info": {
                    "max-input-ports": 2,
                    "state": "running",
                    "props": {
                        "object.serial": 1010,
                        "media.class": "Audio/Sink",
                        "node.name": "alsa_output.pci",
                        "node.description": "Speakers",
                        "application.name": "Firefox",
                        "media.name": "Music",
                        "stream.monitor": false,
                        "alsa.card_name": "Huge Unused Vendor String",
                        "api.alsa.pcm.stream": "playback"
                    },
                    "params": {
                        "EnumFormat": [{"mediaType": "audio", "rates": [44100, 48000, 96000]}],
                        "Props": [
                            {"volume": 1.0},
                            {"channelVolumes": [0.5, 0.5], "mute": true, "softMute": false}
                        ]
                    }
                }
            }"#,
        )
        .unwrap();
        let raw_link = json::parse(
            r#"{
                "id": 20,
                "type": "PipeWire:Interface:Link",
                "info": {
                    "state": "active",
                    "output-node-id": 5,
                    "input-node-id": 6,
                    "output-port-id": 50,
                    "input-port-id": 60,
                    "format": {"mediaType": "audio"}
                }
            }"#,
        )
        .unwrap();
        let raw_meta = json::parse(
            r#"{
                "id": 30,
                "type": "PipeWire:Interface:Metadata",
                "props": {"metadata.name": "default", "module.id": 4},
                "metadata": [
                    {"subject": 0, "key": "default.audio.sink", "type": "Spa:String:JSON", "value": {"name": "sink1"}},
                    {"subject": 0, "key": "unrelated.key", "value": "drop-me"},
                    {"subject": 42, "key": "target.object", "value": "1010"},
                    {"subject": 42, "key": "other.prop", "value": "drop-me-too"}
                ]
            }"#,
        )
        .unwrap();

        let mut snapshot = HashMap::new();
        let mut partial_metadata = HashSet::new();
        update_snapshot(
            &mut snapshot,
            &mut partial_metadata,
            &[raw_node, raw_link, raw_meta],
        );

        let node = snapshot.get(&10).unwrap();
        let parsed = Object(node);
        assert_eq!(parsed.id(), Some(10));
        assert_eq!(parsed.serial(), Some(1010));
        assert_eq!(parsed.prop("media.class"), Some("Audio/Sink"));
        assert_eq!(parsed.prop("node.description"), Some("Speakers"));
        assert!(parsed.prop("alsa.card_name").is_none());
        let info = parsed.info().unwrap();
        assert!(info.get("max-input-ports").is_none());
        assert!(info.get("params").unwrap().get("EnumFormat").is_none());
        let props_param = info
            .get("params")
            .unwrap()
            .get("Props")
            .and_then(json::array)
            .unwrap();
        assert_eq!(props_param.len(), 1);
        assert!(props_param[0].get("channelVolumes").is_some());
        assert_eq!(
            props_param[0].get("mute").and_then(Json::as_bool),
            Some(true)
        );
        assert!(props_param[0].get("softMute").is_none());

        let link = snapshot.get(&20).unwrap();
        let parsed_link = Object(link);
        let link_info = parsed_link.info().unwrap();
        assert_eq!(
            link_info.get("state").and_then(Json::as_str),
            Some("active")
        );
        assert_eq!(
            link_info.get("output-node-id").and_then(Json::as_u64),
            Some(5)
        );
        assert_eq!(
            link_info.get("input-node-id").and_then(Json::as_u64),
            Some(6)
        );
        assert!(link_info.get("output-port-id").is_none());
        assert!(link_info.get("format").is_none());

        let meta = snapshot.get(&30).unwrap();
        assert_eq!(
            meta.get("props")
                .and_then(|p| p.get("metadata.name"))
                .and_then(Json::as_str),
            Some("default")
        );
        assert!(meta.get("props").unwrap().get("module.id").is_none());
        let entries = meta.get("metadata").and_then(json::array).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries[0].get("key").and_then(Json::as_str),
            Some("default.audio.sink")
        );
        assert_eq!(
            entries[1].get("key").and_then(Json::as_str),
            Some("target.object")
        );
    }
}
