//! Portable config is a normal versioned layer. Keep explicit assignments, including output
//! overrides and unexpanded home paths, without pinning the defaults of the exporting build.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::atomic::{self, Mode};
use crate::config::{self, Config, Kind};

const BACKUPS: usize = 1000;
const LIMIT: usize = 1024 * 1024;
// Components stay separate because output names and app IDs can contain dots.
type Assignments = BTreeMap<Vec<String>, Value>;

#[derive(Clone, Copy)]
enum Source {
    Export,
    Transfer,
    Local,
}

fn read(path: &Path) -> Result<String, String> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{}: expected a regular file", path.display()));
    }
    read_bounded(file).map_err(|error| format!("{}: {error}", path.display()))
}

pub(super) fn read_bounded(file: File) -> Result<String, String> {
    let mut text = String::new();
    file.take(LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    bounded(text)
}

fn bounded(text: String) -> Result<String, String> {
    if text.len() > LIMIT {
        return Err("config exceeds 1 MiB".into());
    }
    Ok(text)
}

fn validate(table: &Table) -> Result<(), String> {
    if !config::apply_table(&mut Config::default(), table).is_empty() {
        // Registry diagnostics can quote the rejected value.
        return Err(
            "invalid config key or value; check locally with 'kanade config validate <file>'"
                .into(),
        );
    }
    Ok(())
}

fn parse(text: &str, source: Source) -> Result<(usize, Assignments), String> {
    let (version, table) = config::versioned_table(text).map_err(|_| {
        format!(
            "invalid TOML or unsupported schema_version (expected 1 to {})",
            config::SCHEMA_VERSION
        )
    })?;
    validate(&table)?;
    let mut entries = Assignments::new();
    collect(&table, &[], source, &mut entries)?;
    Ok((version, entries))
}

fn collect(
    table: &Table,
    prefix: &[String],
    source: Source,
    entries: &mut Assignments,
) -> Result<(), String> {
    for (key, value) in table {
        let mut path = prefix.to_vec();
        path.push(key.clone());
        let output = path[0] == "output";
        let name = if output && path.len() <= 2 {
            None
        } else {
            // The loader also accepts quoted dotted keys. Refuse aliases so they cannot
            // bypass a protected setting or shadow a user key during merge.
            if key.contains('.') {
                return Err("use nested tables instead of quoted dotted setting keys".into());
            }
            Some(path[if output { 2 } else { 0 }..].join("."))
        };
        let Some(setting) = name
            .as_deref()
            .and_then(|name| config::settings().find(|s| s.key == name))
        else {
            collect(
                value.as_table().ok_or("expected a config table")?,
                &path,
                source,
                entries,
            )?;
            continue;
        };
        if matches!(
            setting.kind,
            Kind::Argv(_)
                | Kind::Gestures(_)
                | Kind::Quicklinks(_)
                | Kind::Urls(_)
                | Kind::PamService(_)
        ) || matches!(
            setting.key,
            "clipboard.exclude" | "dictate.never_in" | "lock.grace" | "lock.media"
        ) {
            match source {
                Source::Export => continue,
                Source::Transfer => {
                    return Err(format!(
                        "{} is local only and cannot be transferred",
                        setting.key
                    ));
                }
                Source::Local => {}
            }
        }
        // Table settings merge one entry at a time. A Desk position is one whole entry.
        if setting.kind.table() {
            for (member, value) in value.as_table().ok_or("expected a table setting")? {
                let mut child = path.clone();
                child.push(member.clone());
                entries.insert(child, value.clone());
            }
        } else {
            entries.insert(path, value.clone());
        }
    }
    Ok(())
}

fn encode(entries: Assignments) -> Result<String, String> {
    let mut table = Table::new();
    for (mut path, value) in entries {
        let key = path.pop().ok_or("missing setting key")?;
        let mut parent = &mut table;
        for part in path {
            parent = parent
                .entry(part)
                .or_insert_with(|| Value::Table(Table::new()))
                .as_table_mut()
                .ok_or("conflicting setting paths")?;
        }
        parent.insert(key, value);
    }
    validate(&table)?;
    table.insert(
        "schema_version".into(),
        Value::Integer(config::SCHEMA_VERSION as i64),
    );
    bounded(toml::to_string(&table).map_err(|_| "cannot serialize config")?)
}

fn user_layers(source: Source) -> Result<Assignments, String> {
    let mut result = Assignments::new();
    for path in config::user_layer_paths()? {
        let (_, layer) =
            parse(&read(&path)?, source).map_err(|why| format!("{}: {why}", path.display()))?;
        result.extend(layer);
    }
    Ok(result)
}

fn settings() -> Result<(PathBuf, Option<String>), String> {
    let path = config::settings_file().ok_or("no home directory for settings")?;
    let text = existing(&path)?;
    Ok((path, text))
}

fn existing(path: &Path) -> Result<Option<String>, String> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Err("expected a regular settings file, not a link or directory".into());
        }
        Err(error) => return Err(error.to_string()),
    };
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("expected a regular settings file, not a link or directory".into());
    }
    read_bounded(file).map(Some)
}

// Publish a complete file without replacing an existing destination, even in a race.
pub(super) fn create(path: &Path, text: &str) -> io::Result<()> {
    let staged = atomic::stage(path, text.as_bytes(), Mode::Private)?;
    fs::hard_link(staged.path(), path)
}

fn output(entries: Assignments, path: Option<&str>) -> Result<String, String> {
    let text = encode(entries)?;
    let Some(path) = path else { return Ok(text) };
    create(Path::new(path), &text).map_err(|error| format!("{path}: {error}"))?;
    Ok(format!("Wrote {path}\n"))
}

pub(super) fn export(path: Option<&str>) -> Result<String, String> {
    let mut entries = user_layers(Source::Export)?;
    if let (_, Some(text)) = settings()? {
        entries.extend(parse(&text, Source::Export)?.1);
    }
    output(entries, path)
}

pub(super) fn snapshot_settings(old: Option<&str>, layers: bool) -> Result<Option<String>, String> {
    let mut entries = if layers {
        user_layers(Source::Export)?
    } else {
        Assignments::new()
    };
    if let Some(text) = old {
        entries.extend(parse(text, Source::Export)?.1);
    }
    (old.is_some() || !entries.is_empty())
        .then(|| encode(entries))
        .transpose()
}

// Keep local-only assignments from the live file, never from the snapshot.
pub(super) fn replace_settings(
    old: Option<&str>,
    saved: Option<&str>,
) -> Result<Option<String>, String> {
    let text = old.unwrap_or_default();
    let safe = parse(text, Source::Export)?.1;
    let incoming = parse(saved.unwrap_or_default(), Source::Transfer)?.1;
    let mut entries = parse(text, Source::Local)?.1;
    entries.retain(|key, _| !safe.contains_key(key));
    if safe == incoming && (old.is_some() == saved.is_some() || !entries.is_empty()) {
        return Ok(old.map(str::to_owned));
    }
    entries.extend(incoming);
    (saved.is_some() || !entries.is_empty())
        .then(|| encode(entries))
        .transpose()
}

pub(super) fn inspect(file: &str) -> Result<String, String> {
    let (version, entries) = parse(&read(Path::new(file))?, Source::Transfer)?;
    let mut summary = format!(
        "schema_version = {version} (current {})\n{} assignments\n",
        config::SCHEMA_VERSION,
        entries.len()
    );
    for path in entries.keys() {
        summary.push_str(&path.join(".").escape_default().to_string());
        summary.push('\n');
    }
    Ok(summary)
}

pub(super) fn migrate(file: &str, path: Option<&str>) -> Result<String, String> {
    let (_, entries) = parse(&read(Path::new(file))?, Source::Transfer)?;
    output(entries, path)
}

#[derive(Default)]
struct Changes {
    added: usize,
    changed: usize,
    removed: usize,
    skipped: usize,
    unchanged: usize,
}

impl Changes {
    fn preview(&self, version: usize) -> String {
        // Assignment paths can contain private app IDs and output names.
        format!(
            "Preview only. Source schema {version}, current {}.\nAdd {}, change {}, remove {}, unchanged {}, skipped by user config {}.\n",
            config::SCHEMA_VERSION,
            self.added,
            self.changed,
            self.removed,
            self.unchanged,
            self.skipped
        )
    }
}

fn merge(
    old: &str,
    user: &Assignments,
    incoming: Assignments,
) -> Result<(Option<String>, Changes), String> {
    let (_, mut entries) = parse(old, Source::Local)?;
    let mut changes = Changes::default();
    for (key, value) in incoming {
        if user.contains_key(&key) {
            changes.skipped += 1;
        } else if entries.get(&key) == Some(&value) {
            changes.unchanged += 1;
        } else if entries.insert(key, value).is_some() {
            changes.changed += 1;
        } else {
            changes.added += 1;
        }
    }
    let changed = changes.added + changes.changed > 0;
    Ok((changed.then(|| encode(entries)).transpose()?, changes))
}

fn backup(path: &Path, text: &str) -> Result<PathBuf, String> {
    let staged = atomic::stage(path, text.as_bytes(), Mode::Private)
        .map_err(|error| format!("backup failed: {error}"))?;
    for number in 0..BACKUPS {
        let backup = path.with_extension(format!("toml.bak.{number}"));
        match fs::hard_link(staged.path(), &backup) {
            Ok(()) => return Ok(backup),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("backup failed: {error}")),
        }
    }
    Err("no free settings backup name".into())
}

pub(super) fn preview(file: &str) -> Result<String, String> {
    let (version, incoming) = parse(&read(Path::new(file))?, Source::Transfer)?;
    let user = user_layers(Source::Local)?;
    let (_, old) = settings()?;
    let (_, changes) = merge(old.as_deref().unwrap_or_default(), &user, incoming)?;
    Ok(changes.preview(version))
}

pub(super) fn import(file: &str) -> Result<String, String> {
    let (_, incoming) = parse(&read(Path::new(file))?, Source::Transfer)?;
    let user = user_layers(Source::Local)?;
    let path = config::settings_file().ok_or("no home directory for settings")?;
    import_into(&path, &user, incoming)
}

pub(super) fn lock_settings(path: &Path) -> Result<File, String> {
    // The settings inode changes on commit. Lock its stable parent through the rename.
    let dir = path.parent().ok_or("missing settings directory")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| e.to_string())?;
    let directory = File::open(dir).map_err(|e| e.to_string())?;
    directory
        .lock()
        .map_err(|e| format!("cannot lock settings directory: {e}"))?;
    Ok(directory)
}

fn import_into(path: &Path, user: &Assignments, incoming: Assignments) -> Result<String, String> {
    let _lock = lock_settings(path)?;
    let old = existing(path)?;
    let (new, changes) = merge(old.as_deref().unwrap_or_default(), user, incoming)?;
    let mut message = format!(
        "Skipped {} assignments set by user config.\n",
        changes.skipped
    );
    let Some(new) = new else {
        message.push_str("No settings changed.\n");
        return Ok(message);
    };
    if let Some(saved) = install(path, old.as_deref(), &new)? {
        message.push_str(&format!("Backup: {}\n", saved.display()));
    }
    message.push_str("Imported settings. Restart Kanade for changes that require it.\n");
    Ok(message)
}

// A local rollback can reinstate hooks and other settings forbidden in portable files.
fn read_backup(path: &Path, number: &str) -> Result<String, String> {
    let index = number
        .parse::<usize>()
        .map_err(|_| "expected a backup number")?;
    if index >= BACKUPS || index.to_string() != number {
        return Err("expected a backup number from 0 to 999".into());
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path.with_extension(format!("toml.bak.{index}")))
        .map_err(|e| format!("cannot open backup {index}: {e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o077 != 0
    {
        return Err("expected a private regular backup owned by this user".into());
    }
    read_bounded(file)
}

pub(super) fn restore(number: &str, preview: bool) -> Result<String, String> {
    let path = config::settings_file().ok_or("no home directory for settings")?;
    restore_into(&path, number, preview)
}

fn restore_into(path: &Path, number: &str, preview: bool) -> Result<String, String> {
    let text = read_backup(path, number)?;
    let (version, saved) = parse(&text, Source::Local)?;
    let _lock = (!preview).then(|| lock_settings(path)).transpose()?;
    let old = existing(path)?;
    if old.as_deref() == Some(&text) {
        return Ok("No settings changed.\n".into());
    }
    if preview {
        let Ok((_, current)) = parse(old.as_deref().unwrap_or_default(), Source::Local) else {
            return Ok("Preview only. Cannot compare invalid current settings. Restore will back up and replace the entire Settings file, including local-only settings.\n".into());
        };
        let mut changes = Changes::default();
        for (key, value) in &saved {
            match current.get(key) {
                None => changes.added += 1,
                Some(old) if old == value => changes.unchanged += 1,
                Some(_) => changes.changed += 1,
            }
        }
        changes.removed = current
            .keys()
            .filter(|key| !saved.contains_key(*key))
            .count();
        return Ok(format!(
            "{}Restore replaces the entire Settings file, including local-only settings.\n",
            changes.preview(version)
        ));
    }
    let mut message = String::new();
    if let Some(saved) = install(path, old.as_deref(), &text)? {
        message.push_str(&format!("Backup: {}\n", saved.display()));
    }
    message.push_str("Restored settings. Restart Kanade for changes that require it.\n");
    Ok(message)
}

fn install(path: &Path, old: Option<&str>, new: &str) -> Result<Option<PathBuf>, String> {
    let Some(text) = old else {
        create(path, new).map_err(|e| e.to_string())?;
        return Ok(None);
    };
    let staged = atomic::stage(path, new.as_bytes(), Mode::Private).map_err(|e| e.to_string())?;
    let saved = backup(path, text)?;
    if existing(path)?.as_deref() != Some(text) {
        return Err("settings changed during update; retry".into());
    }
    staged.commit(path).map_err(|e| e.to_string())?;
    Ok(Some(saved))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn migrates_an_old_layer_and_keeps_output_names() {
        let (version, entries) = parse(
            r#"
            timings.toast = 200
            appearance.finish = "liquid-glass"
            [output."Panel.1".appearance]
            scale = 110
        "#,
            Source::Transfer,
        )
        .unwrap();
        assert_eq!(version, 1);
        let text = encode(entries.clone()).unwrap();
        assert!(!text.contains("toast"));
        let table = text.parse::<Table>().unwrap();
        assert_eq!(table["appearance"]["finish"].as_str(), Some("mono"));
        assert_eq!(
            table["output"]["Panel.1"]["appearance"]["scale"].as_integer(),
            Some(110)
        );
        assert_eq!(
            parse(&text, Source::Transfer).unwrap(),
            (config::SCHEMA_VERSION, entries)
        );
    }

    #[test]
    fn private_and_executable_settings_cannot_cross_the_boundary() {
        for line in [
            "calendar.subscriptions = ['https://example.org/private.ics']",
            "hooks.lock = ['private']",
            "gestures.check = 'island collapse'",
            "launcher.quicklinks = [{title='A', argv=['private']}]",
            "clipboard.exclude = 'private'",
            "lock.pam_service = 'private'",
        ] {
            let text = format!("appearance.scale=110\n{line}");
            let (_, exported) = parse(&text, Source::Export).unwrap();
            assert_eq!(exported.len(), 1, "{line}");
            assert!(!encode(exported).unwrap().contains("private"));
            assert!(
                !parse(&text, Source::Transfer)
                    .unwrap_err()
                    .contains("private")
            );
        }
    }

    #[test]
    fn rejects_malformed_future_and_invalid_inputs_as_a_whole() {
        for text in [
            "[",
            "schema_version=0",
            "schema_version=99999",
            "unknown=true",
            "appearance.scale=110\nappearance.opacity=1",
            "'hooks.lock'=['private']",
            "'calendar.subscriptions'=['https://example.org/private']",
        ] {
            assert!(parse(text, Source::Transfer).is_err(), "{text}");
        }
        assert!(bounded(" ".repeat(LIMIT + 1)).is_err());
    }

    #[test]
    fn merge_respects_user_keys_and_keeps_unrelated_private_settings() {
        let old = "clipboard.exclude='private'\nappearance.opacity=80";
        let user = parse(
            "appearance.scale=100\nwindows.apps.'foo.bar'='local'",
            Source::Local,
        )
        .unwrap()
        .1;
        let incoming = parse("appearance.scale=110\nappearance.opacity=90\nwindows.apps.'foo.bar'='other'\nwindows.apps.new='new'", Source::Transfer).unwrap().1;
        let (new, changes) = merge(old, &user, incoming.clone()).unwrap();
        assert_eq!((changes.skipped, changes.added, changes.changed), (2, 1, 1));
        assert!(!changes.preview(1).contains("foo.bar"));
        let new = new.unwrap();
        let table = new.parse::<Table>().unwrap();
        assert_eq!(table["clipboard"]["exclude"].as_str(), Some("private"));
        assert_eq!(table["appearance"]["opacity"].as_integer(), Some(90));
        assert!(table["appearance"].get("scale").is_none());
        assert!(table["windows"]["apps"].get("foo.bar").is_none());
        assert_eq!(table["windows"]["apps"]["new"].as_str(), Some("new"));
        let (again, changes) = merge(&new, &user, incoming).unwrap();
        assert!(again.is_none());
        assert_eq!((changes.skipped, changes.unchanged), (2, 2));
        assert!(merge("broken=", &user, Assignments::new()).is_err());
    }

    #[test]
    fn restore_previews_without_values_and_keeps_both_snapshots() {
        let dir = std::env::temp_dir().join(format!("kanade-restore-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.toml");
        let old = "appearance.scale=110\nappearance.opacity=90";
        let saved = "# retained\nappearance.scale=100\nclipboard.exclude='private'";
        create(&path, old).unwrap();
        let original = backup(&path, saved).unwrap();
        let preview = restore_into(&path, "0", true).unwrap();
        assert!(preview.contains("Add 1, change 1, remove 1"));
        assert!(!preview.contains("private"));
        assert_eq!(read(&path).unwrap(), old);
        assert!(!dir.join("settings.toml.bak.1").exists());
        restore_into(&path, "0", false).unwrap();
        assert_eq!(read(&path).unwrap(), saved);
        assert_eq!(read(&original).unwrap(), saved);
        assert_eq!(read_backup(&path, "1").unwrap(), old);
        restore_into(&path, "0", false).unwrap();
        assert!(!dir.join("settings.toml.bak.2").exists());
        restore_into(&path, "1", false).unwrap();
        assert_eq!(read(&path).unwrap(), old);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_or_untrusted_backups_never_replace_settings() {
        let dir =
            std::env::temp_dir().join(format!("kanade-invalid-backup-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.toml");
        create(&path, "").unwrap();
        backup(&path, "appearance.scale='private'").unwrap();
        let public = backup(&path, "appearance.scale=110").unwrap();
        fs::set_permissions(public, fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&path, dir.join("settings.toml.bak.2")).unwrap();
        for number in ["0", "1", "2", "3", "../0", "1000"] {
            for preview in [true, false] {
                let error = restore_into(&path, number, preview).unwrap_err();
                assert!(!error.contains("'private'"));
            }
        }
        assert_eq!(read(&path).unwrap(), "");
        assert!(!dir.join("settings.toml.bak.3").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_imports_keep_both_assignments_and_intermediate_backup() {
        let dir = std::env::temp_dir().join(format!("kanade-import-race-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.toml");
        create(&path, "").unwrap();
        let imports = ["appearance.scale=110", "appearance.opacity=90"]
            .map(|text| parse(text, Source::Transfer).unwrap().1);
        let start = std::sync::Barrier::new(imports.len());
        std::thread::scope(|scope| {
            for incoming in imports {
                let (path, start) = (&path, &start);
                scope.spawn(move || {
                    start.wait();
                    import_into(path, &Assignments::new(), incoming).unwrap();
                });
            }
        });
        let expected = parse(
            "appearance.scale=110\nappearance.opacity=90",
            Source::Transfer,
        )
        .unwrap()
        .1;
        assert_eq!(
            parse(&read(&path).unwrap(), Source::Local).unwrap().1,
            expected
        );
        assert_eq!(read(&dir.join("settings.toml.bak.0")).unwrap(), "");
        let intermediate = read(&dir.join("settings.toml.bak.1")).unwrap();
        assert_eq!(parse(&intermediate, Source::Local).unwrap().1.len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn private_files_are_never_clobbered() {
        let dir = std::env::temp_dir().join(format!("kanade-transfer-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.toml");
        create(&path, "original").unwrap();
        assert!(create(&path, "replacement").is_err());
        assert_eq!(read(&path).unwrap(), "original");
        let first = install(&path, Some("original"), "one").unwrap().unwrap();
        let second = install(&path, Some("one"), "two").unwrap().unwrap();
        assert_eq!(read(&first).unwrap(), "original");
        assert_eq!(read(&second).unwrap(), "one");
        assert!(install(&path, Some("one"), "stale").is_err());
        assert_eq!(read(&path).unwrap(), "two");
        assert_eq!(fs::metadata(first).unwrap().permissions().mode() & 0o077, 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dictate_and_lock_security_settings_are_local_only() {
        for sample in [
            "[dictate]\nnever_in = [\"org.keepassxc.KeePassXC\"]\n",
            "[lock]\ngrace = 15\n",
            "[lock]\nmedia = \"details\"\n",
        ] {
            assert!(
                parse(sample, Source::Transfer).is_err(),
                "expected transfer to reject: {sample}"
            );
            assert!(
                parse(sample, Source::Export).unwrap().1.is_empty(),
                "expected export to omit: {sample}"
            );
            assert!(
                !parse(sample, Source::Local).unwrap().1.is_empty(),
                "expected local parse to keep: {sample}"
            );
        }
    }
}
