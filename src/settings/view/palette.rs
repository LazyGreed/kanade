use super::*;
use crate::config::Setting;
use crate::settings::{file::Entry, input, path, theme_pack};
use crate::theme::SWATCHES;
use toml::Value;

mod style;
mod wallpaper;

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
    sample_on(shell, backdrop, pane)
}

fn sample_on(
    shell: theme::ThemeRoles,
    backdrop: theme::ThemeRoles,
    pane: Rectangle,
) -> Box<dyn Widget> {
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

fn text_contrast(ink: Color, surface: Color, end: Option<Color>) -> (String, bool) {
    let ratio = theme::contrast(ink, surface);
    let mut low = ratio < 4.5;
    let mut label = format!("Text on surface {ratio:.2}:1");
    if let Some(end) = end {
        let ratio = theme::contrast(ink, end);
        low |= ratio < 4.5;
        label.push_str(&format!(" · Gradient end {ratio:.2}:1"));
    }
    if low {
        label.push_str(" · Low contrast. Aim for 4.5:1 or higher.");
    }
    (label, low)
}

fn swatch_hex(color: Color) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        color.red(),
        color.green(),
        color.blue()
    )
}

fn gallery(
    drafts: &[theme_pack::Draft],
    source: &'static str,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let width = if content() >= 560.0 {
        (content() - 8.0) / 2.0
    } else {
        content()
    };
    let tiles = drafts
        .iter()
        .enumerate()
        .map(|(index, draft)| {
            let (preview, _) = draft.preview(&settings.read);
            let scene = previews::StudioPreview::new(&preview.appearance);
            let shell = scene.shell;
            let sample = sample_on(shell, shell, scene.pane(88.0, 36.0));
            let detail = format!(
                "{} · {} · {}",
                humanized(preview.appearance.tone.name()),
                preview.appearance.finish.name(),
                swatch_hex(shell.primary)
            );
            let name = draft.name.clone();
            let colors = format!(
                "{}, accent {}, surface {}, text {}",
                preview.appearance.tone.name(),
                swatch_hex(shell.primary),
                swatch_hex(shell.surface),
                swatch_hex(shell.on_surface)
            );
            let control = Rectangle::new()
                .width(width)
                .height(64.0)
                .padding(8.0)
                .semantics(move || {
                    let button = Semantics::new(
                        Role::Button,
                        format!("Preview {source} theme {}", index + 1),
                    );
                    if source == "bundled" {
                        button
                            .label(format!("Preview {name}"))
                            .content(colors.clone())
                    } else {
                        // Local file content must respect the runtime’s privacy mode.
                        button.content(format!("{name}, {colors}"))
                    }
                })
                .child(
                    Row::new(vec![
                        sample,
                        Box::new(
                            Rectangle::new()
                                .width(width - 116.0)
                                .height(48.0)
                                .align_child(Start, Center)
                                .child(
                                    Column::new(children![
                                        Text::new(draft.name.clone())
                                            .size(theme::text::BODY)
                                            .weight(theme::text::SEMIBOLD)
                                            .color(roles.ink)
                                            .elide(),
                                        Text::new(detail)
                                            .size(theme::text::LABEL)
                                            .color(roles.graphite)
                                            .elide(),
                                    ])
                                    .width(width - 116.0)
                                    .gap(2.0),
                                ),
                        ),
                    ])
                    .gap(12.0)
                    .align(Center),
                );
            let draft = draft.clone();
            button(
                control,
                format!("theme {source} {index}"),
                move || theme_pack::begin(draft.clone()),
                Some(roles.rule),
                settings,
                roles,
            )
        })
        .collect();
    Box::new(flow(tiles, content(), 8.0))
}

pub(super) fn studio(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let mut items = children![section_heading("Theme Studio", roles)];
    let Some(draft) = &settings.theme_pack else {
        items.push(readonly(
            "Choose a theme to preview. Apply saves your changes. Cancel discards them.".into(),
            roles,
        ));
        let themes = theme_pack::Gallery::read();
        items.push(Box::new(section_heading("Featured themes", roles)));
        items.push(gallery(&themes.bundled, "bundled", settings, roles));
        items.push(Box::new(section_heading("Local themes", roles)));
        items.push(readonly("Leave the path blank and choose Browse folder to see themes in Kanade’s config directory (kanade/themes).".into(), roles));
        let new = pill(
            "New theme",
            "New theme",
            true,
            true,
            settings,
            roles,
            theme_pack::new_theme,
        );
        let field = text_field(
            theme_pack::PATH,
            (content() - 408.0).max(180.0),
            "Theme file or folder",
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
        let browse = pill(
            "Browse folder",
            "Browse folder",
            false,
            !themes.busy(settings),
            settings,
            roles,
            theme_pack::browse,
        );
        items.push(Box::new(flow(
            vec![new, field, import, browse],
            content(),
            8.0,
        )));
        if let Some(error) = &settings.theme_error {
            items.push(Box::new(notice(error, roles.warning)));
        }
        if themes.busy(settings) {
            items.push(readonly("Looking for local themes…".into(), roles));
        } else if let Some((drafts, status)) = themes.local(settings) {
            items.push(readonly(status.to_owned(), roles));
            if !drafts.is_empty() {
                items.push(gallery(drafts, "local", settings, roles));
            }
        }
        return items;
    };

    let (preview, errors) = draft.preview(&settings.read);
    let a = &preview.appearance;
    let scene = previews::StudioPreview::new(a);
    let shell = scene.shell;
    items.push(scene.island(&draft.name));
    let end = a.gradient_end.as_deref().and_then(crate::appearance::hex);
    let requested = a
        .foreground
        .as_deref()
        .and_then(crate::appearance::hex)
        .unwrap_or(shell.on_surface);
    let (mut contrast, low) = text_contrast(requested, shell.surface, end);
    if requested != shell.on_surface || end.is_some_and(|color| color != scene.end) {
        contrast = format!("Requested: {contrast}");
        let (adjusted, _) = text_contrast(
            shell.on_surface,
            shell.surface,
            Some(scene.end).filter(|&color| color != shell.surface),
        );
        contrast.push_str(&format!(" · Preview: {adjusted}"));
    }
    contrast.push_str(&format!(
        " · Pause icon on accent {:.2}:1",
        theme::contrast(shell.on_primary, shell.primary)
    ));
    if low {
        items.push(Box::new(notice(&contrast, roles.warning)));
    } else {
        items.push(readonly(contrast, roles));
    }
    if a.profile != crate::look::Profile::Custom
        && draft.appearance.get("profile").and_then(Value::as_str) == Some("custom")
    {
        items.push(Box::new(notice(
            "The profile schedule currently overrides the draft’s finish, corners and accent.",
            roles.warning,
        )));
    } else if a.accent != crate::look::Accent::Custom
        && draft.appearance.get("accent").and_then(Value::as_str) == Some("custom")
    {
        items.push(Box::new(notice(
            "The active profile overrides the custom accent.",
            roles.warning,
        )));
    }
    items.push(readonly(
        "Apply saves the draft to Settings. Cancel discards it. Export writes a separate file."
            .into(),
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
    for error in &errors {
        items.push(Box::new(notice(error, roles.warning)));
    }
    for name in preview.outputs.keys() {
        let display = preview.on(name);
        if display.appearance != *a {
            let local = previews::StudioPreview::new(&display.appearance);
            items.push(local.island(&format!("{name} · Display overrides")));
        }
    }
    items.extend(wallpaper::controls(a, settings, roles));
    items.extend(style::controls(&preview, settings, roles));
    for &(key, id) in theme_pack::FIELDS {
        let Some(setting) = setting(key) else {
            continue;
        };
        let value = setting.kind.value(&preview);
        items.push(Box::new(section_heading(setting.label, roles)));
        items.push(color_editor(
            setting,
            value.as_ref().and_then(Value::as_str),
            settings,
            roles,
            Some((id, &scene)),
        ));
    }
    items.push(Box::new(section_heading("Export theme", roles)));
    items.push(input_field(
        TextInput::new(theme_pack::NAME).on_change(theme_pack::rename),
        theme_pack::NAME,
        content(),
        "Theme name",
        roles,
    ));
    if !draft.valid_name() {
        items.push(Box::new(notice(
            "Enter a theme name of 1 to 80 characters on one line.",
            roles.warning,
        )));
    }
    let destination = input_field(
        TextInput::new(theme_pack::DESTINATION)
            .on_change(|_| Settings::write().theme_error = None)
            .on_submit(|_| theme_pack::export()),
        theme_pack::DESTINATION,
        (content() - 120.0).max(180.0),
        "/path/to/new-theme.toml",
        roles,
    );
    let export = pill(
        "Export theme",
        "Export",
        false,
        errors.is_empty()
            && draft.valid_name()
            && !TextInput::text(theme_pack::DESTINATION).trim().is_empty(),
        settings,
        roles,
        theme_pack::export,
    );
    items.push(Box::new(flow(vec![destination, export], content(), 8.0)));
    if let Some(message) = &settings.theme_error {
        items.push(Box::new(notice(message, roles.ink)));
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
    preview: Option<(&'static str, &previews::StudioPreview)>,
) -> Box<dyn Widget> {
    let draft = preview.map(|(id, _)| id);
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
    // Keep the resolved colors beside each field when the island scrolls out of view.
    let mut details = vec![match preview {
        Some((_, scene)) => sample_on(scene.shell, theme::roles(), scene.pane(88.0, 36.0)),
        None => sample(),
    }];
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
    fn gallery_color_labels_preserve_channel_order_and_leading_zeroes() {
        assert_eq!(swatch_hex(Color::from("#01ab23")), "#01AB23");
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
    fn editing_a_preset_accent_keeps_the_visible_finish_and_shape() {
        let mut base = crate::config::Config::default();
        base.appearance.profile = crate::look::Profile::Notebook;
        let mut draft = theme_pack::Draft::current(&base);
        let (before, _) = draft.preview(&base);
        draft.edit(&base, edits(ACCENT, "#abcdef"));
        let (after, errors) = draft.preview(&base);
        assert!(errors.is_empty());
        assert_eq!(after.appearance.accent, crate::look::Accent::Custom);
        assert_eq!(after.appearance.finish, before.appearance.finish);
        assert_eq!(after.appearance.shape, before.appearance.shape);
        assert_eq!(base.appearance.profile, crate::look::Profile::Notebook);
    }

    #[test]
    fn material_draft_preserves_display_noise_and_rejects_invalid_grain() {
        let mut base = crate::config::Config::default();
        let table = "[appearance]\nnoise=10\n[output.external.appearance]\nnoise=0"
            .parse()
            .unwrap();
        assert!(crate::config::apply_table(&mut base, &table).is_empty());
        let mut draft = theme_pack::Draft::current(&base);
        let noise = |n| vec![(path("appearance.noise", None), Some(Value::Integer(n)))];
        draft.edit(&base, noise(80));
        let (preview, errors) = draft.preview(&base);
        assert!(errors.is_empty());
        assert_eq!(preview.on("internal").appearance.noise, 80);
        assert_eq!(preview.on("external").appearance.noise, 0);
        assert_eq!(base.appearance.noise, 10);
        for invalid in [-1, 101] {
            draft.edit(&base, noise(invalid));
            assert!(!draft.preview(&base).1.is_empty());
        }
    }

    #[test]
    fn contrast_warns_about_requested_text_even_when_the_preview_repairs_it() {
        let dark = Color::from("#000000");
        let light = Color::from("#ffffff");
        assert!(!text_contrast(light, dark, None).1);
        assert!(text_contrast(light, dark, Some(light)).1);
        let mut a = crate::config::Appearance::default();
        a.foreground = Some("#000000".into());
        a.surface = a.foreground.clone();
        let shell = crate::appearance::active_roles(&a, a.tone);
        assert!(text_contrast(dark, shell.surface, None).1);
        assert!(!text_contrast(shell.on_surface, shell.surface, None).1);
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
        ring::begin();
        let _ = page_body(page, &settings, &roles);
        assert!(ring::has_stop("pill New theme"));
        assert!(ring::has_stop("pill Import theme"));
        assert!(ring::has_stop("pill Browse folder"));
        assert!(ring::has_stop("theme bundled 0"));
        TextInput::set_text(theme_pack::DESTINATION, "copy.toml");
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
        assert!(!ring::has_stop("theme bundled 0"));
        assert!(ring::has_stop("field Theme name"));
        assert!(ring::has_stop("field Theme export path"));
        assert!(ring::has_stop("pill Export theme"));
        assert!(ring::has_stop("pill Cancel theme"));
        assert!(!ring::has_stop("choice appearance.tone"));
        for &(_, id) in theme_pack::NUMBERS {
            assert!(ring::has_stop(&format!("field {id}")));
        }
        assert!(ring::has_stop("field Theme font search"));
        assert!(ring::has_stop("field Theme noise"));
        assert!(ring::has_stop("theme appearance.finish"));
        assert!(ring::has_stop("theme follow wallpaper accent"));
        assert!(ring::has_stop("theme appearance.shape"));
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
        assert!(!ring::has_stop("pill Export theme"));
        TextInput::set_text(theme_pack::DESTINATION, "");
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
