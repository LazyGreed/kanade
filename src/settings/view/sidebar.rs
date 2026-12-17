use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::OnceLock;

use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Padding, Parent, Rectangle, Reveal, Row, ScrollArea, Start, Text,
    TextInput, Widget, children,
};

use crate::icon::Icon;
use crate::settings::layout::{Page, pages_for, visible_pages};
use crate::settings::ring::{self, Stop};
use crate::settings::{SEARCH, Settings, hover, search, turn_to, turn_to_setting};
use crate::theme::{self, Palette};

use super::{FIELD, fixed, left, outlined, scroll_id, sides};

const COMPACT_BREAKPOINT: f32 = 820.0;
const RAIL: f32 = 134.0;
const MIN_SIDEBAR: f32 = 260.0;
const MAX_SIDEBAR: f32 = 316.0;
const SIDE_INSET: f32 = 14.0;
const NAV_INSET: f32 = 10.0;
const GLYPH: f32 = 18.0;
const GAP: f32 = 12.0;
const ROW_HEIGHT: f32 = 44.0;

pub(crate) fn is_compact() -> bool {
    let (width, _) = kanade_runtime::window_size();
    width > 0.0 && width < COMPACT_BREAKPOINT
}

pub(crate) fn sidebar_width() -> f32 {
    let width = kanade_runtime::window_size().0;
    if is_compact() {
        RAIL
    } else {
        let width = if width > 0.0 { width } else { super::WIDTH };
        expanded_sidebar().min(width - (super::MIN_WIDTH - RAIL))
    }
}

fn side_pad() -> f32 {
    if is_compact() { 6.0 } else { SIDE_INSET }
}

fn nav_width() -> f32 {
    sidebar_width() - 2.0 * side_pad()
}

fn expanded_sidebar() -> f32 {
    // The runtime loads the shell font at startup. Keep the width stable across page changes.
    static WIDTH: OnceLock<f32> = OnceLock::new();
    *WIDTH.get_or_init(|| {
        expanded_width(|title, weight| fixed(Widget::width(&nav_label(title, weight))))
    })
}

fn nav_label(title: &str, weight: u16) -> Text {
    Text::new(title)
        .size(theme::text::BODY_LARGE)
        .weight(weight)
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

// Key repeats can arrive before the next draw registers a fresh focus ring.
fn navigate(direction: i32) {
    let visible = visible_pages(crate::sources::compositor::active());
    let (current, searching) = {
        let settings = Settings::read();
        (settings.page, settings.searching())
    };
    let at = visible
        .iter()
        .position(|page| page.name == current)
        .unwrap_or(0);
    let next = (at as i32 + direction).clamp(0, visible.len() as i32 - 1);
    let name = visible[next as usize].name;
    if direction == 0 || name != current || searching {
        turn_to(name);
    }
}

// the brand, the search field, then the pages under their groups' headings, scrolled in a short window
pub(crate) fn sidebar(settings: &Settings, roles: &Palette) -> Rectangle {
    let search = search_field(settings, roles);

    // the pages are one stop: Up and Down turn to the one before or after
    let visible = pages_for(crate::sources::compositor::active());
    let pages = ring::register(Stop::new("pages").press(|| navigate(0)).step(navigate));

    let mut items: Vec<Box<dyn Widget>> = Vec::new();
    let mut group = "";
    for page in visible {
        let mut entry: Vec<Box<dyn Widget>> = Vec::new();
        if page.group != group {
            if !group.is_empty() {
                items.push(Box::new(super::space(12.0)));
            }
            group = page.group;
            entry.push(Box::new(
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
        entry.push(nav(page, settings, pages, roles));
        // Reveal the group heading with its first page, but outline only the page itself.
        let entry = Column::new(entry).width(nav_width());
        if page.name == settings.page {
            let token = reveal_token(settings.page_visit, pages, kanade_runtime::window_size());
            items.push(Box::new(Reveal::new(entry, token)));
        } else {
            items.push(Box::new(entry));
        }
    }

    let side_pad = side_pad();
    let list = Column::new(items).width(nav_width());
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
        .width(sidebar_width())
        .height(Parent)
        .fill(roles.inset)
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
                    .smooth_duration(super::scroll_duration())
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
        return Box::new(
            Text::new("Settings")
                .size(18.0)
                .weight(700)
                .color(roles.ink),
        );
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
        .width(nav_width())
        .height(ROW_HEIGHT)
        .fill(if settings.is_hovered("search") {
            theme::mix(roles.paper, roles.inset, 0.6)
        } else {
            roles.paper
        })
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .on_hover(|inside| hover("search", inside))
        .semantics(|| Semantics::new(Role::Button, "Search").label("Find a setting"))
        .on_click(left(ring::focus_search))
        .child(
            Row::new(children![
                Icon::Search.on(16.0, roles.ink),
                Text::new("Search")
                    .size(theme::text::LABEL)
                    .color(roles.ink)
            ])
            .gap(8.0)
            .align(Center),
        );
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
    let selected = super::transitions::selection(name, here);
    let hovered = settings.is_hovered(name);
    let compact = is_compact();
    let ink = if here || hovered {
        roles.ink
    } else {
        roles.graphite
    };
    let weight = if here {
        theme::text::SEMIBOLD
    } else {
        theme::text::MEDIUM
    };
    let label = if compact {
        Text::new(page.title)
            .size(theme::text::LABEL)
            .weight(weight)
    } else {
        nav_label(page.title, weight)
    };
    let inset = if compact { 6.0 } else { NAV_INSET };
    let width = nav_width() - 2.0 * inset - if compact { 0.0 } else { GLYPH + GAP };
    let label = label.color(ink).wrap_anywhere();
    let text_height = label_height(name, weight, width, || label.height_in(width));
    let height = ROW_HEIGHT.max(text_height + 12.0);
    let label = Rectangle::new()
        .width(width)
        .height(text_height)
        .child(label);
    let background = theme::mix(
        roles.inset,
        roles.paper,
        if hovered { 1.0 } else { selected },
    );
    let mut children = children![
        Rectangle::new().width(3.0).height(height).fill(theme::mix(
            background,
            roles.cobalt,
            selected
        )),
        Rectangle::new().width(inset - 3.0).height(1.0),
    ];
    if !compact {
        children.push(Box::new(
            page.icon.on(GLYPH, theme::mix(ink, roles.cobalt, selected)),
        ));
        children.push(Box::new(Rectangle::new().width(GAP).height(1.0)));
    }
    children.push(Box::new(label));
    let row = Rectangle::new()
        .width(nav_width())
        .height(height)
        .fill(background)
        .cursor(Cursor::Pointer)
        .on_hover(move |inside| hover(name, inside))
        .semantics(|| {
            Semantics::new(Role::Tab, name)
                .label(page.title)
                .selected(here)
                .focused(shown && ring.is_some())
        })
        .on_click(left(move || {
            leave_search();
            turn_to_setting(name, "pages")
        }))
        .child(Row::new(children).width(Parent).align(Center));
    Box::new(match ring.filter(|_| shown) {
        Some(token) => row.border(super::RING, super::focus_color(token, roles)),
        None => row,
    })
}

// The shell font is fixed at startup. Keep just the last wrap width per page and weight.
fn label_height(name: &'static str, weight: u16, width: f32, measure: impl FnOnce() -> f32) -> f32 {
    type Measurements = HashMap<(&'static str, u16), (f32, f32)>;
    thread_local! {
        static HEIGHTS: RefCell<Measurements> = RefCell::default();
    }
    HEIGHTS.with_borrow_mut(|heights| {
        if let Some(&(previous, height)) = heights.get(&(name, weight))
            && previous == width
        {
            return height;
        }
        let height = measure();
        heights.insert((name, weight), (width, height));
        height
    })
}

// Arrow keys change pages without re-entering the focus stop. Reveal once per visit,
// focus arrival or resize, leaving manual scrolling alone between those events.
fn reveal_token(visit: u64, focus: Option<u64>, size: (f32, f32)) -> u64 {
    type Destination = (u64, Option<u64>, (f32, f32));
    thread_local! {
        static LAST: Cell<Destination> = const { Cell::new((0, None, (0.0, 0.0))) };
        static TOKEN: Cell<u64> = const { Cell::new(0) };
    }
    let next = (visit, focus, size);
    if LAST.replace(next) != next {
        TOKEN.set(TOKEN.get().wrapping_add(1));
    }
    TOKEN.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_arrows_use_the_latest_page_and_stop_at_the_edge() {
        use kanade_runtime::Key;
        let original = Settings::read().page;
        Settings::write().page = "automation";
        ring::begin();
        ring::set_at("pages");
        sidebar(
            &Settings::read(),
            &Palette::for_tone(crate::look::Tone::Dark),
        );
        ring::key(Key::Down);
        ring::key(Key::Down);
        assert_eq!(Settings::read().page, "shell");
        assert!(ring::is_at("pages"));
        Settings::write().page = "appearance";
        let visit = Settings::read().page_visit;
        ring::key(Key::Up);
        assert_eq!(Settings::read().page_visit, visit);
        assert_eq!(Settings::read().page, "appearance");
        Settings::write().page = original;
        ring::reset();
    }

    #[test]
    fn switching_pages_reuses_wrap_height_until_width_or_weight_changes() {
        assert_eq!(label_height("example", 500, 120.0, || 36.0), 36.0);
        assert_eq!(label_height("example", 600, 120.0, || 40.0), 40.0);
        assert_eq!(
            label_height("example", 500, 120.0, || panic!("remeasured")),
            36.0
        );
        assert_eq!(label_height("example", 500, 220.0, || 18.0), 18.0);
    }

    #[test]
    fn direct_open_and_arrow_steps_reveal_once_per_visit() {
        let size = (920.0, 420.0);
        let direct = reveal_token(1, None, size);
        assert_eq!(direct, reveal_token(1, None, size));
        assert_ne!(direct, reveal_token(2, None, size));
        let focused = reveal_token(2, Some(3), size);
        let down = reveal_token(3, Some(3), size);
        assert_ne!(focused, down);
        assert_eq!(down, reveal_token(3, Some(3), size));
        assert_ne!(down, reveal_token(3, Some(3), (680.0, 420.0)));
    }

    #[test]
    fn expanded_sidebar_reserves_padding_for_both_label_weights() {
        for wider in [theme::text::MEDIUM, theme::text::SEMIBOLD] {
            let width = expanded_width(|title, weight| {
                if title == "Notifications & privacy" && weight == wider {
                    199.4
                } else {
                    150.0
                }
            });
            assert_eq!(width, 278.0);
        }
        assert_eq!(expanded_width(|_, _| 120.0), MIN_SIDEBAR);
        assert_eq!(expanded_width(|_, _| 400.0), MAX_SIDEBAR);
    }
}
