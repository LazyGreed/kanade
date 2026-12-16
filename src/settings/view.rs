//! The Settings window's view: the pages down the side under a search field, the page's sections
//! beside them, a footer with what the files say and Undo. Each row names a setting and says what
//! it does, with its control beside it or, for a list, under it; one the settings file sets has a
//! Reset, which hands the key back to the layers below. Show technical details shows each row's key.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

pub(crate) use kanade_runtime::service::Service;
pub(crate) use kanade_runtime::ui::{Role, Semantics};
pub(crate) use kanade_runtime::{
    Center, Color, Column, Cursor, Key, Padding, Parent, Rectangle, Row, ScrollArea, Stack, Start,
    Text, TextInput, Widget, Window, children,
};

pub(crate) use crate::theme::space::TARGET;
pub(crate) use crate::theme::{self, Palette};

pub(crate) use super::layout::{PAGES, Page};
pub(crate) use super::ring::{self, Stop};
pub(crate) use super::{Settings, hover};
pub(crate) use super::{niri, outputs, place, umbriel};

mod catalog_page;
mod controls;
mod event_rules;
mod font_picker;
mod footer;
mod modules_page;
mod niri_page;
mod outputs_page;
mod palette;
mod place_page;
pub(super) mod placement;
mod previews;
mod search;
mod sidebar;
mod studio;
mod transitions;
mod umbriel_page;

pub(crate) use controls::*;
pub(crate) use footer::*;
pub(crate) use modules_page::*;
pub(super) use previews::release_previews;
pub(crate) use search::*;
pub(crate) use sidebar::*;

pub(crate) const WIDTH: f32 = 920.0;
pub(crate) const HEIGHT: f32 = 640.0;
pub(crate) const MIN_WIDTH: f32 = 680.0;
pub(crate) const MIN_HEIGHT: f32 = 420.0;

// the page's column, a gutter short of the window's edge so a scrolled row clears it, no wider than reads well
pub(crate) const PAD: f32 = 28.0;
pub(crate) const GUTTER: f32 = 8.0;
pub(crate) const MOST_CONTENT: f32 = 864.0;

const DIVIDER: f32 = 1.0;

// the area right of the sidebar, as wide as the window now is
pub(crate) fn main_width() -> f32 {
    let (width, _) = kanade_runtime::window_size();
    let width = if width > 0.0 { width } else { WIDTH };

    width.max(MIN_WIDTH) - sidebar_width() - DIVIDER
}

// the page's column
pub(crate) fn content() -> f32 {
    (main_width() - 2.0 * PAD - GUTTER).min(MOST_CONTENT)
}

pub fn window() -> Window {
    ring::begin();

    let settings = Settings::read();
    let roles = Palette::for_tone(settings.read.appearance.tone);

    // the niri page's inputs hold what the worker last read
    niri::sync_inputs(&settings.niri);
    umbriel::sync_inputs(&settings.umbriel);
    outputs::sync_inputs(&settings.outputs);
    place::sync_inputs(&settings);

    let canvas = roles.paper;
    let left = column_left() + transitions::begin(&settings);
    Window::new()
        .title("Kanade Settings")
        .size(WIDTH, HEIGHT)
        .min_size(MIN_WIDTH, MIN_HEIGHT)
        .on_key(key)
        .child(
            Row::new(children![
                sidebar(&settings, &roles),
                Rectangle::new()
                    .width(DIVIDER)
                    .height(Parent)
                    .fill(roles.rule),
                Rectangle::new()
                    .width(Parent)
                    .height(Parent)
                    .fill(canvas)
                    .child(main(&settings, &roles, left)),
            ])
            .width(Parent)
            .height(Parent),
        )
}

// Esc puts the monitors back while a change waits for Keep, then goes to the ring as any key
fn key(key: Key) {
    if key == Key::Escape && placement::cancel() {
        return;
    }
    if key == Key::Shortcut('z') && !ring::editing() && can_undo_settings(&Settings::read()) {
        super::undo();
        return;
    }
    if key == Key::Escape && Settings::read().outputs.trial.is_some() {
        outputs::revert();
    } else if key == Key::Escape && Settings::read().previewing_theme() {
        return super::theme_pack::cancel();
    }

    ring::key(key);
}

fn scroll_duration() -> Duration {
    let config = crate::config::get();
    if config.island.motion == crate::island::motion::Mode::Reduced {
        Duration::ZERO
    } else {
        config.animation_duration(ScrollArea::DEFAULT_SMOOTH_DURATION)
    }
}

// the header, the page or the search's results, the footer
fn main(settings: &Settings, roles: &Palette, left: f32) -> Column {
    let page = PAGES
        .iter()
        .find(|page| page.name == settings.page)
        .unwrap_or(&PAGES[0]);

    let searching = settings.searching();
    let title = if searching { "Search" } else { page.title };

    // built in the order the keyboard goes through them
    let header = header(page, settings, title, roles, left);
    let body = if searching {
        results(settings, roles)
    } else {
        page_body(page, settings, roles)
    };
    let footer = footer(settings, roles);

    let body_h = fixed(Widget::height(&body));

    Column::new(children![
        header,
        hairline(Parent, roles),
        ScrollArea::new(
            scroll_id(if searching { "search" } else { page.name }),
            Rectangle::new()
                .width(Parent)
                .height(body_h)
                .padding(Padding { left, ..sides(0.0) })
                .child(body),
        )
        .smooth_duration(scroll_duration())
        .width(Parent)
        .height(Parent),
        hairline(Parent, roles),
        footer,
    ])
    .width(Parent)
    .height(Parent)
}

fn column_left() -> f32 {
    (main_width() - GUTTER - content()) / 2.0
}

// The compositor can tile any window at the top edge. Its absolute position is unknown.
const HEADER_INSET: f32 = crate::island::geometry::COMPACT.height + 16.0;

fn short_window() -> bool {
    let (_, height) = kanade_runtime::window_size();
    height > 0.0 && height < 540.0
}

fn header(
    page: &'static Page,
    settings: &Settings,
    title: &str,
    roles: &Palette,
    left: f32,
) -> Rectangle {
    let short = short_window();
    let mut lines = children![space(HEADER_INSET)];
    let compact_search = is_compact() && (ring::is_at("search") || settings.searching());
    if !short && !compact_search {
        let pages = super::layout::visible_pages(crate::sources::compositor::active());
        let index = pages
            .iter()
            .position(|p| p.name == page.name)
            .unwrap_or_default()
            + 1;
        let context = if settings.searching() {
            "ALL SETTINGS".to_owned()
        } else {
            format!("{index:02} / {}", page.group.to_uppercase())
        };
        let meta = Text::new(context)
            .size(theme::text::LABEL_SMALL)
            .weight(theme::text::SEMIBOLD)
            .color(roles.link);
        lines.push(Box::new(meta));
        lines.push(Box::new(space(theme::space::scaled(4.0))));
    }
    if compact_search {
        lines.push(search_input(content(), roles));
    } else {
        let size = if short {
            26.0
        } else if content() >= 720.0 {
            38.0
        } else {
            32.0
        };
        let heading = Text::new(title).size(size).weight(700).color(roles.ink);
        lines.push(Box::new(wrapped(heading, content())));
    }
    let bottom = if short { 10.0 } else { 14.0 };
    lines.push(Box::new(space(theme::space::scaled(bottom))));
    let column = Column::new(lines).width(content());
    Rectangle::new()
        .width(Parent)
        .height(fixed(Widget::height(&column)))
        .padding(Padding { left, ..sides(0.0) })
        .child(column)
}

// a page's summary, what is wrong with the files, then its sections
fn page_body(page: &'static Page, settings: &Settings, roles: &Palette) -> Column {
    let mut items = children![wrapped(
        Text::new(page.summary)
            .size(theme::text::BODY_LARGE)
            .color(roles.graphite)
            .weight(theme::text::MEDIUM),
        content(),
    ),];
    if page.name == niri::PAGE {
        items.extend(niri_page::notices(settings, roles));
    } else if page.name == umbriel::PAGE {
        items.extend(umbriel_page::notices(settings, roles));
    } else {
        items.extend(notices(settings, roles));
    }

    if page.name == "appearance" {
        items.extend(palette::studio(settings, roles));
        if settings.theme_pack.is_some() {
            items.push(Box::new(space(theme::space::scaled(PAD))));
            return body_column(items);
        }
    }

    match page.name {
        "marketplace" => items.extend(catalog_page::rows(settings, roles)),
        "automation" => items.extend(event_rules::rows(settings, roles)),
        _ => {}
    }

    for (index, section) in page.sections.iter().enumerate() {
        if index > 0 && (section.rows.len() == 1 || section.title.is_empty()) {
            items.push(Box::new(hairline(content(), roles)));
        }
        items.push(Box::new(ScrollArea::viewport_row(|| {
            let section = section_view(
                section.title,
                section.rows.iter().collect(),
                settings,
                None,
                roles,
            );
            let measured = fixed(Widget::height(&section));
            let height = transitions::height(index, measured);
            let frame = Rectangle::new()
                .width(content())
                .height(height)
                .child(section);
            if height < measured {
                frame.clip()
            } else {
                frame
            }
        })));
    }

    // the binds are a list the file gives, not the layout's static rows, so the page adds them
    if page.name == niri::PAGE {
        items.push(Box::new(niri_page::bindings(settings, roles)));
    } else if page.name == umbriel::PAGE {
        items.push(Box::new(umbriel_page::bindings(settings, roles)));
    }

    items.push(Box::new(space(theme::space::scaled(PAD))));

    body_column(items)
}

fn body_column(items: Vec<Box<dyn Widget>>) -> Column {
    let (top, gap) = if short_window() {
        (8.0, 6.0)
    } else {
        (16.0, 10.0)
    };
    Column::new(children![
        space(theme::space::scaled(top)),
        Column::new(items)
            .width(content())
            .gap(theme::space::scaled(gap))
    ])
    .width(content())
}

thread_local! {
    // each page's scroll id, so turning to a page keeps where it was scrolled to
    static SCROLLS: RefCell<HashMap<&'static str, &'static str>> = RefCell::new(HashMap::new());
}

pub(crate) fn scroll_id(page: &'static str) -> &'static str {
    SCROLLS.with_borrow_mut(|scrolls| {
        *scrolls
            .entry(page)
            .or_insert_with(|| Box::leak(format!("settings {page}").into_boxed_str()))
    })
}

#[cfg(test)]
mod compositor_tests {
    use super::*;
    use crate::settings::layout::{MODULES, Row as Line};
    use crate::sources::compositor::Compositor;

    #[test]
    fn spacing_changes_measured_page_height_without_changing_focus_stops() {
        let page = PAGES.iter().find(|page| page.name == "appearance").unwrap();
        let heights = [80, 100, 120].map(|spacing| {
            let mut settings = Settings {
                page: page.name,
                ..Default::default()
            };
            settings.read.appearance.spacing = spacing;
            let _output = theme::Output::for_test(settings.read.clone());
            ring::begin();
            let body = page_body(page, &settings, &Palette::for_tone(crate::look::Tone::Dark));
            assert_eq!(fixed(Widget::width(&body)), content());
            assert!(ring::has_stop("choice appearance.finish"));
            assert!(ring::has_stop("font"));
            fixed(Widget::height(&body))
        });
        assert!(heights[0] < heights[1] && heights[1] < heights[2]);
    }

    #[test]
    fn page_bodies_measure_in_both_tones_including_technical_details() {
        use crate::look::Tone;
        for (tone, inspect) in [(Tone::Light, false), (Tone::Dark, true)] {
            let roles = Palette::for_tone(tone);
            for page in PAGES {
                ring::begin();
                let mut settings = Settings {
                    page: page.name,
                    inspect,
                    ..Default::default()
                };
                settings.read.appearance.tone = tone;
                let body = page_body(page, &settings, &roles);
                let height = fixed(Widget::height(&body));
                assert!(height.is_finite() && height > 0.0, "{}", page.name);
                assert_eq!(fixed(Widget::width(&body)), content());
                if page.name == "appearance" {
                    assert!(ring::has_stop("choice appearance.tone"));
                    assert!(ring::has_stop("choice appearance.finish"));
                    assert!(ring::has_stop("font"));
                }
            }
        }
    }

    #[test]
    fn clock_stepper_follows_reloads_without_replacing_a_draft() {
        let roles = Palette::for_tone(crate::look::Tone::Dark);
        let clock = setting("lock.clock_size").unwrap();
        let id = crate::settings::input(clock);
        let mut settings = Settings::default();
        let draw = |settings: &Settings| {
            ring::begin();
            let _ = control(settings, clock, &roles);
            TextInput::text(id)
        };

        assert_eq!(draw(&settings), "112");
        settings.read.lock_clock_size = 72;
        assert_eq!(draw(&settings), "72");

        TextInput::set_text(id, "8");
        assert_eq!(draw(&settings), "8");
        settings.read.lock_clock_size = 96;
        assert_eq!(draw(&settings), "8");
    }

    #[test]
    fn options_wrap_between_controls_and_keep_their_measured_height() {
        let options = || {
            children![
                Rectangle::new().width(100.0).height(30.0),
                Rectangle::new().width(150.0).height(34.0)
            ]
        };
        let narrow = flow(options(), 257.0, 8.0);
        assert_eq!(fixed(Widget::width(&narrow)), 150.0);
        assert_eq!(fixed(Widget::height(&narrow)), 70.0);
        let wide = flow(options(), 258.0, 8.0);
        assert_eq!(fixed(Widget::width(&wide)), 258.0);
        assert_eq!(fixed(Widget::height(&wide)), 34.0);
    }

    #[test]
    fn preview_rows_reserve_room_for_help_and_technical_keys() {
        // 920px window, 264px sidebar in JetBrains Mono, divider and gutters.
        let width = 591.0;
        for count in [2, 3, 4] {
            let group = preview_width(width, count) * count as f32
                + (count - 1) as f32 * PREVIEW_GAP
                + 2.0 * HALO;
            assert!(group <= width);
            assert_eq!(fits_beside(width, group, false), count == 2);
            assert!(!fits_beside(width, group, true));
            assert!(fits_beside(MOST_CONTENT, group, true));
        }
        assert!(fits_beside(width, 52.0, true));
    }

    #[test]
    fn search_excludes_inactive_compositor_rows_and_rules() {
        for (row, owner) in [
            (Line::Niri("layout.gaps"), Compositor::Niri),
            (Line::NiriRule("blur-xray"), Compositor::Niri),
            (Line::Umbriel("layout.gap"), Compositor::Umbriel),
            (Line::UmbrielRule("blur"), Compositor::Umbriel),
        ] {
            for comp in [Compositor::Niri, Compositor::Umbriel, Compositor::None] {
                if comp != owner {
                    assert!(!matches_for(&row, "", comp));
                }
            }
        }
        assert!(matches_for(
            &Line::Niri("layout.gaps"),
            "gap",
            Compositor::Niri
        ));
        assert!(matches_for(
            &Line::Umbriel("layout.gap"),
            "gap",
            Compositor::Umbriel
        ));
    }

    #[test]
    fn module_shortcuts_reveal_the_focused_switch_after_filtering() {
        use crate::settings::{MODULE_FILTER, module_filter};
        let roles = Palette::for_tone(crate::look::Tone::Dark);
        let original_page = Settings::read().page;
        for &(label, target, icon) in SUGGESTED_PAGES {
            if !matches!(target, "network" | "audio") {
                continue;
            }
            module_filter("no matching module".into());
            TextInput::set_text(MODULE_FILTER, "no matching module");
            ring::begin();
            quick_link(label, target, icon, &Settings::read(), &roles);
            ring::focus_stop(&format!("empty destination {target}"));
            ring::key(Key::Enter);
            let settings = Settings::read();
            assert_eq!(settings.page, "modules");
            let stop = format!("switch modules.{target}");
            ring::begin();
            modules_view(&settings, None, &roles);
            assert!(ring::is_at(&stop) && ring::has_stop(&stop), "{target}");
            assert!(settings.module_query.is_empty());
            assert!(TextInput::text(MODULE_FILTER).is_empty());
        }
        Settings::write().page = original_page;
    }

    #[test]
    fn search_matches_non_schema_sections() {
        for query in [
            "display",
            "displays",
            "monitor",
            "monitors",
            "resolution",
            "scale",
            "scaling",
            "refresh rate",
            "vrr",
            "outputs",
        ] {
            assert!(
                matches_for(&Line::Outputs, query, Compositor::Niri),
                "{query}"
            );
        }

        for query in ["health", "doctor", "diagnostics", "status"] {
            assert!(
                matches_for(&Line::Health, query, Compositor::Niri),
                "{query}"
            );
        }

        for query in ["login", "sddm", "greeter", "theme"] {
            assert!(
                matches_for(&Line::Login, query, Compositor::Niri),
                "{query}"
            );
        }
    }

    #[test]
    fn copy_key_row_extracts_bare_key_from_all_origins() {
        for (raw, expected) in [
            ("island.autohide  (Settings override)", "island.autohide"),
            ("island.autohide  (config file)", "island.autohide"),
            ("island.autohide  (default)", "island.autohide"),
            ("island.autohide", "island.autohide"),
            ("layer_rule  (niri config.kdl)", "layer_rule"),
            ("layer_rule  (umbriel config.toml)", "layer_rule"),
        ] {
            let copy = raw.split_once("  (").map(|(key, _)| key).unwrap_or(raw);
            assert_eq!(copy, expected);
        }
    }

    #[test]
    fn footer_auto_save_and_restart_pending_states() {
        let roles = Palette::for_tone(crate::look::Tone::Dark);
        let mut settings = Settings::default();

        // Initial clean state shows empty status
        let (status, ink) = footer_status(&settings, &roles);
        assert_eq!(status, "");
        assert_eq!(ink, roles.graphite);

        // When a known Kanade setting is saved
        settings.history.push(vec![crate::settings::file::Replaced {
            path: vec!["appearance".to_string(), "tone".to_string()],
            was: None,
            now: None,
        }]);
        let (status, ink) = footer_status(&settings, &roles);
        assert_eq!(status, "Saved automatically: Color tone");
        assert_eq!(ink, roles.graphite);

        // When an unknown setting is saved
        settings.history.push(vec![crate::settings::file::Replaced {
            path: vec!["custom_unknown_key".to_string()],
            was: None,
            now: None,
        }]);
        let (status, ink) = footer_status(&settings, &roles);
        assert_eq!(status, "Saved automatically");
        assert_eq!(ink, roles.graphite);

        // Persistent restart notice takes precedence over auto-save confirmation
        settings.pending = vec!["island.position".to_string()];
        let (status, ink) = footer_status(&settings, &roles);
        assert_eq!(status, "1 change pending restart");
        assert_eq!(ink, roles.cobalt);
        ring::begin();
        let _ = footer(&settings, &roles);
        assert!(ring::has_stop("pill restart"));

        settings.pending.push("appearance.font".to_string());
        let (status, ink) = footer_status(&settings, &roles);
        assert_eq!(status, "2 changes pending restart");
        assert_eq!(ink, roles.cobalt);
        ring::begin();
        let _ = footer(&settings, &roles);
        assert!(ring::has_stop("pill restart"));
    }

    #[test]
    fn footer_restart_button_visibility() {
        let roles = Palette::for_tone(crate::look::Tone::Dark);
        let mut settings = Settings::default();

        // 1. Clean settings: no restart button
        ring::begin();
        let _ = footer(&settings, &roles);
        assert!(!ring::has_stop("pill restart"));
        assert_eq!(ring::stop_ids(), vec!["show technical details"]);

        // 2. Pending change without history (not undoable): renders restart button before technical details
        settings.pending = vec!["island.position".to_string()];
        ring::begin();
        let _ = footer(&settings, &roles);
        assert!(ring::has_stop("pill restart"));
        assert_eq!(
            ring::stop_ids(),
            vec!["pill restart", "show technical details"]
        );
        let actions = footer_actions(&settings, &roles);
        assert_eq!(actions.len(), 2);

        // 3. Pending change with undoable history: renders Undo, Restart, Technical details in order
        settings.history.push(vec![crate::settings::file::Replaced {
            path: vec!["appearance".to_string(), "tone".to_string()],
            was: None,
            now: None,
        }]);
        ring::begin();
        let _ = footer(&settings, &roles);
        assert!(ring::has_stop("pill restart"));
        assert_eq!(
            ring::stop_ids(),
            vec!["undo", "pill restart", "show technical details"]
        );
        let actions = footer_actions(&settings, &roles);
        assert_eq!(actions.len(), 3);

        // 4. Staged compositor change (e.g. niri): suppresses restart button
        let mut niri_staged = Settings {
            page: niri::PAGE,
            pending: vec!["island.position".to_string()],
            ..Default::default()
        };
        niri_staged
            .niri
            .stage("layout.gaps", vec![("layout.gaps", Some("24".into()))]);
        ring::begin();
        let _ = footer(&niri_staged, &roles);
        assert!(!ring::has_stop("pill restart"));

        // 5. Output display trial: suppresses restart button
        let mut trial_settings = Settings {
            page: outputs_page::PAGE,
            pending: vec!["island.position".to_string()],
            ..Default::default()
        };
        trial_settings.outputs.trial = Some(crate::settings::outputs::Trial {
            id: 1,
            output: "DP-1".to_string(),
            edits: std::collections::BTreeMap::new(),
            seconds: 15,
            stuck: None,
        });
        ring::begin();
        let _ = footer(&trial_settings, &roles);
        assert!(!ring::has_stop("pill restart"));
    }

    #[test]
    fn footer_staged_compositor_changes_and_search_mode() {
        let roles = Palette::for_tone(crate::look::Tone::Dark);
        let mut settings = Settings {
            page: niri::PAGE,
            ..Default::default()
        };

        // Clean niri page
        let (status, _) = footer_status(&settings, &roles);
        assert_eq!(status, niri::STANDING);

        // Staged niri change shows prominent warning status
        settings
            .niri
            .stage("layout.gaps", vec![("layout.gaps", Some("24".into()))]);
        let (status, ink) = footer_status(&settings, &roles);
        assert_eq!(status, "1 unsaved change");
        assert_eq!(ink, roles.warning);

        // Multiple staged changes
        settings.niri.stage(
            "layout.border.width",
            vec![("layout.border.width", Some("8".into()))],
        );
        let (status, ink) = footer_status(&settings, &roles);
        assert_eq!(status, "2 unsaved changes");
        assert_eq!(ink, roles.warning);

        // In search mode, staged change is displayed deterministically without ring dependence
        settings.query = "gaps".to_string(); // searching() == true
        let (status, ink) = footer_status(&settings, &roles);
        assert_eq!(status, "2 unsaved changes");
        assert_eq!(ink, roles.warning);

        // Discard staged changes in search mode returns footer to clean state
        settings.niri.discard();
        let (status, ink) = footer_status(&settings, &roles);
        assert_eq!(status, "");
        assert_eq!(ink, roles.graphite);
    }

    #[test]
    fn footer_display_trial_notice() {
        let roles = Palette::for_tone(crate::look::Tone::Dark);
        let mut settings = Settings {
            page: outputs_page::PAGE,
            ..Default::default()
        };

        assert!(outputs_page::actions(&settings, &roles).is_empty());

        // Under display trial
        settings.outputs.trial = Some(crate::settings::outputs::Trial {
            id: 1,
            output: "DP-1".to_string(),
            edits: std::collections::BTreeMap::new(),
            seconds: 15,
            stuck: None,
        });

        let (status, ink) = footer_status(&settings, &roles);
        assert_eq!(status, "Keep display changes? Reverting in 15s");
        assert_eq!(ink, roles.cobalt);

        let actions = outputs_page::actions(&settings, &roles);
        assert_eq!(actions.len(), 2);
    }

    #[test]
    fn reset_stops_are_per_override_including_positions_and_modules() {
        let roles = Palette::for_tone(crate::look::Tone::Dark);
        let settings = Settings {
            file: "[island]\nedge = 'top'\nalign = 'right'\n[modules]\naudio = false"
                .parse()
                .unwrap(),
            config: "[island]\nautohide = true".parse().unwrap(),
            ..Default::default()
        };
        ring::begin();
        let _ = row_view(
            &Line::Position {
                edge: "island.edge",
                align: "island.align",
            },
            &settings,
            &roles,
        );
        let _ = row_view(&Line::Key("island.autohide"), &settings, &roles);
        let _ = modules_view(&settings, Some("audio"), &roles);
        for key in ["island.edge", "island.align", "modules.audio"] {
            assert!(ring::has_stop(&format!("reset {key}")), "{key}");
        }
        assert!(!ring::has_stop("reset island.autohide"));
    }

    #[test]
    fn settings_undo_respects_staged_edits_and_theme_preview() {
        let mut settings = Settings {
            page: "appearance",
            ..Default::default()
        };
        assert!(!can_undo_settings(&settings));
        settings.history.push(vec![crate::settings::file::Replaced {
            path: crate::settings::path("island.autohide", None),
            was: None,
            now: Some(toml::Value::Boolean(true)),
        }]);
        assert!(can_undo_settings(&settings));
        settings.theme_pack = Some(crate::settings::theme_pack::Draft {
            name: "test".into(),
            appearance: toml::Table::new(),
        });
        assert!(!can_undo_settings(&settings));
        settings.theme_pack = None;
        settings.page = niri::PAGE;
        assert!(!can_undo_settings(&settings));
        settings.query = "gaps".into();
        assert!(can_undo_settings(&settings));
        settings
            .niri
            .stage("layout.gaps", vec![("layout.gaps", Some("24".into()))]);
        assert!(!can_undo_settings(&settings));
        settings.refused = Some("Not saved".into());
        let roles = Palette::for_tone(crate::look::Tone::Dark);
        assert_eq!(footer_status(&settings, &roles).0, "Not saved");
    }

    #[test]
    fn search_scoring_relevance_ranking_tiers() {
        let row = Line::Key("appearance.tone");

        // 1. Exact label match (100)
        let exact = score_row(&row, "", "", "color tone", Compositor::None);
        assert_eq!(exact.score, SCORE_EXACT_LABEL);
        assert_eq!(exact.reason, None);

        // 2. Prefix / word start match in label (80)
        let prefix = score_row(&row, "", "", "tone", Compositor::None);
        assert_eq!(prefix.score, SCORE_PREFIX_LABEL);
        assert_eq!(prefix.reason, None);

        // 3. Substring in label (60)
        let substr = score_row(&row, "", "", "or ton", Compositor::None);
        assert_eq!(substr.score, SCORE_SUBSTRING_LABEL);
        assert_eq!(substr.reason, None);

        // 4. Section / page title match (50)
        let section = score_row(
            &row,
            "Appearance & Theme",
            "",
            "appearance",
            Compositor::None,
        );
        assert_eq!(section.score, SCORE_SECTION_OR_PAGE);

        // 5. Keyword / alias match (40)
        let alias = score_row(&row, "", "", "dark mode", Compositor::None);
        assert_eq!(alias.score, SCORE_ALIAS);
        assert_eq!(
            alias.reason,
            Some(MatchReason::Alias("dark mode".to_string()))
        );

        // 6. Description / help text match (20)
        let desc = score_row(&row, "", "", "light or dark", Compositor::None);
        assert_eq!(desc.score, SCORE_DESCRIPTION);

        // A complete config path is as specific as an exact label.
        let key_only = score_row(
            &Line::Key("appearance.sync"),
            "",
            "",
            "appearance.sync",
            Compositor::None,
        );
        assert_eq!(key_only.score, SCORE_EXACT_LABEL);
        assert_eq!(
            score_row(
                &Line::Key("appearance.sync"),
                "",
                "",
                "ance.syn",
                Compositor::None
            )
            .score,
            SCORE_CONFIG_KEY
        );
        assert_eq!(
            key_only.reason,
            Some(MatchReason::Key("appearance.sync".to_string()))
        );
    }

    #[test]
    fn search_word_start_matching() {
        assert!(is_word_start("Color tone", "col"));
        assert!(is_word_start("Color tone", "tone"));
        assert!(!is_word_start("Color tone", "olor"));
        assert!(!is_word_start("Color tone", "one"));
    }

    #[test]
    fn direct_nav_stop_id_resolution() {
        assert_eq!(
            row_stop_id(&Line::Key("appearance.tone")),
            Some("choice appearance.tone".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::Key("island.autohide")),
            Some("switch island.autohide".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::Key("timings.expand")),
            Some("field settings timings.expand".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::Key("weather.place")),
            Some("field settings weather.place".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::Key("appearance.font")),
            Some("font".to_string())
        );
        assert_eq!(row_stop_id(&Line::Key(MODULES)), Some("filter".to_string()));
        assert_eq!(
            row_stop_id(&Line::Niri("layout.always-center-single-column")),
            Some("switch niri layout.always-center-single-column".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::Niri("layout.default-column-display")),
            Some("choice niri layout.default-column-display".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::Niri("layout.gaps")),
            Some("field settings niri layout.gaps".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::NiriRule("blur-xray")),
            Some("switch niri rule blur-xray".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::Umbriel("appearance.blur.enabled")),
            Some("switch umbriel appearance.blur.enabled".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::Umbriel("layout.mode")),
            Some("choice umbriel layout.mode".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::Umbriel("appearance.blur.radius")),
            Some("field settings umbriel appearance.blur.radius".to_string())
        );
        assert_eq!(
            row_stop_id(&Line::UmbrielRule("blur")),
            Some("switch umbriel rule blur".to_string())
        );
        assert_eq!(row_stop_id(&Line::Health), Some("check again".to_string()));
        assert_eq!(
            row_stop_id(&Line::Position {
                edge: "island.edge",
                align: "island.align"
            }),
            None
        );
        assert_eq!(row_stop_id(&Line::Outputs), None);
        assert_eq!(row_stop_id(&Line::Login).as_deref(), Some("refresh login"));
        assert_eq!(
            row_stop_id(&Line::Place),
            Some(format!("field {}", place::INPUT))
        );
    }
}
