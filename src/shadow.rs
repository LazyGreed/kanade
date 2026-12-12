//! Clock-free distance shadows follow the current shell outline without raster-bank handoffs.

use kanade_runtime::{Color, Rectangle, Widget};

use crate::island::geometry::Rect;
use crate::{pane, theme};

const PIECES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShadowStyle {
    // the gaussian's spread, in logical pixels
    pub blur: u32,

    // how far below the body it falls, at most the smallest radius so the body hides its middle
    pub drop: u32,

    // its alpha is the opacity under the body's middle
    pub color: Color,
}

impl ShadowStyle {
    // Wide, soft macOS key/ambient elevation shadow (like CSS `0 5px 28px`).
    pub(crate) const AMBIENT: Self = Self {
        blur: 14,
        drop: 5,
        color: theme::SHADOW_AMBIENT,
    };

    // Tight, crisp macOS contact shadow hugging the outline (like CSS `0 1px 6px`).
    pub(crate) const CONTACT: Self = Self {
        blur: 3,
        drop: 1,
        color: theme::SHADOW_CONTACT,
    };

    // both, the ambient one under; the ambient one reaches furthest
    pub(crate) const ALL: [Self; 2] = [Self::AMBIENT, Self::CONTACT];

    // how far past the body's edge the blur reaches, in logical pixels (3-sigma + drop headroom)
    pub(crate) fn reach(self) -> u32 {
        3 * self.blur + self.drop + 1
    }

    fn tier_flag(self) -> f32 {
        if self == Self::CONTACT { 1.0 } else { 0.0 }
    }
}

// Keep the same target slots whether the shadow is present, absent or changing shape.
pub(crate) fn none(layers: &mut Vec<Box<dyn Widget>>) {
    for _ in 0..ShadowStyle::ALL.len() * PIECES {
        layers.push(Box::new(nothing()));
    }
}

fn nothing() -> Rectangle {
    Rectangle::new().width(0.0).height(0.0)
}

fn shader_values(body: Rect, radius: f32, style: ShadowStyle) -> Vec<[f32; 4]> {
    let reach = style.reach() as f32;
    let color = style.color;
    let channel = |value: u8| f32::from(value) / 255.0;

    vec![
        [reach, reach, body.width, body.height],
        [
            radius,
            style.blur as f32,
            style.drop as f32,
            style.tier_flag(),
        ],
        [
            channel(color.red()),
            channel(color.green()),
            channel(color.blue()),
            channel(color.alpha()),
        ],
    ]
}

pub(crate) fn draw(layers: &mut Vec<Box<dyn Widget>>, body: Rect, radius: f32) {
    for style in ShadowStyle::ALL {
        let reach = style.reach() as f32;
        layers.push(Box::new(
            Rectangle::new()
                .width(body.width + reach * 2.0)
                .height(body.height + reach * 2.0)
                .translate(body.x - reach, body.y - reach)
                .shader(pane::shadow_shader().clone())
                .shader_values(shader_values(body, radius, style)),
        ));
        for _ in 1..PIECES {
            layers.push(Box::new(nothing()));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{align_of, size_of};

    use super::*;

    #[test]
    fn shadow_styles_and_uniform_layout_invariants() {
        assert_eq!(size_of::<[f32; 4]>(), 16);
        assert_eq!(align_of::<[f32; 4]>(), 4);
        assert!(ShadowStyle::AMBIENT.reach() > ShadowStyle::CONTACT.reach());
        const { assert!(ShadowStyle::AMBIENT.blur > ShadowStyle::CONTACT.blur) };

        let body = Rect {
            x: 16.0,
            y: 8.0,
            width: 280.0,
            height: 48.0,
        };
        let ambient = shader_values(body, 22.0, ShadowStyle::AMBIENT);
        let contact = shader_values(body, 22.0, ShadowStyle::CONTACT);

        assert_eq!(ambient.len(), 3);
        assert_eq!(contact.len(), 3);
        assert_eq!(ambient[1][3], 0.0);
        assert_eq!(contact[1][3], 1.0);
        assert_eq!(
            ambient[0],
            [
                ShadowStyle::AMBIENT.reach() as f32,
                ShadowStyle::AMBIENT.reach() as f32,
                280.0,
                48.0,
            ]
        );
        assert!(ambient[2][3] > 0.0 && ambient[2][3] < 0.5);
        assert!(contact[2][3] > 0.0 && contact[2][3] < 0.5);
    }

    #[test]
    fn draw_and_none_emit_matching_layer_slot_counts() {
        let mut drawn: Vec<Box<dyn Widget>> = Vec::new();
        let mut empty: Vec<Box<dyn Widget>> = Vec::new();
        let body = Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 44.0,
        };

        draw(&mut drawn, body, 18.0);
        none(&mut empty);
        assert_eq!(drawn.len(), ShadowStyle::ALL.len() * PIECES);
        assert_eq!(empty.len(), drawn.len());
    }
}
