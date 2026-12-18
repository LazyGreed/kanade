//! Theme Studio keeps drafts separate from the auto-saving controls.

use std::fs::OpenOptions;
use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::{Settings, change_all, file::Entry, ring};
use crate::atomic::{self, Mode};
use crate::config::{self, Config};
use kanade_runtime::{TextInput, service::Service};
use toml::{Table, Value};

pub(super) const PATH: &str = "Theme file path";
pub(super) const NAME: &str = "Theme name";
pub(super) const DESTINATION: &str = "Theme export path";
pub(super) const FONT_SEARCH: &str = "Theme font search";
pub(super) const NUMBERS: &[(&str, &str)] = &[
    ("appearance.scale", "Theme interface size"),
    ("appearance.spacing", "Theme spacing"),
    ("appearance.radius", "Theme radius"),
    ("appearance.opacity", "Theme opacity"),
    ("appearance.ambient", "Theme ambient light"),
    ("appearance.gradient_angle", "Theme gradient angle"),
];
pub(super) const FIELDS: &[(&str, &str)] = &[
    ("appearance.custom_accent", "Theme accent"),
    ("appearance.surface", "Theme surface"),
    ("appearance.foreground", "Theme foreground"),
    ("appearance.gradient_end", "Theme gradient end"),
];

#[derive(Clone)]
pub(crate) struct Draft {
    pub(crate) name: String,
    pub(crate) appearance: Table,
}

impl Draft {
    pub(super) fn current(base: &Config) -> Self {
        // Only global visual preferences belong in a portable draft. In particular,
        // app overrides would expose installed apps and prevent Studio reimport.
        let appearance = [
            "profile",
            "tone",
            "finish",
            "shape",
            "accent",
            "custom_accent",
            "surface",
            "foreground",
            "gradient_end",
            "gradient_angle",
            "noise",
            "ambient",
            "font",
            "scale",
            "opacity",
            "spacing",
            "radius",
            "blur_enabled",
            "icon_theme",
            "cursor_theme",
        ]
        .into_iter()
        .filter_map(|key| {
            let setting = config::setting(&format!("appearance.{key}")).ok()?;
            Some((key.to_owned(), setting.kind.value(base)?))
        })
        .collect();
        Self {
            name: "My theme".into(),
            appearance,
        }
    }

    pub(super) fn valid_name(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.chars().count() <= 80
            && !self.name.contains(char::is_control)
    }

    fn export(&self, path: &Path) -> Result<(), String> {
        if !self.valid_name() {
            return Err("Enter a theme name of 1 to 80 characters on one line.".into());
        }
        // Path::file_name strips trailing separators and `/.` from directory paths.
        let destination = path.to_str().ok_or("Expected a UTF-8 path.")?;
        if destination.ends_with('/') || destination.ends_with("/.") {
            return Err("Enter a file name after the directory.".into());
        }
        let name = path.file_name().ok_or("Enter a new file path.")?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let dir = parent
            .canonicalize()
            .map_err(|e| format!("{}: {e}", parent.display()))?;
        let target = dir.join(name);
        for place in config::places() {
            let reserved = match place {
                config::Place::Directory(folder) => folder.canonicalize().is_ok_and(|p| p == dir),
                config::Place::File(file) => {
                    file.file_name() == Some(name)
                        && file
                            .parent()
                            .is_some_and(|p| p.canonicalize().is_ok_and(|p| p == dir))
                }
            };
            if reserved {
                return Err("Choose a file outside Kanade’s configuration and settings.".into());
            }
        }
        let document = Table::from_iter([
            ("version".into(), Value::Integer(1)),
            ("name".into(), Value::String(self.name.clone())),
            ("appearance".into(), Value::Table(self.appearance.clone())),
        ]);
        let text = toml::to_string(&document).map_err(|e| e.to_string())?;
        if text.len() > 16 * 1024 {
            return Err("Theme exceeds 16 KiB.".into());
        }
        // Run the same checks as Import before publishing. Linking the staged
        // file fails if the destination already exists, even after a race.
        let staged =
            atomic::stage(&target, text.as_bytes(), Mode::Private).map_err(|e| e.to_string())?;
        let loaded = Self::load(staged.path().to_str().ok_or("Expected a UTF-8 path.")?)?;
        if loaded.name != self.name || loaded.appearance != self.appearance {
            return Err("The exported file did not preserve the theme. No file was saved.".into());
        }
        std::fs::hard_link(staged.path(), &target).map_err(|e| format!("{}: {e}", target.display()))
    }

    pub(super) fn preview(&self, base: &Config) -> (Config, Vec<String>) {
        let mut preview = base.clone();
        let table =
            Table::from_iter([("appearance".into(), Value::Table(self.appearance.clone()))]);
        let errors = if self.appearance.is_empty() {
            vec!["Choose a setting before applying or exporting this empty theme.".into()]
        } else {
            config::apply_table(&mut preview, &table)
        };
        preview.appearance.high_contrast = config::get().appearance.high_contrast;
        preview.refresh_tone(crate::clock::unix_seconds());
        (preview, errors)
    }

    pub(super) fn edit(&mut self, base: &Config, entries: Vec<Entry>) {
        for (path, value) in entries {
            let [section, key] = path.as_slice() else {
                continue;
            };
            if section != "appearance" {
                continue;
            }
            let Some(value) = value else {
                // Version 1 themes are overlays. Omitted keys inherit local values.
                self.appearance.remove(key);
                continue;
            };
            if matches!(key.as_str(), "accent" | "finish" | "shape") {
                // Freeze the other profile choices before switching to Custom.
                let (preview, _) = self.preview(base);
                self.appearance
                    .insert("profile".into(), Value::String("custom".into()));
                if preview.appearance.profile != crate::look::Profile::Custom {
                    for key in ["finish", "shape", "accent"] {
                        if let Some(value) = config::setting(&format!("appearance.{key}"))
                            .ok()
                            .and_then(|setting| setting.kind.value(&preview))
                        {
                            self.appearance.insert(key.into(), value);
                        }
                    }
                }
            }
            self.appearance.insert(key.clone(), value);
        }
    }

    fn changes(&self, base: &Config) -> Option<Vec<Entry>> {
        let (_, errors) = self.preview(base);
        errors.is_empty().then(|| {
            self.appearance
                .iter()
                .map(|(key, value)| (vec!["appearance".into(), key.clone()], Some(value.clone())))
                .collect()
        })
    }
}

impl Settings {
    fn discard_theme(&mut self) {
        self.theme_pack = None;
        self.theme_error = None;
    }

    pub(super) fn previewing_theme(&self) -> bool {
        self.page == "appearance" && !self.searching() && self.theme_pack.is_some()
    }
}

#[derive(Default)]
pub(super) struct Gallery {
    pub bundled: Vec<Draft>,
    local: Option<LocalGallery>,
    scanning: Option<u64>,
}

struct LocalGallery {
    visit: u64,
    drafts: Vec<Draft>,
    status: String,
}

impl Service for Gallery {
    fn new() -> Self {
        let mut bundled = Vec::new();
        if let Ok(dusk) = include_str!("../../examples/community/dusk.toml").parse::<Table>()
            && let Some(name) = dusk.get("name").and_then(Value::as_str)
            && let Some(appearance) = dusk.get("appearance").and_then(Value::as_table)
        {
            bundled.push(Draft {
                name: name.into(),
                appearance: appearance.clone(),
            });
        }
        for (name, profile, tone) in [
            ("Notebook", "notebook", "light"),
            ("Glass", "glass", "dark"),
        ] {
            bundled.push(Draft {
                name: name.into(),
                appearance: Table::from_iter([
                    ("profile".into(), Value::String(profile.into())),
                    ("tone".into(), Value::String(tone.into())),
                ]),
            });
        }
        Self {
            bundled,
            ..Self::default()
        }
    }
}

impl Gallery {
    pub(super) fn local(&self, settings: &Settings) -> Option<(&[Draft], &str)> {
        self.local
            .as_ref()
            .filter(|local| local.visit == settings.visit_generation)
            .map(|local| (local.drafts.as_slice(), local.status.as_str()))
    }

    pub(super) fn busy(&self, settings: &Settings) -> bool {
        self.scanning == Some(settings.visit_generation)
    }

    fn start(&mut self, visit: u64) -> bool {
        if self.scanning == Some(visit) {
            return false;
        }
        self.scanning = Some(visit);
        self.local = None;
        true
    }

    fn finish(&mut self, visit: u64, result: Result<(Vec<Draft>, String), String>) {
        if self.scanning != Some(visit) {
            return;
        }
        self.scanning = None;
        let (drafts, status) = result.unwrap_or_else(|error| (Vec::new(), error));
        self.local = Some(LocalGallery {
            visit,
            drafts,
            status,
        });
    }

    fn scan(folder: &Path, standard: bool) -> Result<(Vec<Draft>, String), String> {
        const ENTRIES: usize = 512;
        const FILES: usize = 24;
        // Keep enumeration and subsequent opens in the same directory across renames.
        let root = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
            .open(folder)
        {
            Ok(root) => root,
            Err(error) if standard && error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((
                    Vec::new(),
                    format!(
                        "Create {} and add .toml themes, then browse again.",
                        folder.display()
                    ),
                ));
            }
            Err(error) => return Err(format!("{}: {error}", folder.display())),
        };
        let directory = std::fs::read_dir(format!("/proc/self/fd/{}", root.as_raw_fd()))
            .map_err(|error| format!("{}: {error}", folder.display()))?;
        let mut files = Vec::new();
        let mut entries = directory.take(ENTRIES + 1);
        for entry in entries.by_ref().take(ENTRIES) {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.path().extension().is_some_and(|ext| ext == "toml")
                && entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                files.push(entry.path());
            }
        }
        let truncated = entries.next().is_some() || files.len() > FILES;
        files.sort();
        let mut local = Vec::new();
        let mut skipped = 0;
        for path in files.iter().take(FILES) {
            // Pin the entry without opening a device or FIFO if it changed after enumeration.
            // The shared, size-limited theme validator accepts paths only.
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
                .open(path);
            let draft = file.ok().and_then(|file| {
                if !file.metadata().ok()?.is_file() {
                    return None;
                }
                Draft::load(&format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
            });
            match draft {
                Some(draft) => local.push(draft),
                None => skipped += 1,
            }
        }
        let mut status = if local.is_empty() {
            format!(
                "No usable themes found in {}. Add a .toml theme and browse again.",
                folder.display()
            )
        } else {
            format!("Local themes ({}) · {}", local.len(), folder.display())
        };
        if skipped > 0 {
            status.push_str(&format!(" · {skipped} invalid or unreadable"));
        }
        if truncated {
            status.push_str(&format!(" · Checked up to {FILES} TOML files in the first {ENTRIES} entries. Import others by path."));
        }
        Ok((local, status))
    }
}

fn themes_folder(path: &str) -> Option<PathBuf> {
    if !path.trim().is_empty() {
        return Some(PathBuf::from(path.trim()));
    }
    config::places().into_iter().find_map(|place| match place {
        config::Place::Directory(dir) => Some(dir.join("themes")),
        config::Place::File(_) => None,
    })
}

pub(super) fn browse() {
    let visit = {
        let mut settings = Settings::write();
        if !Gallery::write().start(settings.visit_generation) {
            return;
        }
        settings.theme_error = None;
        settings.visit_generation
    };
    let path = TextInput::text(PATH);
    let worker = std::thread::Builder::new()
        .name("kanade-themes".into())
        .spawn(move || {
            let result = themes_folder(&path)
                .ok_or_else(|| "Enter a theme folder path.".to_owned())
                .and_then(|folder| Gallery::scan(&folder, path.trim().is_empty()));
            Gallery::write().finish(visit, result);
        });
    if let Err(error) = worker {
        Gallery::write().finish(visit, Err(format!("Could not browse themes: {error}")));
    }
}

pub(super) fn import() {
    let path = TextInput::text(PATH);
    if path.trim().is_empty() || Path::new(path.trim()).is_dir() {
        return browse();
    }
    match Draft::load(path.trim()) {
        Ok(draft) => begin(draft),
        Err(error) => {
            Settings::write().theme_error = Some(format!("Could not import theme: {error}"))
        }
    }
}

pub(super) fn new_theme() {
    let draft = Draft::current(&Settings::read().read);
    begin(draft);
}

pub(super) fn begin(draft: Draft) {
    let mut settings = Settings::write();
    TextInput::set_text(NAME, &draft.name);
    TextInput::set_text(DESTINATION, "");
    let (preview, _) = draft.preview(&settings.read);
    TextInput::set_text(FONT_SEARCH, "");
    for &(key, id) in NUMBERS {
        if let Some(value) = config::setting(key)
            .ok()
            .and_then(|setting| setting.kind.value(&preview))
        {
            TextInput::set_text(id, &value.to_string());
        }
    }
    for &(key, id) in FIELDS {
        let value = config::setting(key)
            .ok()
            .and_then(|setting| setting.kind.value(&preview));
        TextInput::set_text(
            id,
            value.as_ref().and_then(Value::as_str).unwrap_or_default(),
        );
    }
    settings.theme_error = None;
    settings.theme_pack = Some(draft);
    ring::focus_stop("pill Cancel theme");
}

pub(super) fn rename(name: String) {
    let mut settings = Settings::write();
    settings.theme_error = None;
    if let Some(draft) = &mut settings.theme_pack {
        draft.name = name;
    }
}

pub(super) fn export() {
    let path = TextInput::text(DESTINATION);
    let path = path.trim();
    let Some(draft) = Settings::read().theme_pack.clone() else {
        return;
    };
    let result = draft.export(Path::new(path));
    Settings::write().theme_error = Some(match result {
        Ok(()) => format!("Exported to {path}. The draft is still open."),
        Err(error) => format!("Could not export theme: {error}"),
    });
}

pub(super) fn edit(entries: Vec<Entry>) {
    let mut settings = Settings::write();
    settings.theme_error = None;
    let Settings {
        read, theme_pack, ..
    } = &mut *settings;
    if let Some(draft) = theme_pack {
        draft.edit(read, entries);
    }
}

pub(super) fn cancel() {
    Settings::write().discard_theme();
    ring::focus_stop("pill Import theme");
}

pub(super) fn apply() {
    let changes = {
        let settings = Settings::read();
        settings
            .theme_pack
            .as_ref()
            .and_then(|draft| draft.changes(&settings.read))
    };
    if let Some(changes) = changes {
        change_all(changes);
        if Settings::read().refused.is_none() {
            cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::path;

    #[test]
    fn bundled_gallery_previews_are_valid_without_changing_settings() {
        let base = Config::default();
        let gallery = Gallery::new();
        let dusk = Draft::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/community/dusk.toml"
        ))
        .unwrap();
        assert_eq!(gallery.bundled[0].appearance, dusk.appearance);
        for draft in gallery.bundled {
            assert!(draft.valid_name());
            assert!(draft.changes(&base).is_some());
        }
        assert!(base.appearance.surface.is_none());
    }

    #[test]
    fn reopening_studio_hides_the_previous_folder_and_drafts() {
        let mut settings = Settings::default();
        let mut gallery = Gallery::new();
        gallery.local = Some(LocalGallery {
            visit: settings.visit_generation,
            drafts: vec![gallery.bundled[0].clone()],
            status: "Local themes (1) · /private/themes".into(),
        });
        let (drafts, status) = gallery.local(&settings).unwrap();
        assert_eq!(drafts.len(), 1);
        assert!(status.contains("/private/themes"));

        settings.release_fonts_and_health();
        assert!(gallery.local(&settings).is_none());
        assert!(!gallery.bundled.is_empty());
    }

    #[test]
    fn a_late_scan_cannot_replace_another_visits_gallery() {
        let mut gallery = Gallery::new();
        assert!(gallery.start(1));
        assert!(!gallery.start(1));
        assert!(gallery.start(2));
        gallery.finish(1, Err("Old folder".into()));
        assert!(gallery.local.is_none());
        assert_eq!(gallery.scanning, Some(2));
        gallery.finish(2, Ok((Vec::new(), "New folder".into())));
        assert_eq!(gallery.local.unwrap().status, "New folder");
        assert!(gallery.scanning.is_none());
    }

    #[test]
    fn blank_paths_use_the_config_themes_folder_and_missing_folders_are_not_created() {
        let expected = config::places().into_iter().find_map(|place| match place {
            config::Place::Directory(dir) => Some(dir.join("themes")),
            _ => None,
        });
        assert_eq!(themes_folder("  "), expected);
        assert_eq!(themes_folder(" ./other "), Some(PathBuf::from("./other")));
        let missing =
            std::env::temp_dir().join(format!("kanade-missing-gallery-{}", std::process::id()));
        let (drafts, status) = Gallery::scan(&missing, true).unwrap();
        assert!(drafts.is_empty());
        assert!(status.contains("Create "));
        assert!(!missing.exists());
        assert!(Gallery::scan(&missing, false).is_err());
    }

    #[test]
    fn gallery_ignores_links_and_directories_and_limits_files_and_entries() {
        let dir = std::env::temp_dir().join(format!("kanade-gallery-limit-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/community/dusk.toml");
        std::os::unix::fs::symlink(source, dir.join("link.toml")).unwrap();
        std::fs::create_dir(dir.join("nested.toml")).unwrap();
        let (drafts, status) = Gallery::scan(&dir, false).unwrap();
        assert!(drafts.is_empty());
        assert!(status.contains("No usable themes"));
        for i in 0..513 {
            std::fs::File::create(dir.join(format!("entry-{i}"))).unwrap();
        }
        let (_, status) = Gallery::scan(&dir, false).unwrap();
        assert!(status.contains("first 512 entries"));
        let many = dir.join("many");
        std::fs::create_dir(&many).unwrap();
        for i in 0..25 {
            std::fs::copy(source, many.join(format!("{i}.toml"))).unwrap();
        }
        let (drafts, status) = Gallery::scan(&many, false).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(drafts.len(), 24);
        assert!(status.contains("24 TOML files"));
    }

    #[test]
    fn local_gallery_only_keeps_valid_drafts_and_previews_from_memory() {
        let dir = std::env::temp_dir().join(format!("kanade-gallery-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("dusk.toml"),
            include_str!("../../examples/community/dusk.toml"),
        )
        .unwrap();
        std::fs::write(dir.join("bad.toml"), "version = 99").unwrap();
        let (local, status) = Gallery::scan(&dir, false).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(Gallery::scan(&dir, false).is_err());
        assert!(status.contains("1 invalid"));
        assert_eq!(local.len(), 1);
        let (preview, errors) = local[0].preview(&Config::default());
        assert!(errors.is_empty());
        assert_eq!(preview.appearance.surface.as_deref(), Some("#222333"));
    }

    #[test]
    fn new_theme_round_trips_visual_settings_without_local_overrides() {
        let mut base = Config::default();
        base.appearance.app_overrides = "kitty=dark".into();
        base.appearance.sync = true;
        base.appearance.surface = Some("#123456".into());
        base.appearance.opacity = 77;
        let mut draft = Draft::current(&base);
        assert!(!draft.appearance.contains_key("app_overrides"));
        assert!(!draft.appearance.contains_key("sync"));
        assert_eq!(draft.appearance["opacity"].as_integer(), Some(77));
        assert_eq!(draft.appearance["surface"].as_str(), Some("#123456"));
        draft.name = r#"Winter "blue""#.into();
        draft
            .appearance
            .insert("surface".into(), Value::String("#123457".into()));
        assert_eq!(base.appearance.surface.as_deref(), Some("#123456"));

        let dir = std::env::temp_dir().join(format!("kanade-studio-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("winter.toml");
        for directory in ["winter.toml/", "winter.toml/."] {
            assert!(draft.export(&dir.join(directory)).is_err());
            assert!(!path.exists());
        }
        draft.export(&path).unwrap();
        let expected = draft.name.clone();
        draft.name = "Replacement".into();
        assert!(draft.export(&path).is_err());
        let loaded = Draft::load(path.to_str().unwrap()).unwrap();
        assert_eq!(loaded.name, expected);
        assert_eq!(loaded.appearance, draft.appearance);
        std::fs::remove_file(&path).unwrap();
        draft
            .appearance
            .insert("surface".into(), Value::String("#12".into()));
        assert!(draft.export(&path).is_err());
        assert!(!path.exists());
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn style_edits_survive_export_and_leave_local_appearance_untouched() {
        use crate::look::{Accent, Corners, Finish, Profile};
        let base = Config::default();
        let mut draft = Draft {
            name: "Print".into(),
            appearance: Table::from_iter([("profile".into(), Value::String("glass".into()))]),
        };
        draft.edit(
            &base,
            vec![(
                path("appearance.finish", None),
                Some(Value::String("paper".into())),
            )],
        );
        let (preview, errors) = draft.preview(&base);
        assert!(errors.is_empty());
        assert_eq!(preview.appearance.profile, Profile::Custom);
        assert_eq!(preview.appearance.finish, Finish::Paper);
        assert_eq!(preview.appearance.shape, Corners::Rounded);
        assert_eq!(preview.appearance.accent, Accent::Wallpaper);
        let edits = [
            ("appearance.shape", Value::String("square".into())),
            ("appearance.font", Value::String("Noto Sans".into())),
            ("appearance.scale", Value::Integer(125)),
            ("appearance.spacing", Value::Integer(110)),
            ("appearance.radius", Value::Integer(14)),
            ("appearance.opacity", Value::Integer(80)),
            ("appearance.ambient", Value::Integer(35)),
            ("appearance.gradient_angle", Value::Integer(120)),
            ("appearance.blur_enabled", Value::Boolean(false)),
        ];
        draft.edit(
            &base,
            edits
                .iter()
                .map(|(key, value)| (path(key, None), Some(value.clone())))
                .collect(),
        );
        let batch = draft.changes(&base).unwrap();
        for (key, value) in edits {
            assert!(batch.contains(&(path(key, None), Some(value))));
        }
        assert_eq!(
            base.appearance.spacing,
            Config::default().appearance.spacing
        );
        let dir = std::env::temp_dir().join(format!("kanade-style-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("print.toml");
        draft.export(&file).unwrap();
        let copy = Draft::load(file.to_str().unwrap()).unwrap();
        assert_eq!(copy.appearance, draft.appearance);
        std::fs::remove_file(&file).unwrap();
        for (key, value) in [
            ("radius", Value::Integer(49)),
            ("spacing", Value::Integer(-1)),
            ("font", Value::String("../not-a-family".into())),
            ("font", Value::String("x".repeat(16 * 1024))),
        ] {
            let mut bad = copy.clone();
            bad.appearance.insert(key.into(), value);
            if key != "font" {
                assert!(bad.changes(&base).is_none());
            }
            assert!(bad.export(&file).is_err());
            assert!(!file.exists());
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn clearing_a_color_inherits_the_local_value_and_omits_it_from_apply() {
        let mut base = Config::default();
        base.appearance.surface = Some("#123456".into());
        let mut draft = Draft {
            name: "Overlay".into(),
            appearance: Table::from_iter([
                ("surface".into(), Value::String("#abcdef".into())),
                ("opacity".into(), Value::Integer(77)),
            ]),
        };
        let clear = (path("appearance.surface", None), None);
        draft.edit(&base, vec![clear.clone()]);
        let (preview, errors) = draft.preview(&base);
        assert!(errors.is_empty());
        assert_eq!(preview.appearance.surface, base.appearance.surface);
        assert_eq!(
            draft.changes(&base).unwrap(),
            vec![(path("appearance.opacity", None), Some(Value::Integer(77)))]
        );

        draft.appearance = Table::from_iter([("surface".into(), Value::String("#abcdef".into()))]);
        draft.edit(&base, vec![clear]);
        assert!(draft.changes(&base).is_none());
    }

    #[test]
    fn edited_accent_survives_a_different_local_profile() {
        use crate::look::{Accent, Profile};
        let mut base = Config::default();
        base.appearance.profile = Profile::Custom;
        let mut draft = Draft {
            name: "Overlay".into(),
            appearance: Table::from_iter([("opacity".into(), Value::Integer(77))]),
        };
        draft.edit(
            &base,
            vec![
                (
                    path("appearance.custom_accent", None),
                    Some(Value::String("#abcdef".into())),
                ),
                (
                    path("appearance.accent", None),
                    Some(Value::String("custom".into())),
                ),
            ],
        );
        base.appearance.profile = Profile::Notebook;
        let (preview, errors) = draft.preview(&base);
        assert!(errors.is_empty());
        assert_eq!(preview.appearance.accent, Accent::Custom);
        assert_eq!(preview.appearance.custom_accent.as_deref(), Some("#abcdef"));
    }

    #[test]
    fn export_name_counts_characters_and_rejects_control_codes() {
        let mut draft = Draft::current(&Config::default());
        for name in ["", " ", "one\ntwo", "tab\t"] {
            draft.name = name.into();
            assert!(!draft.valid_name());
        }
        draft.name = "雪".repeat(80);
        assert!(draft.valid_name());
        draft.name.push('a');
        assert!(!draft.valid_name());
    }

    #[test]
    fn cancelling_an_import_discards_edits_and_export_feedback_only() {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/community/dusk.toml");
        let mut settings = Settings {
            page: "appearance",
            theme_pack: Some(Draft::load(source).unwrap()),
            theme_error: Some("File exists".into()),
            ..Settings::default()
        };
        settings.read.appearance.surface = Some("#333333".into());
        assert!(settings.previewing_theme());
        let draft = settings.theme_pack.as_mut().unwrap();
        draft.name = "Changed".into();
        draft
            .appearance
            .insert("surface".into(), Value::String("#444444".into()));
        settings.discard_theme();
        assert!(!settings.previewing_theme());
        assert!(settings.theme_error.is_none());
        assert_eq!(settings.read.appearance.surface.as_deref(), Some("#333333"));
        assert!(settings.history.is_empty());
        let original = Draft::load(source).unwrap();
        assert_eq!(original.name, "Dusk");
        assert_eq!(original.appearance["surface"].as_str(), Some("#222333"));
    }

    #[test]
    fn dusk_is_a_preview_until_the_validated_batch_is_applied() {
        let mut draft = Draft::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/community/dusk.toml"
        ))
        .unwrap();
        let base = Config::default();
        let (preview, errors) = draft.preview(&base);
        assert!(errors.is_empty());
        assert_eq!(preview.appearance.surface.as_deref(), Some("#222333"));
        assert!(base.appearance.surface.is_none());
        let changes = draft.changes(&base).unwrap();
        assert_eq!(changes.len(), draft.appearance.len());
        assert!(changes.iter().all(|(path, value)| path[0] == "appearance"
            && value.as_ref() == draft.appearance.get(&path[1])));
        draft
            .appearance
            .insert("surface".into(), Value::String("#12".into()));
        assert!(draft.changes(&base).is_none());
        assert!(base.appearance.surface.is_none());
    }
}
