//! A Surface arriving a part at a time: while the body opens, each section of the Surface the
//! crossfade brings in rises into place a step after the one before it. Driven by the crossfade's
//! own progress, like the fade, so it has no clock or timer of its own (`island/fade.rs`).

use std::cell::Cell;

use kanade_runtime::{Rectangle, Widget};

use crate::config;
use crate::island::fade::section_pose;
use crate::island::geometry::{Edge, Hang, Side};

thread_local! {
    // The current form's arrival, outer opacity and whether its playback mark paints separately.
    static ARRIVED: Cell<(f32, f32, bool)> = const { Cell::new((1.0, 1.0, false)) };
}

// Restore the enclosing form's section pose and opacity after building this one.
pub(super) struct Entrance((f32, f32, bool));

impl Entrance {
    pub(super) fn take(arrived: f32, opacity: f32, shared_state: bool) -> Entrance {
        Entrance(ARRIVED.replace((arrived, opacity, shared_state)))
    }

    pub(super) fn shared_state() -> bool {
        ARRIVED.get().2
    }
}

impl Drop for Entrance {
    fn drop(&mut self) {
        ARRIVED.set(self.0);
    }
}

// The along-edge component dies away first, curving corner entries toward the body.
fn displacement(hang: Hang, distance: f32) -> (f32, f32) {
    let bend = distance * distance / 36.0;
    let x = match hang.side {
        Side::Start => -bend,
        Side::Middle => 0.0,
        Side::End => bend,
    };
    match hang.edge {
        Edge::Top => (x, -distance),
        Edge::Bottom => (x, distance),
        Edge::Left => (-distance, 0.0),
        Edge::Right => (distance, 0.0),
    }
}

pub(crate) fn rise(section: usize, widget: impl Widget + 'static) -> Rectangle {
    let (arrived, opacity, _) = ARRIVED.get();
    let config = config::get();
    let (along, distance) = section_pose(section, arrived, config.island.motion);
    let (x, y) = if distance == 0.0 {
        (0.0, 0.0)
    } else {
        displacement(config.island_placement().anchor.hang(), distance)
    };
    // Keep one target barrier throughout, including the frame that settles a held press.
    Rectangle::new()
        .width(widget.width())
        .height(widget.height())
        .translate(x, y)
        .opacity(along)
        .inert(opacity * along < 0.5)
        .child(widget)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_start_toward_the_anchor_and_finish_without_a_transform() {
        for (edge, expected) in [
            (Edge::Top, (0.0, -12.0)),
            (Edge::Bottom, (0.0, 12.0)),
            (Edge::Left, (-12.0, 0.0)),
            (Edge::Right, (12.0, 0.0)),
        ] {
            let hang = Hang {
                edge,
                ..Hang::default()
            };
            assert_eq!(displacement(hang, 12.0), expected);
            assert_eq!(displacement(hang, 0.0), (0.0, 0.0));
        }
        let corner = Hang {
            edge: Edge::Top,
            side: Side::End,
        };
        assert_eq!(displacement(corner, 12.0), (4.0, -12.0));
        assert_eq!(displacement(corner, 6.0), (1.0, -6.0));
    }

    #[test]
    fn shared_playback_mark_is_scoped_to_one_form() {
        assert!(!Entrance::shared_state());
        {
            let _player = Entrance::take(0.4, 0.2, true);
            assert!(Entrance::shared_state());
            {
                let _other = Entrance::take(1.0, 1.0, false);
                assert!(!Entrance::shared_state());
            }
            assert!(Entrance::shared_state());
        }
        assert!(!Entrance::shared_state());
    }
}
