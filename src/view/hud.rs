//! Device transitions and floating OSD capsules over the Island.

use std::time::{Duration, Instant};

use kanade_runtime::ui::{Role, Semantics};

use kanade_runtime::{
    Center, End, Monitor, Padding, Rectangle, Row, Stack, Start, Text, Widget, children,
};

use crate::island::activity::{Class, Detail, Hardware, Layout, Mode};
use crate::island::geometry::{self, Edge};
use crate::island::motion::Mode as Motion;
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::pane;
use crate::sources::devices;
use crate::theme;

use super::status::{Level, LevelForm, layout_semantics, mode_semantics, mode_spec};

const HUD_HEIGHT: f32 = 34.0;
const HUD_MARGIN: f32 = 10.0;
const HUD_MIN_WIDTH: f32 = 160.0;
const HUD_MAX_WIDTH: f32 = 224.0;
const HUD_MIN_BODY_HEIGHT: f32 = 44.0;

// whether the active body has enough room to host a floating OSD capsule cleanly
fn hud_fits(body: geometry::Rect) -> bool {
    body.width >= HUD_MIN_WIDTH && body.height >= HUD_MIN_BODY_HEIGHT
}

// responsive capsule width inside the active Island body
fn hud_capsule_width(body_width: f32) -> f32 {
    (body_width - 2.0 * HUD_MARGIN).clamp(HUD_MIN_WIDTH - 12.0, HUD_MAX_WIDTH)
}

/*
 * Floating Dynamic Island OSD capsule: surfaces transient volume, brightness, keyboard backlight,
 * mode, or layout feedback over a Peek or Expanded Surface without displacing it.
 */
pub(super) fn hud(
    island: &IslandService,
    monitor: &Monitor,
    body: geometry::Rect,
    hang: geometry::Hang,
    now: Instant,
) -> Option<Rectangle> {
    let presentation = island.presentation(&monitor.name);
    let small = matches!(
        presentation,
        Presentation::Compact | Presentation::Split | Presentation::Peek
    );
    if !small && !hud_fits(body) {
        return None;
    }
    let frame = island.frame(&monitor.name, now);
    let primary = frame.primary.as_ref()?;
    if small && let Detail::Hardware(event) = primary.detail() {
        // Only the incoming form may carry this event. A pinned Peek can show another activity.
        let [_, incoming] = island.content(&monitor.name, now);
        let (content, opacity) = incoming?;
        if content.activity.as_ref() != Some(primary) {
            return None;
        }
        let sideways = hang.sideways() && presentation != Presentation::Peek;
        return Some(device_feedback(island, event, body, sideways, opacity, now));
    }
    if !hud_fits(body) || !island.floats(&monitor.name, &frame) {
        return None;
    }
    let width = hud_capsule_width(body.width);
    let level = |level: Level| {
        level.render(
            shell(width),
            width,
            LevelForm::Floating,
            island.progress(primary, now),
        )
    };
    let inner = match primary.detail() {
        Detail::Volume(volume) => level(Level::volume(volume)),
        Detail::Brightness(percent) => level(Level::brightness(*percent)),
        Detail::Keyboard(percent) => level(Level::keyboard(*percent)),
        Detail::Mode(mode) => mode_capsule(*mode, width).semantics(|| mode_semantics(*mode)),
        Detail::Layout(layout) => {
            layout_capsule(layout, width).semantics(|| layout_semantics(layout))
        }
        _ => return None,
    };

    let top = match (hang.edge, presentation) {
        (Edge::Bottom, _) => None,
        (_, Presentation::Expanded(Surface::Controls)) => crate::surfaces::controls::hud_space()
            .and_then(|(left, right)| header_padding(body.width, width, left, right)),
        _ => Some(Padding {
            top: HUD_MARGIN,
            ..Padding::default()
        }),
    };
    let rect = match top {
        None => Rectangle::new()
            .width(body.width)
            .height(body.height)
            .padding(Padding {
                bottom: HUD_MARGIN,
                ..Padding::default()
            })
            .align_child(Center, End)
            .child(inner),
        Some(padding) => Rectangle::new()
            .width(body.width)
            .height(body.height)
            .padding(padding)
            .align_child(Center, Start)
            .child(inner),
    };

    Some(rect)
}

fn header_padding(body: f32, width: f32, left: f32, right: f32) -> Option<Padding> {
    (body - left - right >= width).then_some(Padding {
        top: HUD_MARGIN,
        left,
        right,
        ..Padding::default()
    })
}

// A short trace runs in the clear margin below the title. It never changes layout or hit targets.
fn device_feedback(
    island: &IslandService,
    event: &Hardware,
    body: geometry::Rect,
    sideways: bool,
    opacity: f32,
    now: Instant,
) -> Rectangle {
    let label = match event.class {
        Class::Charger => "Power",
        Class::Bluetooth => "Bluetooth",
        Class::Output => "Audio output",
        Class::Wifi => "Wi-Fi",
    };
    let layer = Rectangle::new()
        .width(body.width)
        .height(body.height)
        .align_child(Start, Start)
        .semantics(|| {
            Semantics::new(Role::Item, "device")
                .label(label)
                .content(format!("{}, {}", event.title, event.line))
        });
    let timings = island.timings();
    let Some(t) = trace_phase(timings.motion, timings.expand, devices::age(event, now)) else {
        return layer;
    };
    kanade_runtime::request_frame();
    let along = if sideways { body.height } else { body.width };
    let span = (along * 0.45).min(96.0);
    let start = (along - span) / 2.0;
    let tone = theme::faded(theme::island().primary, opacity * (1.0 - t * t));
    let stroke = |offset: f32, length: f32| {
        let at = start + offset * span;
        let length = (length * span).max(2.0);
        let (width, height, x, y) = if sideways {
            (2.0, length, body.width - 4.0, at)
        } else {
            (length, 2.0, at, body.height - 4.0)
        };
        Rectangle::new()
            .width(width)
            .height(height)
            .radius(1.0)
            .fill(tone)
            .translate(x, y)
    };
    let eased = 1.0 - (1.0 - t).powi(3);
    let marks = match event.class {
        Class::Charger => children![stroke(0.0, eased)],
        Class::Bluetooth => {
            let gap = 0.38 * (1.0 - eased);
            children![stroke(0.0, 0.5 - gap), stroke(0.5 + gap, 0.5 - gap)]
        }
        Class::Output | Class::Wifi => children![stroke(0.75 * eased, 0.25)],
    };
    layer.child(Stack::new(marks).width(body.width).height(body.height))
}

fn trace_phase(motion: Motion, expand: Duration, age: Option<Duration>) -> Option<f32> {
    let age = age?;
    let duration = (expand * 4).min(Duration::from_millis(950));
    (motion == Motion::Spring && age < duration).then(|| age.as_secs_f32() / duration.as_secs_f32())
}

fn shell(width: f32) -> Rectangle {
    Rectangle::new()
        .width(width)
        .height(HUD_HEIGHT)
        .radius(HUD_HEIGHT / 2.0)
        .continuous()
        .fill(pane::body_fill())
        .border(1.0, theme::pane_rim())
}

fn capsule_shell(width: f32, inset_left: f32, inset_right: f32, content: Row) -> Rectangle {
    shell(width)
        .padding(Padding {
            top: 0.0,
            right: inset_right,
            bottom: 0.0,
            left: inset_left,
        })
        .align_child(Start, Center)
        .child(content)
}

fn mode_capsule(mode: Mode, width: f32) -> Rectangle {
    let (icon, name) = mode_spec(mode);
    let roles = theme::island();
    let on = mode.on();
    let lamp = 22.0;

    let badge = Rectangle::new()
        .width(lamp)
        .height(lamp)
        .radius(lamp / 2.0)
        .continuous()
        .fill(if on {
            roles.primary
        } else {
            roles.surface_container_high
        })
        .align_child(Center, Center)
        .child(icon.on(
            (lamp * 0.58).round(),
            if on {
                roles.on_primary
            } else {
                roles.on_surface_variant
            },
        ));

    let inset_left = 7.0;
    let inset_right = 13.0;
    let gap = 8.0;
    let state_width = 26.0;
    let title_width = (width - inset_left - inset_right - lamp - state_width - 2.0 * gap).max(40.0);

    capsule_shell(
        width,
        inset_left,
        inset_right,
        Row::new(vec![
            Box::new(badge) as Box<dyn Widget>,
            Box::new(
                Rectangle::new()
                    .width(title_width)
                    .height(lamp)
                    .align_child(Start, Center)
                    .child(
                        Text::new(name)
                            .size(theme::text::LABEL)
                            .color(roles.on_surface)
                            .weight(theme::text::SEMIBOLD)
                            .elide(),
                    ),
            ),
            Box::new(
                Rectangle::new()
                    .width(state_width)
                    .height(lamp)
                    .align_child(End, Center)
                    .child(
                        Text::new(if on { "On" } else { "Off" })
                            .size(theme::text::LABEL_SMALL)
                            .color(if on {
                                roles.primary
                            } else {
                                roles.on_surface_variant
                            })
                            .weight(if on {
                                theme::text::SEMIBOLD
                            } else {
                                theme::text::MEDIUM
                            }),
                    ),
            ),
        ])
        .gap(gap)
        .align(Center),
    )
}

fn layout_capsule(layout: &Layout, width: f32) -> Rectangle {
    let roles = theme::island();
    let lamp = 22.0;
    let inset_left = 7.0;
    let inset_right = 13.0;
    let gap = 8.0;
    let title_width = (width - inset_left - inset_right - lamp - gap).max(40.0);

    let badge = Rectangle::new()
        .width(lamp)
        .height(lamp)
        .radius(lamp / 2.0)
        .continuous()
        .fill(roles.primary)
        .align_child(Center, Center)
        .child(
            Text::new(layout.short.as_str())
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_primary)
                .weight(theme::text::SEMIBOLD)
                .tight(),
        );

    capsule_shell(
        width,
        inset_left,
        inset_right,
        Row::new(children![
            badge,
            Rectangle::new()
                .width(title_width)
                .height(lamp)
                .align_child(Start, Center)
                .child(
                    Text::new(layout.name.as_str())
                        .size(theme::text::LABEL)
                        .color(roles.on_surface)
                        .weight(theme::text::SEMIBOLD)
                        .elide(),
                ),
        ])
        .gap(gap)
        .align(Center),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_trace_obeys_motion_and_stops_requesting_frames() {
        let expand = Duration::from_millis(150);
        let phase = |motion, ms| trace_phase(motion, expand, Some(Duration::from_millis(ms)));
        assert_eq!(phase(Motion::Reduced, 100), None);
        assert_eq!(phase(Motion::Spring, 300), Some(0.5));
        assert_eq!(phase(Motion::Spring, 600), None);
        assert_eq!(trace_phase(Motion::Spring, expand, None), None);
        assert_eq!(
            trace_phase(Motion::Spring, Duration::ZERO, Some(Duration::ZERO)),
            None
        );
    }

    #[test]
    fn hud_fits_requires_minimum_body_dimensions() {
        assert!(!hud_fits(geometry::Rect {
            x: 0.0,
            y: 0.0,
            width: 150.0,
            height: 32.0,
        }));
        assert!(hud_fits(geometry::Rect {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 52.0,
        }));
    }

    #[test]
    fn controls_hud_clears_title_and_edit_or_uses_bottom() {
        let body = geometry::CONTROLS.width;
        let width = hud_capsule_width(body);
        let padding = header_padding(body, width, 152.0, 50.0).unwrap();
        let x = padding.left + (body - padding.left - padding.right - width) / 2.0;
        assert!(x >= 152.0 && x + width <= body - 50.0);
        assert!(header_padding(body, width, 170.0, 50.0).is_none());
    }

    #[test]
    fn hud_capsule_width_clamps_within_bounds() {
        assert_eq!(hud_capsule_width(160.0), 148.0);
        assert_eq!(hud_capsule_width(220.0), 200.0);
        assert_eq!(hud_capsule_width(480.0), HUD_MAX_WIDTH);
    }
}
