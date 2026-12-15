use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Color, Column, Cursor, Parent, Rectangle, Row, SpaceBetween, Start, Text, Widget,
    children,
};

use crate::icon::Icon;
use crate::settings::layout::MODULES;
use crate::settings::ring::{self, Stop};
use crate::settings::{Settings, hover, inspect, niri, umbriel, undo};
use crate::theme::{self, Palette};

use super::{
    FIELD, content, fixed, flow, hover_container, hover_wash, humanized, left, niri_page, outlined,
    outputs_page, pill, setting, sides, umbriel_page,
};

// the footer's status line and ink
pub(crate) fn footer_status(settings: &Settings, roles: &Palette) -> (String, Color) {
    let in_search = settings.searching();
    let on_displays = !in_search && settings.page == outputs_page::PAGE;
    let on_niri = !in_search && settings.page == niri::PAGE;
    let on_umbriel = !in_search && settings.page == umbriel::PAGE;

    let in_trial = settings.outputs.trial.is_some();
    let show_niri_staged = (on_niri || in_search) && settings.niri.has_staged();
    let show_umbriel_staged = (on_umbriel || in_search) && settings.umbriel.has_staged();
    let waiting = settings.pending.len();

    if in_trial {
        outputs_page::status(settings, roles)
            .unwrap_or_else(|| (String::from("Keep display changes?"), roles.cobalt))
    } else if !on_niri
        && !on_umbriel
        && let Some(refused) = &settings.refused
    {
        (refused.clone(), roles.warning)
    } else if show_niri_staged {
        niri_page::status(settings, roles)
    } else if show_umbriel_staged {
        umbriel_page::status(settings, roles)
    } else if on_displays {
        if let Some(status) = outputs_page::status(settings, roles) {
            status
        } else {
            (String::new(), roles.graphite)
        }
    } else if on_niri {
        niri_page::status(settings, roles)
    } else if on_umbriel {
        umbriel_page::status(settings, roles)
    } else if settings.unreadable.is_some()
        || settings.error.is_some()
        || !settings.skipped.is_empty()
    {
        (
            String::from("The config has problems, shown above"),
            roles.warning,
        )
    } else if waiting > 0 {
        let changes = if waiting == 1 { "change" } else { "changes" };

        (format!("{waiting} {changes} pending restart"), roles.cobalt)
    } else if let Some(last) = settings.history.last() {
        let name = last.first().and_then(|saved| setting_name(&saved.path));
        let text = match name {
            Some(name) => format!("Saved automatically: {name}"),
            None => String::from("Saved automatically"),
        };
        (text, roles.graphite)
    } else {
        (String::new(), roles.graphite)
    }
}

pub(super) fn can_undo_settings(settings: &Settings) -> bool {
    !settings.history.is_empty()
        && settings.outputs.trial.is_none()
        && !settings.previewing_theme()
        && if settings.searching() {
            !settings.niri.has_staged() && !settings.umbriel.has_staged()
        } else {
            !matches!(settings.page, niri::PAGE | umbriel::PAGE)
        }
}

// what the footer's actions are: compositor staged actions or undo, restart when pending, and technical details
pub(crate) fn footer_actions(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let in_search = settings.searching();
    let on_displays = !in_search && settings.page == outputs_page::PAGE;
    let on_niri = !in_search && settings.page == niri::PAGE;
    let on_umbriel = !in_search && settings.page == umbriel::PAGE;

    let in_trial = settings.outputs.trial.is_some();
    let show_niri_staged = (on_niri || in_search) && settings.niri.has_staged();
    let show_umbriel_staged = (on_umbriel || in_search) && settings.umbriel.has_staged();
    let waiting = settings.pending.len();

    let mut actions: Vec<Box<dyn Widget>> = Vec::new();

    if in_trial || on_displays {
        actions.extend(outputs_page::actions(settings, roles));
    }

    if show_niri_staged {
        let enabled = !settings.niri.is_saving();

        actions.push(pill(
            "discard",
            "Discard",
            false,
            enabled,
            settings,
            roles,
            niri::discard,
        ));
        actions.push(pill(
            "save",
            "Save",
            true,
            enabled,
            settings,
            roles,
            niri::save,
        ));
    } else if show_umbriel_staged {
        let enabled = !settings.umbriel.is_saving();

        actions.push(pill(
            "discard",
            "Discard",
            false,
            enabled,
            settings,
            roles,
            umbriel::discard,
        ));
        actions.push(pill(
            "save",
            "Save",
            true,
            enabled,
            settings,
            roles,
            umbriel::save,
        ));
    } else if !in_trial {
        let (undoable, undo_fn): (bool, fn()) = if on_niri {
            (settings.niri.undoable, niri::undo)
        } else if on_umbriel {
            (settings.umbriel.undoable, umbriel::undo)
        } else {
            (can_undo_settings(settings), undo)
        };

        if undoable {
            let hovered = settings.is_hovered("undo");
            let shortcut = can_undo_settings(settings);
            let undo_button = Rectangle::new()
                .width(if shortcut { 130.0 } else { 80.0 })
                .height(FIELD)
                .align_child(Center, Center)
                .cursor(Cursor::Pointer)
                .on_hover(move |inside| hover("undo", inside))
                .semantics(|| Semantics::new(Role::Button, "undo"))
                .on_click(left(undo_fn))
                .child(
                    Row::new(children![
                        Icon::Undo.on(13.0, roles.ink),
                        Text::new(if shortcut { "Undo  Ctrl+Z" } else { "Undo" })
                            .size(theme::text::LABEL)
                            .color(roles.ink)
                            .weight(theme::text::SEMIBOLD),
                    ])
                    .gap(6.0)
                    .align(Center),
                );

            let undo_button = if hovered {
                undo_button.fill(hover_wash(roles))
            } else {
                undo_button.fill(roles.paper)
            };

            actions.push(outlined(
                undo_button,
                ring::register(Stop::new("undo").press(undo_fn)),
                Some(roles.graphite),
                roles,
            ));
        }

        if waiting > 0 {
            actions.push(pill(
                "restart",
                "Restart",
                true,
                true,
                settings,
                roles,
                crate::settings::restart,
            ));
        }
    }

    // Show technical details: secondary, out of the header bar; toggles each row's key and help
    let technical_id = "show technical details";
    let technical_hovered = settings.is_hovered(technical_id);
    let technical_ink = if settings.inspect {
        roles.link
    } else {
        roles.ink
    };
    let technical_text = Text::new("Technical details")
        .size(theme::text::LABEL)
        .color(technical_ink)
        .weight(theme::text::SEMIBOLD);
    let technical_width = 13.0 + 6.0 + fixed(Widget::width(&technical_text)) + 16.0;
    let technical_button = Rectangle::new()
        .width(technical_width)
        .height(FIELD)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .on_hover(move |inside| hover(technical_id, inside))
        .semantics(|| Semantics::new(Role::Toggle, technical_id).checked(settings.inspect))
        .on_click(left(inspect))
        .child(
            Row::new(children![
                if settings.inspect {
                    Icon::Check
                } else {
                    Icon::Sliders
                }
                .on(13.0, technical_ink),
                technical_text,
            ])
            .gap(6.0)
            .align(Center),
        );

    let technical_button = if settings.inspect {
        if technical_hovered {
            technical_button.fill(hover_container(roles))
        } else {
            technical_button.fill(roles.inset)
        }
    } else if technical_hovered {
        technical_button.fill(hover_wash(roles))
    } else {
        technical_button.fill(roles.paper)
    };
    actions.push(outlined(
        technical_button,
        ring::register(Stop::new(technical_id).press(inspect)),
        Some(if settings.inspect {
            roles.cobalt
        } else {
            roles.graphite
        }),
        roles,
    ));

    actions
}

// what the files say: a refusal, a problem, a restart waiting, else the last change or where changes go; and Undo
pub(crate) fn footer(settings: &Settings, roles: &Palette) -> Rectangle {
    let (status, ink) = footer_status(settings, roles);
    let width = content();
    let actions = flow(footer_actions(settings, roles), width, 8.0);
    let available = width - fixed(Widget::width(&actions)) - 16.0;
    let status = Text::new(status)
        .size(theme::text::LABEL)
        .color(ink)
        .weight(theme::text::MEDIUM);
    let natural = fixed(Widget::width(&status));
    let line: Box<dyn Widget> = if natural <= available {
        Box::new(
            Row::new(children![status, actions])
                .width(width)
                .justify(SpaceBetween)
                .align(Center),
        )
    } else {
        Box::new(
            Column::new(children![
                super::wrapped(status.max_lines(3), width),
                actions
            ])
            .width(width)
            .gap(8.0),
        )
    };
    Rectangle::new()
        .width(Parent)
        .height(fixed(line.height()) + 20.0)
        .padding(sides(super::column_left()))
        .align_child(Start, Center)
        .child(line)
}

// what a change to the key at `path` is called, or None if the key is unknown
fn setting_name(path: &[String]) -> Option<String> {
    if path.is_empty() {
        return None;
    }

    match path {
        [modules, name] if modules == MODULES => Some(format!("{} module", humanized(name))),
        _ => {
            let key = path.join(".");
            setting(&key)
                .or_else(|| setting(&path[..path.len().saturating_sub(1)].join(".")))
                .map(|setting| setting.label.to_owned())
        }
    }
}
