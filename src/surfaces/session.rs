//! The Session Surface: lock, sleep, restart, power off and log out, each a tile. A restart,
//! power off or log out counts down first (`sources::session`), and while one does the Surface
//! says what is left, with Cancel and Now. The arrows move a ring between them, Enter or Space
//! presses it.

use std::time::Instant;

use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{Center, Column, Cursor, Key, Rectangle, Row, Size, Text, Widget, children};

use super::pad::{self, Focus};
use super::{Outline, on_left};
use crate::icon::Icon;
use crate::island::activity::{Cause, Ending, Leave};
use crate::island::presentation::Surface;
use crate::modules;
use crate::sources::session::warning;
use crate::sources::session::{self, Counting};
use crate::theme;
use crate::view::rise;

// what the ring can be on
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Tile(Leave),
    // the countdown drawn, so a press meant for one since replaced does nothing
    Cancel(Counting),
    Now(Counting),
}

impl Service for Focus<At> {
    fn new() -> Self {
        Focus::default()
    }

    fn listen() {}
}

// the tiles, the lock's only while its Module is on
fn leaves() -> Vec<Leave> {
    let mut leaves = Vec::new();

    if modules::on("lock") {
        leaves.push(Leave::Lock);
    }

    leaves.extend([
        Leave::Sleep,
        Leave::Ending(Ending::Restart),
        Leave::Ending(Ending::PowerOff),
        Leave::Ending(Ending::LogOut),
    ]);
    leaves
}

// the targets: the tiles, or Cancel and Now while one counts down
fn grid(counting: Option<&Counting>) -> Vec<Vec<(At, f32)>> {
    let row: Vec<At> = match counting {
        Some(counting) => vec![At::Cancel(*counting), At::Now(*counting)],
        None => leaves().into_iter().map(At::Tile).collect(),
    };
    let count = row.len() as f32;

    vec![
        row.into_iter()
            .enumerate()
            .map(|(index, at)| (at, (index as f32 + 0.5) / count))
            .collect(),
    ]
}

const TILE: f32 = 132.0;
const BODY: f32 = 248.0;
const BUTTON: f32 = 44.0;
const GAP: f32 = 8.0;

// Keep the countdown controls below the tiles, even on a double click.
const _: () = assert!(BODY - BUTTON > (BODY + TILE) / 2.0);

pub fn surface(screen: f32, open: bool, visit: u64, held: bool) -> Rectangle {
    let counting = session::counting();
    let grid = grid(counting.as_ref());
    let ring = open
        .then(|| Focus::<At>::read().of(visit, held).ring(&grid))
        .flatten();
    let width = (screen - 24.0).clamp(1.0, 800.0);
    let roles = theme::island();
    let body = Rectangle::new()
        .width(width)
        .height(BODY)
        .align_child(Center, Center);
    let (body, hint) = match counting {
        Some(counting) => (
            body.child(countdown(&counting, ring, width)),
            "Esc closes the menu and keeps the countdown running",
        ),
        None => (
            body.child(tiles(ring, width)),
            "←  →  Move      Enter  Select      Esc  Close",
        ),
    };
    let title = Text::new("Session")
        .size(theme::text::DISPLAY)
        .color(roles.on_surface)
        .weight(theme::text::SEMIBOLD);
    let hint = centered(
        Text::new(hint)
            .size(theme::text::BODY)
            .color(roles.on_surface_variant),
        width,
    );
    Rectangle::new()
        .width(width)
        .height(BODY + 112.0)
        .align_child(Center, Center)
        .semantics(|| Semantics::new(Role::Region, "pad").label("Session"))
        .on_click(|_| {})
        .child(
            Column::new(children![rise(0, title), body, rise(5, hint)])
                .width(width)
                .align(Center)
                .gap(16.0),
        )
}

// Elided text fills its parent, leaving no room for the column to center it.
fn centered(text: Text, width: f32) -> Text {
    match text.width() {
        Size::Fixed(natural) if natural <= width => text,
        _ => text.elide(),
    }
}

fn tile_width(width: f32, count: usize) -> f32 {
    ((width + GAP) / count as f32 - GAP).clamp(1.0, 144.0)
}

fn tiles(ring: Option<At>, width: f32) -> Row {
    let leaves = leaves();
    let width = tile_width(width, leaves.len());
    let diameter = (width - GAP).clamp(1.0, 84.0);
    let roles = theme::island();
    let row = leaves
        .into_iter()
        .enumerate()
        .map(|(index, leave)| {
            let focused = ring == Some(At::Tile(leave));
            let (fill, ink) = if focused {
                (roles.primary, roles.on_primary)
            } else {
                (roles.surface_container_high, roles.on_surface)
            };
            let mark = Rectangle::new()
                .width(diameter)
                .height(diameter)
                .radius(diameter / 2.0)
                .fill(fill)
                .align_child(Center, Center)
                .child(icon(leave).on(diameter * 0.42, ink));
            let label = centered(
                Text::new(name(leave))
                    .size(if width < 84.0 {
                        theme::text::LABEL_SMALL
                    } else {
                        theme::text::TITLE
                    })
                    .color(roles.on_surface)
                    .weight(theme::text::SEMIBOLD),
                width,
            );
            let tile = Rectangle::new()
                .width(width)
                .height(TILE)
                .radius(theme::panel_radius(24.0))
                .identity(node(leave))
                .cursor(Cursor::Pointer)
                .align_child(Center, Center)
                .semantics(|| {
                    Semantics::new(Role::Button, node(leave))
                        .label(name(leave))
                        .focused(focused)
                })
                .on_click(on_left(move || click(At::Tile(leave))))
                .child(
                    Column::new(children![mark, label])
                        .width(width)
                        .align(Center)
                        .gap(12.0),
                )
                .border_if(focused);
            Box::new(rise(index + 1, tile)) as Box<dyn Widget>
        })
        .collect();
    Row::new(row).gap(GAP)
}

fn countdown(counting: &Counting, ring: Option<At>, width: f32) -> Column {
    let left = session::left(&counting.countdown, Instant::now());
    let mut notes = cause(counting.cause);
    notes.extend(warning::lines(counting.serial));
    let roles = theme::island();
    let mut lines = children![
        icon(Leave::Ending(counting.end)).on(40.0, roles.on_surface),
        Text::new(format!("{} in {left} s", session::doing(counting.end)))
            .size(24.0)
            .weight(theme::text::SEMIBOLD)
            .color(roles.on_surface)
    ];
    for note in notes {
        lines.push(Box::new(centered(
            Text::new(note)
                .size(theme::text::BODY)
                .color(roles.on_surface_variant),
            width,
        )));
    }
    let reading = Rectangle::new()
        .width(width)
        .height(BODY - BUTTON)
        .align_child(Center, Center)
        .child(Column::new(lines).width(width).align(Center).gap(GAP));
    let button = |node: &'static str, label: &'static str, at: At| {
        let focused = ring == Some(at);
        Rectangle::new()
            .width(((width - GAP) / 2.0).clamp(1.0, 176.0))
            .height(BUTTON)
            .identity((node, counting.serial))
            .cursor(Cursor::Pointer)
            .radius(theme::panel_radius(BUTTON / 2.0))
            .align_child(Center, Center)
            .fill(roles.surface_container_high)
            .border_if(focused)
            .semantics(|| {
                Semantics::new(Role::Button, node)
                    .label(label)
                    .focused(focused)
            })
            .on_click(on_left(move || click(at)))
            .child(
                Text::new(label)
                    .size(theme::text::BODY_LARGE)
                    .weight(theme::text::SEMIBOLD)
                    .color(roles.on_surface),
            )
    };
    let actions = Row::new(children![
        button("cancel", "Cancel", At::Cancel(*counting)),
        button("now", session::at_once(counting.end), At::Now(*counting))
    ])
    .gap(GAP);
    Column::new(children![rise(1, reading), rise(2, actions)])
        .width(width)
        .align(Center)
}

/*
 * why the countdown runs, as its own note, empty for one the user asked: they know, and the notes
 * are room the warnings need. A critical battery's is always said, at whatever percent it read
 */
fn cause(cause: Cause) -> Vec<String> {
    match cause {
        Cause::Asked => Vec::new(),
        Cause::Battery(percent) => vec![format!("Battery at {percent}%")],
    }
}

pub fn icon(leave: Leave) -> Icon {
    match leave {
        Leave::Lock => Icon::Lock,
        Leave::Sleep => Icon::Moon,
        Leave::Ending(Ending::Restart) => Icon::Restart,
        Leave::Ending(Ending::PowerOff) => Icon::Power,
        Leave::Ending(Ending::LogOut) => Icon::LogOut,
        Leave::Ending(Ending::Suspend | Ending::Hibernate) => Icon::Moon,
    }
}

// what `kanade ui` names its tile
fn node(leave: Leave) -> &'static str {
    match leave {
        Leave::Lock => "lock",
        Leave::Sleep | Leave::Ending(Ending::Suspend) => "sleep",
        Leave::Ending(Ending::Restart) => "restart",
        Leave::Ending(Ending::PowerOff) => "power-off",
        Leave::Ending(Ending::LogOut) => "log-out",
        Leave::Ending(Ending::Hibernate) => "hibernate",
    }
}

pub fn name(leave: Leave) -> &'static str {
    match leave {
        Leave::Lock => "Lock",
        Leave::Sleep => "Sleep",
        Leave::Ending(Ending::Restart) => "Restart",
        Leave::Ending(Ending::PowerOff) => "Power off",
        Leave::Ending(Ending::LogOut) => "Log out",
        Leave::Ending(Ending::Suspend) => "Sleep",
        Leave::Ending(Ending::Hibernate) => "Hibernate",
    }
}

/*
 * a key while this island shows the Session Surface; false for one it does not use, as Escape,
 * which the window's own keys then get to close it
 */
pub fn key(monitor: &str, key: Key) -> bool {
    pad::key(
        monitor,
        Surface::Session,
        key,
        || grid(session::counting().as_ref()),
        press,
    )
}

fn click(at: At) {
    pad::click(Surface::Session, at, press);
}

/*
 * `at` pressed, giving where that leaves the focus. A restart, power off or log out keeps the
 * Surface open on its countdown, the ring on Cancel, and Cancel brings the ring back to its tile,
 * so a key repeated only counts down again; the rest close it, as does a countdown already gone.
 * One refused shows its refusal on the island, which closes the Surface
 */
fn press(focus: Focus<At>, at: At) -> Focus<At> {
    match at {
        At::Tile(leave) => {
            // A second press queued before redraw must not replace a countdown.
            if session::counting().is_some() {
                return focus;
            }
            let requested = session::request(leave);

            if let (Leave::Ending(_), Some(counting)) =
                (leave, requested.as_ref().ok().and(session::counting()))
            {
                return Focus {
                    ring: focus.ring.onto(At::Cancel(counting)),
                };
            }

            // refused, its refusal closed the Surface already
            if requested.is_err() {
                return focus;
            }
        }
        At::Cancel(counting) => {
            session::act(session::CANCEL, &counting.serial.to_string());

            return Focus {
                ring: focus.ring.onto(At::Tile(Leave::Ending(counting.end))),
            };
        }
        At::Now(counting) => session::act(session::NOW, &counting.serial.to_string()),
    }

    pad::close();
    focus
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::ring::Ring;
    use super::*;
    use crate::island::activity::Countdown;

    #[test]
    fn session_text_keeps_its_natural_width_until_it_overflows() {
        for label in [
            "Sleep",
            "Power off",
            "←  →  Move      Enter  Select      Esc  Close",
        ] {
            let Size::Fixed(width) = Text::new(label).width() else {
                panic!()
            };
            assert_eq!(
                centered(Text::new(label), width + 40.0).width(),
                Size::Fixed(width)
            );
            assert_eq!(
                centered(Text::new(label), width).width(),
                Size::Fixed(width)
            );
            assert_eq!(
                centered(Text::new(label), width - 1.0).width(),
                Size::Parent
            );
        }
    }

    #[test]
    fn tiles_fit_with_and_without_lock() {
        for width in [296.0, 456.0, 800.0] {
            for count in [4, 5] {
                let tile = tile_width(width, count);
                assert!(tile >= 44.0);
                assert!(tile * count as f32 + GAP * (count - 1) as f32 <= width + 0.001);
            }
        }
    }

    #[test]
    fn keyboard_countdown_starts_on_cancel_and_tab_wraps() {
        let pending = counting(7);
        let grid = grid(Some(&pending));
        let focus = Focus::<At>::default().of(1, true);
        assert_eq!(focus.ring(&grid), Some(At::Cancel(pending)));
        let (focus, action) = focus.step(Key::Tab, &grid).unwrap();
        assert_eq!(action, None);
        assert_eq!(focus.ring(&grid), Some(At::Now(pending)));
        let (focus, action) = focus.step(Key::Tab, &grid).unwrap();
        assert_eq!(action, None);
        assert_eq!(
            focus.step(Key::Space, &grid).unwrap().1,
            Some(At::Cancel(pending))
        );
    }

    #[test]
    fn a_hidden_ring_is_shown_by_a_key_before_any_key_presses() {
        let grid = vec![vec![
            (At::Tile(Leave::Sleep), 0.25),
            (At::Tile(Leave::Lock), 0.75),
        ]];
        let hidden = Focus::<At>::default().of(1, false);

        let (shown, act) = hidden.step(Key::Enter, &grid).unwrap();

        assert_eq!(act, None);
        assert_eq!(shown.ring(&grid), Some(At::Tile(Leave::Sleep)));
        assert_eq!(
            shown.step(Key::Enter, &grid).unwrap().1,
            Some(At::Tile(Leave::Sleep))
        );
    }

    fn counting(serial: u64) -> Counting {
        Counting {
            end: Ending::Restart,
            countdown: Countdown::new(Duration::from_secs(30), Instant::now()),
            cause: Cause::Asked,
            serial,
        }
    }

    // a key meant for one countdown must never press another that replaced it unseen
    #[test]
    fn a_replaced_countdown_hides_the_ring_until_a_key_shows_it() {
        let (a, b) = (counting(1), counting(2));
        let before = grid(Some(&a));
        let after = grid(Some(&b));

        let ringed = Focus {
            ring: Ring::start(1, true).onto(At::Cancel(a)),
        };

        assert_eq!(ringed.ring(&before), Some(At::Cancel(a)));
        assert_eq!(ringed.ring(&after), None);

        let (revealed, act) = ringed.step(Key::Enter, &after).unwrap();

        assert_eq!(act, None);
        assert_eq!(revealed.ring(&after), Some(At::Cancel(b)));

        let (_, act) = revealed.step(Key::Enter, &after).unwrap();

        assert_eq!(act, Some(At::Cancel(b)));
    }
}
