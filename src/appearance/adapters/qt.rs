use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QtMajor {
    Qt5,
    Qt6,
}

impl QtMajor {
    pub(super) const ALL: [Self; 2] = [Self::Qt5, Self::Qt6];

    pub(super) const fn number(self) -> u8 {
        match self {
            Self::Qt5 => 5,
            Self::Qt6 => 6,
        }
    }

    pub(super) fn slot(self, state: &mut SyncState) -> &mut Option<SavedQtConfig> {
        match self {
            Self::Qt5 => &mut state.qt5ct,
            Self::Qt6 => &mut state.qt6ct,
        }
    }

    pub(super) fn saved(self, state: &SyncState) -> Option<&SavedQtConfig> {
        match self {
            Self::Qt5 => state.qt5ct.as_ref(),
            Self::Qt6 => state.qt6ct.as_ref(),
        }
    }
}

impl std::fmt::Display for QtMajor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.number())
    }
}

pub(super) fn qt_palette(major: QtMajor, tone: Tone) -> Option<PathBuf> {
    let file = match tone {
        Tone::Dark => "darker.conf",
        Tone::Light => "simple.conf",
    };
    let name = format!("qt{major}ct/colors/{file}");
    data_dirs()
        .into_iter()
        .map(|root| root.join(name.as_str()))
        .find(|path| path.is_file())
}

const QT_STANDARD_DIALOGS: &str = "xdgdesktopportal";

pub(super) fn apply_qt_config(
    major: QtMajor,
    tone: Tone,
    palette: &Path,
    palette_style: Option<&str>,
    icons: &IconThemes,
    state: &mut SyncState,
) -> io::Result<()> {
    let Some(home) = config_home() else {
        return Ok(());
    };
    let path = home.join(format!("qt{major}ct/qt{major}ct.conf"));
    apply_qt_config_at(
        &path,
        major,
        tone,
        palette,
        palette_style,
        icons,
        state,
        save_state,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_qt_config_at(
    path: &Path,
    major: QtMajor,
    tone: Tone,
    palette: &Path,
    palette_style: Option<&str>,
    icons: &IconThemes,
    state: &mut SyncState,
    save: impl Fn(&SyncState) -> Result<(), String>,
) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular config file", path.display()),
        ));
    }

    let original = fs::read_to_string(path)?;
    let mut updated = original.clone();
    let scheme_path = palette.to_string_lossy().into_owned();
    let scheme = ini_value(&original, "Appearance", "color_scheme_path");
    let custom = ini_value(&original, "Appearance", "custom_palette");
    let style = ini_value(&original, "Appearance", "style");
    let standard_dialogs = ini_value(&original, "Appearance", "standard_dialogs");
    let icon_theme = ini_value(&original, "Appearance", "icon_theme");
    let cursor_theme = ini_value(&original, "Appearance", "cursor_theme");
    let font = ini_value(&original, "General", "font");
    let mut saved = major
        .saved(state)
        .cloned()
        .unwrap_or_else(|| SavedQtConfig {
            scheme: SavedValue {
                before: scheme.clone(),
                applied: scheme.clone().unwrap_or_else(|| scheme_path.clone()),
                pending: None,
            },
            custom_palette: SavedValue {
                before: custom.clone(),
                applied: custom.clone().unwrap_or_else(|| String::from("true")),
                pending: None,
            },
            style: None,
            standard_dialogs: None,
            icon_theme: None,
            cursor_theme: None,
            font: None,
        });
    begin_saved_update(&mut saved.scheme, scheme, &scheme_path);
    begin_saved_update(&mut saved.custom_palette, custom, "true");
    let manage_standard_dialogs = matches!(
        standard_dialogs.as_deref(),
        None | Some("") | Some("default")
    ) || saved.standard_dialogs.as_ref().is_some_and(|prev| {
        standard_dialogs.as_deref() == Some(prev.applied.as_str())
            || prev
                .pending
                .as_deref()
                .is_some_and(|pending| standard_dialogs.as_deref() == Some(pending))
    });
    if manage_standard_dialogs {
        let value = saved.standard_dialogs.get_or_insert_with(|| SavedValue {
            before: standard_dialogs.clone(),
            applied: standard_dialogs
                .clone()
                .unwrap_or_else(|| String::from(QT_STANDARD_DIALOGS)),
            pending: None,
        });
        begin_saved_update(value, standard_dialogs, QT_STANDARD_DIALOGS);
        updated = ini_set(
            &updated,
            "Appearance",
            "standard_dialogs",
            QT_STANDARD_DIALOGS,
        );
    } else {
        saved.standard_dialogs = None;
    }
    let font_target = "\"JetBrainsMono Nerd Font,11,-1,5,50,0,0,0,0,0\"";
    for (key, current, target, slot, section) in [
        (
            "icon_theme",
            icon_theme,
            icons.icon.as_deref(),
            &mut saved.icon_theme,
            "Appearance",
        ),
        (
            "cursor_theme",
            cursor_theme,
            icons.cursor.as_deref(),
            &mut saved.cursor_theme,
            "Appearance",
        ),
        ("font", font, Some(font_target), &mut saved.font, "General"),
    ] {
        let Some(target) = target else { continue };
        let value = slot.get_or_insert_with(|| SavedValue {
            before: current.clone(),
            applied: current.clone().unwrap_or_else(|| target.to_owned()),
            pending: None,
        });
        begin_saved_update(value, current, target);
        updated = ini_set(&updated, section, key, target);
    }
    if let Some(current) = style {
        let mut saved_style = saved.style.take().unwrap_or_else(|| SavedValue {
            before: Some(current.clone()),
            applied: current.clone(),
            pending: None,
        });
        observe_saved_value(&mut saved_style, Some(current.clone()));
        let base = saved_style.before.as_deref().unwrap_or(current.as_str());
        let target = qt_style_for_tone(base, tone, palette_style);
        saved_style.pending = Some(target.clone());
        updated = ini_set(&updated, "Appearance", "style", &target);
        saved.style = Some(saved_style);
    }

    updated = ini_set(&updated, "Appearance", "color_scheme_path", &scheme_path);
    updated = ini_set(&updated, "Appearance", "custom_palette", "true");
    *major.slot(state) = Some(saved);
    save(state).map_err(io::Error::other)?;

    if updated != original {
        atomic_write(path, updated.as_bytes())?;
    }
    if let Some(saved) = major.slot(state).as_mut() {
        commit_saved_update(&mut saved.scheme, &scheme_path);
        commit_saved_update(&mut saved.custom_palette, "true");
        if let Some(standard_dialogs) = saved.standard_dialogs.as_mut() {
            commit_saved_update(standard_dialogs, QT_STANDARD_DIALOGS);
        }
        if let Some(style) = saved.style.as_mut()
            && let Some(target) = ini_value(&updated, "Appearance", "style")
        {
            commit_saved_update(style, &target);
        }
        icons.commit(&mut saved.icon_theme, &mut saved.cursor_theme);
        if let Some(font) = saved.font.as_mut() {
            commit_saved_update(font, font_target);
        }
    }
    save(state).map_err(io::Error::other)
}

pub(super) fn restore_qt_config(major: QtMajor, state: &mut SyncState) -> io::Result<()> {
    let Some(home) = config_home() else {
        return Ok(());
    };
    let path = home.join(format!("qt{major}ct/qt{major}ct.conf"));
    restore_qt_config_at(&path, major, state, save_state)
}

fn restore_qt_config_at(
    path: &Path,
    major: QtMajor,
    state: &mut SyncState,
    save: impl Fn(&SyncState) -> Result<(), String>,
) -> io::Result<()> {
    let Some(saved) = major.saved(state).cloned() else {
        return Ok(());
    };
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            clear_qt_state(state, major);
            return save(state).map_err(io::Error::other);
        }
        Err(error) => return Err(error),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular config file", path.display()),
        ));
    }

    let original = fs::read_to_string(path)?;
    let mut updated = original.clone();
    restore_ini_value(
        &mut updated,
        "Appearance",
        "color_scheme_path",
        &saved.scheme,
    );
    restore_ini_value(
        &mut updated,
        "Appearance",
        "custom_palette",
        &saved.custom_palette,
    );
    if let Some(style) = &saved.style {
        restore_ini_value(&mut updated, "Appearance", "style", style);
    }
    for (section, key, value) in [
        ("Appearance", "standard_dialogs", &saved.standard_dialogs),
        ("Appearance", "icon_theme", &saved.icon_theme),
        ("Appearance", "cursor_theme", &saved.cursor_theme),
        ("General", "font", &saved.font),
    ] {
        if let Some(value) = value {
            restore_ini_value(&mut updated, section, key, value);
        }
    }
    if let Some(font) = &saved.font {
        restore_ini_value(&mut updated, "Fonts", "general", font);
    }
    if updated != original {
        atomic_write(path, updated.as_bytes())?;
    }
    clear_qt_state(state, major);
    save(state).map_err(io::Error::other)
}

// KDE apps read [UiSettings] ColorScheme from their own config, falling back to kdeglobals
pub(super) fn kdeglobals() -> Option<PathBuf> {
    config_home().map(|dir| dir.join("kdeglobals"))
}

pub(super) fn apply_kde_config(state: &mut SyncState) -> io::Result<()> {
    let Some(path) = kdeglobals() else {
        return Ok(());
    };
    let original = match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not a regular config file", path.display()),
            ));
        }
        Ok(_) => fs::read_to_string(&path)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let current = ini_value(&original, "UiSettings", "ColorScheme");
    let mut saved = state.kde_scheme.take().unwrap_or_else(|| SavedValue {
        before: current.clone(),
        applied: colors::KDE_SCHEME.to_owned(),
        pending: None,
    });
    begin_saved_update(&mut saved, current, colors::KDE_SCHEME);
    state.kde_scheme = Some(saved);
    save_state(state).map_err(io::Error::other)?;

    let updated = ini_set(&original, "UiSettings", "ColorScheme", colors::KDE_SCHEME);
    if updated != original {
        atomic_write(&path, updated.as_bytes())?;
    }
    if let Some(saved) = state.kde_scheme.as_mut() {
        commit_saved_update(saved, colors::KDE_SCHEME);
    }
    save_state(state).map_err(io::Error::other)
}

pub(super) fn restore_kde_config(state: &mut SyncState) -> io::Result<()> {
    let Some(saved) = &state.kde_scheme else {
        return Ok(());
    };
    let Some(path) = kdeglobals() else {
        return Ok(());
    };
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not a regular config file", path.display()),
            ));
        }
        Ok(_) => {
            let original = fs::read_to_string(&path)?;
            let mut updated = original.clone();
            restore_ini_value(&mut updated, "UiSettings", "ColorScheme", saved);
            if updated != original {
                atomic_write(&path, updated.as_bytes())?;
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    state.kde_scheme = None;
    save_state(state).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_qt_conf(name: &str, contents: &str) -> (PathBuf, PathBuf) {
        let dir = env::temp_dir().join(format!(
            "kanade-qt-{name}-{}-{}",
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("qt6ct.conf");
        fs::write(&path, contents).unwrap();
        (dir, path)
    }

    #[test]
    fn standard_dialogs_unset_is_set_to_portal_and_restored() {
        let (dir, path) = temp_qt_conf(
            "unset",
            "[Appearance]\ncustom_palette=false\nstyle=Fusion\n",
        );
        let palette = dir.join("kanade.conf");
        let icons = IconThemes::default();
        let mut state = SyncState::default();

        apply_qt_config_at(
            &path,
            QtMajor::Qt6,
            Tone::Dark,
            &palette,
            None,
            &icons,
            &mut state,
            |_| Ok(()),
        )
        .unwrap();
        let after_dark = fs::read_to_string(&path).unwrap();
        assert_eq!(
            ini_value(&after_dark, "Appearance", "standard_dialogs").as_deref(),
            Some("xdgdesktopportal")
        );

        // Second apply (tone switch) preserves original before=None.
        apply_qt_config_at(
            &path,
            QtMajor::Qt6,
            Tone::Light,
            &palette,
            None,
            &icons,
            &mut state,
            |_| Ok(()),
        )
        .unwrap();
        let after_light = fs::read_to_string(&path).unwrap();
        assert_eq!(
            ini_value(&after_light, "Appearance", "standard_dialogs").as_deref(),
            Some("xdgdesktopportal")
        );

        restore_qt_config_at(&path, QtMajor::Qt6, &mut state, |_| Ok(())).unwrap();
        let restored = fs::read_to_string(&path).unwrap();
        assert_eq!(ini_value(&restored, "Appearance", "standard_dialogs"), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn standard_dialogs_default_is_set_to_portal_and_restored() {
        let (dir, path) = temp_qt_conf(
            "default",
            "[Appearance]\ncustom_palette=false\nstandard_dialogs=default\n",
        );
        let palette = dir.join("kanade.conf");
        let icons = IconThemes::default();
        let mut state = SyncState::default();

        apply_qt_config_at(
            &path,
            QtMajor::Qt6,
            Tone::Dark,
            &palette,
            None,
            &icons,
            &mut state,
            |_| Ok(()),
        )
        .unwrap();
        let applied = fs::read_to_string(&path).unwrap();
        assert_eq!(
            ini_value(&applied, "Appearance", "standard_dialogs").as_deref(),
            Some("xdgdesktopportal")
        );

        restore_qt_config_at(&path, QtMajor::Qt6, &mut state, |_| Ok(())).unwrap();
        let restored = fs::read_to_string(&path).unwrap();
        assert_eq!(
            ini_value(&restored, "Appearance", "standard_dialogs").as_deref(),
            Some("default")
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn standard_dialogs_user_override_is_preserved() {
        let (dir, path) = temp_qt_conf(
            "override",
            "[Appearance]\ncustom_palette=false\nstandard_dialogs=gtk3\n",
        );
        let palette = dir.join("kanade.conf");
        let icons = IconThemes::default();
        let mut state = SyncState::default();

        apply_qt_config_at(
            &path,
            QtMajor::Qt6,
            Tone::Dark,
            &palette,
            None,
            &icons,
            &mut state,
            |_| Ok(()),
        )
        .unwrap();
        let applied = fs::read_to_string(&path).unwrap();
        assert_eq!(
            ini_value(&applied, "Appearance", "standard_dialogs").as_deref(),
            Some("gtk3")
        );
        assert!(state.qt6ct.as_ref().unwrap().standard_dialogs.is_none());

        restore_qt_config_at(&path, QtMajor::Qt6, &mut state, |_| Ok(())).unwrap();
        let restored = fs::read_to_string(&path).unwrap();
        assert_eq!(
            ini_value(&restored, "Appearance", "standard_dialogs").as_deref(),
            Some("gtk3")
        );

        // User switching to gtk3 while sync is active is also preserved on re-apply and restore.
        fs::write(&path, "[Appearance]\ncustom_palette=false\n").unwrap();
        apply_qt_config_at(
            &path,
            QtMajor::Qt6,
            Tone::Dark,
            &palette,
            None,
            &icons,
            &mut state,
            |_| Ok(()),
        )
        .unwrap();
        let edited = ini_set(
            &fs::read_to_string(&path).unwrap(),
            "Appearance",
            "standard_dialogs",
            "gtk3",
        );
        fs::write(&path, edited).unwrap();
        apply_qt_config_at(
            &path,
            QtMajor::Qt6,
            Tone::Light,
            &palette,
            None,
            &icons,
            &mut state,
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(
            ini_value(
                &fs::read_to_string(&path).unwrap(),
                "Appearance",
                "standard_dialogs"
            )
            .as_deref(),
            Some("gtk3")
        );
        restore_qt_config_at(&path, QtMajor::Qt6, &mut state, |_| Ok(())).unwrap();
        assert_eq!(
            ini_value(
                &fs::read_to_string(&path).unwrap(),
                "Appearance",
                "standard_dialogs"
            )
            .as_deref(),
            Some("gtk3")
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
