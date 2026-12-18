//! INI parsing, validation, and `theme.conf.user` rendering for SDDM themes.

use std::path::{Path, PathBuf};

use super::DATA;
use super::class;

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

// Keeps user settings in `theme.conf.user` while ensuring `[General]` sets Kanade's managed backdrop.
pub(super) fn preserve_user_settings(text: &str) -> String {
    // INI keys before the first section belong to General in QSettings.
    let mut section = String::from("general");
    let mut in_exact_general = false;
    let mut general_end: Option<usize> = None;
    let mut lines: Vec<String> = Vec::new();
    for line in class::unbom(text).lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let name = trimmed[1..trimmed.len() - 1].trim();
            section = name.to_ascii_lowercase();
            in_exact_general = name == "General";
            lines.push(line.to_owned());
            if in_exact_general {
                general_end = Some(lines.len());
            }
            continue;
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
        lines.push(line.to_owned());
        if in_exact_general && !trimmed.is_empty() {
            general_end = Some(lines.len());
        }
    }
    let backdrop = format!("backdrop=/{DATA}/backdrop.png");
    if let Some(at) = general_end {
        lines.insert(at, backdrop);
    } else {
        lines.push(String::from("[General]"));
        lines.push(backdrop);
    }
    let mut out = lines.join("\n");
    out.push('\n');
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
