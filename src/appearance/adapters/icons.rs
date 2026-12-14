use super::*;

#[derive(Default)]
pub(super) struct IconThemes {
    pub(super) icon: Option<String>,
    pub(super) cursor: Option<String>,
}

impl IconThemes {
    pub(super) fn commit(&self, icon: &mut Option<SavedValue>, cursor: &mut Option<SavedValue>) {
        for (target, slot) in [(&self.icon, icon), (&self.cursor, cursor)] {
            if let (Some(target), Some(saved)) = (target, slot) {
                commit_saved_update(saved, target);
            }
        }
    }

    pub(super) fn resolve(appearance: &Appearance) -> Self {
        let roots = data_dirs()
            .into_iter()
            .map(|path| path.join("icons"))
            .chain(home_dir().map(|home| home.join(".icons")));
        Self::from_roots(appearance, roots)
    }

    pub(super) fn from_roots(
        appearance: &Appearance,
        roots: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        let mut icons = BTreeSet::new();
        let mut cursors = BTreeSet::new();
        for root in roots {
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                // Only literal names that round-trip through both INI formats.
                if name.trim() != name
                    || name.starts_with(['@', '-'])
                    || name.contains(['\\', '"', '\'', ';', ','])
                    || name.chars().any(char::is_control)
                {
                    continue;
                }
                if entry.path().join("cursors").is_dir() {
                    cursors.insert(name.clone());
                }
                if entry.path().join("index.theme").is_file() {
                    icons.insert(name);
                }
            }
        }
        let (icon, cursor) = match appearance.tone {
            Tone::Dark => (ICON_DARK, CURSOR_DARK),
            Tone::Light => (ICON_LIGHT, CURSOR_LIGHT),
        };
        Self {
            icon: select(
                "icon",
                appearance.icon_theme.as_deref(),
                icons,
                icon,
                ICON_LIGHT,
            ),
            cursor: select(
                "cursor",
                appearance.cursor_theme.as_deref(),
                cursors,
                cursor,
                CURSOR_DARK,
            ),
        }
    }
}

fn select(
    kind: &str,
    requested: Option<&str>,
    mut installed: BTreeSet<String>,
    preferred: &str,
    fallback: &str,
) -> Option<String> {
    if let Some(name) = requested.filter(|name| !name.trim().is_empty()) {
        let found = installed.take(name);
        if found.is_none() {
            eprintln!("kanade: skipping invalid or unavailable {kind} theme {name:?}");
        }
        return found;
    }
    installed
        .take(preferred)
        .or_else(|| installed.take(fallback))
        .or_else(|| installed.pop_first())
}
