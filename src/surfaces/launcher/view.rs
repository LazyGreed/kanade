//! Widget tree rendering for the Launcher Surface: search header, result list, and action panel.

use std::time::Instant;

use kanade_runtime::MutexExt;
use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, End, Image, Padding, Parent, Rectangle, Row, Scroll, Size,
    SpaceBetween, Stack, Start, Text, TextLine, Widget, children,
};

use crate::config;
use crate::icon::Icon;
use crate::island::service::IslandService;
use crate::sources::apps::Apps;
use crate::theme::space::{INSET, TARGET};
use crate::theme::{self, ThemeRoles, radius};
use crate::{modules, view};

use super::super::store;
use super::super::visit::Visited;
use super::actions::{self, Offer, Panel};
use super::choose;
use super::commands::Rec;
use super::input::{act_on, activate, showing, wheel, wheel_panel};
use super::layout::{
    CARET, DIVIDER, DOT_PITCH, DOT_RADIUS, FIELD, FIELD_INSET, GAP, HEADER, HINT_SPACE, ICON,
    ICON_GAP, KEYCAP, Layout, Line, NOTE, OFFER, QUERY, QUERY_START, ROW, ROW_GAP, ROW_INSET,
    STATE, room, width,
};
use super::local;
use super::provider::{Answer, Fit, Mark};
use super::rank::{Found, found_with_layout};
use super::state::{DISPLAYED, Highlight, Search};
use super::web;

// the view's own read of the visit and the recording, so this never reads IslandService again
pub fn surface(monitor: &str, visit: u64, recording: Rec) -> Rectangle {
    let roles = theme::island();
    let apps = Apps::read();
    let search = Search::read().of(visit);
    let (found, layout) =
        found_with_layout(visit, apps.list(), &search.query, recording, apps.found());
    let search = search.follow_selection(&found, &layout);
    let choosing = choose::of(visit);

    let query = search.query.trim();
    let commands_mode = query.starts_with('?');

    let list: Box<dyn Widget> = if let Some(panel) = &search.panel {
        Box::new(panel_view(monitor, &search, panel, &roles))
    } else if !found.is_empty() {
        Box::new(list(monitor, &found, &layout, &search, &roles))
    } else if choosing.is_some() {
        Box::new(state(
            "No matching choices",
            &format!("Nothing found for \u{201c}{query}\u{201d}"),
            &roles,
        ))
    } else if let Some(scope) = local::Scope::parse(query) {
        Box::new(state(scope.empty(), "", &roles))
    } else if commands_mode && !config::get().launcher_commands {
        Box::new(state("Commands disabled", "", &roles))
    } else if !apps.found() && !commands_mode {
        // read once the Module starts, so only a Launcher opened at once waits
        Box::new(state("Finding apps", "", &roles))
    } else if let Some((title, detail)) = web::refused(query, web::openable) {
        // nothing answers it and the browser cannot be opened, so the row says why rather than
        // offering a search that would do nothing
        Box::new(state(title, &detail, &roles))
    } else {
        Box::new(state(
            if commands_mode {
                "No matching commands"
            } else {
                "No matching results"
            },
            &format!("Nothing found for \u{201c}{query}\u{201d}"),
            &roles,
        ))
    };

    *DISPLAYED.locked() = Highlight::shown(&search, &found);
    let hint = if search.panel.is_some() {
        Some("Esc")
    } else if !found.is_empty() {
        Some("^K")
    } else {
        None
    };

    let divider = Rectangle::new()
        .width(width())
        .height(DIVIDER)
        .fill(theme::faded(roles.outline, 0.30));

    let shape = view::largest();

    Rectangle::new()
        .width(shape.width)
        .height(shape.height)
        .padding(INSET)
        .align_child(Start, Start)
        .child(
            Column::new(vec![
                Box::new(view::rise(
                    0,
                    field(
                        monitor,
                        &search,
                        choosing
                            .as_ref()
                            .map(|(prompt, _)| prompt.as_deref().unwrap_or("Search choices")),
                        hint,
                        &roles,
                    ),
                )) as Box<dyn Widget>,
                Box::new(divider),
                Box::new(view::rise(1, list)),
            ])
            .width(width())
            .gap(GAP),
        )
}

/*
 * macOS Spotlight search header: crisp magnifying icon, prominent query text with accent caret,
 * and a quiet right-aligned shortcut keycap (`^K` / `Esc`)
 */
fn field(
    monitor: &str,
    search: &Search,
    choice_prompt: Option<&str>,
    hint: Option<&'static str>,
    roles: &ThemeRoles,
) -> Rectangle {
    let query = search.query.as_str();
    let visit = search.visit;
    let monitor = monitor.to_owned();
    let right_reserve = if hint.is_some() { HINT_SPACE } else { 0.0 };
    let room = (width() - 2.0 * FIELD_INSET - TARGET - ICON_GAP - CARET - right_reserve).max(40.0);

    let line = TextLine::weighted(query, QUERY, theme::text::MEDIUM);
    let caret = line.caret(search.caret);
    let scroll = search
        .query_scroll
        .clamp((caret - room).max(0.0), caret)
        .min((line.width() - room).max(0.0));
    let caret_widget = Rectangle::new()
        .width(CARET)
        .height(QUERY + 4.0)
        .radius(radius::HAIRLINE)
        .fill(roles.primary);

    let palette = choice_prompt.is_none().then(palette_hint);
    // A dmenu prompt comes from the client and must stay out of the public label.
    let label = palette.as_deref().unwrap_or("Search choices");
    let placeholder = choice_prompt.unwrap_or(label);
    let typed: Box<dyn Widget> = if query.is_empty() {
        Box::new(
            Row::new(children![
                caret_widget,
                // a dmenu's prompt may be wider than the field
                Rectangle::new()
                    .width(room)
                    .height(QUERY + 4.0)
                    .align_child(Start, Center)
                    .child(
                        Text::new(placeholder)
                            .size(QUERY)
                            .color(roles.faded_secondary(crate::pane::body_fill(), 0.85))
                            .weight(theme::text::MEDIUM)
                            .elide(),
                    ),
            ])
            .align(Center),
        )
    } else {
        let height = QUERY + 4.0;
        let mut layers: Vec<Box<dyn Widget>> = Vec::new();
        if let Some(range) = search.selection() {
            for (left, right) in line.selection(range.start, range.end) {
                layers.push(Box::new(
                    Rectangle::new()
                        .width(right - left)
                        .height(height)
                        .translate(left - scroll, 0.0)
                        .fill(theme::faded(roles.primary, 0.30)),
                ));
            }
        }
        layers.push(Box::new(
            Rectangle::new()
                .width(line.width())
                .height(height)
                .translate(-scroll, 0.0)
                .align_child(Start, Center)
                .child(
                    Text::new(query)
                        .size(QUERY)
                        .color(roles.on_surface)
                        .weight(theme::text::MEDIUM),
                ),
        ));
        layers.push(Box::new(caret_widget.translate(caret - scroll, 0.0)));
        Box::new(
            Rectangle::new()
                .width(room + CARET)
                .height(height)
                .clip()
                .child(Stack::new(layers).width(room + CARET).height(height)),
        )
    };

    let lead = Row::new(vec![
        Box::new(
            Rectangle::new()
                .width(TARGET)
                .height(TARGET)
                .align_child(Center, Center)
                .child(Icon::Search.on(20.0, theme::faded(roles.on_surface_variant, 0.9))),
        ) as Box<dyn Widget>,
        typed,
    ])
    .gap(ICON_GAP)
    .align(Center);

    let mut bar_items: Vec<Box<dyn Widget>> = Vec::with_capacity(2);
    bar_items.push(Box::new(lead));
    if let Some(label) = hint {
        bar_items.push(Box::new(keycap(label, roles, false)));
    }

    Rectangle::new()
        .width(width())
        .height(FIELD)
        .padding(Padding {
            top: 0.0,
            right: FIELD_INSET,
            bottom: 0.0,
            left: FIELD_INSET,
        })
        .align_child(Start, Center)
        .semantics(|| {
            Semantics::new(Role::TextInput, "search")
                .label(label)
                .text(query)
                .focused(true)
        })
        .cursor(Cursor::Text)
        .on_drag(move |point| {
            if !showing(&monitor, visit) {
                return;
            }
            let mut search = Search::read().of(visit);
            let at = line.hit(point.x - QUERY_START + scroll);
            if search.query.is_char_boundary(at) {
                search.drag_query(at, scroll);
                store(search);
                IslandService::write().attend(&monitor, Instant::now());
            }
        })
        .on_drag_end(move |_| {
            let mut search = Search::read().clone();
            if search.visit == visit && search.dragging {
                search.dragging = false;
                if search.anchor == Some(search.caret) {
                    search.anchor = None;
                }
                store(search);
            }
        })
        .child(
            Row::new(bar_items)
                .width(Parent)
                .justify(SpaceBetween)
                .align(Center),
        )
}

fn palette_hint() -> String {
    let mut hint = String::from("Ctrl+S cycles scopes · apps: · = math · units:");
    if modules::on("windows") {
        hint.push_str(" · windows:");
    }
    if modules::on("files-surface") {
        hint.push_str(" · files:");
    }
    if modules::on("settings") {
        hint.push_str(" · settings:");
    }
    let config = config::get();
    if config.launcher_commands || config.launcher_actions {
        hint.push_str(" · actions:");
    }
    if config.launcher_commands {
        hint.push_str(" · ? commands");
    }
    if modules::on("clipboard-surface") {
        hint.push_str(" · clip: history");
    }
    hint
}

// quiet macOS-style keyboard shortcut keycap pill (`↵`, `^K`, `Esc`, `^1`..`^9`)
fn keycap(label: &str, roles: &ThemeRoles, highlighted: bool) -> Rectangle {
    let (bg, fg) = if highlighted {
        (theme::faded(roles.on_surface, 0.14), roles.on_surface)
    } else {
        (
            theme::faded(roles.surface_container, 0.85),
            theme::faded(roles.on_surface_variant, 0.78),
        )
    };

    let width = (label.chars().count() as f32 * theme::text::LABEL_SMALL * 0.68 + 14.0)
        .ceil()
        .max(22.0);
    Rectangle::new()
        .width(width)
        .height(22.0)
        .radius(theme::panel_radius(radius::ART_COMPACT))
        .fill(bg)
        .padding(Padding {
            top: 0.0,
            right: 7.0,
            bottom: 0.0,
            left: 7.0,
        })
        .align_child(Center, Center)
        .child(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .color(fg)
                .weight(theme::text::SEMIBOLD),
        )
}

// what it means, in the middle of where the rows go
fn state(title: &str, detail: &str, roles: &ThemeRoles) -> Rectangle {
    let mut lines = children![
        Icon::Search.on(28.0, theme::faded(roles.on_surface_variant, 0.7)),
        Text::new(title)
            .size(theme::text::BODY)
            .color(roles.on_surface)
            .weight(theme::text::SEMIBOLD),
    ];

    if !detail.is_empty() {
        let text = Text::new(detail)
            .size(theme::text::LABEL_SMALL)
            .color(roles.on_surface_variant)
            .weight(theme::text::MEDIUM);

        // centred while it fits, elided only when a long query does not, since elided text fills
        // its width
        lines.push(Box::new(match text.width() {
            Size::Fixed(natural) if natural <= width() => text,
            _ => text.elide(),
        }));
    }

    Rectangle::new()
        .width(width())
        .height(STATE.min(room()))
        .align_child(Center, Center)
        .child(Column::new(lines).gap(6.0).align(Center))
}

/*
 * the actions of the answer the Launcher selected, in the list's place: a row for each, the accent
 * pill on the one Enter presses, scrolled by the wheel and pressed by a click, and under them why
 * a pin the settings file refused was not kept
 */
fn panel_view(monitor: &str, search: &Search, panel: &Panel, roles: &ThemeRoles) -> Stack {
    let end = search.panel_offset + search.panel_room();
    let step = OFFER + ROW_GAP;
    let first = (search.panel_offset / step).floor().max(0.0) as usize;

    let mut shown: Vec<Box<dyn Widget>> = Vec::with_capacity(8);
    for (offset, offer) in panel.offers.get(first..).unwrap_or(&[]).iter().enumerate() {
        let at = first + offset;
        let top = at as f32 * step;
        if top >= end {
            break;
        }
        if top + OFFER > search.panel_offset {
            let chosen = at == search.chosen;
            shown.push(Box::new(
                offer_row(monitor, search, at, offer, chosen, roles)
                    .translate(0.0, top - search.panel_offset),
            ));
        }
    }

    let viewport = Rectangle::new()
        .width(width())
        .height(search.panel_listed())
        .clip()
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::Menu, "actions"))
        .on_scroll(|Scroll { y, .. }| wheel_panel(y))
        .child(
            Stack::new(shown)
                .width(width())
                .height(search.panel_listed()),
        );

    let mut layers = children![viewport];

    let most = search.panel_most();

    if most > 0.0 {
        let length = (search.panel_room() * search.panel_room() / search.offers()).max(TARGET);
        let at = (search.panel_room() - length) * search.panel_offset / most;

        layers.push(Box::new(
            Rectangle::new()
                .width(3.0)
                .height(length)
                .radius(radius::HAIRLINE)
                .fill(theme::faded(roles.on_surface_variant, 0.35))
                .translate(width() + 7.0, at),
        ));
    }

    if let Some(note) = &search.note {
        layers.push(Box::new(
            Rectangle::new()
                .width(width())
                .height(NOTE)
                .align_child(Start, Center)
                .translate(0.0, search.panel_listed() + ROW_GAP)
                .child(
                    Text::new(note)
                        .size(theme::text::LABEL_SMALL)
                        .color(theme::signals().critical)
                        .weight(theme::text::MEDIUM)
                        .elide(),
                ),
        ));
    }

    Stack::new(layers)
        .width(width())
        .height(search.panel_listed() + search.note_room())
}

/*
 * one row of the actions: its name, what it acts on under it, and a subtle frosted selection pill
 * on the one Enter presses. A row that cannot act is dimmed and takes no press, its second line saying why
 */
fn offer_row(
    monitor: &str,
    search: &Search,
    index: usize,
    offer: &Offer,
    chosen: bool,
    roles: &ThemeRoles,
) -> Rectangle {
    let active_highlight = chosen && offer.act.is_some();

    let mut lines = children![
        Text::new(&offer.label)
            .size(theme::text::BODY)
            .color(roles.on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide()
    ];

    if !offer.detail.is_empty() {
        lines.push(Box::new(
            Text::new(&offer.detail)
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface_variant)
                .weight(theme::text::MEDIUM)
                .elide(),
        ));
    }

    let mut content: Vec<Box<dyn Widget>> = Vec::with_capacity(2);
    content.push(Box::new(Column::new(lines).width(Parent).gap(1.0)));

    if active_highlight {
        content.push(Box::new(keycap("\u{21b5}", roles, true)));
    } else if offer.act.is_some()
        && let Some(shortcut) = actions::shortcut(index)
    {
        content.push(Box::new(keycap(shortcut, roles, false)));
    }

    let row = Rectangle::new()
        .width(width())
        .height(OFFER)
        .radius(theme::panel_radius(radius::ROW))
        .padding(Padding {
            top: 0.0,
            right: ROW_INSET + 2.0,
            bottom: 0.0,
            left: ROW_INSET + ICON_GAP,
        })
        .align_child(Start, Center)
        .child(Row::new(content).width(Parent).gap(ICON_GAP).align(Center));

    let row = if active_highlight {
        row.fill(roles.surface_container_high)
    } else if chosen {
        row.fill(roles.surface_container)
    } else {
        row
    };

    if offer.act.is_none() {
        return row.opacity(theme::DISABLED);
    }

    let monitor = monitor.to_owned();
    let visit = search.visit;
    let generation = search.panel_generation;

    row.identity(("launcher-action", &offer.label))
        .cursor(Cursor::Pointer)
        .semantics(|| {
            Semantics::new(Role::MenuItem, "action")
                .label(offer.label.as_str())
                .selected(chosen)
        })
        .on_click(super::super::on_left(move || {
            act_on(&monitor, visit, generation, index);
        }))
}

/*
 * the rows scrolled `offset` down, clipped to the list; a thumb in the inset says where while they
 * do not all fit. Binary-searches the sorted layout so only visible rows are visited per frame.
 */
fn list(
    monitor: &str,
    found: &Found,
    layout: &Layout,
    search: &Search,
    roles: &ThemeRoles,
) -> Stack {
    let view_room = room();
    let most = layout.most();
    let visual = super::super::smooth_scroll::visual(
        "launcher::list",
        search.offset,
        most,
        kanade_runtime::clock::now(),
    );
    let end = visual + view_room;
    let first = layout
        .rows
        .partition_point(|(_, top, height)| top + height <= visual);

    let shown: Vec<Box<dyn Widget>> = layout.rows[first..]
        .iter()
        .take_while(|(_, top, _)| *top < end)
        .map(|(line, top, height)| {
            let at = top - visual;
            let shown = super::super::edge_fade(*top, *height, visual, view_room);

            match line {
                Line::Heading(title) => {
                    Box::new(heading(title, roles).opacity(shown).translate(0.0, at))
                        as Box<dyn Widget>
                }
                Line::Answer(index) => {
                    let answer = &found.answers[*index];
                    let selected = *index == search.selected;
                    let failed = search.failed(&answer.action);

                    Box::new(
                        row(
                            monitor,
                            search.visit,
                            &search.query,
                            answer,
                            selected,
                            failed.as_deref(),
                            roles,
                        )
                        .opacity(shown)
                        .translate(0.0, at),
                    ) as Box<dyn Widget>
                }
            }
        })
        .collect();

    let viewport = Rectangle::new()
        .width(width())
        .height(layout.listed())
        .clip()
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::List, "results"))
        .on_scroll(|Scroll { y, .. }| wheel(y))
        .child(Stack::new(shown).width(width()).height(layout.listed()));

    let mut layers = children![viewport];

    if most > 0.0 {
        let length = (view_room * view_room / layout.content).max(TARGET);
        let at = (view_room - length) * visual / most;

        layers.push(Box::new(
            Rectangle::new()
                .width(3.0)
                .height(length)
                .radius(radius::HAIRLINE)
                .fill(theme::faded(roles.on_surface_variant, 0.35))
                .translate(width() + 7.0, at),
        ));
    }

    Stack::new(layers).width(width()).height(layout.listed())
}

// subtle uppercase macOS Spotlight section header, zero-allocation for known section names
fn heading(title: &str, roles: &ThemeRoles) -> Rectangle {
    let label = match title {
        "Recents" => "RECENTS",
        "Quicklinks" => "QUICKLINKS",
        "Shortcuts" => "SHORTCUTS",
        "Commands" => "COMMANDS",
        "Windows" => "WINDOWS",
        "Apps" => "APPS",
        other => other,
    };

    Rectangle::new()
        .width(width())
        .height(HEADER)
        .padding(Padding {
            top: 0.0,
            right: ROW_INSET,
            bottom: 2.0,
            left: ROW_INSET,
        })
        .align_child(Start, End)
        .child(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .color(theme::faded(roles.on_surface_variant, 0.78))
                .weight(theme::text::SEMIBOLD),
        )
}

/*
 * the answer's mark, title and subtitle (or failure notice); the selected row wears a subtle
 * frosted selection pill with crisp foreground contrast and a quiet return (`↵`) keycap hint
 */
fn row(
    monitor: &str,
    visit: u64,
    query: &str,
    answer: &Answer,
    selected: bool,
    failed: Option<&str>,
    roles: &ThemeRoles,
) -> Rectangle {
    let detail_color = if failed.is_some() {
        theme::signals().critical
    } else if selected {
        theme::faded(roles.on_surface, 0.78)
    } else {
        roles.on_surface_variant
    };

    let mut lines = children![title(answer, selected, roles)];

    let suggested;
    let detail = if let Some(failure) = failed {
        failure
    } else if answer.fit == Fit::Typo {
        if answer.detail.is_empty() {
            "Close match"
        } else {
            suggested = format!("Close match · {}", answer.detail);
            &suggested
        }
    } else {
        &answer.detail
    };

    if !detail.is_empty() {
        lines.push(Box::new(
            Text::new(detail)
                .size(theme::text::LABEL_SMALL)
                .color(detail_color)
                .weight(theme::text::MEDIUM)
                .elide(),
        ));
    }

    let mut row_items: Vec<Box<dyn Widget>> = Vec::with_capacity(if selected { 3 } else { 2 });
    row_items.push(mark(&answer.mark, selected, roles));
    row_items.push(Box::new(Column::new(lines).width(Parent).gap(1.0)));
    if selected {
        let label = if answer.action.needs_review() {
            "Review"
        } else {
            "\u{21b5}"
        };
        row_items.push(Box::new(keycap(label, roles, true)));
    }

    let row = Rectangle::new()
        .width(width())
        .height(ROW)
        .radius(theme::panel_radius(radius::ROW))
        .padding(Padding {
            top: 0.0,
            right: ROW_INSET + 2.0,
            bottom: 0.0,
            left: ROW_INSET,
        })
        .align_child(Start, Center)
        .cursor(Cursor::Pointer)
        .child(
            Row::new(row_items)
                .width(Parent)
                .gap(ICON_GAP)
                .align(Center),
        );

    let row = if selected {
        row.fill(roles.surface_container_high)
    } else {
        row
    };

    let monitor = monitor.to_owned();
    let clicked = answer.clone();
    let query = query.to_owned();

    row.identity(&answer.action)
        .semantics(|| {
            Semantics::new(Role::Item, "result")
                .content(answer.title.as_str())
                .selected(selected)
        })
        .on_click(super::super::on_left(move || {
            activate(&monitor, visit, &clicked, &query);
        }))
}

/*
 * the answer's title: a value the dot matrix can read out, like a calculator's, as dots, while they
 * fit the room past the mark and the return keycap; else its text, elided. A glyph the matrix has
 * not got keeps the text, so nothing is cut
 */
fn title(answer: &Answer, selected: bool, roles: &ThemeRoles) -> Box<dyn Widget> {
    let hint = if selected { KEYCAP + ICON_GAP } else { 0.0 };
    let room = width() - 2.0 * ROW_INSET - 2.0 - ICON - 2.0 * ICON_GAP - hint;

    if answer.mark == Mark::Dots
        && let Some(dots) =
            theme::dots::text(&answer.title, DOT_PITCH, DOT_RADIUS, roles.on_surface)
        && matches!(dots.width(), Size::Fixed(wide) if wide <= room)
    {
        return Box::new(dots);
    }

    Box::new(
        Text::new(&answer.title)
            .size(theme::text::BODY)
            .color(roles.on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide(),
    )
}

/*
 * an app's icon, a wallpaper, a letter or sign on the quiet tile, or an emoji; nothing while an
 * image decodes, so no row shifts
 */
fn mark(mark: &Mark, selected: bool, roles: &ThemeRoles) -> Box<dyn Widget> {
    // decoded at twice its size, crisp at scale 2
    let pixels = (ICON * 2.0) as u32;

    match mark {
        Mark::Picture(path) => Box::new(
            Rectangle::new()
                .width(ICON)
                .height(ICON)
                .radius(radius::ICON)
                .clip()
                .fill(Image::contain(path).thumbnail(pixels, pixels)),
        ),
        Mark::Tile(sign) => Box::new(view::tile(None, sign, ICON, radius::ICON, roles)),
        // the title carries the dot matrix; its tile keeps the sign it reads out
        Mark::Dots => Box::new(view::tile(None, "=", ICON, radius::ICON, roles)),
        // on the plate a letter gets, so every mark without a picture shares one shape
        Mark::Icon(icon) => {
            let plate = if selected {
                theme::faded(roles.on_surface, 0.12)
            } else {
                roles.surface_container_high
            };

            Box::new(
                Rectangle::new()
                    .width(ICON)
                    .height(ICON)
                    .radius(radius::ICON)
                    .fill(plate)
                    .align_child(Center, Center)
                    .child(icon.on(ICON * 0.6, roles.on_surface)),
            )
        }
    }
}
