use std::sync::OnceLock;

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Image, Padding, Parent, Rectangle, Row, ScrollArea, Stack, Start, Text,
    TextInput, Widget, children,
};

use crate::icon::Icon;
use crate::settings::layout::{Page, visible_pages};
use crate::settings::ring::{self, Stop};
use crate::settings::{SEARCH, Settings, hover, search, turn_to};
use crate::sources::icons;
use crate::theme::{self, ThemeRoles, radius};

use super::{FIELD, backdrop, fixed, hairline, hover_wash, left, outlined, scroll_id, sides};

pub(crate) const COMPACT_BREAKPOINT: f32 = 820.0;
pub(crate) const RAIL: f32 = 64.0;
const MIN_SIDEBAR: f32 = 236.0;
const MAX_SIDEBAR: f32 = 280.0;
pub(crate) const SIDE_INSET: f32 = 12.0;
const NAV_INSET: f32 = 8.0;
const BADGE: f32 = 22.0;
const BADGE_GAP: f32 = 9.0;
pub(crate) const RAIL_NAV: f32 = 42.0;

// macOS System Settings colored squircle icon badge
pub(crate) fn page_badge(page: &'static Page, side: f32, radius: f32, glyph: f32) -> Rectangle {
    Rectangle::new()
        .width(side)
        .height(side)
        .radius(radius)
        .fill(theme::settings_badge(page.name))
        .align_child(Center, Center)
        .child(page.icon.on(glyph, theme::BADGE_INK))
}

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
    Text::new(title).size(theme::text::LABEL).weight(weight)
}

fn expanded_width(measure: impl Fn(&str, u16) -> f32) -> f32 {
    let widest = super::PAGES
        .iter()
        .map(|page| {
            measure(page.title, theme::text::MEDIUM).max(measure(page.title, theme::text::SEMIBOLD))
        })
        .fold(0.0, f32::max);
    (2.0 * (SIDE_INSET + NAV_INSET) + BADGE + BADGE_GAP + widest.ceil())
        .clamp(MIN_SIDEBAR, MAX_SIDEBAR)
}

// the brand, the search field, then the pages under their groups' headings, scrolled in a short window
pub(crate) fn sidebar(settings: &Settings, roles: &ThemeRoles) -> Rectangle {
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

            if compact {
                if !prev.is_empty() {
                    items.push(Box::new(
                        Rectangle::new()
                            .width(RAIL_NAV)
                            .height(9.0)
                            .padding(Padding {
                                top: 4.0,
                                right: 6.0,
                                bottom: 4.0,
                                left: 6.0,
                            })
                            .align_child(Center, Center)
                            .child(hairline(32.0, roles)),
                    ));
                }
            } else {
                if !prev.is_empty() {
                    items.push(Box::new(
                        Rectangle::new()
                            .width(nav_width())
                            .height(11.0)
                            .padding(Padding {
                                top: 6.0,
                                right: 8.0,
                                bottom: 4.0,
                                left: 8.0,
                            })
                            .align_child(Center, Center)
                            .child(hairline(nav_width() - 16.0, roles)),
                    ));
                }
                items.push(Box::new(
                    Rectangle::new()
                        .width(nav_width())
                        .height(22.0)
                        .padding(Padding {
                            top: 2.0,
                            right: 0.0,
                            bottom: 2.0,
                            left: 8.0,
                        })
                        .align_child(Start, Center)
                        .child(
                            Text::new(group)
                                .size(11.0)
                                .color(roles.on_surface_variant)
                                .weight(theme::text::SEMIBOLD),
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

    let list = Column::new(items).width(nav_w).gap(2.0);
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
        .fill(theme::settings_sidebar(roles))
        .padding(Padding {
            top: SIDE_INSET,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        })
        .child(
            Column::new(children![
                search,
                brand(roles),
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

fn brand(roles: &ThemeRoles) -> Box<dyn Widget> {
    const MARK: f32 = 34.0;

    // Kanade's icon, else the gradient and Island mark while it is not installed
    let mark = Rectangle::new().width(MARK).height(MARK).radius(MARK / 2.0);
    let mark = match icons::own_icon() {
        Some(path) => mark.fill(Image::contain(path).thumbnail(MARK as u32 * 2, MARK as u32 * 2)),
        None => mark
            .fill(backdrop())
            .align_child(Center, Center)
            .child(Icon::Island.on(18.0, theme::ON_SCENE)),
    };

    if is_compact() {
        Box::new(
            Rectangle::new()
                .width(RAIL_NAV)
                .height(42.0)
                .align_child(Center, Center)
                .child(mark),
        )
    } else {
        let subtitle = match crate::sources::compositor::active() {
            crate::sources::compositor::Compositor::Umbriel => "Umbriel Shell",
            crate::sources::compositor::Compositor::Niri => "niri Shell",
            crate::sources::compositor::Compositor::None => "Wayland Shell",
        };
        Box::new(
            Rectangle::new()
                .width(nav_width())
                .height(48.0)
                .radius(8.0)
                .padding(sides(6.0))
                .align_child(Start, Center)
                .child(
                    Row::new(children![
                        mark,
                        Column::new(children![
                            Text::new("Kanade")
                                .size(theme::text::BODY)
                                .color(roles.on_surface)
                                .weight(theme::text::SEMIBOLD),
                            Text::new(subtitle)
                                .size(11.0)
                                .color(roles.on_surface_variant)
                                .weight(theme::text::MEDIUM),
                        ])
                        .gap(1.0),
                    ])
                    .gap(10.0)
                    .align(Center),
                ),
        )
    }
}

pub(crate) fn search_field(settings: &Settings, roles: &ThemeRoles) -> Box<dyn Widget> {
    let token = ring::register(Stop::new("search").input(SEARCH).press(ring::focus_search));

    if is_compact() {
        let hovered = settings.is_hovered("search");
        let fill = if hovered {
            hover_wash(roles)
        } else {
            roles.surface
        };

        let btn = Rectangle::new()
            .width(RAIL_NAV)
            .height(RAIL_NAV)
            .radius(radius::ROW)
            .fill(fill)
            .align_child(Center, Center)
            .cursor(Cursor::Pointer)
            .on_hover(|inside| hover("search", inside))
            .semantics(|| Semantics::new(Role::Button, "Search").label("Find a setting"))
            .on_click(left(ring::focus_search))
            .child(
                Stack::new(children![
                    Icon::Search.on(16.0, roles.on_surface_variant),
                    Rectangle::new().width(0.0).height(0.0).child(
                        TextInput::new(SEARCH)
                            .width(0.0)
                            .size(theme::text::LABEL)
                            .color(roles.surface)
                            .on_change(search),
                    ),
                ])
                .width(16.0)
                .height(16.0),
            );

        outlined(btn, token, Some(roles.edge()), roles)
    } else {
        outlined(
            Rectangle::new()
                .width(nav_width())
                .height(FIELD)
                .radius(7.0)
                .fill(theme::settings_card(roles))
                .padding(sides(9.0))
                .align_child(Start, Center)
                .cursor(Cursor::Text)
                .on_click(left(ring::focus_search))
                .child(
                    Row::new(children![
                        Icon::Search.on(13.0, roles.on_surface_variant),
                        TextInput::new(SEARCH)
                            .width(Parent)
                            .size(theme::text::LABEL)
                            .color(roles.on_surface)
                            .placeholder("Search")
                            .on_change(search),
                    ])
                    .width(Parent)
                    .gap(7.0)
                    .align(Center),
                ),
            token,
            Some(theme::settings_card_border(roles)),
            roles,
        )
    }
}

// a page down the side, macOS accent-filled pill while it shows; colored squircle badge on every row
pub(crate) fn nav(
    page: &'static Page,
    settings: &Settings,
    ring: Option<u64>,
    roles: &ThemeRoles,
) -> Box<dyn Widget> {
    let shown = page.name == settings.page;
    let here = shown && settings.query.trim().is_empty();
    let name = page.name;
    let hovered = settings.is_hovered(name);

    let (text_color, weight) = if here {
        (roles.on_primary, theme::text::SEMIBOLD)
    } else {
        (roles.on_surface, theme::text::MEDIUM)
    };

    let (row, child): (Rectangle, Box<dyn Widget>) = if is_compact() {
        let row = Rectangle::new()
            .width(RAIL_NAV)
            .height(RAIL_NAV)
            .radius(8.0)
            .align_child(Center, Center)
            .cursor(Cursor::Pointer)
            .on_hover(move |inside| hover(name, inside))
            .semantics(|| {
                Semantics::new(Role::Tab, name)
                    .label(page.title)
                    .selected(shown)
            })
            .on_click(left(move || turn_to(name)));
        (row, Box::new(page_badge(page, 26.0, 6.0, 14.0)))
    } else {
        let row = Rectangle::new()
            .width(nav_width())
            .height(32.0)
            .radius(7.0)
            .padding(sides(NAV_INSET))
            .align_child(Start, Center)
            .cursor(Cursor::Pointer)
            .on_hover(move |inside| hover(name, inside))
            .semantics(|| {
                Semantics::new(Role::Tab, name)
                    .label(page.title)
                    .selected(shown)
            })
            .on_click(left(move || turn_to(name)));
        (
            row,
            Box::new(
                Row::new(children![
                    page_badge(page, BADGE, 6.0, 13.0),
                    nav_label(page.title, weight).color(text_color).elide(),
                ])
                .width(Parent)
                .gap(BADGE_GAP)
                .align(Center),
            ),
        )
    };

    let mut row = row.child(child);

    if here {
        if hovered {
            row = row.fill(super::hover_primary(roles));
        } else {
            row = row.fill(roles.primary);
        }
    } else if hovered {
        row = row.fill(hover_wash(roles));
    }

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
            assert_eq!(width, 251.0);
        }
        assert_eq!(expanded_width(|_, _| 120.0), MIN_SIDEBAR);
        assert_eq!(expanded_width(|_, _| 400.0), MAX_SIDEBAR);
    }
}
