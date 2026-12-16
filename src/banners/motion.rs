//! How Banners come out of the Island and go back into it, per output: each one grows
//! out of the Island's body into its card on the Island's own spring, so it bounces as the body
//! does, and shrinks back into it as it goes. The others slide to make room or close the gap. Time
//! is an input; this never reads a clock.

use std::time::Instant;

use super::stack::Banner;
use crate::config;
use crate::island::motion::{CRITICAL, Mode, Spring};

// how far out of the Island, 0 in it to 100 its card, past it as the spring swings
const OUT: f32 = 100.0;

// scale factor so depth indices animate smoothly above Spring's settle threshold (0.5)
const DEPTH_UNIT: f32 = 100.0;

#[derive(Debug, Clone)]
struct Card {
    banner: Banner,
    out: Spring<1>,

    // how far from the Island it hangs, past the cards nearer it
    slot: Spring<1>,

    // logical stack depth (0.0 frontmost, 1.0 second, 2.0 third), scaled by DEPTH_UNIT
    depth: Spring<1>,
    height: Spring<1>,
    slide: Spring<1>,
    drag_origin: f32,
    pressed: Option<Instant>,
    drag_delta: Option<f32>,
    expanded: bool,
    leaving: bool,
}

// a Banner as it draws now
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub banner: Banner,

    // 0 in the Island, 1 its card; past 1 while the spring swings
    pub out: f32,
    pub slot: f32,

    // 0.0 for the newest/frontmost card, increasing for cards behind it in the stack
    pub depth: f32,
    pub height: f32,
    pub slide: f32,
    pub expanded: bool,
    pub leaving: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Motion {
    // the ones going first, under the rest, then the shown, nearest the Island first
    cards: Vec<Card>,
}

impl Motion {
    fn current(&mut self, key: (u32, u64)) -> Option<&mut Card> {
        self.cards
            .iter_mut()
            .find(|card| !card.leaving && (card.banner.id, card.banner.version) == key)
    }

    pub fn expanded(&self, banner: &Banner) -> bool {
        self.cards.iter().any(|card| {
            card.banner.id == banner.id && card.banner.version == banner.version && card.expanded
        })
    }

    pub fn toggle(&mut self, key: (u32, u64)) {
        if let Some(card) = self.current(key) {
            card.expanded = !card.expanded;
        }
    }

    pub(super) fn begin_drag(&mut self, key: (u32, u64), now: Instant) {
        if let Some(card) = self.current(key) {
            card.pressed = Some(now);
            card.drag_origin = card.slide.at(now)[0];
            card.drag_delta = None;
            card.slide = Spring::new([card.drag_origin], card.out.mode());
        }
    }

    pub fn drag(&mut self, key: (u32, u64), dx: f32, dy: f32) {
        if let Some(card) = self.current(key) {
            if card.drag_delta.is_none() && dx.hypot(dy) < 6.0 {
                return;
            }
            let delta = if dx.abs() >= dy.abs() * 2.0 { dx } else { 0.0 };
            card.drag_delta = Some(delta);
            let limit = super::DRAG_LIMIT;
            let shift = (card.drag_origin + delta).clamp(-limit, limit);
            card.slide = Spring::new([shift], card.out.mode());
        }
    }

    // None permits a click. A drag back to the origin still consumes it.
    pub fn finish(
        &mut self,
        key: (u32, u64),
        released: bool,
        config: &config::Config,
        now: Instant,
    ) -> Option<bool> {
        let card = self.current(key)?;
        let delta = card.drag_delta.take();
        card.drag_origin = 0.0;
        let shift = card.slide.at(now)[0];
        // An interrupted cancellation may already be beyond the dismissal threshold.
        // A short flick needs deliberate travel and speed from this press alone.
        let elapsed = card
            .pressed
            .take()
            .map(|start| now.saturating_duration_since(start).as_secs_f32());
        let dismiss = released
            && delta.is_some_and(|dx| {
                let flick =
                    dx.abs() >= 28.0 && elapsed.is_some_and(|s| s > 0.0 && dx.abs() >= 850.0 * s);
                dx * shift > 0.0 && (shift.abs() >= 64.0 || flick)
            });
        let timings = config.animation_timings();
        if dismiss {
            card.slide
                .to([shift.signum() * super::WIDTH], timings.collapse, now);
        } else {
            card.slide.damp(timings.damping);
            card.slide.to([0.0], timings.surface_change, now);
        }
        delta.map(|_| dismiss)
    }

    /*
     * follows the Banners `shown`, nearest the Island first, each `height` tall and `gap` apart: a
     * new one comes out, one gone goes back in, the rest slide to their places and smoothly shift
     * stack depth
     */
    pub fn follow(
        &mut self,
        shown: &[Banner],
        height: impl Fn(&Banner) -> f32,
        gap: f32,
        config: &config::Config,
        now: Instant,
    ) {
        let timings = config.animation_timings();
        let motion = timings.motion;
        let damping = timings.damping;
        if motion == Mode::Reduced {
            self.cards
                .retain(|card| shown.iter().any(|banner| banner.id == card.banner.id));
        }

        // a reload may have changed the motion: each taken from where it stands
        for card in &mut self.cards {
            if card.out.mode() != motion {
                card.out = Spring::new(card.out.at(now), motion);
                card.slot = Spring::new(card.slot.at(now), motion);
                card.depth = Spring::new(card.depth.at(now), motion);
                card.height = Spring::new(card.height.at(now), motion);
                card.slide = Spring::new([0.0], motion);
                card.drag_origin = 0.0;
                card.pressed = None;
            }
        }

        for card in &mut self.cards {
            let stays = shown.iter().any(|banner| banner.id == card.banner.id);

            if !stays && !card.leaving {
                card.leaving = true;

                if card.slide.target()[0].abs() == super::WIDTH {
                    // Hold the entrance pose during a sideways exit.
                    card.out = Spring::new(card.out.at(now), motion);
                    continue;
                }
                // A burst can be withdrawn before a delayed entrance even starts.
                if card.out.at(now)[0] == 0.0 {
                    card.out = Spring::new([0.0], motion);
                    continue;
                }
                // going, it never swings back out of the Island
                card.out.damp(CRITICAL);
                card.out.to([0.0], timings.collapse, now);
            }
        }

        self.cards
            .retain(|card| !(card.leaving && card.out.settled(now) && card.slide.settled(now)));

        // the ones going and not shown again, under the rest
        let mut cards: Vec<Card> = self
            .cards
            .iter()
            .filter(|card| card.leaving && !shown.iter().any(|banner| banner.id == card.banner.id))
            .cloned()
            .collect();
        let mut slot = 0.0;
        let mut stagger = std::time::Duration::ZERO;

        for (index, banner) in shown.iter().enumerate() {
            let height = height(banner);
            let depth_target = index as f32 * DEPTH_UNIT;
            let card = match self.cards.iter().find(|card| card.banner.id == banner.id) {
                Some(card) => {
                    let mut card = card.clone();

                    if card.banner.version != banner.version || card.leaving {
                        if card.leaving && card.slide.at(now)[0] != 0.0 {
                            card.slide.damp(CRITICAL);
                            card.slide.to([0.0], timings.surface_change, now);
                        } else {
                            card.slide = Spring::new([0.0], motion);
                        }
                        card.pressed = None;
                        card.drag_origin = 0.0;
                        card.drag_delta = None;
                    }
                    if card.banner.version != banner.version {
                        card.expanded = false;
                    }
                    if card.height.target() != [height] {
                        card.height.damp(damping);
                        card.height.to([height], timings.surface_change, now);
                    }

                    // shown again before it was gone, it comes back out from where it is
                    if card.leaving {
                        card.leaving = false;
                        card.out.damp(damping);
                    }

                    // and one taken from where it stood by a reload heads on out
                    if card.out.target() != [OUT] {
                        card.out.to([OUT], timings.expand, now);
                    }

                    // Match depth and displacement on stack changes. A resize alone
                    // follows the height spring so the gap stays constant.
                    let displaced = card.depth.target() != [depth_target];
                    if card.slot.target() != [slot] {
                        card.slot.damp(if displaced { CRITICAL } else { damping });
                        card.slot.to([slot], timings.surface_change, now);
                    }

                    if displaced {
                        card.depth.damp(CRITICAL);
                        card.depth.to([depth_target], timings.surface_change, now);
                    }

                    card.banner = banner.clone();
                    card
                }
                None => {
                    let mut out = Spring::new([0.0], motion);
                    out.damp(damping);
                    if motion == Mode::Spring {
                        out.to([OUT], timings.expand, now + stagger);
                        stagger += timings.expand / 8;
                    } else {
                        out = Spring::new([OUT], motion);
                    }

                    // it comes out where it goes, the rest make room
                    Card {
                        banner: banner.clone(),
                        out,
                        slot: Spring::new([slot], motion),
                        depth: Spring::new([depth_target], motion),
                        height: Spring::new([height], motion),
                        slide: Spring::new([0.0], motion),
                        drag_origin: 0.0,
                        pressed: None,
                        drag_delta: None,
                        expanded: false,
                        leaving: false,
                    }
                }
            };

            slot += height + gap;
            cards.push(card);
        }

        self.cards = cards;
    }

    pub fn placed(&self, now: Instant) -> Vec<Placed> {
        self.cards
            .iter()
            .map(|card| Placed {
                banner: card.banner.clone(),
                out: (card.out.at(now)[0] / OUT).max(0.0),
                slot: card.slot.at(now)[0],
                depth: (card.depth.at(now)[0] / DEPTH_UNIT).max(0.0),
                height: card.height.at(now)[0],
                slide: card.slide.at(now)[0],
                expanded: card.expanded,
                leaving: card.leaving,
            })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    pub fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.cards.iter().map(|card| card.banner.id)
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.cards.iter().any(|card| {
            card.out.mode() == Mode::Spring
                && [
                    &card.out,
                    &card.slot,
                    &card.depth,
                    &card.height,
                    &card.slide,
                ]
                .into_iter()
                .any(|spring| !spring.settled(now))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::notifications::Urgency;
    use std::time::Duration;

    fn sample_banner(id: u32) -> Banner {
        Banner {
            id,
            version: 0,
            toast: Default::default(),
            urgency: Urgency::Normal,
            default: false,
            actions: Vec::new(),
            reply: None,
            history: true,
            bypass_dnd: false,
            timeout: None,
        }
    }

    #[test]
    fn burst_staggers_once_and_withdraws_pending_cards_without_a_tail() {
        let config = config::Config::default();
        let now = Instant::now();
        let step = config.animation_timings().expand / 8;
        let mut motion = Motion::default();
        let shown = [sample_banner(1), sample_banner(2), sample_banner(3)];
        motion.follow(&shown, |_| 80.0, 8.0, &config, now);
        let first = motion.placed(now + step);
        assert!(first[0].out > 0.0);
        assert_eq!(first[1].out, 0.0);
        motion.follow(&shown[..2], |_| 80.0, 8.0, &config, now + step);
        let next = motion.placed(now + step * 2);
        assert_eq!(next.len(), 2);
        assert!(next[0].out > next[1].out && next[1].out > 0.0);
        assert!(!motion.moving(now + Duration::from_secs(2)));
    }

    #[test]
    fn only_a_quick_short_swipe_flicks_and_restoring_it_preserves_position() {
        let config = config::Config::default();
        let now = Instant::now();
        let shown = [sample_banner(1)];
        let mut motion = Motion::default();
        motion.follow(&shown, |_| 80.0, 8.0, &config, now);
        let key = (1, 0);
        for (seconds, millis, dismiss) in [(2, 200, false), (4, 35, true)] {
            let press = now + Duration::from_secs(seconds);
            motion.begin_drag(key, press);
            motion.drag(key, -40.0, 0.0);
            let release = press + Duration::from_millis(millis);
            assert_eq!(motion.finish(key, true, &config, release), Some(dismiss));
            if dismiss {
                motion.follow(&[], |_| 80.0, 8.0, &config, release);
                let reverse = release + config.animation_timings().collapse;
                let x = motion.placed(reverse)[0].slide;
                assert!(x < -super::super::DRAG_LIMIT);
                motion.follow(&shown, |_| 80.0, 8.0, &config, reverse);
                let restored = &motion.placed(reverse)[0];
                assert_eq!(restored.slide, x);
                assert!(!super::super::takes_input(restored));
                let end = reverse + Duration::from_secs(2);
                assert!(super::super::takes_input(&motion.placed(end)[0]));
                assert_eq!(motion.placed(end)[0].slide, 0.0);
                assert!(!motion.moving(end));
            }
        }
    }

    #[test]
    fn swipes_consume_drags_return_or_continue_from_release_and_settle() {
        let config = config::Config::default();
        let now = Instant::now();
        let shown = [sample_banner(1)];
        for (dx, dy, released, outcome) in [
            (2.0, 1.0, true, None),
            (40.0, 0.0, true, Some(false)),
            (122.0, 0.0, false, Some(false)),
            (90.0, 80.0, true, Some(false)),
            (-64.0, 0.0, true, Some(true)),
            (122.0, 0.0, true, Some(true)),
        ] {
            let mut motion = Motion::default();
            motion.follow(&shown, |_| 80.0, 8.0, &config, now);
            let release = now + Duration::from_secs(2);
            motion.drag((1, 0), dx, dy);
            let start = motion.placed(release)[0].slide;
            assert_eq!(motion.finish((1, 0), released, &config, release), outcome);
            let dismiss = outcome == Some(true);
            let remaining: &[Banner] = if dismiss { &[] } else { &shown };
            motion.follow(remaining, |_| 80.0, 8.0, &config, release);
            assert_eq!(motion.placed(release)[0].slide, start);
            let mid = &motion.placed(release + Duration::from_millis(30))[0];
            if dismiss {
                assert!(mid.leaving && mid.out == 1.0 && mid.slide * dx.signum() > dx.abs());
            } else if start != 0.0 {
                assert!(mid.slide.abs() < start.abs() && mid.slide != 0.0);
            }
            let settled = release + Duration::from_secs(2);
            motion.follow(remaining, |_| 80.0, 8.0, &config, settled);
            assert_eq!(motion.is_empty(), dismiss);
            assert!(!motion.moving(settled));
        }
    }

    #[test]
    fn regrab_holds_the_returning_card_and_tracks_press_relative_motion() {
        let config = config::Config::default();
        let now = Instant::now();
        let mut motion = Motion::default();
        motion.follow(&[sample_banner(1)], |_| 80.0, 8.0, &config, now);
        let key = (1, 0);
        motion.begin_drag(key, now);
        motion.drag(key, 122.0, 0.0);
        assert_eq!(motion.finish(key, false, &config, now), Some(false));

        let grab = now + Duration::from_millis(10);
        let origin = motion.placed(grab)[0].slide;
        assert!(origin > 64.0 && origin < 122.0);
        motion.begin_drag(key, grab);
        let held = grab + Duration::from_millis(50);
        motion.drag(key, 2.0, 0.0);
        assert_eq!(motion.placed(held)[0].slide, origin);
        motion.drag(key, 10.0, 0.0);
        assert_eq!(motion.placed(held)[0].slide, origin + 10.0);
        motion.drag(key, -8.0, 0.0);
        assert_eq!(motion.placed(held)[0].slide, origin - 8.0);
        motion.drag(key, 0.0, 0.0);
        assert_eq!(motion.placed(held)[0].slide, origin);
        assert_eq!(motion.finish(key, true, &config, held), Some(false));

        motion.begin_drag(key, held);
        assert_eq!(motion.finish(key, true, &config, held), None);
        assert_eq!(motion.placed(held + Duration::from_secs(2))[0].slide, 0.0);
    }

    #[test]
    fn expansion_reflows_with_height_and_replacement_cancels_input() {
        let config = config::Config::default();
        let now = Instant::now();
        let mut shown = [sample_banner(1), sample_banner(2)];
        let mut motion = Motion::default();
        motion.follow(&shown, |_| 80.0, 8.0, &config, now);
        motion.toggle((1, 0));
        assert!(motion.expanded(&shown[0]));
        motion.follow(&shown, |_| 160.0, 8.0, &config, now);
        let mid = motion.placed(now + Duration::from_millis(40));
        assert!(mid[0].height > 80.0 && mid[0].height < 160.0);
        assert!((mid[1].slot - mid[0].height - 8.0).abs() < 0.01);
        motion.drag((1, 0), 122.0, 0.0);
        shown[0].version = 1;
        assert!(!motion.expanded(&shown[0]));
        motion.follow(&shown, |_| 80.0, 8.0, &config, now);
        motion.begin_drag((1, 0), now);
        motion.drag((1, 0), 122.0, 0.0);
        assert_eq!(motion.finish((1, 0), true, &config, now), None);
        assert_eq!(motion.placed(now)[0].slide, 0.0);
        assert!(!motion.placed(now)[0].expanded);
    }

    #[test]
    fn banner_speed_scales_entry_and_reduced_motion_snaps() {
        let mut config = config::Config::default();
        let now = Instant::now();
        let mut motion = Motion::default();
        let mut fast = Motion::default();
        let shown = [sample_banner(1)];
        motion.follow(&shown, |_| 80.0, 8.0, &config, now);
        config.animation_speed = 200;
        fast.follow(&shown, |_| 80.0, 8.0, &config, now);
        assert_eq!(
            motion.placed(now + Duration::from_millis(60)),
            fast.placed(now + Duration::from_millis(30))
        );
        config.island.motion = Mode::Reduced;
        motion.follow(&shown, |_| 80.0, 8.0, &config, now);
        assert_eq!(motion.placed(now)[0].out, 1.0);
        assert!(!motion.moving(now));
        motion.begin_drag((1, 0), now);
        motion.drag((1, 0), 40.0, 0.0);
        motion.follow(&shown, |_| 80.0, 8.0, &config, now);
        assert_eq!(motion.placed(now)[0].slide, 40.0);
        assert_eq!(motion.finish((1, 0), true, &config, now), Some(false));
        assert_eq!(motion.placed(now)[0].slide, 0.0);
        assert!(!motion.moving(now));
        motion.follow(&[], |_| 80.0, 8.0, &config, now);
        assert!(motion.is_empty());
    }

    #[test]
    fn banner_enters_reflows_depth_and_exits_smoothly() {
        let mut config = config::Config::default();
        config.island.motion = Mode::Spring;
        let t0 = Instant::now();
        let mut motion = Motion::default();

        // First banner arrives at depth 0, slot 0
        let b1 = sample_banner(1);
        motion.follow(std::slice::from_ref(&b1), |_| 80.0, 8.0, &config, t0);
        let p0 = motion.placed(t0);
        assert_eq!(p0.len(), 1);
        assert_eq!(p0[0].out, 0.0);
        assert_eq!(p0[0].depth, 0.0);
        assert!(motion.moving(t0));

        // After settling, b1 is at full extent
        let t1 = t0 + Duration::from_secs(2);
        let p1 = motion.placed(t1);
        assert!((p1[0].out - 1.0).abs() < 0.02);
        assert!(!motion.moving(t1));

        // Second banner arrives at front; b1 reflows to slot 88 and depth 1
        let b2 = sample_banner(2);
        motion.follow(&[b2.clone(), b1.clone()], |_| 80.0, 8.0, &config, t1);
        let t_mid = t1 + config.animation_timings().surface_change / 4;
        let p_mid = motion.placed(t_mid);
        let b1_mid = p_mid.iter().find(|p| p.banner.id == 1).unwrap();
        assert!(b1_mid.slot > 0.0 && b1_mid.slot < 88.0);
        assert!(b1_mid.depth > 0.0 && b1_mid.depth < 1.0);

        let t2 = t1 + Duration::from_secs(2);
        let p2 = motion.placed(t2);
        let b1_settled = p2.iter().find(|p| p.banner.id == 1).unwrap();
        let b2_settled = p2.iter().find(|p| p.banner.id == 2).unwrap();
        assert!((b2_settled.depth - 0.0).abs() < 0.02);
        assert!((b1_settled.depth - 1.0).abs() < 0.02);
        assert!((b1_settled.slot - 88.0).abs() < 0.5);

        // Dismissing b2 marks it leaving and reflows b1 back to depth 0
        motion.follow(std::slice::from_ref(&b1), |_| 80.0, 8.0, &config, t2);
        let p_leave = motion.placed(t2 + Duration::from_millis(60));
        assert!(p_leave.iter().any(|p| p.banner.id == 2 && p.leaving));

        // Once b2 settles out, follow() drops it completely
        let t3 = t2 + Duration::from_secs(2);
        motion.follow(&[b1], |_| 80.0, 8.0, &config, t3);
        let p3 = motion.placed(t3);
        assert_eq!(p3.len(), 1);
        assert_eq!(p3[0].banner.id, 1);
        assert!((p3[0].depth - 0.0).abs() < 0.02);
    }
}
