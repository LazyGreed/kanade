use super::*;
use crate::look::Accent;

fn follow() -> Vec<Entry> {
    vec![(
        path("appearance.accent", None),
        Some(Value::String(Accent::Wallpaper.name().into())),
    )]
}

type Swatch = (&'static str, &'static str, Color);

fn swatches(palette: theme::ThemeRoles) -> Vec<Swatch> {
    // Matugen roles fall back to the Island defaults before the first generation.
    if palette == theme::ISLAND_DARK || palette == theme::ISLAND_LIGHT {
        return Vec::new();
    }
    theme_pack::FIELDS
        .iter()
        .filter_map(|&(key, id)| {
            let color = match key {
                ACCENT => palette.primary,
                "appearance.surface" => palette.surface,
                "appearance.foreground" => palette.on_surface,
                "appearance.gradient_end" => palette.track(),
                _ => return None,
            };
            Some((key, id, color))
        })
        .collect()
}

fn copy_entries(colors: &[Swatch]) -> Vec<Entry> {
    let mut entries = Vec::new();
    for &(key, id, color) in colors {
        let hex = swatch_hex(color);
        TextInput::set_text(id, &hex);
        entries.extend(edits(key, &hex));
    }
    entries
}

pub(super) fn controls(
    a: &crate::config::Appearance,
    settings: &Settings,
    roles: &Palette,
) -> Vec<Box<dyn Widget>> {
    let colors = swatches(crate::appearance::roles(a.tone));
    let mut items = children![section_heading("Wallpaper colors", roles)];
    let mut actions = Vec::new();
    if colors.is_empty() {
        items.push(readonly("No wallpaper colors yet. The accent can follow the wallpaper when Matugen colors arrive.".into(), roles));
    } else {
        items.push(readonly(
            "Copy a color to its draft field. Copies stay fixed when the wallpaper changes.".into(),
            roles,
        ));
        let tiles = colors
            .iter()
            .map(|&swatch| {
                let (key, _, color) = swatch;
                let label = setting(key).map_or(key, |s| s.label);
                let hex = swatch_hex(color);
                let caption = Text::new(format!("{label} {hex}"))
                    .size(theme::text::LABEL)
                    .color(roles.ink);
                let tile = Rectangle::new()
                    .width(fixed(Widget::width(&caption)) + 44.0)
                    .height(FIELD)
                    .align_child(Center, Center)
                    .semantics(move || {
                        Semantics::new(Role::Button, label)
                            .label(format!("Copy wallpaper {label} {hex}"))
                    })
                    .child(
                        Row::new(children![
                            Rectangle::new()
                                .width(20.0)
                                .height(20.0)
                                .fill(color)
                                .border(1.0, roles.graphite),
                            caption
                        ])
                        .gap(8.0)
                        .align(Center),
                    );
                button(
                    tile,
                    format!("theme wallpaper {key}"),
                    move || theme_pack::edit(copy_entries(&[swatch])),
                    Some(roles.rule),
                    settings,
                    roles,
                )
            })
            .collect();
        items.push(Box::new(flow(tiles, content(), 8.0)));
        actions.push(text_button(
            "theme copy wallpaper".into(),
            "Copy all wallpaper colors",
            "Copy all colors",
            settings,
            roles,
            move || theme_pack::edit(copy_entries(&colors)),
        ));
    }
    if a.accent == Accent::Wallpaper {
        actions.push(readonly("Accent follows wallpaper".into(), roles));
    } else {
        actions.push(text_button(
            "theme follow wallpaper accent".into(),
            "Follow wallpaper accent",
            "Follow wallpaper accent",
            settings,
            roles,
            || theme_pack::edit(follow()),
        ));
    }
    items.push(Box::new(flow(actions, content(), 8.0)));
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_is_never_copied_as_a_wallpaper() {
        assert!(swatches(theme::ISLAND_DARK).is_empty());
        assert!(swatches(theme::ISLAND_LIGHT).is_empty());
    }

    #[test]
    fn copied_colors_stay_editable_and_follow_only_changes_the_source() {
        let base = crate::config::Config::default();
        let mut draft = theme_pack::Draft::current(&base);
        let palette = theme::ThemeRoles {
            primary: Color::from("#abcd12"),
            ..theme::ISLAND_DARK
        };
        let colors = swatches(palette);
        let entries = copy_entries(&colors);
        assert_eq!(TextInput::text("Theme accent"), "#ABCD12");
        draft.edit(&base, entries);
        let (preview, errors) = draft.preview(&base);
        assert!(errors.is_empty());
        assert_eq!(preview.appearance.accent, Accent::Custom);
        assert_eq!(preview.appearance.custom_accent.as_deref(), Some("#ABCD12"));
        assert_eq!(
            preview.appearance.gradient_end,
            Some(swatch_hex(palette.track()))
        );
        draft.edit(&base, edits("appearance.surface", "#112233"));
        draft.edit(&base, follow());
        let (preview, errors) = draft.preview(&base);
        assert!(errors.is_empty());
        assert_eq!(preview.appearance.accent, Accent::Wallpaper);
        assert_eq!(preview.appearance.surface.as_deref(), Some("#112233"));
        assert_eq!(
            preview.appearance.foreground,
            Some(swatch_hex(palette.on_surface))
        );
        assert!(base.appearance.surface.is_none());
    }
}
