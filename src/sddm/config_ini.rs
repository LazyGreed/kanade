//! INI parsing, validation, and `theme.conf.user` rendering for SDDM themes.

use std::path::{Path, PathBuf};

#[cfg(test)]
use super::OWN;

use super::DATA;
use super::class;

// ---- what to check, which the theme checks again (`dist/sddm/kanade/Sanitize.js`)

/*
 * whether the theme would read `path` as its backdrop: under `prefix` and nowhere else, every
 * segment letters, digits, `_`, `.` or `-` and not empty or `..`, a .png, .jpg or .webp file, at most
 * 128 characters. The same rule as `Sanitize.backdrop`; a path it refuses shows no picture
 */
#[cfg(test)]
pub(super) fn backdrop_ok(prefix: &str, path: &str) -> bool {
    let Some(rest) = path
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('/'))
    else {
        return false;
    };

    path.len() <= 128
        && [".png", ".jpg", ".webp"]
            .iter()
            .any(|extension| path.ends_with(extension))
        && rest.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
}

// a theme's directory name: one plain segment
pub(super) fn theme_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        // the names the overlay builds a theme under, then moves aside
        && !name.ends_with(".new")
        && !name.ends_with(".old")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

// `#rrggbb`
/*
 * the `theme.conf.user` for `theme`. Kanade's theme reads `backdrop` (a blurred, dimmed picture)
 * and `surface` (the unshaded color); its file is Kanade's whole. Other themes keep installed
 * `theme.conf.user` via `user_ini`, replacing `key` only when a picture exists, so user settings stay.
 * Reject values the theme would refuse.
 */
#[cfg(test)]
pub(super) fn conf_user(
    prefix: &str,
    theme: &str,
    picture: Option<&str>,
    installed: Option<&str>,
    key: &str,
) -> Result<String, String> {
    if !theme_ok(theme) {
        return Err(format!("{theme}: not a theme's directory name"));
    }
    if let Some(path) = picture
        && path != format!("/{DATA}/backdrop.png")
        && !backdrop_ok(prefix, path)
    {
        return Err(format!("{path}: the theme would not read a picture there"));
    }
    if theme != OWN {
        return Ok(with_background(installed.unwrap_or(""), key, picture));
    }

    Ok(String::from(
        "# Written by `kanade sddm setup`; user settings are preserved across setup.\n[General]\nbackdrop=/usr/local/share/kanade-sddm-data/backdrop.png\n",
    ))
}

// whether `text` is an ini file whole: sections, `key=value`, comments and blank lines, nothing else
pub(super) fn preserve_user_settings(text: &str) -> String {
    // INI keys before the first section belong to General in QSettings.
    let mut section = String::from("general");
    let mut lines = Vec::new();
    for line in class::unbom(text).lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
        }
        if section == "general"
            && let Some((key, _)) = trimmed.split_once('=')
            && matches!(
                key.trim().to_ascii_lowercase().as_str(),
                "backdrop" | "shade"
            )
        {
            continue;
        }
        lines.push(line);
    }
    let mut out = lines.join("\n");
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if lines.last().is_none_or(|line| line.trim() != "[General]") {
        out.push_str("[General]\n");
    }
    out.push_str(&format!("backdrop=/{DATA}/backdrop.png\n"));
    out
}

/*
 * `text` with the lines an ini file may hold: sections, `key=value`, comments and blank lines, each
 * as it was. A line that is none of those is dropped, not the whole file with it: one stray line in
 * the `theme.conf.user` a setup preserves must not lose every setting the user made. Over 64 KiB,
 * whole lines are kept up to the limit
 */
pub(super) fn user_ini(text: &str) -> String {
    const MOST: usize = 64 << 10;

    let mut out = String::new();

    for line in class::unbom(text).lines() {
        let trimmed = line.trim();
        let section = trimmed.starts_with('[') && trimmed.ends_with(']');
        let comment = trimmed.starts_with('#') || trimmed.starts_with(';');
        let pair = trimmed.contains('=') && !trimmed.starts_with('[');

        if !(trimmed.is_empty() || section || comment || pair) {
            continue;
        }
        if out.len() + line.len() + 1 > MOST {
            break;
        }

        out.push_str(line);
        out.push('\n');
    }

    out
}

/*
 * the ini `base` with `key` set to `picture` in `[General]` (where the keys before any section are
 * too), and every other line as it was. Without a picture Kanade manages nothing and `base` goes
 * through. A byte order mark first is dropped, which would otherwise hide the first section
 */
#[cfg(test)]
pub(super) fn with_background(base: &str, key_name: &str, picture: Option<&str>) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut end = None;
    let mut general = true;

    for line in class::unbom(base).lines() {
        let trimmed = line.trim();

        if let Some(name) = trimmed
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            general = name == "General";
        } else if general
            && picture.is_some()
            && trimmed
                .split_once('=')
                .is_some_and(|(key, _)| key.trim() == key_name)
        {
            continue;
        }

        lines.push(line.to_owned());
        if general && !trimmed.is_empty() {
            end = Some(lines.len());
        }
    }

    if let Some(path) = picture {
        let at = end.unwrap_or_else(|| {
            lines.push(String::from("[General]"));
            lines.len()
        });
        lines.insert(at, format!("{key_name}={path}"));
    } else if base.trim().is_empty() {
        lines.push(String::from("[General]"));
    }

    let mut text = format!(
        "# Written by `kanade sddm sync`: the installed theme's theme.conf.user, its `{key_name}` replaced.\n"
    );
    for line in lines {
        text.push_str(&line);
        text.push('\n');
    }

    text
}

// a `[Theme]` key's last value, and the file it came from
pub(super) type Said = Option<(String, PathBuf)>;

/*
 * `ThemeDir` and `Current` from the `[Theme]` group of one config file's `text`, replacing what
 * earlier files said; an unreadable file says nothing
 */
pub(super) fn read_theme(text: &str, file: &Path, dir: &mut Said, current: &mut Said) {
    let mut group = "";

    for line in class::unbom(text).lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            group = name;
        } else if group == "Theme"
            && let Some((key, value)) = line.split_once('=')
        {
            let said = Some((value.trim().to_owned(), file.to_owned()));

            match key.trim() {
                "ThemeDir" => *dir = said,
                "Current" => *current = said,
                _ => {}
            }
        }
    }
}
