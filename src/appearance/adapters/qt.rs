use super::*;

pub(super) fn qt_palette(major: u8, tone: Tone) -> Option<PathBuf> {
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

pub(super) fn apply_qt_config(
    major: u8,
    tone: Tone,
    palette: &Path,
    palette_style: Option<&str>,
    state: &mut SyncState,
) -> io::Result<()> {
    let path = config_home().join(format!("qt{major}ct/qt{major}ct.conf"));
    let metadata = fs::symlink_metadata(&path)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular config file", path.display()),
        ));
    }

    let original = fs::read_to_string(&path)?;
    let mut updated = original.clone();
    let scheme_path = palette.to_string_lossy().into_owned();
    let scheme = ini_value(&original, "Appearance", "color_scheme_path");
    let custom = ini_value(&original, "Appearance", "custom_palette");
    let style = ini_value(&original, "Appearance", "style");
    let icon_theme = ini_value(&original, "Appearance", "icon_theme");
    let cursor_theme = ini_value(&original, "Appearance", "cursor_theme");
    let font = ini_value(&original, "General", "font");
    let mut saved = saved_qt_clone(state, major).unwrap_or_else(|| SavedQtConfig {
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
        icon_theme: None,
        cursor_theme: None,
        font: None,
    });
    begin_saved_update(&mut saved.scheme, scheme, &scheme_path);
    begin_saved_update(&mut saved.custom_palette, custom, "true");
    let icon_target = icon_theme_for_tone(tone, &icon_theme_names());
    let cursor_target = cursor_theme_for_tone(tone, &cursor_theme_names());
    let font_target = "\"JetBrainsMono Nerd Font,11,-1,5,50,0,0,0,0,0\"";
    for (key, current, target, slot, section) in [
        (
            "icon_theme",
            icon_theme,
            icon_target.as_str(),
            &mut saved.icon_theme,
            "Appearance",
        ),
        (
            "cursor_theme",
            cursor_theme.clone(),
            cursor_target.as_str(),
            &mut saved.cursor_theme,
            "Appearance",
        ),
        ("font", font, font_target, &mut saved.font, "General"),
    ] {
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
    set_qt_state(state, major, Some(saved));
    save_state(state).map_err(io::Error::other)?;

    if updated != original {
        atomic_write(&path, updated.as_bytes())?;
    }
    let saved = match major {
        5 => state.qt5ct.as_mut(),
        6 => state.qt6ct.as_mut(),
        _ => None,
    }
    .expect("Qt state was saved");
    commit_saved_update(&mut saved.scheme, &scheme_path);
    commit_saved_update(&mut saved.custom_palette, "true");
    if let Some(style) = saved.style.as_mut()
        && let Some(target) = ini_value(&updated, "Appearance", "style")
    {
        commit_saved_update(style, &target);
    }
    commit_saved_update(
        saved.icon_theme.as_mut().expect("Qt icon was saved"),
        &icon_target,
    );
    commit_saved_update(
        saved.cursor_theme.as_mut().expect("Qt cursor was saved"),
        &cursor_target,
    );
    commit_saved_update(saved.font.as_mut().expect("Qt font was saved"), font_target);
    save_state(state).map_err(io::Error::other)
}

pub(super) fn clone_saved_value(value: &SavedValue) -> SavedValue {
    SavedValue {
        before: value.before.clone(),
        applied: value.applied.clone(),
        pending: value.pending.clone(),
    }
}

pub(super) fn saved_qt_clone(state: &SyncState, major: u8) -> Option<SavedQtConfig> {
    qt_state(state, major).map(|saved| SavedQtConfig {
        scheme: SavedValue {
            before: saved.scheme.before.clone(),
            applied: saved.scheme.applied.clone(),
            pending: saved.scheme.pending.clone(),
        },
        custom_palette: SavedValue {
            before: saved.custom_palette.before.clone(),
            applied: saved.custom_palette.applied.clone(),
            pending: saved.custom_palette.pending.clone(),
        },
        style: saved.style.as_ref().map(|style| SavedValue {
            before: style.before.clone(),
            applied: style.applied.clone(),
            pending: style.pending.clone(),
        }),
        icon_theme: saved.icon_theme.as_ref().map(clone_saved_value),
        cursor_theme: saved.cursor_theme.as_ref().map(clone_saved_value),
        font: saved.font.as_ref().map(clone_saved_value),
    })
}

pub(super) fn qt_state(state: &SyncState, major: u8) -> Option<&SavedQtConfig> {
    match major {
        5 => state.qt5ct.as_ref(),
        6 => state.qt6ct.as_ref(),
        _ => None,
    }
}

pub(super) fn set_qt_state(state: &mut SyncState, major: u8, saved: Option<SavedQtConfig>) {
    match major {
        5 => state.qt5ct = saved,
        6 => state.qt6ct = saved,
        _ => {}
    }
}

pub(super) fn restore_qt_config(major: u8, state: &mut SyncState) -> io::Result<()> {
    let Some(saved) = saved_qt_clone(state, major) else {
        return Ok(());
    };
    let path = config_home().join(format!("qt{major}ct/qt{major}ct.conf"));
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            clear_qt_state(state, major);
            return save_state(state).map_err(io::Error::other);
        }
        Err(error) => return Err(error),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular config file", path.display()),
        ));
    }

    let original = fs::read_to_string(&path)?;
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
    if let Some(cursor) = &saved.cursor_theme {
        restore_ini_value(&mut updated, "Appearance", "cursor", cursor);
    }
    if updated != original {
        atomic_write(&path, updated.as_bytes())?;
    }
    clear_qt_state(state, major);
    save_state(state).map_err(io::Error::other)
}

// KDE apps read [UiSettings] ColorScheme from their own config, falling back to kdeglobals
pub(super) fn kdeglobals() -> PathBuf {
    config_home().join("kdeglobals")
}

pub(super) fn apply_kde_config(state: &mut SyncState) -> io::Result<()> {
    let path = kdeglobals();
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
    let saved = state.kde_scheme.as_mut().expect("KDE state was saved");
    commit_saved_update(saved, colors::KDE_SCHEME);
    save_state(state).map_err(io::Error::other)
}

pub(super) fn restore_kde_config(state: &mut SyncState) -> io::Result<()> {
    let Some(saved) = &state.kde_scheme else {
        return Ok(());
    };
    let path = kdeglobals();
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
