//! `bar.on`: the Island's small forms drawn as a bar along its edge instead of a pill around
//! their content. The bar is the same Island, its content laid along a longer body: the time and
//! date leading, the battery trailing, a dot rhythm between them, and the capture dots at the end
//! as always. It is a presentation of the one core, not another core (ADR 0163).

use kanade_runtime::{
    Center, Color, Justify, Monitor, Padding, Parent, Rectangle, Row, Start, Text, Widget, children,
};

use crate::clock;
use crate::config;
use crate::island::geometry::{self, Canvas, Shape};
use crate::island::presentation::Presentation;
use crate::theme;

use super::forms::sized;
use super::rest::{Charge, battery_readout, charge_accent};
use super::shape::drawn_output;

// the bar's content stands this far in from its round ends
const INSET: f32 = 14.0;

// a dot of the rhythm, and the gap to the next
const DOT: f32 = 2.5;
const DOT_GAP: f32 = 3.5;

// between the bar's groups
const GROUP_GAP: f32 = 9.0;

// whether the shell draws the bar: `bar.on`, and only along a top or bottom edge, a side edge
// keeping the upright forms. Global, as the Island's edge is; its length is per output
pub(super) fn on() -> bool {
    config::get().bar.on && !super::shape::upright()
}

/*
 * the bar's length across an output `screen` px wide: `percent` of it, a margin from each side,
 * and never past what the canvas bounds a body to, so the bar the view lays content out for is
 * exactly the body it draws in
 */
pub(super) fn width(screen: f32, percent: u32) -> f32 {
    if screen <= 0.0 {
        return geometry::REST.width;
    }

    let asked = screen * percent as f32 / 100.0 - 2.0 * geometry::TOP;
    let most = screen - 2.0 * (geometry::TOP + geometry::HOVER_PADDING);

    asked.clamp(geometry::REST.width, most.max(geometry::REST.width))
}

// the width on `output`, as its `bar.width` asks
fn width_of(output: &str, screen: f32) -> f32 {
    width(screen, config::on(output).bar.width)
}

/*
 * the canvas a bar needs: wide enough for the bar and the shadow around it, no wider than the
 * output, and never narrower than the largest body's
 */
pub(super) fn canvas(monitor: &Monitor, canvas: Canvas) -> Canvas {
    if !on() {
        return canvas;
    }

    let width = (width_of(&monitor.name, monitor.width as f32) + geometry::ROOM_WIDTH)
        .min(monitor.width as f32)
        .max(canvas.width);

    Canvas { width, ..canvas }
}

// how wide the bar draws `presentation` on the output drawn now, if it draws it as a bar
pub(super) fn widened(presentation: Presentation) -> Option<f32> {
    if !matches!(presentation, Presentation::Rest | Presentation::Tray(_)) {
        return None;
    }

    let (output, screen) = drawn_output()?;

    on().then(|| width_of(&output, screen as f32))
}

/*
 * the body at an instant: the Island's own spring pose, stretched to the bar while a bar form is
 * what shows, by how much of it has arrived. The stretch follows the content's crossfade, so the
 * bar grows out of the pill and back into it with the morph, no spring of its own.
 */
pub(super) fn form(pose: Shape, presentation: Presentation, arrived: f32) -> Shape {
    let Some(width) = widened(presentation) else {
        return pose;
    };

    Shape {
        width: pose.width + (width - pose.width).max(0.0) * arrived.clamp(0.0, 1.0),
        ..pose
    }
}

/*
 * Rest in a bar: the time, the dot rhythm and the date at the leading end, the battery at the
 * trailing one, in the width the form has (the capture dots take their room from it, as from the
 * pill). Nothing-inspired: dots carry the rhythm, and one accent at most marks what matters.
 */
pub(super) fn rest(output: &str, level: Option<Charge>) -> Rectangle {
    let config = config::on(output);
    let island = theme::island();

    let mut leading: Vec<Box<dyn Widget>> = Vec::new();

    if config.rest.clock {
        leading.push(Box::new(
            Text::new(clock::now(config.clock))
                .tabular()
                .size(theme::text::LABEL)
                .color(island.on_surface)
                .weight(theme::text::SEMIBOLD),
        ));
        leading.push(Box::new(rhythm(level.and_then(charge_accent))));
        leading.push(Box::new(
            Text::new(clock::today().format("%a %-d %b").to_string())
                .size(theme::text::LABEL_SMALL)
                .color(island.on_surface_variant)
                .weight(theme::text::MEDIUM),
        ));
    }

    let trailing: Vec<Box<dyn Widget>> = level
        .map(|charge| Box::new(battery_readout(charge)) as Box<dyn Widget>)
        .into_iter()
        .collect();

    let group = |parts: Vec<Box<dyn Widget>>| -> Box<dyn Widget> {
        Box::new(Row::new(parts).gap(GROUP_GAP).align(Center))
    };

    sized(Presentation::Rest)
        .padding(Padding {
            left: INSET,
            right: INSET,
            ..Padding::default()
        })
        .align_child(Start, Center)
        .child(
            Row::new(children![group(leading), group(trailing)])
                .width(Parent)
                .justify(Justify::SpaceBetween)
                .align(Center),
        )
}

/*
 * the dot rhythm: three small dots, the last the `accent` while something there is worth a mark,
 * all muted otherwise. The one colored thing in the bar.
 */
pub(super) fn rhythm(accent: Option<Color>) -> Row {
    let muted = theme::faded(theme::island().on_surface_variant, 0.45);
    let dots: Vec<Box<dyn Widget>> = (0..3)
        .map(|at| {
            let tone = if at == 2 {
                accent.unwrap_or(muted)
            } else {
                muted
            };

            Box::new(
                Rectangle::new()
                    .width(DOT)
                    .height(DOT)
                    .radius(DOT / 2.0)
                    .fill(tone),
            ) as Box<dyn Widget>
        })
        .collect();

    Row::new(dots).gap(DOT_GAP).align(Center)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::island::presentation::Surface;

    #[test]
    fn the_bar_keeps_a_margin_and_the_canvass_bound() {
        // no output yet: a Rest-sized bar
        assert_eq!(width(0.0, 100), geometry::REST.width);
        // an output too small for a margin still holds a Rest
        assert_eq!(width(160.0, 100), geometry::REST.width);

        // full width stops where a body is bounded, a margin and hover padding from each side
        assert_eq!(
            width(1920.0, 100),
            1920.0 - 2.0 * (geometry::TOP + geometry::HOVER_PADDING)
        );

        // a share of the output, a margin in from each side
        assert_eq!(width(1920.0, 50), 960.0 - 2.0 * geometry::TOP);
    }

    #[test]
    fn the_bar_grows_with_the_form_that_arrived() {
        let pose = Shape {
            width: 148.0,
            height: 32.0,
            radius: 16.0,
        };

        // nothing arrived is the pill, exactly
        assert_eq!(form(pose, Presentation::Rest, 0.0), pose);
        // a Surface is never a bar
        assert_eq!(
            form(pose, Presentation::Expanded(Surface::Controls), 1.0),
            pose
        );
    }
}
