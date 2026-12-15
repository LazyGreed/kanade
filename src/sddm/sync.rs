//! SDDM setup, backdrop sync, locking, and atomic overlay writes.

use std::fmt::Write as _;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rustix::fs::OFlags;
use rustix::process::getuid;

use super::class;
use super::config_ini::theme_ok;
use super::overlay::{install_own, make_data, make_dir, point_sddm};
use super::picture::{backdrop, largest_output};
use super::status::{data_ready, fail, reads, sizes, theme_state};
use super::{OWN, Where};
use crate::atomic::{self, Mode};
use crate::cli;
use crate::config::{self, Config};
use crate::look::SddmBackground;
use crate::sources::wallpaper;

// ---- the commands

pub(super) struct Wanted {
    pub(super) theme: String,
    pub(super) background: SddmBackground,
    pub(super) path: Option<PathBuf>,
    pub(super) blur: u32,
    pub(super) dim: u32,
}

impl Wanted {
    pub(super) fn of(config: &Config) -> Result<Wanted, String> {
        let theme = config.sddm_theme.clone().unwrap_or_else(|| OWN.to_owned());

        if !theme_ok(&theme) {
            return Err(format!(
                "sddm.theme {theme}: a theme's directory name, letters, digits, _ . and -"
            ));
        }

        Ok(Wanted {
            theme,
            background: config.sddm_background,
            path: config.sddm_background_path.as_ref().map(PathBuf::from),
            blur: config.sddm_blur,
            dim: config.sddm_dim,
        })
    }
}

/*
 * holds the lock that makes the commands writing the overlay take turns (`kanade sddm sync`, the
 * shell following the wallpaper, `use` and `enable`) until the guard drops. A blocking exclusive
 * flock on a file in the user's state directory, never one in the overlay, which the login screen's
 * user reads. Not a link: the file is opened without following one
 */
pub(super) fn hold(w: &Where) -> Result<Option<File>, String> {
    let Some(path) = &w.lock else {
        return Ok(None);
    };
    let said = |error: io::Error| format!("{}: {error}", class::plain(&path.display().to_string()));

    if let Some(dir) = path.parent() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(said)?;
    }

    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(OFlags::NOFOLLOW.bits() as i32)
        .open(path)
        .map_err(said)?;
    file.lock().map_err(said)?;

    Ok(Some(file))
}

// runs `write` holding the lock, so two writers of the overlay take turns
pub(super) fn locked<T>(w: &Where, write: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let _held = hold(w)?;

    write()
}

pub(super) fn source_of(want: &Wanted) -> Option<PathBuf> {
    match want.background {
        SddmBackground::Wallpaper => wallpaper::showing_now(),
        SddmBackground::Path => want.path.clone(),
        SddmBackground::Solid | SddmBackground::None => None,
    }
}

pub fn setup() -> ExitCode {
    if getuid().as_raw() != 0 {
        return fail("`kanade sddm setup` must run as root");
    }
    let w = Where::here();
    match install_own(&w) {
        Ok(()) => cli::print(
            "Kanade SDDM theme installed root-owned. Run `kanade sddm status` as your desktop user to check the data directory and SDDM configuration, then `kanade sddm sync` to refresh the backdrop.\n",
            ExitCode::SUCCESS,
        ),
        Err(error) => fail(&error),
    }
}

pub fn sync() -> ExitCode {
    let w = Where::here();
    let config = config::get();
    let done = locked(&w, || {
        let mut text = apply(&w, &config, source_of, largest_output)?;

        text.push_str(&pointing(&w, &Wanted::of(&config)?.theme)?);
        Ok(text)
    });

    match done {
        Ok(text) => cli::print(&text, ExitCode::SUCCESS),
        Err(error) => fail(&error),
    }
}

/*
 * whether `path` may be replaced by a picture: absent, or a plain file with no other name. A
 * link would send the write (or the user's idea of the file) somewhere else, and a file with other
 * names is one the user did not make for this
 */
pub(crate) fn plain_target(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(format!(
            "{} is a symbolic link; remove it, and Kanade writes the file",
            class::plain(&path.display().to_string())
        )),
        Ok(meta) if !meta.is_file() => Err(format!(
            "{} is not a file",
            class::plain(&path.display().to_string())
        )),
        Ok(meta) if meta.nlink() > 1 => Err(format!(
            "{} has {} names (a hard link); remove it, and Kanade writes the file",
            class::plain(&path.display().to_string()),
            meta.nlink()
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "{}: {error}",
            class::plain(&path.display().to_string())
        )),
    }
}

// the picture at `path`, replaced whole: what the login screen reads is never half written
pub(crate) fn put_picture(path: &Path, bytes: &[u8]) -> Result<(), String> {
    plain_target(path)?;

    atomic::write(path, bytes, Mode::Exactly(0o644))
        .map_err(|error| format!("{}: {error}", class::plain(&path.display().to_string())))
}

// Both wallpaper following and manual sync require the same trusted installation.
pub(super) fn ready(w: &Where) -> Result<(), String> {
    let state = theme_state(w, OWN);
    if state != "current" {
        return Err(format!(
            "{}: {state}. Run `kanade sddm setup` as root, then follow `kanade sddm status` as your desktop user",
            w.prefix().display()
        ));
    }

    let data = w.data();
    if matches!(fs::symlink_metadata(&data), Err(error) if error.kind() == io::ErrorKind::NotFound)
        && let Err(error) = make_dir(&data)
    {
        return Err(format!(
            "{}: {error}; as root: {}",
            data.display(),
            make_data(w)
        ));
    }
    data_ready(&data)
        .map_err(|error| format!("{error}; follow `kanade sddm status` as your desktop user"))?;
    plain_target(&w.picture())
}

// User sync writes only the backdrop. Setup owns the theme and its configuration.
pub(super) fn apply(
    w: &Where,
    config: &Config,
    source: impl FnOnce(&Wanted) -> Option<PathBuf>,
    size: impl FnOnce() -> (u32, u32),
) -> Result<String, String> {
    let want = Wanted::of(config)?;
    w.text()?;
    if want.theme != OWN {
        return Err(String::from(
            "user sync supports only the root-installed kanade theme",
        ));
    }
    ready(w)?;
    let mut text = String::new();

    let bytes = match want.background {
        SddmBackground::Wallpaper => source(&want)
            .map(|path| backdrop(&path, size(), want.blur, want.dim))
            .transpose()?,
        SddmBackground::Path => {
            let path = source(&want).ok_or_else(|| {
                String::from("sddm.background is \"path\" but sddm.background_path is not set")
            })?;
            Some(backdrop(&path, size(), want.blur, want.dim)?)
        }
        SddmBackground::Solid | SddmBackground::None => None,
    };

    let shown = w.picture();
    match bytes {
        Some(bytes) => {
            put_picture(&shown, &bytes)?;
            let _ = writeln!(
                text,
                "picture: {} ({})",
                class::plain(&shown.display().to_string()),
                sizes(bytes.len() as u64)
            );
        }
        None => {
            plain_target(&shown)?;
            match fs::remove_file(&shown) {
                Ok(()) => {
                    let _ = writeln!(
                        text,
                        "picture: removed {}",
                        class::plain(&shown.display().to_string())
                    );
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    text.push_str("picture: none\n");
                }
                Err(error) => {
                    return Err(format!(
                        "{}: {error}",
                        class::plain(&shown.display().to_string())
                    ));
                }
            }
        }
    }

    Ok(text)
}

/*
 * whether SDDM reads the overlay's `theme` yet, in words: a line that it does, or why it does not
 * and the root command that makes it. `pointing` is what the commands that write the overlay end on
 */
pub(super) fn pointing(w: &Where, theme: &str) -> Result<String, String> {
    let prefix = w.text()?;
    let mut text = String::new();

    match reads(w, &prefix, theme) {
        Ok(()) => {
            let _ = writeln!(text, "SDDM reads the overlay, theme {theme}: enabled");
        }
        Err((why, writes)) => {
            for line in why {
                let _ = writeln!(text, "SDDM does not read it yet: {line}");
            }
            if writes {
                let _ = writeln!(text, "as root: {}", point_sddm(w, theme)?);
            }
        }
    }

    Ok(text)
}
