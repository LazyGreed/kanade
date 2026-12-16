//! The Island's body and the Satellites beside it as one liquid shape: each dot is
//! smoothly united with the body and the dots before it, so one coming out of the body pulls a neck
//! that thins and snaps as it parts. A layer of its own under the body, which draws its own fill.

use kanade_runtime::Rectangle;

use super::shader::blob_shader;
use super::{Body, rgba};
use crate::config;
use crate::island::motion::Mode;

// how many dots the shader takes
const MOST: usize = 6;

// how far a neck reaches when a dot is within the body: it is gone at the dots' resting gap
const REACH: f32 = 36.0;

// Anti-aliasing bleed around the body's own rect so neck tangents never clip at the quad edge.
const EDGE_BLEED: f32 = 2.0;

// a round dot beside the body, in the body's canvas
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dot {
    // the corner of its square
    pub x: f32,
    pub y: f32,
    pub diameter: f32,
    pub opacity: f32,
}

fn pack_values(
    body: Body,
    gap: f32,
    dots: &[Dot],
    near: [f32; 4],
    dot_color: [f32; 4],
) -> (f32, f32, f32, f32, Vec<[f32; 4]>) {
    // out to where a neck reaches, and the body's own box with AA bleed, which a neck is drawn up to:
    // a rect that ended short of it would cut the neck, and the dot, in a flat edge
    let (mut left, mut top) = (body.x - EDGE_BLEED, body.y - EDGE_BLEED);
    let (mut right, mut bottom) = (
        body.x + body.width + EDGE_BLEED,
        body.y + body.height + EDGE_BLEED,
    );

    for dot in dots {
        let diameter = dot.diameter.max(0.0);
        left = left.min(dot.x - REACH);
        top = top.min(dot.y - REACH);
        right = right.max(dot.x + diameter + REACH);
        bottom = bottom.max(dot.y + diameter + REACH);
    }

    let mut values = vec![[0.0; 4]; 4 + MOST];

    values[0] = [body.x - left, body.y - top, body.width, body.height];
    values[1] = [
        body.radius
            .clamp(0.0, (body.width / 2.0).min(body.height / 2.0)),
        REACH,
        gap.max(0.0),
        dots.len() as f32,
    ];
    values[2] = near;
    values[3] = dot_color;

    for (row, dot) in values[4..].iter_mut().zip(dots) {
        let radius = dot.diameter.max(0.0) / 2.0;

        *row = [
            dot.x - left + radius,
            dot.y - top + radius,
            radius,
            dot.opacity.clamp(0.0, 1.0),
        ];
    }

    (left, top, right - left, bottom - top, values)
}

/*
 * the shape of `dots`, nearest the body first, drawn from `body`'s canvas's corner, whose dots rest
 * `gap` apart and so have no neck at rest. None where the dots are drawn alone, each its own fill,
 * which the neck degrades to: high contrast, reduced motion, and more dots
 * than the shader takes
 */
pub fn blob(body: Body, gap: f32, dots: &[Dot]) -> Option<Rectangle> {
    if dots.is_empty()
        || dots.len() > MOST
        || config::get().island.motion == Mode::Reduced
        || crate::theme::current().appearance.high_contrast
    {
        return None;
    }

    // the body's own fill, so the dots and the body are one pane
    let dot = rgba(super::body_fill());
    let near = dot;

    let (left, top, width, height, values) = pack_values(body, gap, dots, near, dot);

    Some(
        Rectangle::new()
            .width(width)
            .height(height)
            .translate(left, top)
            .shader(blob_shader().clone())
            .shader_values(values),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_values_preserves_shader_layout_and_clamps_inputs() {
        let body = Body {
            x: 100.0,
            y: 10.0,
            width: 220.0,
            height: 38.0,
            radius: 99.0,
            join: None,
        };
        let dots = [Dot {
            x: 328.0,
            y: 13.0,
            diameter: 32.0,
            opacity: 1.5,
        }];
        let fill = [0.05, 0.05, 0.06, 1.0];
        let (left, top, width, height, values) = pack_values(body, 8.0, &dots, fill, fill);

        assert_eq!(values.len(), 4 + MOST);
        assert_eq!(left, body.x - EDGE_BLEED);
        assert_eq!(top, dots[0].y - REACH);
        assert!(width >= body.width + EDGE_BLEED);
        assert!(height >= body.height + EDGE_BLEED);
        // Body radius is clamped to half the shorter axis (38 / 2 = 19).
        assert_eq!(values[1], [19.0, REACH, 8.0, 1.0]);
        assert_eq!(values[2], fill);
        assert_eq!(values[3], fill);
        // Dot center and clamped opacity match uniform slot 4.
        assert_eq!(
            values[4],
            [dots[0].x - left + 16.0, dots[0].y - top + 16.0, 16.0, 1.0]
        );
    }
}
