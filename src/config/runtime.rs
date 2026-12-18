use super::*;

/*
 * a config in effect, with each overridden output's config resolved once, so a view drawing a
 * frame only looks one up
 */
pub(super) struct Effect {
    pub(super) config: Arc<Config>,
    pub(super) outputs: BTreeMap<String, Arc<Config>>,
}

impl Effect {
    pub(super) fn new(config: Config) -> Self {
        let outputs = config
            .outputs
            .keys()
            .map(|name| (name.clone(), Arc::new(config.on(name).into_owned())))
            .collect();

        Effect {
            config: Arc::new(config),
            outputs,
        }
    }
}

// tests never read the user's files, so they see the defaults
pub(super) static CURRENT: LazyLock<RwLock<Effect>> = LazyLock::new(|| {
    let config = if cfg!(test) {
        Config::default()
    } else {
        let (config, problems, applied) = read_applied();

        for problem in &problems {
            eprintln!("kanade: {problem}");
        }

        *SKIPPED.locked() = problems;
        *APPLIED.locked() = applied;
        config
    };

    RwLock::new(Effect::new(config))
});

// what the config read at start skipped; a config a reload applies skipped nothing
pub(super) static SKIPPED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn skipped() -> Vec<String> {
    LazyLock::force(&CURRENT);

    SKIPPED.locked().clone()
}

// the paths whose contents the config read at start applied, none of a file it could not take
pub(super) static APPLIED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/*
 * what the config in effect at start was read from: the paths whose contents applied. A reload says
 * its own, since only it knows what it has just applied
 */
pub fn applied() -> Vec<PathBuf> {
    LazyLock::force(&CURRENT);

    APPLIED.locked().clone()
}

/*
 * a reload, which every window that read the config draws again for: reading the config through
 * `get` or `on` reads this too. Its guards are taken and dropped at once, never held while taking another lock
 */
#[derive(Default)]
pub struct Reloads;

impl Service for Reloads {
    fn new() -> Self {
        Self
    }

    // only `install` changes it
    fn listen() {}
}

// the config in effect; a reload swaps it whole, so one read never mixes two
pub fn get() -> Arc<Config> {
    // subscribes the window being drawn, if any, to reloads
    drop(Reloads::read());

    CURRENT.reading().config.clone()
}

// the config in effect on one output, its overrides over the global one, as `Config::on` gives it
pub fn on(output: &str) -> Arc<Config> {
    drop(Reloads::read());

    let effect = CURRENT.reading();

    effect.outputs.get(output).unwrap_or(&effect.config).clone()
}

// a reload's config replaces the one in effect (`crate::reload`)
pub fn install(config: Config) {
    *CURRENT.writing() = Effect::new(config);
}

/*
 * the interface scale in effect and each overridden output's own, as the runtime takes them: the
 * global scale first, then the outputs whose config overrides it
 */
pub fn ui_scales(config: &Config) -> (f32, Vec<(String, f32)>) {
    let outputs = config
        .outputs
        .keys()
        .map(|name| (name.clone(), config.on(name).appearance.ui_scale()))
        .collect();

    (config.appearance.ui_scale(), outputs)
}

// draws again every window that read the config, once a reload has applied all of it
pub fn announce() {
    drop(Reloads::write());
}

/*
 * every layer read over the defaults, and what did not apply as `file:line: what`, in layer order;
 * at start each problem is skipped alone, a reload refuses the lot
 */
pub fn read() -> (Config, Vec<String>) {
    let (config, problems, _) = read_applied();

    (config, problems)
}

// `read`, with the paths whose contents applied: what `crate::reload` keeps as the last good
// config's paths, since a file the read could not take applied nothing
pub fn read_applied() -> (Config, Vec<String>, Vec<PathBuf>) {
    let (mut config, problems, applied) = layers_applied(true);

    if config.appearance.accessibility {
        let desktop = accessibility::current();

        if desktop.reduced_motion {
            config.island.motion = Mode::Reduced;
        }

        config.appearance.high_contrast = desktop.higher_contrast;
    }

    config.refresh_tone(crate::clock::unix_seconds());

    if let Some(motion) = motion(env::var_os("KANADE_REDUCED_MOTION").as_deref()) {
        config.island.motion = motion;
    }

    (config, problems, applied)
}

/*
 * the layers as `read` gives them but without KANADE_REDUCED_MOTION and the desktop's accessibility
 * preferences, which no file sets, and only
 * with the settings file for `settings`: without it is what a value there is compared with
 */
pub fn layers(settings: bool) -> (Config, Vec<String>) {
    let (config, problems, _) = layers_applied(settings);

    (config, problems)
}

// `layers`, with the paths whose contents applied: one the read could not take, or that TOML or its
// `schema_version` refused whole, contributed nothing and is not among them
pub fn layers_applied(settings: bool) -> (Config, Vec<String>, Vec<PathBuf>) {
    let home = env::var("HOME").ok();
    let mut problems = Vec::new();
    let files = files(home.as_deref(), settings, &mut problems);
    let (config, applied) = layers_at(&files, home.as_deref(), &mut problems);

    (config, problems, applied)
}

// `layers_applied` over the files named, in the order they apply, and what did not apply added to
// `problems`
pub(super) fn layers_at(
    files: &[PathBuf],
    home: Option<&str>,
    problems: &mut Vec<String>,
) -> (Config, Vec<PathBuf>) {
    let mut config = Config::default();
    let mut applied = Vec::new();

    for path in files {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                problems.push(format!("{} unreadable, skipped: {error}", path.display()));
                continue;
            }
        };

        let (what, any) = layer(&mut config, &text, MIGRATIONS, home);

        problems.extend(
            what.into_iter()
                .map(|(line, problem)| format!("{}:{line}: {problem}", path.display())),
        );

        if any {
            applied.push(path.clone());
        }
    }

    (config, applied)
}

// the settings file, the one layer Kanade writes
pub fn settings_file() -> Option<PathBuf> {
    settings_path(env::var("HOME").ok().as_deref())
}

pub(super) fn settings_path(home: Option<&str>) -> Option<PathBuf> {
    base("XDG_STATE_HOME", ".local/state", home).map(|dir| dir.join("kanade/settings.toml"))
}

// where a layer's file may appear, so `crate::reload` can watch for one
pub enum Place {
    // the config directory, any `*.toml` in it
    Directory(PathBuf),

    // the settings file
    File(PathBuf),
}

pub fn places() -> Vec<Place> {
    let home = env::var("HOME").ok();
    let home = home.as_deref();

    base("XDG_CONFIG_HOME", ".config", home)
        .map(|dir| Place::Directory(dir.join("kanade")))
        .into_iter()
        .chain(settings_path(home).map(Place::File))
        .collect()
}

// a file in the config directory that is a layer: `*.toml`, not hidden
pub fn layer_name(name: &OsStr) -> bool {
    !name.as_encoded_bytes().starts_with(b".")
        && Path::new(name).extension() == Some(OsStr::new("toml"))
}

// every layer's file, in the order they apply; the settings file, the last, only for `settings`
pub(super) fn files(
    home: Option<&str>,
    settings: bool,
    problems: &mut Vec<String>,
) -> Vec<PathBuf> {
    let mut files = base("XDG_CONFIG_HOME", ".config", home)
        .map(|dir| tomls(&dir.join("kanade"), problems))
        .unwrap_or_default();

    if settings {
        files.extend(settings_path(home).filter(|path| !absent(path)));
    }

    files
}

// an XDG base directory: the variable if set to an absolute path, else its default under home
pub fn base(variable: &str, default: &str, home: Option<&str>) -> Option<PathBuf> {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| home.map(|home| Path::new(home).join(default)))
}

// A dangling symlink is a configured layer whose target failed to load.
pub(super) fn absent(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

// the `*.toml` files in a directory by name, leaving out hidden ones; no directory is no files
pub(super) fn tomls(dir: &Path, problems: &mut Vec<String>) -> Vec<PathBuf> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound && absent(dir) => return Vec::new(),
        Err(error) => {
            problems.push(format!("{} unreadable, skipped: {error}", dir.display()));
            return Vec::new();
        }
    };

    let mut files = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                problems.push(format!(
                    "{} unreadable entry, skipped: {error}",
                    dir.display()
                ));
                continue;
            }
        };
        if !layer_name(&entry.file_name()) {
            continue;
        }
        let path = entry.path();
        match path.metadata() {
            Ok(metadata) if metadata.is_file() => files.push(path),
            Ok(_) => (),
            Err(error) => problems.push(format!("{} unreadable, skipped: {error}", path.display())),
        }
    }

    files.sort();
    files
}

pub(super) fn merge_tables(target: &mut toml::Table, source: toml::Table) {
    for (key, value) in source {
        match (target.get_mut(&key), value) {
            (Some(toml::Value::Table(target_sub)), toml::Value::Table(source_sub)) => {
                merge_tables(target_sub, source_sub);
            }
            (_, value) => {
                target.insert(key, value);
            }
        }
    }
}

// reads and merges all `*.toml` files from `XDG_CONFIG_HOME/kanade` into a single `toml::Table`
pub fn user_config_table() -> toml::Table {
    let home = env::var("HOME").ok();
    let mut problems = Vec::new();
    let paths = files(home.as_deref(), false, &mut problems);
    merge_config_paths(&paths)
}

pub(super) fn merge_config_paths(paths: &[PathBuf]) -> toml::Table {
    let mut merged = toml::Table::new();

    for path in paths {
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        if let Ok(table) = settings_table(&text) {
            merge_tables(&mut merged, table);
        }
    }

    merged
}

// KANADE_REDUCED_MOTION set and not empty wins over the files: 0 is off, anything else on
pub(super) fn motion(reduced: Option<&OsStr>) -> Option<Mode> {
    match reduced {
        Some(value) if value.is_empty() => None,
        Some(value) if value == "0" => Some(Mode::Spring),
        Some(_) => Some(Mode::Reduced),
        None => None,
    }
}

#[cfg(test)]
mod runtime_tests {
    use super::*;

    #[test]
    fn merge_config_paths_skips_future_schema_version_files() {
        let dir = env::temp_dir().join(format!("kanade-runtime-schema-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let valid = dir.join("01-base.toml");
        let future = dir.join("02-future.toml");
        fs::write(&valid, "clock = \"12h\"\n").unwrap();
        fs::write(&future, "schema_version = 999\nclock = \"24h\"\n").unwrap();

        let merged = merge_config_paths(&[valid, future]);
        assert_eq!(merged.get("clock").and_then(Value::as_str), Some("12h"));
        assert!(!merged.contains_key("schema_version"));

        let _ = fs::remove_dir_all(&dir);
    }
}
