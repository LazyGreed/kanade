//! The player cover and playback mark travel outside the forms' opacity layers.

use std::time::Instant;

use kanade_runtime::service::Service;
use kanade_runtime::{Center, End, MutexExt, Rectangle, Stack, Start, Text, children};

use crate::island::activity::{Activity, Detail, Id, Track};
use crate::island::fade::InPlace;
use crate::island::geometry::{COMPACT, MEDIA, PEEK, Rect};
use crate::island::presentation::{Content, Presentation, Surface};
use crate::island::service::IslandService;
use crate::sources::{media, playback::Playback};
use crate::surfaces::media::{ART, artwork_radius};
use crate::theme::{
    self,
    radius::{ART_COMPACT, ART_PEEK},
    space::INSET,
};

use super::Change;

pub(super) const LEAD: f32 = 12.0;
pub(super) const TOP: f32 = 7.0;
const SMALL: f32 = PEEK.height - 2.0 * TOP;

pub(super) type Compact = (Id, Track);

// Once the outgoing form clears, keep its identity only for this output and song.
pub(super) fn compact(
    output: &str,
    target: Presentation,
    content: &[Option<(Content, f32)>; 2],
    primary: Option<&Activity>,
) -> Option<Compact> {
    let current = primary?;
    let Detail::Media(track) = current.detail() else {
        return None;
    };
    let media = Presentation::Expanded(Surface::Media);
    let candidate = match (content[0].as_ref(), target) {
        (Some((from, _)), Presentation::Expanded(Surface::Media))
            if from.presentation == Presentation::Compact =>
        {
            let activity = from.activity.as_ref()?;
            let Detail::Media(song) = activity.detail() else {
                return None;
            };
            (activity.id().clone(), song.clone())
        }
        (Some((from, _)), Presentation::Compact) if from.presentation == media => {
            (current.id().clone(), track.clone())
        }
        (None, Presentation::Compact | Presentation::Expanded(Surface::Media)) => {
            super::PLACED.locked().get(output)?.compact.clone()?
        }
        _ => return None,
    };
    (candidate.0 == *current.id() && candidate.1.in_place(track)).then_some(candidate)
}

#[derive(Clone, Copy)]
pub(super) enum Slot {
    Peek(f32),
    Compact { left: f32, right: f32, center: f32 },
}

impl Slot {
    // The compact row yields both ends to the shared layer. Only its title fades.
    pub(super) fn title(self, content: &Content) -> Option<Rectangle> {
        let Self::Compact {
            left,
            right,
            center,
        } = self
        else {
            return None;
        };
        if content.presentation != Presentation::Compact {
            return None;
        }
        let Detail::Media(track) = content.activity.as_ref()?.detail() else {
            return None;
        };
        Some(
            Rectangle::new()
                .width((right - left).max(0.0))
                .height(COMPACT.height)
                .translate(left, center - COMPACT.height / 2.0)
                .align_child(Start, Center)
                .child(
                    Text::new(&track.title)
                        .size(theme::text::LABEL)
                        .weight(theme::text::SEMIBOLD)
                        .color(theme::island().on_surface)
                        .elide(),
                ),
        )
    }
}

fn matches_player(player: &str, peek: &Track, name: &str, shown: &Track) -> bool {
    player == name && (peek.art.is_some() || !peek.title.is_empty()) && peek.in_place(shown)
}

// Follow actual geometry so reversing a spring preserves the pose and reduced motion snaps.
fn pose(height: f32, radius: f32, compact: bool) -> [f32; 6] {
    let (small, lead, top, corner) = if compact {
        (COMPACT.height, 10.0, 6.0, ART_COMPACT)
    } else {
        (PEEK.height, LEAD, TOP, ART_PEEK)
    };
    // A collapsing spring can squeeze below the resting pill. Keep the cover
    // and playback mark centered together until the body rebounds.
    if height < small {
        let scale = height / small;
        return [
            lead,
            top * scale,
            (small - 2.0 * top) * scale,
            corner * scale,
            14.0,
            height / 2.0,
        ];
    }
    let t = ((height - small) / (MEDIA.height - small)).clamp(0.0, 1.0);
    let mix = |a: f32, b: f32| a + (b - a) * t;
    [
        mix(lead, INSET),
        // Let the cover grow from its control before it drops into the artwork slot.
        top + (INSET - top) * t * t,
        mix(small - 2.0 * top, ART),
        mix(corner, radius),
        mix(14.0, INSET),
        mix(small / 2.0, INSET + 4.0 + 7.0) + 4.0 * t * (1.0 - t),
    ]
}

pub(super) fn shared(
    island: &IslandService,
    output: &str,
    body: Rect,
    compact: Option<&Compact>,
    now: Instant,
) -> Option<(Rectangle, Slot)> {
    let (id, peek) = compact.or_else(|| island.media_peek(output, now))?;
    if island
        .track(output)
        .is_some_and(|track| !track.settled(now))
    {
        return None;
    }
    let opening = island.presentation(output) == Presentation::Expanded(Surface::Media);
    if opening {
        media::watch();
    }
    let playback = Playback::read();
    let track = match playback.shown.as_ref() {
        Some(deck)
            if matches_player(id.key(), peek, &deck.name, deck.track.target())
                && deck.track.settled(now) =>
        {
            deck.track.target()
        }
        // The follower publishes its first deck asynchronously after watch().
        None if opening && (peek.art.is_some() || !peek.title.is_empty()) => peek,
        _ => return None,
    };
    let [x, y, side, radius, inset, center] = pose(
        body.height,
        artwork_radius(crate::config::get().artwork_shape),
        compact.is_some(),
    );
    let change = Change::of(track, None, now);
    let art = Rectangle::new()
        .width(side)
        .height(side)
        .translate(x, y)
        .inert(true)
        .child(change.art(side, radius));
    if compact.is_none() {
        return Some((art, Slot::Peek(x + side - LEAD - SMALL)));
    }
    let right = body.width.min(MEDIA.width) - inset;
    let mark = Rectangle::new()
        .width(right)
        .height(14.0)
        .translate(0.0, center - 7.0)
        .align_child(End, Center)
        .child(super::media::state(change, super::media::accent(track)));
    let layer = Rectangle::new()
        .width(body.width)
        .height(body.height)
        .align_child(Start, Start)
        .identity(("media-bridge", id))
        .inert(true)
        .child(Stack::new(children![art, mark]));
    Some((
        layer,
        Slot::Compact {
            left: x + side + 9.0,
            right: right - super::media::compact_state_width(track.playing) - 9.0,
            center,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_bridge_is_bound_to_the_displayed_player_and_song() {
        use crate::island::activity::{Kind, Priority, fixture};
        let song = Track {
            title: "one".into(),
            ..Track::default()
        };
        let player = |key: &str, track: Track| {
            fixture::persistent(Id::new(Kind::Media, key), Priority::Media)
                .with_detail(Detail::Media(track))
        };
        let original = player("a", song.clone());
        let compact_form = Content {
            presentation: Presentation::Compact,
            activity: Some(original.clone()),
            ..Content::default()
        };
        let outgoing = [Some((compact_form, 0.7)), None];
        let opening = |primary: &Activity| {
            compact(
                "test",
                Presentation::Expanded(Surface::Media),
                &outgoing,
                Some(primary),
            )
        };
        assert_eq!(
            opening(&original),
            Some((original.id().clone(), song.clone()))
        );
        assert!(opening(&player("b", song.clone())).is_none());
        assert!(
            opening(&player(
                "a",
                Track {
                    title: "two".into(),
                    ..song.clone()
                }
            ))
            .is_none()
        );
        assert!(
            opening(&player(
                "a",
                Track {
                    playing: true,
                    ..song
                }
            ))
            .is_some()
        );
        assert!(
            compact(
                "test",
                Presentation::Expanded(Surface::Timer),
                &outgoing,
                Some(&original)
            )
            .is_none()
        );
    }

    #[test]
    fn only_the_same_player_and_cover_can_bridge_the_fade() {
        let song = Track {
            art: Some("cover".into()),
            ..Track::default()
        };
        assert!(matches_player("one", &song, "one", &song));
        assert!(!matches_player("one", &song, "two", &song));
        let skip = Track {
            title: "other".into(),
            ..song.clone()
        };
        assert!(!matches_player("one", &song, "one", &skip));
        let empty = Track::default();
        assert!(!matches_player("one", &empty, "one", &empty));
    }

    #[test]
    fn collapse_undershoot_keeps_cover_and_mark_centered() {
        for compact in [false, true] {
            let [_, y, side, radius, _, center] = pose(24.0, ART / 2.0, compact);
            assert_eq!(center, 12.0);
            assert!((y + side / 2.0 - center).abs() < 1e-5);
            assert!(y > 0.0 && radius <= side / 2.0);
        }
    }

    #[test]
    fn cover_stays_inside_both_cards_and_clear_of_text() {
        assert_eq!(
            pose(PEEK.height, 0.0, false),
            [LEAD, TOP, SMALL, ART_PEEK, 14.0, PEEK.height / 2.0]
        );
        assert_eq!(
            pose(COMPACT.height, 0.0, true),
            [10.0, 6.0, 26.0, ART_COMPACT, 14.0, COMPACT.height / 2.0]
        );
        assert_eq!(
            pose(MEDIA.height, 0.0, true),
            [INSET, INSET, ART, 0.0, INSET, INSET + 11.0]
        );
        assert_eq!(
            pose(MEDIA.height, 0.0, true),
            pose(MEDIA.height, 0.0, false)
        );
        let halfway = (COMPACT.height + MEDIA.height) / 2.0;
        let [_, y, _, _, _, mark] = pose(halfway, 0.0, true);
        assert!(y < (6.0 + INSET) / 2.0);
        assert!(mark > (COMPACT.height / 2.0 + INSET + 11.0) / 2.0);
        for height in PEEK.height as u32..=MEDIA.height as u32 {
            let [x, y, side, radius, ..] = pose(height as f32, ART / 2.0, false);
            assert!(y + side <= height as f32 && radius <= side / 2.0);
            assert!(x + side <= INSET + ART);
        }
    }
}
