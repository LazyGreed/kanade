//! A level a Surface sets by a press, a drag along its bar, or the wheel: the speaker's volume on
//! Media and Controls, and the screen's brightness, the microphone's volume and an app's on
//! Controls.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::icon::Icon;
use crate::sources::brightness::Brightness;
use crate::sources::pulse::Audio;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{Center, Color, Cursor, Rectangle, Stack, Start, children, request_frame};
use kanade_runtime::{MutexExt, Widget, service::Service};

use crate::modules;
use crate::sources::audio::{self, Mixer, Node};
use crate::theme::space::TARGET;
use crate::theme::{self, DISABLED};
use crate::view::bar;

// percent per wheel line
const WHEEL: f32 = 5.0;

// the thumb's width, and how long it stays after the last drag or wheel line
const THUMB: f32 = 14.0;
const THUMB_STAYS: Duration = Duration::from_millis(700);

// macOS Control Center capsule slider dimensions
pub(crate) const CAPSULE_HEIGHT: f32 = TARGET;
const CAPSULE_ICON: f32 = 14.0;
const CAPSULE_KNOB: f32 = 20.0;
const CAPSULE_KNOB_INSET: f32 = (CAPSULE_HEIGHT - CAPSULE_KNOB) / 2.0;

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

    fn is_active(self) -> bool {
        let held = ASKED
            .locked()
            .as_ref()
            .is_some_and(|asked| asked.slider == self && asked.at.elapsed() < THUMB_STAYS);

        // the thumb goes a moment after the last move, so one more frame draws it away
        if held {
            request_frame();
        }

        let hovered = HOVERED.locked().is_some_and(|slider| slider == self);

        held || hovered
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
        let active = ring || self.is_active();
        let roles = theme::island();

        let track: Box<dyn Widget> = if active {
            let at = thumb_offset(width, fraction, THUMB);

            Box::new(
                Stack::new(children![
                    Rectangle::new()
                        .width(width)
                        .height(TARGET)
                        .align_child(Start, Center)
                        .child(bar(width, fraction, tone)),
                    Rectangle::new()
                        .width(THUMB)
                        .height(THUMB)
                        .radius(THUMB / 2.0)
                        .fill(roles.on_surface)
                        .border(1.5, theme::faded(roles.surface, 0.85))
                        .translate(at, (TARGET - THUMB) / 2.0),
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
            .on_hover(move |inside| set_hovered(self, inside))
            .on_drag(move |point| {
                crate::view::claim();
                self.set(drag_percent(point.x, width));
            })
            .child(track)
    }

    /*
     * macOS Control Center capsule slider: thick pill track, high-contrast filled capsule with an
     * embedded icon on the left, and a subtle thumb knob highlight on hover, drag, or keyboard ring
     */
    pub fn capsule(
        self,
        width: f32,
        fraction: f32,
        tone: Color,
        icon: Icon,
        muted: bool,
        ring: bool,
    ) -> Rectangle {
        let fraction = clamp_fraction(fraction);
        let active = ring || self.is_active();
        let roles = theme::island();
        let fill_width = capsule_fill_width(width, fraction, CAPSULE_HEIGHT);

        let track = Rectangle::new()
            .width(width)
            .height(CAPSULE_HEIGHT)
            .radius(CAPSULE_HEIGHT / 2.0)
            .continuous()
            .fill(roles.surface_container)
            .border(1.0, theme::faded(roles.outline, 0.45));

        let mut layers: Vec<Box<dyn Widget>> = children![track];

        if fill_width > 0.0 {
            let fill_color = if muted {
                theme::faded(roles.on_surface_variant, 0.45)
            } else {
                tone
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

        // subtle circular knob highlight at the right edge of the fill while hovering, dragging, or ringed
        if active && fill_width > 0.0 {
            let knob_x = capsule_knob_x(width, fraction, CAPSULE_HEIGHT, CAPSULE_KNOB);

            layers.push(Box::new(
                Rectangle::new()
                    .width(CAPSULE_KNOB)
                    .height(CAPSULE_KNOB)
                    .radius(CAPSULE_KNOB / 2.0)
                    .fill(roles.on_surface)
                    .border(1.0, theme::faded(roles.surface, 0.35))
                    .translate(knob_x, CAPSULE_KNOB_INSET),
            ));
        }

        // embedded icon on the left cap, inverted onto the bright filled portion when non-zero
        let icon_ink = if fill_width > 0.0 && !muted {
            roles.surface
        } else {
            roles.on_surface_variant
        };
        let icon_badge = Rectangle::new()
            .width(CAPSULE_HEIGHT)
            .height(CAPSULE_HEIGHT)
            .align_child(Center, Center)
            .child(icon.on(CAPSULE_ICON, icon_ink));

        layers.push(Box::new(icon_badge));

        Rectangle::new()
            .width(width)
            .height(CAPSULE_HEIGHT)
            .radius(CAPSULE_HEIGHT / 2.0)
            .continuous()
            .clip()
            .align_child(Start, Center)
            .cursor(Cursor::Pointer)
            .semantics(move || Semantics::new(Role::Slider, self.semantics_name()).level(fraction))
            .on_hover(move |inside| set_hovered(self, inside))
            .on_drag(move |point| {
                crate::view::claim();
                self.set(drag_percent(point.x, width));
            })
            .child(Stack::new(layers).width(width).height(CAPSULE_HEIGHT))
    }

    // quiet non-interactive capsule track for an unavailable module or backlight-less display
    pub fn disabled_capsule(width: f32, icon: Icon) -> Rectangle {
        let roles = theme::island();

        let track = Rectangle::new()
            .width(width)
            .height(CAPSULE_HEIGHT)
            .radius(CAPSULE_HEIGHT / 2.0)
            .continuous()
            .fill(roles.surface_container)
            .border(1.0, theme::faded(roles.outline, 0.35));

        let icon_badge = Rectangle::new()
            .width(CAPSULE_HEIGHT)
            .height(CAPSULE_HEIGHT)
            .align_child(Center, Center)
            .child(icon.on(CAPSULE_ICON, roles.on_surface_variant));

        Rectangle::new()
            .width(width)
            .height(CAPSULE_HEIGHT)
            .radius(CAPSULE_HEIGHT / 2.0)
            .continuous()
            .opacity(DISABLED)
            .child(
                Stack::new(children![track, icon_badge])
                    .width(width)
                    .height(CAPSULE_HEIGHT),
            )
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

fn set_hovered(slider: Slider, inside: bool) {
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
static HOVERED: Mutex<Option<Slider>> = Mutex::new(None);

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
        let height = 24.0;
        let knob = 20.0;

        assert_eq!(capsule_fill_width(width, 0.0, height), 0.0);
        assert_eq!(capsule_fill_width(width, 1.0, height), width);

        let half = capsule_fill_width(width, 0.5, height);
        assert!((half - (height + (width - height) * 0.5)).abs() < 1e-4);

        let knob_low = capsule_knob_x(width, 0.01, height, knob);
        let knob_high = capsule_knob_x(width, 1.0, height, knob);
        assert!(knob_low >= 2.0);
        assert!((knob_high - (width - knob - 2.0)).abs() < 1e-4);
    }

    #[test]
    fn thumb_offset_clamps_to_track_edges() {
        assert_eq!(thumb_offset(200.0, 0.0, 14.0), 0.0);
        assert_eq!(thumb_offset(200.0, 1.0, 14.0), 186.0);
        assert_eq!(thumb_offset(200.0, 0.5, 14.0), 93.0);
        assert_eq!(thumb_offset(10.0, 0.5, 14.0), 0.0);
    }
}
