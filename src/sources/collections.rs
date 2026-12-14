//! Independent wallpaper deadlines. Service watchers only wake the worker, never scan folders.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use kanade_runtime::{
    Monitors,
    service::{self, Service},
};
use serde::Deserialize;

use super::wallpaper::{self, Output, Request};
use crate::{config, lock, modules, supervise};

const MAX_BYTES: u64 = 64 * 1024;
const MAX_ENTRIES: usize = 4096;
const REFRESH: Duration = Duration::from_secs(30);
// Give awww time to discover a newly connected output and restore its cache.
const SETTLE: Duration = Duration::from_secs(5);

static WAKE: OnceLock<mpsc::SyncSender<()>> = OnceLock::new();

pub fn start() {
    if modules::on("wallpaper") {
        service::watch::<config::Reloads>(wake);
        service::watch::<Monitors>(wake);
        wake();
    }
}

fn wake() {
    if WAKE.get().is_none() && config::get().wallpaper_collections.is_none() {
        return;
    }
    let sender = WAKE.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel(1);
        supervise::spawn("collections", move || follow(&receiver));
        sender
    });
    let _ = sender.try_send(());
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    outputs: BTreeMap<String, Collection>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Collection {
    interval_seconds: u64,
    folder: Option<PathBuf>,
    files: Option<Vec<PathBuf>>,
}

fn load(path: &Path) -> io::Result<Manifest> {
    if !path.is_absolute() {
        return Err(io::Error::other("expected an absolute manifest path"));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text)?;
    parse(&text, path.parent().unwrap_or(Path::new("/")))
}

fn parse(text: &str, base: &Path) -> io::Result<Manifest> {
    if text.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("manifest exceeds 64 KiB"));
    }
    let mut manifest: Manifest =
        toml::from_str(text).map_err(|e| io::Error::other(e.message().to_owned()))?;
    if manifest.outputs.len() > 16 {
        return Err(io::Error::other("expected at most 16 outputs"));
    }
    for (name, collection) in &mut manifest.outputs {
        if !matches!(
            Request::parse(&["shuffle", "--output", name]),
            Some(Request::Shuffle(Some(Output::Named(_))))
        ) {
            return Err(io::Error::other(format!("invalid output {name:?}")));
        }
        if !(10..=86400).contains(&collection.interval_seconds) {
            return Err(io::Error::other(format!(
                "{name}: interval_seconds must be 10..86400"
            )));
        }
        let paths = match (&mut collection.folder, &mut collection.files) {
            (Some(folder), None) => std::slice::from_mut(folder),
            (None, Some(files)) if (1..=512).contains(&files.len()) => files.as_mut_slice(),
            _ => {
                return Err(io::Error::other(format!(
                    "{name}: specify one folder or 1..512 files"
                )));
            }
        };
        for path in paths {
            if path.as_os_str().is_empty() {
                return Err(io::Error::other(format!("{name}: empty path")));
            }
            *path = base.join(&*path);
        }
    }
    Ok(manifest)
}

impl Collection {
    fn images(&self) -> Vec<PathBuf> {
        let mut paths = if let Some(folder) = &self.folder {
            let Ok(entries) = fs::read_dir(folder) else {
                return Vec::new();
            };
            let mut paths: Vec<_> = entries
                .take(MAX_ENTRIES)
                .flatten()
                .map(|entry| entry.path())
                .collect();
            paths.sort();
            paths
        } else {
            self.files.clone().unwrap_or_default()
        };
        let mut seen = HashSet::new();
        paths.retain(|path| {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                return false;
            };
            let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
                return false;
            };
            !name.starts_with('.')
                && matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "svg" | "tif" | "tiff"
                )
                && path.is_file()
                && seen.insert(path.clone())
        });
        paths
    }
}

struct Rotation {
    collection: Collection,
    due: Instant,
    last: Option<PathBuf>,
    failed: bool,
    pending: Option<mpsc::Receiver<bool>>,
}

impl Rotation {
    fn ready(&mut self, now: Instant) -> bool {
        if now < self.due {
            return false;
        }
        self.due = now + Duration::from_secs(self.collection.interval_seconds);
        // A slow daemon must not accumulate queued changes at every tick.
        if let Some(done) = &self.pending {
            match done.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return false,
                result => self.failed = !matches!(result, Ok(true)),
            }
            self.pending = None;
        }
        true
    }
}

fn reconcile(
    active: &mut BTreeMap<String, Rotation>,
    manifest: Manifest,
    online: &[String],
    now: Instant,
) {
    active.retain(|name, rotation| {
        online.contains(name) && manifest.outputs.get(name) == Some(&rotation.collection)
    });
    for (name, collection) in manifest.outputs {
        if online.contains(&name) {
            active.entry(name).or_insert(Rotation {
                collection,
                due: now + SETTLE,
                last: None,
                failed: false,
                pending: None,
            });
        }
    }
}

fn choose(
    paths: &[PathBuf],
    last: Option<&Path>,
    current: Option<&Path>,
    occupied: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    let start = paths
        .iter()
        .position(|p| Some(p.as_path()) == last.or(current))
        .map_or(0, |i| i + 1);
    let mut choices = paths
        .iter()
        .cycle()
        .skip(start)
        .take(paths.len())
        .filter(|p| Some(p.as_path()) != current);
    choices
        .clone()
        .find(|p| !occupied.contains(*p))
        .or_else(|| choices.next())
        .cloned()
}

fn follow(wake: &mpsc::Receiver<()>) {
    let mut active = BTreeMap::new();
    let mut error = None;
    loop {
        let config = config::get();
        let Some(path) = config.wallpaper_collections.as_deref() else {
            active.clear();
            error = None;
            let _ = wake.recv();
            continue;
        };
        let manifest = match load(Path::new(path)) {
            Ok(manifest) => manifest,
            Err(why) => {
                let message = format!("{path}: {why}");
                if error.as_ref() != Some(&message) {
                    eprintln!("kanade: wallpaper collections: {message}");
                    error = Some(message);
                }
                active.clear();
                let _ = wake.recv_timeout(REFRESH);
                continue;
            }
        };
        error = None;
        let online: Vec<_> = Monitors::read()
            .all()
            .iter()
            .map(|m| m.name.clone())
            .collect();
        let now = Instant::now();
        reconcile(&mut active, manifest, &online, now);
        if lock::holds() {
            let _ = wake.recv_timeout(SETTLE);
            continue;
        }
        let mut occupied: HashSet<_> = wallpaper::showing_on(&Output::All).into_iter().collect();
        for (name, rotation) in &mut active {
            if !rotation.ready(now) {
                continue;
            }
            let output = Output::Named(name.clone());
            let images = rotation.collection.images();
            let showing = wallpaper::showing_on(&output);
            let last = rotation.last.as_deref();
            // Advance past a failed decode, but allow a failed singleton to retry.
            let current = showing
                .first()
                .map(PathBuf::as_path)
                .or(if rotation.failed { None } else { last });
            let Some(next) = choose(&images, last, current, &occupied) else {
                continue;
            };
            if lock::holds()
                || config::get().wallpaper_collections != config.wallpaper_collections
                || !Monitors::read().all().iter().any(|m| m.name == *name)
            {
                break;
            }
            let (sender, done) = mpsc::channel();
            let finished: wallpaper::Done = Box::new(move |result| {
                let _ = sender.send(result.is_ok());
            });
            if let Err(why) = wallpaper::set(next.clone(), output, None, Some(finished)) {
                eprintln!("kanade: wallpaper collection {name}: {why}");
            } else {
                rotation.pending = Some(done);
                occupied.insert(next.clone());
                rotation.last = Some(next);
            }
        }
        let wait = active
            .values()
            .map(|r| r.due.saturating_duration_since(Instant::now()))
            .min()
            .unwrap_or(REFRESH);
        let _ = wake.recv_timeout(wait.min(REFRESH));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
        [outputs.eDP-1]
        interval_seconds = 10
        folder = "photos"
        [outputs.DP-1]
        interval_seconds = 60
        files = ["a.png", "/b.jpg"]
    "#;

    #[test]
    fn deadlines_survive_unrelated_reloads_but_reconnects_start_fresh() {
        let read = || parse(EXAMPLE, Path::new("/base")).unwrap();
        let manifest = read();
        assert_eq!(
            manifest.outputs["eDP-1"].folder.as_deref(),
            Some(Path::new("/base/photos"))
        );
        assert_eq!(
            manifest.outputs["DP-1"].files.as_ref().unwrap(),
            &[PathBuf::from("/base/a.png"), PathBuf::from("/b.jpg")]
        );
        let mut active = BTreeMap::new();
        let online = [String::from("eDP-1"), String::from("DP-1")];
        let now = Instant::now();
        reconcile(&mut active, manifest, &online, now);
        let first = now + SETTLE;
        for rotation in active.values_mut() {
            assert!(!rotation.ready(now));
            assert!(rotation.ready(first));
        }
        reconcile(&mut active, read(), &online, first);
        assert_eq!(active["eDP-1"].due, first + Duration::from_secs(10));
        assert_eq!(active["DP-1"].due, first + Duration::from_secs(60));
        reconcile(&mut active, read(), &online[..1], first);
        assert!(!active.contains_key("DP-1"));
        reconcile(&mut active, read(), &online, first);
        assert_eq!(active["DP-1"].due, first + SETTLE);
    }

    #[test]
    fn waits_for_a_slow_set_and_recovers_after_failure() {
        let now = Instant::now();
        let mut active = BTreeMap::new();
        reconcile(
            &mut active,
            parse(EXAMPLE, Path::new("/")).unwrap(),
            &[String::from("eDP-1")],
            now,
        );
        let rotation = active.get_mut("eDP-1").unwrap();
        let (sender, receiver) = mpsc::channel();
        rotation.pending = Some(receiver);
        assert!(!rotation.ready(now + SETTLE));
        sender.send(false).unwrap();
        assert!(rotation.ready(now + SETTLE + Duration::from_secs(10)));
        assert!(rotation.failed);
    }

    #[test]
    fn refuses_ambiguous_unbounded_and_all_output_requests() {
        for bad in [
            EXAMPLE.replace("eDP-1", "all"),
            EXAMPLE.replace("10", "9"),
            EXAMPLE.replace("60", "86401"),
            format!("{EXAMPLE}folder = 'also'"),
            format!("{EXAMPLE}{}", " ".repeat(MAX_BYTES as usize)),
        ] {
            assert!(parse(&bad, Path::new("/")).is_err());
        }
    }

    #[test]
    fn wraps_avoids_other_screens_and_never_reapplies_the_current_image() {
        let paths = ["a", "b", "c"].map(PathBuf::from);
        let occupied = HashSet::from([paths[1].clone()]);
        assert_eq!(
            choose(&paths, None, Some(&paths[0]), &occupied),
            Some(paths[2].clone())
        );
        assert_eq!(
            choose(&paths, Some(&paths[2]), None, &occupied),
            Some(paths[0].clone())
        );
        assert_eq!(choose(&paths[..1], None, Some(&paths[0]), &occupied), None);
        assert_eq!(choose(&[], None, None, &occupied), None);
    }
}
