use std::collections::HashMap;

use crate::sources::notifications::Notifications;
use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Padding, Rectangle, Row, Scroll, Size, SpaceBetween, Stack, Start,
    Text, TextInput, Widget, children,
};

use crate::icon::Icon;
use crate::theme::space::TARGET;
use crate::theme::{self, DISABLED, radius};

use super::super::{RING, on_left, pill_face, store};
use super::card::{self, head, stack};
use super::focus::{Place, Shape, click, content, focus, listed, most, wheel};
use super::model::{CardKey, Entry, Filter, Press};
use super::reply::{Field, typing};
use super::{
    CONTROL_GAP, DND_EXTRA, FOOTER, HEADER, MOON, PILL_PADDING, SEARCH, STATE, TRACK, card_gap,
    control_width, room, width,
};

pub(super) const PRIORITIES: &str = "All priorities";
pub(super) const CRITICAL: &str = "Critical only";
pub(super) const RESET: &str = "Reset filters";
pub(super) const CLEAR: &str = "Clear all";
pub(super) const DND: &str = "Do Not Disturb";

pub(super) struct Controls {
    pub(super) search: f32,
    pub(super) action: f32,
    pub(super) dnd: f32,
}

impl Controls {
    pub(super) fn new(width: f32) -> Self {
        Self::measured(width, |label| match pill_label(label).width() {
            Size::Fixed(natural) => natural,
            _ => width,
        })
    }

    // Keep both right edges aligned and the search field still when filters change.
    pub(super) fn measured(width: f32, measure: impl Fn(&str) -> f32) -> Self {
        let longest = [PRIORITIES, CRITICAL, RESET, CLEAR]
            .into_iter()
            .map(&measure)
            .fold(0.0, f32::max);
        let padding = 2.0 * PILL_PADDING;
        let available = width - CONTROL_GAP;
        let action = (longest.ceil() + padding).max(104.0).min(available * 0.4);
        let search = available - action;
        let dnd = (measure(DND).ceil() + DND_EXTRA + padding).min(search);
        Self {
            search,
            action,
            dnd,
        }
    }
}

pub(super) fn header(
    monitor: &str,
    visit: u64,
    filter: &Filter,
    timeline: bool,
    controls: &Controls,
) -> Row {
    if TextInput::text(SEARCH) != filter.query {
        TextInput::set_text(SEARCH, &filter.query);
    }
    let roles = theme::island();
    let output = monitor.to_owned();
    let submit = monitor.to_owned();
    let available = controls.search - 2.0 * CONTROL_GAP;
    let history_width = controls.action.min(available * 0.36);
    let timeline_width = (controls.action * 0.78).min(available * 0.29);
    let field_width = available - history_width - timeline_width;
    let input = TextInput::new(SEARCH)
        .width((field_width - 42.0).max(1.0))
        .size(theme::text::BODY)
        .color(roles.on_surface)
        .placeholder("Search notifications")
        .on_change(move |query| {
            let mut focus = focus(&output);
            if focus.ring.current(visit) {
                focus.filter.query = query;
                focus.restart(false);
                store(focus);
                typing(&output);
            }
        })
        .on_submit(move |_| {
            let mut focus = focus(&submit);
            if focus.ring.current(visit) {
                TextInput::blur();
                focus.restart(true);
                store(focus);
                typing(&submit);
            }
        });
    let focused = TextInput::is_focused(SEARCH);
    let search = Rectangle::new()
        .width(field_width)
        .height(HEADER)
        .radius(theme::panel_radius(HEADER / 2.0))
        .fill(roles.surface_container)
        .border(
            if focused { RING } else { 1.0 },
            if focused {
                roles.primary
            } else {
                theme::faded(roles.outline, 0.30)
            },
        )
        .cursor(Cursor::Text)
        .on_click(on_left(|| TextInput::focus(SEARCH)))
        .align_child(Center, Center)
        .semantics(|| {
            Semantics::new(Role::TextInput, "search")
                .text(filter.query.as_str())
                .focused(focused)
        })
        .child(
            Row::new(children![
                Icon::Search.on(16.0, roles.on_surface_variant),
                input
            ])
            .gap(6.0)
            .align(Center),
        );
    let critical = pill(
        monitor,
        label_in(
            if filter.critical {
                CRITICAL
            } else {
                PRIORITIES
            },
            controls.action - 2.0 * PILL_PADDING,
        )
        .color(if filter.critical {
            roles.primary
        } else {
            roles.on_surface
        }),
        (controls.action, HEADER),
        false,
        Some(Press::Critical),
    )
    .semantics(|| Semantics::new(Role::Toggle, "critical only").checked(filter.critical));
    let saving = Notifications::read().saving_history();
    let history = pill(
        monitor,
        label_in(
            if saving {
                "Saving titles"
            } else {
                "Save titles"
            },
            history_width - 2.0 * PILL_PADDING,
        )
        .color(if saving {
            roles.primary
        } else {
            roles.on_surface
        }),
        (history_width, HEADER),
        false,
        Some(Press::History),
    )
    .semantics(|| {
        Semantics::new(
            Role::Toggle,
            "save notification titles across restarts (Ctrl+H)",
        )
        .checked(saving)
    });
    let mode = pill(
        monitor,
        label_in(
            if timeline { "Stacks" } else { "Timeline" },
            timeline_width - 2.0 * PILL_PADDING,
        ),
        (timeline_width, HEADER),
        false,
        Some(Press::Timeline),
    )
    .semantics(|| {
        Semantics::new(
            Role::Button,
            if timeline {
                "show app stacks (Ctrl+T)"
            } else {
                "show timeline (Ctrl+T)"
            },
        )
    });
    Row::new(children![search, mode, history, critical])
        .width(width())
        .height(HEADER)
        .gap(CONTROL_GAP)
        .align(Center)
}

// an icon and what it means, in the middle of where the cards go
pub(super) fn state(icon: Rectangle, title: &str, detail: &str) -> Rectangle {
    let mut lines = children![
        icon,
        centered_in(
            Text::new(title)
                .size(theme::text::BODY)
                .color(theme::island().on_surface)
                .weight(theme::text::SEMIBOLD),
            width()
        ),
    ];

    if !detail.is_empty() {
        lines.push(Box::new(centered_in(
            Text::new(detail)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::MEDIUM),
            width(),
        )));
    }

    Rectangle::new()
        .width(width())
        .height(STATE.min(room()))
        .align_child(Center, Center)
        .child(Column::new(lines).gap(6.0).align(Center))
}

/*
 * the cards scrolled `offset` down, clipped to the list, which only reacts where a card shows;
 * a thumb in the inset says where while they do not all fit
 */
pub(super) fn list(
    monitor: &str,
    visit: u64,
    cards: &[Entry],
    shapes: &[Shape],
    ring: Option<Place>,
    offset: f32,
    fields: &HashMap<CardKey, Field>,
) -> Stack {
    let controls = control_width();
    let column = Column::new(
        cards
            .iter()
            .enumerate()
            .map(|(row, card)| {
                let ring = ring
                    .filter(|place| place.row == row)
                    .map(|place| place.column);

                match card {
                    Entry::Live(live) => {
                        let shown = live.clone();
                        let press_monitor = monitor.to_owned();

                        Box::new(super::super::live::card(
                            live,
                            width(),
                            ring,
                            move |index| {
                                let action = &shown.shown.actions[index];

                                click(
                                    &press_monitor,
                                    Press::Live {
                                        id: shown.shown.id.clone(),
                                        serial: shown.shown.serial,
                                        key: action.key.clone(),
                                    },
                                );
                            },
                        ))
                    }
                    Entry::Card(card) => {
                        let body = card::card(
                            monitor,
                            visit,
                            card,
                            ring,
                            fields.get(&card.key()).copied(),
                            controls,
                        );
                        let Some(day) = card.heading else {
                            return Box::new(body) as Box<dyn Widget>;
                        };
                        let label = day.format("%a, %b %-d, %Y").to_string();
                        let heading = Rectangle::new()
                            .width(width())
                            .height(super::DATE_HEIGHT)
                            .align_child(Start, Center)
                            .semantics(|| {
                                Semantics::new(Role::Region, "date").content(label.as_str())
                            })
                            .child(pill_label(&label).color(theme::island().on_surface_variant));
                        Box::new(Column::new(children![heading, body]).width(width()))
                            as Box<dyn Widget>
                    }
                    Entry::Stack(group) => Box::new(stack(monitor, group, ring, controls)),
                    Entry::Head(group) => Box::new(head(monitor, group, ring, controls)),
                }
            })
            .collect(),
    )
    .width(width())
    .gap(card_gap());

    let most = most(shapes);
    let visual = super::super::smooth_scroll::visual(
        "notifications::list",
        offset,
        most,
        kanade_runtime::clock::now(),
    );

    let scrolled = monitor.to_owned();

    let viewport = Rectangle::new()
        .width(width())
        .height(listed(shapes))
        .clip()
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::List, "cards"))
        .on_scroll(move |Scroll { y, .. }| wheel(&scrolled, y))
        .child(
            Rectangle::new()
                .width(width())
                .height(content(shapes))
                .align_child(Start, Start)
                .translate(0.0, -visual)
                .child(column),
        );

    let mut layers = children![viewport];

    if most > 0.0 {
        let length = (room() * room() / content(shapes)).max(TARGET);
        let at = (room() - length) * visual / most;

        layers.push(Box::new(
            Rectangle::new()
                .width(3.0)
                .height(length)
                .radius(radius::HAIRLINE)
                .fill(theme::island().surface_container_high)
                .translate(width() + 7.0, at),
        ));
    }

    Stack::new(layers).width(width()).height(listed(shapes))
}

pub(super) fn pill_label(label: &str) -> Text {
    Text::new(label)
        .size(theme::text::LABEL_SMALL)
        .weight(theme::text::SEMIBOLD)
}

pub(super) fn label_in(label: &str, width: f32) -> Text {
    centered_in(pill_label(label).color(theme::island().on_surface), width)
}

// Elided text fills its width, so keep the natural width while it fits.
pub(super) fn centered_in(text: Text, width: f32) -> Text {
    match text.width() {
        Size::Fixed(natural) if natural <= width => text,
        _ => text.elide(),
    }
}

// Do Not Disturb with a switch that says whether it is on, and Clear all while there is any
pub(super) fn footer(
    monitor: &str,
    dnd: bool,
    any: bool,
    filter: &Filter,
    ring: Option<usize>,
    controls: &Controls,
) -> Row {
    let roles = theme::island();
    let (track, knob, at) = if dnd {
        (roles.primary, roles.on_primary, 14.0)
    } else {
        (roles.surface_container, roles.on_surface_variant, 0.0)
    };
    let switch = Rectangle::new()
        .width(TRACK)
        .height(16.0)
        .radius(8.0)
        .fill(track)
        .border(1.0, if dnd { track } else { knob })
        .padding(3.0)
        .align_child(Start, Center)
        .child(
            Rectangle::new()
                .width(10.0)
                .height(10.0)
                .radius(5.0)
                .fill(knob)
                .translate(at, 0.0),
        );

    let undo = super::undo::latest();
    let undo_width =
        (controls.search - DND_EXTRA - 2.0 * PILL_PADDING - CONTROL_GAP - 1.0).clamp(0.0, 116.0);
    let dnd_width = if undo.is_some() {
        controls.dnd.min(controls.search - undo_width - CONTROL_GAP)
    } else {
        controls.dnd
    };
    let dnd = pill(
        monitor,
        Row::new(children![
            Icon::Moon.draw(MOON),
            label_in(DND, dnd_width - 2.0 * PILL_PADDING - DND_EXTRA),
            switch,
        ])
        .gap(CONTROL_GAP)
        .align(Center),
        (dnd_width, FOOTER),
        ring == Some(0),
        Some(Press::Dnd),
    )
    .semantics(|| Semantics::new(Role::Toggle, "dnd").checked(dnd));

    let filtered = filter.active();
    let clear = pill(
        monitor,
        label_in(
            if filtered { RESET } else { CLEAR },
            controls.action - 2.0 * PILL_PADDING,
        ),
        (controls.action, FOOTER),
        ring == Some(1),
        if filtered {
            Some(Press::Reset)
        } else {
            any.then_some(Press::Clear)
        },
    )
    .semantics(|| {
        Semantics::new(
            Role::Button,
            if filtered { "reset filters" } else { "clear" },
        )
        .disabled(!any && !filtered)
    });

    let mut buttons = children![dnd];
    if let Some(due) = undo {
        buttons.push(Box::new(
            pill(
                monitor,
                label_in("Undo  Ctrl+Z", undo_width - 2.0 * PILL_PADDING).color(roles.primary),
                (undo_width, FOOTER),
                false,
                Some(Press::Undo(due)),
            )
            .identity(due)
            .semantics(|| Semantics::new(Role::Button, "undo dismissal")),
        ));
    }
    buttons.push(Box::new(clear));
    Row::new(buttons)
        .width(width())
        .height(FOOTER)
        .justify(SpaceBetween)
        .align(Center)
}

// outlined, the ring in place of the outline; none to press leaves it faded and not pressable
pub(super) fn pill(
    monitor: &str,
    child: impl Widget + 'static,
    (width, height): (f32, f32),
    ring: bool,
    press: Option<Press>,
) -> Rectangle {
    let roles = theme::island();
    let pill = Rectangle::new()
        .width(width)
        .height(height)
        .radius(theme::panel_radius(height / 2.0))
        .continuous()
        .fill(theme::faded(roles.surface_container_high, 0.72))
        .padding(Padding {
            top: 0.0,
            right: PILL_PADDING,
            bottom: 0.0,
            left: PILL_PADDING,
        })
        .align_child(Center, Center)
        .child(child);

    let pill = pill_face(pill);
    let pill = if ring {
        pill.border(RING, roles.on_surface)
    } else {
        pill.border(1.0, theme::faded(roles.outline, 0.48))
    };

    let monitor = monitor.to_owned();

    match press {
        Some(press) => pill.cursor(Cursor::Pointer).on_click(on_left(move || {
            click(&monitor, press.clone());
        })),
        None => pill.opacity(DISABLED),
    }
}
