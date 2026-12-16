//! Desk snapshots share the live worker's clock but never occupy an Island slot.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use kanade_runtime::service::Service;

use super::{REPOST, client_id, line, progress, without_format};

pub(super) const LIMIT: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeskWidget {
    pub text: String,
    pub value: String,
    pub progress: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetRequest {
    id: String,
    replacement: Option<(DeskWidget, Duration)>,
    create: bool,
}

impl WidgetRequest {
    pub(super) fn parse(args: &[&str]) -> Option<Self> {
        let [verb, id, fields @ ..] = args else {
            return None;
        };
        if !client_id(id) {
            return None;
        }
        let replacement = match (*verb, fields) {
            ("remove", []) => None,
            ("show" | "update", [ttl, text, rest @ ..]) if rest.len() <= 2 => {
                let seconds = ttl.parse::<u64>().ok()?;
                let text = line(&[&without_format(text)], 48);
                if !(1..=3600).contains(&seconds) || text.is_empty() {
                    return None;
                }
                let value = line(
                    &[&without_format(rest.first().copied().unwrap_or_default())],
                    24,
                );
                let progress = match rest.get(1) {
                    Some(amount) => Some(progress(amount)?),
                    None => None,
                };
                Some((
                    DeskWidget {
                        text,
                        value,
                        progress,
                    },
                    Duration::from_secs(seconds),
                ))
            }
            _ => return None,
        };
        Some(Self {
            id: (*id).to_owned(),
            replacement,
            create: *verb == "show",
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct Widgets {
    entries: BTreeMap<String, (DeskWidget, Instant)>,
    local: Vec<DeskWidget>,
    dirty: bool,
    next: Option<Instant>,
}

impl Widgets {
    pub(super) const fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            local: Vec::new(),
            dirty: false,
            next: None,
        }
    }

    pub(super) fn replace_local(&mut self, faces: Vec<DeskWidget>) {
        if self.local != faces {
            self.local = faces;
            self.dirty = true;
        }
    }

    fn expire(&mut self, now: Instant) {
        let count = self.entries.len();
        self.entries.retain(|_, (_, until)| *until > now);
        self.dirty |= self.entries.len() != count;
    }

    pub(super) fn apply(&mut self, request: WidgetRequest, now: Instant) -> Result<(), String> {
        self.expire(now);
        let WidgetRequest {
            id,
            replacement,
            create,
        } = request;
        if create {
            if self.entries.contains_key(&id) {
                return Err("widget already exists".into());
            }
            if self.entries.len() >= LIMIT {
                return Err("all Desk widget slots are in use".into());
            }
        } else if !self.entries.contains_key(&id) {
            return Err("unknown or expired Desk widget".into());
        }
        if let Some((face, ttl)) = replacement {
            self.entries.insert(id, (face, now + ttl));
        } else {
            self.entries.remove(&id);
        }
        self.dirty = true;
        Ok(())
    }

    fn flush(&mut self, now: Instant) -> (Option<Vec<DeskWidget>>, Option<Instant>) {
        self.expire(now);
        let expiry = self.entries.values().map(|(_, until)| *until).min();
        if !self.dirty {
            return (None, expiry);
        }
        if let Some(next) = self.next.filter(|next| *next > now) {
            return (None, Some(next));
        }
        self.next = Some(now + REPOST);
        self.dirty = false;
        (
            Some(
                self.entries
                    .values()
                    .map(|(face, _)| face)
                    .chain(&self.local)
                    .take(LIMIT)
                    .cloned()
                    .collect(),
            ),
            expiry,
        )
    }

    pub(super) fn publish(&mut self, now: Instant) -> Option<Instant> {
        let (snapshot, due) = self.flush(now);
        if let Some(faces) = snapshot {
            let changed = Snapshot::read().0 != faces;
            if changed {
                Snapshot::write().0 = faces;
            }
        }
        due
    }
}

struct Snapshot(Vec<DeskWidget>);

impl Service for Snapshot {
    fn new() -> Self {
        Self(Vec::new())
    }
}

pub fn desk_widgets() -> Vec<DeskWidget> {
    // Subscribe even while hidden so unlocking redraws the Desk.
    drop(crate::lock::Said::read());
    if crate::lock::holds() {
        return Vec::new();
    }
    Snapshot::read().0.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::live::Request;

    #[test]
    fn island_uses_live_validation_and_never_wraps_commands() {
        let parse =
            |args: &[&str]| Request::parse(&[&["plugin", "v1", "island"][..], args].concat());
        let start = ["start", "org.example", "Rendering"];
        assert_eq!(parse(&start), Request::parse(&start));
        assert!(parse(&["run", "job", "Job", "--", "true"]).is_none());
        assert!(parse(&["start", "notification.job", "Job"]).is_none());
        assert!(Request::parse(&["plugin", "v2", "island", "list"]).is_none());
    }

    #[test]
    fn only_bounded_plain_data_reaches_the_desk() {
        let long = "a".repeat(80);
        let Some(Request::Widget(request)) = Request::parse(&[
            "plugin",
            "v1",
            "widget",
            "show",
            "a",
            "60",
            "Hi\n\u{202e}there",
            &long,
            "0.4",
        ]) else {
            panic!("widget")
        };
        let (face, _) = request.replacement.unwrap();
        assert_eq!(face.text, "Hi there");
        assert_eq!(face.value.chars().count(), 24);
        assert_eq!(face.progress, Some(400));
        for fields in [
            ["a", "0", "Job", "0"],
            ["a", "3601", "Job", "0"],
            ["launcher.x", "1", "Job", "0"],
            ["a", "1", "\u{200b}", "0"],
            ["a", "1", "Job", "101"],
        ] {
            let [id, ttl, text, amount] = fields;
            assert!(WidgetRequest::parse(&["show", id, ttl, text, "", amount]).is_none());
        }
    }

    #[test]
    fn local_faces_fill_free_slots_without_a_timer() {
        let now = Instant::now();
        let mut widgets = Widgets::new();
        let face = DeskWidget {
            text: "local".into(),
            value: String::new(),
            progress: None,
        };
        widgets.replace_local(vec![face.clone(); LIMIT]);
        assert_eq!(widgets.flush(now), (Some(vec![face.clone(); LIMIT]), None));
        widgets
            .apply(
                WidgetRequest::parse(&["show", "a", "1", "client"]).unwrap(),
                now,
            )
            .unwrap();
        let faces = widgets.flush(now + REPOST).0.unwrap();
        assert_eq!(faces.len(), LIMIT);
        assert_eq!(faces[0].text, "client");
        assert_eq!(
            widgets.flush(now + Duration::from_secs(1)),
            (Some(vec![face; LIMIT]), None)
        );
    }

    #[test]
    fn refresh_coalesces_and_expired_entries_cannot_be_revived_by_update() {
        let now = Instant::now();
        let mut widgets = Widgets::new();
        let show = |id: &str| WidgetRequest::parse(&["show", id, "1", id]).unwrap();
        for id in ["a", "b", "c"] {
            widgets.apply(show(id), now).unwrap();
        }
        assert!(widgets.apply(show("d"), now).is_err());
        assert_eq!(widgets.flush(now).0.unwrap().len(), LIMIT);
        widgets
            .apply(WidgetRequest::parse(&["remove", "a"]).unwrap(), now)
            .unwrap();
        assert!(widgets.apply(show("b"), now).is_err());
        let update = WidgetRequest::parse(&["update", "b", "2", "new"]).unwrap();
        widgets.apply(update.clone(), now).unwrap();
        assert_eq!(widgets.flush(now), (None, Some(now + REPOST)));
        let faces = widgets.flush(now + REPOST).0.unwrap();
        assert_eq!(faces.len(), 2);
        assert_eq!(faces[0].text, "new");
        assert_eq!(
            widgets.flush(now + Duration::from_secs(1)).0.unwrap().len(),
            1
        );
        let later = now + Duration::from_secs(2);
        assert!(widgets.apply(update, later).is_err());
        assert_eq!(widgets.flush(later), (Some(vec![]), None));
    }
}
