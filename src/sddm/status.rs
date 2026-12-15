//! SDDM overlay status reporting, diagnostics (`kanade sddm status`), and startup drift checks.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use super::class::{self, Class};
use super::config_ini::{Said, read_theme};
use super::overlay::{
    farm_current, make_data, modes, owned, plan, point_sddm, root_owned_ancestors,
    root_owned_read_only, set_qt_version, target_qt_version,
};
use super::picture::MOST_BYTES;
use super::sync::{Wanted, plain_target};
use super::{CONF, DATA, OTHER_THEMES, OWN, THEME, USER, Where};
use crate::cli;
use crate::config::{self, Config};
use crate::look::SddmBackground;

// what SDDM's config files say of `ThemeDir` and `Current`, with the file that wins each
pub(super) fn pointed(w: &Where) -> (Said, Said) {
    let (mut dir, mut current) = (None, None);

    for file in w.configs() {
        if let Some(text) = class::text(&file) {
            read_theme(&text, &file, &mut dir, &mut current);
        }
    }

    (dir, current)
}

/*
 * whether SDDM reads the overlay's `theme`, else why not: what the winning file says, and when that
 * is not Kanade's own, which file it is and that it must change. A file read after Kanade's can only
 * be edited, not outdone by a name
 */
pub(super) fn reads(w: &Where, prefix: &str, theme: &str) -> Result<(), (Vec<String>, bool)> {
    let (dir, current) = pointed(w);
    let themes = format!("{prefix}/themes");
    let mut said = Vec::new();

    // whether writing Kanade's file helps: not when only a file read after it is in the way
    let mut writes = false;

    for (key, found, wanted) in [
        ("ThemeDir", &dir, themes.as_str()),
        ("Current", &current, theme),
    ] {
        match found {
            Some((value, _)) if value == wanted => {}
            Some((value, file)) if w.after_ours(file) => {
                said.push(format!(
                    "{key}={value} wins, from {}, which SDDM reads after Kanade's {CONF}; remove or change its [Theme] {key}",
                    class::plain(&file.display().to_string())
                ));
            }
            Some((value, _)) => {
                writes = true;
                said.push(format!("{key}={value}, not {wanted}"));
            }
            None => {
                writes = true;
                said.push(format!("{key} is not set (SDDM's default)"));
            }
        }
    }

    if said.is_empty() {
        Ok(())
    } else {
        Err((said, writes))
    }
}

pub(super) fn sizes(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / f64::from(1 << 20))
}

// the line `on_stderr` writes: `message` filtered, as a path in it may carry a control character
// whose escape sequence would rewrite the line around it
pub(super) fn stderr_line(message: &str) -> String {
    format!("kanade: sddm: {}", class::plain(message))
}

// a message on stderr, which is a terminal's. The one seam every stderr line here goes through, so
// a new one cannot print its path raw
pub(super) fn on_stderr(message: &str) {
    eprintln!("{}", stderr_line(message));
}

pub(super) fn fail(error: &str) -> ExitCode {
    on_stderr(error);
    ExitCode::FAILURE
}

// A matching key in another group, or a duplicate overridden later, cannot certify the install.
pub(super) fn managed_backdrop(path: &Path) -> bool {
    let Ok(read) = class::read(path) else {
        return false;
    };
    if !read.whole {
        return false;
    }
    let mut found = false;
    for (group, key, value) in class::pairs(&read.text) {
        if !group.is_empty() && !group.eq_ignore_ascii_case("General") {
            continue;
        }
        if key.eq_ignore_ascii_case("shade") {
            return false;
        }
        if key.eq_ignore_ascii_case("backdrop") {
            if found
                || key != "backdrop"
                || group != "General"
                || value != format!("/{DATA}/backdrop.png")
            {
                return false;
            }
            found = true;
        }
    }
    found
}

pub(super) fn theme_state(w: &Where, theme: &str) -> String {
    let overlay = w.overlay(theme);

    if theme == OWN {
        if root_owned_read_only(&w.root, &w.prefix()).is_err()
            || root_owned_ancestors(&w.root, &overlay).is_err()
        {
            return String::from("missing or not root-owned");
        }
        let target_qt = target_qt_version(w, &overlay);
        let stale: Vec<_> = THEME
            .iter()
            .filter(|(name, text)| {
                let expected = if *name == "metadata.desktop" {
                    std::borrow::Cow::Owned(set_qt_version(text, target_qt))
                } else {
                    std::borrow::Cow::Borrowed(*text)
                };
                class::text(&overlay.join(name)).as_deref() != Some(expected.as_ref())
            })
            .map(|(name, _)| *name)
            .collect();
        if !stale.is_empty() {
            return format!(
                "{} of {} files missing or out of date: {}",
                stale.len(),
                THEME.len(),
                stale.join(", ")
            );
        }
        if !managed_backdrop(&overlay.join(USER)) {
            return format!(
                "missing or stale {USER}: expected [General] backdrop=/{DATA}/backdrop.png"
            );
        }
        return String::from("current");
    }

    match plan(&w.installed(theme)) {
        Ok(wanted) if farm_current(&overlay, &wanted) => String::from("current"),
        Ok(_) => String::from("missing or out of date"),
        Err(error) => format!("the installed theme cannot be read: {error}"),
    }
}

// the class of `theme`, read from the installed theme's files
pub(super) fn class_of(w: &Where, theme: &str) -> Class {
    class::classify(&w.installed(theme), theme == OWN)
}

// a thing still to do for the login screen
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    // a command for root, which Kanade never runs
    Root(String),

    // `kanade sddm sync`, which the user runs
    Sync,
}

impl Step {
    // the command, to copy
    pub fn command(&self) -> &str {
        match self {
            Step::Root(command) => command,
            Step::Sync => "kanade sddm sync",
        }
    }
}

// what `status` finds: its lines and the root commands still missing
pub struct Status {
    // `key: value` lines, in the order `status` prints them
    pub lines: Vec<String>,

    // what is left to do, in the order to do it: the conf step is last, after the sync that
    // makes the theme it names, and guards itself besides
    pub steps: Vec<Step>,

    // A conflicting setting or unsafe target requires manual intervention.
    pub blocked: bool,

    // SDDM reads the overlay's theme
    pub enabled: bool,

    // the overlay files and mutable data are ready for the selected theme
    pub ready: bool,
}

impl Status {
    pub(super) fn render(&self) -> String {
        let mut text = String::new();

        for line in &self.lines {
            text.push_str(line);
            text.push('\n');
        }
        text.push_str(&self.then());

        text
    }

    // the root commands, or that there are none
    pub fn then(&self) -> String {
        let mut text = String::new();

        if self.steps.is_empty() && self.blocked {
            text.push_str(
                "Resolve the issue above and run `kanade sddm status` again before logging out.\n",
            );
        } else if self.steps.is_empty() {
            text.push_str(
                "nothing to do as root; `kanade sddm sync` writes only the backdrop data\n",
            );
        } else {
            text.push_str("in this order (Kanade never runs the commands for root):\n");
            for step in &self.steps {
                match step {
                    Step::Root(command) => {
                        let _ = writeln!(text, "  as root: {command}");
                    }
                    Step::Sync => text.push_str("  as your desktop user: kanade sddm sync\n"),
                }
            }
            text.push_str(
                "Verify as your desktop user with `kanade sddm status` before logging out.\n",
            );
        }

        text
    }
}

pub(super) fn data_ready(path: &Path) -> Result<(), String> {
    let meta = owned(path)?;
    if meta.mode() & 0o705 != 0o705 {
        return Err(format!(
            "{} needs owner rwx and greeter read and search permissions",
            path.display()
        ));
    }
    Ok(())
}

pub(super) fn picture_state(
    w: &Where,
    background: SddmBackground,
) -> Result<(String, bool), String> {
    let path = w.picture();
    plain_target(&path)?;
    match fs::symlink_metadata(&path) {
        Ok(_) if matches!(background, SddmBackground::None | SddmBackground::Solid) => {
            Ok(("old backdrop still visible, sync to remove it".into(), true))
        }
        Ok(meta)
            if meta.len() == 0
                || meta.len() > MOST_BYTES as u64
                || meta.mode() & 0o026 != 0o004 =>
        {
            Ok((
                "invalid size or permissions, sync to replace it".into(),
                true,
            ))
        }
        Ok(meta) => Ok((sizes(meta.len()), false)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => match background {
            SddmBackground::Path => {
                Ok(("missing, sync to publish the configured image".into(), true))
            }
            _ => Ok(("none".into(), false)),
        },
        Err(error) => Err(error.to_string()),
    }
}

pub(super) fn gather(w: &Where, config: &Config) -> Result<Status, String> {
    let want = Wanted::of(config)?;
    let prefix = w.text()?;
    let mut lines: Vec<String> = Vec::new();
    let mut steps: Vec<Step> = Vec::new();
    let mut blocked = false;

    lines.push(format!("theme: {} (sddm.theme)", want.theme));
    lines.push(format!(
        "background: {} (sddm.background)",
        want.background.name()
    ));

    let executable = root_owned_read_only(&w.root, &w.prefix())
        .and_then(|()| root_owned_ancestors(&w.root, &w.overlay(OWN)));
    let made = executable.is_ok();
    match executable {
        Ok(()) => lines.push(format!(
            "executable themes: {prefix}/themes root-owned and read-only"
        )),
        Err(error) => lines.push(format!("executable themes: {error}")),
    }
    let data = data_ready(&w.data());
    match &data {
        Ok(()) => lines.push(format!(
            "mutable data: {} ready",
            class::plain(&w.data().display().to_string())
        )),
        Err(error) => lines.push(format!("mutable data: {error}")),
    }

    let class = class_of(w, &want.theme);
    let supported = want.theme == OWN;

    let state = theme_state(w, &want.theme);
    lines.push(format!("theme class: {}", class.brief()));
    lines.push(format!("theme files: {state}"));
    if want.theme != OWN {
        lines.push(String::from(OTHER_THEMES));
        if !class.takes_picture() {
            lines.push(format!("note: {}", class.does()));
        }
    }

    // the sddm user is neither the owner nor in its group
    match modes(&w.prefix().join("themes")) {
        Ok(closed) if closed.is_empty() => {}
        Ok(closed) => lines.push(format!(
            "modes: {} entries sddm cannot read, as {}; root must fix executable theme permissions",
            closed.len(),
            class::plain(&closed[0].display().to_string())
        )),
        Err(error) => lines.push(format!("modes: {error}")),
    }

    let current = made && state == "current";
    if !supported {
        blocked = true;
    } else {
        let mut sync = !current || data.is_err();
        if !current {
            steps.push(Step::Root(String::from("kanade sddm setup")));
        }
        if data.is_err() {
            if fs::symlink_metadata(w.data()).is_ok_and(|meta| !meta.is_dir()) {
                lines.push(
                    "Inspect and move aside the non-directory at the data path, then rerun status."
                        .into(),
                );
                blocked = true;
            } else {
                steps.push(Step::Root(make_data(w)));
            }
        } else {
            match picture_state(w, want.background) {
                Ok((description, needs_sync)) => {
                    lines.push(format!("picture: {description}"));
                    sync |= needs_sync;
                }
                Err(error) => {
                    lines.push(format!(
                        "picture: {error}. Inspect the target and rerun status before syncing."
                    ));
                    blocked = true;
                }
            }
        }
        if sync && !blocked {
            steps.push(Step::Sync);
        }
    }

    let mut enabled = false;
    match reads(w, &prefix, &want.theme) {
        Ok(()) => {
            enabled = true;
            lines.push(format!("sddm: reads the overlay, theme {}", want.theme));
            if !current {
                lines.push(format!(
                    "sddm: WARNING the selected theme {} is not current. Repair it before logging out or SDDM may fall back to its default.",
                    want.theme
                ));
            }
        }
        Err((why, writes)) => {
            for line in why {
                lines.push(format!("sddm: {line}"));
            }
            if writes && supported && !blocked {
                steps.push(Step::Root(point_sddm(w, &want.theme)?));
            } else if !writes {
                blocked = true;
            }
        }
    }

    let ready = steps.is_empty() && !blocked && current && data.is_ok();

    Ok(Status {
        lines,
        steps,
        blocked,
        enabled,
        ready,
    })
}

// `status` for the Settings page, which shows its lines and the root commands to copy
pub fn overview(config: &Config) -> Result<Status, String> {
    let status = gather(&Where::here(), config)?;
    // Settings otherwise labels every blocked report as a configuration override.
    if status.blocked && status.steps.is_empty() {
        return Err(status.render());
    }
    Ok(status)
}

pub(super) fn report(w: &Where, config: &Config) -> Result<String, String> {
    gather(w, config).map(|status| status.render())
}

// a line of `kanade doctor`'s about the login screen
pub struct Finding {
    // false is a warning
    pub ok: bool,
    pub text: String,
    pub detail: Vec<String>,
}

impl Finding {
    fn ok(text: impl Into<String>) -> Finding {
        Finding {
            ok: true,
            text: text.into(),
            detail: Vec::new(),
        }
    }

    fn warn(text: impl Into<String>, detail: Vec<String>) -> Finding {
        Finding {
            ok: false,
            text: text.into(),
            detail,
        }
    }
}

// the doctor's checks of the overlay: whether it is there, SDDM reads it, and the sddm user can
pub fn findings(config: &Config) -> Vec<Finding> {
    diagnose(&Where::here(), config)
}

pub(super) fn diagnose(w: &Where, config: &Config) -> Vec<Finding> {
    let (want, prefix) = match (Wanted::of(config), w.text()) {
        (Ok(want), Ok(prefix)) => (want, prefix),
        (Err(error), _) | (_, Err(error)) => {
            return vec![Finding::warn(format!("sddm: {error}"), Vec::new())];
        }
    };
    let shown = prefix.as_str();

    match fs::symlink_metadata(w.prefix()) {
        Err(error)
            if error.kind() == io::ErrorKind::NotFound && reads(w, shown, &want.theme).is_err() =>
        {
            return vec![Finding::ok(format!(
                "sddm: no overlay at {shown}, so the login screen keeps SDDM's own theme (`kanade sddm status` prints the root command to make it)"
            ))];
        }
        _ => {}
    }
    if want.theme == OWN
        && let Ok(status) = gather(w, config)
        && (status.blocked || status.steps.contains(&Step::Sync))
    {
        let issue = if status
            .steps
            .contains(&Step::Root(String::from("kanade sddm setup")))
        {
            if status.steps.contains(&Step::Root(make_data(w))) {
                "theme missing, stale or not safely installed and backdrop data directory needs repair"
            } else {
                "theme missing, stale or not safely installed"
            }
        } else if status.steps.contains(&Step::Root(make_data(w))) {
            "backdrop data directory needs repair"
        } else {
            "backdrop or configuration needs attention"
        };
        return vec![Finding::warn(
            format!("sddm: {issue}"),
            status.render().lines().map(String::from).collect(),
        )];
    }

    let mut out = Vec::new();
    let state = theme_state(w, &want.theme);
    if state == "current" {
        out.push(Finding::ok(format!(
            "sddm: the overlay's theme {} is current",
            want.theme
        )));
    } else {
        // only root installs the executable theme; `sync` writes the picture and never QML
        out.push(Finding::warn(
            format!("sddm: the overlay's theme {} is {state}", want.theme),
            if want.theme == OWN {
                vec![String::from("as root: kanade sddm setup")]
            } else {
                vec![format!(
                    "only the built-in kanade theme is installed root-owned; SDDM loads {} from the overlay as best effort",
                    want.theme
                )]
            },
        ));
    }

    match reads(w, shown, &want.theme) {
        Ok(()) => out.push(Finding::ok(format!(
            "sddm: reads the overlay's theme {} ({CONF} wins [Theme])",
            want.theme
        ))),
        Err((why, writes)) => {
            let mut detail = why;
            if writes
                && want.theme == OWN
                && let Ok(step) = point_sddm(w, &want.theme)
            {
                detail.push(format!("as root: {step}"));
            }
            out.push(Finding::warn(
                "sddm: does not read the overlay's theme",
                detail,
            ));
        }
    }

    // the sddm user is neither the owner nor in the group: the overlay and the installed theme it links
    let mut closed: Vec<PathBuf> = Vec::new();
    let mut unchecked: Vec<String> = Vec::new();
    for dir in [
        Some(w.prefix().join("themes")),
        // a removed installed theme is said once, above; checking its modes again only adds a
        // warning about a directory that is gone
        (want.theme != OWN && w.installed(&want.theme).exists()).then(|| w.installed(&want.theme)),
    ]
    .into_iter()
    .flatten()
    {
        match modes(&dir) {
            Ok(found) => closed.extend(found),
            Err(error) => unchecked.push(format!(
                "{}: {error}",
                class::plain(&dir.display().to_string())
            )),
        }
    }
    if !unchecked.is_empty() {
        out.push(Finding::warn(
            "sddm: the modes could not be checked, so whether the sddm user can read the theme is unknown",
            unchecked,
        ));
    } else if closed.is_empty() {
        out.push(Finding::ok(
            "sddm: the sddm user can read the theme (modes)",
        ));
    } else {
        out.push(Finding::warn(
            format!(
                "sddm: {} entries the sddm user cannot read, as {}",
                closed.len(),
                class::plain(&closed[0].display().to_string())
            ),
            vec![String::from(
                "Check the theme package permissions or run `kanade sddm setup` as root for Kanade.",
            )],
        ));
    }

    out
}

/*
 * a login screen that SDDM reads through the overlay while the overlay's theme is out of date (the
 * installed theme was upgraded or removed, so the links lead nowhere), which can leave it on SDDM's
 * default or without a theme. None when all is well or SDDM does not read the overlay
 */
pub(super) fn stale(w: &Where, config: &Config) -> Option<String> {
    let want = Wanted::of(config).ok()?;
    let prefix = w.text().ok()?;

    reads(w, &prefix, &want.theme).ok()?;

    let state = theme_state(w, &want.theme);
    if state == "current"
        && want.theme == OWN
        && (data_ready(&w.data()).is_err()
            || !matches!(picture_state(w, want.background), Ok((_, false))))
    {
        return Some(String::from(
            "SDDM reads the Kanade theme, but its backdrop needs attention. Follow `kanade sddm status` as your desktop user before logging out.",
        ));
    }
    (state != "current").then(|| {
        format!(
            "SDDM reads the overlay, whose theme {} is {state}. Follow `kanade sddm status` as your desktop user, including setup and data directory steps before `kanade sddm sync`. To disable Kanade's drop-in from a text console, run sudo mv -n /etc/sddm.conf.d/{CONF} /etc/sddm.conf.d/{CONF}.disabled before restarting SDDM.",
            want.theme
        )
    })
}

// says once, on stderr, if `stale`; on a thread of its own, as it reads files
pub fn check_at_start() {
    let spawned = std::thread::Builder::new()
        .name(String::from("sddm check"))
        .spawn(|| {
            if let Some(note) = stale(&Where::here(), &crate::config::get()) {
                on_stderr(&note);
            }
        });

    if let Err(error) = spawned {
        on_stderr(&format!("cannot check the overlay: {error}"));
    }
}

pub fn status() -> ExitCode {
    let w = Where::here();

    match report(&w, &config::get()) {
        Ok(text) => cli::print(&text, ExitCode::SUCCESS),
        Err(error) => fail(&error),
    }
}
