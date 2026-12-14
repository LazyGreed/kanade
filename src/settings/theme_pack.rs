//! Theme Studio keeps imported values separate from the auto-saving controls.

use super::{Settings, change_all, file::Entry, ring};
use crate::config::{self, Config};
use kanade_runtime::{TextInput, service::Service};
use toml::{Table, Value};

pub(super) const PATH: &str = "Theme file path";
pub(super) const FIELDS: &[(&str, &str)] = &[
    ("appearance.custom_accent", "Theme accent"),
    ("appearance.surface", "Theme surface"),
    ("appearance.foreground", "Theme foreground"),
    ("appearance.gradient_end", "Theme gradient end"),
];

pub(crate) struct Draft {
    pub(crate) name: String,
    pub(crate) appearance: Table,
}

impl Draft {
    pub(super) fn preview(&self, base: &Config) -> (Config, Vec<String>) {
        let mut preview = base.clone();
        let table =
            Table::from_iter([("appearance".into(), Value::Table(self.appearance.clone()))]);
        let errors = config::apply_table(&mut preview, &table);
        preview.appearance.high_contrast = config::get().appearance.high_contrast;
        preview.refresh_tone(crate::clock::unix_seconds());
        (preview, errors)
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
    pub(super) fn previewing_theme(&self) -> bool {
        self.page == "appearance" && !self.searching() && self.theme_pack.is_some()
    }
}

pub(super) fn import() {
    let path = TextInput::text(PATH);
    match Draft::load(path.trim()) {
        Ok(draft) => {
            let mut settings = Settings::write();
            let (preview, _) = draft.preview(&settings.read);
            for &(key, id) in FIELDS {
                let value = config::setting(key).unwrap().kind.value(&preview);
                TextInput::set_text(
                    id,
                    value.as_ref().and_then(Value::as_str).unwrap_or_default(),
                );
            }
            settings.theme_error = None;
            settings.theme_pack = Some(draft);
            ring::focus_stop("pill Cancel theme");
        }
        Err(error) => Settings::write().theme_error = Some(error),
    }
}

pub(super) fn edit(entries: Vec<Entry>) {
    let mut settings = Settings::write();
    if let Some(draft) = &mut settings.theme_pack {
        for (path, value) in entries {
            draft.appearance.insert(
                path[1].clone(),
                value.unwrap_or_else(|| Value::String(String::new())),
            );
        }
    }
}

pub(super) fn cancel() {
    Settings::write().theme_pack = None;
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
