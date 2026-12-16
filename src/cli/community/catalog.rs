//! Installed copies have a separate namespace from bundled IDs.

use std::fs::{self, DirBuilder, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use toml::Table;

use super::super::{private_dir, private_entries};
use super::{bundled, checked_kind, checked_text, live, preset};
use crate::{atomic, config};

fn directory() -> Result<PathBuf, String> {
    let home = std::env::var("HOME").ok();
    let base = config::base("XDG_STATE_HOME", ".local/state", home.as_deref())
        .filter(|dir| dir.is_absolute())
        .ok_or("expected absolute XDG_STATE_HOME or HOME")?;
    let parent = base.join("kanade");
    match parent.symlink_metadata() {
        Ok(meta)
            if !meta.is_dir()
                || meta.uid() != rustix::process::geteuid().as_raw()
                || meta.mode() & 0o022 != 0 =>
        {
            return Err(
                "expected a user-owned Kanade state directory without shared write access".into(),
            );
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
        _ => {}
    }
    Ok(parent.join("catalog"))
}

fn entry(dir: &Path, id: &str) -> Result<PathBuf, String> {
    if id.starts_with('.') || !live::valid_id(id) {
        return Err(
            "expected 1–64 ASCII letters, digits, underscores, hyphens or non-leading periods"
                .into(),
        );
    }
    Ok(dir.join(format!("{id}.toml")))
}

fn read(path: &Path, private: bool) -> Result<Table, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| format!("cannot open catalog file: {e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("expected a regular catalog file".into());
    }
    if private && (meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o077 != 0) {
        return Err("expected a private catalog file owned by this user".into());
    }
    preset::read(file)
}

fn load(dir: &Path, id: &str) -> Result<Table, String> {
    let path = entry(dir, id)?;
    if !private_dir(dir)? {
        return Err("no installed catalog entries".into());
    }
    let document = read(&path, true)?;
    checked_kind(&document)?;
    Ok(document)
}

pub(super) fn installed(id: &str) -> Result<Table, String> {
    load(&directory()?, id)
}

fn install(dir: &Path, id: &str, document: &Table) -> Result<String, String> {
    let path = entry(dir, id)?;
    let text = checked_text(document)?;
    if text.len() > preset::LIMIT {
        return Err("formatted catalog file exceeds 16 KiB".into());
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| e.to_string())?;
    if !private_dir(dir)? {
        return Err("missing catalog directory".into());
    }
    let staged =
        atomic::stage(&path, text.as_bytes(), atomic::Mode::Private).map_err(|e| e.to_string())?;
    fs::hard_link(staged.path(), path)
        .map_err(|e| format!("cannot install {id} (uninstall an existing ID first): {e}"))?;
    Ok(format!("Installed {id} (not applied)\n"))
}

fn manage_in(dir: &Path, args: &[&str]) -> Result<String, String> {
    match args {
        ["install", id] => install(dir, id, &bundled(id)?),
        ["install-file", id, file] => install(dir, id, &read(Path::new(file), false)?),
        ["installed"] | ["list", "installed"] => {
            let mut rows = String::new();
            for id in private_entries(dir)? {
                let document = load(dir, &id).map_err(|e| format!("{id}: {e}"))?;
                rows.push_str(&format!("{id}\t{}\n", checked_kind(&document)?));
            }
            if rows.is_empty() {
                rows.push_str("No installed catalog entries.\n");
            }
            Ok(rows)
        }
        ["inspect-installed", id] => checked_text(&load(dir, id)?),
        ["uninstall", id] => {
            let path = entry(dir, id)?;
            if !private_dir(dir)? || !path.symlink_metadata().map_err(|e| e.to_string())?.is_file() {
                return Err("expected an installed catalog file".into());
            }
            fs::remove_file(path).map_err(|e| format!("cannot uninstall {id}: {e}"))?;
            Ok(format!("Uninstalled {id}\n"))
        }
        _ => Err("Usage: kanade community catalog [list | search <terms...> | inspect <id> | import <id> | apply <id> | install <id> | install-file <id> <file> | installed | inspect-installed <id> | apply-installed <id> | uninstall <id>]".into()),
    }
}

pub(super) fn manage(args: &[&str]) -> Result<String, String> {
    manage_in(&directory()?, args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn copies_are_private_inert_and_independent_of_the_source() {
        let root = std::env::temp_dir().join(format!("kanade-catalog-{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&root).unwrap();
        let dir = root.join("catalog");
        let run = |args: &[&str]| manage_in(&dir, args);
        assert!(run(&["installed"]).unwrap().starts_with("No installed"));
        assert!(!dir.exists());
        for id in ["study", "dusk", "reading"] {
            assert!(run(&["install", id]).unwrap().contains("not applied"));
        }
        assert_eq!(
            run(&["installed"]).unwrap(),
            "dusk\ttheme\nreading\twidget\nstudy\twidget pack\n"
        );
        let file = root.join("source.toml");
        let text = run(&["inspect-installed", "reading"]).unwrap();
        fs::write(&file, text).unwrap();
        let local = |id: &str| run(&["install-file", id, file.to_str().unwrap()]);
        assert!(local("dusk").is_err());
        assert_eq!(load(&dir, "dusk").unwrap(), bundled("dusk").unwrap());
        for id in ["", "..", ".hidden", "/tmp/name", "../escape", "a/b"] {
            assert!(local(id).is_err());
            assert!(run(&["uninstall", id]).is_err());
        }
        local("mine").unwrap();
        fs::write(&file, "version=1\nproducer='exit 99'").unwrap();
        assert!(local("active").is_err());
        assert_eq!(load(&dir, "mine").unwrap(), bundled("reading").unwrap());
        let path = dir.join("mine.toml");
        assert_eq!(dir.metadata().unwrap().mode() & 0o077, 0);
        assert_eq!(path.metadata().unwrap().mode() & 0o077, 0);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load(&dir, "mine").is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&path, "command='exit 99'").unwrap();
        assert!(load(&dir, "mine").is_err());
        run(&["uninstall", "mine"]).unwrap();
        assert!(!path.exists());
        symlink(dir.join("reading.toml"), &path).unwrap();
        assert!(load(&dir, "mine").is_err());
        assert!(run(&["uninstall", "mine"]).is_err());
        assert!(run(&["install-file", "link", path.to_str().unwrap()]).is_err());
        let alias = root.join("alias");
        symlink(&dir, &alias).unwrap();
        assert!(manage_in(&alias, &["install", "paper"]).is_err());
        assert!(manage_in(&alias, &["uninstall", "reading"]).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
