use super::*;

pub(super) fn update_zen_profiles(enabled: bool, state: &mut SyncState) -> io::Result<()> {
    state.zen_restore_pending = !enabled && !state.zen.is_empty();
    if enabled {
        retire_zen_preferences(state);
    }
    save_state(state).map_err(io::Error::other)?;
    for root in zen_roots() {
        let profiles = root.join("profiles.ini");
        for profile in parse_profiles(&profiles)? {
            let user_js = profile.join("user.js");
            if user_js.is_symlink() {
                eprintln!(
                    "kanade: left Zen profile file alone because it is a symlink: {}",
                    user_js.display()
                );
                continue;
            }
            let original = match fs::read_to_string(&user_js) {
                Ok(text) => text,
                Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
                Err(error) => return Err(error),
            };
            let updated = managed_zen_prefs(&original, enabled)
                .map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?;

            if enabled {
                let unowned = managed_zen_prefs(&original, false)
                    .map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?;
                let prefs_path = profile.join("prefs.js");
                let prefs = read_zen_prefs(&prefs_path)?;
                let profile_state = state
                    .zen
                    .entry(profile.to_string_lossy().into_owned())
                    .or_default();
                for (key, target) in ZEN_PREFS {
                    let current =
                        zen_pref_value(&unowned, key).or_else(|| zen_pref_value(&prefs, key));
                    let saved = profile_state.preferences.entry(key.to_owned()).or_default();
                    remember_zen_preference(saved, current, target.to_owned());
                }
                state.zen_restore_pending = false;
                save_state(state).map_err(io::Error::other)?;
            }

            if updated != original {
                if !enabled && updated.is_empty() {
                    fs::remove_file(&user_js)?;
                } else {
                    atomic_write(&user_js, updated.as_bytes())?;
                }
            }
        }
    }

    if !enabled {
        state.zen_restore_pending = !state.zen.is_empty();
        save_state(state).map_err(io::Error::other)?;
    }
    restore_zen_preferences(state)
}

// moves the saved values of retired preferences aside, to be restored while sync stays on
pub(super) fn retire_zen_preferences(state: &mut SyncState) {
    for (profile, saved) in &mut state.zen {
        for key in ZEN_RETIRED {
            if let Some(preference) = saved.preferences.remove(key) {
                state
                    .zen_retired
                    .entry(profile.clone())
                    .or_default()
                    .preferences
                    .insert(key.to_owned(), preference);
            }
        }
    }
}

pub(super) fn remember_zen_preference(
    saved: &mut SavedZenPreference,
    current: Option<String>,
    target: String,
) {
    let current_is_latest = saved.applied.len() == 1
        && current
            .as_ref()
            .is_some_and(|value| saved.applied.contains(value));
    if !current_is_latest && current != saved.before {
        saved.before = current;
    }
    saved.applied.clear();
    saved.applied.insert(target);
}

pub(super) fn read_zen_prefs(path: &Path) -> io::Result<String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not a regular Zen preferences file", path.display()),
            ))
        }
        Ok(_) => fs::read_to_string(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}

pub(super) fn zen_pref_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(parse_zen_pref_line)
        .filter(|(name, _)| name == key)
        .map(|(_, value)| value)
        .next_back()
}

pub(super) fn parse_zen_pref_line(line: &str) -> Option<(String, String)> {
    let line = line.trim().strip_prefix("user_pref(")?.strip_suffix(");")?;
    let (key, value) = line.split_once(',')?;
    let key = serde_json::from_str::<String>(key.trim()).ok()?;
    let value = serde_json::from_str::<serde_json::Value>(value.trim()).ok()?;
    Some((key, value.to_string()))
}

pub(super) fn restore_zen_preferences(state: &mut SyncState) -> io::Result<()> {
    restore_zen_preferences_with_save(state, save_state)
}

pub(super) fn restore_zen_preferences_with_save(
    state: &mut SyncState,
    save: impl FnOnce(&SyncState) -> Result<(), String>,
) -> io::Result<()> {
    if !state.zen_restore_pending && state.zen_retired.is_empty() {
        return Ok(());
    }
    let retired = restore_saved_zen_map(&mut state.zen_retired, false);
    let restored = if state.zen_restore_pending {
        restore_saved_zen_profiles(state)
    } else {
        Ok(())
    };
    let saved = save(state).map_err(io::Error::other);
    if let Err(error) = &saved {
        eprintln!("kanade: could not save Zen restoration progress: {error}");
    }
    retired.and(restored).and(saved)
}

pub(super) fn restore_saved_zen_profiles(state: &mut SyncState) -> io::Result<()> {
    let restored = restore_saved_zen_map(&mut state.zen, true);
    state.zen_restore_pending = !state.zen.is_empty();
    restored
}

// restores each closed profile's saved preferences and forgets it; `remove_override` also takes
// Kanade's block out of its user.js
pub(super) fn restore_saved_zen_map(
    profiles: &mut BTreeMap<String, SavedZenProfile>,
    remove_override: bool,
) -> io::Result<()> {
    let paths: Vec<String> = profiles.keys().cloned().collect();
    let mut first_error = None;
    for stored_path in paths {
        let profile = PathBuf::from(&stored_path);
        match fs::metadata(&profile) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                if first_error.is_none() {
                    first_error = Some(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("{} is not a Zen profile directory", profile.display()),
                    ));
                }
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                profiles.remove(&stored_path);
                continue;
            }
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(io::Error::new(
                        error.kind(),
                        format!(
                            "could not inspect Zen profile {}: {error}",
                            profile.display()
                        ),
                    ));
                }
                continue;
            }
        }

        let Some(saved) = profiles.get(&stored_path) else {
            continue;
        };
        match restore_zen_profile(&profile, saved, remove_override) {
            Ok(true) => {
                profiles.remove(&stored_path);
            }
            Ok(false) => {}
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}

pub(super) fn restore_zen_profile(
    profile: &Path,
    saved: &SavedZenProfile,
    remove_override: bool,
) -> io::Result<bool> {
    if remove_override {
        remove_zen_override(profile)?;
    }
    if zen_profile_running(profile) {
        return Ok(false);
    }

    let path = profile.join("prefs.js");
    let original = read_zen_prefs(&path)?;
    let updated = restore_zen_pref_values(&original, &saved.preferences);
    if updated != original {
        atomic_write(&path, updated.as_bytes())?;
    }
    Ok(true)
}

pub(super) fn remove_zen_override(profile: &Path) -> io::Result<()> {
    let path = profile.join("user.js");
    let original = read_zen_prefs(&path)?;
    let updated = managed_zen_prefs(&original, false)
        .map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?;
    if updated != original {
        if updated.is_empty() {
            fs::remove_file(path)?;
        } else {
            atomic_write(&path, updated.as_bytes())?;
        }
    }
    Ok(())
}

pub(super) fn restore_zen_pref_values(
    text: &str,
    preferences: &BTreeMap<String, SavedZenPreference>,
) -> String {
    let mut updated = text.to_owned();
    for (key, preference) in preferences {
        let values: Vec<String> = text
            .lines()
            .filter_map(parse_zen_pref_line)
            .filter_map(|(name, value)| (name == *key).then_some(value))
            .collect();
        let Some(applied) = (preference.applied.len() == 1)
            .then(|| preference.applied.iter().next())
            .flatten()
        else {
            continue;
        };
        let Some(current) = values.last() else {
            continue;
        };
        if current != applied
            || values.iter().any(|value| {
                value != applied && preference.before.as_deref() != Some(value.as_str())
            })
        {
            continue;
        }
        updated = set_zen_pref(&updated, key, preference.before.as_deref());
    }
    updated
}

pub(super) fn set_zen_pref(text: &str, key: &str, value: Option<&str>) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut result = String::new();
    let mut inserted = false;
    for raw_line in text.split_inclusive('\n') {
        let line = raw_line
            .strip_suffix('\n')
            .unwrap_or(raw_line)
            .strip_suffix('\r')
            .unwrap_or(raw_line.strip_suffix('\n').unwrap_or(raw_line));
        if parse_zen_pref_line(line).is_some_and(|(name, _)| name == key) {
            if let Some(value) = value
                && !inserted
            {
                result.push_str(&format!("user_pref(\"{key}\", {value});"));
                result.push_str(if raw_line.ends_with("\r\n") {
                    "\r\n"
                } else if raw_line.ends_with('\n') {
                    "\n"
                } else {
                    ""
                });
                inserted = true;
            }
        } else {
            result.push_str(raw_line);
        }
    }
    if let Some(value) = value
        && !inserted
    {
        if !result.is_empty() && !result.ends_with('\n') {
            result.push_str(newline);
        }
        result.push_str(&format!("user_pref(\"{key}\", {value});"));
        if text.ends_with('\n') {
            result.push_str(newline);
        }
    }
    result
}

pub(super) fn zen_profile_running(profile: &Path) -> bool {
    let lock = profile.join("lock");
    match fs::symlink_metadata(&lock) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            let Ok(target) = fs::read_link(lock) else {
                return true;
            };
            let target = target.to_string_lossy();
            let Some((_, pid)) = target.rsplit_once('+') else {
                return true;
            };
            pid.parse::<u32>()
                .is_ok_and(|pid| Path::new("/proc").join(pid.to_string()).exists())
        }
        Ok(_) => true,
        // Gecko may leave `.parentlock` behind after the process exits. A live profile
        // advertises its PID through the `lock` symlink above.
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

pub(super) fn zen_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = config_home()
        .map(|dir| dir.join("zen"))
        .into_iter()
        .collect();
    if let Some(home) = home_dir() {
        roots.push(home.join(".zen"));
    }
    roots.sort();
    roots.dedup();
    roots
}

pub(super) fn parse_profiles(path: &Path) -> io::Result<Vec<PathBuf>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let root = path.parent().unwrap_or_else(|| Path::new("."));
    let mut section = String::new();
    let mut profile_path: Option<String> = None;
    let mut relative = true;
    let mut profiles = Vec::new();

    let finish = |section: &str,
                  profile_path: &mut Option<String>,
                  relative: bool,
                  profiles: &mut Vec<PathBuf>| {
        if !section.starts_with("Profile") {
            profile_path.take();
            return;
        }
        if let Some(path) = profile_path.take() {
            let profile = PathBuf::from(path);
            let profile = if relative {
                root.join(profile)
            } else {
                profile
            };
            profiles.push(profile);
        }
    };

    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            finish(&section, &mut profile_path, relative, &mut profiles);
            section = name.trim().to_owned();
            relative = true;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "Path" {
            profile_path = Some(value.trim().to_owned());
        } else if key.trim() == "IsRelative" {
            relative = value.trim() != "0";
        }
    }
    finish(&section, &mut profile_path, relative, &mut profiles);

    profiles.retain(|profile| profile.is_dir());
    profiles.sort();
    profiles.dedup();
    Ok(profiles)
}

pub(super) fn managed_zen_prefs(text: &str, enabled: bool) -> Result<String, &'static str> {
    let lines = text.split_inclusive('\n').collect::<Vec<_>>();
    let has_marker = lines.iter().any(|line| {
        matches!(
            line.trim_end_matches(['\r', '\n']),
            ZEN_BEGIN | ZEN_END | ZEN_PREFIX_NEWLINE | ZEN_PREFIX_NO_NEWLINE
        )
    });
    if !enabled && !has_marker {
        return Ok(text.to_owned());
    }

    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut kept = String::new();
    let mut skipping = false;
    let mut after_block = false;
    for raw_line in lines {
        let line = raw_line
            .strip_suffix('\n')
            .unwrap_or(raw_line)
            .strip_suffix('\r')
            .unwrap_or_else(|| raw_line.strip_suffix('\n').unwrap_or(raw_line));
        match line {
            ZEN_PREFIX_NEWLINE => {}
            ZEN_PREFIX_NO_NEWLINE => {
                if kept.ends_with("\r\n") {
                    kept.truncate(kept.len() - 2);
                } else if kept.ends_with('\n') {
                    kept.pop();
                }
            }
            ZEN_BEGIN => {
                if skipping {
                    return Err("nested managed block in Zen user.js");
                }
                skipping = true;
            }
            ZEN_END => {
                if !skipping {
                    return Err("unmatched managed block marker in Zen user.js");
                }
                skipping = false;
                after_block = true;
            }
            _ if !skipping => {
                if after_block && !kept.is_empty() && !kept.ends_with('\n') {
                    kept.push_str(newline);
                }
                kept.push_str(raw_line);
            }
            _ => {}
        }
    }
    if skipping {
        return Err("unterminated managed block in Zen user.js");
    }

    if !enabled {
        return Ok(kept);
    }
    let prefix_newline = kept.ends_with('\n');
    if !kept.is_empty() {
        if !prefix_newline {
            kept.push_str(newline);
        }
        kept.push_str(if prefix_newline {
            ZEN_PREFIX_NEWLINE
        } else {
            ZEN_PREFIX_NO_NEWLINE
        });
        kept.push_str(newline);
    }
    kept.push_str(ZEN_BEGIN);
    kept.push_str(newline);
    for (key, value) in ZEN_PREFS {
        kept.push_str(&format!("user_pref(\"{key}\", {value});"));
        kept.push_str(newline);
    }
    kept.push_str(ZEN_END);
    if prefix_newline {
        kept.push_str(newline);
    }
    Ok(kept)
}
