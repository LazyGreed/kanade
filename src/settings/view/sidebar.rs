use std::sync::OnceLock;

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Padding, Parent, Rectangle, Row, ScrollArea, Start, Text, TextInput,
    Widget, children,
};

use crate::icon::Icon;
use crate::settings::layout::{Page, visible_pages};
use crate::settings::ring::{self, Stop};
use crate::settings::{SEARCH, Settings, hover, search, turn_to};
use crate::theme::{self, Palette};

use super::{FIELD, fixed, hairline, hover_wash, left, outlined, scroll_id, sides};

pub(crate) const COMPACT_BREAKPOINT: f32 = 820.0;
pub(crate) const RAIL: f32 = 64.0;
const MIN_SIDEBAR: f32 = 208.0;
const MAX_SIDEBAR: f32 = 274.0;
pub(crate) const SIDE_INSET: f32 = 14.0;
const NAV_INSET: f32 = 8.0;
const GLYPH: f32 = 16.0;
const GAP: f32 = 10.0;
pub(crate) const RAIL_NAV: f32 = 42.0;

pub(crate) fn is_compact() -> bool {
    let (width, _) = kanade_runtime::window_size();
    width > 0.0 && width < COMPACT_BREAKPOINT
}

pub(crate) fn sidebar_width() -> f32 {
    if is_compact() {
        RAIL
    } else {
        expanded_sidebar()
    }
}

fn nav_width() -> f32 {
    expanded_sidebar() - 2.0 * SIDE_INSET
}

fn expanded_sidebar() -> f32 {
    // The runtime loads the shell font at startup. Keep the width stable across page changes.
    static WIDTH: OnceLock<f32> = OnceLock::new();
    *WIDTH.get_or_init(|| {
        expanded_width(|title, weight| fixed(Widget::width(&nav_label(title, weight))))
    })
}

fn nav_label(title: &str, weight: u16) -> Text {
    Text::new(title).size(theme::text::BODY).weight(weight)
}

fn expanded_width(measure: impl Fn(&str, u16) -> f32) -> f32 {
    let widest = super::PAGES
        .iter()
        .map(|page| {
            measure(page.title, theme::text::MEDIUM).max(measure(page.title, theme::text::SEMIBOLD))
        })
        .fold(0.0, f32::max);
    (2.0 * (SIDE_INSET + NAV_INSET) + GLYPH + GAP + widest.ceil()).clamp(MIN_SIDEBAR, MAX_SIDEBAR)
}

// the brand, the search field, then the pages under their groups' headings, scrolled in a short window
pub(crate) fn sidebar(settings: &Settings, roles: &Palette) -> Rectangle {
    let search = search_field(settings, roles);

    // the pages are one stop: Up and Down turn to the one before or after
    let visible = visible_pages(crate::sources::compositor::active());
    let current = visible.clone();
    let adjacent = visible.clone();
    let at = visible
        .iter()
        .position(|page| page.name == settings.page)
        .unwrap_or(0);
    let pages = ring::register(
        Stop::new("pages")
            .press(move || turn_to(current[at].name))
            .step(move |direction| {
                let next = (at as i32 + direction).clamp(0, adjacent.len() as i32 - 1);

                turn_to(adjacent[next as usize].name);
            }),
    );

    let compact = is_compact();
    let mut items: Vec<Box<dyn Widget>> = Vec::new();

    let mut group = "";
    for page in visible {
        if page.group != group {
            let prev = group;
            group = page.group;

            if !prev.is_empty() {
                items.push(Box::new(super::space(6.0)));
                items.push(Box::new(hairline(
                    if compact { RAIL_NAV } else { nav_width() },
                    roles,
                )));
            }
            if !compact {
                items.push(Box::new(
                    Rectangle::new()
                        .width(nav_width())
                        .height(30.0)
                        .padding(sides(NAV_INSET))
                        .align_child(Start, Center)
                        .child(
                            Text::new(group.to_uppercase())
                                .size(theme::text::LABEL_SMALL)
                                .weight(theme::text::SEMIBOLD)
                                .color(roles.graphite),
                        ),
                ));
            }
        }

        items.push(nav(page, settings, pages, roles));
    }

    let (sidebar_w, nav_w, side_pad) = if compact {
        (RAIL, RAIL_NAV, (RAIL - RAIL_NAV) / 2.0)
    } else {
        (expanded_sidebar(), nav_width(), SIDE_INSET)
    };

    let list = Column::new(items).width(nav_w);
    let list_h = fixed(Widget::height(&list));
    let padded_list = Rectangle::new()
        .width(Parent)
        .height(list_h + SIDE_INSET)
        .padding(Padding {
            top: 0.0,
            right: side_pad,
            bottom: SIDE_INSET,
            left: side_pad,
        })
        .align_child(Center, Start)
        .child(list);

    Rectangle::new()
        .width(sidebar_w)
        .height(Parent)
        .fill(roles.paper)
        .padding(Padding {
            top: SIDE_INSET,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        })
        .child(
            Column::new(children![
                brand(roles),
                search,
                ScrollArea::new(scroll_id("pages"), padded_list)
                    .width(Parent)
                    .height(Parent),
            ])
            .width(Parent)
            .height(Parent)
            .align(Center)
            .gap(8.0),
        )
}

fn brand(roles: &Palette) -> Box<dyn Widget> {
    if is_compact() {
        return Box::new(Text::new("K").size(26.0).weight(700).color(roles.ink));
    }
    let name = Text::new("Kanade").size(24.0).weight(700).color(roles.ink);
    let context = Text::new("Settings")
        .size(theme::text::LABEL)
        .color(roles.graphite);
    Box::new(
        Rectangle::new()
            .width(nav_width())
            .height(40.0)
            .align_child(Start, Center)
            .child(Row::new(children![name, context]).gap(10.0).align(Center)),
    )
}

pub(super) fn search_input(width: f32, roles: &Palette) -> Box<dyn Widget> {
    let field = Rectangle::new()
        .width(width)
        .height(FIELD + 2.0)
        .fill(roles.paper)
        .padding(sides(10.0))
        .align_child(Start, Center)
        .cursor(Cursor::Text)
        .on_click(left(ring::focus_search))
        .child(
            Row::new(children![
                Icon::Search.on(15.0, roles.graphite),
                super::input_hint(
                    TextInput::new(SEARCH)
                        .width(Parent)
                        .size(theme::text::BODY)
                        .color(roles.ink)
                        .on_change(search)
                        .on_submit(|_| ring::first_result()),
                    SEARCH,
                    "Search settings",
                    theme::text::BODY,
                    roles
                ),
            ])
            .width(Parent)
            .gap(8.0)
            .align(Center),
        );
    Box::new(if ring::is_at("search") || TextInput::is_focused(SEARCH) {
        field.border(super::RING, roles.cobalt)
    } else {
        field.border(1.0, roles.graphite)
    })
}

fn search_field(settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let token = ring::register(Stop::new("search").input(SEARCH).press(ring::focus_search));
    if !is_compact() {
        return search_input(nav_width(), roles);
    }
    let field = Rectangle::new()
        .width(RAIL_NAV)
        .height(RAIL_NAV)
        .fill(if settings.is_hovered("search") {
            roles.inset
        } else {
            roles.paper
        })
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .on_hover(|inside| hover("search", inside))
        .semantics(|| Semantics::new(Role::Button, "Search").label("Find a setting"))
        .on_click(left(ring::focus_search))
        .child(Icon::Search.on(18.0, roles.ink));
    outlined(field, token, Some(roles.graphite), roles)
}

pub(super) fn leave_search() {
    if ring::is_at("search") {
        ring::reset();
    }
    TextInput::blur_if_focused(SEARCH);
}

fn nav(
    page: &'static Page,
    settings: &Settings,
    ring: Option<u64>,
    roles: &Palette,
) -> Box<dyn Widget> {
    let name = page.name;
    let shown = name == settings.page;
    let here = shown && !settings.searching();
    let hovered = settings.is_hovered(name);
    let compact = is_compact();
    let height = if compact { RAIL_NAV } else { 34.0 };
    let ink = if here || hovered {
        roles.ink
    } else {
        roles.graphite
    };
    let icon = page.icon.on(
        if compact { 18.0 } else { GLYPH },
        if here { roles.cobalt } else { ink },
    );
    let mut children = children![
        Rectangle::new().width(3.0).height(height).fill(if here {
            roles.cobalt
        } else if hovered {
            roles.inset
        } else {
            roles.paper
        }),
        Rectangle::new()
            .width(if compact { 9.0 } else { NAV_INSET - 3.0 })
            .height(1.0),
        icon,
    ];
    if !compact {
        children.push(Box::new(Rectangle::new().width(GAP).height(1.0)));
        children.push(Box::new(
            nav_label(
                page.title,
                if here {
                    theme::text::SEMIBOLD
                } else {
                    theme::text::MEDIUM
                },
            )
            .color(ink)
            .elide(),
        ));
    }
    let row = Rectangle::new()
        .width(if compact { RAIL_NAV } else { nav_width() })
        .height(height)
        .fill(if here || hovered {
            hover_wash(roles)
        } else {
            roles.paper
        })
        .cursor(Cursor::Pointer)
        .on_hover(move |inside| hover(name, inside))
        .semantics(|| {
            Semantics::new(Role::Tab, name)
                .label(page.title)
                .selected(here)
        })
        .on_click(left(move || {
            leave_search();
            turn_to(name)
        }))
        .child(Row::new(children).width(Parent).align(Center));
    outlined(row, ring.filter(|_| shown), None, roles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expanded_sidebar_reserves_padding_for_both_label_weights() {
        for wider in [theme::text::MEDIUM, theme::text::SEMIBOLD] {
            let width = expanded_width(|title, weight| {
                if title == "Notifications & privacy" && weight == wider {
                    179.4
                } else {
                    150.0
                }
            });
            assert_eq!(width, 250.0);
        }
        assert_eq!(expanded_width(|_, _| 120.0), MIN_SIDEBAR);
        assert_eq!(expanded_width(|_, _| 400.0), MAX_SIDEBAR);
    }
}
