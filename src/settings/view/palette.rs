use super::*;
use crate::config::Setting;
use crate::settings::{file::Entry, input, path, theme_pack};
use crate::theme::SWATCHES;
use toml::Value;

const ACCENT: &str = "appearance.custom_accent";
pub(super) const COLORS: &[&str] = &[
    ACCENT,
    "appearance.surface",
    "appearance.foreground",
    "appearance.gradient_end",
];

// Pick the source and its color together so Undo restores both.
fn edits(key: &str, text: &str) -> Vec<Entry> {
    let value = text.trim();
    let mut entries = vec![(
        path(key, None),
        (!value.is_empty()).then(|| Value::String(value.into())),
    )];
    if key == ACCENT && !value.is_empty() {
        entries.push((
            path("appearance.accent", None),
            Some(Value::String("custom".into())),
        ));
    }
    entries
}

fn palette_reset(settings: &Settings) -> Vec<Entry> {
    COLORS
        .iter()
        .copied()
        .chain(["appearance.accent", "appearance.gradient_angle"])
        .map(|key| path(key, None))
        .filter(|p| settings.set_here(p))
        .map(|p| (p, None))
        .collect()
}

pub(super) fn sample() -> Box<dyn Widget> {
    let shell = theme::island();
    let backdrop = theme::roles();
    let live = crate::config::get();
    let a = &live.appearance;
    let pane = crate::pane::layer(crate::pane::Pane {
        width: 88.0,
        height: 36.0,
        radius: theme::corner(a, a.finish, 18.0).min(18.0),
        united: None,
    });
    Box::new(
        Stack::new(children![
            Rectangle::new()
                .width(88.0)
                .height(36.0)
                .fill(backdrop.surface),
            Rectangle::new()
                .width(44.0)
                .height(36.0)
                .translate(44.0, 0.0)
                .fill(backdrop.primary),
            pane,
            Rectangle::new()
                .width(88.0)
                .height(36.0)
                .align_child(Center, Center)
                .child(
                    Row::new(children![
                        Rectangle::new()
                            .width(14.0)
                            .height(14.0)
                            .radius(7.0)
                            .fill(shell.primary),
                        Text::new("Aa")
                            .size(theme::text::BODY)
                            .weight(theme::text::SEMIBOLD)
                            .color(shell.on_surface),
                    ])
                    .gap(8.0)
                    .align(Center)
                ),
        ])
        .width(88.0)
        .height(36.0),
    )
}

pub(super) fn studio(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let mut items = children![section_heading("Theme Studio", roles)];
    let Some(draft) = &settings.theme_pack else {
        items.push(readonly(
            "Enter a local theme file path to preview its colors before saving.".into(),
            roles,
        ));
        let field = text_field(
            theme_pack::PATH,
            (content() - 160.0).max(180.0),
            "/path/to/theme.toml",
            roles,
            |_| theme_pack::import(),
        );
        let import = pill(
            "Import theme",
            "Import theme",
            false,
            true,
            settings,
            roles,
            theme_pack::import,
        );
        items.push(Box::new(flow(vec![field, import], content(), 8.0)));
        if let Some(error) = &settings.theme_error {
            items.push(Box::new(notice(error, roles.warning)));
        }
        return items;
    };

    let (preview, errors) = draft.preview(&settings.read);
    let a = &preview.appearance;
    let shell = crate::appearance::active_roles(a, a.tone);
    items.push(Box::new(
        Rectangle::new()
            .width(content())
            .height(72.0)
            .radius(theme::corner(a, a.finish, 36.0).min(36.0))
            .fill(shell.surface)
            .border(1.0, shell.outline)
            .align_child(Center, Center)
            .child(
                Row::new(children![
                    Rectangle::new()
                        .width(18.0)
                        .height(18.0)
                        .radius(9.0)
                        .fill(shell.primary),
                    Rectangle::new()
                        .width(content() - 116.0)
                        .height(48.0)
                        .align_child(Start, Center)
                        .child(
                            Text::new(&draft.name)
                                .size(theme::text::TITLE)
                                .weight(theme::text::SEMIBOLD)
                                .color(shell.on_surface)
                                .elide()
                        ),
                ])
                .gap(theme::space::scaled_for(12.0, a))
                .align(Center),
            ),
    ));
    items.push(readonly(
        "Preview only. Apply saves these settings together.".into(),
        roles,
    ));
    let cancel = pill(
        "Cancel theme",
        "Cancel",
        false,
        true,
        settings,
        roles,
        theme_pack::cancel,
    );
    let apply = pill(
        "Apply theme",
        "Apply",
        true,
        errors.is_empty(),
        settings,
        roles,
        theme_pack::apply,
    );
    items.push(Box::new(flow(vec![cancel, apply], content(), 8.0)));
    for error in errors {
        items.push(Box::new(notice(&error, roles.warning)));
    }
    let summary = draft
        .appearance
        .iter()
        .map(|(key, value)| {
            let label = setting(&format!("appearance.{key}")).map_or(key.as_str(), |s| s.label);
            format!("{label} {}", value_text(value))
        })
        .collect::<Vec<_>>()
        .join(" · ");
    items.push(readonly(summary, roles));
    for &(key, id) in theme_pack::FIELDS {
        let setting = setting(key).unwrap();
        let value = setting.kind.value(&preview);
        items.push(Box::new(section_heading(setting.label, roles)));
        items.push(color_editor(
            setting,
            value.as_ref().and_then(Value::as_str),
            settings,
            roles,
            Some(id),
        ));
    }
    items
}

pub(super) fn editor(
    setting: &'static Setting,
    current: Option<&str>,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    color_editor(setting, current, settings, roles, None)
}

fn color_editor(
    setting: &'static Setting,
    current: Option<&str>,
    settings: &Settings,
    roles: &Palette,
    draft: Option<&'static str>,
) -> Box<dyn Widget> {
    let key = setting.key;
    let selected = SWATCHES
        .iter()
        .position(|(_, hex)| current.is_some_and(|s| s.eq_ignore_ascii_case(hex)));
    let pick = move |index: usize| {
        let hex = SWATCHES[index].1;
        if let Some(id) = draft {
            TextInput::set_text(id, hex);
            theme_pack::edit(edits(key, hex));
        } else {
            change_all(edits(key, hex));
        }
    };
    let tiles = SWATCHES
        .iter()
        .enumerate()
        .map(|(i, &(name, hex))| {
            let id = format!("swatch {key} {hex}");
            let active = selected == Some(i);
            let hovered = settings.is_hovered(&id);
            let edge = if active {
                roles.ink
            } else if hovered {
                roles.cobalt
            } else {
                roles.paper
            };
            let chip = Rectangle::new()
                .width(30.0)
                .height(34.0)
                .cursor(Cursor::Pointer)
                .align_child(Center, Center)
                .border(2.0, edge)
                .semantics(move || {
                    Semantics::new(Role::Button, name)
                        .label(format!("{} {name} {hex}", setting.label))
                        .selected(active)
                })
                .on_hover(move |inside| hover(id.clone(), inside))
                .on_click(left(move || pick(i)))
                .child(
                    Rectangle::new()
                        .width(22.0)
                        .height(26.0)
                        .fill(Color::from(hex))
                        .border(1.0, roles.rule),
                );
            Box::new(chip) as Box<dyn Widget>
        })
        .collect();
    let token = ring::register(Stop::new(format!("swatches {key}")).step(move |direction| {
        let last = SWATCHES.len() - 1;
        let index = match selected {
            Some(i) => i.saturating_add_signed(direction as isize).min(last),
            None if direction < 0 => last,
            None => 0,
        };
        pick(index);
    }));
    let strip = halo(option_group(tiles, roles), token, 0.0, roles);
    let field = if let Some(id) = draft {
        input_field(
            TextInput::new(id).on_change(move |text| theme_pack::edit(edits(key, &text))),
            id,
            132.0,
            "#RRGGBB",
            roles,
        )
    } else {
        text_field(input(setting), 132.0, "#RRGGBB", roles, move |text| {
            change_all(edits(key, &text))
        })
    };
    let mut details = if draft.is_some() {
        Vec::new()
    } else {
        vec![sample()]
    };
    if let Some(color) = current.and_then(crate::appearance::hex) {
        details.push(Box::new(
            Rectangle::new()
                .width(28.0)
                .height(FIELD)
                .fill(color)
                .border(1.0, roles.graphite),
        ));
    }
    details.push(field);
    let mut items = vec![strip, Box::new(Row::new(details).gap(8.0).align(Center))];
    if draft.is_none() && key == ACCENT {
        let reset = palette_reset(settings);
        if !reset.is_empty() {
            items.push(text_button(
                "reset palette".into(),
                "Reset palette",
                "Reset palette",
                settings,
                roles,
                move || change_all(reset.clone()),
            ));
        }
    }
    Box::new(flow(items, content(), 8.0).width(content()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_an_accent_changes_its_source_but_clearing_only_removes_the_color() {
        assert_eq!(
            edits(ACCENT, " #abc123 "),
            vec![
                (path(ACCENT, None), Some(Value::String("#abc123".into()))),
                (
                    path("appearance.accent", None),
                    Some(Value::String("custom".into()))
                ),
            ]
        );
        assert_eq!(edits(ACCENT, " "), vec![(path(ACCENT, None), None)]);
        assert_eq!(edits("appearance.surface", "#123456").len(), 1);
    }

    #[test]
    fn palette_reset_only_removes_overridden_colors_and_angle() {
        let settings = Settings {
            file: "[appearance]\nsurface='#123456'\ngradient_angle=45\nopacity=75"
                .parse()
                .unwrap(),
            ..Default::default()
        };
        assert_eq!(
            palette_reset(&settings),
            vec![
                (path("appearance.surface", None), None),
                (path("appearance.gradient_angle", None), None),
            ]
        );
    }

    #[test]
    fn swatches_match_the_exact_color_input_preview() {
        assert!(!SWATCHES.is_empty());
        for &(name, hex) in SWATCHES {
            assert_eq!(
                crate::appearance::hex(hex),
                Some(Color::from(hex)),
                "{name}"
            );
        }
    }

    #[test]
    fn preview_replaces_auto_saving_controls_and_blocks_invalid_colors() {
        let mut settings = Settings {
            page: "appearance",
            ..Default::default()
        };
        let page = PAGES
            .iter()
            .find(|page| page.name == settings.page)
            .unwrap();
        let roles = Palette::notebook(crate::look::Tone::Dark);
        settings.theme_pack = Some(
            theme_pack::Draft::load(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/examples/community/dusk.toml"
            ))
            .unwrap(),
        );
        ring::begin();
        let _ = page_body(page, &settings, &roles);
        assert!(ring::has_stop("pill Apply theme"));
        assert!(ring::has_stop("pill Cancel theme"));
        assert!(!ring::has_stop("choice appearance.tone"));
        for &(key, id) in theme_pack::FIELDS {
            assert!(ring::has_stop(&format!("field {id}")));
            assert!(ring::has_stop(&format!("swatches {key}")));
        }
        settings
            .theme_pack
            .as_mut()
            .unwrap()
            .appearance
            .insert("surface".into(), Value::String("#12".into()));
        ring::begin();
        let _ = page_body(page, &settings, &roles);
        assert!(!ring::has_stop("pill Apply theme"));
        assert!(ring::has_stop("pill Cancel theme"));
    }

    #[test]
    fn palette_rows_keep_keyboard_navigation_and_exact_input() {
        let settings = Settings::default();
        let roles = Palette::notebook(crate::look::Tone::Dark);
        for &key in COLORS {
            ring::begin();
            let setting = crate::config::setting(key).unwrap();
            let (widget, beside) = control(&settings, setting, &roles);
            assert!(!beside);
            assert_eq!(fixed(widget.width()), content());
            assert!(ring::has_stop(&format!("swatches {key}")));
            assert!(ring::has_stop(&format!("field {}", input(setting))));
        }
    }
}
