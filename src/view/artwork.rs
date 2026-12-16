//! A cover shared by the two media forms, outside their opacity layers.

use std::time::Instant;

use kanade_runtime::Rectangle;
use kanade_runtime::service::Service;

use crate::island::activity::Track;
use crate::island::fade::InPlace;
use crate::island::geometry::{MEDIA, PEEK};
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::sources::{media, playback::Playback};
use crate::surfaces::media::{ART, artwork_radius};
use crate::theme::{radius::ART_PEEK, space::INSET};

use super::Change;

pub(super) const LEAD: f32 = 12.0;
pub(super) const TOP: f32 = 7.0;
const SMALL: f32 = PEEK.height - 2.0 * TOP;

fn matches_player(player: &str, peek: &Track, name: &str, shown: &Track) -> bool {
    player == name && peek.art.is_some() && peek.in_place(shown)
}

// Follow actual geometry so reversing a spring preserves the pose and reduced motion snaps.
fn pose(height: f32, radius: f32) -> [f32; 4] {
    let t = ((height - PEEK.height) / (MEDIA.height - PEEK.height)).clamp(0.0, 1.0);
    let mix = |a: f32, b: f32| a + (b - a) * t;
    [
        mix(LEAD, INSET),
        mix(TOP, INSET),
        mix(SMALL, ART),
        mix(ART_PEEK, radius),
    ]
}

pub(super) fn shared(
    island: &IslandService,
    output: &str,
    height: f32,
    now: Instant,
) -> Option<(Rectangle, f32)> {
    let (id, peek) = island.media_peek(output, now)?;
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
        None if opening => peek,
        _ => return None,
    };
    let [x, y, side, radius] = pose(height, artwork_radius(crate::config::get().artwork_shape));
    let art = Rectangle::new()
        .width(side)
        .height(side)
        .translate(x, y)
        .inert(true)
        .child(Change::of(track, None, now).art(side, radius));
    Some((art, x + side - LEAD - SMALL))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn cover_stays_inside_both_cards_and_clear_of_text() {
        assert_eq!(pose(PEEK.height, 0.0), [LEAD, TOP, SMALL, ART_PEEK]);
        assert_eq!(pose(MEDIA.height, 0.0), [INSET, INSET, ART, 0.0]);
        for height in PEEK.height as u32..=MEDIA.height as u32 {
            let [x, y, side, radius] = pose(height as f32, ART / 2.0);
            assert!(y + side <= height as f32 && radius <= side / 2.0);
            assert!(x + side <= INSET + ART);
        }
    }
}
