use super::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct SyncState {
    pub(super) desktop: BTreeMap<String, SavedValue>,
    pub(super) gtk3: Option<SavedGtkConfig>,
    #[serde(default)]
    pub(super) gtk4: Option<SavedGtkConfig>,
    pub(super) qt5ct: Option<SavedQtConfig>,
    pub(super) qt6ct: Option<SavedQtConfig>,
    pub(super) zen: BTreeMap<String, SavedZenProfile>,
    pub(super) zen_restore_pending: bool,
    pub(super) zen_retired: BTreeMap<String, SavedZenProfile>,
    pub(super) gtk_css: BTreeMap<String, colors::SavedGtkCss>,
    // kdeglobals' [UiSettings] ColorScheme, set to Kanade's KDE scheme
    pub(super) kde_scheme: Option<SavedValue>,
    // OBS Studio's [Appearance] Theme, set to Kanade's generated Yami variant
    pub(super) obs_theme: Option<SavedValue>,
    // the Pywalfox host manifest Kanade's replaced, put back when sync goes off
    pub(super) pywalfox_manifest: Option<String>,
    // the last wallpaper scheme, so a restart keeps the applied colors until Matugen answers
    pub(super) colors: Option<Scheme>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct SavedValue {
    pub(super) before: Option<String>,
    pub(super) applied: String,
    #[serde(default)]
    pub(super) pending: Option<String>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub(super) struct SavedZenProfile {
    pub(super) preferences: BTreeMap<String, SavedZenPreference>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct SavedZenPreference {
    pub(super) before: Option<String>,
    pub(super) applied: BTreeSet<String>,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct SavedGtkConfig {
    pub(super) theme: Option<SavedValue>,
    pub(super) prefer_dark: SavedValue,
    #[serde(default)]
    pub(super) icon_theme: Option<SavedValue>,
    #[serde(default)]
    pub(super) cursor_theme: Option<SavedValue>,
    #[serde(default)]
    pub(super) font_name: Option<SavedValue>,
    pub(super) created: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct SavedQtConfig {
    pub(super) scheme: SavedValue,
    pub(super) custom_palette: SavedValue,
    pub(super) style: Option<SavedValue>,
    #[serde(default)]
    pub(super) standard_dialogs: Option<SavedValue>,
    #[serde(default)]
    pub(super) icon_theme: Option<SavedValue>,
    #[serde(default)]
    pub(super) cursor_theme: Option<SavedValue>,
    #[serde(default)]
    pub(super) font: Option<SavedValue>,
}

#[derive(Debug)]
pub(super) struct StateLoadError {
    pub(super) kind: io::ErrorKind,
    pub(super) message: String,
}

impl StateLoadError {
    pub(super) fn is_retryable(&self) -> bool {
        matches!(
            self.kind,
            io::ErrorKind::Interrupted
                | io::ErrorKind::WouldBlock
                | io::ErrorKind::TimedOut
                | io::ErrorKind::Other
        )
    }
}

pub(super) static WORKER: OnceLock<Option<Sender<Request>>> = OnceLock::new();

fn resolve_xdg(
    var: Option<&std::ffi::OsStr>,
    default: &str,
    home: Option<&Path>,
) -> Option<PathBuf> {
    var.filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| home.filter(|h| h.is_absolute()).map(|h| h.join(default)))
}

pub(super) fn config_home() -> Option<PathBuf> {
    let home = home_dir();
    resolve_xdg(
        env::var_os("XDG_CONFIG_HOME").as_deref(),
        ".config",
        home.as_deref(),
    )
}

pub(super) fn state_path() -> Option<PathBuf> {
    state_dir().map(|dir| dir.join("appearance-sync.json"))
}

pub(crate) fn state_dir() -> Option<PathBuf> {
    let home = home_dir();
    resolve_xdg(
        env::var_os("XDG_STATE_HOME").as_deref(),
        ".local/state",
        home.as_deref(),
    )
    .map(|dir| dir.join("kanade"))
}

pub(super) fn data_home() -> Option<PathBuf> {
    let home = home_dir();
    resolve_xdg(
        env::var_os("XDG_DATA_HOME").as_deref(),
        ".local/share",
        home.as_deref(),
    )
}

pub(super) fn data_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = data_home().into_iter().collect();
    let configured = env::var_os("XDG_DATA_DIRS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/local/share:/usr/share"));
    if env::var_os("XDG_DATA_DIRS").is_some() {
        dirs.extend(env::split_paths(&configured).filter(|dir| dir.is_absolute()));
    } else {
        dirs.extend([
            PathBuf::from("/usr/local/share"),
            PathBuf::from("/usr/share"),
        ]);
    }
    unique_paths(dirs)
}

pub(super) fn unique_paths(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    paths
        .into_iter()
        .filter(|path| seen.insert(path.clone()))
        .collect()
}

pub(super) fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

pub(crate) fn home_dir() -> Option<PathBuf> {
    env_path("HOME")
}

pub(super) fn load_state() -> Result<SyncState, StateLoadError> {
    let Some(path) = state_path() else {
        return Err(StateLoadError {
            kind: io::ErrorKind::NotFound,
            message: String::from("neither XDG_STATE_HOME nor HOME is an absolute path"),
        });
    };
    load_state_at(&path)
}

pub(super) fn load_state_at(path: &Path) -> Result<SyncState, StateLoadError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(SyncState::default()),
        Err(error) => {
            return Err(StateLoadError {
                kind: error.kind(),
                message: format!("could not inspect {}: {error}", path.display()),
            });
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(StateLoadError {
            kind: io::ErrorKind::InvalidInput,
            message: format!("{} is not a regular state file", path.display()),
        });
    }
    let bytes = fs::read(path).map_err(|error| StateLoadError {
        kind: error.kind(),
        message: format!("could not read {}: {error}", path.display()),
    })?;
    serde_json::from_slice(&bytes).map_err(|error| StateLoadError {
        kind: io::ErrorKind::InvalidData,
        message: format!("could not parse {}: {error}", path.display()),
    })
}

pub(super) fn save_state(state: &SyncState) -> Result<(), String> {
    let path = state_path()
        .ok_or_else(|| String::from("neither XDG_STATE_HOME nor HOME is an absolute path"))?;
    save_state_at(&path, state)
}

pub(super) fn save_state_at(path: &Path, state: &SyncState) -> Result<(), String> {
    if state.desktop.is_empty()
        && state.gtk3.is_none()
        && state.gtk4.is_none()
        && state.qt5ct.is_none()
        && state.qt6ct.is_none()
        && state.zen.is_empty()
        && !state.zen_restore_pending
        && state.zen_retired.is_empty()
        && state.gtk_css.is_empty()
        && state.kde_scheme.is_none()
        && state.pywalfox_manifest.is_none()
        && state.colors.is_none()
    {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!("refusing to remove symlink {}", path.display()));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("could not inspect {}: {error}", path.display())),
        }
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("could not remove {}: {error}", path.display())),
        }
        return Ok(());
    }
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|error| format!("could not encode appearance sync state: {error}"))?;
    atomic_write(path, &bytes)
        .map_err(|error| format!("could not write {}: {error}", path.display()))
}

// replaces a file that keeps its mode; a symlink is never replaced
pub(super) fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mode = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to replace a symlink",
            ));
        }
        Ok(metadata) => Mode::Exactly(metadata.permissions().mode() & 0o777),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Mode::Exactly(0o600),
        Err(error) => return Err(error),
    };

    atomic::write(path, bytes, mode)
}

pub(super) fn take_pending(requests: &Receiver<Request>) -> Option<Request> {
    // The worker folds sync intent and wallpaper updates independently, in queue order.
    requests.try_recv().ok()
}

#[cfg(test)]
mod xdg_tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn resolve_xdg_rejects_relative_paths_and_missing_home() {
        assert_eq!(
            resolve_xdg(Some(OsStr::new("relative/dir")), ".config", None),
            None
        );
        assert_eq!(
            resolve_xdg(
                Some(OsStr::new("relative/dir")),
                ".config",
                Some(Path::new("relative/home"))
            ),
            None
        );
        assert_eq!(
            resolve_xdg(
                Some(OsStr::new("relative/dir")),
                ".config",
                Some(Path::new("/home/user"))
            ),
            Some(PathBuf::from("/home/user/.config"))
        );
        assert_eq!(
            resolve_xdg(
                Some(OsStr::new("/custom/config")),
                ".config",
                Some(Path::new("/home/user"))
            ),
            Some(PathBuf::from("/custom/config"))
        );
    }
}
