use super::*;
use crate::settings::theme_pack::Draft;
use kanade_runtime::{Bitmap, Image};
use std::sync::Arc;
use toml::Value;

pub(super) struct Preview {
    draft: Draft,
    widgets: Vec<String>,
    screenshot: Option<Arc<Bitmap>>,
}

impl Preview {
    pub(super) fn load(
        entry: &Entry,
        text: &str,
        state: Option<&std::path::Path>,
    ) -> Result<Self, String> {
        let mut preview = Self::parse(text)?;
        preview.screenshot = state
            .and_then(|base| screenshot::load(base, entry))
            .map(Arc::new);
        Ok(preview)
    }

    // The catalog inspector has validated the document. Keep only visible data.
    fn parse(text: &str) -> Result<Self, String> {
        let invalid = "Cannot preview this catalog entry. Refresh the marketplace.";
        let document = text.parse::<toml::Table>().map_err(|_| invalid)?;
        let name = document
            .get("name")
            .and_then(Value::as_str)
            .ok_or(invalid)?;
        let mut appearance = document
            .get("appearance")
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_default();
        appearance.remove("app_overrides");
        let mut widgets = Vec::new();
        if let Some(entries) = document.get("widgets") {
            for entry in entries.as_array().ok_or(invalid)? {
                let mut label = entry
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or(invalid)?
                    .to_owned();
                if let Some(value) = entry
                    .get("value")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    label.push_str(&format!(" · {value}"));
                }
                if let Some(percent) = entry.get("percent").and_then(Value::as_integer) {
                    label.push_str(&format!(" · {percent}%"));
                }
                widgets.push(label);
            }
        }
        Ok(Self {
            draft: Draft {
                name: name.into(),
                appearance,
            },
            widgets,
            screenshot: None,
        })
    }

    pub(super) fn render(&self, settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
        let scene = if self.draft.appearance.is_empty() {
            previews::StudioPreview::new(&crate::config::get().appearance)
        } else {
            let (config, errors) = self.draft.preview(&settings.read);
            if !errors.is_empty() {
                return vec![Box::new(notice(
                    "Cannot preview these appearance settings.",
                    roles.warning,
                ))];
            }
            previews::StudioPreview::new(&config.appearance)
        };
        let mut items: Vec<Box<dyn Widget>> = Vec::new();
        if let Some(image) = &self.screenshot {
            let height = content() * image.height() as f32 / image.width() as f32;
            items.push(readonly("Local screenshot".into(), roles));
            items.push(Box::new(
                Rectangle::new()
                    .width(content())
                    .height(height.min(360.0))
                    .fill(Image::contain_bitmap(Arc::clone(image)))
                    .border(1.0, roles.rule),
            ));
        }
        items.push(scene.island(&self.draft.name));
        for label in &self.widgets {
            let text = wrapped(
                Text::new(label)
                    .size(theme::text::BODY)
                    .color(scene.shell.on_surface),
                content() - 64.0,
            );
            let height = fixed(Widget::height(&text)) + 24.0;
            items.push(Box::new(
                scene
                    .pane(content(), height)
                    .align_child(Center, Center)
                    .child(text),
            ));
        }
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_and_apply_have_separate_keyboard_stops() {
        let settings = Settings::default();
        let roles = Palette::notebook(crate::look::Tone::Dark);
        for (source, listing) in [
            (Source::Bundled, "dusk\ttheme\tDark plum"),
            (Source::Installed, "study\twidget pack"),
        ] {
            let entry = parse(source, listing).unwrap().remove(0);
            ring::begin();
            let _ = entry_row(&entry, &Marketplace::default(), &settings, &roles);
            for action in ["Preview", "Apply"] {
                assert!(ring::has_stop(&format!(
                    "market {source:?} {} {action}",
                    entry.id
                )));
            }
        }
        for (source, listing) in [
            (Source::Plugin, "focus\ttheme"),
            (Source::Bundled, "reading\twidget"),
        ] {
            assert!(
                Job::Preview(parse(source, listing).unwrap().remove(0))
                    .run()
                    .is_err()
            );
        }
    }

    #[test]
    fn samples_use_catalog_colors_and_widget_values_without_saving() {
        let settings = Settings::default();
        let roles = Palette::notebook(crate::look::Tone::Dark);
        let before = settings.read.appearance.surface.clone();
        let dusk =
            Preview::parse(include_str!("../../../../examples/community/dusk.toml")).unwrap();
        let (config, errors) = dusk.draft.preview(&settings.read);
        assert!(errors.is_empty());
        assert_eq!(config.appearance.surface.as_deref(), Some("#222333"));
        let study =
            Preview::parse(include_str!("../../../../examples/community/study.toml")).unwrap();
        assert_eq!(study.widgets[0], "Reading · Chapter 3 of 5 · 60%");
        assert_eq!(study.render(&settings, &roles).len(), 3);
        let meeting =
            Preview::parse(include_str!("../../../../examples/community/meeting.toml")).unwrap();
        assert!(meeting.draft.appearance.is_empty());
        assert_eq!(meeting.render(&settings, &roles).len(), 3);
        assert_eq!(settings.read.appearance.surface, before);
        assert!(Preview::parse("version = 1").is_err());
    }
}
