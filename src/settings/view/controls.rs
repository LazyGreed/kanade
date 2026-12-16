use std::cell::RefCell;
use std::fmt::Write;
use std::rc::Rc;
use std::sync::Arc;

use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Bitmap, Button, Center, Color, Column, Cursor, Image, Padding, Parent, Rectangle, Reveal, Row,
    Size, SpaceBetween, Stack, Start, Text, TextInput, Widget, children, draw_svg,
};
use toml::Value;

use super::previews::{
    custom_finish, finish_preview, lock_preview, tone_preview, transition_preview,
};
use crate::config::{self, Choices, DayTime, Kind, Location, Setting};
use crate::doctor::Verdict;
use crate::icon::Icon;
use crate::look::{Along, Bounce, Edge, ShellMode};
use crate::modules::{self, CORE, Module};
use crate::settings::health;
use crate::settings::layout::{MODULES, Page, Row as Line};
use crate::settings::login;
use crate::settings::ring::{self, Stop};
use crate::settings::rules as rules_edit;
use crate::settings::{
    Origin, Settings, change as super_change, change_all as super_change_all, hover, input, path,
    turn_to_setting,
};
use crate::theme::space::{TARGET, scaled};
use crate::theme::{self, Palette};
use crate::tiles::{self, Placed};

use super::{
    MatchReason, MatchScore, content, modules_view, niri_page, outputs_page, place_page,
    row_stop_id, umbriel_page,
};

#[path = "activity_editor.rs"]
mod activity_editor;
mod motion;

pub(crate) const ENTRY: f32 = 40.0;
pub(crate) const FIELD: f32 = 36.0;
pub(crate) const HALO: f32 = 4.0;
pub(crate) const HEADING: f32 = 6.0;
pub(crate) const MOST_MEASURE: f32 = 440.0;
pub(crate) const RING: f32 = 2.0;
pub(crate) const SECTIONS: f32 = 20.0;
pub(crate) const VERDICT: f32 = 52.0;

// the field that edits the sound of the selected notification rule
const RULE_SOUND: &str = "notifications rule sound";

// a whole number stepped by `-` and `+` or typed, kept from `least` to `most`
pub(crate) struct Steps {
    pub(crate) least: u64,
    pub(crate) most: u64,
    pub(crate) step: u64,
    pub(crate) unit: &'static str,
    pub(crate) expected: &'static str,
}

pub(crate) const MILLIS: Steps = Steps {
    least: config::SHORTEST,
    most: config::LONGEST,
    step: 10,
    unit: "ms",
    expected: "whole milliseconds",
};

// a size steps by as much as a list row or two
pub(crate) const PIXEL_STEP: u64 = 20;
pub(crate) const PERCENT_STEP: u64 = 10;
// an idle stage steps by half a minute
pub(crate) const SECONDS_STEP: u64 = 30;
// a lead or a staleness steps by five minutes, as calendars offer them
pub(crate) const MINUTE_STEP: u64 = 5;
// a warmth steps by about what the eye tells apart
pub(crate) const KELVIN_STEP: u64 = 100;

pub(crate) fn change(path: Vec<String>, value: Option<Value>) {
    let is_login =
        Settings::read().page == login::PAGE || path.first().is_some_and(|p| p == "sddm");
    super_change(path, value);
    if is_login {
        login::load();
    }
}

pub(crate) fn change_all(changes: Vec<(Vec<String>, Option<Value>)>) {
    let is_login = Settings::read().page == login::PAGE
        || changes
            .iter()
            .any(|(p, _)| p.first().is_some_and(|k| k == "sddm"));
    super_change_all(changes);
    if is_login {
        login::load();
    }
}

pub(crate) fn hover_wash(roles: &Palette) -> Color {
    roles.inset
}

fn interactive(control: Rectangle, id: &str, settings: &Settings, roles: &Palette) -> Rectangle {
    let control = motion::tactile(control, id);
    let amount = motion::hover(id, settings.is_hovered(id));
    if amount > 0.0 {
        control.fill(theme::faded(hover_wash(roles), amount))
    } else {
        control
    }
}

pub(crate) fn hover_primary(roles: &Palette) -> Color {
    roles.link
}

pub(crate) fn hover_container(roles: &Palette) -> Color {
    theme::mix(roles.inset, roles.ink, 0.04)
}

// what in the files keeps a change from applying, each in a box
pub(crate) fn notices(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let problems = [
        settings.unreadable.clone(),
        settings
            .error
            .as_ref()
            .map(|error| format!("The config was not reloaded: {error}")),
        (!settings.skipped.is_empty())
            .then(|| format!("Skipped in the config: {}", settings.skipped.join("; "))),
    ];

    problems
        .into_iter()
        .flatten()
        .map(|problem| Box::new(notice(&problem, roles.warning)) as Box<dyn Widget>)
        .collect()
}

pub(crate) fn notice(text: &str, ink: Color) -> Rectangle {
    let line = wrapped(
        Text::new(text).size(theme::text::BODY).color(ink),
        content() - 16.0,
    );
    let height = fixed(Widget::height(&line));
    Rectangle::new().width(content()).height(height).child(
        Row::new(children![
            Rectangle::new().width(3.0).height(height).fill(ink),
            line,
        ])
        .gap(13.0),
    )
}

pub(crate) fn readonly(text: String, roles: &Palette) -> Box<dyn Widget> {
    let label = Text::new(text)
        .size(theme::text::LABEL)
        .color(roles.graphite)
        .weight(theme::text::MEDIUM);
    let width = fixed(Widget::width(&label)).ceil().clamp(1.0, content());
    Box::new(wrapped(label, width))
}

pub(crate) fn section_heading(title: &str, roles: &Palette) -> Row {
    Row::new(children![
        Text::new(title).size(18.0).color(roles.ink).weight(700),
        hairline(Parent, roles),
    ])
    .width(content())
    .gap(16.0)
    .align(Center)
}

pub(crate) fn section_view(
    title: &'static str,
    rows: Vec<&Line>,
    settings: &Settings,
    query: Option<&str>,
    roles: &Palette,
) -> Column {
    let mut items: Vec<Box<dyn Widget>> = Vec::new();

    if rows.iter().any(|row| lock_preview_row(row)) {
        items.push(lock_preview(&settings.read, roles));
    }
    if !title.is_empty() && rows.len() > 1 {
        items.push(Box::new(section_heading(title, roles)));
    }

    let mut rows_view: Vec<Box<dyn Widget>> = Vec::new();
    let mut sampled = false;
    for row in rows {
        if !sampled && custom_finish_row(row) {
            rows_view.push(custom_finish());
            sampled = true;
        }
        if let Line::Key(MODULES) = row {
            items.push(Box::new(modules_view(settings, query, roles)));
            continue;
        }

        if let Line::Outputs = row {
            items.push(Box::new(outputs_page::section(settings, roles)));
            continue;
        }

        rows_view.push(row_view(row, settings, roles));
    }

    if !rows_view.is_empty() {
        items.push(Box::new(ruled(rows_view, roles)));
    }

    Column::new(items).width(content()).gap(scaled(HEADING))
}

#[test]
fn lock_search_preview_tracks_visual_controls_only() {
    assert!(lock_preview_row(&Line::Key("lock.clock_size")));
    assert!(lock_preview_row(&Line::Key("lock.avatar")));
    assert!(!lock_preview_row(&Line::Key("lock.pam_service")));
    assert!(!lock_preview_row(&Line::Key("lock.grace")));
}

fn lock_preview_row(row: &Line) -> bool {
    matches!(
        row,
        Line::Key(
            "lock.backdrop"
                | "lock.clock_size"
                | "lock.placement"
                | "lock.clock_layout"
                | "lock.widgets"
                | "lock.avatar"
                | "lock.depth"
                | "lock.animated"
                | "lock.spectrum"
                | "lock.media"
        )
    )
}

fn custom_finish_row(row: &Line) -> bool {
    matches!(
        row,
        Line::Key(
            "appearance.radius"
                | "appearance.opacity"
                | "appearance.spacing"
                | "appearance.blur_enabled"
        )
    )
}

pub(crate) fn section_view_matched(
    page: &'static Page,
    title: &'static str,
    first_stop: Option<&str>,
    rows: Vec<(&'static Line, MatchScore)>,
    settings: &Settings,
    query: Option<&str>,
    roles: &Palette,
) -> Column {
    let mut items: Vec<Box<dyn Widget>> = Vec::new();
    items.push(found_heading(page, title, first_stop, settings, roles));

    let mut rows_view: Vec<Box<dyn Widget>> = Vec::new();
    if rows.iter().any(|(row, _)| lock_preview_row(row)) {
        items.push(lock_preview(&settings.read, roles));
    }
    if rows.iter().any(|(row, _)| custom_finish_row(row)) {
        items.push(custom_finish());
    }
    for (row, match_score) in rows {
        if let Line::Key(MODULES) = row {
            items.push(Box::new(modules_view(settings, query, roles)));
            continue;
        }

        if let Line::Outputs = row {
            items.push(Box::new(outputs_page::section(settings, roles)));
            continue;
        }

        rows_view.push(row_view_detailed(
            row,
            Some((page.name, match_score)),
            settings,
            roles,
        ));
    }

    if !rows_view.is_empty() {
        items.push(Box::new(ruled(rows_view, roles)));
    }

    Column::new(items).width(content()).gap(scaled(HEADING))
}

// "Page  ›  Section" over a result, pressed to open the page
pub(crate) fn found_heading(
    page: &'static Page,
    title: &str,
    first_stop: Option<&str>,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let name = page.name;
    let target_stop = first_stop.unwrap_or("").to_string();
    let target_stop_clone = target_stop.clone();
    let mut path = children![
        page.icon.on(16.0, roles.cobalt),
        Text::new(page.title)
            .size(theme::text::BODY)
            .color(roles.link)
            .weight(theme::text::SEMIBOLD),
    ];
    if !title.is_empty() {
        path.push(Box::new(
            Text::new("\u{203a}")
                .size(theme::text::LABEL)
                .color(roles.graphite)
                .weight(theme::text::MEDIUM),
        ));
        path.push(Box::new(
            Text::new(title)
                .size(theme::text::LABEL)
                .color(roles.ink)
                .weight(theme::text::SEMIBOLD),
        ));
    }

    let row = flow(path, content() - 16.0, 8.0);
    let width = fixed(Widget::width(&row)) + 2.0 * 8.0;
    let id = format!("open {name} {title}");
    let hover_id = id.clone();

    let press = move || {
        super::sidebar::leave_search();
        turn_to_setting(name, &target_stop_clone)
    };
    let press_stop = move || {
        super::sidebar::leave_search();
        turn_to_setting(name, &target_stop)
    };

    let control = Rectangle::new()
        .width(width)
        .height(fixed(Widget::height(&row)).max(32.0))
        .padding(sides(8.0))
        .align_child(Start, Center)
        .cursor(Cursor::Pointer)
        .on_hover(move |inside| hover(hover_id.clone(), inside))
        .semantics(|| {
            Semantics::new(Role::Button, "open")
                .label(format!("{} {title}", page.title).trim().to_owned())
        })
        .on_click(left(press))
        .child(row);
    let control = interactive(control, &id, settings, roles);

    outlined(
        control,
        ring::register(Stop::new(id).press(press_stop)),
        None,
        roles,
    )
}

pub(crate) fn ruled(rows: Vec<Box<dyn Widget>>, roles: &Palette) -> Column {
    let mut items: Vec<Box<dyn Widget>> = Vec::new();
    for row in rows {
        if !items.is_empty() {
            items.push(Box::new(hairline(content(), roles)));
        }
        items.push(row);
    }
    Column::new(items).width(content())
}

// Keep entire controls together when a long option or action no longer fits on one line.
pub(crate) fn flow(items: Vec<Box<dyn Widget>>, width: f32, gap: f32) -> Column {
    let mut lines: Vec<Box<dyn Widget>> = Vec::new();
    let mut row = Vec::new();
    let mut used = 0.0;
    for item in items {
        let w = fixed(item.width());
        if !row.is_empty() && used + w > width {
            lines.push(Box::new(
                Row::new(std::mem::take(&mut row)).gap(gap).align(Center),
            ));
            used = 0.0;
        }
        used += w + gap;
        row.push(item);
    }
    if !row.is_empty() {
        lines.push(Box::new(Row::new(row).gap(gap).align(Center)));
    }
    Column::new(lines).gap(scaled(6.0))
}

#[test]
fn nine_choices_wrap_into_three_rows() {
    let choices = (0..9)
        .map(|_| Box::new(Rectangle::new().width(100.0).height(32.0)) as Box<dyn Widget>)
        .collect();
    let rows = flow(choices, 304.0, 2.0);
    assert_eq!(fixed(Widget::width(&rows)), 304.0);
    assert_eq!(fixed(Widget::height(&rows)), 108.0);
}

pub(crate) fn row_view(row: &Line, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    row_view_detailed(row, None, settings, roles)
}

pub(crate) fn row_view_detailed(
    row: &Line,
    match_info: Option<(&'static str, MatchScore)>,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let (direct_nav, hint) = match match_info {
        Some((page_name, score)) => {
            let nav = row_stop_id(row).map(|stop_id| (page_name, stop_id));
            let hint = match score.reason {
                Some(MatchReason::Alias(alias)) => Some(format!("Matches “{alias}”")),
                Some(MatchReason::Key(key)) if !settings.inspect => Some(key),
                _ => None,
            };
            (nav, hint)
        }
        None => (None, None),
    };

    match *row {
        Line::Key(key) => {
            let setting = setting(key).expect("the layout's keys are the schema's");
            let (control, beside) = control(settings, setting, roles);
            let control = match key {
                "appearance.opacity"
                | "appearance.blur_enabled"
                | "appearance.gradient_angle"
                | "appearance.noise"
                | "appearance.ambient" => Box::new(flow(
                    vec![super::palette::sample(), control],
                    content(),
                    12.0,
                )) as Box<dyn Widget>,
                _ => control,
            };

            let mut label_widget =
                label(settings, &[setting], setting.label, &help(setting), roles);
            label_widget.hint = hint;
            label_widget.direct_nav = direct_nav;

            labeled(label_widget, control, beside, settings, roles)
        }
        Line::Health => health_view(settings, roles),
        Line::Login => login_view(settings, roles),
        Line::Place => place_page::row(settings, roles),
        Line::Niri(path) => niri_page::row(path, settings, roles),
        Line::Outputs => Box::new(outputs_page::section(settings, roles)),
        Line::NiriRule(id) => niri_page::rule_row(id, settings, roles),
        Line::Umbriel(path) => umbriel_page::row(path, settings, roles),
        Line::UmbrielRule(id) => umbriel_page::rule_row(id, settings, roles),
        Line::Position { edge, align } => {
            let edge = setting(edge).expect("the layout's keys are the schema's");
            let align = setting(align).expect("the layout's keys are the schema's");

            let (title, description) = match edge.key {
                "shell.edge" => (
                    "Combined position",
                    "The combined shell uses a top or bottom edge; the separate placements stay untouched",
                ),
                "island.edge" if settings.read.shell.mode == ShellMode::Combined => (
                    "Separate Island position",
                    "Saved for Separate mode. Combined uses its own position",
                ),
                "dock.edge" if settings.read.shell.mode == ShellMode::Combined => (
                    "Separate Dock position",
                    "Saved for Separate mode. Combined uses its own position",
                ),
                "island.edge" => (
                    "Separate Island position",
                    "Used only in Separate mode; Combined has its own position",
                ),
                "dock.edge" => (
                    "Separate Dock position",
                    "Used only in Separate mode; Combined has its own position",
                ),
                _ => ("Position", "Which edge of the screen, and where along it"),
            };

            let mut label_widget = label(settings, &[edge, align], title, description, roles);
            label_widget.hint = hint;
            label_widget.direct_nav = direct_nav;

            labeled(
                label_widget,
                Box::new(position(settings, edge, align, roles)),
                true,
                settings,
                roles,
            )
        }
    }
}

/*
 * the Health page's checks as doctor words them, each with its verdict and detail lines under it,
 * over how many need attention and Check again. Read-only: the checks ran off the draw thread
 */
pub(crate) fn health_view(settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let waiting = health::needing(&settings.health);
    let total = settings
        .health
        .iter()
        .filter(|check| check.verdict != Verdict::Info)
        .count();

    let summary = if settings.health_loading {
        String::from("Checking\u{2026}")
    } else if !settings.health_loaded {
        String::from("Not checked yet")
    } else if total == 0 {
        String::from("No checks available")
    } else if waiting == 0 {
        format!("All {total} checks pass")
    } else if waiting == 1 {
        format!("1 of {total} checks needs attention")
    } else {
        format!("{waiting} of {total} checks need attention")
    };
    let ink = if waiting > 0 && !settings.health_loading {
        roles.warning
    } else {
        roles.ink
    };

    let again = link(
        "check again".into(),
        "check-again",
        "Check again",
        settings,
        roles,
        health::load,
    );
    let mut items = children![
        Row::new(children![
            wrapped(
                Text::new(summary)
                    .size(theme::text::TITLE)
                    .color(ink)
                    .weight(theme::text::SEMIBOLD),
                content() - fixed(again.width()) - 12.0
            ),
            again,
        ])
        .width(content())
        .justify(SpaceBetween)
        .align(Center),
    ];

    let body = content() - VERDICT - 10.0;
    for check in &settings.health {
        let (word, ink) = match check.verdict {
            Verdict::Info => ("INFO", roles.graphite),
            Verdict::Ok => ("OK", roles.graphite),
            Verdict::Warn => ("WARN", roles.warning),
            Verdict::Fail => ("FAIL", roles.critical),
        };

        let mut lines = children![wrapped(
            Text::new(check.text.clone())
                .size(theme::text::LABEL)
                .color(roles.ink)
                .weight(theme::text::MEDIUM),
            body,
        )];
        for line in &check.detail {
            lines.push(Box::new(wrapped(
                Text::new(line.clone())
                    .size(theme::text::LABEL_SMALL)
                    .color(roles.graphite)
                    .weight(theme::text::MEDIUM),
                body,
            )));
        }

        items.push(Box::new(hairline(content(), roles)));
        items.push(Box::new(
            Row::new(children![
                Rectangle::new().width(VERDICT).height(18.0).child(
                    Text::new(word)
                        .size(theme::text::LABEL)
                        .color(ink)
                        .weight(theme::text::SEMIBOLD),
                ),
                Column::new(lines).width(body).gap(scaled(2.0)),
            ])
            .width(content())
            .gap(10.0),
        ));
    }

    Box::new(Column::new(items).width(content()).gap(scaled(10.0)))
}

pub(crate) fn is_status_warning(text: &str) -> bool {
    text.contains("not ready")
        || text.contains("missing")
        || text.contains("WARNING")
        || text.contains("cannot read")
        || text.contains("stale")
}

/*
 * the Login screen page's status as `kanade sddm status` words it, over whether SDDM reads the
 * overlay, and the root commands still to run, each to copy. Read-only: Kanade never runs them
 */
pub(crate) fn login_view(settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let body = content();

    let (summary, ink) = match &settings.login {
        _ if settings.login_loading => (String::from("Checking\u{2026}"), roles.ink),
        None => (String::from("Not checked yet"), roles.ink),
        Some(Err(_)) => (String::from("Cannot be checked"), roles.warning),
        Some(Ok(status))
            if status.enabled
                && status.ready
                && !status.lines.iter().any(|line| is_status_warning(line)) =>
        {
            (
                String::from("Enabled: SDDM reads the ready overlay"),
                roles.ink,
            )
        }
        Some(Ok(status)) if status.enabled => (
            String::from("Enabled: SDDM reads the overlay, and a row below is not current"),
            roles.warning,
        ),
        Some(Ok(_)) => (String::from("Not enabled yet"), roles.warning),
    };

    let again = link(
        "refresh login".into(),
        "refresh",
        "Refresh",
        settings,
        roles,
        login::load,
    );
    let mut items = children![
        Row::new(children![
            wrapped(
                Text::new(summary)
                    .size(theme::text::TITLE)
                    .color(ink)
                    .weight(theme::text::SEMIBOLD),
                content() - fixed(again.width()) - 12.0
            ),
            again,
        ])
        .width(content())
        .justify(SpaceBetween)
        .align(Center),
    ];

    let line = |text: String, ink| {
        Box::new(wrapped(
            Text::new(text)
                .size(theme::text::LABEL_SMALL)
                .color(ink)
                .weight(theme::text::MEDIUM),
            body,
        )) as Box<dyn Widget>
    };

    match &settings.login {
        Some(Err(error)) => items.push(line(error.clone(), roles.graphite)),
        Some(Ok(status)) => {
            for text in &status.lines {
                let ink = if is_status_warning(text) {
                    roles.warning
                } else {
                    roles.graphite
                };
                items.push(line(text.clone(), ink));
            }

            items.push(Box::new(hairline(content(), roles)));
            items.push(line(
                if !status.steps.is_empty() {
                    String::from("Run these commands in order. Kanade never runs commands as root.")
                } else if status.blocked {
                    String::from("Edit the file named above as root. Kanade cannot override it.")
                } else {
                    String::from(
                        "Run kanade sddm sync to update the theme. Root access is unnecessary.",
                    )
                },
                roles.ink,
            ));

            for (index, step) in status.steps.iter().enumerate() {
                let copied = step.command().to_owned();
                let shown = match step {
                    crate::sddm::Step::Root(command) => format!("as root: {command}"),
                    crate::sddm::Step::Sync => String::from("in a terminal: kanade sddm sync"),
                };
                items.push(Box::new(
                    Row::new(children![
                        wrapped(
                            Text::new(shown)
                                .size(theme::text::LABEL_SMALL)
                                .color(roles.ink)
                                .weight(theme::text::MEDIUM),
                            body - 70.0,
                        ),
                        link(
                            format!("copy login step {index}"),
                            "copy",
                            "Copy",
                            settings,
                            roles,
                            move || {
                                let text = copied.clone();
                                std::thread::spawn(move || {
                                    let _ = crate::sources::clipboard::put(&text);
                                });
                            },
                        ),
                    ])
                    .width(content())
                    .justify(SpaceBetween)
                    .align(Center),
                ));
            }
        }
        None => {}
    }

    Box::new(Column::new(items).width(content()).gap(scaled(8.0)))
}

// a row's label over its help, with its marks, and what Show technical details shows
pub(crate) struct Label {
    pub(crate) node: &'static str,
    pub(crate) hover_id: String,
    pub(crate) title: String,
    pub(crate) help: String,
    pub(crate) marks: Vec<Box<dyn Widget>>,
    pub(crate) detail: Option<String>,
    pub(crate) keys: Option<Vec<String>>,
    pub(crate) value: Option<String>,
    pub(crate) off: Option<String>,
    pub(crate) hint: Option<String>,
    pub(crate) direct_nav: Option<(&'static str, String)>,
}

// a setting's effective value as a short line of text, for Show technical details; none for a key
// that sets nothing (an empty list, for example)
pub(crate) fn value_text(value: &Value) -> String {
    match value {
        Value::Boolean(b) => b.to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(list) => list.iter().map(value_text).collect::<Vec<_>>().join(", "),
        Value::Table(_) | Value::Datetime(_) => String::from("{…}"),
    }
}

fn reset_link(
    key: &str,
    caption: &str,
    settings: &Settings,
    roles: &Palette,
) -> Option<Box<dyn Widget>> {
    let path = path(key, None);
    let displayed = crate::settings::file::at(&settings.file, &path)?.clone();
    let id = format!("reset {key}");
    let reload_login = path.first().is_some_and(|k| k == "sddm");
    Some(link(
        id.clone(),
        "reset",
        caption,
        settings,
        roles,
        move || {
            crate::settings::reset_override(path.clone(), displayed.clone());
            if reload_login {
                login::load();
            }
            if ring::is_at(&id) && !Settings::read().set_here(&path) {
                ring::previous();
            }
        },
    ))
}

pub(crate) fn label(
    settings: &Settings,
    shown: &[&'static Setting],
    title: &str,
    help: &str,
    roles: &Palette,
) -> Label {
    let mut marks: Vec<Box<dyn Widget>> = Vec::new();

    if shown
        .iter()
        .any(|setting| setting.tail.restart && settings.pending(setting.key))
    {
        marks.push(Box::new(restart(roles)));
    }

    for setting in shown {
        let caption = if shown.len() == 1 {
            "Reset"
        } else if setting.key.ends_with(".edge") {
            "Reset edge"
        } else {
            "Reset alignment"
        };
        if let Some(reset) = reset_link(setting.key, caption, settings, roles) {
            marks.push(reset);
        }
    }

    let detail = shown
        .iter()
        .find(|setting| setting.tail.hint.is_some())
        .filter(|_| settings.inspect)
        .map(|setting| capitalized(setting.help));

    let keys = settings.inspect.then(|| {
        shown
            .iter()
            .map(|setting| {
                let tag = match settings.origin(setting.key) {
                    Origin::SettingsOverride => "(Settings override)",
                    Origin::ConfigFile => "(config file)",
                    Origin::Default => "(default)",
                };
                format!("{}  {tag}", setting.key)
            })
            .collect::<Vec<_>>()
    });
    let value = settings
        .inspect
        .then(|| {
            shown
                .iter()
                .filter_map(|setting| setting.kind.value(&settings.read).as_ref().map(value_text))
                .collect::<Vec<_>>()
                .join("   ")
        })
        .filter(|value| !value.is_empty());

    let off = shown.iter().find_map(|setting| {
        let owner = owner(setting.key)?;

        (owner.name != CORE && !modules::on(owner.name))
            .then(|| format!("Requires {} module", owner.name))
    });

    Label {
        node: shown[0].key,
        hover_id: shown[0].key.to_string(),
        title: title.to_owned(),
        help: help.to_owned(),
        marks,
        detail,
        keys,
        value,
        off,
        hint: None,
        direct_nav: None,
    }
}

const LABEL_GAP: f32 = 24.0;

pub(super) fn fits_beside(width: f32, control: f32, technical: bool) -> bool {
    let minimum = if technical { 360.0 } else { 220.0 };
    width - control - LABEL_GAP >= minimum
}

// a label with its control beside it, or under it when the control is wide
pub(crate) fn labeled(
    label: Label,
    control: Box<dyn Widget>,
    beside: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let width = fixed(control.width());
    let beside = beside && fits_beside(content(), width, settings.inspect);
    let text_width = if beside {
        content() - width - LABEL_GAP
    } else {
        content()
    }
    .min(MOST_MEASURE);

    let title_text = Text::new(&label.title)
        .size(theme::text::BODY_LARGE)
        .color(roles.ink)
        .weight(theme::text::SEMIBOLD);

    let title_widget: Box<dyn Widget> = if let Some((page, stop_id)) = label.direct_nav {
        let target_stop = stop_id.clone();
        let press = move || turn_to_setting(page, &target_stop);
        let id = format!("jump to {page} {}", label.node);
        let keyboard = move || turn_to_setting(page, &stop_id);
        let hover_id = id.clone();

        let room = fixed(Widget::width(&title_text))
            .ceil()
            .min(text_width - 26.0);
        let title_row = Row::new(children![
            wrapped(title_text, room),
            Icon::Forward.on(12.0, roles.graphite),
        ])
        .gap(6.0)
        .align(Center);

        let btn = Rectangle::new()
            .width(fixed(Widget::width(&title_row)) + 8.0)
            .height(fixed(Widget::height(&title_row)).max(24.0))
            .padding(sides(4.0))
            .align_child(Start, Center)
            .cursor(Cursor::Pointer)
            .on_hover(move |inside| hover(hover_id.clone(), inside))
            .semantics(|| Semantics::new(Role::Button, "jump to setting").label(&label.title))
            .on_click(left(press))
            .child(title_row);

        outlined(
            interactive(btn, &id, settings, roles),
            ring::register(Stop::new(id).press(keyboard)),
            None,
            roles,
        )
    } else {
        let room = fixed(Widget::width(&title_text)).ceil().min(text_width);
        Box::new(wrapped(title_text, room))
    };

    let mut title_items: Vec<Box<dyn Widget>> = vec![title_widget];
    if let Some(hint) = label.hint {
        title_items.push(Box::new(wrapped(
            Text::new(hint)
                .size(theme::text::LABEL_SMALL)
                .color(roles.graphite)
                .weight(theme::text::MEDIUM),
            text_width,
        )));
    }
    title_items.extend(label.marks);

    let mut lines = children![
        flow(title_items, text_width, 10.0),
        wrapped(
            Text::new(label.help)
                .size(theme::text::BODY)
                .color(roles.graphite)
                .weight(theme::text::MEDIUM),
            text_width,
        ),
    ];
    if let Some(detail) = label.detail {
        lines.push(Box::new(wrapped(
            Text::new(detail)
                .size(theme::text::LABEL_SMALL)
                .color(roles.graphite)
                .weight(theme::text::MEDIUM),
            text_width,
        )));
    }
    if let Some(off) = label.off {
        lines.push(Box::new(wrapped(
            Text::new(off)
                .size(theme::text::LABEL_SMALL)
                .color(roles.warning)
                .weight(theme::text::MEDIUM),
            text_width,
        )));
    }
    if let Some(keys) = &label.keys {
        for key in keys {
            lines.push(copy_key_row(key, text_width, settings, roles));
        }
    }
    if let Some(value) = &label.value {
        lines.push(Box::new(wrapped(
            Text::new(value)
                .size(theme::text::LABEL_SMALL)
                .color(roles.graphite)
                .weight(theme::text::MEDIUM),
            text_width,
        )));
    }
    let text = Column::new(lines).width(text_width).gap(scaled(4.0));

    let short = super::short_window();
    let line_content: Box<dyn Widget> = if beside {
        let height = fixed(Widget::height(&text)).max(fixed(control.height()));

        Box::new(
            Row::new(vec![Box::new(text), control])
                .width(content())
                .height(height)
                .justify(SpaceBetween)
                .align(Center),
        )
    } else {
        Box::new(
            Column::new(vec![Box::new(text), control])
                .width(content())
                .gap(scaled(if short { 6.0 } else { 12.0 })),
        )
    };

    let inset = scaled(if short { 8.0 } else { 16.0 });
    let height = fixed(line_content.height()) + 2.0 * inset;

    let node = label.node;

    let row = Rectangle::new()
        .width(content())
        .height(height)
        .padding(Padding {
            top: inset,
            right: 0.0,
            bottom: inset,
            left: 0.0,
        })
        .semantics(|| Semantics::new(Role::Region, node))
        .align_child(Start, Center)
        .child(Column::new(vec![line_content]).width(content()));

    if node == "appearance.font" {
        return Box::new(row);
    }

    // Keep the row at the same stack index across hover changes so target keys stay stable.
    const OVERHANG: f32 = 12.0;
    let hover_id = label.hover_id;
    let wash = Rectangle::new()
        .width(content() + 2.0 * OVERHANG)
        .height(height)
        .translate(-OVERHANG, 0.0)
        .fill(hover_wash(roles))
        .opacity(motion::hover(&hover_id, settings.is_hovered(&hover_id)));
    let row = row.on_hover(move |inside| hover(hover_id.clone(), inside));
    Box::new(Stack::new(children![wash, row]).width(content()))
}

// one config key shown in technical mode, with a Copy action that puts the key on the clipboard
pub(crate) fn copy_key_row(
    key: &str,
    width: f32,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let id = format!("copy {key}");
    let hover_id = id.clone();
    // the row shows the key with an origin marker, e.g. "island.autohide  (Settings override)"; copy the bare key
    let copy = key.split_once("  (").map(|(key, _)| key).unwrap_or(key);
    let copy_owned = copy.to_owned();
    let press: Rc<dyn Fn()> = Rc::new(move || {
        let text = copy_owned.clone();
        std::thread::spawn(move || {
            let _ = crate::sources::clipboard::put(&text);
        });
    });
    let press_click = press.clone();

    let text = Text::new("Copy")
        .size(theme::text::LABEL_SMALL)
        .color(roles.link)
        .weight(theme::text::SEMIBOLD);
    let button_width = 14.0 + 6.0 + fixed(Widget::width(&text)) + 12.0;

    let control = Rectangle::new()
        .width(button_width)
        .height(24.0)
        .cursor(Cursor::Pointer)
        .on_hover(move |inside| hover(hover_id.clone(), inside))
        .semantics(|| Semantics::new(Role::Button, "copy"))
        .on_click(left(move || press_click()))
        .child(
            Row::new(children![Icon::Clipboard.on(12.0, roles.cobalt), text,])
                .gap(6.0)
                .align(Center),
        );

    let control = interactive(control, &id, settings, roles);

    let key_text = Text::new(key)
        .size(theme::text::LABEL_SMALL)
        .color(roles.link)
        .weight(theme::text::MEDIUM);
    let key_width = fixed(Widget::width(&key_text)).ceil().min(width);
    let copy = outlined(
        control,
        ring::register(Stop::new(id).press(move || press())),
        None,
        roles,
    );
    Box::new(flow(
        children![wrapped(key_text, key_width), copy],
        width,
        8.0,
    ))
}

// what sets the key, by its Kind, showing the value the files give, and whether it fits beside
pub(crate) fn control(
    settings: &Settings,
    setting: &'static Setting,
    roles: &Palette,
) -> (Box<dyn Widget>, bool) {
    let read = &settings.read;
    let key = setting.key;

    match &setting.kind {
        Kind::Switch(field) => {
            let on = (field.get)(read);

            (
                switch(format!("switch {key}"), on, settings, roles, move || {
                    change(path(key, None), Some(Value::Boolean(!on)));
                }),
                true,
            )
        }
        Kind::Choice(options, field) => {
            let chosen = (field.get)(read);
            let enabled = key != "dock.merge" || read.shell.mode == ShellMode::Separate;

            let choose = move |option: &'static str| {
                change(path(key, None), Some(Value::String(option.to_owned())));
            };
            let id = format!("choice {key}");

            let control = match key {
                "appearance.tone" => {
                    cards(id, options, chosen, settings, roles, tone_preview, choose)
                }
                "appearance.finish" => {
                    let live = config::get();
                    cards(
                        id,
                        options,
                        chosen,
                        settings,
                        roles,
                        |option| finish_preview(option, &live.appearance),
                        choose,
                    )
                }
                "island.layout" => cards(
                    id,
                    options,
                    chosen,
                    settings,
                    roles,
                    |option| activity_editor::preview(option, roles),
                    choose,
                ),
                "appearance.motion" => cards(
                    id,
                    options,
                    chosen,
                    settings,
                    roles,
                    |option| spring_preview(option, roles),
                    choose,
                ),
                _ => segmented(id, options, chosen, settings, roles, enabled, choose),
            };

            if key == "wallpaper.transition" {
                let preview = transition_preview(settings, roles);
                return (
                    Box::new(
                        Column::new(vec![control, preview])
                            .width(content())
                            .gap(scaled(PREVIEW_GAP)),
                    ),
                    false,
                );
            }
            (control, true)
        }
        Kind::Millis(field) => {
            let ms = u64::try_from((field.get)(read).as_millis()).unwrap_or(config::LONGEST);

            (stepper(setting, ms, MILLIS, settings, roles), true)
        }
        Kind::Pixels(range, field) => {
            let px = u64::from((field.get)(read));
            let steps = Steps {
                least: u64::from(range.least),
                most: u64::from(range.most),
                step: match key {
                    "lock.clock_size" => 4,
                    "appearance.radius" => 1,
                    _ => PIXEL_STEP,
                },
                unit: "px",
                expected: "whole pixels",
            };

            (stepper(setting, px, steps, settings, roles), true)
        }
        Kind::Percent(range, field) => {
            let percent = u64::from((field.get)(read));
            let steps = Steps {
                least: u64::from(range.least),
                most: u64::from(range.most),
                step: PERCENT_STEP,
                unit: "%",
                expected: "whole percent",
            };

            (stepper(setting, percent, steps, settings, roles), true)
        }
        Kind::Seconds(range, field) => {
            let seconds = u64::from((field.get)(read));
            let steps = Steps {
                least: u64::from(range.least),
                most: u64::from(range.most),
                step: SECONDS_STEP,
                unit: "s",
                expected: "whole seconds",
            };

            (stepper(setting, seconds, steps, settings, roles), true)
        }
        Kind::Minutes(range, field) => {
            let minutes = (field.get)(read).as_secs() / 60;
            let steps = Steps {
                least: u64::from(range.least),
                most: u64::from(range.most),
                step: MINUTE_STEP,
                unit: "min",
                expected: "whole minutes",
            };

            (stepper(setting, minutes, steps, settings, roles), true)
        }
        Kind::Kelvin(range, field) => {
            let kelvin = u64::from((field.get)(read));
            let steps = Steps {
                least: u64::from(range.least),
                most: u64::from(range.most),
                step: KELVIN_STEP,
                unit: "K",
                expected: "whole kelvin",
            };

            (stepper(setting, kelvin, steps, settings, roles), true)
        }
        Kind::DayTime(_) => (
            Box::new(field_with_hint(
                input(setting),
                "HH:MM",
                roles,
                move |text| {
                    let text = text.trim();
                    if text.is_empty() {
                        change(path(key, None), None);
                        return;
                    }

                    match DayTime::parse(text) {
                        Ok(time) => change(path(key, None), Some(Value::String(time.to_string()))),
                        Err(why) => {
                            Settings::write().refused = Some(format!("Not saved: {key}: {why}"))
                        }
                    }
                },
            )),
            true,
        ),
        Kind::Count(count, field) => {
            let number = u64::from((field.get)(read));
            let steps = Steps {
                least: u64::from(count.range.least),
                most: u64::from(count.range.most),
                step: 1,
                unit: count.unit,
                expected: count.expected,
            };

            (stepper(setting, number, steps, settings, roles), true)
        }
        Kind::Text(field) if super::palette::COLORS.contains(&key) => (
            super::palette::editor(setting, (field.get)(read).as_deref(), settings, roles),
            false,
        ),
        Kind::Text(_) if key == "appearance.font" => (
            super::font_picker::view(settings, roles),
            settings.font_page.is_none(),
        ),
        Kind::Path(_) | Kind::Text(_) | Kind::Node(_) | Kind::PamService(_) => (
            Box::new(field_with_hint(
                input(setting),
                setting.tail.example.unwrap_or("").trim_matches('"'),
                roles,
                move |text| {
                    let text = text.trim();
                    let value = (!text.is_empty()).then(|| Value::String(text.to_owned()));

                    change(path(key, None), value);
                },
            )),
            true,
        ),
        Kind::Location(_) => (
            Box::new(field_with_hint(
                input(setting),
                "latitude, longitude",
                roles,
                move |text| {
                    let text = text.trim();
                    if text.is_empty() {
                        change(path(key, None), None);
                        return;
                    }

                    match Location::parse(text) {
                        Ok(value) => change(path(key, None), Some(value)),
                        Err(why) => {
                            Settings::write().refused = Some(format!("Not saved: {key}: {why}"))
                        }
                    }
                },
            )),
            true,
        ),
        Kind::DesktopIds(field) => (
            Box::new(list(
                setting,
                (field.get)(read),
                "Add a .desktop file id, then Enter",
                None,
                settings,
                roles,
            )),
            false,
        ),
        Kind::Words(_) if key == "island.priorities" => {
            (Box::new(activity_editor::editor(settings, roles)), false)
        }
        Kind::Words(field) => (
            Box::new(list(
                setting,
                (field.get)(read),
                "Add an app id, then Enter",
                None,
                settings,
                roles,
            )),
            false,
        ),
        Kind::Paths(field) => (
            Box::new(list(
                setting,
                (field.get)(read),
                "Add a file or directory, then Enter",
                None,
                settings,
                roles,
            )),
            false,
        ),
        Kind::Urls(field) => (
            Box::new(list(
                setting,
                (field.get)(read),
                "Add a feed address, then Enter",
                None,
                settings,
                roles,
            )),
            false,
        ),
        Kind::Tiles(field) => (
            Box::new(list(
                setting,
                (field.get)(read).iter().map(Placed::to_string).collect(),
                "Add a tile, like focus or wifi:full, then Enter",
                Some(tiles::cycled),
                settings,
                roles,
            )),
            false,
        ),
        Kind::AppIds(field) => {
            let mut rows: Vec<Box<dyn Widget>> = (field.get)(read)
                .into_iter()
                .map(|(app_id, id)| {
                    let entry = path(key, Some(&app_id));

                    // one from the user's own config is theirs to remove
                    let actions = if settings.set_here(&entry) {
                        children![icon_button(
                            format!("remove {key} {app_id}"),
                            "remove",
                            Icon::Dismiss,
                            settings,
                            roles,
                            move || change(entry.clone(), None)
                        )]
                    } else {
                        children![]
                    };

                    Box::new(entry_line(
                        &format!("{app_id}  \u{2192}  {id}"),
                        actions,
                        settings,
                        roles,
                    )) as Box<dyn Widget>
                })
                .collect();

            rows.push(text_field(
                input(setting),
                content(),
                "app id = .desktop file id, then Enter",
                roles,
                move |text| match text.split_once('=') {
                    Some((app_id, id)) if !app_id.trim().is_empty() => change(
                        path(key, Some(app_id.trim())),
                        Some(Value::String(id.trim().to_owned())),
                    ),
                    _ => {
                        Settings::write().refused = Some(format!(
                            "Not saved: {key}: expected app id = .desktop file id"
                        ));
                    }
                },
            ));

            (
                Box::new(Column::new(rows).width(content()).gap(scaled(6.0))),
                false,
            )
        }
        Kind::Modules(_) => unreachable!("section_view draws the Modules row itself"),
        Kind::Gestures(_) => unreachable!("gestures are set in config files only"),
        Kind::Rules(field) => {
            let rules = (field.get)(read);
            let selected = settings.rule.filter(|index| *index < rules.len());
            let mut rows: Vec<Box<dyn Widget>> = Vec::new();

            if rules.is_empty() {
                rows.push(Box::new(
                    Text::new("No rules yet; add one below")
                        .size(theme::text::LABEL)
                        .color(roles.graphite)
                        .weight(theme::text::MEDIUM),
                ));
            }

            for (index, rule) in rules.iter().enumerate() {
                let label = format!(
                    "{}  ·  {}",
                    rules_edit::summary(rule),
                    rules_edit::sound(rule.sound.as_ref())
                );
                let spelling = rules_edit::sound(rule.sound.as_ref());
                let editing = selected == Some(index);

                rows.push(Box::new(entry_line(
                    &label,
                    vec![text_button(
                        format!("edit rule {index}"),
                        "edit",
                        if editing { "editing" } else { "sound" },
                        settings,
                        roles,
                        move || {
                            Settings::write().rule = Some(index);
                            TextInput::set_text(RULE_SOUND, &spelling);
                        },
                    )],
                    settings,
                    roles,
                )) as Box<dyn Widget>);
            }

            if let Some(index) = selected {
                let rules = rules.clone();

                rows.push(text_field(
                    RULE_SOUND,
                    content(),
                    "File, theme, off or default. Clear to follow urgency.",
                    roles,
                    move |text| {
                        let mut next = rules.clone();

                        match rules_edit::set_sound(&mut next, index, &text) {
                            Ok(()) => change(
                                path("notifications.rules", None),
                                Some(rules_edit::value(&next)),
                            ),
                            Err(why) => {
                                Settings::write().refused =
                                    Some(format!("Not saved: notifications.rules: {why}"))
                            }
                        }
                    },
                ));
            }

            let rules = rules.clone();

            rows.push(text_field(
                input(setting),
                content(),
                "Add or change a rule by app: Slack = off",
                roles,
                move |text| {
                    let mut next = rules.clone();

                    match rules_edit::add(&mut next, &text) {
                        Ok(()) => change(
                            path("notifications.rules", None),
                            Some(rules_edit::value(&next)),
                        ),
                        Err(why) => {
                            Settings::write().refused =
                                Some(format!("Not saved: notifications.rules: {why}"))
                        }
                    }
                },
            ));

            (
                Box::new(Column::new(rows).width(content()).gap(scaled(6.0))),
                false,
            )
        }
        Kind::Quicklinks(_) => unreachable!("launcher.quicklinks is set in config files only"),
        Kind::Argv(_) => unreachable!("hooks are set in config files only"),
        Kind::Names(..) => unreachable!("focus.auto is set in config files only"),
        Kind::DeskPlaces(_) => {
            unreachable!("desk.place is set in config files and by dragging a face's handle")
        }
    }
}

// a small screen with the places an edge and a side make, the chosen one filled
pub(crate) fn position(
    settings: &Settings,
    edge: &'static Setting,
    align: &'static Setting,
    roles: &Palette,
) -> Rectangle {
    let (Kind::Choice(_, edge_field), Kind::Choice(_, align_field)) = (&edge.kind, &align.kind)
    else {
        return Rectangle::new().width(0.0).height(0.0);
    };
    let read = (
        (edge_field.get)(&settings.read),
        (align_field.get)(&settings.read),
    );
    let (edge_key, align_key) = (edge.key, align.key);
    let active = match edge.key {
        "shell.edge" => settings.read.shell.mode == ShellMode::Combined,
        "island.edge" | "dock.edge" => settings.read.shell.mode == ShellMode::Separate,
        _ => true,
    };
    let combined_position = edge.key == "shell.edge";

    // a place to press: the pill as the bar would lie there, lit where it is now
    let place = move |to: (&'static str, &'static str), (width, height): (f32, f32)| {
        let sideways = Edge::named(to.0) != Edge::Top && Edge::named(to.0) != Edge::Bottom;

        // on a side edge the side does not count, and is kept for going back to the top or bottom
        let here = to.0 == read.0 && (sideways || to.1 == read.1);

        let press = move || {
            let mut changes = Vec::new();
            if to.0 != read.0 {
                changes.push((path(edge_key, None), Some(Value::String(to.0.into()))));
            }
            if !sideways && to.1 != read.1 {
                changes.push((path(align_key, None), Some(Value::String(to.1.into()))));
            }
            change_all(changes);
        };

        let (cell_width, cell_height) = if sideways { (24.0, 44.0) } else { (48.0, 24.0) };
        let selectable = active && !(combined_position && sideways);
        let id = format!("place {edge_key} {} {}", to.0, to.1);
        let cell = Rectangle::new()
            .width(cell_width)
            .height(cell_height)
            .semantics(|| {
                Semantics::new(Role::Button, spot(to))
                    .selected(here)
                    .disabled(!selectable)
            })
            .align_child(Center, Center);

        let cell = cell.child(
            Rectangle::new()
                .width(if !here && sideways { 4.0 } else { width })
                .height(if !here && !sideways { 4.0 } else { height })
                .fill(if here { roles.cobalt } else { roles.graphite }),
        );

        if selectable {
            button(cell, id, press, None, settings, roles)
        } else {
            Box::new(cell.opacity(theme::DISABLED))
        }
    };

    let line = |side: Edge| {
        Row::new(
            [Along::Left, Along::Center, Along::Right]
                .into_iter()
                .map(|along| place((side.name(), along.name()), (34.0, 10.0)))
                .collect(),
        )
        .width(Parent)
        .justify(SpaceBetween)
    };

    let top = line(Edge::Top);
    let sides = Row::new(
        [Edge::Left, Edge::Right]
            .into_iter()
            .map(|side| place((side.name(), read.1), (10.0, 30.0)))
            .collect(),
    )
    .width(Parent)
    .justify(SpaceBetween);
    let bottom = line(Edge::Bottom);

    Rectangle::new()
        .width(176.0)
        .height(116.0)
        .fill(roles.inset)
        .border(1.0, roles.graphite)
        .padding(6.0)
        .child(
            Column::new(children![top, sides, bottom])
                .width(Parent)
                .height(Parent)
                .justify(SpaceBetween),
        )
}

// a place's name: the corner or side of the screen it stands for
pub(crate) fn spot((edge, along): (&str, &str)) -> &'static str {
    match (edge, along) {
        ("top", "left") => "top-left",
        ("top", "center") => "top-center",
        ("top", "right") => "top-right",
        ("bottom", "left") => "bottom-left",
        ("bottom", "center") => "bottom-center",
        ("bottom", "right") => "bottom-right",
        ("left", _) => "left",
        _ => "right",
    }
}

// a list key's entries, each with Up, Down and Remove, and a field that adds one at the end
pub(crate) fn list(
    setting: &'static Setting,
    ids: Vec<String>,
    placeholder: &str,
    cycle: Option<fn(&str) -> Option<String>>,
    settings: &Settings,
    roles: &Palette,
) -> Column {
    let key = setting.key;
    let to = |list: Vec<String>| move || change(path(key, None), Some(strings(&list)));

    let mut rows: Vec<Box<dyn Widget>> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let mut actions: Vec<Box<dyn Widget>> = Vec::new();

            if index > 0 {
                let mut list = ids.clone();
                list.swap(index - 1, index);
                actions.push(text_button(
                    format!("up {key} {id}"),
                    "up",
                    "\u{2191}",
                    settings,
                    roles,
                    to(list),
                ));
            }
            if index + 1 < ids.len() {
                let mut list = ids.clone();
                list.swap(index, index + 1);
                actions.push(text_button(
                    format!("down {key} {id}"),
                    "down",
                    "\u{2193}",
                    settings,
                    roles,
                    to(list),
                ));
            }

            if let Some(next) = cycle.and_then(|cycle| cycle(id)) {
                let mut list = ids.clone();
                list[index] = next;
                actions.push(text_button(
                    format!("cycle {key} {id}"),
                    "cycle",
                    "\u{21c4}",
                    settings,
                    roles,
                    to(list),
                ));
            }

            let mut without = ids.clone();
            without.remove(index);
            actions.push(icon_button(
                format!("remove {key} {id}"),
                "remove",
                Icon::Dismiss,
                settings,
                roles,
                to(without),
            ));

            Box::new(entry_line(id, actions, settings, roles)) as Box<dyn Widget>
        })
        .collect();

    rows.push(text_field(
        input(setting),
        content(),
        placeholder,
        roles,
        move |text| {
            let text = text.trim();
            if text.is_empty() {
                return;
            }

            let mut list = ids.clone();
            list.push(text.to_owned());
            change(path(key, None), Some(strings(&list)));
        },
    ));

    Column::new(rows).width(content()).gap(scaled(6.0))
}

// a list's entry with its actions at the end
pub(crate) fn entry_line(
    text: &str,
    actions: Vec<Box<dyn Widget>>,
    settings: &Settings,
    roles: &Palette,
) -> Rectangle {
    let hover_id = format!("entry {text}");
    let hovered = motion::hover(&hover_id, settings.is_hovered(&hover_id));

    let entry = Rectangle::new()
        .width(content())
        .height(ENTRY)
        .fill(theme::mix(roles.inset, roles.paper, hovered))
        .padding(sides(12.0))
        .semantics(|| Semantics::new(Role::Item, "entry").content(text))
        .align_child(Start, Center)
        .on_hover(move |inside| hover(hover_id.clone(), inside));

    entry.child(
        Row::new(children![
            Text::new(text)
                .size(theme::text::LABEL)
                .color(roles.ink)
                .weight(theme::text::MEDIUM)
                .elide(),
            Row::new(actions).gap(4.0).align(Center),
        ])
        .width(Parent)
        .gap(12.0)
        .justify(SpaceBetween)
        .align(Center),
    )
}

// on is filled with the knob at the end, off in a trough with an edge and the knob at the start
pub(crate) fn switch(
    id: String,
    on: bool,
    settings: &Settings,
    roles: &Palette,
    press: impl Fn() + 'static,
) -> Box<dyn Widget> {
    let position = motion::value(&id, f32::from(on));
    let hover = motion::hover(&id, settings.is_hovered(&id));
    let track = pressed(
        switch_pose(on, position, hover, roles),
        id.clone(),
        press,
        TARGET / 2.0,
        roles,
    );
    if let Some(key) = id
        .strip_prefix("switch ")
        .filter(|key| key.starts_with("modules."))
        && let Some(reset) = reset_link(key, "Reset", settings, roles)
    {
        return Box::new(Row::new(vec![track, reset]).gap(8.0).align(Center));
    }
    track
}

pub(crate) fn switch_track(on: bool, hovered: bool, roles: &Palette) -> Rectangle {
    switch_pose(on, f32::from(on), f32::from(hovered), roles)
}

fn switch_pose(on: bool, position: f32, hover: f32, roles: &Palette) -> Rectangle {
    const KNOB: f32 = 18.0;
    const HEIGHT: f32 = 24.0;
    const WIDTH: f32 = 44.0;
    let off = theme::mix(roles.inset, roles.paper, hover);
    let active = theme::mix(roles.cobalt, hover_primary(roles), hover);
    let knob = theme::mix(roles.graphite, roles.ink, hover);
    Rectangle::new()
        .width(WIDTH)
        .height(HEIGHT)
        .radius(HEIGHT / 2.0)
        .padding((HEIGHT - KNOB) / 2.0)
        .fill(theme::mix(off, active, position))
        .border(1.0, theme::faded(roles.graphite, 1.0 - position))
        .semantics(|| Semantics::new(Role::Toggle, "switch").checked(on))
        .align_child(Start, Center)
        .child(
            Rectangle::new()
                .width(KNOB)
                .height(KNOB)
                .radius(KNOB / 2.0)
                .translate((WIDTH - HEIGHT) * position, 0.0)
                .fill(theme::mix(knob, roles.paper, position)),
        )
}

#[test]
fn switch_motion_keeps_track_geometry() {
    let roles = Palette::for_tone(crate::look::Tone::Dark);
    for position in [0.0, 0.5, 1.0] {
        let track = switch_pose(true, position, position, &roles);
        assert_eq!(fixed(Widget::width(&track)), 44.0);
        assert_eq!(fixed(Widget::height(&track)), 24.0);
    }
}

pub(crate) fn option_group(segments: Vec<Box<dyn Widget>>, roles: &Palette) -> Rectangle {
    const INSET: f32 = 2.0;
    let rows = flow(segments, content() - 2.0 * (INSET + HALO), 2.0);
    Rectangle::new()
        .width(fixed(Widget::width(&rows)) + 2.0 * INSET)
        .height(fixed(Widget::height(&rows)) + 2.0 * INSET)
        .fill(roles.paper)
        .border(1.0, roles.graphite)
        .padding(INSET)
        .child(rows)
}

// a Choice's options side by side in a trough, the chosen one filled; one stop, Left and Right choose
pub(crate) fn segmented(
    id: String,
    options: &'static Choices,
    chosen: &str,
    settings: &Settings,
    roles: &Palette,
    enabled: bool,
    choose: impl Fn(&'static str) + Clone + 'static,
) -> Box<dyn Widget> {
    const HEIGHT: f32 = 30.0;

    let segments: Vec<Box<dyn Widget>> = options
        .names
        .iter()
        .map(|&option| {
            let here = option == chosen;
            let seg_id = format!("{id} {option}");
            let hovered = if enabled {
                motion::hover(&seg_id, settings.is_hovered(&seg_id))
            } else {
                0.0
            };
            let hover_seg = seg_id.clone();
            let text = Text::new(humanize(options, option))
                .size(theme::text::LABEL)
                .color(if here { roles.paper } else { roles.ink })
                .weight(theme::text::SEMIBOLD);
            let width = fixed(Widget::width(&text)) + 20.0;
            let choose = choose.clone();

            let segment = Rectangle::new()
                .width(width)
                .height(HEIGHT)
                .semantics(|| {
                    Semantics::new(Role::Tab, option)
                        .selected(here)
                        .disabled(!enabled)
                })
                .align_child(Center, Center);
            let segment = if enabled {
                motion::tactile(segment, &seg_id)
                    .cursor(Cursor::Pointer)
                    .on_hover(move |inside| hover(hover_seg.clone(), inside))
                    .on_click(left(move || choose(option)))
            } else {
                segment
            };
            let segment = segment.child(text);
            let segment = if here {
                segment.fill(theme::mix(roles.cobalt, hover_primary(roles), hovered))
            } else {
                segment.fill(theme::faded(hover_wash(roles), hovered))
            };
            let segment = if enabled {
                segment
            } else {
                segment.opacity(theme::DISABLED)
            };

            Box::new(segment) as Box<dyn Widget>
        })
        .collect();

    let trough = option_group(segments, roles);
    if !enabled {
        return Box::new(trough);
    }

    let at = options
        .names
        .iter()
        .position(|&option| option == chosen)
        .unwrap_or(0);
    let names = options.names;
    let token = ring::register(Stop::new(id).step(move |direction| {
        let next = (at as i32 + direction).clamp(0, names.len() as i32 - 1);

        choose(names[next as usize]);
    }));

    halo(trough, token, 0.0, roles)
}

pub(super) const PREVIEW_GAP: f32 = 8.0;

pub(super) fn preview_width(width: f32, count: usize) -> f32 {
    let available = width - 2.0 * HALO - (count - 1) as f32 * PREVIEW_GAP;
    let preferred = match count {
        2 => 156.0,
        3 => 144.0,
        _ => 112.0,
    };
    (available / count as f32).floor().min(preferred)
}

// a Choice as cards that each show what choosing it does; one stop, the arrows choose
pub(crate) fn cards(
    id: String,
    options: &'static Choices,
    chosen: &str,
    settings: &Settings,
    roles: &Palette,
    preview: impl Fn(&'static str) -> Box<dyn Widget>,
    choose: impl Fn(&'static str) + Clone + 'static,
) -> Box<dyn Widget> {
    let width = preview_width(content(), options.names.len());
    let figures = options
        .names
        .iter()
        .map(|&option| {
            let here = option == chosen;
            let key = format!("{id} {option}");
            let hovered = motion::hover(&key, settings.is_hovered(&key));
            let choose = choose.clone();
            let caption = Text::new(humanize(options, option))
                .size(theme::text::LABEL)
                .weight(if here { 700 } else { theme::text::MEDIUM })
                .color(if here { roles.link } else { roles.ink });
            let mut labels = children![caption];
            if here {
                labels.push(Box::new(Icon::Check.on(13.0, roles.link)));
            }
            let diagram = preview(option);
            let width = width.max(fixed(diagram.width()));
            let diagram_height = (fixed(diagram.height()) + 12.0).min(66.0);
            let frame = motion::tactile(
                Rectangle::new()
                    .width(width)
                    .height(diagram_height + 31.0 + 3.0),
                &key,
            )
            .semantics(|| Semantics::new(Role::Tab, option).selected(here))
            .cursor(Cursor::Pointer)
            .on_hover(move |inside| hover(key.clone(), inside))
            .on_click(left(move || choose(option)))
            .child(Column::new(children![
                Rectangle::new()
                    .width(width)
                    .height(diagram_height)
                    .fill(roles.inset)
                    .align_child(Center, Center)
                    .child(diagram),
                Rectangle::new()
                    .width(width)
                    .height(31.0)
                    .fill(theme::mix(roles.paper, roles.inset, hovered))
                    .align_child(Center, Center)
                    .child(Row::new(labels).gap(6.0).align(Center)),
                Rectangle::new()
                    .width(width)
                    .height(if here { 3.0 } else { 1.0 })
                    .fill(if here {
                        roles.cobalt
                    } else {
                        theme::mix(roles.graphite, roles.ink, hovered)
                    }),
            ]));
            Box::new(frame) as Box<dyn Widget>
        })
        .collect();
    let group = flow(figures, content() - 2.0 * HALO, PREVIEW_GAP);

    let at = options
        .names
        .iter()
        .position(|&option| option == chosen)
        .unwrap_or(0);
    let names = options.names;
    let token = ring::register(Stop::new(id).step(move |direction| {
        let next = (at as i32 + direction).clamp(0, names.len() as i32 - 1);

        choose(names[next as usize]);
    }));

    halo(group, token, 0.0, roles)
}

// Cache these static strokes as textures so opening Settings doesn't start the path renderer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Drawing {
    Chevron(Color),
    Spring {
        bounce: Bounce,
        short: bool,
        guide: Color,
        curve: Color,
    },
}

thread_local! {
    static DRAWINGS: RefCell<Vec<(Drawing, Arc<Bitmap>)>> = const { RefCell::new(Vec::new()) };
}

pub(in crate::settings) fn release_drawings() {
    motion::clear();
    DRAWINGS.take();
}

impl Drawing {
    fn size(self) -> (f32, f32) {
        match self {
            Self::Chevron(_) => (14.0, 14.0),
            Self::Spring { short, .. } => (96.0, if short { 30.0 } else { 56.0 }),
        }
    }

    fn bitmap(self) -> Option<Arc<Bitmap>> {
        DRAWINGS.with_borrow_mut(|cache| {
            if let Some((_, bitmap)) = cache.iter().find(|(key, _)| *key == self) {
                return Some(Arc::clone(bitmap));
            }
            let (width, height) = self.size();
            let paths = match self {
                Self::Chevron(ink) => format!(
                    r#"<path d="M2 5L7 10L12 5" stroke="{}" stroke-width="2"/>"#,
                    ink.hex()
                ),
                Self::Spring { bounce, short, guide, curve } => {
                    let pad_y = if short { 4.0 } else { 8.0 };
                    spring_paths(width, height, pad_y, bounce, guide, curve)
                }
            };
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" fill="none">{paths}</svg>"#
            );
            let (w, h, rgba) = draw_svg(svg.as_bytes(), width * 2.0)?;
            let bitmap = Arc::new(Bitmap::from_rgba(w, h, rgba));
            // One palette's chevron and both heights of each spring.
            if cache.len() > 2 * Bounce::NAMES.len() {
                cache.clear();
            }
            cache.push((self, Arc::clone(&bitmap)));
            Some(bitmap)
        })
    }

    pub(super) fn widget(self) -> Rectangle {
        let (width, height) = self.size();
        let rect = Rectangle::new().width(width).height(height);
        match self.bitmap() {
            Some(bitmap) => rect.fill(Image::contain_bitmap(bitmap)),
            None => rect,
        }
    }
}

#[test]
fn closing_settings_releases_drawings_and_allows_rebuilding() {
    let spring = Drawing::Spring {
        bounce: Bounce::Smooth,
        short: false,
        guide: Color::RED,
        curve: Color::BLUE,
    };
    let cached = Arc::downgrade(&spring.bitmap().unwrap());
    assert!(cached.upgrade().is_some());

    crate::settings::release_closed();
    assert!(cached.upgrade().is_none());

    let rebuilt = spring.bitmap().unwrap();
    assert!(Arc::ptr_eq(&rebuilt, &spring.bitmap().unwrap()));
}

#[test]
fn settings_drawings_keep_geometry_and_share_pixels() {
    let chevron = Drawing::Chevron(Color::RED);
    let bitmap = chevron.bitmap().unwrap();
    assert!(Arc::ptr_eq(&bitmap, &chevron.bitmap().unwrap()));
    assert_eq!((bitmap.width(), bitmap.height()), (28, 28));
    let pixel = |x: usize, y: usize| &bitmap.pixels[4 * (28 * y + x)..][..4];
    assert_eq!(pixel(14, 19), &[255, 0, 0, 255]);
    assert_eq!(pixel(14, 10)[3], 0);
    for (short, height) in [(true, 60), (false, 112)] {
        let spring = Drawing::Spring {
            bounce: Bounce::Smooth,
            short,
            guide: Color::RED,
            curve: Color::BLUE,
        }
        .bitmap()
        .unwrap();
        assert_eq!((spring.width(), spring.height()), (192, height));
        assert!(spring.pixels.as_chunks::<4>().0.iter().any(|p| p[0] > 0));
        assert!(spring.pixels.as_chunks::<4>().0.iter().any(|p| p[2] > 0));
    }
}

pub(crate) fn spring_preview(option: &str, roles: &Palette) -> Box<dyn Widget> {
    Box::new(
        Drawing::Spring {
            bounce: Bounce::named(option),
            short: super::short_window(),
            guide: roles.graphite,
            curve: roles.cobalt,
        }
        .widget(),
    )
}

// a spring settling on its target: the curve of its position over time, the target a guide line
fn spring_paths(
    width: f32,
    height: f32,
    pad_y: f32,
    bounce: Bounce,
    guide: Color,
    ink: Color,
) -> String {
    const PAD_X: f32 = 10.0;
    const SPAN: f32 = 1.25;
    const STEPS: usize = 40;

    // the natural frequency, so a spring settles in about 0.6 s
    const OMEGA: f32 = 14.0;
    const SECONDS: f32 = 0.6;

    let zeta = bounce.damping();
    let position = |t: f32| {
        if zeta >= 1.0 {
            1.0 - (-OMEGA * t).exp() * (1.0 + OMEGA * t)
        } else {
            let damped = OMEGA * (1.0 - zeta * zeta).sqrt();

            1.0 - (-zeta * OMEGA * t).exp()
                * ((damped * t).cos() + zeta / (1.0 - zeta * zeta).sqrt() * (damped * t).sin())
        }
    };
    let at = |t: f32, value: f32| {
        (
            PAD_X + t / SECONDS * (width - 2.0 * PAD_X),
            height - pad_y - value / SPAN * (height - 2.0 * pad_y),
        )
    };

    let (x, y) = at(0.0, 0.0);
    let mut curve = format!("M{x} {y}");
    for step in 1..=STEPS {
        let t = SECONDS * step as f32 / STEPS as f32;
        let (x, y) = at(t, position(t));

        write!(curve, "L{x} {y}").unwrap();
    }
    let ((x, y), (end, _)) = (at(0.0, 1.0), at(SECONDS, 1.0));
    format!(
        r#"<path d="M{x} {y}H{end}" stroke="{}"/><path d="{curve}" stroke="{}" stroke-width="2"/>"#,
        guide.hex(),
        ink.hex()
    )
}

// a number: `-`, the number to type over and its unit, `+`, in one outlined capsule; Up and Down step it, and Tab reaches `-` and `+`
pub(crate) fn stepper(
    setting: &'static Setting,
    value: u64,
    steps: Steps,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    const SIDE: f32 = 30.0;
    const NUMBER: f32 = 52.0;

    let key = setting.key;
    let Steps {
        least,
        most,
        step,
        unit,
        expected,
    } = steps;
    let to = move |value: u64| {
        move || {
            let value = value.clamp(least, most);
            change(path(key, None), Some(Value::Integer(value as i64)));
        }
    };
    // a typed number is the user's own, so one outside the range is refused rather than quietly
    // becoming the nearest end: the config registry refuses it with the same words
    let typed = move |text: String| match text.trim().parse::<u64>() {
        Ok(value) if (least..=most).contains(&value) => to(value)(),
        Ok(_) => {
            Settings::write().refused = Some(format!(
                "Not saved: {key}: expected {expected}, from {least} to {most}"
            ));
        }
        Err(_) => {
            Settings::write().refused = Some(format!("Not saved: {key}: expected {expected}"));
        }
    };
    let id = input(setting);
    crate::settings::sync_stepper(id, value);

    let unit = Text::new(unit)
        .size(theme::text::LABEL)
        .color(roles.graphite)
        .weight(theme::text::MEDIUM);
    let middle = NUMBER + 4.0 + fixed(Widget::width(&unit)) + 2.0 * 8.0;
    let inside = FIELD - 2.0;

    let side = |node: &'static str, sign: &str, value: u64| {
        let side_id = format!("stepper {id} {node}");
        let btn = Rectangle::new()
            .width(SIDE)
            .height(inside)
            .semantics(|| Semantics::new(Role::Button, node))
            .align_child(Center, Center)
            .child(
                Text::new(sign)
                    .size(theme::text::BODY)
                    .color(roles.ink)
                    .weight(theme::text::SEMIBOLD),
            );

        // Tab reaches it and Enter or Space steps it, as a click does
        button(btn, side_id, to(value), None, settings, roles)
    };
    let divider = || Rectangle::new().width(1.0).height(inside).fill(roles.rule);

    let fraction = value.saturating_sub(least) as f32 / most.saturating_sub(least).max(1) as f32;
    let level = motion::value(id, fraction.min(1.0));
    let less = side("less", "\u{2212}", value.saturating_sub(step));
    let token = ring::register(
        Stop::new(format!("field {id}"))
            .input(id)
            .step(move |direction| {
                // Up raises the number, as the arrows of a number field do
                if direction < 0 {
                    to(value + step)();
                } else {
                    to(value.saturating_sub(step))();
                }
            }),
    );

    outlined(
        Rectangle::new()
            .width(2.0 * SIDE + middle + 2.0 + 2.0)
            .height(FIELD)
            .fill(roles.paper)
            .align_child(Center, Center)
            .child(
                Row::new(children![
                    less,
                    divider(),
                    Stack::new(children![
                        Rectangle::new()
                            .width(middle)
                            .height(inside)
                            .padding(sides(8.0))
                            .align_child(Start, Center)
                            .child(
                                Row::new(children![
                                    TextInput::new(id)
                                        .width(NUMBER)
                                        .size(theme::text::LABEL)
                                        .color(roles.ink)
                                        .on_submit(typed),
                                    unit,
                                ])
                                .gap(4.0)
                                .align(Center),
                            ),
                        Rectangle::new()
                            .width((middle - 16.0) * level)
                            .height(2.0)
                            .translate(8.0, inside - 4.0)
                            .fill(roles.cobalt),
                    ]),
                    divider(),
                    side("more", "+", value + step),
                ])
                .align(Center),
            ),
        token,
        Some(roles.graphite),
        roles,
    )
}

// a text field beside its label, saved by Enter, an empty one handing the key back
pub(crate) fn field_with_hint(
    id: &'static str,
    placeholder: &str,
    roles: &Palette,
    submit: impl Fn(String) + 'static,
) -> Column {
    const WIDE: f32 = 260.0;

    Column::new(children![
        text_field(id, WIDE, placeholder, roles, submit),
        Text::new("Enter saves; empty resets")
            .size(theme::text::LABEL_SMALL)
            .color(roles.graphite)
            .weight(theme::text::MEDIUM),
    ])
    .width(WIDE)
    .gap(scaled(4.0))
}

// a square button with a sign
pub(crate) fn text_button(
    id: String,
    node: &'static str,
    label: &str,
    settings: &Settings,
    roles: &Palette,
    press: impl Fn() + 'static,
) -> Box<dyn Widget> {
    button(
        Rectangle::new()
            .width(
                (fixed(Widget::width(
                    &Text::new(label)
                        .size(theme::text::BODY)
                        .weight(theme::text::SEMIBOLD),
                )) + 16.0)
                    .max(30.0),
            )
            .height(30.0)
            .semantics(|| Semantics::new(Role::Button, node))
            .align_child(Center, Center)
            .child(
                Text::new(label)
                    .size(theme::text::BODY)
                    .color(roles.ink)
                    .weight(theme::text::SEMIBOLD),
            ),
        id,
        press,
        Some(roles.graphite),
        settings,
        roles,
    )
}

pub(crate) fn icon_button(
    id: String,
    node: &'static str,
    icon: Icon,
    settings: &Settings,
    roles: &Palette,
    press: impl Fn() + 'static,
) -> Box<dyn Widget> {
    button(
        Rectangle::new()
            .width(28.0)
            .height(28.0)
            .semantics(|| Semantics::new(Role::Button, node))
            .align_child(Center, Center)
            .child(icon.on(14.0, roles.graphite)),
        id,
        press,
        None,
        settings,
        roles,
    )
}

// a word in the primary color that acts when pressed
pub(crate) fn link(
    id: String,
    node: &'static str,
    label: &str,
    settings: &Settings,
    roles: &Palette,
    press: impl Fn() + 'static,
) -> Box<dyn Widget> {
    let text = Text::new(label)
        .size(theme::text::LABEL_SMALL)
        .color(roles.link)
        .weight(theme::text::SEMIBOLD);
    let width = fixed(Widget::width(&text)) + 8.0;

    button(
        Rectangle::new()
            .width(width)
            .height(24.0)
            .semantics(|| {
                let semantics = Semantics::new(Role::Button, node);
                if node == "reset"
                    && let Some(key) = id.strip_prefix("reset ")
                    && (key.starts_with("modules.") || setting(key).is_some())
                {
                    semantics.label(&id)
                } else {
                    semantics
                }
            })
            .align_child(Center, Center)
            .child(text),
        id,
        press,
        None,
        settings,
        roles,
    )
}

// The runtime halves placeholder opacity. Paint hints at the same contrast as help text.
pub(crate) fn input_hint(
    input: TextInput,
    id: &'static str,
    hint: &str,
    size: f32,
    roles: &Palette,
) -> Stack {
    let mut layers: Vec<Box<dyn Widget>> = Vec::new();
    if TextInput::text(id).is_empty() && !TextInput::is_focused(id) {
        layers.push(Box::new(
            Text::new(hint).size(size).color(roles.graphite).elide(),
        ));
    }
    layers.push(Box::new(input));
    Stack::new(layers).width(Parent)
}

// a text input, saved by Enter
pub(crate) fn text_field(
    id: &'static str,
    width: f32,
    placeholder: &str,
    roles: &Palette,
    submit: impl Fn(String) + 'static,
) -> Box<dyn Widget> {
    input_field(
        TextInput::new(id).on_submit(submit),
        id,
        width,
        placeholder,
        roles,
    )
}

pub(super) fn input_field(
    input: TextInput,
    id: &'static str,
    width: f32,
    placeholder: &str,
    roles: &Palette,
) -> Box<dyn Widget> {
    let token = ring::register(Stop::new(format!("field {id}")).input(id));

    outlined(
        Rectangle::new()
            .width(width)
            .height(FIELD)
            .fill(roles.paper)
            .padding(sides(10.0))
            .align_child(Start, Center)
            .child(input_hint(
                input
                    .width(Parent)
                    .size(theme::text::LABEL)
                    .color(roles.ink),
                id,
                placeholder,
                theme::text::LABEL,
                roles,
            )),
        token,
        Some(roles.graphite),
        roles,
    )
}

pub(super) fn focus_color(token: u64, roles: &Palette) -> Color {
    theme::mix(roles.link, roles.cobalt, motion::focus(token))
}

/*
 * a control with an edge of its own, which the ring takes the place of: 2 px in the ring's color
 * where `resting` is a 1 px edge, or none. Moved into view when the ring arrives
 */
pub(crate) fn outlined(
    control: Rectangle,
    ring: Option<u64>,
    resting: Option<Color>,
    roles: &Palette,
) -> Box<dyn Widget> {
    match (ring, resting) {
        (Some(token), _) => Box::new(Reveal::new(
            control.border(RING, focus_color(token, roles)),
            token,
        )),
        (None, Some(edge)) => Box::new(control.border(1.0, edge)),
        (None, None) => Box::new(control),
    }
}

/*
 * a control whose own color is its edge, with a gap and a ring around it while the ring is on it.
 * The gap is always there, so the ring arriving moves nothing
 */
pub(crate) fn halo(
    control: impl Widget + 'static,
    ring: Option<u64>,
    corner: f32,
    roles: &Palette,
) -> Box<dyn Widget> {
    let (width, height) = (fixed(control.width()), fixed(control.height()));
    let around = Rectangle::new()
        .width(width + 2.0 * HALO)
        .height(height + 2.0 * HALO)
        .radius(if corner > 0.0 { corner + HALO } else { 0.0 })
        .padding(HALO)
        .child(control);

    match ring {
        Some(token) => Box::new(Reveal::new(
            around.border(RING, focus_color(token, roles)),
            token,
        )),
        None => Box::new(around),
    }
}

// a pressable of its own edge or none, that Enter and Space press as well
pub(crate) fn button(
    control: Rectangle,
    id: impl Into<String>,
    press: impl Fn() + 'static,
    resting: Option<Color>,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    button_styled(control, id, press, resting, true, settings, roles)
}

pub(crate) fn button_styled(
    control: Rectangle,
    id: impl Into<String>,
    press: impl Fn() + 'static,
    resting: Option<Color>,
    wash: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let id = id.into();
    let hover_id = id.clone();
    let control = if wash {
        interactive(control, &id, settings, roles)
    } else {
        motion::tactile(control, &id)
    };
    let press: Rc<dyn Fn()> = Rc::new(press);
    let click = press.clone();
    let token = ring::register(Stop::new(id).press(move || press()));

    let control = control
        .cursor(Cursor::Pointer)
        .on_hover(move |inside| hover(hover_id.clone(), inside))
        .on_click(left(move || click()));

    outlined(control, token, resting, roles)
}

// a word pressed as a whole, filled when it is the one to take; dimmed and unreachable when not
pub(crate) fn pill(
    node: &'static str,
    word: &str,
    primary: bool,
    enabled: bool,
    settings: &Settings,
    roles: &Palette,
    press: fn(),
) -> Box<dyn Widget> {
    let id = format!("pill {node}");
    let hovered = if enabled {
        motion::hover(&id, settings.is_hovered(&id))
    } else {
        0.0
    };
    let text = Text::new(word)
        .size(theme::text::LABEL)
        .color(if primary { roles.paper } else { roles.ink })
        .weight(theme::text::SEMIBOLD);
    let control = Rectangle::new()
        .width((fixed(Widget::width(&text)) + 28.0).max(72.0))
        .height(FIELD)
        .semantics(move || Semantics::new(Role::Button, node).disabled(!enabled))
        .align_child(Center, Center)
        .child(text);

    let control = if primary {
        control.fill(theme::mix(roles.ink, roles.link, hovered))
    } else {
        control.fill(theme::mix(roles.paper, roles.inset, hovered))
    };
    let control = if enabled {
        control
    } else {
        control.opacity(theme::DISABLED)
    };

    if !enabled {
        return Box::new(control);
    }

    button_styled(
        control,
        id,
        press,
        (!primary).then_some(roles.ink),
        false,
        settings,
        roles,
    )
}

// a pressable that is its own edge, in a halo
pub(crate) fn pressed(
    control: Rectangle,
    id: String,
    press: impl Fn() + 'static,
    corner: f32,
    roles: &Palette,
) -> Box<dyn Widget> {
    let control = motion::tactile(control, &id);
    let hover_id = id.clone();
    let press: Rc<dyn Fn()> = Rc::new(press);
    let click = press.clone();
    let token = ring::register(Stop::new(id).press(move || press()));

    halo(
        control
            .cursor(Cursor::Pointer)
            .on_hover(move |inside| hover(hover_id.clone(), inside))
            .on_click(left(move || click())),
        token,
        corner,
        roles,
    )
}

pub(crate) fn restart(roles: &Palette) -> Text {
    Text::new("Restart to apply")
        .size(theme::text::LABEL_SMALL)
        .color(roles.link)
        .weight(theme::text::SEMIBOLD)
}

// the line a setting shows under its name, saying when it takes a restart
pub(crate) fn help(setting: &Setting) -> String {
    let mut help = capitalized(setting.tail.hint.unwrap_or(setting.help));
    if setting.tail.restart {
        help.push_str(". Takes a restart");
    }

    help
}

// an option as the window names it: the schema's label, else its name with dashes as spaces
pub(crate) fn humanize(options: &Choices, option: &str) -> String {
    options
        .label(option)
        .map_or_else(|| humanized(option), str::to_owned)
}

// a name with dashes as spaces, as a sentence
pub(crate) fn humanized(name: &str) -> String {
    capitalized(&name.replace('-', " "))
}

pub(crate) fn capitalized(text: &str) -> String {
    let mut letters = text.chars();

    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

pub(crate) fn setting(key: &str) -> Option<&'static Setting> {
    owner(key)?
        .settings
        .iter()
        .find(|setting| setting.key == key)
}

// the Module owning a key
pub(crate) fn owner(key: &str) -> Option<&'static Module> {
    modules::ALL
        .iter()
        .find(|module| module.settings.iter().any(|setting| setting.key == key))
}

pub(crate) fn hairline(width: impl Into<Size>, roles: &Palette) -> Rectangle {
    Rectangle::new().width(width).height(1.0).fill(roles.rule)
}

pub(crate) fn space(height: f32) -> Rectangle {
    Rectangle::new().width(1.0).height(height)
}

// text wrapped to `width`, as tall as its lines
pub(crate) fn wrapped(text: Text, width: f32) -> Rectangle {
    let text = text.wrap_anywhere();
    let height = text.height_in(width);

    Rectangle::new().width(width).height(height).child(text)
}

pub(crate) fn left(press: impl Fn() + 'static) -> impl Fn(Button) + 'static {
    move |button| {
        if button == Button::Left {
            press();
        }
    }
}

pub(crate) fn strings(list: &[String]) -> Value {
    Value::Array(list.iter().cloned().map(Value::String).collect())
}

pub(crate) fn sides(inset: f32) -> Padding {
    Padding {
        top: 0.0,
        right: inset,
        bottom: 0.0,
        left: inset,
    }
}

pub(crate) fn fixed(size: Size) -> f32 {
    match size {
        Size::Fixed(pixels) => pixels,
        Size::Parent => 0.0,
    }
}
