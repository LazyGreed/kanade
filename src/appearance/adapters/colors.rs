//! Kanade's own application color targets from the wallpaper scheme: GTK3 and GTK4
//! CSS, qt5ct and qt6ct color schemes, a KDE color scheme, niri's window colors, kitty's colors,
//! Foot, Luciole, browser chrome and Pywalfox.
//!
//! Each generated file starts with `HEADER`, so a file of the user's at the same path is left
//! alone, never overwritten nor removed.

mod apps;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    QtMajor, SavedValue, SyncState, atomic_write, begin_saved_update, commit_saved_update,
    config_home, data_home, ini_set, ini_value, restore_ini_value, save_state,
};
use crate::appearance::pywalfox;
use crate::clock;
use crate::look::Tone;

const HEADER: &str = "Kanade appearance sync: wallpaper colors";
const GTK: &str = include_str!("templates/gtk.css");
const QT: &str = include_str!("templates/qtct.conf");
const KDE: &str = include_str!("templates/kde.colors");
const NIRI: &str = include_str!("templates/niri.kdl");
const KITTY: &str = include_str!("templates/kitty.conf");
const UMBRIEL: &str = include_str!("templates/umbriel.toml");
const OBS: &str = include_str!("templates/obs.ovt");
const OBS_LIGHT: &str = include_str!("templates/obs-light.ovt");
const OBS_THEME_ID: &str = "kanade.theme";
// the lines that include Kanade's files, last in the user's config so their colors win
const NIRI_INCLUDE: &str = "include optional=true \"kanade.kdl\" // Kanade appearance sync";
const KITTY_INCLUDE: &str = "include kanade.conf";
// a kitty younger than this may not yet handle SIGUSR1, which would end it; it reads the new
// colors as it starts anyway
const KITTY_STARTING: u64 = 2;
// the KDE color scheme id, its file name without `.colors`
pub(super) const KDE_SCHEME: &str = "Kanade";
const GTK_DIRS: [&str; 2] = ["gtk-3.0", "gtk-4.0"];
const GTK_IMPORT: &str = "@import url(\"kanade.css\"); /* Kanade appearance sync */";

pub(super) fn apply_apps(
    scheme: &Scheme,
    tone: Tone,
    overrides: &str,
    state: &mut SyncState,
) -> io::Result<()> {
    let Some(home) = config_home() else {
        return Ok(());
    };
    apps::sync(
        &home,
        apps::Themes::new(scheme, tone, overrides),
        state,
        save_state,
    )
}

pub(super) fn restore_apps(state: &mut SyncState) -> io::Result<()> {
    let Some(home) = config_home() else {
        return Ok(());
    };
    apps::sync(&home, apps::Themes::default(), state, save_state)
}

// Material colors and optional Kanade finish metadata in both modes.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Scheme {
    pub wallpaper: PathBuf,
    pub dark: BTreeMap<String, String>,
    pub light: BTreeMap<String, String>,
}

impl Scheme {
    fn roles(&self, tone: Tone) -> &BTreeMap<String, String> {
        match tone {
            Tone::Dark => &self.dark,
            Tone::Light => &self.light,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct SavedGtkCss {
    created: bool,

    // a gtk.css that was a symlink, as to a theme's own file, replaced by one importing it
    #[serde(default)]
    link: Option<PathBuf>,
}

pub(super) fn apply_gtk(scheme: &Scheme, tone: Tone, state: &mut SyncState) -> io::Result<()> {
    let Some(home) = config_home() else {
        return Ok(());
    };
    let css = render(GTK, scheme.roles(tone))?;
    for dir in GTK_DIRS {
        let root = home.join(dir);
        write_generated(&root.join("kanade.css"), &css)?;

        let path = root.join("gtk.css");
        let link = fs::symlink_metadata(&path)
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
            .then(|| fs::read_link(&path))
            .transpose()?;
        let original = match &link {
            Some(target) => Some(link_import(&root, target)?),
            None => read_regular(&path)?,
        };
        let text = original.clone().unwrap_or_default();
        let updated = gtk_import(&text, true);
        if link.is_none() && updated == text {
            continue;
        }
        if !state.gtk_css.contains_key(dir) {
            state.gtk_css.insert(
                dir.to_owned(),
                SavedGtkCss {
                    created: original.is_none(),
                    link: link.clone(),
                },
            );
            save_state(state).map_err(io::Error::other)?;
        }
        if link.is_some() {
            fs::remove_file(&path)?;
        }
        atomic_write(&path, updated.as_bytes())?;
    }
    Ok(())
}

pub(super) fn restore_gtk(state: &mut SyncState) -> io::Result<()> {
    let Some(home) = config_home() else {
        return Ok(());
    };
    for dir in GTK_DIRS {
        let root = home.join(dir);
        let path = root.join("gtk.css");
        let saved = state.gtk_css.get(dir);
        let text = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => None,
            _ => read_regular(&path)?,
        };
        let link = saved.and_then(|saved| saved.link.as_ref());
        match (text, link) {
            (None, Some(target)) if fs::symlink_metadata(&path).is_err() => {
                std::os::unix::fs::symlink(target, &path)?
            }
            (Some(text), Some(target))
                if gtk_import(&text, false) == link_import(&root, target)? =>
            {
                fs::remove_file(&path)?;
                std::os::unix::fs::symlink(target, &path)?;
            }
            (Some(text), _) => {
                let updated = gtk_import(&text, false);
                if saved.is_some_and(|saved| saved.created) && updated.trim().is_empty() {
                    fs::remove_file(&path)?;
                } else if updated != text {
                    atomic_write(&path, updated.as_bytes())?;
                }
            }
            (None, _) => {}
        }
        remove_generated(&root.join("kanade.css"))?;
        state.gtk_css.remove(dir);
        save_state(state).map_err(io::Error::other)?;
    }
    Ok(())
}

// what stands in for a gtk.css symlink: an import of the file it pointed to, by absolute path
fn link_import(root: &Path, target: &Path) -> io::Result<String> {
    let target = root.join(target);
    match target.to_str() {
        Some(path) if !path.contains(['"', '\\', '\n']) => {
            Ok(format!("@import url(\"{path}\");\n"))
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("cannot import {} from CSS", target.display()),
        )),
    }
}

// the qt*ct color scheme for this tone, its path for `color_scheme_path`
pub(super) fn apply_qt(major: QtMajor, scheme: &Scheme, tone: Tone) -> io::Result<Option<PathBuf>> {
    let Some(path) = qt_path(major) else {
        return Ok(None);
    };
    write_generated(&path, &render(QT, scheme.roles(tone))?)?;
    Ok(Some(path))
}

pub(super) fn restore_qt(major: QtMajor) -> io::Result<()> {
    let Some(path) = qt_path(major) else {
        return Ok(());
    };
    remove_generated(&path).map(drop)
}

fn qt_path(major: QtMajor) -> Option<PathBuf> {
    config_home().map(|home| home.join(format!("qt{major}ct/colors/kanade.conf")))
}

// the KDE color scheme for this tone; KDE apps outside Plasma use Breeze over qt*ct's palette
// unless a scheme is chosen
pub(super) fn apply_kde(scheme: &Scheme, tone: Tone) -> io::Result<()> {
    let Some(path) = kde_path() else {
        return Ok(());
    };
    write_generated(&path, &render(KDE, scheme.roles(tone))?).map(drop)
}

pub(super) fn restore_kde() -> io::Result<()> {
    let Some(path) = kde_path() else {
        return Ok(());
    };
    remove_generated(&path).map(drop)
}

fn kde_path() -> Option<PathBuf> {
    data_home().map(|home| home.join(format!("color-schemes/{KDE_SCHEME}.colors")))
}

// niri's focus ring, border and tab colors, through a file config.kdl includes; niri reloads both
// live. No config.kdl means niri runs its defaults, which one with only an include would replace
fn apply_niri(root: &Path, scheme: &Scheme, tone: Tone) -> io::Result<()> {
    let config = root.join("config.kdl");
    let Some(text) = read_regular(&config)? else {
        return Ok(());
    };
    write_generated(&root.join("kanade.kdl"), &render(NIRI, scheme.roles(tone))?)?;
    let updated = last_line(&text, NIRI_INCLUDE, true);
    if updated != text {
        atomic_write(&config, updated.as_bytes())?;
    }
    Ok(())
}

fn restore_niri(root: &Path) -> io::Result<()> {
    if !owns_export(&root.join("kanade.kdl"))? {
        return Ok(());
    }
    let config = root.join("config.kdl");
    if let Some(text) = read_regular(&config)? {
        let updated = last_line(&text, NIRI_INCLUDE, false);
        if updated != text {
            atomic_write(&config, updated.as_bytes())?;
        }
    }
    remove_generated(&root.join("kanade.kdl")).map(drop)
}

// Umbriel's colors and borders through a file config.toml includes via include.optional
fn apply_umbriel_to(root: &Path, scheme: &Scheme, tone: Tone) -> io::Result<()> {
    let config = root.join("config.toml");
    let Some(text) = read_regular(&config)? else {
        return Ok(());
    };
    write_generated(
        &root.join("kanade.toml"),
        &render(UMBRIEL, scheme.roles(tone))?,
    )?;
    let updated = umbriel_include(&text, true);
    if updated != text {
        atomic_write(&config, updated.as_bytes())?;
    }
    Ok(())
}

fn restore_umbriel_from(root: &Path) -> io::Result<()> {
    if !owns_export(&root.join("kanade.toml"))? {
        return Ok(());
    }
    let config = root.join("config.toml");
    if let Some(text) = read_regular(&config)? {
        let updated = umbriel_include(&text, false);
        if updated != text {
            atomic_write(&config, updated.as_bytes())?;
        }
    }
    remove_generated(&root.join("kanade.toml")).map(drop)
}

// safely injects or removes include.optional.files = ["kanade.toml"]
pub(super) fn umbriel_include(text: &str, present: bool) -> String {
    use toml_edit::{Array, DocumentMut, Item, Table, Value};

    let Ok(mut doc) = text.parse::<DocumentMut>() else {
        return text.to_owned();
    };

    let kanade_entry = "kanade.toml";

    if present {
        // If include.optional.files already contains "kanade.toml", nothing to do
        if let Some(files) = doc
            .get("include")
            .and_then(|i| i.get("optional"))
            .and_then(|o| o.get("files"))
            .and_then(|f| f.as_array())
            && files.iter().any(|v| v.as_str() == Some(kanade_entry))
        {
            return text.to_owned();
        }

        // If include.optional table exists, add "kanade.toml" to its files array
        if let Some(include_item) = doc.get_mut("include") {
            if let Some(opt_item) = include_item.get_mut("optional") {
                if let Some(files_item) = opt_item.get_mut("files") {
                    if let Some(arr) = files_item.as_array_mut() {
                        arr.push(kanade_entry);
                        return doc.to_string();
                    }
                } else if let Some(opt_table) = opt_item.as_table_mut() {
                    let mut arr = Array::new();
                    arr.push(kanade_entry);
                    opt_table.insert("files", Item::Value(Value::Array(arr)));
                    return doc.to_string();
                }
            } else if let Some(include_table) = include_item.as_table_mut() {
                let mut opt_table = Table::new();
                let mut arr = Array::new();
                arr.push(kanade_entry);
                opt_table.insert("files", Item::Value(Value::Array(arr)));
                include_table.insert("optional", Item::Table(opt_table));
                return doc.to_string();
            }
        }

        // Otherwise, cleanly append [include.optional]\nfiles = ["kanade.toml"]
        let mut updated = text.to_string();
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        if !updated.is_empty() && !updated.ends_with("\n\n") {
            updated.push('\n');
        }
        updated.push_str("[include.optional]\nfiles = [\"kanade.toml\"]\n");
        updated
    } else {
        // Restore: remove "kanade.toml"
        let appended_block = "\n[include.optional]\nfiles = [\"kanade.toml\"]\n";
        if let Some(idx) = text.rfind(appended_block) {
            let before = &text[..idx];
            let after = &text[idx + appended_block.len()..];
            if after.is_empty() {
                let mut res = before.to_string();
                if !res.is_empty() && !res.ends_with('\n') {
                    res.push('\n');
                }
                return res;
            }
        }
        let appended_block_bare = "[include.optional]\nfiles = [\"kanade.toml\"]\n";
        if text.trim() == appended_block_bare.trim() {
            return String::new();
        }

        let mut has_other_files = false;
        let mut removed = false;

        if let Some(include_item) = doc.get_mut("include")
            && let Some(opt_item) = include_item.get_mut("optional")
        {
            if let Some(files_item) = opt_item.get_mut("files")
                && let Some(arr) = files_item.as_array_mut()
            {
                let mut i = 0;
                while i < arr.len() {
                    if arr.get(i).and_then(|v| v.as_str()) == Some(kanade_entry) {
                        arr.remove(i);
                        removed = true;
                    } else {
                        i += 1;
                    }
                }
                has_other_files = !arr.is_empty();
            }
            if !has_other_files
                && removed
                && let Some(opt_table) = opt_item.as_table_mut()
            {
                opt_table.remove("files");
                if opt_table.is_empty()
                    && let Some(include_table) = include_item.as_table_mut()
                {
                    include_table.remove("optional");
                    if include_table.is_empty() {
                        doc.remove("include");
                    }
                }
            }
        }

        if removed {
            doc.to_string()
        } else {
            let mut kept_lines: Vec<String> = Vec::new();
            let mut skipped = false;
            for line in text.lines() {
                let trimmed = line.trim();
                if trimmed == "include.optional.files = [\"kanade.toml\"]"
                    || trimmed == "files = [\"kanade.toml\"]"
                {
                    skipped = true;
                    continue;
                }
                kept_lines.push(line.to_string());
            }
            if skipped {
                let mut res = kept_lines.join("\n");
                if !res.is_empty() {
                    res.push('\n');
                }
                res
            } else {
                text.to_owned()
            }
        }
    }
}

// kitty's colors through a file kitty.conf includes, then each running kitty told to reload
fn apply_kitty(root: &Path, scheme: &Scheme, tone: Tone) -> io::Result<()> {
    let config = root.join("kitty.conf");
    let Some((target, text)) = read_config(&config)? else {
        return Ok(());
    };
    let mut colors = render(KITTY, &kitty_roles(scheme, tone))?;
    if tone == Tone::Light && !kitty_sets_option(&text, "text_fg_override_threshold") {
        if !colors.ends_with('\n') {
            colors.push('\n');
        }
        colors.push_str("text_fg_override_threshold ");
        colors.push_str(crate::theme::KITTY_LIGHT_FG_OVERRIDE);
        colors.push('\n');
    }
    let mut changed = write_generated(&root.join("kanade.conf"), &colors)?;
    let updated = last_line(&text, KITTY_INCLUDE, true);
    if updated != text {
        atomic_write(&target, updated.as_bytes())?;
        changed = true;
    }
    if changed {
        reload_kittys();
    }
    Ok(())
}

fn kitty_sets_option(text: &str, key: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim();
        !trimmed.starts_with('#') && trimmed.split_whitespace().next() == Some(key)
    })
}

fn restore_kitty(root: &Path) -> io::Result<()> {
    if !owns_export(&root.join("kanade.conf"))? {
        return Ok(());
    }
    let config = root.join("kitty.conf");
    let mut changed = false;
    if let Some((target, text)) = read_config(&config)? {
        let updated = last_line(&text, KITTY_INCLUDE, false);
        if updated != text {
            atomic_write(&target, updated.as_bytes())?;
            changed = true;
        }
    }
    changed |= remove_generated(&root.join("kanade.conf"))?;
    if changed {
        reload_kittys();
    }
    Ok(())
}

fn kitty_roles(scheme: &Scheme, tone: Tone) -> BTreeMap<String, String> {
    let mut roles = scheme.roles(tone).clone();
    if tone == Tone::Light {
        roles.insert(
            "ansi_white".into(),
            crate::theme::KITTY_LIGHT_ANSI_WHITE.into(),
        );
    }
    roles
}

// SIGUSR1 to each of the user's kittys old enough to handle it
fn reload_kittys() {
    if cfg!(test) {
        return;
    }
    let Ok(entries) = fs::read_dir("/proc") else {
        return;
    };
    let uptime = fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok());
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let path = entry.path();
        if fs::read_to_string(path.join("comm")).ok().as_deref() != Some("kitty\n") {
            continue;
        }
        // the start time, in ticks since boot, is the 22nd field, the 20th after the
        // parenthesized name, which may hold spaces
        let started = fs::read_to_string(path.join("stat")).ok().and_then(|stat| {
            let (_, fields) = stat.rsplit_once(')')?;
            fields.split_whitespace().nth(19)?.parse::<u64>().ok()
        });
        let old = match (uptime, started) {
            (Some(uptime), Some(started)) => {
                uptime - (started / clock::USER_HZ) as f64 >= KITTY_STARTING as f64
            }
            _ => false,
        };
        if old && let Err(error) = clock::user_signal(pid) {
            eprintln!("kanade: could not tell kitty {pid} to reload: {error}");
        }
    }
}

// `text` with `line` as its last line, or without it; the rest kept byte for byte
fn last_line(text: &str, line: &str, present: bool) -> String {
    let mut kept: String = text
        .split_inclusive('\n')
        .filter(|kept| kept.trim() != line)
        .collect();
    if present {
        if !kept.is_empty() && !kept.ends_with('\n') {
            kept.push('\n');
        }
        kept.push_str(line);
        kept.push('\n');
    }
    kept
}

// a style that draws the qt*ct palette, for one that ignores it (Kvantum draws its own theme)
pub(super) fn palette_style(major: QtMajor) -> &'static str {
    if major == QtMajor::Qt6 && darkly_installed() {
        "Darkly"
    } else {
        "Fusion"
    }
}

fn darkly_installed() -> bool {
    env::var_os("QT_PLUGIN_PATH")
        .map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain(
            [
                "/usr/lib/qt6/plugins",
                "/usr/lib64/qt6/plugins",
                "/usr/lib/x86_64-linux-gnu/qt6/plugins",
            ]
            .map(PathBuf::from),
        )
        .any(|root| root.join("styles/darkly6.so").is_file())
}

pub(super) fn apply_pywalfox(scheme: &Scheme, tone: Tone, state: &mut SyncState) -> io::Result<()> {
    let palette = pywalfox_palette(scheme)?;
    let file = json!({
        "tone": tone.name(),
        "wallpaper": scheme.wallpaper,
        "colors": palette,
    });
    let Some(path) = pywalfox::colors_path() else {
        return Ok(());
    };
    let bytes = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    if fs::read(&path).ok().as_deref() != Some(bytes.as_slice()) {
        atomic_write(&path, &bytes)?;
    }

    let Some(manifest) = pywalfox::manifest_path() else {
        return Ok(());
    };
    let host = host_path(env::current_exe()?);
    let bytes = serde_json::to_vec_pretty(&pywalfox::manifest(&host)).map_err(io::Error::other)?;
    match read_regular(&manifest)? {
        Some(text) if text.as_bytes() == bytes => return Ok(()),
        // Pywalfox's own host, kept to put back when sync goes off
        Some(text) if !pywalfox::owns_manifest(&text) => {
            state.pywalfox_manifest = Some(text);
            save_state(state).map_err(io::Error::other)?;
        }
        _ => {}
    }
    atomic_write(&manifest, &bytes)
}

// the path Linux gives a binary replaced while it runs, as by an install, ends in " (deleted)";
// the browser should start the new one at that path
fn host_path(exe: PathBuf) -> PathBuf {
    match exe
        .to_str()
        .and_then(|path| path.strip_suffix(" (deleted)"))
    {
        Some(path) => PathBuf::from(path),
        None => exe,
    }
}

pub(super) fn restore_pywalfox(state: &mut SyncState) -> io::Result<()> {
    if let Some(manifest) = pywalfox::manifest_path()
        && read_regular(&manifest)?.is_some_and(|text| pywalfox::owns_manifest(&text))
    {
        match &state.pywalfox_manifest {
            Some(before) => atomic_write(&manifest, before.as_bytes())?,
            None => fs::remove_file(&manifest)?,
        }
    }
    state.pywalfox_manifest = None;
    save_state(state).map_err(io::Error::other)?;
    let Some(path) = pywalfox::colors_path() else {
        return Ok(());
    };
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

// Pywal's 16 colors as Pywalfox reads them: its dark template takes 0, 8, 10, 13 and 15, its
// light one 3, 5 and 7, and it derives lighter backgrounds and text from 0 and 7
fn pywalfox_palette(scheme: &Scheme) -> io::Result<Vec<String>> {
    let dark = |role: &str| role_color(&scheme.dark, role);
    let light = |role: &str| role_color(&scheme.light, role);
    [
        dark("surface"),
        dark("error"),
        dark("secondary"),
        light("primary"),
        dark("primary_container"),
        light("tertiary"),
        dark("tertiary_container"),
        light("surface_container"),
        dark("outline"),
        dark("error"),
        dark("primary"),
        dark("secondary"),
        dark("primary_container"),
        dark("tertiary"),
        dark("secondary_container"),
        dark("on_surface"),
    ]
    .into_iter()
    .collect()
}

fn radius(roles: &BTreeMap<String, String>) -> u8 {
    roles
        .get("kanade_radius")
        .and_then(|value| value.strip_suffix("px"))
        .and_then(|value| value.parse().ok())
        .unwrap_or(10)
}

fn role_color(roles: &BTreeMap<String, String>, role: &str) -> io::Result<String> {
    if role == "kanade_radius" {
        return Ok(format!("{}px", radius(roles)));
    }
    roles.get(role).cloned().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Matugen did not provide colors.{role}"),
        )
    })
}

fn obs_theme_text(scheme: &Scheme, tone: Tone) -> io::Result<String> {
    let mut roles = scheme.roles(tone).clone();
    roles.insert(
        String::from("obs_dark"),
        String::from(match tone {
            Tone::Dark => "true",
            Tone::Light => "false",
        }),
    );
    let mut text = render(OBS, &roles)?;
    if tone == Tone::Light {
        text.push_str(&render(OBS_LIGHT, &roles)?);
    }
    Ok(text)
}

fn apply_obs_to(
    root: &Path,
    scheme: &Scheme,
    tone: Tone,
    state: &mut SyncState,
    save: impl Fn(&SyncState) -> Result<(), String>,
) -> io::Result<()> {
    if !root.is_dir() {
        return Ok(());
    }
    let user_ini = root.join("user.ini");
    let original = read_regular(&user_ini)?.unwrap_or_default();
    let theme_path = root.join("themes/Kanade.ovt");
    write_generated(&theme_path, &obs_theme_text(scheme, tone)?)?;

    let current = ini_value(&original, "Appearance", "Theme");
    let mut saved = state.obs_theme.clone().unwrap_or_else(|| SavedValue {
        before: current.clone(),
        applied: current
            .clone()
            .unwrap_or_else(|| String::from(OBS_THEME_ID)),
        pending: None,
    });
    begin_saved_update(&mut saved, current, OBS_THEME_ID);
    let updated = ini_set(&original, "Appearance", "Theme", OBS_THEME_ID);
    state.obs_theme = Some(saved);
    save(state).map_err(io::Error::other)?;
    if updated != original || !user_ini.exists() {
        atomic_write(&user_ini, updated.as_bytes())?;
    }
    if let Some(saved) = state.obs_theme.as_mut() {
        commit_saved_update(saved, OBS_THEME_ID);
    }
    save(state).map_err(io::Error::other)
}

fn restore_obs_from(
    root: &Path,
    state: &mut SyncState,
    save: impl Fn(&SyncState) -> Result<(), String>,
) -> io::Result<()> {
    let theme_path = root.join("themes/Kanade.ovt");
    if root.is_dir() {
        remove_generated(&theme_path)?;
    }
    let Some(saved) = state.obs_theme.clone() else {
        return Ok(());
    };
    let user_ini = root.join("user.ini");
    let Some(original) = read_regular(&user_ini)? else {
        state.obs_theme = None;
        return save(state).map_err(io::Error::other);
    };
    let mut updated = original.clone();
    restore_ini_value(&mut updated, "Appearance", "Theme", &saved);
    if updated != original {
        atomic_write(&user_ini, updated.as_bytes())?;
    }
    state.obs_theme = None;
    save(state).map_err(io::Error::other)
}

// `{{role}}` replaced by its color; a role Matugen did not give is an error, not an empty color
fn render(template: &str, roles: &BTreeMap<String, String>) -> io::Result<String> {
    let mut rendered = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        rendered.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find("}}").ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "unterminated template role")
        })?;
        rendered.push_str(&role_color(roles, after[..end].trim())?);
        rest = &after[end + 2..];
    }
    rendered.push_str(rest);
    Ok(rendered)
}

// the user's gtk.css with Kanade's import after its own imports (CSS takes imports first), or
// without it; the rest of the file kept byte for byte
fn gtk_import(text: &str, present: bool) -> String {
    let mut lines: Vec<String> = text
        .split_inclusive('\n')
        .filter(|line| line.trim() != GTK_IMPORT)
        .map(String::from)
        .collect();
    if present {
        let at = lines
            .iter()
            .rposition(|line| line.trim_start().starts_with("@import"))
            .map_or(0, |last| last + 1);
        if at > 0 && !lines[at - 1].ends_with('\n') {
            lines[at - 1].push('\n');
        }
        lines.insert(at, format!("{GTK_IMPORT}\n"));
    }
    lines.concat()
}

// whether it wrote
fn write_generated(path: &Path, text: &str) -> io::Result<bool> {
    match read_regular(path)? {
        Some(current) if current == text => Ok(false),
        Some(current) if !generated(&current) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("left {} alone because it is not Kanade's", path.display()),
        )),
        _ => atomic_write(path, text.as_bytes()).map(|()| true),
    }
}

// A matching include can belong to the user, even when sync has never run.
fn owns_export(path: &Path) -> io::Result<bool> {
    Ok(read_regular(path)?.is_some_and(|text| generated(&text)))
}

// whether it removed
fn remove_generated(path: &Path) -> io::Result<bool> {
    match read_regular(path)? {
        Some(current) if generated(&current) => fs::remove_file(path).map(|()| true),
        _ => Ok(false),
    }
}

fn generated(text: &str) -> bool {
    text.lines()
        .next()
        .is_some_and(|line| line.contains(HEADER))
}

// a regular file's resolved path and text, None when missing; follows symlinks to regular
// files so dotfiles links stay intact, while dangling or non-file targets are errors
fn read_config(path: &Path) -> io::Result<Option<(PathBuf, String)>> {
    let target = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            fs::canonicalize(path).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} could not be resolved: {error}", path.display()),
                )
            })?
        }
        Ok(_) => path.to_path_buf(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let metadata = fs::metadata(&target)?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", target.display()),
        ));
    }
    fs::read_to_string(&target).map(|text| Some((target, text)))
}

// a regular file's text, None when missing; a symlink or other file is an error
fn read_regular(path: &Path) -> io::Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not a regular file", path.display()),
            ))
        }
        Ok(_) => fs::read_to_string(path).map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gtk_import_goes_after_the_users_imports_and_leaves_the_rest_intact() {
        let original = "@import 'colors.css';\n@import url(\"libadwaita.css\");\n\n.title { font-weight: bold; }\n";
        let added = gtk_import(original, true);
        assert_eq!(
            added,
            format!(
                "@import 'colors.css';\n@import url(\"libadwaita.css\");\n{GTK_IMPORT}\n\n.title {{ font-weight: bold; }}\n"
            )
        );
        assert_eq!(gtk_import(&added, true), added);
        assert_eq!(gtk_import(&added, false), original);

        let bare = "window { color: red; }";
        assert_eq!(gtk_import(&gtk_import(bare, true), false), bare);
        let imports_only = "@import 'a.css';";
        assert_eq!(
            gtk_import(&gtk_import(imports_only, true), false),
            "@import 'a.css';\n"
        );
        assert_eq!(gtk_import("", true), format!("{GTK_IMPORT}\n"));
    }

    #[test]
    fn include_line_goes_last_once_and_leaves_the_users_config_intact() {
        let original = "layout {\n    gaps 4\n}\n\n// end";
        let added = last_line(original, NIRI_INCLUDE, true);
        assert_eq!(added, format!("{original}\n{NIRI_INCLUDE}\n"));
        assert_eq!(last_line(&added, NIRI_INCLUDE, true), added);
        assert_eq!(
            last_line(&added, NIRI_INCLUDE, false),
            format!("{original}\n")
        );

        let earlier = format!("{KITTY_INCLUDE}\nfont_size 14\n");
        assert_eq!(
            last_line(&earlier, KITTY_INCLUDE, true),
            format!("font_size 14\n{KITTY_INCLUDE}\n")
        );
        assert_eq!(
            last_line("", KITTY_INCLUDE, true),
            format!("{KITTY_INCLUDE}\n")
        );
    }

    pub(super) fn sample_roles() -> BTreeMap<String, String> {
        [
            "ansi_black",
            "ansi_bright_black",
            "ansi_white",
            "ansi_bright_white",
            "breeze_neutral",
            "breeze_positive",
            "disabled_text",
            "primary_text",
            "background",
            "error",
            "error_container",
            "inverse_on_surface",
            "inverse_primary",
            "inverse_surface",
            "on_background",
            "on_error",
            "on_error_container",
            "on_primary",
            "on_primary_container",
            "on_secondary",
            "on_secondary_container",
            "on_surface",
            "on_surface_variant",
            "on_tertiary",
            "on_tertiary_container",
            "outline",
            "outline_variant",
            "primary",
            "primary_container",
            "scrim",
            "secondary",
            "secondary_container",
            "shadow",
            "surface",
            "surface_bright",
            "surface_container",
            "surface_container_high",
            "surface_container_highest",
            "surface_container_low",
            "surface_container_lowest",
            "surface_dim",
            "surface_tint",
            "surface_variant",
            "tertiary",
            "tertiary_container",
        ]
        .map(|role| (role.to_owned(), String::from("#123456")))
        .into_iter()
        .chain(
            ["red", "green", "yellow", "blue", "magenta", "cyan"]
                .into_iter()
                .flat_map(|hue| {
                    [
                        format!("ansi_bright_{hue}"),
                        format!("kanade_{hue}"),
                        format!("on_kanade_{hue}_container"),
                    ]
                })
                .map(|role| (role, String::from("#654321"))),
        )
        .collect()
    }

    #[test]
    fn shipped_templates_render_from_matugen_roles() {
        let roles = sample_roles();
        for template in [GTK, QT, KDE, NIRI, UMBRIEL] {
            let rendered = render(template, &roles).unwrap();
            assert!(generated(&rendered));
            assert!(!rendered.contains("{{"));
        }
        let scheme = Scheme {
            wallpaper: PathBuf::new(),
            dark: roles.clone(),
            light: roles.clone(),
        };
        for tone in [Tone::Dark, Tone::Light] {
            let rendered = render(KITTY, &kitty_roles(&scheme, tone)).unwrap();
            assert!(generated(&rendered));
            assert!(!rendered.contains("{{"));
            let obs = obs_theme_text(&scheme, tone).unwrap();
            assert!(generated(&obs));
            assert!(!obs.contains("{{"));
            assert!(obs.contains("id: 'kanade.theme';"));
            assert!(obs.contains("extends: 'com.obsproject.Yami';"));
            assert!(obs.contains(if tone == Tone::Dark {
                "dark: 'true';"
            } else {
                "dark: 'false';"
            }));
            assert!(obs.contains("color: #123456;"));
            assert!(obs.contains("--palette_highlightedText: #123456;"));
            assert_eq!(obs.matches('{').count(), obs.matches('}').count());
            assert_eq!(obs.contains("theme:Light/"), tone == Tone::Light);
        }
        assert!(render("{{missing}}", &roles).is_err());
    }

    #[test]
    fn obs_sync_restores_previous_theme_protects_edits_and_refuses_symlinks() {
        use std::os::unix::fs::symlink;

        let root = env::temp_dir().join(format!("kanade-obs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let obs = root.join("obs-studio");
        let scheme = kitty_test_scheme();
        let mut state = SyncState::default();

        // Missing obs-studio/ directory is a no-op.
        apply_obs_to(&obs, &scheme, Tone::Dark, &mut state, |_| Ok(())).unwrap();
        assert!(!obs.exists());
        assert!(state.obs_theme.is_none());

        fs::create_dir_all(&obs).unwrap();
        let user_ini = obs.join("user.ini");
        let original = "[General]\nName=Test\n\n[Appearance]\nTheme=com.obsproject.Yami.Light\n";
        fs::write(&user_ini, original).unwrap();

        apply_obs_to(&obs, &scheme, Tone::Dark, &mut state, |_| Ok(())).unwrap();
        let theme_file = obs.join("themes/Kanade.ovt");
        assert!(generated(&fs::read_to_string(&theme_file).unwrap()));
        assert_eq!(
            ini_value(&fs::read_to_string(&user_ini).unwrap(), "Appearance", "Theme").as_deref(),
            Some(OBS_THEME_ID)
        );
        assert!(fs::read_to_string(&user_ini).unwrap().contains("Name=Test"));

        // Restore puts back com.obsproject.Yami.Light and removes Kanade.ovt.
        restore_obs_from(&obs, &mut state, |_| Ok(())).unwrap();
        assert!(!theme_file.exists());
        assert_eq!(fs::read_to_string(&user_ini).unwrap(), original);
        assert!(state.obs_theme.is_none());

        // User switching Theme manually is left intact on restore.
        apply_obs_to(&obs, &scheme, Tone::Light, &mut state, |_| Ok(())).unwrap();
        let manual = original.replace("Yami.Light", "Yami.Grey");
        fs::write(&user_ini, &manual).unwrap();
        restore_obs_from(&obs, &mut state, |_| Ok(())).unwrap();
        assert!(!theme_file.exists());
        assert_eq!(fs::read_to_string(&user_ini).unwrap(), manual);

        // Symlinked user.ini is refused without creating Kanade.ovt.
        let target = root.join("real-user.ini");
        fs::write(&target, original).unwrap();
        fs::remove_file(&user_ini).unwrap();
        symlink(&target, &user_ini).unwrap();
        assert!(apply_obs_to(&obs, &scheme, Tone::Dark, &mut state, |_| Ok(())).is_err());
        assert!(!theme_file.exists());
        assert_eq!(fs::read_to_string(&target).unwrap(), original);

        // Legacy appearance-sync.json without obs_theme deserializes cleanly.
        let parsed: SyncState = serde_json::from_str("{}").unwrap();
        assert!(parsed.obs_theme.is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn umbriel_include_injects_and_restores_cleanly() {
        let base = "[general]\nautostart = [\"kanade\"]\n";
        let injected = umbriel_include(base, true);
        assert!(injected.contains("[include.optional]"));
        assert!(injected.contains("files = [\"kanade.toml\"]"));

        // Injecting again is idempotent
        assert_eq!(umbriel_include(&injected, true), injected);

        // Restoring removes the injected include cleanly
        let restored = umbriel_include(&injected, false);
        assert_eq!(restored.trim(), base.trim());

        // Array with existing files
        let with_user = "[include.optional]\nfiles = [\"user.toml\"]\n";
        let user_injected = umbriel_include(with_user, true);
        assert!(user_injected.contains("\"user.toml\""));
        assert!(user_injected.contains("\"kanade.toml\""));
        let user_restored = umbriel_include(&user_injected, false);
        assert!(user_restored.contains("\"user.toml\""));
        assert!(!user_restored.contains("\"kanade.toml\""));
    }

    #[test]
    fn umbriel_appearance_apply_and_restore_cycle() {
        let temp_dir = std::env::temp_dir().join(format!(
            "kanade-test-umbriel-appearance-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        let config_path = temp_dir.join("config.toml");
        let kanade_path = temp_dir.join("kanade.toml");
        fs::write(&config_path, "[general]\nautostart = [\"kanade\"]\n").unwrap();

        let roles: BTreeMap<String, String> = [
            "surface_container",
            "surface_container_highest",
            "surface_variant",
            "surface",
            "on_surface",
            "on_surface_variant",
            "on_primary",
            "on_error",
            "primary",
            "secondary",
            "tertiary",
            "error",
            "outline_variant",
        ]
        .into_iter()
        .map(|r| (r.to_string(), "#123456".to_string()))
        .collect();

        let scheme = Scheme {
            wallpaper: PathBuf::new(),
            dark: roles.clone(),
            light: roles,
        };

        // Apply
        apply_umbriel_to(&temp_dir, &scheme, Tone::Dark).unwrap();
        assert!(kanade_path.is_file());
        let kanade_content = fs::read_to_string(&kanade_path).unwrap();
        assert!(kanade_content.contains(HEADER));
        assert!(kanade_content.contains("[colors]"));
        assert!(kanade_content.contains("[colors.border]"));

        let updated_config = fs::read_to_string(&config_path).unwrap();
        assert!(updated_config.contains("kanade.toml"));

        // Restore
        restore_umbriel_from(&temp_dir).unwrap();
        assert!(!kanade_path.exists());
        let restored_config = fs::read_to_string(&config_path).unwrap();
        assert!(!restored_config.contains("kanade.toml"));

        let _ = fs::remove_dir_all(&temp_dir);
    }

    fn kitty_test_scheme() -> Scheme {
        let dark = sample_roles();
        let light = dark.clone();
        Scheme {
            wallpaper: PathBuf::new(),
            dark,
            light,
        }
    }

    #[test]
    fn kitty_symlink_with_include_writes_kanade_conf_and_keeps_symlink() {
        use std::os::unix::fs::symlink;

        let base = env::temp_dir().join(format!("kanade-kitty-sym-inc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("config");
        let dotfiles = base.join("dotfiles");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&dotfiles).unwrap();

        let target = dotfiles.join("kitty.conf");
        let original = format!("font_size 12\ndim_opacity 0.9\n{KITTY_INCLUDE}\n");
        fs::write(&target, &original).unwrap();
        let link = root.join("kitty.conf");
        symlink(&target, &link).unwrap();

        apply_kitty(&root, &kitty_test_scheme(), Tone::Dark).unwrap();

        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), original);
        assert!(fs::read_to_string(root.join("kanade.conf")).unwrap().contains(HEADER));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn kitty_symlink_missing_include_updates_target_and_keeps_symlink() {
        use std::os::unix::fs::symlink;

        let base = env::temp_dir().join(format!("kanade-kitty-sym-add-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("config");
        let dotfiles = base.join("dotfiles");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&dotfiles).unwrap();

        let target = dotfiles.join("kitty.conf");
        let original = "font_size 12\n";
        fs::write(&target, original).unwrap();
        let link = root.join("kitty.conf");
        symlink(&target, &link).unwrap();

        apply_kitty(&root, &kitty_test_scheme(), Tone::Dark).unwrap();

        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            format!("{original}{KITTY_INCLUDE}\n")
        );

        restore_kitty(&root).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), original);
        assert!(!root.join("kanade.conf").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn kitty_symlink_to_directory_or_dangling_target_is_rejected() {
        use std::os::unix::fs::symlink;

        let base = env::temp_dir().join(format!("kanade-kitty-sym-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("config");
        let dir_target = base.join("not-a-file");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&dir_target).unwrap();

        let link = root.join("kitty.conf");
        symlink(&dir_target, &link).unwrap();
        let err = apply_kitty(&root, &kitty_test_scheme(), Tone::Dark).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());

        fs::remove_file(&link).unwrap();
        symlink(base.join("missing.conf"), &link).unwrap();
        let err = apply_kitty(&root, &kitty_test_scheme(), Tone::Dark).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn kitty_generated_kanade_conf_symlink_is_still_rejected() {
        use std::os::unix::fs::symlink;

        let base = env::temp_dir().join(format!("kanade-kitty-gen-sym-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("config");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("kitty.conf"), "font_size 12\n").unwrap();
        let target = base.join("decoy.conf");
        fs::write(&target, "keep").unwrap();
        let generated_link = root.join("kanade.conf");
        symlink(&target, &generated_link).unwrap();

        let err = apply_kitty(&root, &kitty_test_scheme(), Tone::Dark).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        assert!(fs::symlink_metadata(&generated_link).unwrap().file_type().is_symlink());

        let _ = fs::remove_dir_all(&base);
    }
}
