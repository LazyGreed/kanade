//! Local Desk faces. Only a complete, bounded directory scan replaces the snapshot.
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Once;

use inotify::{EventMask, Inotify, WatchMask};
use kanade_runtime::MutexExt;
use rustix::fs::OFlags;
use serde::Deserialize;

use super::{BOARD, CHANGED, DeskWidget, line, plugins::LIMIT, without_format};

const BYTES: u64 = 8192;
const ENTRIES: usize = 64;
type Faces = BTreeMap<PathBuf, DeskWidget>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u8,
    text: String,
    #[serde(default)]
    value: String,
    percent: Option<u8>,
}

fn parse(source: &str) -> Option<DeskWidget> {
    let doc: Document = toml::from_str(source).ok()?;
    let text = line(&[&without_format(&doc.text)], 48);
    if doc.version != 1 || text.is_empty() || doc.percent.is_some_and(|p| p > 100) {
        return None;
    }
    Some(DeskWidget {
        text,
        value: line(&[&without_format(&doc.value)], 24),
        progress: doc.percent.map(|p| u16::from(p) * 10),
    })
}

fn read(path: &Path) -> Option<DeskWidget> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > BYTES {
        return None;
    }
    let mut source = String::new();
    file.take(BYTES + 1).read_to_string(&mut source).ok()?;
    if source.len() as u64 > BYTES {
        return None;
    }
    parse(&source)
}

fn scan(dir: &Path, previous: &Faces) -> io::Result<Faces> {
    // Pin the directory while opening children so a rename cannot redirect a scan.
    let root: File = OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::DIRECTORY).bits() as i32)
        .open(dir)?;
    let mut next = Faces::new();
    let mut files = 0;
    for (index, entry) in fs::read_dir(format!("/proc/self/fd/{}", root.as_raw_fd()))?.enumerate() {
        if index >= ENTRIES {
            return Err(io::Error::other("too many directory entries"));
        }
        let entry = entry?;
        let name = PathBuf::from(entry.file_name());
        if name.extension().is_none_or(|ext| ext != "toml")
            || name.as_os_str().as_encoded_bytes().starts_with(b".")
        {
            continue;
        }
        files += 1;
        if files > LIMIT {
            return Err(io::Error::other("too many widget files"));
        }
        let replacement = if entry.file_type()?.is_file() {
            read(&entry.path())
        } else {
            None
        };
        if let Some(face) = replacement.or_else(|| previous.get(&name).cloned()) {
            next.insert(name, face);
        }
    }
    Ok(next)
}

fn publish(faces: &Faces) {
    BOARD
        .locked()
        .widgets
        .replace_local(faces.values().cloned().collect());
    CHANGED.notify_one();
}

fn watch(dir: &Path) -> io::Result<()> {
    let mut watcher = Inotify::init()?;
    watcher.watches().add(
        dir,
        WatchMask::ONLYDIR
            | WatchMask::DONT_FOLLOW
            | WatchMask::CLOSE_WRITE
            | WatchMask::MOVED_TO
            | WatchMask::MOVED_FROM
            | WatchMask::DELETE
            | WatchMask::MOVE_SELF
            | WatchMask::DELETE_SELF,
    )?;
    let mut faces = Faces::new();
    let mut buffer = [0; 8192];
    loop {
        if let Ok(next) = scan(dir, &faces)
            && next != faces
        {
            faces = next;
            publish(&faces);
        }
        let mut events = match watcher.read_events_blocking(&mut buffer) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            other => other?,
        };
        if events.any(|e| {
            e.mask
                .intersects(EventMask::IGNORED | EventMask::MOVE_SELF | EventMask::DELETE_SELF)
        }) {
            publish(&Faces::new());
            return Ok(());
        }
    }
}

pub(super) fn start() {
    static START: Once = Once::new();
    START.call_once(|| {
        if !crate::modules::on("desk") {
            return;
        }
        let home = std::env::var("HOME").ok();
        let Some(base) = crate::config::base("XDG_CONFIG_HOME", ".config", home.as_deref()) else {
            return;
        };
        let dir = base.join("kanade/widgets");
        if dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            crate::supervise::spawn_once("widgets", move || {
                if let Err(error) = watch(&dir) {
                    eprintln!("kanade: widget watch stopped: {error}");
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const EXAMPLE: &str = include_str!("../../../examples/widgets/storage.toml");

    #[test]
    fn only_versioned_plain_data_is_allowed() {
        assert_eq!(parse(EXAMPLE).unwrap().progress, Some(420));
        for bad in [
            "version=2\ntext='x'",
            "version=1\ntext=' '",
            "version=1\ntext='x'\npercent=101",
            "version=1\ntext='x'\ncommand='true'",
        ] {
            assert!(parse(bad).is_none());
        }
    }

    #[test]
    fn scan_retains_bad_edits_and_accepts_atomic_replacements_and_deletion() {
        let dir = std::env::temp_dir().join(format!(
            "kanade-widgets-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("one.toml");
        fs::write(&file, EXAMPLE).unwrap();
        let old = scan(&dir, &Faces::new()).unwrap();
        assert_eq!(old.len(), 1);
        fs::write(&file, "version =").unwrap();
        assert_eq!(scan(&dir, &old).unwrap(), old);
        fs::write(&file, "x".repeat(BYTES as usize + 1)).unwrap();
        assert_eq!(scan(&dir, &old).unwrap(), old);
        fs::write(dir.join("tmp"), "version=1\ntext='new'").unwrap();
        fs::rename(dir.join("tmp"), &file).unwrap();
        let new = scan(&dir, &old).unwrap();
        assert_eq!(new[Path::new("one.toml")].text, "new");
        fs::remove_file(&file).unwrap();
        assert!(scan(&dir, &new).unwrap().is_empty());
        fs::write(dir.join("target"), EXAMPLE).unwrap();
        std::os::unix::fs::symlink(dir.join("target"), &file).unwrap();
        assert!(scan(&dir, &Faces::new()).unwrap().is_empty());
        assert_eq!(scan(&dir, &new).unwrap(), new);
        for i in 0..LIMIT {
            fs::write(dir.join(format!("{i}.toml")), EXAMPLE).unwrap();
        }
        assert!(scan(&dir, &new).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
