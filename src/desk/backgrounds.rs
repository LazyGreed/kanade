//! Per-output contrast plate preferences. Keep disk I/O off the draw thread.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::sync::Mutex;
use std::thread;

use kanade_runtime::MutexExt;
use kanade_runtime::service::Service;

use crate::atomic::{self, Mode};
use crate::config;

#[derive(Default)]
pub(super) struct Backgrounds {
    transparent: BTreeMap<String, BTreeSet<String>>,
}

impl Service for Backgrounds {
    const LISTENS: bool = true;

    fn new() -> Self {
        Self::default()
    }

    fn listen() {
        refresh(None);
    }
}

impl Backgrounds {
    pub(super) fn visible(&self, monitor: &str, face: &str) -> bool {
        !self
            .transparent
            .get(monitor)
            .is_some_and(|names| names.contains(face))
    }

    fn toggle(&mut self, monitor: String, face: &str) {
        let names = self.transparent.entry(monitor).or_default();
        if !names.remove(face) {
            names.insert(face.to_owned());
        }
    }

    fn parse(bytes: &[u8]) -> io::Result<Self> {
        Ok(Self {
            transparent: serde_json::from_slice(bytes)?,
        })
    }

    fn bytes(&self) -> io::Result<Vec<u8>> {
        Ok(serde_json::to_vec(&self.transparent)?)
    }
}

pub(super) fn toggle(monitor: String, face: &'static str) {
    thread::spawn(move || refresh(Some((monitor, face))));
}

fn refresh(change: Option<(String, &str)>) {
    // Serialize startup with clicks from every output. Publish only committed snapshots.
    static FILE: Mutex<()> = Mutex::new(());
    let _guard = FILE.locked();
    let home = std::env::var("HOME").ok();
    let Some(dir) = config::base("XDG_STATE_HOME", ".local/state", home.as_deref()) else {
        return;
    };
    let path = dir.join("kanade/desk-backgrounds.json");
    let update = || -> io::Result<Backgrounds> {
        let mut backgrounds = match fs::read(&path) {
            Ok(bytes) => Backgrounds::parse(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Backgrounds::default(),
            Err(error) => return Err(error),
        };
        if let Some((monitor, face)) = change {
            backgrounds.toggle(monitor, face);
            atomic::write(&path, &backgrounds.bytes()?, Mode::Private)?;
        }
        Ok(backgrounds)
    };
    match update() {
        Ok(backgrounds) => *Backgrounds::write() = backgrounds,
        Err(error) => eprintln!(
            "kanade: cannot update Desk backgrounds {}: {error}",
            path.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_faces_round_trip_on_their_own_output() {
        let mut state = Backgrounds::default();
        state.toggle("DP-1".into(), "notes");
        let mut restored = Backgrounds::parse(&state.bytes().unwrap()).unwrap();
        assert!(!restored.visible("DP-1", "notes"));
        assert!(restored.visible("DP-1", "clock"));
        assert!(restored.visible("DP-2", "notes"));
        restored.toggle("DP-1".into(), "notes");
        assert!(restored.visible("DP-1", "notes"));
        assert!(Backgrounds::parse(b"{").is_err());
    }
}
