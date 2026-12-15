use kanade_runtime::{Reveal, SpaceBetween};
use toml::Value;

use super::*;
use crate::icon::Icon;
use crate::settings::{FONT_SEARCH, cancel_font_picker, fonts, path};

const PAGE_SIZE: usize = 6;
const GAP: f32 = 4.0;

fn show_page(page: usize) {
    Settings::write().font_page = Some(page);
    ring::focus_stop(FONT_SEARCH);
}

fn first_match<'a>(settings: &'a Settings, query: &str) -> Option<&'a str> {
    let start = settings.font_page?.checked_mul(PAGE_SIZE)?;
    if query.trim().is_empty() || settings.fonts_loading || settings.fonts_error.is_some() {
        return None;
    }
    fonts::matching(&settings.fonts, query).get(start).copied()
}

fn choose(family: &str) {
    cancel_font_picker();
    change(
        path("appearance.font", None),
        Some(Value::String(family.to_owned())),
    );
}

fn selected_fill(hovered: bool, roles: &Palette) -> Color {
    let base = if hovered {
        hover_container(roles)
    } else {
        roles.inset
    };
    theme::mix(base, roles.link, 0.12)
}

fn closed(chosen: &str, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let width = 320.0;
    let chevron = Drawing::Chevron(roles.graphite).widget();
    let field = family_row(chosen, width, Some(Box::new(chevron)), roles)
        .fill(roles.paper)
        .semantics(|| Semantics::new(Role::Button, "font").content(chosen));
    button(
        field,
        "font",
        || {
            TextInput::set_text(FONT_SEARCH, "");
            show_page(0);
        },
        Some(roles.graphite),
        settings,
        roles,
    )
}

pub(super) fn view(settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let chosen = settings
        .read
        .appearance
        .font
        .as_deref()
        .unwrap_or(theme::FONT);
    let Some(page) = settings.font_page else {
        return closed(chosen, settings, roles);
    };
    let width = content();
    let token = ring::register(Stop::new(FONT_SEARCH).input(FONT_SEARCH));
    let query = TextInput::text(FONT_SEARCH);
    let matches = fonts::matching(&settings.fonts, &query);
    let field = search_field(width - 36.0, token.is_some(), roles);
    let cancel = icon_button(
        "cancel font".into(),
        "cancel font search",
        Icon::Dismiss,
        settings,
        roles,
        cancel_font_picker,
    );
    let mut rows = children![
        Row::new(vec![Box::new(field), cancel])
            .width(width)
            .gap(8.0)
            .align(Center)
    ];
    let message = if settings.fonts_loading {
        Some("Listing installed fonts…")
    } else if let Some(error) = &settings.fonts_error {
        Some(error.as_str())
    } else if settings.fonts.is_empty() {
        Some("No installed fonts found")
    } else if matches.is_empty() {
        Some("No installed family matches")
    } else {
        None
    };
    if let Some(message) = message {
        rows.push(Box::new(wrapped(
            Text::new(message)
                .size(theme::text::LABEL)
                .color(roles.graphite),
            width,
        )));
    } else {
        for &name in matches.iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
            let selected = chosen.eq_ignore_ascii_case(name);
            let check =
                selected.then(|| Box::new(Icon::Check.on(14.0, roles.link)) as Box<dyn Widget>);
            let id = format!("font {name}");
            let mut row = family_row(name, width, check, roles)
                .identity(&id)
                .semantics(|| {
                    Semantics::new(Role::Button, "font family")
                        .content(name)
                        .selected(selected)
                });
            if selected {
                row = row.fill(selected_fill(settings.is_hovered(&id), roles));
            }
            let family = name.to_owned();
            rows.push(button_styled(
                row,
                id,
                move || choose(&family),
                None,
                !selected,
                settings,
                roles,
            ));
        }
    }

    let pages = matches.len().div_ceil(PAGE_SIZE);
    if pages > 1 {
        let mut pager = children![
            Text::new(format!("{} / {pages}", page + 1))
                .size(theme::text::LABEL_SMALL)
                .color(roles.graphite)
        ];
        if page > 0 {
            pager.push(text_button(
                "previous fonts".into(),
                "previous fonts",
                "Previous",
                settings,
                roles,
                move || show_page(page - 1),
            ));
        }
        if page + 1 < pages {
            pager.push(text_button(
                "next fonts".into(),
                "next fonts",
                "Next",
                settings,
                roles,
                move || show_page(page + 1),
            ));
        }
        rows.push(Box::new(Row::new(pager).gap(10.0).align(Center)));
    }
    let Some(token) = token else {
        return Box::new(Column::new(rows).width(width).gap(GAP));
    };
    let count = reveal_count(&rows, kanade_runtime::window_size().1);
    let rest = rows.split_off(count);
    let top = Column::new(rows).width(width).gap(GAP);
    let mut items = children![Reveal::new(top, token)];
    items.extend(rest);
    Box::new(Column::new(items).width(width).gap(GAP))
}

fn reveal_count(rows: &[Box<dyn Widget>], window_height: f32) -> usize {
    // Leave space for the header, footer and ScrollArea's margins. Wrapped names can
    // make a page taller than the viewport, so keep the search and first choices in view.
    let height = rows
        .iter()
        .map(|row| fixed(row.height()) + GAP)
        .sum::<f32>()
        - GAP;
    if height + 240.0 <= window_height {
        rows.len()
    } else {
        rows.len().min(3)
    }
}

fn search_field(width: f32, focused: bool, roles: &Palette) -> Rectangle {
    let input = TextInput::new(FONT_SEARCH)
        .width(Parent)
        .size(theme::text::LABEL)
        .color(roles.ink)
        .on_change(|_| {
            ring::set_at(FONT_SEARCH);
            Settings::write().font_page = Some(0);
        })
        .on_submit(|query| {
            let family = first_match(&Settings::read(), &query).map(str::to_owned);
            if let Some(name) = family {
                choose(&name);
            }
        });
    Rectangle::new()
        .width(width)
        .height(FIELD)
        .border(
            if focused { RING } else { 1.0 },
            if focused {
                roles.cobalt
            } else {
                roles.graphite
            },
        )
        .fill(roles.paper)
        .padding(sides(10.0))
        .align_child(Start, Center)
        .child(
            Row::new(children![
                Icon::Search.on(16.0, roles.graphite),
                input_hint(
                    input,
                    FONT_SEARCH,
                    "Search installed fonts",
                    theme::text::LABEL,
                    roles
                ),
            ])
            .width(Parent)
            .gap(8.0)
            .align(Center),
        )
}

fn family_row(name: &str, width: f32, icon: Option<Box<dyn Widget>>, roles: &Palette) -> Rectangle {
    let label = wrapped(
        Text::new(name)
            .size(theme::text::LABEL)
            .color(roles.ink)
            .weight(theme::text::MEDIUM),
        width - 44.0,
    );
    let height = (fixed(Widget::height(&label)) + 12.0).max(FIELD);
    let mut items = children![label];
    items.extend(icon);
    Rectangle::new()
        .width(width)
        .height(height)
        .padding(sides(10.0))
        .align_child(Start, Center)
        .child(
            Row::new(items)
                .width(Parent)
                .justify(SpaceBetween)
                .align(Center),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::Tone;

    #[test]
    fn selected_family_stays_distinct_from_hover() {
        for tone in [Tone::Light, Tone::Dark] {
            let roles = Palette::for_tone(tone);
            let selected = selected_fill(false, &roles);
            let hovered = selected_fill(true, &roles);
            assert_ne!(selected, hover_wash(&roles));
            assert_ne!(hovered, hover_wash(&roles));
            assert_ne!(selected, hovered);
        }
    }

    #[test]
    fn submit_requires_a_search_match() {
        let mut settings = Settings {
            fonts: vec!["Inter".into(), "Noto Sans".into()],
            font_page: Some(0),
            ..Default::default()
        };
        assert_eq!(first_match(&settings, " "), None);
        assert_eq!(first_match(&settings, "xyz"), None);
        assert_eq!(first_match(&settings, "ns"), Some("Noto Sans"));
        settings.font_page = None;
        assert_eq!(first_match(&settings, "ns"), None);
    }

    #[test]
    fn submit_uses_the_first_match_on_the_current_page() {
        let mut settings = Settings {
            fonts: (0..=PAGE_SIZE)
                .rev()
                .map(|n| format!("Family {n}"))
                .collect(),
            font_page: Some(1),
            ..Default::default()
        };
        assert_eq!(first_match(&settings, "family"), Some("Family 6"));
        assert_eq!(first_match(&settings, "Family 0"), None);
        settings.fonts_loading = true;
        assert_eq!(first_match(&settings, "family"), None);
        settings.fonts_loading = false;
        settings.fonts_error = Some("Unavailable".into());
        assert_eq!(first_match(&settings, "family"), None);
    }

    #[test]
    fn keyboard_open_and_escape_leave_the_selection_untouched() {
        const CHILD: &str = "KANADE_TEST_FONT_PICKER";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "settings::view::font_picker::tests::keyboard_open_and_escape_leave_the_selection_untouched"])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let roles = Palette::for_tone(Tone::Dark);
        Settings::write().read.appearance.font = Some("Inter".into());
        ring::begin();
        view(&Settings::read(), &roles);
        ring::focus_stop("font");
        TextInput::set_text(FONT_SEARCH, "stale");
        ring::key(Key::Enter);
        assert!(ring::is_at(FONT_SEARCH));
        assert!(TextInput::text(FONT_SEARCH).is_empty());
        TextInput::set_text(FONT_SEARCH, "other");
        ring::key(Key::Escape);
        assert!(Settings::read().font_page.is_none());
        assert_eq!(
            Settings::read().read.appearance.font.as_deref(),
            Some("Inter")
        );
        assert!(ring::is_at("font"));
        assert!(TextInput::text(FONT_SEARCH).is_empty());
    }

    #[test]
    fn reveal_includes_the_pager_when_the_whole_list_fits() {
        let mut rows: Vec<Box<dyn Widget>> = (0..PAGE_SIZE + 2)
            .map(|_| Box::new(space(FIELD)) as Box<dyn Widget>)
            .collect();
        assert_eq!(reveal_count(&rows, 700.0), rows.len());
        assert_eq!(reveal_count(&rows, MIN_HEIGHT), 3);
        rows[4] = Box::new(space(260.0));
        assert_eq!(reveal_count(&rows, 700.0), 3);
    }

    #[test]
    fn reset_is_available_for_a_saved_font_override() {
        let mut settings = Settings {
            file: "[appearance]\nfont = 'Inter'".parse().unwrap(),
            ..Default::default()
        };
        settings.read.appearance.font = Some("Inter".into());
        let roles = Palette::for_tone(Tone::Dark);
        let appearance = PAGES.iter().find(|p| p.name == "appearance").unwrap();
        for page in [None, Some(0)] {
            settings.font_page = page;
            ring::begin();
            page_body(appearance, &settings, &roles);
            assert!(ring::has_stop("reset appearance.font"));
        }
    }

    #[test]
    fn browsing_is_paged() {
        let mut settings = Settings {
            fonts: (0..=PAGE_SIZE).map(|n| format!("Family {n}")).collect(),
            fonts_loaded: true,
            ..Default::default()
        };
        settings.read.appearance.font = Some("Family 4".into());
        let roles = Palette::for_tone(Tone::Light);
        ring::begin();
        view(&settings, &roles);
        assert_eq!(ring::stop_ids(), ["font"]);
        settings.font_page = Some(0);
        ring::begin();
        view(&settings, &roles);
        assert!(ring::has_stop("font Family 0"));
        assert!(ring::has_stop("next fonts"));
        assert!(!ring::has_stop(&format!("font Family {PAGE_SIZE}")));
        settings.font_page = Some(1);
        ring::begin();
        view(&settings, &roles);
        assert!(ring::has_stop(&format!("font Family {PAGE_SIZE}")));
        assert!(ring::has_stop("previous fonts"));
        assert!(!ring::has_stop("next fonts"));
    }
}
