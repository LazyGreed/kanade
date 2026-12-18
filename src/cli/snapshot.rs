//! Desktop snapshots and portable profiles. Only this fixed list can supply a restore destination.
#[cfg(test)]
mod tests;
mod validate;

use super::config_transfer as transfer;
use crate::{
    atomic::{self, Mode},
    config,
};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const FILES: [&str; 6] = [
    "settings.toml",
    "desk-canvas.json",
    "desk-backgrounds.json",
    "dock-design.json",
    "contexts.toml",
    "workflows.toml",
];
const LIMIT: u64 = 16 * 1024 * 1024;
type Contents = [Option<String>; FILES.len()];

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u8,
    files: Contents,
}

struct Desktop {
    state: PathBuf,
    rules: PathBuf,
}

pub(super) fn run(args: &[&str]) -> Result<String, String> {
    let state = config::settings_file().ok_or("missing state directory")?;
    let rules = config::context::path().ok_or("missing config directory")?;
    Desktop {
        state: state.parent().ok_or("missing state directory")?.into(),
        rules: rules.parent().ok_or("missing config directory")?.into(),
    }
    .run(args)
}

fn check_dir(path: &Path, private: bool) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
        Ok(m)
            if m.is_dir()
                && m.uid() == rustix::process::geteuid().as_raw()
                && m.mode() & (if private { 0o077 } else { 0o022 }) == 0 =>
        {
            Ok(())
        }
        _ => Err("unsafe Kanade directory ownership, permissions or link".into()),
    }
}

fn open(path: &Path, private: bool) -> Result<Option<File>, String> {
    let file = match File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
    {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(file) => file,
    };
    let m = file.metadata().map_err(|e| e.to_string())?;
    if !m.is_file()
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.nlink() != 1
        || m.mode() & (if private { 0o177 } else { 0o022 }) != 0
    {
        return Err("unsafe snapshot or desktop file".into());
    }
    Ok(Some(file))
}

fn read(path: &Path) -> Result<Option<String>, String> {
    open(path, false)?.map(transfer::read_bounded).transpose()
}

fn unchanged(paths: &[PathBuf; FILES.len()], old: &Contents) -> Result<(), String> {
    for (file, before) in paths.iter().zip(old) {
        if read(file)? != *before {
            return Err("desktop changed during snapshot operation, retry".into());
        }
    }
    Ok(())
}

fn validate(files: &mut Contents) -> Result<(), String> {
    for (name, file) in FILES.into_iter().zip(files).skip(1) {
        if let Some(text) = file {
            *text = validate::normalize(name, text)
                .filter(|s| s.len() <= 1024 * 1024)
                .ok_or_else(|| format!("invalid {name}"))?;
        }
    }
    Ok(())
}

fn load(path: &Path) -> Result<Contents, String> {
    let file = open(path, true)?.ok_or("snapshot not found")?;
    let mut buf = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() as u64 > LIMIT {
        return Err("snapshot too large".into());
    }
    let mut snapshot: Snapshot = serde_json::from_slice(&buf).map_err(|_| "invalid snapshot")?;
    if snapshot.version != 1
        || snapshot
            .files
            .iter()
            .flatten()
            .any(|s| s.len() > 1024 * 1024)
    {
        return Err("unsupported snapshot version or file size".into());
    }
    validate(&mut snapshot.files)?;
    Ok(snapshot.files)
}

fn save(path: &Path, files: Contents) -> Result<(), String> {
    let text = serde_json::to_string(&Snapshot { version: 1, files })
        .map_err(|_| "cannot encode snapshot")?;
    if text.len() as u64 > LIMIT {
        return Err("snapshot too large".into());
    }
    transfer::create(path, &text).map_err(|e| format!("cannot create snapshot: {e}"))
}

fn copy_profile(source: &Path, destination: &Path) -> Result<(), String> {
    let mut files = load(source)?;
    // Re-encode settings even on export. A local archive may have been edited by hand.
    files[0] = transfer::replace_settings(None, files[0].as_deref())?;
    save(destination, files)
}

impl Desktop {
    fn run(&self, args: &[&str]) -> Result<String, String> {
        match args {
            ["save" | "create", name] => self.execute("save", name, true),
            ["preview", name] | ["restore" | "rollback", name, "--dry-run"] => {
                self.execute("preview", name, false)
            }
            ["restore" | "rollback", name] => self.execute("restore", name, false),
            ["export", name, file] => {
                let source = self.snapshot_path(name)?;
                let destination = self.profile_path(file)?;
                copy_profile(&source, &destination)?;
                Ok(
                    "Exported private profile. It may contain app IDs, paths and locations.\n"
                        .into(),
                )
            }
            ["import", file, name] => {
                let destination = self.snapshot_path(name)?;
                let source = self.profile_path(file)?;
                copy_profile(&source, &destination)?;
                Ok(format!(
                    "Imported snapshot {name}. Desktop unchanged. Preview with kanade snapshot preview {name}\n"
                ))
            }
            _ => Err(
                "usage: kanade snapshot save|preview|restore|rollback NAME [--dry-run] | \
                 export NAME FILE | import FILE NAME"
                    .into(),
            ),
        }
    }

    fn profile_path(&self, file: &str) -> Result<PathBuf, String> {
        let path = Path::new(file);
        if path.file_name().is_none()
            || file.ends_with('/')
            || file.ends_with("/.")
            || path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return Err("expected a profile file path without '..'".into());
        }
        let path = std::path::absolute(path).map_err(|e| e.to_string())?;
        let parent = path.parent().ok_or("missing profile directory")?;
        let resolved = parent.canonicalize().map_err(|e| e.to_string())?;
        if parent != resolved || parent.starts_with(&self.state) || parent.starts_with(&self.rules)
        {
            return Err(
                "use a directory outside Kanade state and automation without symlinks".into(),
            );
        }
        check_dir(parent, false)?;
        Ok(path)
    }

    fn snapshot_path(&self, name: &str) -> Result<PathBuf, String> {
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("use 1–64 ASCII letters, digits, underscores or hyphens".into());
        }
        let dir = self.state.join("snapshots");
        let path = dir.join(format!("{name}.json"));
        if !self.state.is_absolute() || !self.rules.is_absolute() {
            return Err("expected absolute desktop directories".into());
        }
        check_dir(&self.state, false)?;
        check_dir(
            self.rules.parent().ok_or("missing config directory")?,
            false,
        )?;
        check_dir(&self.rules, false)?;
        check_dir(&dir, true)?;
        Ok(path)
    }

    fn execute(&self, action: &str, name: &str, include_layers: bool) -> Result<String, String> {
        let path = self.snapshot_path(name)?;
        let dir = path.parent().ok_or("missing snapshot directory")?;
        let paths = FILES.map(|file| {
            if file.ends_with(".toml") && file != "settings.toml" {
                self.rules.join(file)
            } else {
                self.state.join(file)
            }
        });
        let mut old = Contents::default();
        for (slot, file) in old.iter_mut().zip(&paths) {
            *slot = read(file)?;
        }
        let mut current = old.clone();
        current[0] =
            transfer::snapshot_settings(old[0].as_deref(), action == "save" && include_layers)?;
        validate(&mut current)?;
        if action == "save" {
            let _lock = transfer::lock_settings(&paths[0])?;
            unchanged(&paths, &old)?;
            save(&path, current)?;
            return Ok(format!("Saved snapshot {name}.\n"));
        }
        let mut new = load(&path)?;
        new[0] = transfer::replace_settings(old[0].as_deref(), new[0].as_deref())?;
        let mut changes = Vec::new();
        for i in 0..FILES.len() {
            if i != 0 && current[i] == new[i] {
                new[i] = old[i].clone();
            }
            if old[i] != new[i] {
                changes.push(i);
            }
        }
        if changes.is_empty() {
            return Ok("No desktop changes.\n".into());
        }
        if action == "preview" {
            let mut message = String::from("Preview only.\n");
            for i in changes {
                let verb = if new[i].is_none() {
                    "Remove"
                } else if old[i].is_none() {
                    "Create"
                } else {
                    "Replace"
                };
                message.push_str(&format!("{verb} {}\n", FILES[i]));
            }
            return Ok(message);
        }
        let _lock = transfer::lock_settings(&paths[0])?;
        unchanged(&paths, &old)?;
        let undo = (0..1000)
            .map(|i| format!("undo-{i}"))
            .find(|n| !dir.join(format!("{n}.json")).exists())
            .ok_or("no free rollback name")?;
        save(&dir.join(format!("{undo}.json")), current)?;
        let mut staged = Vec::new();
        for &i in &changes {
            let file = &paths[i];
            let stage = new[i]
                .as_ref()
                .map(|text| atomic::stage(file, text.as_bytes(), Mode::Private))
                .transpose()
                .map_err(|e| e.to_string())?;
            staged.push((i, stage));
        }
        for (count, (i, stage)) in staged.into_iter().enumerate() {
            let file = &paths[i];
            let result = if read(file).as_ref() != Ok(&old[i]) {
                Err(io::Error::other("desktop changed during restore"))
            } else if let Some(stage) = stage {
                stage.commit(file)
            } else {
                fs::remove_file(file)
            };
            if let Err(error) = result {
                for &j in changes[..count].iter().rev() {
                    if read(&paths[j]).as_ref() == Ok(&new[j]) {
                        if let Some(text) = &old[j] {
                            let _ = atomic::write(&paths[j], text.as_bytes(), Mode::Private);
                        } else {
                            let _ = fs::remove_file(&paths[j]);
                        }
                    }
                }
                return Err(format!(
                    "restore failed: {error}. Check recovery with kanade snapshot preview {undo}"
                ));
            }
        }
        Ok(format!(
            "Restored {name}. Restart Kanade. Undo with kanade snapshot rollback {undo}\n"
        ))
    }
}
