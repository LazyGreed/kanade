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
    pub leaving: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Motion {
    // the ones going first, under the rest, then the shown, nearest the Island first
    cards: Vec<Card>,
}

impl Motion {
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
            self.cards.clear();
        }

        // a reload may have changed the motion: each taken from where it stands
        for card in &mut self.cards {
            if card.out.mode() != motion {
                card.out = Spring::new(card.out.at(now), motion);
                card.slot = Spring::new(card.slot.at(now), motion);
                card.depth = Spring::new(card.depth.at(now), motion);
            }
        }

        for card in &mut self.cards {
            let stays = shown.iter().any(|banner| banner.id == card.banner.id);

            if !stays && !card.leaving {
                card.leaving = true;

                // going, it never swings back out of the Island
                card.out.damp(CRITICAL);
                card.out.to([0.0], timings.collapse, now);
            }
        }

        self.cards
            .retain(|card| !(card.leaving && card.out.settled(now)));

        // the ones going and not shown again, under the rest
        let mut cards: Vec<Card> = self
            .cards
            .iter()
            .filter(|card| card.leaving && !shown.iter().any(|banner| banner.id == card.banner.id))
            .cloned()
            .collect();
        let mut slot = 0.0;

        for (index, banner) in shown.iter().enumerate() {
            let depth_target = index as f32 * DEPTH_UNIT;
            let card = match self.cards.iter().find(|card| card.banner.id == banner.id) {
                Some(card) => {
                    let mut card = card.clone();

                    // shown again before it was gone, it comes back out from where it is
                    if card.leaving {
                        card.leaving = false;
                        card.out.damp(damping);
                    }

                    // and one taken from where it stood by a reload heads on out
                    if card.out.target() != [OUT] {
                        card.out.to([OUT], timings.expand, now);
                    }

                    if card.slot.target() != [slot] {
                        card.slot.damp(damping);
                        card.slot.to([slot], timings.surface_change, now);
                    }

                    if card.depth.target() != [depth_target] {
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
                        out.to([OUT], timings.expand, now);
                    } else {
                        out = Spring::new([OUT], motion);
                    }

                    // it comes out where it goes, the rest make room
                    Card {
                        banner: banner.clone(),
                        out,
                        slot: Spring::new([slot], motion),
                        depth: Spring::new([depth_target], motion),
                        leaving: false,
                    }
                }
            };

            slot += height(banner) + gap;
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
            [&card.out, &card.slot, &card.depth]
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
