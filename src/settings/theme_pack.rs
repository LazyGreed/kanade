//! Theme Studio keeps drafts separate from the auto-saving controls.

use std::path::Path;

use super::{Settings, change_all, file::Entry, ring};
use crate::atomic::{self, Mode};
use crate::config::{self, Config};
use kanade_runtime::{TextInput, service::Service};
use toml::{Table, Value};

pub(super) const PATH: &str = "Theme file path";
pub(super) const NAME: &str = "Theme name";
pub(super) const DESTINATION: &str = "Theme export path";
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
        // Run the same checks as Import before publishing. Linking the staged
        // file fails if the destination already exists, even after a race.
        let staged =
            atomic::stage(&target, text.as_bytes(), Mode::Private).map_err(|e| e.to_string())?;
        Self::load(staged.path().to_str().ok_or("Expected a UTF-8 path.")?)?;
        std::fs::hard_link(staged.path(), &target).map_err(|e| format!("{}: {e}", target.display()))
    }

    pub(super) fn preview(&self, base: &Config) -> (Config, Vec<String>) {
        let mut preview = base.clone();
        let table =
            Table::from_iter([("appearance".into(), Value::Table(self.appearance.clone()))]);
        let errors = config::apply_table(&mut preview, &table);
        preview.appearance.high_contrast = config::get().appearance.high_contrast;
        preview.refresh_tone(crate::clock::unix_seconds());
        (preview, errors)
    }

    pub(super) fn edit(&mut self, base: &Config, entries: Vec<Entry>) {
        for (path, value) in entries {
            let Some(key) = path.get(1) else {
                continue;
            };
            if key == "accent" {
                // A named profile would override the new accent. Keep its finish
                // and corners when switching the draft to a custom profile.
                let (preview, _) = self.preview(base);
                if preview.appearance.profile != crate::look::Profile::Custom {
                    self.appearance
                        .insert("profile".into(), Value::String("custom".into()));
                    for key in ["finish", "shape"] {
                        if let Some(value) = config::setting(&format!("appearance.{key}"))
                            .ok()
                            .and_then(|setting| setting.kind.value(&preview))
                        {
                            self.appearance.insert(key.into(), value);
                        }
                    }
                }
            }
            self.appearance.insert(
                key.clone(),
                value.unwrap_or_else(|| Value::String(String::new())),
            );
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

pub(super) fn import() {
    let path = TextInput::text(PATH);
    match Draft::load(path.trim()) {
        Ok(draft) => begin(draft),
        Err(error) => Settings::write().theme_error = Some(error),
    }
}

pub(super) fn new_theme() {
    let draft = Draft::current(&Settings::read().read);
    begin(draft);
}

fn begin(draft: Draft) {
    let mut settings = Settings::write();
    TextInput::set_text(NAME, &draft.name);
    TextInput::set_text(DESTINATION, "");
    let (preview, _) = draft.preview(&settings.read);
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
