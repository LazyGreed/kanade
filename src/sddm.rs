//! `kanade sddm`: the login screen's look, written from the config by a command that runs without a
//! shell.
//!
//! SDDM reads its theme as the `sddm` user, so what it reads lives in a root-owned overlay, outside
//! `/usr/share`: `<prefix>/themes/<theme>` (for Kanade's own theme a copy of the one built into this
//! binary, for another a directory of links to the installed theme's files, both with a
//! `theme.conf.user` of Kanade's). The one mutable file, the backdrop, is deliberately outside the
//! overlay SDDM loads code from: `/<DATA>/backdrop.png`, a directory owned by the desktop user, which
//! is the only path the theme loads from outside its own tree. The prefix is made once,
//! by root; Kanade only prints those commands, never runs sudo and never writes outside what the
//! user owns.
//! The picture is a re-encoded, blurred and dimmed copy, so it holds none of the original's
//! metadata, and the login screen's user can read it: `sddm.sync` is off by default for that reason.

mod class;
mod commands;
mod config_ini;
mod follow;
mod overlay;
mod picture;
mod status;
mod sync;
#[cfg(test)]
mod tests;

#[cfg(test)]
use self::overlay::{qt_version_of, root_owned_read_only, set_qt_version};
pub use commands::{disable, enable, info, list, use_theme};
pub use follow::wallpaper_changed;
pub use overlay::configured_qt_version;
pub use status::{Status, Step, check_at_start, findings, overview, status};
pub use sync::{setup, sync};

use std::fs;
use std::path::{Path, PathBuf};

use self::config_ini::theme_ok;
#[cfg(test)]
use self::overlay::{install_own, make_dir};
use self::overlay::{modes, owned};
#[cfg(test)]
use self::picture::encode;
use self::picture::{backdrop, largest_output};
use self::status::{class_of, fail, gather, on_stderr, pointed, theme_state};
#[cfg(test)]
use self::sync::hold;
use self::sync::{Wanted, apply, locked, pointing, ready, source_of};
pub(crate) use self::sync::{plain_target, put_picture};
use crate::cli;
use crate::config::{self, Config};
use crate::look::SddmBackground;

// SDDM loads theme code only from this root-owned tree.
const PREFIX: &str = "usr/local/share/kanade-sddm";

// Mutable wallpaper data is kept outside every SDDM-loaded theme directory.
const DATA: &str = "usr/local/share/kanade-sddm-data";

// where themes are installed, which SDDM's `ThemeDir` defaults to
const INSTALLED: &str = "usr/share/sddm/themes";

// Kanade's own theme, by its directory name
const OWN: &str = "kanade";

/*
 * the root everything above is under, `/` but for a test (the hidden `KANADE_SDDM_ROOT`, an
 * absolute directory), so a run never touches `/usr/local` or `/etc`. Test-only by intent: it ships
 * in the binary so a root `kanade sddm setup` can install elsewhere for a test, and it is not a
 * supported way to run Kanade, which writes the real overlay when it is unset
 */
const ROOT: &str = "KANADE_SDDM_ROOT";

// Kanade's theme, as built into this binary: the same files as `dist/sddm/kanade`
const THEME: &[(&str, &str)] = &[
    (
        "metadata.desktop",
        include_str!("../dist/sddm/kanade/metadata.desktop"),
    ),
    ("theme.conf", include_str!("../dist/sddm/kanade/theme.conf")),
    ("Main.qml", include_str!("../dist/sddm/kanade/Main.qml")),
    (
        "Greeter.qml",
        include_str!("../dist/sddm/kanade/Greeter.qml"),
    ),
    ("Pill.qml", include_str!("../dist/sddm/kanade/Pill.qml")),
    ("Chip.qml", include_str!("../dist/sddm/kanade/Chip.qml")),
    ("Glyph.qml", include_str!("../dist/sddm/kanade/Glyph.qml")),
    ("Avatar.qml", include_str!("../dist/sddm/kanade/Avatar.qml")),
    ("Line.qml", include_str!("../dist/sddm/kanade/Line.qml")),
    (
        "TimeLine.qml",
        include_str!("../dist/sddm/kanade/TimeLine.qml"),
    ),
    (
        "CapsGlyph.qml",
        include_str!("../dist/sddm/kanade/CapsGlyph.qml"),
    ),
    (
        "Sanitize.js",
        include_str!("../dist/sddm/kanade/Sanitize.js"),
    ),
    ("LICENSE", include_str!("../dist/sddm/kanade/LICENSE")),
    ("NOTICE", include_str!("../dist/sddm/kanade/NOTICE")),
];

const USER: &str = "theme.conf.user";

// the SDDM config file Kanade prints a step for, last in /etc/sddm.conf.d by its name
const CONF: &str = "zz-kanade.conf";

// said of any theme but Kanade's, which is built to be read from here
const OTHER_THEMES: &str = "note: a theme other than kanade is best effort; one that imports from a sibling or parent directory or names /usr/share/sddm/themes paths may not work from the overlay (check `kanade sddm status`, and the login screen)";

// ---- where things are

struct Where {
    root: PathBuf,

    // the file whose lock makes the commands that write the overlay take turns, none without a
    // state directory (they then run unlocked)
    lock: Option<PathBuf>,
}

impl Where {
    fn here() -> Where {
        let overridden = std::env::var_os(ROOT)
            .map(PathBuf::from)
            .filter(|root| root.is_absolute());
        let home = std::env::var("HOME").ok();

        match overridden {
            // a test's: its lock is in its own root, so a test never waits on the user's shell
            Some(root) => {
                let lock = Some(root.join("kanade-sddm.lock"));

                Where { root, lock }
            }
            None => Where {
                root: PathBuf::from("/"),
                lock: config::base("XDG_STATE_HOME", ".local/state", home.as_deref())
                    .map(|dir| dir.join("kanade/sddm.lock")),
            },
        }
    }

    #[cfg(test)]
    fn under(root: PathBuf) -> Where {
        let lock = Some(root.join("kanade-sddm.lock"));

        Where { root, lock }
    }

    fn prefix(&self) -> PathBuf {
        self.root.join(PREFIX)
    }

    fn installed(&self, theme: &str) -> PathBuf {
        self.root.join(INSTALLED).join(theme)
    }

    fn overlay(&self, theme: &str) -> PathBuf {
        self.prefix().join("themes").join(theme)
    }

    fn data(&self) -> PathBuf {
        self.root.join(DATA)
    }

    fn picture(&self) -> PathBuf {
        self.data().join("backdrop.png")
    }

    // SDDM reads system drop-ins, local drop-ins, then /etc/sddm.conf; later entries win.
    // ASCII lowercase approximates Qt's locale-aware drop-in ordering.
    fn configs(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();

        for dir in ["usr/lib/sddm/sddm.conf.d", "etc/sddm.conf.d"] {
            let mut found: Vec<PathBuf> = fs::read_dir(self.root.join(dir))
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "conf"))
                .collect();

            found.sort_by_key(|path| path.file_name().map(|name| name.to_ascii_lowercase()));
            files.extend(found);
        }
        files.push(self.root.join("etc/sddm.conf"));

        files
    }

    // the file Kanade writes the `[Theme]` group to: named to be read after any other in its
    // directory, as a file like `theme.conf` is, since digits and most letters sort before `zz`
    fn ours(&self) -> PathBuf {
        self.root.join("etc/sddm.conf.d").join(CONF)
    }

    // whether SDDM reads `file` after Kanade's own, which then cannot outdo it by its name
    fn after_ours(&self, file: &Path) -> bool {
        let name = |path: &Path| path.file_name().map(|name| name.to_ascii_lowercase());

        file == self.root.join("etc/sddm.conf")
            || (file.parent() == self.ours().parent() && name(file) > name(&self.ours()))
    }

    // the prefix as text, which a path in the theme's config is made of
    fn text(&self) -> Result<String, String> {
        let prefix = self.prefix();
        let text = prefix
            .to_str()
            .ok_or("the overlay's path is not UTF-8")?
            .to_owned();

        if text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/_.-".contains(c))
        {
            Ok(text)
        } else {
            Err(format!(
                "{text}: plain characters only in the overlay's path"
            ))
        }
    }
}
