//! Root-owned SDDM theme overlay management, symlink farms, Qt version selection, and migration.

use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, Permissions};
use std::io;
#[cfg(test)]
use std::os::unix::fs::symlink;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::process::{getgid, getuid};

use super::class;
use super::config_ini::{preserve_user_settings, user_ini};
use super::{OWN, THEME, USER, Where};
use crate::atomic::{self, Mode};
use crate::clock;
use crate::config::Config;

// ---- the overlay

// The desktop user owns the mutable directory and nobody else may write there.
pub(super) fn owned(path: &Path) -> Result<fs::Metadata, String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|error| format!("{}: {error}", class::plain(&path.display().to_string())))?;

    if !meta.is_dir() {
        return Err(format!(
            "{} is not a directory",
            class::plain(&path.display().to_string())
        ));
    }
    if meta.uid() != getuid().as_raw() {
        return Err(format!(
            "{} is not yours",
            class::plain(&path.display().to_string())
        ));
    }
    if meta.permissions().mode() & 0o022 != 0 {
        return Err(format!(
            "{} is writable by others",
            class::plain(&path.display().to_string())
        ));
    }

    Ok(meta)
}

pub(super) fn root_owned_ancestors(trusted_root: &Path, path: &Path) -> Result<(), String> {
    let expected_owner = if cfg!(test) { getuid().as_raw() } else { 0 };
    let relative = path.strip_prefix(trusted_root).map_err(|_| {
        format!(
            "{} is outside trusted root {}",
            class::plain(&path.display().to_string()),
            class::plain(&trusted_root.display().to_string())
        )
    })?;
    let mut current = trusted_root.to_owned();
    let mut chain = vec![current.clone()];
    for component in relative.components() {
        current.push(component);
        chain.push(current.clone());
    }
    for ancestor in chain {
        let meta = fs::symlink_metadata(&ancestor).map_err(|error| {
            format!("{}: {error}", class::plain(&ancestor.display().to_string()))
        })?;
        let mode = meta.permissions().mode();
        if !meta.is_dir()
            || meta.file_type().is_symlink()
            || meta.uid() != expected_owner
            || mode & 0o022 != 0
        {
            return Err(format!(
                "{} must be a root-owned directory not writable by group or others",
                class::plain(&ancestor.display().to_string())
            ));
        }
    }
    Ok(())
}

pub(crate) fn root_owned_read_only(trusted_root: &Path, path: &Path) -> Result<(), String> {
    fn visit(path: &Path, expected_owner: u32) -> Result<(), String> {
        let meta = fs::symlink_metadata(path)
            .map_err(|error| format!("{}: {error}", class::plain(&path.display().to_string())))?;
        let mode = meta.permissions().mode();
        let safe_type = if meta.is_dir() {
            mode & 0o005 == 0o005
        } else if meta.is_file() {
            mode & 0o004 != 0
        } else {
            false
        };
        if meta.file_type().is_symlink()
            || meta.uid() != expected_owner
            || mode & 0o022 != 0
            || !safe_type
        {
            return Err(format!(
                "{} must be root-owned, readable by SDDM, and not writable by group or others",
                class::plain(&path.display().to_string())
            ));
        }
        if meta.is_dir() {
            for entry in fs::read_dir(path).map_err(|error| {
                format!("{}: {error}", class::plain(&path.display().to_string()))
            })? {
                let entry = entry.map_err(|error| {
                    format!("{}: {error}", class::plain(&path.display().to_string()))
                })?;
                visit(&entry.path(), expected_owner)?;
            }
        }
        Ok(())
    }

    let expected_owner = if cfg!(test) { getuid().as_raw() } else { 0 };
    root_owned_ancestors(trusted_root, path)?;
    visit(path, expected_owner)
}

// Only setup may replace an untrusted executable tree. Never chown it in place.
pub(super) fn make_data(w: &Where) -> String {
    format!(
        "test ! -L {0} && install -d -o {1} -g {2} -m 755 {0}",
        w.data().display(),
        getuid().as_raw(),
        getgid().as_raw()
    )
}

/*
 * the root command that points SDDM at the overlay. It does nothing unless the overlay holds the
 * theme (its `metadata.desktop`), so run before `kanade sddm sync` it cannot leave the login screen
 * with a theme that is not there
 */
pub(super) fn point_sddm(w: &Where, theme: &str) -> Result<String, String> {
    let prefix = w.text()?;

    Ok(format!(
        "test -f {prefix}/themes/{theme}/metadata.desktop && printf '[Theme]\\nThemeDir={prefix}/themes\\nCurrent={theme}\\n' | install -D -m 644 /dev/stdin {}",
        class::plain(&w.ours().display().to_string())
    ))
}

// the overlay of a theme that is installed: what it should hold, relative to it, a directory or
// the file it links to; `USER` is Kanade's and not among them
pub(super) fn plan(installed: &Path) -> Result<Vec<(PathBuf, Option<PathBuf>)>, String> {
    // a theme is a few dozen files; this much is a mistake or a loop
    const MOST: usize = 4000;
    const DEEPEST: usize = 8;

    fn walk(
        dir: &Path,
        at: &Path,
        depth: usize,
        out: &mut Vec<(PathBuf, Option<PathBuf>)>,
    ) -> Result<(), String> {
        if depth > DEEPEST || out.len() > MOST {
            return Err(format!(
                "{}: too large for a theme",
                class::plain(&dir.display().to_string())
            ));
        }

        let mut entries: Vec<_> = fs::read_dir(dir)
            .map_err(|error| format!("{}: {error}", class::plain(&dir.display().to_string())))?
            .flatten()
            .collect();
        entries.sort_by_key(fs::DirEntry::file_name);

        for entry in entries {
            let path = entry.path();
            let rel = at.join(entry.file_name());

            if depth == 0 && entry.file_name() == USER {
                continue;
            }
            // what a link points at decides what it is
            match fs::metadata(&path) {
                Ok(meta) if meta.is_dir() => {
                    out.push((rel.clone(), None));
                    walk(&path, &rel, depth + 1, out)?;
                }
                Ok(meta) if meta.is_file() => out.push((rel, Some(path))),
                _ => {}
            }

            // counted as it goes, so one huge directory trips the cap while it is read, not whole
            // before the next directory it enters finds it too large
            if out.len() > MOST {
                return Err(format!(
                    "{}: too large for a theme",
                    class::plain(&dir.display().to_string())
                ));
            }
        }

        Ok(())
    }

    let mut out = Vec::new();
    walk(installed, Path::new(""), 0, &mut out)?;

    Ok(out)
}

// whether the overlay of an installed theme has exactly the links `plan` gives
pub(super) fn farm_current(overlay: &Path, wanted: &[(PathBuf, Option<PathBuf>)]) -> bool {
    let mut expected: BTreeSet<&Path> = wanted.iter().map(|(rel, _)| rel.as_path()).collect();

    expected.insert(Path::new(USER));
    let found = fs::read_dir(overlay).map_or(0, |dir| dir.count());
    let top = expected
        .iter()
        .filter(|rel| rel.components().count() == 1)
        .count();

    found == top
        && wanted.iter().all(|(rel, target)| {
            let path = overlay.join(rel);
            match target {
                Some(target) => fs::read_link(&path).is_ok_and(|link| &link == target),
                None => fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()),
            }
        })
}

/*
 * a directory (and the missing ones above it) the sddm user can walk into whatever the umask is:
 * `DirBuilder`'s mode is only trimmed by the umask, so the bits are set outright after
 */
pub(super) fn make_dir(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        make_dir(parent)?;
    }

    DirBuilder::new().mode(0o755).create(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o755))
}

// `overlay` with `.new` or `.old` after its name, beside it
pub(super) fn beside(overlay: &Path, ending: &str) -> PathBuf {
    let mut name = overlay.file_name().unwrap_or_default().to_owned();

    name.push(ending);
    overlay.with_file_name(name)
}

/*
 * a `farm` whose process died between its two renames leaves the overlay gone and the last working
 * theme in `<theme>.old`: puts it back. Anything else is left alone, and a rename that fails is not
 * papered over, since `.old` may be all there is left to show
 */
pub(super) fn recover(overlay: &Path) -> io::Result<()> {
    let old = beside(overlay, ".old");

    if !matches!(fs::symlink_metadata(overlay), Err(error) if error.kind() == io::ErrorKind::NotFound)
    {
        return Ok(());
    }
    if !fs::symlink_metadata(&old).is_ok_and(|meta| meta.is_dir()) {
        return Ok(());
    }

    fs::rename(&old, overlay)
}

// Check greeter access without changing permissions on theme files or unrelated data.
pub(super) fn modes(dir: &Path) -> io::Result<Vec<PathBuf>> {
    fn visit(
        path: &Path,
        depth: usize,
        out: &mut Vec<PathBuf>,
        seen: &mut usize,
    ) -> io::Result<()> {
        *seen += 1;
        if depth > 12 || *seen > 10_000 {
            return Ok(());
        }

        // Installed themes may link to a store path. Only follow the top link.
        let meta = if depth == 0 {
            fs::metadata(path)?
        } else {
            fs::symlink_metadata(path)?
        };
        let bits = meta.permissions().mode();
        if (meta.is_dir() && bits & 0o005 != 0o005) || (meta.is_file() && bits & 0o004 == 0) {
            out.push(path.to_owned());
        }
        if meta.is_dir()
            && let Ok(entries) = fs::read_dir(path)
        {
            for entry in entries.flatten() {
                visit(&entry.path(), depth + 1, out, seen)?;
            }
        }

        Ok(())
    }

    let mut out = Vec::new();
    visit(dir, 0, &mut out, &mut 0)?;

    Ok(out)
}

/*
 * build the overlay beside the active one, then replace it with `renameat2(RENAME_EXCHANGE)` so it
 * is never absent. If exchange is unsupported, fail with the active theme unchanged; the overlay is
 * Kanade's and is replaced whole.
 */
#[cfg(test)]
pub(super) fn farm(
    overlay: &Path,
    wanted: &[(PathBuf, Option<PathBuf>)],
    user: &str,
) -> Result<(), String> {
    let said =
        |error: io::Error| format!("{}: {error}", class::plain(&overlay.display().to_string()));
    let (new, old) = (beside(overlay, ".new"), beside(overlay, ".old"));

    // a run that died with the overlay gone and the last working theme in `.old` is put back before
    // the cleanup below would remove it; nothing here makes a `.old` any more, so this is for an
    // older install or one that died before the exchange
    recover(overlay).map_err(said)?;

    // parts a run that died left
    for left in [&new, &old] {
        match fs::symlink_metadata(left) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(left),
            Ok(_) => fs::remove_file(left),
            Err(_) => Ok(()),
        }
        .map_err(said)?;
    }

    let built = (|| {
        make_dir(&new)?;
        for (rel, target) in wanted {
            let path = new.join(rel);

            match target {
                None => make_dir(&path)?,
                Some(target) => symlink(target, &path)?,
            }
        }

        let at = new.join(USER);
        atomic::write(&at, user.as_bytes(), Mode::Exactly(0o644))
    })();

    if let Err(error) = built {
        let _ = fs::remove_dir_all(&new);
        return Err(said(error));
    }

    // After exchange, .new holds whatever the overlay was; clean it up after the atomic swap.
    if fs::symlink_metadata(overlay).is_ok() {
        if let Err(error) = clock::exchange(&new, overlay) {
            let _ = fs::remove_dir_all(&new);
            return Err(format!(
                "{}: atomic theme exchange is unavailable; active theme was left unchanged: {error}",
                class::plain(&overlay.display().to_string())
            ));
        }
        let _ = fs::remove_dir_all(&new).or_else(|_| fs::remove_file(&new));
        return Ok(());
    }

    // no overlay to exchange with, so the one built is moved into place; a run that dies before the
    // move leaves no overlay and a `.new` the next run sweeps, never a theme aside in `.old`
    if let Err(error) = fs::rename(&new, overlay) {
        let _ = fs::remove_dir_all(&new).or_else(|_| fs::remove_file(&new));
        return Err(said(error));
    }

    Ok(())
}

pub(super) fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

pub(super) fn program_exists(program: &str) -> bool {
    if let Some(path) = std::env::var_os("PATH")
        && std::env::split_paths(&path)
            .map(|dir| dir.join(program))
            .any(|candidate| is_executable(&candidate))
    {
        return true;
    }
    for dir in [
        "/usr/bin",
        "/usr/libexec",
        "/usr/lib/sddm",
        "/usr/lib64/sddm",
    ] {
        if is_executable(&Path::new(dir).join(program)) {
            return true;
        }
    }
    false
}

pub(super) fn installed_greeter_version(w: &Where) -> Option<u8> {
    if w.root != Path::new("/") {
        for (name, ver) in [("sddm-greeter-qt6", 6), ("sddm-greeter", 5)] {
            for sub in ["usr/bin", "usr/libexec", "usr/lib/sddm", "usr/lib64/sddm"] {
                if is_executable(&w.root.join(sub).join(name)) {
                    return Some(ver);
                }
            }
        }
        return None;
    }
    if program_exists("sddm-greeter-qt6") {
        Some(6)
    } else if program_exists("sddm-greeter") {
        Some(5)
    } else {
        None
    }
}

pub fn qt_version_of(metadata: &str) -> Option<u8> {
    for line in metadata.lines() {
        let trimmed = line.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == "QtVersion"
            && let Ok(ver) = v.trim().parse::<u8>()
        {
            return Some(ver);
        }
    }
    None
}

pub fn set_qt_version(text: &str, version: u8) -> String {
    let mut replaced = false;
    let mut lines = Vec::new();
    for line in text.lines() {
        let is_qt_version = line
            .trim()
            .split_once('=')
            .is_some_and(|(k, _)| k.trim() == "QtVersion");
        if is_qt_version {
            lines.push(format!("QtVersion={version}"));
            replaced = true;
        } else {
            lines.push(line.to_owned());
        }
    }
    if !replaced {
        lines.push(format!("QtVersion={version}"));
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    out
}

pub(super) fn target_qt_version(w: &Where, overlay: &Path) -> u8 {
    if let Some(ver) = installed_greeter_version(w) {
        return ver;
    }

    let overlay_meta = overlay.join("metadata.desktop");
    if let Some(content) = class::text(&overlay_meta)
        && let Some(ver) = qt_version_of(&content)
    {
        return ver;
    }

    6
}

pub fn configured_qt_version(config: &Config) -> u8 {
    configured_qt_version_under(&Where::here(), config)
}

pub(super) fn configured_qt_version_under(w: &Where, config: &Config) -> u8 {
    let theme = config.sddm_theme.as_deref().unwrap_or(OWN);
    let overlay_meta = w.overlay(theme).join("metadata.desktop");
    if let Some(content) = class::text(&overlay_meta)
        && let Some(v) = qt_version_of(&content)
    {
        return v;
    }

    if theme == OWN {
        return 6;
    }

    let installed_meta = w.installed(theme).join("metadata.desktop");
    if let Some(content) = class::text(&installed_meta)
        && let Some(v) = qt_version_of(&content)
    {
        return v;
    }

    5
}

// Kanade's theme into its overlay; the files that already read the same are left alone
#[cfg(test)]
pub(super) fn copy_own(w: &Where, overlay: &Path) -> Result<usize, String> {
    let mut written = 0;
    let target_qt = target_qt_version(w, overlay);

    for (name, text) in THEME {
        let path = overlay.join(name);
        let content: std::borrow::Cow<str> = if *name == "metadata.desktop" {
            std::borrow::Cow::Owned(set_qt_version(text, target_qt))
        } else {
            std::borrow::Cow::Borrowed(*text)
        };

        if class::text(&path).as_deref() == Some(content.as_ref()) {
            continue;
        }

        atomic::write(&path, content.as_bytes(), Mode::Exactly(0o644))
            .map_err(|error| format!("{}: {error}", class::plain(&path.display().to_string())))?;
        written += 1;
    }

    Ok(written)
}

// Root-only install of the built-in executable theme. Assemble the whole directory beside the
// active tree and exchange it only after every file is written successfully.
pub(super) fn remove_tree_entry(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(super) fn legacy_settings(w: &Where, overlay: &Path) -> (Option<String>, Option<String>) {
    if root_owned_read_only(&w.root, overlay).is_err() {
        return (None, None);
    }
    let read_plain = |name: &str| {
        // a seed cut at the limit is not the file the user wrote, so it is not written back
        class::read(&overlay.join(name))
            .ok()
            .filter(|read| read.whole)
            .map(|read| read.text)
    };
    let qt =
        read_plain("metadata.desktop").and_then(|text| qt_version_of(&text).map(|v| v.to_string()));
    let user = read_plain(USER).map(|text| user_ini(&text));
    (qt, user)
}

/*
 * an overlay that fails the root-owned, read-only check is moved whole to `<prefix>.legacy`, beside
 * it, and replaced by a fresh root-owned one. Never recover or read settings from an untrusted
 * prefix, since symlinks or user-writable files inside it cannot be trusted.
 */
pub(super) fn migrate_legacy_prefix(w: &Where) -> Result<(Option<String>, Option<String>), String> {
    let prefix = w.prefix();
    let present = match fs::symlink_metadata(&prefix) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            return Err(format!(
                "{} is not a plain directory",
                class::plain(&prefix.display().to_string())
            ));
        }
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(format!(
                "{}: {error}",
                class::plain(&prefix.display().to_string())
            ));
        }
    };
    if !present || root_owned_read_only(&w.root, &prefix).is_ok() {
        return Ok((None, None));
    }

    let parent = prefix.parent().expect("prefix has a parent");
    root_owned_ancestors(&w.root, parent)?;
    let legacy = beside(&prefix, ".legacy");
    remove_tree_entry(&legacy)
        .map_err(|error| format!("{}: {error}", class::plain(&legacy.display().to_string())))?;
    fs::rename(&prefix, &legacy)
        .map_err(|error| format!("{}: {error}", class::plain(&prefix.display().to_string())))?;
    Ok((None, None))
}

pub(super) fn install_own(w: &Where) -> Result<(), String> {
    let overlay = w.overlay(OWN);
    let themes = overlay.parent().expect("theme has a parent");
    let prefix = w.prefix();
    let temp = beside(&overlay, ".new");
    let (legacy_qt, legacy_user) = migrate_legacy_prefix(w)?;

    if fs::symlink_metadata(&prefix).is_err() {
        make_dir(&prefix)
            .map_err(|error| format!("{}: {error}", class::plain(&prefix.display().to_string())))?;
    }
    root_owned_read_only(&w.root, &prefix)?;
    if fs::symlink_metadata(themes).is_err() {
        make_dir(themes)
            .map_err(|error| format!("{}: {error}", class::plain(&themes.display().to_string())))?;
    }
    root_owned_read_only(&w.root, themes)?;
    recover(&overlay)
        .map_err(|error| format!("{}: {error}", class::plain(&overlay.display().to_string())))?;

    let target_qt = legacy_qt
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| target_qt_version(w, &overlay));
    let previous_user = legacy_user.or_else(|| legacy_settings(w, &overlay).1);
    let user = preserve_user_settings(previous_user.as_deref().unwrap_or(""));
    match fs::symlink_metadata(&temp) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&temp),
        Ok(_) => fs::remove_file(&temp),
        Err(_) => Ok(()),
    }
    .map_err(|error| format!("{}: {error}", class::plain(&temp.display().to_string())))?;
    make_dir(&temp)
        .map_err(|error| format!("{}: {error}", class::plain(&temp.display().to_string())))?;

    let built = (|| -> io::Result<()> {
        for (name, text) in THEME {
            let content = if *name == "metadata.desktop" {
                set_qt_version(text, target_qt)
            } else {
                (*text).to_owned()
            };
            atomic::write(&temp.join(name), content.as_bytes(), Mode::Exactly(0o644))?;
        }
        atomic::write(&temp.join(USER), user.as_bytes(), Mode::Exactly(0o644))
    })();
    if let Err(error) = built {
        let _ = fs::remove_dir_all(&temp);
        return Err(format!(
            "{}: {error}",
            class::plain(&overlay.display().to_string())
        ));
    }

    if fs::symlink_metadata(&overlay).is_ok() {
        if let Err(error) = clock::exchange(&temp, &overlay) {
            let _ = fs::remove_dir_all(&temp);
            return Err(format!(
                "{}: atomic theme exchange is unavailable; active theme was left unchanged: {error}",
                class::plain(&overlay.display().to_string())
            ));
        }
        let _ = fs::remove_dir_all(&temp);
    } else {
        fs::rename(&temp, &overlay).map_err(|error| {
            format!("{}: {error}", class::plain(&overlay.display().to_string()))
        })?;
    }
    Ok(())
}
