//! Only run-named can consume a trusted update and start the sandbox.

use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use base64::{Engine, engine::general_purpose::STANDARD};
use ring::digest::{SHA256, digest};
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
use serde::{Deserialize, Serialize};

use super::{SOURCE_LIMIT, execute, live, preview, read_file, source};
use crate::{atomic, config};

const USAGE: &str = "usage: kanade plugin list | inspect|run <script> | inspect-manifest <file> | enable <file> [--grant widget|island] | inspect-named|run-named|disable|revoke|rollback|revoke-update <name> | update|trust-update <name> <absolute-file> --sha256 <hex>";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    name: String,
    output: String,
    producer: String,
    permissions: Option<Vec<String>>,
}

fn check_name(name: &str) -> Result<(), String> {
    if !live::valid_id(name) || name.starts_with('.') {
        return Err("expected a plugin name of 1–64 ASCII letters, digits, underscores, hyphens or non-leading periods".into());
    }
    Ok(())
}

impl Manifest {
    fn parse(data: &str) -> Result<Self, String> {
        if data.len() as u64 > SOURCE_LIMIT || data.contains('\0') {
            return Err("invalid manifest size or NUL byte".into());
        }
        let manifest: Self = toml::from_str(data).map_err(
            |_| "expected a TOML manifest with version, name, output, inline producer and optionally one permission",
        )?;
        check_name(&manifest.name)?;
        if manifest.version != 1 || !matches!(manifest.output.as_str(), "widget" | "island") {
            return Err("expected manifest version 1 and output 'widget' or 'island'".into());
        }
        if manifest.permissions.as_ref().is_some_and(|permissions| {
            permissions.as_slice() != std::slice::from_ref(&manifest.output)
        }) {
            return Err("the only allowed permission is the declared output".into());
        }
        if manifest.producer.trim().is_empty() || manifest.producer.contains('\0') {
            return Err("expected a nonempty producer without NUL bytes".into());
        }
        super::sdk_permission(&manifest.producer, Some(&manifest.output))?;
        Ok(manifest)
    }

    fn inspect(&self, hash: &str) -> String {
        format!(
            "{} v1 ({})\nPermission: {}\nSHA-256: {hash}\n{}",
            self.name,
            self.output,
            self.output,
            preview(&self.producer)
        )
    }
}

fn sha256(data: &str) -> String {
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in digest(&SHA256, data.as_bytes()).as_ref() {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

// Keep exact bytes (including CRLF), the rollback copy and any one-shot pin in one atomic write.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    bytes: String,
    sha256: String,
}

impl Snapshot {
    fn new(data: &str) -> Self {
        Self {
            bytes: STANDARD.encode(data),
            sha256: sha256(data),
        }
    }

    fn verified(&self, name: &str) -> Result<Manifest, String> {
        let data = STANDARD
            .decode(&self.bytes)
            .map_err(|_| "invalid plugin snapshot")?;
        let data = std::str::from_utf8(&data).map_err(|_| "invalid plugin encoding")?;
        if sha256(data) != self.sha256 {
            return Err("plugin snapshot checksum mismatch".into());
        }
        let manifest = Manifest::parse(data)?;
        if manifest.name != name {
            return Err("enabled manifest name mismatch".into());
        }
        Ok(manifest)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    path: PathBuf,
    sha256: String,
}

fn install_source(path: &Path) -> Result<String, String> {
    let fd = openat2(
        CWD,
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .map_err(|e| format!("cannot open local manifest: {e}"))?;
    read_file(File::from(fd), SOURCE_LIMIT, Some(0o022))
}

impl Pin {
    fn candidate(&self) -> Result<Snapshot, String> {
        if !self.path.is_absolute()
            || self
                .path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return Err("expected an absolute local update path without '..'".into());
        }
        if self.sha256.len() != 64 || !self.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("expected 64 hexadecimal SHA-256 digits".into());
        }
        let data = install_source(&self.path)?;
        let snapshot = Snapshot::new(&data);
        if !snapshot.sha256.eq_ignore_ascii_case(&self.sha256) {
            return Err("update SHA-256 mismatch".into());
        }
        Ok(snapshot)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Installed {
    current: Snapshot,
    previous: Option<Snapshot>,
    pending: Option<Pin>,
}

impl Installed {
    fn new(data: &str) -> Self {
        Self {
            current: Snapshot::new(data),
            previous: None,
            pending: None,
        }
    }

    fn load(path: &Path) -> Result<Self, String> {
        let data = source(path, Some(64 * 1024))?;
        // Original v1 installations stored just the manifest.
        toml::from_str(&data).or_else(|_| Manifest::parse(&data).map(|_| Self::new(&data)))
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        let data = toml::to_string(self).map_err(|e| e.to_string())?;
        if data.len() > 64 * 1024 {
            return Err("plugin state too large".into());
        }
        atomic::write(path, data.as_bytes(), atomic::Mode::Private).map_err(|e| e.to_string())
    }

    fn compatible(&self, name: &str, next: &Snapshot) -> Result<Manifest, String> {
        let current = self.current.verified(name)?;
        let candidate = next.verified(name)?;
        if current.output != candidate.output {
            return Err("plugin permission changed; revoke and enable explicitly".into());
        }
        Ok(candidate)
    }

    fn install(&mut self, path: &Path, name: &str, next: Snapshot) -> Result<Manifest, String> {
        let manifest = self.compatible(name, &next)?;
        if self.current.sha256 != next.sha256 {
            self.previous = Some(std::mem::replace(&mut self.current, next));
        }
        self.pending = None;
        self.save(path)?;
        Ok(manifest)
    }

    fn prepare_run(&mut self, path: &Path, name: &str) -> Result<Manifest, String> {
        match &self.pending {
            Some(pin) => self.install(path, name, pin.candidate()?),
            None => self.current.verified(name),
        }
    }
}

fn state() -> Result<PathBuf, String> {
    let home = std::env::var("HOME").ok();
    config::base("XDG_STATE_HOME", ".local/state", home.as_deref())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("kanade/plugins"))
        .ok_or_else(|| "expected absolute XDG_STATE_HOME or HOME".into())
}

fn entry(dir: &Path, name: &str) -> Result<PathBuf, String> {
    check_name(name)?;
    if !super::super::private_dir(dir)? {
        return Err("no enabled plugins".into());
    }
    Ok(dir.join(format!("{name}.toml")))
}

fn enable(dir: &Path, data: &str, grant: Option<&str>) -> Result<String, String> {
    let manifest = Manifest::parse(data)?;
    if (manifest.permissions.is_some() || grant.is_some())
        && grant != Some(manifest.output.as_str())
    {
        return Err(format!("expected exactly --grant {}", manifest.output));
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("cannot create plugin state: {e}"))?;
    let path = entry(dir, &manifest.name)?;
    let lock = File::open(dir).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let data = toml::to_string(&Installed::new(data)).map_err(|e| e.to_string())?;
    let staged =
        atomic::stage(&path, data.as_bytes(), atomic::Mode::Private).map_err(|e| e.to_string())?;
    fs::hard_link(staged.path(), path)
        .map_err(|e| format!("cannot enable plugin (disable an existing name first): {e}"))?;
    Ok(format!("Enabled {} (not executed)\n", manifest.name))
}

fn named(dir: &Path, verb: &str, name: &str, pin: Option<Pin>) -> Result<String, String> {
    let path = entry(dir, name)?;
    // Serialize read-modify-write operations so an update cannot resurrect a revoked plugin.
    let lock = File::open(dir).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    if matches!(verb, "disable" | "revoke") {
        fs::remove_file(path).map_err(|e| format!("cannot disable {name}: {e}"))?;
        return Ok(format!("Disabled {name}\n"));
    }
    let mut installed = Installed::load(&path)?;
    match verb {
        "inspect-named" => {
            let mut result = installed
                .current
                .verified(name)?
                .inspect(&installed.current.sha256);
            if let Some(pin) = installed.pending {
                result.push_str(&format!(
                    "Trusted next update: {:?} {:?}\n",
                    pin.path, pin.sha256
                ));
            }
            Ok(result)
        }
        "run-named" => {
            let manifest = installed.prepare_run(&path, name)?;
            drop(lock);
            execute(&manifest.producer, Some(&manifest.output))
        }
        "update" | "trust-update" => {
            let pin = pin.ok_or(USAGE)?;
            let next = pin.candidate()?;
            if verb == "trust-update" {
                installed.compatible(name, &next)?;
                installed.pending = Some(pin);
                installed.save(&path)?;
                Ok(format!("Trusted one update for {name} (not executed)\n"))
            } else {
                installed.install(&path, name, next)?;
                Ok(format!("Updated {name} (not executed)\n"))
            }
        }
        "revoke-update" => {
            installed.pending = None;
            installed.save(&path)?;
            Ok(format!("Cleared update trust for {name}\n"))
        }
        "rollback" => {
            let previous = installed
                .previous
                .take()
                .ok_or("no previous plugin version")?;
            installed.compatible(name, &previous)?;
            installed.current = previous;
            installed.pending = None;
            installed.save(&path)?;
            Ok(format!("Rolled back {name} (not executed)\n"))
        }
        _ => Err(USAGE.into()),
    }
}

fn list(dir: &Path) -> Result<String, String> {
    let mut result = String::new();
    for name in super::super::private_entries(dir)? {
        let manifest = Installed::load(&entry(dir, &name)?)?
            .current
            .verified(&name)?;
        result.push_str(&format!("{name}\t{}\n", manifest.output));
    }
    if result.is_empty() {
        result.push_str("No enabled plugins.\n");
    }
    Ok(result)
}

pub(super) fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["list"] => list(&state()?),
        ["inspect-manifest", path] => {
            let data = source(Path::new(path), None)?;
            Ok(Manifest::parse(&data)?.inspect(&sha256(&data)))
        }
        ["enable", path, rest @ ..] => {
            let grant = match rest {
                [] => None,
                ["--grant", grant] => Some(*grant),
                _ => return Err(USAGE.into()),
            };
            enable(&state()?, &install_source(Path::new(path))?, grant)
        }
        [
            verb @ ("update" | "trust-update"),
            name,
            path,
            "--sha256",
            hash,
        ] => named(
            &state()?,
            verb,
            name,
            Some(Pin {
                path: PathBuf::from(*path),
                sha256: hash.to_string(),
            }),
        ),
        [
            verb @ ("disable" | "inspect-named" | "run-named" | "revoke" | "rollback"
            | "revoke-update"),
            name,
        ] => named(&state()?, verb, name, None),
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "version=1\nname='focus'\noutput='widget'\nproducer='exit 99'";

    #[test]
    fn rejects_unsupported_or_ambiguous_manifests() {
        for bad in [
            GOOD.replace('1', "2"),
            GOOD.replace("focus", "../x"),
            GOOD.replace("widget", "command"),
            GOOD.replace("exit 99", " "),
            GOOD.replace("exit 99", "# kanade-sdk v1 island"),
            GOOD.replace("exit 99", "# kanade-sdk v1 network"),
            format!("{GOOD}\nautostart=true"),
        ] {
            assert!(Manifest::parse(&bad).is_err());
        }
    }

    #[test]
    fn permissions_are_exact_and_cannot_expand_the_sandbox() {
        for permissions in [
            "[]",
            "['network']",
            "['island']",
            "['widget','widget']",
            "['widget','island']",
        ] {
            assert!(Manifest::parse(&format!("{GOOD}\npermissions={permissions}")).is_err());
        }
        let data = format!("{GOOD}\npermissions=['widget']");
        let dir = std::env::temp_dir().join(format!("kanade-grant-{}", std::process::id()));
        assert!(enable(&dir, &data, None).is_err());
        assert!(enable(&dir, &data, Some("island")).is_err());
        assert!(run(&["enable", "unused", "--grant", "widget", "--grant", "island"]).is_err());
        enable(&dir, &data, Some("widget")).unwrap();
        named(&dir, "revoke", "focus", None).unwrap();
        assert!(named(&dir, "run-named", "focus", None).is_err());
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn pinned_updates_verify_again_on_run_and_rollback_clears_trust() {
        let dir = std::env::temp_dir().join(format!("kanade-update-{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join("focus.toml");
        atomic::write(&path, GOOD.as_bytes(), atomic::Mode::Private).unwrap();
        let file = dir.join("candidate");
        let new = GOOD.replace("99", "42");
        use std::os::unix::fs::PermissionsExt;
        fs::write(&file, GOOD).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o620)).unwrap();
        assert!(install_source(&file).is_err());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let pin = |data: &str| {
            Some(Pin {
                path: file.clone(),
                sha256: sha256(data),
            })
        };
        for bad in [
            GOOD.replace("focus", "other"),
            GOOD.replace("widget", "island"),
        ] {
            fs::write(&file, &bad).unwrap();
            assert!(named(&dir, "update", "focus", pin(&bad)).is_err());
            assert!(named(&dir, "trust-update", "focus", pin(&bad)).is_err());
        }
        fs::write(&file, &new).unwrap();
        assert!(named(&dir, "update", "focus", pin(GOOD)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), GOOD);
        named(&dir, "trust-update", "focus", pin(&new)).unwrap();
        fs::write(&file, GOOD).unwrap();
        assert!(
            named(&dir, "run-named", "focus", None)
                .unwrap_err()
                .contains("SHA-256")
        );
        named(&dir, "revoke-update", "focus", None).unwrap();
        let load = || Installed::load(&path).unwrap();
        assert!(load().pending.is_none());
        fs::write(&file, &new).unwrap();
        named(&dir, "trust-update", "focus", pin(&new)).unwrap();
        assert_eq!(load().current.sha256, sha256(GOOD));
        assert_eq!(
            load().prepare_run(&path, "focus").unwrap().producer,
            "exit 42"
        );
        assert!(load().pending.is_none());
        named(&dir, "trust-update", "focus", pin(&new)).unwrap();
        named(&dir, "rollback", "focus", None).unwrap();
        assert!(load().pending.is_none());
        assert_eq!(load().current.sha256, sha256(GOOD));
        assert!(named(&dir, "rollback", "focus", None).is_err());
        named(&dir, "update", "focus", pin(&new)).unwrap();
        let mut corrupt = load();
        corrupt.previous.as_mut().unwrap().sha256.clear();
        corrupt.save(&path).unwrap();
        assert!(named(&dir, "rollback", "focus", None).is_err());
        assert_eq!(load().current.sha256, sha256(&new));
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&path, &file).unwrap();
        assert!(
            pin(&fs::read_to_string(&path).unwrap())
                .unwrap()
                .candidate()
                .is_err()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_require_explicit_enable_and_cannot_be_overwritten() {
        let dir = std::env::temp_dir().join(format!("kanade-plugin-{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        assert!(named(&dir, "run-named", "focus", None).is_err());
        enable(&dir, GOOD, None).unwrap();
        assert!(enable(&dir, GOOD, None).is_err());
        assert_eq!(list(&dir).unwrap(), "focus\twidget\n");
        fs::rename(dir.join("focus.toml"), dir.join("other.toml")).unwrap();
        assert!(list(&dir).is_err());
        fs::rename(dir.join("other.toml"), dir.join("focus.toml")).unwrap();
        assert!(
            named(&dir, "inspect-named", "focus", None)
                .unwrap()
                .contains("exit 99")
        );
        assert!(named(&dir, "disable", "../focus", None).is_err());
        named(&dir, "disable", "focus", None).unwrap();
        assert!(named(&dir, "inspect-named", "focus", None).is_err());
        fs::remove_dir(&dir).unwrap();
        assert_eq!(list(&dir).unwrap(), "No enabled plugins.\n");
    }
}
