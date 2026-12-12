//! Floating Dynamic Island OSD capsules over active Peek or Expanded Island states.

use std::time::Instant;

use kanade_runtime::{
    Center, Color, End, Monitor, Padding, Rectangle, Row, Start, Text, Widget, children,
};

use crate::icon::Icon;
use crate::island::activity::{Detail, Device, Layout, Mode, Volume};
use crate::island::geometry::{self, Edge};
use crate::island::service::IslandService;
use crate::pane;
use crate::theme;

use super::status::bar;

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
    if !hud_fits(body) {
        return None;
    }

    let frame = island.frame(&monitor.name, now);
    if !island.floats(&monitor.name, &frame) {
        return None;
    }

    let primary = frame.primary.as_ref()?;
    let width = hud_capsule_width(body.width);
    let progress = island.progress(primary, now);

    let inner = match primary.detail() {
        Detail::Volume(volume) => level_capsule(volume_spec(volume), width, progress),
        Detail::Brightness(percent) => level_capsule(
            (Icon::Sun, *percent, false, theme::signals().warning),
            width,
            progress,
        ),
        Detail::Keyboard(percent) => level_capsule(
            (Icon::Keyboard, *percent, false, theme::island().primary),
            width,
            progress,
        ),
        Detail::Mode(mode) => mode_capsule(*mode, width),
        Detail::Layout(layout) => layout_capsule(layout, width),
        _ => return None,
    };

    let rect = match hang.edge {
        Edge::Bottom => Rectangle::new()
            .width(body.width)
            .height(body.height)
            .padding(Padding {
                bottom: HUD_MARGIN,
                ..Padding::default()
            })
            .align_child(Center, End)
            .child(inner),
        _ => Rectangle::new()
            .width(body.width)
            .height(body.height)
            .padding(Padding {
                top: HUD_MARGIN,
                ..Padding::default()
            })
            .align_child(Center, Start)
            .child(inner),
    };

    Some(rect)
}

fn volume_spec(volume: &Volume) -> (Icon, u8, bool, Color) {
    let icon = match volume.device {
        Device::Speaker => Icon::Speaker(volume.percent),
        Device::Microphone => Icon::Microphone,
    };
    let icon = if volume.muted { icon.muted() } else { icon };
    let tone = if volume.muted {
        theme::island().on_surface_variant
    } else {
        theme::island().on_surface
    };

    (icon, volume.percent, volume.muted, tone)
}

fn capsule_shell(width: f32, inset_left: f32, inset_right: f32, content: Row) -> Rectangle {
    Rectangle::new()
        .width(width)
        .height(HUD_HEIGHT)
        .radius(HUD_HEIGHT / 2.0)
        .continuous()
        .fill(pane::body_fill())
        .border(1.0, theme::pane_rim())
        .padding(Padding {
            top: 0.0,
            right: inset_right,
            bottom: 0.0,
            left: inset_left,
        })
        .align_child(Start, Center)
        .child(content)
}

fn level_capsule(
    (icon, percent, quiet, tone): (Icon, u8, bool, Color),
    width: f32,
    progress: Option<(f32, bool)>,
) -> Rectangle {
    let (fraction, moving) = progress.unwrap_or((f32::from(percent) / 100.0, false));
    if moving {
        kanade_runtime::request_frame();
    }

    let inset = 12.0;
    let icon_size = 16.0;
    let number_width = 30.0;
    let gap = 9.0;
    let bar_width = (width - 2.0 * inset - icon_size - number_width - 2.0 * gap).max(32.0);
    let readout_tone = if quiet {
        theme::island().on_surface_variant
    } else {
        tone
    };

    capsule_shell(
        width,
        inset,
        inset,
        Row::new(children![
            icon.on(icon_size, readout_tone),
            bar(bar_width, fraction, readout_tone),
            Rectangle::new()
                .width(number_width)
                .height(theme::text::LABEL)
                .align_child(End, Center)
                .child(
                    Text::new(percent.to_string())
                        .tabular()
                        .size(theme::text::LABEL)
                        .color(readout_tone)
                        .weight(theme::text::SEMIBOLD),
                ),
        ])
        .gap(gap)
        .align(Center),
    )
}

fn mode_capsule(mode: Mode, width: f32) -> Rectangle {
    let (icon, name) = match mode {
        Mode::CapsLock(_) => (Icon::CapsLock, "Caps Lock"),
        Mode::NumLock(_) => (Icon::Keypad, "Num Lock"),
        Mode::Airplane(_) => (Icon::Airplane, "Airplane"),
        Mode::Touchpad(_) => (Icon::Touchpad, "Touchpad"),
    };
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
                    .height(theme::text::LABEL)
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
                    .height(theme::text::LABEL_SMALL)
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
                .height(theme::text::LABEL)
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
    fn hud_capsule_width_clamps_within_bounds() {
        assert_eq!(hud_capsule_width(160.0), 148.0);
        assert_eq!(hud_capsule_width(220.0), 200.0);
        assert_eq!(hud_capsule_width(480.0), HUD_MAX_WIDTH);
    }
}
