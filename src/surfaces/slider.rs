//! A level a Surface sets by a press, a drag along its bar, or the wheel: the speaker's volume on
//! Media and Controls, and the screen's brightness, the microphone's volume and an app's on
//! Controls.

use std::cell::RefCell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::sources::brightness::Brightness;
use crate::sources::pulse::Audio;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{Center, Color, Cursor, Rectangle, Stack, Start, children, request_frame};
use kanade_runtime::{MutexExt, Widget, service::Service};

use crate::island::motion::{Mode, Spring};
use crate::island::timings::Timings;
use crate::modules;
use crate::sources::audio::{self, Mixer, Node};
use crate::theme;
use crate::theme::space::TARGET;
use crate::view::bar;

// percent per wheel line
const WHEEL: f32 = 5.0;

// the thumb's width, and how long it stays after the last drag or wheel line
const THUMB: f32 = 14.0;
const THUMB_STAYS: Duration = Duration::from_millis(700);

// macOS Control Center glass capsule slider dimensions
pub(crate) const CAPSULE_HEIGHT: f32 = 20.0;
const CAPSULE_KNOB: f32 = 16.0;
const CAPSULE_PRESS: Duration = Duration::from_millis(180);
const CAPSULE_REST: f32 = 0.65;

fn knob_size(thumb: f32, width: f32) -> f32 {
    let travel = (CAPSULE_HEIGHT - CAPSULE_KNOB) / (1.0 - CAPSULE_REST);
    (CAPSULE_KNOB + (clamp_fraction(thumb) - CAPSULE_REST) * travel)
        .min(width.max(0.0))
        .min(CAPSULE_HEIGHT)
}

// how long an asked level stands for the device's own
const ASKED_FOR: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    Speaker,
    Brightness,
    Microphone,

    // an app playing or recording sound
    Stream(Node),
}

// clamps a slider fraction cleanly into [0.0, 1.0], treating NaN as 0.0
pub(crate) fn clamp_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

// converts a pointer x coordinate along a track of `width` into a 0..=100 percentage
pub(crate) fn drag_percent(x: f32, width: f32) -> u8 {
    if !x.is_finite() || !width.is_finite() || width <= 0.0 {
        return 0;
    }

    (x / width * 100.0).round().clamp(0.0, 100.0) as u8
}

// steps a 0..=100 level by wheel `lines` (positive lowers), preserving sub-percent carry
pub(crate) fn step_percent(from: u8, carry: f32, lines: f32, step: f32) -> (u8, f32) {
    let carry = if carry.is_finite() { carry } else { 0.0 };
    let lines = if lines.is_finite() { lines } else { 0.0 };
    let steps = carry - lines * step;
    let whole = steps.trunc();
    let raw = f32::from(from) + whole;
    let clamped = raw.clamp(0.0, 100.0) as u8;
    let next_carry = if (clamped == 0 && raw <= 0.0) || (clamped == 100 && raw >= 100.0) {
        0.0
    } else {
        steps - whole
    };

    (clamped, next_carry)
}

// width of the filled capsule pill for `fraction`, keeping at least a circular cap when > 0
pub(crate) fn capsule_fill_width(width: f32, fraction: f32, height: f32) -> f32 {
    let width = width.max(0.0);
    let height = height.max(0.0).min(width);
    let fraction = clamp_fraction(fraction);

    if fraction <= 0.0 {
        0.0
    } else {
        height + (width - height) * fraction
    }
}

// x offset of a centered thumb along a track of `width`
pub(crate) fn thumb_offset(width: f32, fraction: f32, thumb: f32) -> f32 {
    let width = width.max(0.0);
    let thumb = thumb.max(0.0).min(width);
    let fraction = clamp_fraction(fraction);

    (width * fraction - thumb / 2.0).clamp(0.0, (width - thumb).max(0.0))
}

// x offset of the capsule knob nestled inside the right end of the filled capsule
pub(crate) fn capsule_knob_x(width: f32, fraction: f32, height: f32, knob: f32) -> f32 {
    let fill = capsule_fill_width(width, fraction, height);
    let inset = ((height - knob) / 2.0).max(0.0);
    let max_x = (width - knob - inset).max(0.0);

    (fill - knob - inset).clamp(inset.min(max_x), max_x)
}

fn bar_size(thumb: f32, width: f32) -> f32 {
    (THUMB * knob_size(thumb, CAPSULE_HEIGHT) / CAPSULE_KNOB).min(width.max(0.0))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ThumbSurface {
    Media,
    Controls,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ThumbId {
    surface: ThumbSurface,
    visit: u64,
    slider: Slider,
    capsule: bool,
}

struct Thumb {
    id: ThumbId,
    since: Instant,
    spring: Spring<1>,
    seen: bool,
}

#[derive(Default)]
struct Thumbs {
    current: Option<(ThumbSurface, u64)>,
    entries: Vec<Thumb>,
}

impl Thumbs {
    fn begin(&mut self, surface: ThumbSurface, visit: Option<u64>) {
        self.current = visit.map(|v| (surface, v));
        // A fading surface may be drawn alongside the incoming one.
        self.entries.retain_mut(|entry| match visit {
            Some(v) => {
                entry.id.surface == surface
                    && entry.id.visit == v
                    && std::mem::take(&mut entry.seen)
            }
            None => entry.id.surface != surface,
        });
    }

    fn id(&self, slider: Slider, capsule: bool) -> Option<ThumbId> {
        let (surface, visit) = self.current?;
        Some(ThumbId {
            surface,
            visit,
            slider,
            capsule,
        })
    }

    fn sample(
        &mut self,
        id: ThumbId,
        visible: bool,
        asked: Option<Instant>,
        timings: Timings,
        now: Instant,
    ) -> (f32, bool) {
        let rest = if visible { CAPSULE_REST } else { 0.0 };
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            self.entries.push(Thumb {
                id,
                since: Instant::now(),
                spring: Spring::new([rest], timings.motion),
                seen: true,
            });
            return (rest, false);
        };
        entry.seen = true;
        // Device requests are shared, but only input since this thumb appeared can pulse it.
        let age = asked.filter(|at| *at >= entry.since).map(|at| at.elapsed());
        let pressed = age.is_some_and(|age| age < CAPSULE_PRESS);
        let held = !id.capsule && !visible && age.is_some_and(|age| age < THUMB_STAYS);
        let target = if pressed {
            1.0
        } else if held {
            CAPSULE_REST
        } else {
            rest
        };
        let (value, moving) = sample_spring(&mut entry.spring, target, timings, now);
        (value, moving || pressed || held)
    }
}

thread_local! {
    static THUMBS: RefCell<Thumbs> = RefCell::default();
}

pub(super) fn begin_thumbs(surface: ThumbSurface, visit: Option<u64>) {
    THUMBS.with_borrow_mut(|state| state.begin(surface, visit));
}

pub(super) fn sample_spring(
    spring: &mut Spring<1>,
    target: f32,
    timings: Timings,
    now: Instant,
) -> (f32, bool) {
    if timings.motion == Mode::Reduced {
        *spring = Spring::new([target], Mode::Reduced);
    } else if spring.target() != [target] {
        let response = if target > spring.target()[0] {
            timings.expand
        } else {
            timings.collapse
        };
        spring.aim([target], response, timings.motion, now);
    }
    (spring.at(now)[0].clamp(0.0, 1.0), !spring.settled(now))
}

impl Slider {
    // the Module without which nothing reads or sets its device
    fn module(self) -> &'static str {
        match self {
            Slider::Speaker | Slider::Microphone | Slider::Stream(_) => "audio",
            Slider::Brightness => "brightness",
        }
    }

    fn semantics_name(self) -> &'static str {
        match self {
            Slider::Speaker => "volume",
            Slider::Brightness => "brightness",
            Slider::Microphone => "microphone",
            Slider::Stream(_) => "stream",
        }
    }

    pub(super) fn thumb(self, capsule: bool, ring: bool) -> f32 {
        let timings = crate::config::get().animation_timings();
        let asked = ASKED
            .locked()
            .as_ref()
            .filter(|a| a.slider == self)
            .map(|a| a.at);
        let hovered = *HOVERED.locked();
        let (value, moving) = THUMBS.with_borrow_mut(|state| {
            let Some(id) = state.id(self, capsule) else {
                return (0.0, false);
            };
            state.sample(
                id,
                ring || hovered == Some(id),
                asked,
                timings,
                kanade_runtime::clock::now(),
            )
        });
        if moving {
            request_frame();
        }
        value
    }

    // 0 to 100, as the device last reported it; past 100 for an app amplified
    pub fn percent(self) -> u8 {
        match self {
            Slider::Speaker => Audio::read().volume(),
            Slider::Brightness => Brightness::read().percent(),
            Slider::Microphone => Audio::read().microphone_volume(),
            Slider::Stream(node) => Mixer::read()
                .streams
                .iter()
                .find(|stream| stream.node == node)
                .map_or(0, |stream| stream.level.volume),
        }
    }

    // its bar `width` wide and `fraction` filled, pressed or dragged along to set it
    pub fn bar(self, width: f32, fraction: f32, tone: Color) -> Rectangle {
        self.bar_ringed(width, fraction, tone, false)
    }

    /*
     * the same, with a thumb at the end of the fill while the ring is on it, hovered, or just set
     * by a drag or the wheel, so the handle shows when it is being used and the track is quiet
     * when it is not
     */
    pub fn bar_ringed(self, width: f32, fraction: f32, tone: Color, ring: bool) -> Rectangle {
        let fraction = clamp_fraction(fraction);
        let thumb = self.thumb(false, ring);
        let id = THUMBS.with_borrow(|state| state.id(self, false));
        let roles = theme::island();

        let track: Box<dyn Widget> = if thumb > 0.0 {
            let size = bar_size(thumb, width);
            let at = thumb_offset(width, fraction, size);
            let opacity = (thumb / CAPSULE_REST).min(1.0);

            Box::new(
                Stack::new(children![
                    Rectangle::new()
                        .width(width)
                        .height(TARGET)
                        .align_child(Start, Center)
                        .child(bar(width, fraction, tone)),
                    Rectangle::new()
                        .width(size)
                        .height(size)
                        .radius(size / 2.0)
                        .fill(theme::faded(roles.on_surface, opacity))
                        .border(1.5, theme::faded(roles.surface, 0.85 * opacity))
                        .translate(at, (TARGET - size) / 2.0),
                ])
                .width(width)
                .height(TARGET),
            )
        } else {
            Box::new(bar(width, fraction, tone))
        };

        Rectangle::new()
            .width(width)
            .height(TARGET)
            .align_child(Start, Center)
            .cursor(Cursor::Pointer)
            .semantics(move || Semantics::new(Role::Slider, self.semantics_name()).level(fraction))
            .on_hover(move |inside| set_hovered(id, inside))
            .on_drag(move |point| {
                crate::view::claim();
                self.set(drag_percent(point.x, width));
            })
            .child(track)
    }

    /*
     * macOS Control Center glass capsule slider: translucent recessed pill track, luminous tinted
     * fill matching active tiles, and a crisp thumb cap on hover, drag, or keyboard focus
     */
    pub fn capsule(
        self,
        width: f32,
        fraction: f32,
        tone: Color,
        muted: bool,
        thumb: f32,
    ) -> Rectangle {
        let fraction = clamp_fraction(fraction);
        let roles = theme::island();
        let fill_width = capsule_fill_width(width, fraction, CAPSULE_HEIGHT);

        let track = Rectangle::new()
            .width(width)
            .height(CAPSULE_HEIGHT)
            .radius(CAPSULE_HEIGHT / 2.0)
            .continuous()
            .fill(roles.surface_container);

        let mut layers: Vec<Box<dyn Widget>> = children![track];

        if fill_width > 0.0 {
            let fill_color = if let Some(p) = theme::paper() {
                if muted { p.graphite } else { p.cobalt }
            } else if muted {
                theme::faded(roles.on_surface_variant, 0.35)
            } else {
                theme::faded(tone, 0.78)
            };

            layers.push(Box::new(
                Rectangle::new()
                    .width(fill_width)
                    .height(CAPSULE_HEIGHT)
                    .radius(CAPSULE_HEIGHT / 2.0)
                    .continuous()
                    .fill(fill_color),
            ));
        }

        // crisp subtle circular thumb cap at the fill edge while hovering, dragging, or focused
        if thumb > 0.0 {
            let knob = knob_size(thumb, width);
            let knob_x = capsule_knob_x(width, fraction, CAPSULE_HEIGHT, knob);

            layers.push(Box::new(
                Rectangle::new()
                    .width(knob)
                    .height(knob)
                    .radius(knob / 2.0)
                    .fill(theme::faded(roles.on_surface, thumb / CAPSULE_REST))
                    .translate(knob_x, (CAPSULE_HEIGHT - knob) / 2.0),
            ));
        }

        let id = THUMBS.with_borrow(|state| state.id(self, true));
        let pill = Rectangle::new()
            .width(width)
            .height(CAPSULE_HEIGHT)
            .radius(CAPSULE_HEIGHT / 2.0)
            .continuous()
            .clip()
            .align_child(Start, Center)
            .child(Stack::new(layers).width(width).height(CAPSULE_HEIGHT));

        Rectangle::new()
            .width(width)
            .height(TARGET)
            .align_child(Start, Center)
            .cursor(Cursor::Pointer)
            .semantics(move || Semantics::new(Role::Slider, self.semantics_name()).level(fraction))
            .on_hover(move |inside| set_hovered(id, inside))
            .on_drag(move |point| {
                crate::view::claim();
                self.set(drag_percent(point.x, width));
            })
            .child(pill)
    }

    // quiet non-interactive capsule track for an unavailable module or backlight-less display
    pub fn disabled_capsule(width: f32) -> Rectangle {
        let roles = theme::island();

        let track = Rectangle::new()
            .width(width)
            .height(CAPSULE_HEIGHT)
            .radius(CAPSULE_HEIGHT / 2.0)
            .continuous()
            .fill(roles.surface_container);

        Rectangle::new()
            .width(width)
            .height(TARGET)
            .align_child(Start, Center)
            .child(track)
    }

    // down is lower
    pub fn wheel(self, lines: f32) {
        if !modules::on(self.module()) {
            return;
        }

        let mut asked = ASKED.locked();
        let now = Instant::now();

        let (from, carry) = match asked.as_ref() {
            Some(asked) if asked.slider == self && now.duration_since(asked.at) < ASKED_FOR => {
                (asked.percent, asked.carry)
            }
            _ => (self.percent(), 0.0),
        };

        let (percent, next_carry) = step_percent(from, carry, lines, WHEEL);

        *asked = Some(Asked {
            slider: self,
            percent,
            at: now,
            carry: next_carry,
        });
        drop(asked);

        if percent != from {
            self.send(percent);
        }
    }

    fn set(self, percent: u8) {
        if !modules::on(self.module()) {
            return;
        }

        let mut asked = ASKED.locked();
        if let Some(asked) = asked.as_mut()
            && asked.slider == self
            && asked.percent == percent
        {
            asked.at = Instant::now();
            return;
        }

        *asked = Some(Asked {
            slider: self,
            percent,
            at: Instant::now(),
            carry: 0.0,
        });
        drop(asked);

        self.send(percent);
    }

    fn send(self, percent: u8) {
        match self {
            Slider::Speaker => Audio::set_volume(percent),
            Slider::Brightness => Brightness::set(percent),
            Slider::Microphone => Audio::set_microphone_volume(percent),
            Slider::Stream(node) => audio::ask_volume(node, percent),
        }
    }
}

fn set_hovered(slider: Option<ThumbId>, inside: bool) {
    let Some(slider) = slider else { return };
    let mut hovered = HOVERED.locked();
    let next = if inside {
        Some(slider)
    } else if *hovered == Some(slider) {
        None
    } else {
        return;
    };

    if *hovered != next {
        *hovered = next;
        drop(hovered);
        request_frame();
    }
}

/*
 * the level last asked for and when, since a device reports it only after a moment: a wheel spun
 * faster than that steps on from what it asked, not from the old level. And the part of a line
 * too small to move a percent, which a touchpad scrolls in, kept for the next one
 */
struct Asked {
    slider: Slider,
    percent: u8,
    at: Instant,
    carry: f32,
}

static ASKED: Mutex<Option<Asked>> = Mutex::new(None);
static HOVERED: Mutex<Option<ThumbId>> = Mutex::new(None);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_fraction_bounds_and_handles_non_finite() {
        assert_eq!(clamp_fraction(-0.5), 0.0);
        assert_eq!(clamp_fraction(0.0), 0.0);
        assert_eq!(clamp_fraction(0.42), 0.42);
        assert_eq!(clamp_fraction(1.5), 1.0);
        assert_eq!(clamp_fraction(f32::NAN), 0.0);
        assert_eq!(clamp_fraction(f32::INFINITY), 0.0);
    }

    #[test]
    fn drag_percent_clamps_and_guards_invalid_width() {
        assert_eq!(drag_percent(-10.0, 200.0), 0);
        assert_eq!(drag_percent(0.0, 200.0), 0);
        assert_eq!(drag_percent(100.0, 200.0), 50);
        assert_eq!(drag_percent(200.0, 200.0), 100);
        assert_eq!(drag_percent(250.0, 200.0), 100);
        assert_eq!(drag_percent(50.0, 0.0), 0);
        assert_eq!(drag_percent(f32::NAN, 200.0), 0);
    }

    #[test]
    fn step_percent_accumulates_fractional_carry_and_clamps_bounds() {
        // Negative lines scroll up (increase level), positive lines scroll down (decrease)
        let (p1, c1) = step_percent(50, 0.0, -0.1, WHEEL); // +0.5 -> stays 50, carry +0.5
        assert_eq!(p1, 50);
        assert!((c1 - 0.5).abs() < 1e-5);

        let (p2, c2) = step_percent(p1, c1, -0.1, WHEEL); // +0.5 + 0.5 = +1.0 -> 51, carry 0
        assert_eq!(p2, 51);
        assert!(c2.abs() < 1e-5);

        // Clamping at 100 and 0 clears runaway carry
        let (high, c_high) = step_percent(98, 0.0, -1.0, WHEEL);
        assert_eq!(high, 100);
        assert_eq!(c_high, 0.0);

        let (low, c_low) = step_percent(2, 0.0, 1.0, WHEEL);
        assert_eq!(low, 0);
        assert_eq!(c_low, 0.0);
    }

    #[test]
    fn capsule_fill_width_and_knob_stay_inside_track() {
        let width = 300.0;
        let height = CAPSULE_HEIGHT;
        let knob = CAPSULE_KNOB;
        let inset = (height - knob) / 2.0;

        assert_eq!(capsule_fill_width(width, 0.0, height), 0.0);
        assert_eq!(capsule_fill_width(width, 1.0, height), width);

        let half = capsule_fill_width(width, 0.5, height);
        assert!((half - (height + (width - height) * 0.5)).abs() < 1e-4);

        let knob_zero = capsule_knob_x(width, 0.0, height, knob);
        let knob_low = capsule_knob_x(width, 0.01, height, knob);
        let knob_high = capsule_knob_x(width, 1.0, height, knob);
        assert!((knob_zero - inset).abs() < 1e-4);
        assert!(knob_low >= inset);
        assert!((knob_high - (width - knob - inset)).abs() < 1e-4);
    }

    #[test]
    fn capsule_press_grows_around_the_current_level_and_stays_inside() {
        assert_eq!(knob_size(CAPSULE_REST, 300.0), CAPSULE_KNOB);
        assert_eq!(knob_size(1.0, 300.0), CAPSULE_HEIGHT);
        for width in [0.0, 8.0, CAPSULE_HEIGHT, 300.0] {
            for phase in [f32::NAN, -1.0, 0.25, CAPSULE_REST, 1.0, 1.5] {
                let knob = knob_size(phase, width);
                for level in [0.0, 0.01, 0.5, 1.0] {
                    let x = capsule_knob_x(width, level, CAPSULE_HEIGHT, knob);
                    assert!(x >= 0.0 && x + knob <= width + 0.0001);
                    if width >= CAPSULE_HEIGHT {
                        let center = CAPSULE_HEIGHT / 2.0 + (width - CAPSULE_HEIGHT) * level;
                        assert!((x + knob / 2.0 - center).abs() < 0.0001);
                    }
                }
            }
        }
    }

    #[test]
    fn thumb_reverses_in_place_and_reduced_motion_settles_immediately() {
        let mut thumbs = Thumbs::default();
        thumbs.begin(ThumbSurface::Media, Some(1));
        let id = thumbs.id(Slider::Speaker, false).unwrap();
        let normal = Timings::default();
        let reduced = Timings {
            motion: Mode::Reduced,
            ..normal
        };
        let now = Instant::now();
        let mid = now + Duration::from_millis(45);
        assert_eq!(thumbs.sample(id, false, None, normal, now), (0.0, false));
        assert_eq!(thumbs.sample(id, true, None, normal, now), (0.0, true));
        let (pose, moving) = thumbs.sample(id, true, None, normal, mid);
        assert!(moving && pose > 0.0 && pose < CAPSULE_REST);
        assert_eq!(thumbs.sample(id, false, None, normal, mid), (pose, true));
        assert_eq!(
            thumbs.sample(id, true, None, reduced, mid),
            (CAPSULE_REST, false)
        );
        assert_eq!(thumbs.sample(id, false, None, reduced, mid), (0.0, false));
        assert_eq!(thumbs.sample(id, false, None, normal, mid), (0.0, false));
    }

    #[test]
    fn speaker_feedback_is_local_to_the_visible_thumb_and_visit() {
        let mut thumbs = Thumbs::default();
        let timings = Timings {
            motion: Mode::Reduced,
            ..Timings::default()
        };
        thumbs.begin(ThumbSurface::Media, Some(1));
        let media = thumbs.id(Slider::Speaker, false).unwrap();
        thumbs.sample(media, false, None, timings, Instant::now());
        let input = Instant::now();
        assert_eq!(
            thumbs.sample(media, false, Some(input), timings, input),
            (1.0, true)
        );
        thumbs.begin(ThumbSurface::Controls, Some(1));
        let mixer = thumbs.id(Slider::Speaker, false).unwrap();
        assert!(media != mixer && mixer != thumbs.id(Slider::Speaker, true).unwrap());
        assert_eq!(
            thumbs.sample(mixer, false, Some(input), timings, input),
            (0.0, false)
        );
        thumbs.begin(ThumbSurface::Media, None);
        assert!(thumbs.id(Slider::Speaker, false).is_none());
        assert_eq!(thumbs.entries.len(), 1);
        thumbs.begin(ThumbSurface::Controls, Some(2));
        assert!(thumbs.entries.is_empty());
    }

    #[test]
    fn standard_thumb_grows_without_moving_the_level_or_overflowing() {
        assert_eq!(bar_size(CAPSULE_REST, 200.0), THUMB);
        assert!(bar_size(1.0, 200.0) > THUMB);
        for width in [0.0, 6.0, 200.0] {
            for phase in [0.1, CAPSULE_REST, 1.0] {
                let size = bar_size(phase, width);
                assert_eq!(thumb_offset(width, 0.5, size) + size / 2.0, width / 2.0);
                assert!(thumb_offset(width, 1.0, size) + size <= width);
            }
        }
    }

    #[test]
    fn thumb_offset_clamps_to_track_edges() {
        assert_eq!(thumb_offset(200.0, 0.0, 14.0), 0.0);
        assert_eq!(thumb_offset(200.0, 1.0, 14.0), 186.0);
        assert_eq!(thumb_offset(200.0, 0.5, 14.0), 93.0);
        assert_eq!(thumb_offset(10.0, 0.5, 14.0), 0.0);
    }
}
