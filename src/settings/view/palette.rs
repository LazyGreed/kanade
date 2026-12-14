use super::*;
use crate::config::Setting;
use crate::settings::{file::Entry, input, path};
use toml::Value;

const ACCENT: &str = "appearance.custom_accent";
pub(super) const COLORS: &[&str] = &[
    ACCENT,
    "appearance.surface",
    "appearance.foreground",
    "appearance.gradient_end",
];

const SWATCHES: &[(&str, &str)] = &[
    ("Ink", "#171921"),
    ("Slate", "#39465A"),
    ("Mist", "#CCD6E4"),
    ("Paper", "#FAF6ED"),
    ("Amber", "#ECA743"),
    ("Coral", "#DF625B"),
    ("Rose", "#C95385"),
    ("Iris", "#8865D4"),
    ("Cobalt", "#485BFF"),
    ("Sky", "#64BCF1"),
    ("Jade", "#279983"),
    ("Mint", "#99E4C3"),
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

pub(super) fn editor(
    setting: &'static Setting,
    current: Option<&str>,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let key = setting.key;
    let selected = SWATCHES
        .iter()
        .position(|(_, hex)| current.is_some_and(|s| s.eq_ignore_ascii_case(hex)));
    let pick = move |index: usize| change_all(edits(key, SWATCHES[index].1));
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
    let field = text_field(input(setting), 132.0, "#RRGGBB", roles, move |text| {
        change_all(edits(key, &text))
    });
    let mut details = vec![sample()];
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
    if key == ACCENT {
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
