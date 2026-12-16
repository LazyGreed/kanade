//! A Presentation change combines geometry and content crossfade in one motion.
//! The crossfade covers anything the body shows: a Presentation, or what one shows of an Activity.
//! Driven by the morph's progress, not a timer of its own: the old content fades out over
//! the first part of the morph and the new fades in after it, so at most one shows at once.
//! A morph that changes its mind takes over whatever shows, at its current opacity, so nothing pops.
//!
//! A `Dissolve` is for content that changes inside a form that stays put, like a new track's art:
//! the new rises over the old on its own spring, so the old still shows beneath it and nothing dips.

use std::time::{Duration, Instant};

use super::motion::{Mode, Spring};

// Both legs meet at one instant. A title swap stays symmetric about its midpoint.
const CROSSOVER: f32 = 0.45;
const IN_END: f32 = 0.92;

// Sections rise in order while content arrives; long Surfaces share the last section's start.
pub fn section_pose(section: usize, arrival: f32, mode: Mode) -> (f32, f32) {
    let start = section.min(5) as f32 * 0.08;
    let share = ((arrival - start) / 0.56).clamp(0.0, 1.0);
    let opacity = 1.0 - (1.0 - share).powi(4);
    let lift = if mode == Mode::Reduced {
        0.0
    } else {
        // Keep moving after the labels become legible, easing to rest at the destination.
        let distance = 8.0 + 2.0 * section.min(5) as f32;
        distance * (1.0 - share).powi(2) * (1.0 + 2.0 * share)
    };
    (opacity, lift)
}

fn fade_in(progress: f32, start: f32) -> f32 {
    let raw = ((progress - start) / (IN_END - start)).clamp(0.0, 1.0);
    1.0 - (1.0 - raw).powi(3)
}

#[derive(Debug, Clone)]
pub struct Crossfade<T> {
    // what showed when the current leg began, and how strongly
    from: Option<(T, f32)>,

    to: T,

    // how strongly `to` already showed when the leg began, nonzero only on a way back
    start: f32,

    // Section arrival is independent of the outer fade: outgoing content keeps its displayed lift.
    from_arrival: f32,
    arrival: f32,

    // Horizontal positions at the start of each half, and where the outgoing half ends.
    from_x: f32,
    to_x: f32,
    exit_x: f32,
}

// what a Crossfade can show
pub trait InPlace: Clone + PartialEq {
    // `next` is this content changed where it stands, like a level that moved, so it does not fade
    fn in_place(&self, next: &Self) -> bool {
        self == next
    }
}

impl<T: InPlace> Crossfade<T> {
    // settled on `content`
    pub fn new(content: T) -> Self {
        Self {
            from: None,
            to: content,
            start: 1.0,
            from_arrival: 1.0,
            arrival: 1.0,
            from_x: 0.0,
            to_x: 0.0,
            exit_x: 0.0,
        }
    }

    pub fn target(&self) -> &T {
        &self.to
    }

    // Below half opacity, shorten the exit in proportion to what remains visible.
    // Slide, opacity and section lift must all change hands on the same frame.
    fn crossover(&self) -> f32 {
        self.from
            .as_ref()
            .map_or(0.0, |(_, opacity)| CROSSOVER * (2.0 * opacity).min(1.0))
    }

    fn exit(&self, progress: f32) -> f32 {
        (progress / self.crossover()).clamp(0.0, 1.0)
    }

    pub fn outgoing(&self, progress: f32) -> Option<&T> {
        self.from
            .as_ref()
            .filter(|(_, opacity)| *opacity > 0.0 && progress < self.crossover())
            .map(|(content, _)| content)
    }

    /*
     * a new leg toward `next`, begun at `progress` of the current one, and whether it began one:
     * content changed in place takes over the current leg's place as it is
     */
    pub fn to(&mut self, next: T, progress: f32, slide: f32) -> bool {
        if self.to.in_place(&next) {
            self.to = next;
            return false;
        }

        let showing = self.shown(progress).into_iter().flatten().next();
        let arrival = self.arrival(progress);

        let x = self.offset(progress, Mode::Spring);
        self.from_x = x;
        self.to_x = slide;
        self.exit_x = -slide;
        (self.from, self.start, self.arrival) = match showing {
            Some((content, opacity)) if content.in_place(&next) => {
                self.to_x = x;
                (None, opacity, arrival)
            }
            showing => (showing, 0.0, 0.0),
        };
        self.from_arrival = arrival;

        self.to = next;
        true
    }

    /*
     * the current leg, at `progress`, made the start of a new one with the same content: what shows
     * keeps its opacity, so a body re-aimed mid-leg or settled shows no fade again
     */
    pub fn rebase(&mut self, progress: f32) {
        if progress >= 1.0 {
            self.from = None;
            self.start = 1.0;
            self.arrival = 1.0;
            self.to_x = 0.0;
            return;
        }
        let [from, to] = self.shown(progress);
        let into = self.enter(progress);
        let arrival = self.incoming_arrival(progress);

        self.from_x = self.offset(progress, Mode::Spring);
        self.to_x *= 1.0 - into;
        self.from = from;
        self.start = to.map_or(0.0, |(_, opacity)| opacity);
        self.arrival = arrival;
    }

    // A reversal has nothing left to clear. Resume from the displayed opacity
    // immediately, including when the new request lands in the empty handoff.
    fn enter(&self, progress: f32) -> f32 {
        if self.from.is_none() {
            1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3)
        } else {
            fade_in(progress, self.crossover())
        }
    }

    // what shows at `progress` of the current leg, and how strongly; never both at once
    pub fn shown(&self, progress: f32) -> [Option<(T, f32)>; 2] {
        let into = self.enter(progress);

        let from = self.from.as_ref().and_then(|(content, opacity)| {
            let opacity = opacity * (1.0 - self.exit(progress).powi(2));
            (opacity > 0.0).then(|| (content.clone(), opacity))
        });
        let opacity = self.start + (1.0 - self.start) * into;
        let to = (opacity > 0.0).then(|| (self.to.clone(), opacity));
        [from, to]
    }

    pub fn offset(&self, progress: f32, mode: Mode) -> f32 {
        if mode == Mode::Reduced {
            0.0
        } else if self.outgoing(progress).is_some() {
            self.from_x + (self.exit_x - self.from_x) * self.exit(progress)
        } else {
            self.to_x * (1.0 - self.enter(progress))
        }
    }

    // Opacity rises quickly. Give the spatial stagger the full incoming interval.
    fn incoming_arrival(&self, progress: f32) -> f32 {
        let start = self.crossover();
        let fraction = ((progress - start) / (IN_END - start)).clamp(0.0, 1.0);
        self.arrival + (1.0 - self.arrival) * fraction
    }

    // The view applies this same arrival to every section, including while it fades out.
    pub fn arrival(&self, progress: f32) -> f32 {
        if self.outgoing(progress).is_some() {
            self.from_arrival
        } else {
            self.incoming_arrival(progress)
        }
    }
}

// an untouched island rests, with nothing to show
impl<T: InPlace + Default> Default for Crossfade<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

/*
 * the new content rising over the old in place, both showing until it arrives. Its own spring,
 * since the body does not move; under reduced motion its fade uses the configured response
 */
#[derive(Debug, Clone, PartialEq)]
pub struct Dissolve<T> {
    // Frozen bottom-to-top cover opacities at the last interruption.
    from: Vec<(T, f32)>,

    to: T,

    // The blend at reversal, then progress along the remaining distance.
    start: f32,
    rise: Spring<1>,
}

impl<T: InPlace> Dissolve<T> {
    // settled on `content`
    pub fn new(content: T, mode: Mode) -> Self {
        Self {
            from: Vec::new(),
            to: content,
            start: 1.0,
            rise: Spring::new([1.0], mode),
        }
    }

    pub fn target(&self) -> &T {
        &self.to
    }

    pub(super) fn set_mode(&mut self, mode: Mode) {
        if self.rise.mode() != mode {
            self.from.clear();
            self.rise = Spring::new([1.0], mode);
        }
    }

    // Only a two-cover reversal can exchange the layers and complement the rise.
    pub fn to(&mut self, next: T, response: Duration, now: Instant) {
        if self.to.in_place(&next) {
            self.to = next;
            return;
        }

        let previous = std::mem::replace(&mut self.to, next);

        let rise = self.rise(now);
        self.start = 0.0;
        if rise >= 1.0 {
            self.from.clear();
        } else if self.from.len() == 1 && self.from(now).is_some_and(|old| old.in_place(&self.to)) {
            self.from.clear();
            self.start = 1.0 - rise;
            if self.start == 1.0 {
                self.rise.arrive();
                return;
            }
        }
        if self.from.is_empty() {
            self.from.push((previous, 1.0));
        } else if rise > 0.0 {
            self.from.push((previous, rise));
            // During sustained skips, drop the least visible overlay and keep the opaque base.
            if self.from.len() > 16 {
                let mut remaining = 1.0;
                let mut weakest = (1, 1.0);
                for (index, &(_, alpha)) in self.from.iter().enumerate().skip(1).rev() {
                    let weight = remaining * alpha;
                    if weight < weakest.1 {
                        weakest = (index, weight);
                    }
                    remaining *= 1.0 - alpha;
                }
                self.from.remove(weakest.0);
            }
        }
        self.rise = Spring::new([0.0], self.rise.mode());
        self.rise.to([1.0], response, now);
    }

    // what still shows beneath at `now`, none once the new one covers it
    pub fn from(&self, now: Instant) -> Option<&T> {
        self.layers(now).last().map(|(content, _)| content)
    }

    pub fn layers(&self, now: Instant) -> &[(T, f32)] {
        if self.settled(now) { &[] } else { &self.from }
    }

    // how strongly the new one shows over it, 0 to 1
    pub fn rise(&self, now: Instant) -> f32 {
        self.start + (1.0 - self.start) * self.rise.progress(now)
    }

    pub fn settled(&self, now: Instant) -> bool {
        self.rise.settled(now)
    }
}

// Symmetric text opacity keeps a title at the same strength when the covers reverse.
pub fn swap<T: PartialEq>(from: Option<(T, f32)>, to: T, rise: f32) -> (T, f32) {
    match from {
        Some((from, opacity)) if from == to => (to, opacity + (1.0 - opacity) * rise),
        Some((from, opacity)) if rise < 0.5 => (from, opacity * fade_in(1.0 - rise, 0.5)),
        Some(_) => (to, fade_in(rise, 0.5)),
        None => (to, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl InPlace for u8 {}

    fn showing(fade: &Crossfade<u8>, progress: f32) -> f32 {
        fade.shown(progress)
            .into_iter()
            .flatten()
            .next()
            .map_or(0.0, |(_, opacity)| opacity)
    }

    // however it got there, a settled Crossfade shows its content whole and nothing leaving
    #[test]
    fn a_settled_crossfade_shows_one_whole() {
        let mut fade = Crossfade::new(1);

        fade.to(2, 0.0, 0.0);
        fade.to(3, 0.3, 0.0);
        fade.rebase(0.6);
        fade.to(1, 0.2, 0.0);

        assert_eq!(fade.shown(1.0), [None, Some((1, 1.0))]);
    }

    // a change of mind, back to what fades out or on to a third, shows what it was showing
    #[test]
    fn a_change_of_mind_never_jumps_what_shows() {
        for progress in [0.25, 0.5, 0.75] {
            for next in [1, 3] {
                let mut fade = Crossfade::new(1);

                fade.to(2, 0.0, 0.0);

                let before = showing(&fade, progress);

                fade.to(next, progress, 0.0);

                assert!(
                    (showing(&fade, 0.0) - before).abs() < 1e-6,
                    "{next} at {progress}"
                );
            }
        }
    }

    #[test]
    fn a_reversal_or_an_empty_handoff_recovers_immediately() {
        for progress in [0.2, 0.44, CROSSOVER] {
            let mut fade = Crossfade::new(1);
            fade.to(2, 0.0, 0.0);
            let before = showing(&fade, progress);
            fade.to(1, progress, 0.0);
            assert_eq!(showing(&fade, 0.0), before);
            assert!(showing(&fade, 0.1) > before);
        }
    }

    #[test]
    fn faint_interrupted_forms_yield_early_without_jumping() {
        for p in [0.42, 0.48] {
            let mut fade = Crossfade::new(1);
            fade.to(2, 0.0, 20.0);
            let opacity = showing(&fade, p);
            let x = fade.offset(p, Mode::Spring);
            let arrival = fade.arrival(p);
            fade.to(3, p, -20.0);
            assert_eq!(showing(&fade, 0.0), opacity);
            assert_eq!(fade.offset(0.0, Mode::Spring), x);
            assert_eq!(fade.arrival(0.0), arrival);
            assert_eq!(fade.shown(fade.crossover()), [None, None]);
            assert!(matches!(fade.shown(0.2), [None, Some((3, _))]));
            assert!(fade.arrival(0.2) > 0.0);
            assert_eq!(fade.offset(0.2, Mode::Reduced), 0.0);
        }
    }

    #[test]
    fn reversing_a_track_keeps_cover_and_title_opacity() {
        let start = Instant::now();
        let response = Duration::from_millis(100);
        for mode in [Mode::Spring, Mode::Reduced] {
            for elapsed in [0, 15, 65] {
                let mut track = Dissolve::new(1u8, mode);
                track.to(2, response, start);
                let now = start + Duration::from_millis(elapsed);
                let before = track.rise(now);
                let line = swap(track.layers(now).last().copied(), *track.target(), before);
                track.to(1, response, now);
                assert!((track.rise(now) + before - 1.0).abs() < 1e-6);
                let after = swap(
                    track.layers(now).last().copied(),
                    *track.target(),
                    track.rise(now),
                );
                assert_eq!(line.0, after.0);
                assert!((line.1 - after.1).abs() < 1e-6);
                assert_eq!(track.settled(now), elapsed == 0);
                assert!(track.settled(now + response * 3));
            }
        }
    }

    #[test]
    fn repeated_quick_skips_keep_the_dominant_base_and_bound_the_stack() {
        let start = Instant::now();
        let response = Duration::from_millis(100);
        let mut track = Dissolve::new(0u8, Mode::Reduced);
        for next in 1..=32 {
            let now = start + Duration::from_millis(u64::from(next));
            track.to(next, response, now);
            assert_eq!(track.layers(now).first(), Some(&(0, 1.0)));
            assert!(track.layers(now).len() <= 16);
        }
    }

    #[test]
    fn surface_slide_has_one_crossover_and_preserves_sampled_positions() {
        for slide in [-20.0, 20.0] {
            let mut fade = Crossfade::new(1);
            fade.to(2, 0.0, slide);
            assert!(showing(&fade, 0.25) > 0.6);
            assert_eq!(fade.shown(CROSSOVER), [None, None]);
            for step in 1..100 {
                let p = step as f32 / 100.0;
                if p != CROSSOVER {
                    assert_eq!(fade.shown(p).iter().flatten().count(), 1);
                }
                assert_eq!(fade.offset(p, Mode::Reduced), 0.0);
            }
            assert!(fade.offset(0.2, Mode::Spring) * slide < 0.0);
            assert!(fade.offset(0.6, Mode::Spring) * slide > 0.0);
            for p in [0.2, 0.6] {
                let x = fade.offset(p, Mode::Spring);
                for next in [1, 3] {
                    let mut changed = fade.clone();
                    changed.to(next, p, -slide);
                    assert_eq!(changed.offset(0.0, Mode::Spring), x);
                    assert_eq!(showing(&changed, 0.0), showing(&fade, p));
                    let sampled = changed.offset(0.15, Mode::Spring);
                    changed.rebase(0.15);
                    assert_eq!(changed.offset(0.0, Mode::Spring), sampled);
                    assert_eq!(changed.offset(1.0, Mode::Spring), 0.0);
                }
            }
        }
    }

    #[test]
    fn interrupted_content_keeps_its_section_pose() {
        for progress in [0.6, 0.75, 0.9] {
            for next in [1, 3] {
                let mut fade = Crossfade::new(1);
                fade.to(2, 0.0, 0.0);
                let arrival = fade.arrival(progress);
                let opacity = showing(&fade, progress);
                fade.to(next, progress, 0.0);
                assert_eq!(fade.arrival(0.0), arrival);
                assert_eq!(showing(&fade, 0.0), opacity);
                assert_eq!(fade.arrival(0.2), arrival);
                fade.rebase(0.2);
                assert_eq!(fade.arrival(0.0), arrival);
                assert_eq!(fade.arrival(1.0), 1.0);
            }
        }
    }

    #[test]
    fn reaim_during_outgoing_half_keeps_the_incoming_entrance() {
        let mut fade = Crossfade::new(1);
        fade.to(2, 0.0, 0.0);
        fade.rebase(0.2);
        assert_eq!(fade.arrival(0.0), 1.0);
        assert_eq!(fade.arrival(CROSSOVER), 0.0);
        assert!(fade.arrival(0.75) > 0.0 && fade.arrival(0.75) < 1.0);

        fade.to(3, 0.75, 0.0);
        let frozen = fade.arrival(0.2);
        fade.rebase(0.2);
        assert_eq!(fade.arrival(0.0), frozen);
        assert_eq!(fade.arrival(CROSSOVER), 0.0);
    }

    #[test]
    fn section_pose_is_monotonic_and_respects_reduced_motion() {
        let (o0, l0) = section_pose(0, 0.0, Mode::Spring);
        let (o1, l1) = section_pose(0, 0.3, Mode::Spring);
        let (o2, l2) = section_pose(0, 1.0, Mode::Spring);
        assert_eq!((o0, l0), (0.0, 8.0));
        assert!(o1 > o0 && o1 < o2);
        assert!(l1 < l0 && l1 > l2);
        assert_eq!((o2, l2), (1.0, 0.0));

        let (ro, rl) = section_pose(2, 0.4, Mode::Reduced);
        assert!(ro > 0.0 && ro < 1.0);
        assert_eq!(rl, 0.0);
    }

    #[test]
    fn ordinary_handoffs_have_no_empty_interval_or_overlap() {
        let mut fade = Crossfade::new(1);
        fade.to(2, 0.0, 0.0);
        assert!(showing(&fade, 0.25) > 0.6);
        assert_eq!(fade.shown(IN_END), [None, Some((2, 1.0))]);
        for step in 0..=1000 {
            let p = step as f32 / 1000.0;
            let [a, b] = fade.shown(p);
            assert_eq!(a.is_some(), p < CROSSOVER, "outgoing at p={p}");
            assert_eq!(b.is_some(), p > CROSSOVER, "incoming at p={p}");
        }
    }
}
