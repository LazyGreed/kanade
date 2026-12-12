use super::*;

pub(super) fn restore_ini_value(text: &mut String, section: &str, key: &str, saved: &SavedValue) {
    restore_ini_value_with_sections(text, section, key, saved, IniSectionSemantics::Qt);
}

pub(super) fn restore_gtk_ini_value(
    text: &mut String,
    section: &str,
    key: &str,
    saved: &SavedValue,
) {
    restore_ini_value_with_sections(text, section, key, saved, IniSectionSemantics::Gtk);
}

pub(super) fn restore_ini_value_with_sections(
    text: &mut String,
    section: &str,
    key: &str,
    saved: &SavedValue,
    semantics: IniSectionSemantics,
) {
    let current = ini_value_with_sections(text, section, key, semantics);
    let applied = current.as_deref() == Some(saved.applied.as_str());
    let pending = saved
        .pending
        .as_deref()
        .is_some_and(|pending| current.as_deref() == Some(pending));
    if !applied && !pending {
        return;
    }
    *text = match &saved.before {
        Some(value) => ini_set_with_sections(text, section, key, value, semantics),
        None => ini_remove_with_sections(text, section, key, semantics),
    };
}

pub(super) fn clear_qt_state(state: &mut SyncState, major: u8) {
    match major {
        5 => state.qt5ct = None,
        6 => state.qt6ct = None,
        _ => {}
    }
}

#[derive(Clone, Copy)]
pub(super) enum IniSectionSemantics {
    Gtk,
    Qt,
}

impl IniSectionSemantics {
    pub(super) fn matches(self, name: &str, section: &str) -> bool {
        match self {
            Self::Gtk => name == section,
            Self::Qt => name.trim() == section,
        }
    }
}

pub(super) fn gtk_ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    ini_value_with_sections(text, section, key, IniSectionSemantics::Gtk)
}

pub(super) fn ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    ini_value_with_sections(text, section, key, IniSectionSemantics::Qt)
}

pub(super) fn ini_value_with_sections(
    text: &str,
    section: &str,
    key: &str,
    semantics: IniSectionSemantics,
) -> Option<String> {
    let mut in_section = false;
    let mut value = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            in_section = semantics.matches(name, section);
            continue;
        }
        if !in_section || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        let Some((name, current)) = trimmed.split_once('=') else {
            continue;
        };
        if name.trim() == key {
            value = Some(current.trim().to_owned());
        }
    }
    value
}

pub(super) fn gtk_ini_set(text: &str, section: &str, key: &str, value: &str) -> String {
    ini_set_with_sections(text, section, key, value, IniSectionSemantics::Gtk)
}

pub(super) fn ini_set(text: &str, section: &str, key: &str, value: &str) -> String {
    ini_set_with_sections(text, section, key, value, IniSectionSemantics::Qt)
}

pub(super) fn ini_set_with_sections(
    text: &str,
    section: &str,
    key: &str,
    value: &str,
    semantics: IniSectionSemantics,
) -> String {
    let mut lines = Vec::new();
    let mut in_section = false;
    let mut found_section = false;
    let mut found_key = false;

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            if in_section && !found_key {
                lines.push(format!("{key}={value}"));
                found_key = true;
            }
            in_section = semantics.matches(name, section);
            found_section |= in_section;
            lines.push(line.to_owned());
            continue;
        }

        if in_section
            && !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
            && trimmed
                .split_once('=')
                .is_some_and(|(name, _)| name.trim() == key)
        {
            if !found_key {
                lines.push(format!("{key}={value}"));
                found_key = true;
            }
        } else {
            lines.push(line.to_owned());
        }
    }

    if in_section && !found_key {
        lines.push(format!("{key}={value}"));
    }
    if !found_section {
        if lines.last().is_some_and(|line: &String| !line.is_empty()) {
            lines.push(String::new());
        }
        lines.push(format!("[{section}]"));
        lines.push(format!("{key}={value}"));
    }
    let mut result = lines.join("\n");
    if !result.is_empty() {
        result.push('\n');
    }
    result
}

pub(super) fn ini_remove_with_sections(
    text: &str,
    section: &str,
    key: &str,
    semantics: IniSectionSemantics,
) -> String {
    let mut lines = Vec::new();
    let mut in_section = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            in_section = semantics.matches(name, section);
            lines.push(line.to_owned());
            continue;
        }
        if in_section
            && !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
            && trimmed
                .split_once('=')
                .is_some_and(|(name, _)| name.trim() == key)
        {
            continue;
        }
        lines.push(line.to_owned());
    }
    let mut result = lines.join("\n");
    if !result.is_empty() {
        result.push('\n');
    }
    result
}
