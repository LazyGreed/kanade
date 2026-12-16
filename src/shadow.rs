//! Clock-free distance shadows follow the current shell outline without raster-bank handoffs.

use kanade_runtime::{Color, Rectangle, Widget};

use crate::island::geometry::Rect;
use crate::{pane, theme};

const SLOTS: usize = 1;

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
    /*
     * soft and wide, like CSS's `0 4px 24px`: a 24 pixel blur is a spread of 12. The drop stays
     * under 4.8, past which a side edge's piece, a drop lower than the see-through body, would
     * reach into the curve of a corner of radius 12
     */
    pub(crate) const AMBIENT: Self = Self {
        blur: 12,
        drop: 4,
        color: theme::SHADOW_AMBIENT,
    };

    // close to the edge, like CSS's `0 2px 6px`
    pub(crate) const CONTACT: Self = Self {
        blur: 3,
        drop: 2,
        color: theme::SHADOW_CONTACT,
    };

    // both, the ambient one under; the ambient one reaches furthest
    #[allow(dead_code)]
    pub(crate) const ALL: [Self; 2] = [Self::AMBIENT, Self::CONTACT];

    // how far past the body's edge the blur reaches, in logical pixels
    pub(crate) fn reach(self) -> u32 {
        3 * self.blur + 1
    }
}

// Keep the same target slots whether the shadow is present, absent or changing shape.
pub(crate) fn none(layers: &mut Vec<Box<dyn Widget>>) {
    for _ in 0..SLOTS {
        layers.push(Box::new(nothing()));
    }
}

fn nothing() -> Rectangle {
    Rectangle::new().width(0.0).height(0.0)
}

fn shader_values(body: Rect, radius: f32, balance: f32, accent: [f32; 3]) -> Vec<[f32; 4]> {
    let ambient = ShadowStyle::AMBIENT;
    let contact = ShadowStyle::CONTACT;
    let reach = ambient.reach() as f32;
    let channel = |value: u8| f32::from(value) / 255.0;

    let strength = balance.abs();
    // Only the ambient penumbra picks up color. Keep contact neutral and
    // reduce spill where the wallpaper already blends into the surface.
    let floor = accent.into_iter().fold(1.0, f32::min);
    let [r, g, b] = accent.map(|c| (c - floor) * (0.16 - 0.08 * strength));
    let drop_fraction = contact.drop as f32 / ambient.drop as f32;
    vec![
        [reach, reach, body.width, body.height],
        [
            radius,
            ambient.blur as f32,
            ambient.drop as f32,
            contact.blur as f32,
        ],
        [
            r,
            g,
            b,
            channel(ambient.color.alpha()) * (1.0 - 0.12 * strength),
        ],
        [
            channel(contact.color.red()),
            channel(contact.color.green()),
            channel(contact.color.blue()),
            channel(contact.color.alpha()) * (1.0 + 0.20 * strength),
        ],
        [drop_fraction * strength, 0.0, 0.0, 0.0],
    ]
}

pub(crate) fn draw(layers: &mut Vec<Box<dyn Widget>>, body: Rect, radius: f32) {
    let reach = ShadowStyle::AMBIENT.reach() as f32;
    let roles = theme::island();
    let accent = if theme::finish() == crate::look::Finish::Blur && theme::blur_enabled() {
        theme::channels(roles.primary)
    } else {
        [0.0; 3]
    };
    layers.push(Box::new(
        Rectangle::new()
            .width(body.width + reach * 2.0)
            .height(body.height + reach * 2.0)
            .translate(body.x - reach, body.y - reach)
            .shader(pane::shadow_shader().clone())
            .shader_values(shader_values(body, radius, roles.edge_balance(), accent)),
    ));
}

#[cfg(test)]
mod tests {
    use std::mem::{align_of, size_of};

    use super::*;

    #[test]
    fn shadow_styles_and_uniform_layout_invariants() {
        assert_eq!(size_of::<[f32; 4]>(), 16);
        assert_eq!(align_of::<[f32; 4]>(), 4);
        assert_eq!(ShadowStyle::AMBIENT.blur, 12);
        assert_eq!(ShadowStyle::AMBIENT.drop, 4);
        assert_eq!(ShadowStyle::AMBIENT.reach(), 37);
        assert_eq!(ShadowStyle::CONTACT.blur, 3);
        assert_eq!(ShadowStyle::CONTACT.drop, 2);
        assert_eq!(ShadowStyle::CONTACT.reach(), 10);
        assert!(ShadowStyle::AMBIENT.reach() > ShadowStyle::CONTACT.reach());
        const { assert!(ShadowStyle::AMBIENT.blur > ShadowStyle::CONTACT.blur) };

        let body = Rect {
            x: 16.0,
            y: 8.0,
            width: 280.0,
            height: 48.0,
        };
        let values = shader_values(body, 22.0, 0.0, [0.0; 3]);

        assert_eq!(values.len(), 5);
        assert_eq!(values[4][0], 0.0);
        assert_eq!(values[0], [37.0, 37.0, 280.0, 48.0]);
        assert_eq!(values[1], [22.0, 12.0, 4.0, 3.0]);
        assert!(values[2][3] > 0.0 && values[2][3] < 0.5);
        assert!(values[3][3] > 0.0 && values[3][3] < 0.5);
        assert!(values[2][3] > values[3][3]);

        for balance in [-1.0, 1.0] {
            let adapted = shader_values(body, 22.0, balance, [0.5; 3]);
            assert_eq!(adapted[2][..3], [0.0; 3]);
            let tinted = shader_values(body, 22.0, balance, [1.0, 0.5, 0.0]);
            assert_eq!(tinted[2][..3], [0.08, 0.04, 0.0]);
            assert_eq!(tinted[2][3], adapted[2][3]);
            assert_eq!(tinted[3..], adapted[3..]);
            assert_eq!(adapted[..2], values[..2]);
            assert!(adapted[2][3] < values[2][3]);
            assert!(adapted[3][3] > values[3][3]);
            assert!(adapted[2][3] > adapted[3][3]);
            assert_eq!(
                adapted[4][0] * adapted[1][2],
                ShadowStyle::CONTACT.drop as f32
            );
        }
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
        assert_eq!(drawn.len(), SLOTS);
        assert_eq!(empty.len(), drawn.len());
    }
}
