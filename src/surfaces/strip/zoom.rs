use super::*;
use crate::island::motion::{Mode, Spring};
use kanade_runtime::Cursor;
use std::time::Instant;

pub(super) const BAR: f32 = 32.0;

struct Zoom(Spring<1>, f32);

impl Service for Zoom {
    fn new() -> Self {
        Self(Spring::new([100.0], Mode::Spring), 0.0)
    }
}

fn next(percent: u16, step: i16) -> u16 {
    if step == 0 {
        100
    } else {
        percent.saturating_add_signed(step).clamp(60, 180)
    }
}

fn height(percent: f32) -> f32 {
    STRIP * percent / 100.0
}

pub(super) fn target_height() -> f32 {
    height(Zoom::read().0.target()[0])
}

pub(super) fn sample() -> (u16, f32) {
    let now = Instant::now();
    let mode = crate::config::get().animation_timings().motion;
    let spring = Zoom::read().0;
    if !spring.settled_in(mode, now) {
        kanade_runtime::request_frame();
    }
    (
        spring.target()[0] as u16,
        height(spring.at_in(mode, now)[0]),
    )
}

fn wheel_step(pending: &mut f32, delta: f32) -> i16 {
    if !delta.is_finite() || delta == 0.0 {
        return 0;
    }
    if pending.signum() != delta.signum() {
        *pending = 0.0;
    }
    *pending += delta.clamp(-2.0, 2.0);
    let lines = pending.trunc();
    *pending -= lines;
    -20 * lines as i16
}

fn wheel(delta: f32) {
    let step = {
        let mut zoom = Zoom::write();
        zoom.quiet();
        wheel_step(&mut zoom.1, delta)
    };
    if step != 0 {
        change(step);
    }
}

fn change(step: i16) {
    if IslandService::read().surface() != Some(Surface::Strip) {
        return;
    }
    let current = Zoom::read().0.target()[0] as u16;
    if next(current, step) == current {
        return;
    }
    drag::cancel();
    let timings = crate::config::get().animation_timings();
    {
        let mut zoom = Zoom::write();
        let percent = next(zoom.0.target()[0] as u16, step);
        zoom.0.aim(
            [f32::from(percent)],
            timings.surface_change,
            timings.motion,
            Instant::now(),
        );
    }
    fit();
}

pub(super) fn key(key: Key) -> bool {
    let step = match key {
        Key::Character('+' | '=') => 20,
        Key::Character('-') => -20,
        Key::Character('0') => 0,
        Key::Escape => return drag::cancel(),
        _ => return false,
    };
    change(step);
    true
}

pub(super) fn bar(percent: u16, interaction: Interaction, query: &str, hint: Option<&str>) -> Row {
    let roles = theme::island();
    let button = |step: i16, text: &str, label: &str| {
        let enabled = next(percent, step) != percent;
        let button = Rectangle::new()
            .width(if step == 0 { 64.0 } else { BAR })
            .height(BAR)
            .radius(theme::panel_radius(radius::TILE))
            .fill(roles.surface_container_high)
            .identity(("strip zoom", step))
            .on_scroll(|scroll| wheel(scroll.y))
            .semantics(|| {
                Semantics::new(Role::Button, "strip_zoom")
                    .label(label)
                    .content(text)
            })
            .align_child(Center, Center)
            .child(
                Text::new(text)
                    .size(theme::text::LABEL_SMALL)
                    .color(roles.on_surface),
            );
        if enabled {
            button
                .cursor(Cursor::Pointer)
                .on_click(on_left(move || change(step)))
        } else {
            button.opacity(0.6)
        }
    };
    let mut controls = children![
        button(-20, "−", "Zoom out (-)"),
        button(0, &format!("{percent}%"), "Reset zoom (0)"),
        button(20, "+", "Zoom in (+)"),
    ];
    let close = interaction
        .close_zone()
        .filter(|_| hint.is_none() || interaction.window.is_some());
    let compact = close.is_some();
    if let Some(zone) = close {
        controls.push(Box::new(zone));
    }
    if query.is_empty() {
        let help = if interaction.window.is_some() {
            "Drag to move"
        } else if compact {
            "Filter · Ctrl+M Move"
        } else {
            "Type to filter · Ctrl+M to move a window"
        };
        controls.push(Box::new(
            Text::new(hint.unwrap_or(help))
                .elide()
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface_variant),
        ));
    } else {
        let mut width = WIDTH - 2.0 * BAR - 64.0 - 3.0 * COLUMN_GAP;
        if let Some(message) = hint {
            width -= 208.0 + COLUMN_GAP;
            controls.push(Box::new(
                Rectangle::new()
                    .width(208.0)
                    .height(BAR)
                    .align_child(Start, Center)
                    .child(
                        Text::new(message)
                            .elide()
                            .size(theme::text::LABEL_SMALL)
                            .color(roles.on_surface_variant),
                    ),
            ));
        }
        controls.push(Box::new(
            Rectangle::new()
                .width(width)
                .height(BAR)
                .align_child(Start, Center)
                .semantics(|| {
                    Semantics::new(Role::TextInput, "search")
                        .label("Filter windows by app or title")
                        .text(query)
                        .focused(true)
                })
                .child(super::super::search::tail(query, width)),
        ));
    }
    Row::new(controls)
        .width(WIDTH)
        .height(BAR)
        .align(Center)
        .gap(COLUMN_GAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touchpad_accumulates_lines_without_resetting_or_carrying_reversed_motion() {
        let mut pending = 0.0;
        assert_eq!(wheel_step(&mut pending, -0.75), 0);
        assert_eq!(wheel_step(&mut pending, -0.25), 20);
        assert_eq!(wheel_step(&mut pending, -0.75), 0);
        assert_eq!(wheel_step(&mut pending, 1.0), -20);
        assert_eq!(wheel_step(&mut pending, f32::NAN), 0);
        assert_eq!(wheel_step(&mut pending, 50.0), -40);
    }

    #[test]
    fn bounded_zoom_resizes_the_list_and_caps_the_island() {
        assert_eq!(next(60, -20), 60);
        assert_eq!(next(180, 20), 180);
        assert_eq!(next(160, 0), 100);
        assert!(
            (list_height(2, height(120.0))
                - list_height(2, height(100.0))
                - 2.0 * (height(120.0) - STRIP))
                .abs()
                < 0.001
        );
        assert!(height_for(1, height(60.0)) < height_for(1, STRIP));
        assert_eq!(height_for(3, height(180.0)), DEFAULT_LARGEST.height);
    }
}
