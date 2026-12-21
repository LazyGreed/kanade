//! What the Controls Surface's listing sub-surfaces, Wi-Fi, Bluetooth and Audio, share: a header
//! with a back chevron, a title and a radio's switch, then rows that scroll under it, or what it
//! means while there are none.

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Padding, Parent, Rectangle, Row, Scroll, SpaceBetween, Stack, Start,
    Text, Widget, children,
};

use super::WIDTH;
use super::focus::{Act, At};
use crate::icon::Icon;
use crate::island::geometry;
use crate::sources::system::Radio;
use crate::surfaces::Outline;
use crate::theme::space::{INSET, TARGET};
use crate::theme::{self, DISABLED, radius};

pub const HEADER: f32 = TARGET;
pub const GAP: f32 = 14.0;

// where the rows go
pub const LIST: f32 = geometry::CONTROLS.height - 2.0 * INSET - HEADER - GAP;

pub const ROW_INSET: f32 = 12.0;

// five rows with two lines of room each, the listings of Wi-Fi, Bluetooth, Audio and the Tray
pub const ROOMY: Rows = {
    const GAP: f32 = 6.0;

    Rows {
        row: (LIST - 4.0 * GAP) / 5.0,
        gap: GAP,
        width: WIDTH,
    }
};

// a menu's entries, one line each, close as a menu's are
pub const COMPACT: Rows = Rows {
    row: 34.0,
    gap: 2.0,
    width: WIDTH,
};

pub const ICON: f32 = 20.0;
pub const ICON_GAP: f32 = 12.0;

// circular tinted icon badge for drawer rows (accent-filled when active, muted glass when off)
pub const BADGE: f32 = 28.0;

// the radio's switch in the header
const TOGGLE: f32 = 40.0;
const TOGGLE_KNOB: f32 = 18.0;
const TOGGLE_INSET: f32 = (TARGET - TOGGLE_KNOB) / 2.0;
const HALO: f32 = 4.0;

const PILL: f32 = 32.0;
const PILL_PADDING: f32 = 8.0;

// pixels per wheel line
const WHEEL: f32 = 40.0;

// how tall a row is, how far apart they stand and how wide the list is, in a list `LIST` tall
#[derive(Debug, Clone, Copy)]
pub struct Rows {
    pub row: f32,
    pub gap: f32,
    pub width: f32,
}

impl Rows {
    // the same rows in a list `width` wide, for a Surface narrower than Controls
    pub const fn within(self, width: f32) -> Self {
        Self { width, ..self }
    }

    // how far `count` rows can scroll: none while they fit
    pub fn most(self, count: usize) -> f32 {
        (self.content(count) - LIST).max(0.0)
    }

    /*
     * how tall a list Surface of `count` rows under a header asks the body to be, a state for none;
     * the island caps it at the Controls' height
     */
    pub fn asks(self, count: usize) -> f32 {
        let rows = if count == 0 {
            LIST
        } else {
            self.content(count)
        };

        2.0 * INSET + HEADER + GAP + rows
    }

    fn content(self, count: usize) -> f32 {
        count as f32 * self.row + count.saturating_sub(1) as f32 * self.gap
    }

    fn top(self, row: usize) -> f32 {
        row as f32 * (self.row + self.gap)
    }

    // the least scroll from `offset` that shows `row` of `count` whole
    pub fn reveal(self, offset: f32, row: usize, count: usize) -> f32 {
        let top = self.top(row);

        offset
            .clamp(0.0, self.most(count))
            .min(top)
            .max(top + self.row - LIST)
    }

    /*
     * where `count` rows show from: `offset`, moved just enough to show the `ringed` one whole,
     * which moves in the order as rows come, go and change while the ring stays on it
     */
    pub fn scrolled(self, offset: f32, count: usize, ringed: Option<usize>) -> f32 {
        match ringed {
            Some(row) if row < count => self.reveal(offset, row, count),
            _ => offset.clamp(0.0, self.most(count)),
        }
    }

    // the rows any part of shows at `offset`, as a range, so only these are built
    fn shown(self, offset: f32, count: usize) -> (usize, usize) {
        let step = self.row + self.gap;
        let first = (offset / step).floor() as usize;
        let end = ((offset + LIST) / step).ceil() as usize;

        (first.min(count), end.min(count))
    }

    /*
     * `count` rows scrolled `offset` down, clipped to the list, each built by `row` only while it
     * shows; a thumb in the inset says where while they do not all fit. The wheel scrolls them
     */
    pub fn list(self, count: usize, offset: f32, row: impl Fn(usize) -> Box<dyn Widget>) -> Stack {
        self.scrolling(count, offset, super::scroll, row)
    }

    // `list`, the wheel scrolling them by `scroll`, in pixels, down further down
    pub fn scrolling(
        self,
        count: usize,
        offset: f32,
        scroll: fn(f32),
        row: impl Fn(usize) -> Box<dyn Widget>,
    ) -> Stack {
        let most = self.most(count);
        let visual = super::super::smooth_scroll::visual(
            "controls::list",
            offset,
            most,
            kanade_runtime::clock::now(),
        );
        let (first, end) = self.shown(visual, count);

        let column = Column::new((first..end).map(row).collect())
            .width(self.width)
            .gap(self.gap);

        let viewport = Rectangle::new()
            .width(self.width)
            .height(LIST)
            .clip()
            .align_child(Start, Start)
            .semantics(|| Semantics::new(Role::List, "list"))
            .on_scroll(move |Scroll { y, .. }| scroll(y * WHEEL))
            .child(
                Rectangle::new()
                    .width(self.width)
                    .height(self.content(end - first))
                    .align_child(Start, Start)
                    .translate(0.0, self.top(first) - visual)
                    .child(column),
            );

        let mut layers = children![viewport];

        if most > 0.0 {
            let length = (LIST * LIST / self.content(count)).max(TARGET);
            let at = (LIST - length) * visual / most;

            layers.push(Box::new(
                Rectangle::new()
                    .width(3.0)
                    .height(length)
                    .radius(radius::HAIRLINE)
                    .fill(theme::island().surface_container_high)
                    .translate(self.width + 7.0, at),
            ));
        }

        Stack::new(layers).width(self.width).height(LIST)
    }

    // a row's shape around `content`, filled while the ring is on it
    pub fn frame(self, content: Row, ring: bool) -> Rectangle {
        let row = Rectangle::new()
            .width(self.width)
            .height(self.row)
            .radius(theme::panel_radius(radius::ROW))
            .continuous()
            .padding(Padding {
                top: 0.0,
                right: ROW_INSET,
                bottom: 0.0,
                left: ROW_INSET,
            })
            .align_child(Start, Center)
            .child(content);

        if ring {
            row.fill(theme::island().surface_container).border_if(true)
        } else {
            row
        }
    }

    // what it means, in the middle of where the rows go
    pub fn state(self, icon: Icon, title: &str, detail: &str) -> Rectangle {
        let mut lines = children![
            icon.on(28.0, theme::island().on_surface_variant),
            Text::new(title)
                .size(theme::text::BODY)
                .color(theme::island().on_surface)
                .weight(theme::text::SEMIBOLD),
        ];

        if !detail.is_empty() {
            lines.push(Box::new(
                Text::new(detail)
                    .size(theme::text::LABEL_SMALL)
                    .color(theme::island().on_surface_variant)
                    .weight(theme::text::MEDIUM),
            ));
        }

        Rectangle::new()
            .width(self.width)
            .height(LIST)
            .align_child(Center, Center)
            .child(Column::new(lines).gap(6.0).align(Center))
    }
}

/*
 * the back chevron, `title` and the radio's switch, if it has one, the ring on the target `ring`
 * is. Its switch presses `At::Radio`, as Enter on it does
 */
pub fn header(title: &str, radio: Option<Radio>, ring: Option<&At>) -> Row {
    let end = radio.map(|radio| {
        let state = match radio {
            Radio::On => "On",
            Radio::Off => "Off",
            Radio::Missing => "Unavailable",
        };
        Row::new(children![
            label(state),
            toggle(radio, ring == Some(&At::Radio))
        ])
        .gap(4.0)
        .align(Center)
    });
    heading(title, ring, end)
}

pub fn heading(title: &str, ring: Option<&At>, end: Option<Row>) -> Row {
    let title = Row::new(children![
        back(ring == Some(&At::Back)),
        Text::new(title)
            .size(theme::text::TITLE)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD),
    ])
    .gap(8.0)
    .align(Center);

    let mut parts = children![title];

    if let Some(end) = end {
        parts.push(Box::new(end));
    }

    Row::new(parts)
        .width(WIDTH)
        .height(HEADER)
        .justify(SpaceBetween)
        .align(Center)
}

// circular tinted icon badge: accent-filled when active, muted translucent glass when off
pub fn badge(icon: Icon, active: bool) -> Rectangle {
    let roles = theme::island();
    let base = Rectangle::new()
        .width(BADGE)
        .height(BADGE)
        .radius(BADGE / 2.0)
        .align_child(Center, Center);

    if active {
        base.fill(roles.primary)
            .child(icon.on(16.0, roles.on_primary))
    } else {
        base.fill(theme::faded(roles.surface_container_high, 0.85))
            .border(1.0, theme::faded(roles.outline, 0.4))
            .child(icon.on(16.0, roles.on_surface_variant))
    }
}

// pressing it goes back a level, as Escape does
pub fn back(ring: bool) -> Rectangle {
    let roles = theme::island();
    let (hovered, held) = super::super::control::state("controls-list-back");
    let button = Rectangle::new()
        .width(TARGET)
        .height(TARGET)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, "back"))
        .on_click(super::super::on_left(|| {
            super::click(Act::Press(At::Back));
        }))
        .child(Icon::Back.on(16.0, roles.on_surface));
    let button = super::super::control::interact(button, "controls-list-back");

    if theme::paper().is_some() {
        super::super::control::chrome(
            button,
            TARGET,
            super::super::control::Tone::Secondary,
            hovered,
            held,
            ring,
        )
    } else {
        let base = theme::faded(roles.surface_container_high, 0.65);
        let fill = if held {
            theme::over(theme::faded(roles.on_surface, 0.14), base)
        } else if hovered {
            theme::over(theme::faded(roles.on_surface, 0.08), base)
        } else {
            base
        };
        let button = button.radius(theme::panel_radius(TARGET / 2.0)).fill(fill);
        if ring {
            button.border_if(true)
        } else {
            button.border(1.0, theme::faded(roles.outline, 0.4))
        }
    }
}

// the radio on or off, faded while missing
fn toggle(radio: Radio, ring: bool) -> Rectangle {
    let (track, knob, at) = if radio == Radio::On {
        (
            theme::island().primary,
            theme::island().on_primary,
            TOGGLE - TARGET,
        )
    } else {
        (
            theme::island().surface_container_high,
            theme::island().on_surface_variant,
            0.0,
        )
    };

    let toggle = Rectangle::new()
        .width(TOGGLE)
        .height(TARGET)
        .radius(TARGET / 2.0)
        .fill(track)
        .padding(TOGGLE_INSET)
        .align_child(Start, Center)
        .child(
            Rectangle::new()
                .width(TOGGLE_KNOB)
                .height(TOGGLE_KNOB)
                .radius(TOGGLE_KNOB / 2.0)
                .fill(knob)
                .translate(at, 0.0),
        );

    // the ring around it, as it would not show on a filled track
    let toggle = Rectangle::new()
        .width(TOGGLE + 2.0 * HALO)
        .height(TARGET + 2.0 * HALO)
        .radius(TARGET / 2.0 + HALO)
        .align_child(Center, Center)
        .border_if(ring)
        .child(toggle);

    if radio == Radio::Missing {
        return toggle.opacity(DISABLED);
    }

    toggle
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Toggle, "radio").checked(radio == Radio::On))
        .on_click(super::super::on_left(|| {
            super::click(Act::Press(At::Radio));
        }))
}

/*
 * one row: `leading`, its name with `status` under it, red when it is an error, then `trailing`,
 * filled while the ring is on it. Pressing it presses `press`, none leaving it no target
 */
pub fn row(
    leading: Box<dyn Widget>,
    name: &str,
    status: Option<(&str, bool)>,
    trailing: Vec<Box<dyn Widget>>,
    ring: bool,
    press: Option<At>,
) -> Rectangle {
    let mut lines = children![
        Text::new(name)
            .size(theme::text::BODY)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide()
    ];

    if let Some((status, error)) = status {
        lines.push(Box::new(
            Text::new(status)
                .size(theme::text::LABEL_SMALL)
                .color(if error {
                    theme::signals().critical
                } else {
                    theme::island().on_surface_variant
                })
                .weight(theme::text::MEDIUM)
                .elide(),
        ));
    }

    let row = ROOMY.frame(
        Row::new(vec![
            leading,
            Box::new(Column::new(lines).width(Parent).gap(1.0)),
            Box::new(Row::new(trailing).gap(ICON_GAP).align(Center)),
        ])
        .width(Parent)
        .gap(ICON_GAP)
        .align(Center),
        ring,
    );

    // the name is a network, a device or a program's: content
    let row = row.semantics(|| Semantics::new(Role::Item, "row").content(name));

    let Some(at) = press else {
        return row;
    };

    row.cursor(Cursor::Pointer)
        .on_click(super::super::on_left(move || {
            super::click(Act::Press(at.clone()));
        }))
}

// a pill's words
pub fn label(text: &str) -> Text {
    Text::new(text)
        .size(theme::text::LABEL_SMALL)
        .color(theme::island().on_surface)
        .weight(theme::text::SEMIBOLD)
}

// outlined, the ring in place of the outline; none to press leaves it faded and not pressable
pub fn pill(
    node: &'static str,
    child: Text,
    width: f32,
    ring: bool,
    act: Option<Act>,
) -> Rectangle {
    let roles = theme::island();
    let (hovered, held) = if act.is_some() {
        super::super::control::state(("controls-list-pill", node))
    } else {
        (false, false)
    };
    let pill = Rectangle::new()
        .width(width)
        .height(PILL)
        .padding(Padding {
            top: 0.0,
            right: PILL_PADDING,
            bottom: 0.0,
            left: PILL_PADDING,
        })
        .align_child(Center, Center)
        .semantics(|| Semantics::new(Role::Button, node).disabled(act.is_none()))
        .child(child);

    let pill = if theme::paper().is_some() {
        super::super::control::chrome(
            pill,
            PILL,
            super::super::control::Tone::Secondary,
            hovered,
            held,
            ring,
        )
    } else {
        let base = theme::faded(roles.surface_container_high, 0.65);
        let fill = if held {
            theme::over(theme::faded(roles.on_surface, 0.14), base)
        } else if hovered {
            theme::over(theme::faded(roles.on_surface, 0.08), base)
        } else {
            base
        };
        let pill = pill.radius(theme::panel_radius(PILL / 2.0)).fill(fill);
        if ring {
            pill.border_if(true)
        } else {
            pill.border(1.0, theme::faded(roles.outline, 0.45))
        }
    };

    match act {
        Some(act) => super::super::control::interact(pill, ("controls-list-pill", node))
            .cursor(Cursor::Pointer)
            .on_click(super::super::on_left(move || {
                super::click(act.clone());
            })),
        None => pill.opacity(DISABLED),
    }
}
