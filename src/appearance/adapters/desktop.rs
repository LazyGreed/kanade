use super::*;

pub(super) fn apply(
    appearance: &Appearance,
    generation: Option<&Generation>,
    requests: &Receiver<Request>,
) -> Helper<()> {
    let mut state = match load_state() {
        Ok(state) => state,
        Err(error) => return Helper::Done(Err(error.message)),
    };
    let tone = appearance.tone;
    if let Some(Generation {
        palettes: Some(_),
        scheme,
    }) = generation
        && state.colors.as_ref() != Some(scheme)
    {
        state.colors = Some(scheme.clone());
        if let Err(error) = save_state(&state) {
            return Helper::Done(Err(error));
        }
    }
    let scheme = &finish::scheme(appearance, generation, state.colors.as_ref());

    let current_scheme = match read_setting("color-scheme", requests) {
        Helper::Done(Ok(value)) => value,
        Helper::Done(Err(error)) => {
            eprintln!("kanade: could not read desktop color-scheme: {error}");
            None
        }
        Helper::Superseded(newer) => return Helper::Superseded(newer),
    };

    let current_theme = match read_setting("gtk-theme", requests) {
        Helper::Done(Ok(value)) => value,
        Helper::Done(Err(error)) => {
            eprintln!("kanade: could not read GTK theme: {error}");
            None
        }
        Helper::Superseded(newer) => return Helper::Superseded(newer),
    };

    if let Some(current) = current_scheme {
        match set_desktop(
            "color-scheme",
            preference(tone),
            Some(current),
            &mut state,
            requests,
        ) {
            Helper::Done(Ok(())) => {}
            Helper::Done(Err(error)) => {
                eprintln!("kanade: could not apply desktop preference: {error}")
            }
            Helper::Superseded(newer) => return Helper::Superseded(newer),
        }
    }

    let themes = gtk_theme_names();
    let gtk_theme = gtk_theme_for_tone(tone, &themes).or_else(|| {
        current_theme
            .as_deref()
            .and_then(|current| paired_theme(current, tone, &themes))
    });
    if let (Some(current), Some(target)) = (current_theme.as_deref(), gtk_theme.as_deref()) {
        match set_desktop(
            "gtk-theme",
            target,
            Some(current.to_owned()),
            &mut state,
            requests,
        ) {
            Helper::Done(Ok(())) => {}
            Helper::Done(Err(error)) => eprintln!("kanade: could not apply GTK theme: {error}"),
            Helper::Superseded(newer) => return Helper::Superseded(newer),
        }
    }

    for (key, target) in [
        ("icon-theme", icon_theme_for_tone(tone, &icon_theme_names())),
        (
            "cursor-theme",
            cursor_theme_for_tone(tone, &cursor_theme_names()),
        ),
        ("font-name", FONT_NAME.to_owned()),
    ] {
        let current = match read_setting(key, requests) {
            Helper::Done(Ok(value)) => value,
            Helper::Done(Err(error)) => {
                eprintln!("kanade: could not read desktop {key}: {error}");
                None
            }
            Helper::Superseded(newer) => return Helper::Superseded(newer),
        };
        if let Some(current) = current {
            match set_desktop(key, &target, Some(current), &mut state, requests) {
                Helper::Done(Ok(())) => {}
                Helper::Done(Err(error)) => {
                    eprintln!("kanade: could not apply desktop {key}: {error}")
                }
                Helper::Superseded(newer) => return Helper::Superseded(newer),
            }
        }
    }

    for which in GtkConfig::ALL {
        if let Err(error) = apply_gtk_config(which, tone, gtk_theme.as_deref(), &mut state) {
            eprintln!(
                "kanade: could not update the {} settings: {error}",
                which.dir()
            );
        }
    }

    if let Err(error) = colors::apply_gtk(scheme, tone, &mut state) {
        eprintln!("kanade: could not write GTK colors: {error}");
    }

    for major in [5, 6] {
        if let Some(newer) = take_pending(requests) {
            return Helper::Superseded(newer);
        }
        if !config_exists(&format!("qt{major}ct/qt{major}ct.conf")) {
            continue;
        }

        let generated = colors::apply_qt(major, scheme, tone)
            .inspect_err(|error| eprintln!("kanade: could not write qt{major}ct colors: {error}"))
            .ok();
        let style = generated.is_some().then(|| colors::palette_style(major));
        match generated.or_else(|| qt_palette(major, tone)) {
            Some(palette) => {
                if let Err(error) = apply_qt_config(major, tone, &palette, style, &mut state) {
                    eprintln!("kanade: could not update qt{major}ct: {error}");
                }
            }
            None => eprintln!("kanade: no qt{major}ct palette for {} mode", tone.name()),
        }
    }

    match colors::apply_kde(scheme, tone) {
        Ok(()) => {
            if let Err(error) = apply_kde_config(&mut state) {
                eprintln!("kanade: could not select the KDE color scheme: {error}");
            }
        }
        Err(error) => eprintln!("kanade: could not write KDE colors: {error}"),
    }

    if let Err(error) = colors::apply_niri(scheme, tone) {
        eprintln!("kanade: could not write niri colors: {error}");
    }
    if let Err(error) = colors::apply_kitty(scheme, tone) {
        eprintln!("kanade: could not write kitty colors: {error}");
    }
    if let Err(error) = colors::apply_apps(scheme, tone) {
        eprintln!("kanade: could not write app colors: {error}");
    }
    if let Err(error) = colors::apply_umbriel(scheme, tone) {
        eprintln!("kanade: could not write umbriel colors: {error}");
    }

    if let Some(newer) = take_pending(requests) {
        return Helper::Superseded(newer);
    }

    if let Err(error) = update_zen_profiles(true, &mut state) {
        eprintln!("kanade: could not update Zen Browser appearance: {error}");
    }

    if let Err(error) = colors::apply_pywalfox(scheme, tone, &mut state) {
        eprintln!("kanade: could not write Pywalfox colors: {error}");
    }

    Helper::Done(Ok(()))
}

pub(super) fn disable(requests: &Receiver<Request>) -> Helper<()> {
    let mut state = match load_state() {
        Ok(state) => state,
        Err(error) => return Helper::Done(Err(error.message)),
    };

    let keys: Vec<String> = state.desktop.keys().cloned().collect();
    for key in keys {
        if let Some(newer) = take_pending(requests) {
            return Helper::Superseded(newer);
        }

        let saved = state.desktop.get(&key).expect("key came from state");
        let current = match read_setting(&key, requests) {
            Helper::Done(Ok(value)) => value,
            Helper::Done(Err(error)) => {
                eprintln!(
                    "kanade: could not read desktop setting {key} while disabling sync: {error}"
                );
                continue;
            }
            Helper::Superseded(newer) => return Helper::Superseded(newer),
        };

        if let Some(before) = restore_value(current.as_deref(), saved) {
            match restore_desktop(&key, before.as_deref(), requests) {
                Helper::Done(Ok(())) => {}
                Helper::Done(Err(error)) => {
                    eprintln!("kanade: could not restore desktop setting {key}: {error}");
                    continue;
                }
                Helper::Superseded(newer) => return Helper::Superseded(newer),
            }
        }
        state.desktop.remove(&key);
        if let Err(error) = save_state(&state) {
            return Helper::Done(Err(error));
        }
    }

    if let Some(newer) = take_pending(requests) {
        return Helper::Superseded(newer);
    }
    for which in GtkConfig::ALL {
        if let Err(error) = restore_gtk_config(which, &mut state) {
            eprintln!(
                "kanade: could not restore the {} settings: {error}",
                which.dir()
            );
        }
    }
    if let Err(error) = colors::restore_gtk(&mut state) {
        eprintln!("kanade: could not remove GTK colors: {error}");
    }

    for major in [5, 6] {
        if let Some(newer) = take_pending(requests) {
            return Helper::Superseded(newer);
        }
        if let Err(error) = restore_qt_config(major, &mut state) {
            eprintln!("kanade: could not restore qt{major}ct: {error}");
        } else if let Err(error) = colors::restore_qt(major) {
            eprintln!("kanade: could not remove qt{major}ct colors: {error}");
        }
    }

    if let Err(error) = restore_kde_config(&mut state) {
        eprintln!("kanade: could not restore the KDE color scheme: {error}");
    } else if let Err(error) = colors::restore_kde() {
        eprintln!("kanade: could not remove KDE colors: {error}");
    }

    if let Err(error) = colors::restore_niri() {
        eprintln!("kanade: could not remove niri colors: {error}");
    }
    if let Err(error) = colors::restore_kitty() {
        eprintln!("kanade: could not remove kitty colors: {error}");
    }
    if let Err(error) = colors::restore_apps() {
        eprintln!("kanade: could not remove app colors: {error}");
    }
    if let Err(error) = colors::restore_umbriel() {
        eprintln!("kanade: could not remove umbriel colors: {error}");
    }

    if let Err(error) = update_zen_profiles(false, &mut state) {
        eprintln!("kanade: could not remove Zen Browser appearance override: {error}");
    }

    if let Err(error) = colors::restore_pywalfox(&mut state) {
        eprintln!("kanade: could not remove Pywalfox colors: {error}");
    }
    state.colors = None;

    if let Err(error) = save_state(&state) {
        return Helper::Done(Err(error));
    }
    Helper::Done(Ok(()))
}

pub(super) fn read_setting(key: &str, requests: &Receiver<Request>) -> Helper<Option<String>> {
    let mut command = Command::new("gsettings");
    command.args(["get", INTERFACE_SCHEMA, key]);

    match run(command, HELPER_TIMEOUT, requests) {
        Helper::Done(Ok(output)) => match parse_gsettings_string(&output) {
            Some(value) => Helper::Done(Ok(Some(value))),
            None => Helper::Done(Err(format!(
                "gsettings returned an invalid string for {key}"
            ))),
        },
        Helper::Done(Err(error)) => Helper::Done(Err(error)),
        Helper::Superseded(newer) => Helper::Superseded(newer),
    }
}

pub(super) fn set_desktop(
    key: &str,
    value: &str,
    current: Option<String>,
    state: &mut SyncState,
    requests: &Receiver<Request>,
) -> Helper<()> {
    let saved = state
        .desktop
        .entry(key.to_owned())
        .or_insert_with(|| SavedValue {
            before: current.clone(),
            applied: current.clone().unwrap_or_else(|| value.to_owned()),
            pending: None,
        });
    begin_saved_update(saved, current, value);

    if let Err(error) = save_state(state) {
        return Helper::Done(Err(error));
    }

    let mut command = Command::new("gsettings");
    command.args(["set", INTERFACE_SCHEMA, key, value]);
    match run(command, HELPER_TIMEOUT, requests) {
        Helper::Done(Ok(_)) => {
            let saved = state.desktop.get_mut(key).expect("setting was saved");
            commit_saved_update(saved, value);
            match save_state(state) {
                Ok(()) => Helper::Done(Ok(())),
                Err(error) => Helper::Done(Err(error)),
            }
        }
        Helper::Done(Err(error)) => Helper::Done(Err(format!("{key}: {error}"))),
        Helper::Superseded(newer) => Helper::Superseded(newer),
    }
}

pub(super) fn restore_desktop(
    key: &str,
    value: Option<&str>,
    requests: &Receiver<Request>,
) -> Helper<()> {
    let mut command = Command::new("gsettings");
    if let Some(value) = value {
        command.args(["set", INTERFACE_SCHEMA, key, value]);
    } else {
        command.args(["reset", INTERFACE_SCHEMA, key]);
    }

    match run(command, HELPER_TIMEOUT, requests) {
        Helper::Done(Ok(_)) => Helper::Done(Ok(())),
        Helper::Done(Err(error)) => Helper::Done(Err(error)),
        Helper::Superseded(newer) => Helper::Superseded(newer),
    }
}

pub(super) fn run(
    command: Command,
    timeout: Duration,
    requests: &Receiver<Request>,
) -> Helper<Vec<u8>> {
    child::run(command, "helper", timeout, || match requests.try_recv() {
        Ok(newer) => Some(Interrupt::Superseded(newer)),
        Err(TryRecvError::Disconnected) => Some(Interrupt::Abort(String::from(
            "appearance sync worker stopped",
        ))),
        Err(TryRecvError::Empty) => None,
    })
}

pub(super) fn preference(tone: Tone) -> &'static str {
    match tone {
        Tone::Dark => "prefer-dark",
        Tone::Light => "prefer-light",
    }
}

pub(super) fn gtk_dark_preference(tone: Tone) -> &'static str {
    match tone {
        Tone::Dark => "1",
        Tone::Light => "0",
    }
}

pub(super) fn parse_gsettings_string(output: &[u8]) -> Option<String> {
    let value = std::str::from_utf8(output).ok()?.trim();
    let value = value.strip_prefix('\'')?.strip_suffix('\'')?;
    Some(value.replace("\\'", "'").replace("\\\\", "\\"))
}

pub(super) fn observe_saved_value(saved: &mut SavedValue, current: Option<String>) {
    if saved
        .pending
        .as_deref()
        .is_some_and(|pending| current.as_deref() == Some(pending))
    {
        saved.applied = saved.pending.take().expect("pending value matched");
    } else {
        saved.pending = None;
    }
    if current.as_deref() != Some(saved.applied.as_str()) && current != saved.before {
        saved.before = current;
    }
}

pub(super) fn begin_saved_update(saved: &mut SavedValue, current: Option<String>, target: &str) {
    observe_saved_value(saved, current);
    saved.pending = Some(target.to_owned());
}

pub(super) fn commit_saved_update(saved: &mut SavedValue, target: &str) {
    saved.applied = target.to_owned();
    saved.pending = None;
}

pub(super) fn restore_value(current: Option<&str>, saved: &SavedValue) -> Option<Option<String>> {
    (current == Some(saved.applied.as_str())
        || saved
            .pending
            .as_deref()
            .is_some_and(|pending| current == Some(pending)))
    .then(|| saved.before.clone())
}

pub(super) fn paired_theme(current: &str, tone: Tone, installed: &[String]) -> Option<String> {
    let base = current
        .strip_suffix("-dark")
        .or_else(|| current.strip_suffix("-Dark"))
        .unwrap_or(current);
    if !installed.iter().any(|name| name == base) {
        return None;
    }

    match tone {
        Tone::Light => Some(base.to_owned()),
        Tone::Dark => installed
            .iter()
            .find(|name| {
                name.strip_prefix(base)
                    .is_some_and(|suffix| suffix.eq_ignore_ascii_case("-dark"))
            })
            .cloned(),
    }
}

// with Kanade's palette, `palette_style` replaces a Kvantum style, which draws its own colors;
// without it, a dark-only style gives way to Fusion in light mode
pub(super) fn qt_style_for_tone(current: &str, tone: Tone, palette_style: Option<&str>) -> String {
    let style = current.to_ascii_lowercase();
    match palette_style {
        Some(palette_style) if style.starts_with("kvantum") => palette_style.to_owned(),
        None if matches!(style.as_str(), "kvantum-dark" | "darkly") && tone == Tone::Light => {
            String::from("Fusion")
        }
        _ => current.to_owned(),
    }
}

pub(super) fn installed_themes(kind: &str, marker: &str) -> Vec<String> {
    let mut names = Vec::new();
    for root in data_dirs()
        .into_iter()
        .map(|path| path.join(kind))
        .chain(home_dir().map(|home| home.join(".icons")))
    {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|file_type| file_type.is_dir())
                && entry.path().join(marker).exists()
                && let Some(name) = entry.file_name().to_str()
            {
                names.push(name.to_owned());
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

pub(super) fn cursor_theme_names() -> Vec<String> {
    installed_themes("icons", "cursors")
}

pub(super) fn icon_theme_names() -> Vec<String> {
    installed_themes("icons", "index.theme")
}

pub(super) fn cursor_theme_for_tone(tone: Tone, installed: &[String]) -> String {
    let preferred = match tone {
        Tone::Dark => CURSOR_DARK,
        Tone::Light => CURSOR_LIGHT,
    };
    if installed.is_empty() || installed.iter().any(|name| name == preferred) {
        return preferred.to_owned();
    }
    if tone == Tone::Light && installed.iter().any(|name| name == CURSOR_DARK) {
        return CURSOR_DARK.to_owned();
    }
    installed
        .first()
        .cloned()
        .unwrap_or_else(|| preferred.to_owned())
}

pub(super) fn icon_theme_for_tone(tone: Tone, installed: &[String]) -> String {
    let preferred = match tone {
        Tone::Dark => ICON_DARK,
        Tone::Light => ICON_LIGHT,
    };
    if installed.is_empty() || installed.iter().any(|name| name == preferred) {
        return preferred.to_owned();
    }
    if tone == Tone::Dark && installed.iter().any(|name| name == ICON_LIGHT) {
        return ICON_LIGHT.to_owned();
    }
    installed
        .first()
        .cloned()
        .unwrap_or_else(|| preferred.to_owned())
}

pub(super) fn gtk_theme_for_tone(tone: Tone, installed: &[String]) -> Option<String> {
    let preferred = match tone {
        Tone::Dark => GTK_THEME_DARK,
        Tone::Light => GTK_THEME_LIGHT,
    };
    installed
        .iter()
        .find(|name| name.as_str() == preferred)
        .cloned()
}

pub(super) fn gtk_theme_names() -> Vec<String> {
    let mut names = Vec::new();
    for root in data_dirs()
        .into_iter()
        .map(|path| path.join("themes"))
        .chain(home_dir().map(|home| home.join(".themes")))
    {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir()
                && let Some(name) = entry.file_name().to_str()
            {
                names.push(name.to_owned());
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

pub(super) fn config_exists(relative: &str) -> bool {
    config_home().join(relative).is_file()
}

// the two GTK settings files Kanade manages; each keeps its own saved state
#[derive(Clone, Copy, Debug)]
pub(super) enum GtkConfig {
    Three,
    Four,
}

impl GtkConfig {
    pub(super) const ALL: [Self; 2] = [Self::Three, Self::Four];

    pub(super) fn dir(self) -> &'static str {
        match self {
            Self::Three => "gtk-3.0",
            Self::Four => "gtk-4.0",
        }
    }

    pub(super) fn path(self) -> PathBuf {
        config_home().join(self.dir()).join("settings.ini")
    }

    pub(super) fn slot(self, state: &mut SyncState) -> &mut Option<SavedGtkConfig> {
        match self {
            Self::Three => &mut state.gtk3,
            Self::Four => &mut state.gtk4,
        }
    }

    pub(super) fn saved(self, state: &SyncState) -> Option<&SavedGtkConfig> {
        match self {
            Self::Three => state.gtk3.as_ref(),
            Self::Four => state.gtk4.as_ref(),
        }
    }
}

pub(super) fn apply_gtk_config(
    which: GtkConfig,
    tone: Tone,
    desktop_theme: Option<&str>,
    state: &mut SyncState,
) -> io::Result<()> {
    let themes = gtk_theme_names();
    apply_gtk_config_with_save(
        which,
        &which.path(),
        tone,
        desktop_theme,
        &themes,
        state,
        save_state,
    )
}

pub(super) fn apply_gtk_config_with_save(
    which: GtkConfig,
    path: &Path,
    tone: Tone,
    desktop_theme: Option<&str>,
    themes: &[String],
    state: &mut SyncState,
    save: impl Fn(&SyncState) -> Result<(), String>,
) -> io::Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is not a regular config file", path.display()),
                ));
            }
            Some(metadata)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let created = metadata.is_none();
    let original = match metadata {
        Some(_) => fs::read_to_string(path)?,
        None => String::new(),
    };
    let current_theme = gtk_ini_value(&original, "Settings", "gtk-theme-name");
    let paired = desktop_theme
        .and_then(|theme| paired_theme(theme, tone, themes))
        .or_else(|| {
            current_theme
                .as_deref()
                .and_then(|theme| paired_theme(theme, tone, themes))
        });
    let dark = gtk_dark_preference(tone);
    let mut updated = original.clone();
    let mut saved = which.slot(state).take().unwrap_or_else(|| SavedGtkConfig {
        theme: current_theme.as_ref().map(|theme| SavedValue {
            before: Some(theme.clone()),
            applied: theme.clone(),
            pending: None,
        }),
        prefer_dark: SavedValue {
            before: gtk_ini_value(&original, "Settings", "gtk-application-prefer-dark-theme"),
            applied: gtk_ini_value(&original, "Settings", "gtk-application-prefer-dark-theme")
                .unwrap_or_else(|| dark.to_owned()),
            pending: None,
        },
        icon_theme: None,
        cursor_theme: None,
        font_name: None,
        created,
    });
    if let Some(theme) = paired.as_deref() {
        let mut saved_theme = saved.theme.take().unwrap_or_else(|| SavedValue {
            before: current_theme.clone(),
            applied: current_theme.clone().unwrap_or_else(|| theme.to_owned()),
            pending: None,
        });
        begin_saved_update(&mut saved_theme, current_theme, theme);
        updated = gtk_ini_set(&updated, "Settings", "gtk-theme-name", theme);
        saved.theme = Some(saved_theme);
    }
    let current_prefer_dark =
        gtk_ini_value(&original, "Settings", "gtk-application-prefer-dark-theme");
    begin_saved_update(&mut saved.prefer_dark, current_prefer_dark, dark);
    updated = gtk_ini_set(
        &updated,
        "Settings",
        "gtk-application-prefer-dark-theme",
        dark,
    );
    let cursor = cursor_theme_for_tone(tone, &cursor_theme_names());
    let icon = icon_theme_for_tone(tone, &icon_theme_names());
    for (key, target, slot) in [
        ("gtk-font-name", FONT_NAME, &mut saved.font_name),
        (
            "gtk-cursor-theme-name",
            cursor.as_str(),
            &mut saved.cursor_theme,
        ),
        ("gtk-icon-theme-name", icon.as_str(), &mut saved.icon_theme),
    ] {
        let current = gtk_ini_value(&original, "Settings", key);
        let value = slot.get_or_insert_with(|| SavedValue {
            before: current.clone(),
            applied: current.clone().unwrap_or_else(|| target.to_owned()),
            pending: None,
        });
        begin_saved_update(value, current, target);
        updated = gtk_ini_set(&updated, "Settings", key, target);
    }

    *which.slot(state) = Some(saved);
    save(state).map_err(io::Error::other)?;
    if updated != original {
        atomic_write(path, updated.as_bytes())?;
    }
    let saved = which.slot(state).as_mut().expect("GTK state was saved");
    if let (Some(target), Some(theme)) = (paired.as_deref(), saved.theme.as_mut()) {
        commit_saved_update(theme, target);
    }
    commit_saved_update(&mut saved.prefer_dark, dark);
    commit_saved_update(
        saved.font_name.as_mut().expect("GTK font was saved"),
        FONT_NAME,
    );
    commit_saved_update(
        saved.cursor_theme.as_mut().expect("GTK cursor was saved"),
        &cursor_theme_for_tone(tone, &cursor_theme_names()),
    );
    commit_saved_update(
        saved.icon_theme.as_mut().expect("GTK icon theme was saved"),
        &icon_theme_for_tone(tone, &icon_theme_names()),
    );
    save(state).map_err(io::Error::other)
}

pub(super) fn restore_gtk_config(which: GtkConfig, state: &mut SyncState) -> io::Result<()> {
    restore_gtk_config_with_save(which, &which.path(), state, save_state)
}

pub(super) fn restore_gtk_config_with_save(
    which: GtkConfig,
    path: &Path,
    state: &mut SyncState,
    save: impl Fn(&SyncState) -> Result<(), String>,
) -> io::Result<()> {
    let Some(saved) = which.saved(state) else {
        return Ok(());
    };
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is not a regular config file", path.display()),
                ));
            }
            Some(metadata)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let Some(_) = metadata else {
        *which.slot(state) = None;
        return save(state).map_err(io::Error::other);
    };

    let original = fs::read_to_string(path)?;
    let mut updated = original.clone();
    if let Some(theme) = &saved.theme {
        restore_gtk_ini_value(&mut updated, "Settings", "gtk-theme-name", theme);
    }
    restore_gtk_ini_value(
        &mut updated,
        "Settings",
        "gtk-application-prefer-dark-theme",
        &saved.prefer_dark,
    );
    for (key, value) in [
        ("gtk-font-name", &saved.font_name),
        ("gtk-cursor-theme-name", &saved.cursor_theme),
        ("gtk-icon-theme-name", &saved.icon_theme),
    ] {
        if let Some(value) = value {
            restore_gtk_ini_value(&mut updated, "Settings", key, value);
        }
    }
    if updated != original {
        if saved.created
            && updated
                .lines()
                .all(|line| line.trim().is_empty() || line.trim() == "[Settings]")
        {
            fs::remove_file(path)?;
        } else {
            atomic_write(path, updated.as_bytes())?;
        }
    }
    *which.slot(state) = None;
    save(state).map_err(io::Error::other)
}
