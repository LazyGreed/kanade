//! The live Activities a Surface shows with their action pills: the same pills the Island draws
//! on Peek, under the title instead, so the keyboard ring reaches them one
//! by one. A press is only queued for the program that posted the Activity; the shell runs nothing.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Padding, Rectangle, Row, Start, Text, Widget, children,
};

use crate::icon::Icon;
use crate::sources::live::{self, Shown};
use crate::theme::{self, radius};

use super::{RING, pill_face};

// what a live card takes of the list
pub const HEIGHT: f32 = 64.0;

const INSET: f32 = 12.0;
const PILL: f32 = 26.0;
const MOST_PILL: f32 = 140.0;
const GAP: f32 = 6.0;

// one live Activity in a Surface, keyed by the start it shows so the ring stays on it across a repost
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Live {
    pub key: u64,
    pub shown: Shown,
}

impl Live {
    fn of(shown: Shown) -> Live {
        let mut hasher = DefaultHasher::new();
        shown.id.hash(&mut hasher);
        shown.serial.hash(&mut hasher);

        Live {
            key: hasher.finish(),
            shown,
        }
    }
}

// the live Activities with actions, oldest first
pub fn rows(now: Instant) -> Vec<Live> {
    live::shown(now).into_iter().map(Live::of).collect()
}

/*
 * a live Activity's card: its title over its action pills. `ring` is the pill the keyboard is on;
 * `press` is given that pill's place in `actions`. A pending pill has no key, so pressing it does
 * nothing.
 */
pub fn card(
    live: &Live,
    width: f32,
    ring: Option<usize>,
    press: impl Fn(usize) + Clone + 'static,
) -> Rectangle {
    let roles = theme::island();
    let actions = live.shown.actions.len();
    let pill = ((width - 2.0 * INSET - GAP * (actions.saturating_sub(1) as f32)) / actions as f32)
        .min(MOST_PILL);

    let label = match live.shown.progress {
        Some(amount) => format!("{}%  {}", amount / 10, live.shown.title),
        None => live.shown.title.clone(),
    };
    let title = Row::new(children![
        Icon::Pulse.on(14.0, roles.primary),
        Text::new(label)
            .size(theme::text::LABEL)
            .color(roles.on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide(),
    ])
    .gap(8.0)
    .align(Center);

    let pills = Row::new(
        live.shown
            .actions
            .iter()
            .enumerate()
            .map(|(index, action)| {
                let press = press.clone();
                let pending = action.key.is_empty();
                let pill = Rectangle::new()
                    .width(pill)
                    .height(PILL)
                    .radius(theme::panel_radius(PILL / 2.0))
                    .continuous()
                    .padding(Padding {
                        top: 0.0,
                        right: 10.0,
                        bottom: 0.0,
                        left: 10.0,
                    })
                    .align_child(Center, Center)
                    .child(
                        Text::new(&action.label)
                            .size(theme::text::LABEL_SMALL)
                            .color(roles.on_surface)
                            .weight(theme::text::MEDIUM)
                            .elide(),
                    )
                    .semantics(|| {
                        Semantics::new(Role::Button, "action")
                            .content(action.label.as_str())
                            .disabled(pending)
                    });

                let pill = if pending {
                    pill_face(pill).opacity(0.6)
                } else {
                    let pill = pill_face(pill)
                        .cursor(Cursor::Pointer)
                        .on_click(super::on_left_only(move || press(index)));

                    if ring == Some(index + 1) {
                        pill.border(RING, roles.on_surface)
                    } else {
                        pill
                    }
                };

                Box::new(pill) as Box<dyn Widget>
            })
            .collect::<Vec<_>>(),
    )
    .gap(GAP)
    .align(Center);

    let card = Rectangle::new()
        .width(width)
        .height(HEIGHT)
        .radius(theme::panel_radius(radius::CARD))
        .continuous()
        .fill(roles.surface_container)
        .padding(INSET);

    let card = if ring == Some(0) {
        card.border(RING, roles.on_surface)
    } else {
        card.border(1.0, theme::faded(roles.outline, 0.45))
    };

    card.align_child(Start, Start)
        .identity(live.key)
        .child(Column::new(children![title, pills]).gap(6.0))
}
