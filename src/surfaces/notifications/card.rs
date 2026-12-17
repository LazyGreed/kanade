use std::time::SystemTime;

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Padding, Rectangle, Row, Size, SpaceBetween, Stack, Start, Text,
    TextInput, Widget, children,
};

use crate::icon::Icon;
use crate::sources::notifications;
use crate::theme::space::TARGET;
use crate::theme::{self, DISABLED, radius};
use crate::view;

use super::super::{Outline, RING, on_left};
use super::chrome::{label_in, pill};
use super::focus::{Part, click};
use super::model::{Card, Group, Press};
use super::reply::{Field, send, typing};
use super::swipe::swipable;
use super::{
    ACTION_WIDTH, CARD, CARD_INSET, HEAD, PILL_PADDING, SNOOZE_MINUTES, STACK, TILE, TILE_GAP,
    width,
};

// macOS-style relative timestamp for Notification Center cards ("now", "2m", "1h", "1d")
pub(super) fn relative_timestamp(received: SystemTime, now: SystemTime) -> String {
    let secs = now
        .duration_since(received)
        .map_or(0, |elapsed| elapsed.as_secs());

    if secs < 45 {
        String::from("now")
    } else if secs < 3600 {
        format!("{}m", (secs / 60).max(1))
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

// The sender and timestamp, summary and body.
pub(super) fn lines(card: &Card, critical: bool, words_width: f32) -> Vec<Box<dyn Widget>> {
    let roles = theme::island();
    let sender = Text::new(&card.toast.app)
        .size(theme::text::LABEL_SMALL)
        .color(roles.on_surface_variant)
        .weight(theme::text::MEDIUM)
        .elide();

    let mut tags: Vec<Box<dyn Widget>> = Vec::new();

    // said in words before the sender, so it never rests on color alone or elides away
    if critical {
        tags.push(Box::new(
            Text::new("Critical")
                .size(theme::text::LABEL_SMALL)
                .color(theme::signals().critical)
                .weight(theme::text::SEMIBOLD),
        ));
    }

    tags.push(Box::new(sender));

    let from: Box<dyn Widget> = if tags.len() == 1 {
        tags.remove(0)
    } else {
        Box::new(Row::new(tags).gap(6.0).align(Center))
    };

    let header = Row::new(vec![
        from,
        Box::new(
            Text::new(relative_timestamp(card.received, SystemTime::now()))
                .size(theme::text::LABEL_SMALL)
                .color(theme::faded(roles.on_surface_variant, 0.8))
                .weight(theme::text::MEDIUM),
        ),
    ])
    .width(words_width)
    .gap(6.0)
    .justify(SpaceBetween)
    .align(Center);

    let mut lines = vec![
        Box::new(header) as Box<dyn Widget>,
        Box::new(
            Text::new(&card.toast.summary)
                .size(theme::text::BODY)
                .color(roles.on_surface)
                .weight(theme::text::SEMIBOLD)
                .elide(),
        ) as Box<dyn Widget>,
    ];

    if !card.toast.body.is_empty() {
        lines.push(Box::new(
            Text::new(&card.toast.body)
                .size(theme::text::LABEL)
                .color(roles.on_surface_variant)
                .weight(theme::text::MEDIUM)
                .elide(),
        ));
    }

    lines
}

/*
 * the sender's picture, who sent it, the summary and the body, a dismiss in the corner, and the
 * actions under the text. Pressing it opens it. `ring` is the column the ring is on
 */
pub(super) fn card(
    monitor: &str,
    visit: u64,
    card: &Card,
    ring: Option<usize>,
    field: Option<Field>,
    controls: f32,
) -> Rectangle {
    let roles = theme::island();
    let words = width() - 2.0 * CARD_INSET - TILE - 3.0 * TILE_GAP - TARGET - controls;

    // After the actions and optional reply come silence, snooze and dismiss.
    let tail = card.actions.len() + 1 + usize::from(card.reply.is_some());

    let snooze = format!("Snooze {SNOOZE_MINUTES}m");
    let top = Row::new(children![
        swipable(monitor, visit, card, words),
        Column::new(children![
            quiet(
                monitor,
                controls,
                card.press(Part::Silence),
                notifications::silence::covers(&card.toast.app, &card.desktop),
                ring == Some(tail),
            ),
            card_button(
                monitor,
                controls,
                card.press(Part::Snooze),
                "snooze",
                &snooze,
                ring == Some(tail + 1)
            ),
        ])
        .gap(2.0),
        dismiss(monitor, card.press(Part::Dismiss), ring == Some(tail + 2)),
    ])
    .gap(TILE_GAP)
    .align(Start);

    let mut parts = children![top];

    let available = width() - 2.0 * CARD_INSET - TILE - TILE_GAP;
    if let Some(percent) = card.progress {
        parts.push(Box::new(progress(percent, available)));
    }

    if !card.actions.is_empty() {
        parts.push(Box::new(actions(monitor, card, ring, available)));
    }

    if let Some(placeholder) = &card.reply {
        parts.push(Box::new(reply(
            monitor,
            visit,
            card,
            placeholder,
            ring == Some(card.actions.len() + 1),
            words + TARGET,
            field,
        )));
    }

    let press = card.press(Part::Body);
    let monitor = monitor.to_owned();

    let surface = Rectangle::new()
        .width(width())
        .height(card.shape().body_height())
        .radius(theme::panel_radius(radius::CARD))
        .continuous()
        .fill(roles.surface_container)
        .padding(CARD_INSET)
        .align_child(Start, Start)
        .identity((visit, card.key()))
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Item, "card").content(card.toast.summary.as_str()))
        .on_click(on_left(move || {
            click(&monitor, press.clone());
        }))
        .child(Column::new(parts).gap(8.0));

    if ring == Some(0) {
        surface.border_if(true)
    } else {
        surface.border(1.0, theme::faded(roles.outline, 0.45))
    }
}

/*
 * an app's newest notification with a count, and the edge of one or two more behind it. Pressing it
 * opens the stack; its cross dismisses every notification of the app. `ring` is the column the ring
 * is on
 */
pub(super) fn stack(monitor: &str, group: &Group, ring: Option<usize>, controls: f32) -> Stack {
    let roles = theme::island();
    let card = &group.front;
    let words = width() - 2.0 * CARD_INSET - TILE - 3.0 * TILE_GAP - TARGET - controls;

    let top = Row::new(children![
        view::toast_tile(&card.toast, TILE, radius::TILE, &roles),
        Column::new(lines(card, group.critical, words))
            .width(words)
            .gap(1.0),
        Column::new(children![
            quiet(
                monitor,
                controls,
                Press::Silence {
                    app: card.toast.app.clone(),
                    desktop: card.desktop.clone(),
                },
                notifications::silence::covers(&card.toast.app, &card.desktop),
                ring == Some(1),
            ),
            card_button(
                monitor,
                controls,
                Press::SnoozeGroup(group.ids.clone()),
                "snooze-group",
                "Snooze 1h",
                ring == Some(2)
            ),
        ])
        .gap(2.0),
        dismiss(
            monitor,
            Press::DismissAll(group.ids.clone()),
            ring == Some(3)
        ),
    ])
    .gap(TILE_GAP)
    .align(Start);

    let press = Press::Toggle(group.key);
    let clicked = monitor.to_owned();

    let front = Rectangle::new()
        .width(width())
        .height(CARD)
        .radius(theme::panel_radius(radius::CARD))
        .continuous()
        .fill(roles.surface_container)
        .padding(CARD_INSET)
        .align_child(Start, Start)
        .identity(("stack", group.key, &group.ids))
        .cursor(Cursor::Pointer)
        .semantics(|| {
            Semantics::new(Role::Item, "stack")
                .label(format!("Expand {}", group.ids.len()))
                .content(card.toast.app.as_str())
        })
        .on_click(on_left(move || {
            click(&clicked, press.clone());
        }))
        .child(top);

    let front = if ring == Some(0) {
        front.border_if(true)
    } else {
        front.border(1.0, theme::faded(roles.outline, 0.45))
    };

    // the notifications behind, each progressively narrower, lower, and dimmer, farthest first
    let behind = (group.ids.len() - 1).min(2);
    let mut layers: Vec<Box<dyn Widget>> = Vec::new();

    for depth in (1..=behind).rev() {
        let opacity = if depth == 1 { 0.72 } else { 0.48 };
        let depth = depth as f32;

        layers.push(Box::new(
            Rectangle::new()
                .width(width() - 2.0 * STACK * depth)
                .height(CARD)
                .radius(theme::panel_radius(radius::CARD))
                .continuous()
                .fill(roles.surface_container_high)
                .border(1.0, theme::faded(roles.outline, 0.35))
                .opacity(opacity)
                .translate(STACK * depth, STACK * depth / 2.0),
        ));
    }

    layers.push(Box::new(front));

    Stack::new(layers).width(width()).height(CARD + STACK)
}

/*
 * the line over an open stack's notifications: the app and how many, pressed to close the stack,
 * and a cross that dismisses them all. `ring` is the column the ring is on
 */
pub(super) fn head(monitor: &str, group: &Group, ring: Option<usize>, controls: f32) -> Rectangle {
    let less = Text::new(format!("Collapse {}", group.ids.len()))
        .size(theme::text::LABEL_SMALL)
        .color(theme::island().on_surface_variant)
        .weight(theme::text::MEDIUM);

    let less_width = match less.width() {
        Size::Fixed(natural) => natural,
        _ => 70.0,
    };

    let words = width() - 2.0 * CARD_INSET - TARGET - controls - less_width - 3.0 * TILE_GAP - 4.0;

    let label = Text::new(&group.front.toast.app)
        .size(theme::text::LABEL_SMALL)
        .color(theme::island().on_surface)
        .weight(theme::text::SEMIBOLD)
        .elide();

    let roles = theme::island();
    let head = Rectangle::new()
        .width(width())
        .height(HEAD)
        .radius(theme::panel_radius(HEAD / 2.0))
        .continuous()
        .fill(theme::faded(roles.surface_container, 0.82))
        .padding(Padding {
            top: 0.0,
            right: 6.0,
            bottom: 0.0,
            left: CARD_INSET,
        })
        .align_child(Start, Center)
        .identity(("head", group.key, &group.ids))
        .cursor(Cursor::Pointer);

    let head = if ring == Some(0) {
        head.border(RING, roles.on_surface)
    } else {
        head.border(1.0, theme::faded(roles.outline, 0.45))
    };

    let press = Press::Toggle(group.key);
    let clicked = monitor.to_owned();

    head.semantics(|| {
        Semantics::new(Role::Button, "head")
            .label(format!("Collapse {}", group.ids.len()))
            .content(group.front.toast.app.as_str())
    })
    .on_click(on_left(move || {
        click(&clicked, press.clone());
    }))
    .child(
        Row::new(children![
            Column::new(children![label]).width(words),
            less,
            quiet(
                monitor,
                controls,
                Press::Silence {
                    app: group.front.toast.app.clone(),
                    desktop: group.front.desktop.clone(),
                },
                notifications::silence::covers(&group.front.toast.app, &group.front.desktop),
                ring == Some(1),
            ),
            dismiss(
                monitor,
                Press::DismissAll(group.ids.clone()),
                ring == Some(2)
            ),
        ])
        .gap(TILE_GAP)
        .align(Center),
    )
}

fn progress(percent: u8, width: f32) -> Row {
    let roles = theme::island();
    let label = Text::new(format!("{percent}%"))
        .size(theme::text::LABEL_SMALL)
        .weight(theme::text::SEMIBOLD)
        .color(roles.on_surface);
    let label_width = match label.width() {
        Size::Fixed(px) => px,
        _ => 42.0,
    };
    let track = (width - label_width - TILE_GAP).max(0.0);
    Row::new(children![
        Rectangle::new().width(TILE).height(super::PROGRESS_HEIGHT),
        view::bar(track, f32::from(percent) / 100.0, roles.primary),
        label,
    ])
    .height(super::PROGRESS_HEIGHT)
    .gap(TILE_GAP)
    .align(Center)
}

// Action keys are opaque. Only decorate explicit labels and keep the sender's wording.
pub(super) fn transport(label: &str) -> Option<Icon> {
    match label.trim().to_ascii_lowercase().as_str() {
        "previous" | "previous track" => Some(Icon::Previous),
        "play" => Some(Icon::Play),
        "pause" => Some(Icon::Pause),
        "next" | "next track" => Some(Icon::Next),
        _ => None,
    }
}

// a pill per action, as wide as fits, under the text
fn actions(monitor: &str, card: &Card, ring: Option<usize>, width: f32) -> Row {
    let count = card.actions.len() as f32;
    let each = ((width - 6.0 * (count - 1.0)) / count).min(ACTION_WIDTH);

    let pills = card
        .actions
        .iter()
        .enumerate()
        .map(|(index, (_, label))| {
            let press = card.press(Part::Action(index));
            let room = each - 2.0 * PILL_PADDING;
            let mut content: Vec<Box<dyn Widget>> = Vec::new();
            let mut remaining = room;
            if let Some(icon) = transport(label) {
                content.push(Box::new(icon.on(14.0, theme::island().on_surface)));
                remaining -= 18.0;
            }
            let text = label_in(label, remaining.max(0.0));
            if content.is_empty() || matches!(text.width(), Size::Fixed(_)) {
                content.push(Box::new(text));
            }

            Box::new(
                pill(
                    monitor,
                    Row::new(content).gap(4.0).align(Center),
                    (each, TARGET),
                    ring == Some(index + 1),
                    Some(press),
                )
                .semantics(|| Semantics::new(Role::Button, "action").content(label.as_str())),
            ) as Box<dyn Widget>
        })
        .collect();

    // under the text, not the picture
    Row::new(children![
        Rectangle::new().width(TILE).height(TARGET),
        Row::new(pills).gap(6.0),
    ])
    .gap(TILE_GAP)
}

/*
 * the reply field under a card's actions: a click on it, or on the pill around it, gives it the
 * keyboard, and Enter sends. `ring` is whether the keyboard ring is on it; without a field (the
 * pool spent on what shows) the pill says it is there but takes nothing
 */
fn reply(
    monitor: &str,
    visit: u64,
    card: &Card,
    placeholder: &str,
    ring: bool,
    width: f32,
    field: Option<Field>,
) -> Row {
    let roles = theme::island();
    let placeholder = if placeholder.is_empty() {
        "Reply"
    } else {
        placeholder
    };

    let pill = Rectangle::new()
        .width(width)
        .height(TARGET)
        .radius(theme::panel_radius(TARGET / 2.0))
        .fill(theme::faded(roles.surface_container_high, 0.55))
        .padding(Padding {
            top: 0.0,
            right: PILL_PADDING,
            bottom: 0.0,
            left: PILL_PADDING,
        })
        .align_child(Start, Center)
        .cursor(Cursor::Text);

    let pill = match field {
        Some(field) => {
            let output = monitor.to_owned();
            let sent = monitor.to_owned();
            let key = card.key();

            let input = TextInput::new(field.name())
                .width(width - 2.0 * PILL_PADDING - 2.0)
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface)
                .placeholder(placeholder)
                .on_change(move |_| typing(&output))
                .on_submit(move |text| send(&sent, visit, key, field, &text));

            pill.on_click(on_left(move || TextInput::focus(field.name())))
                .child(input)
        }
        None => pill.opacity(DISABLED).child(
            Text::new(placeholder)
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface_variant)
                .weight(theme::text::MEDIUM),
        ),
    };

    let pill = if ring {
        pill.border(RING, roles.on_surface)
    } else {
        pill.border(1.0, theme::faded(roles.outline, 0.30))
    };

    Row::new(children![Rectangle::new().width(TILE).height(TARGET), pill,]).gap(TILE_GAP)
}

// Silence or Unsilence for this app: no Banner and no sound, history kept
fn quiet(monitor: &str, width: f32, press: Press, silenced: bool, ring: bool) -> Rectangle {
    let label = if silenced { "Unsilence" } else { "Silence" };
    card_button(monitor, width, press, "silence", label, ring)
}

fn card_button(
    monitor: &str,
    width: f32,
    press: Press,
    name: &'static str,
    label: &str,
    ring: bool,
) -> Rectangle {
    let monitor = monitor.to_owned();

    Rectangle::new()
        .width(width)
        .height(TARGET)
        .radius(theme::panel_radius(TARGET / 2.0))
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, name).label(label))
        .on_click(on_left(move || {
            click(&monitor, press.clone());
        }))
        .child(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface)
                .weight(theme::text::MEDIUM)
                .elide(),
        )
        .border_if(ring)
}

// a round frosted target with a cross, pressed to close the notification, or a stack's
fn dismiss(monitor: &str, press: Press, ring: bool) -> Rectangle {
    let monitor = monitor.to_owned();
    let roles = theme::island();

    let label = match &press {
        Press::DismissAll(cards) => format!("Dismiss {} notifications", cards.len()),
        _ => "Dismiss notification".to_owned(),
    };
    // on the same 20 unit grid as every icon, so its 10 point cross keeps the icons' line
    let cross = Icon::Dismiss.on(16.0, roles.on_surface_variant);

    let button = Rectangle::new()
        .width(TARGET)
        .height(TARGET)
        .radius(TARGET / 2.0)
        .fill(theme::faded(roles.surface_container_high, 0.65))
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, "dismiss").label(label))
        .on_click(on_left(move || {
            click(&monitor, press.clone());
        }))
        .child(cross);

    if ring {
        button.border_if(true)
    } else {
        button.border(1.0, theme::faded(roles.outline, 0.4))
    }
}
