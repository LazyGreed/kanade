//! The Island, Dock and Banners share one outline for matte widgets, Paper and Blur.

mod blob;
mod blur;
mod body;
mod glass;
mod shader;

pub use self::blob::{Dot, blob};
#[cfg(test)]
pub use self::blur::FILL as BLUR_FILL;
pub(crate) use self::blur::{banner_shadows, island_shadows};
pub use self::blur::{behind as blurred, blurs};
pub use self::body::{Body, Join};
pub use self::shader::{shader, shadow_shader};

use kanade_runtime::{Color, Rectangle};

use crate::theme;

// a body's size and shape
#[derive(Debug, Clone, PartialEq)]
pub struct Pane {
    pub width: f32,
    pub height: f32,
    pub radius: f32,

    /*
     * the pane as two rects united, as the Island with the Dock, by their places in a
     * pane `width` and `height` big; the shader then cuts the fill to the outline, as no rounded
     * rect clips it. None for one rounded rect
     */
    pub united: Option<Body>,
}

// the shader's values, by row (must fit within the runtime's 16-vec4 uniform array)
const BODY_ROW: usize = 1;
const FILL_ROW: usize = 4;
const LIT_ROW: usize = 5;
const EDGE_ROW: usize = 6;
const RIM_ROW: usize = 7;
const OUTER_ROW: usize = 8;
const GLASS_EDGE_ROW: usize = 9;
const GRADIENT_ROW: usize = 10;
const EFFECTS_ROW: usize = 11;
const DEPTH_ROW: usize = 12;

// Keep outer separation whisper-subtle so glass panes read as a single clean 1 px rim.
const OUTER_SEPARATION_SCALE: f32 = 0.15;

/*
 * the pane as big as the body and drawn from its top left corner under the content; the shader
 * cuts it to the body's outline. As many layers whatever else is drawn, so the targets of the
 * content over it keep their place mid-press or mid-drag
 */
pub fn layer(pane: Pane) -> Rectangle {
    pane_layer(pane, false)
}

pub(crate) fn tray_layer(pane: Pane) -> Rectangle {
    pane_layer(pane, true)
}

fn pane_layer(pane: Pane, tray: bool) -> Rectangle {
    let roles = theme::island();
    let a = &theme::current().appearance;
    let translucent = blur::translucent(a);
    let mut values = shader_values_for(
        &pane,
        roles,
        translucent,
        theme::pane_edge(),
        theme::pane_rim(),
        theme::pane_outer_border(),
    );
    let balance = roles.edge_balance();
    values[BODY_ROW + 2][3] = balance;
    if translucent {
        values[FILL_ROW][3] *= blur::fill(a.glass_tint) / blur::FILL;
        (values[EDGE_ROW], values[DEPTH_ROW]) =
            glass::adapt(values[EDGE_ROW], values[DEPTH_ROW], balance);
    }
    if tray {
        values[BODY_ROW + 2][2] = 1.0;
    }
    values[FILL_ROW][3] *= theme::pane_opacity(a);
    if let Some(effects) = theme::pane_effects(a, roles, values[FILL_ROW][3]) {
        values[FILL_ROW][3] = effects.opacity;
        let [x, y] = effects.axis;
        let span = (x.abs() * pane.width + y.abs() * pane.height).max(f32::EPSILON);
        values[GRADIENT_ROW] = rgba(effects.end);
        // Quiet the texture where the outline already struggles for contrast.
        let grain = effects.grain * (1.0 - 0.25 * balance.abs());
        values[EFFECTS_ROW] = [x / span, y / span, grain, 1.0];
    }

    Rectangle::new()
        .width(pane.width)
        .height(pane.height)
        .shader(shader().clone())
        .shader_values(values)
}

fn shader_values_for(
    pane: &Pane,
    roles: theme::ThemeRoles,
    translucent: bool,
    edge: Color,
    rim: Color,
    outer: Color,
) -> Vec<[f32; 4]> {
    let surface = roles.surface;
    let mut values = vec![[0.0; 4]; DEPTH_ROW + 1];
    let glass_flag = if translucent { 1.0 } else { 0.0 };

    values[0] = [pane.radius, glass_flag, 0.0, 0.0];

    if let Some(body) = pane.united
        && let Some(join) = body.join
    {
        let clamp =
            |width: f32, height: f32, radius: f32| radius.min(width / 2.0).min(height / 2.0);

        values[0] = [
            clamp(body.width, body.height, body.radius),
            glass_flag,
            0.0,
            1.0,
        ];
        values[BODY_ROW] = [body.x, body.y, body.width, body.height];
        values[BODY_ROW + 1] = [join.x, join.y, join.width, join.height];
        values[BODY_ROW + 2] = [
            clamp(join.width, join.height, join.radius),
            join.blend,
            0.0,
            0.0,
        ];
    }

    // The finish sets the base alpha before the user's opacity multiplier.
    let mut fill = rgba(surface);

    if translucent {
        fill[3] *= blur::FILL;
        // Outside the blur region, approximate the glass over its wallpaper with the tinted accent.
        let depth = glass::depth(
            theme::channels(surface),
            theme::channels(roles.surface_container_high),
        );
        values[DEPTH_ROW] = glass::reflection(depth, theme::channels(roles.primary));
        let amount = depth[3];
        values[0][2] = blur::INSET;
        values[GLASS_EDGE_ROW] = rgba(theme::mix(surface, roles.primary, amount));
        values[LIT_ROW] = rgba(theme::tint::lit(surface));
        values[EDGE_ROW] = glass::highlight(rgba(edge), crate::sources::umbriel::glass_hdr());
    }

    let mut outer_rgba = rgba(outer);
    outer_rgba[3] *= OUTER_SEPARATION_SCALE;

    values[FILL_ROW] = fill;
    values[RIM_ROW] = rgba(rim);
    values[OUTER_ROW] = outer_rgba;

    values
}

/*
 * the body's own fill, translucent over the blur as the pane is: what a Satellite standing apart
 * is filled with, so a dot and the body are one pane
 */
pub fn body_fill() -> Color {
    let roles = theme::island();
    let alpha = fill_opacity(&theme::current().appearance, roles);
    theme::faded(roles.surface, alpha)
}

pub(crate) fn fill_opacity(a: &crate::config::Appearance, roles: theme::ThemeRoles) -> f32 {
    let base = if blur::translucent(a) {
        blur::fill(a.glass_tint)
    } else {
        1.0
    };
    let opacity = base * theme::pane_opacity(a);
    theme::pane_effects(a, roles, opacity).map_or(opacity, |effects| effects.opacity)
}

fn rgba(color: Color) -> [f32; 4] {
    [
        f32::from(color.red()) / 255.0,
        f32::from(color.green()) / 255.0,
        f32::from(color.blue()) / 255.0,
        f32::from(color.alpha()) / 255.0,
    ]
}

#[cfg(test)]
mod tests {
    use std::mem::{align_of, size_of};

    use super::*;

    #[test]
    fn pane_uniform_rows_respect_wgsl_alignment_and_budget() {
        assert_eq!(size_of::<[f32; 4]>(), 16);
        assert_eq!(align_of::<[f32; 4]>(), 4);
        const { assert!(DEPTH_ROW < 16) };

        let pane = Pane {
            width: 320.0,
            height: 64.0,
            radius: 20.0,
            united: None,
        };
        let roles = theme::tint::roles(theme::tint::NEUTRAL);
        let edge = Color::rgba(255, 255, 255, 118);
        let rim = Color::rgba(255, 255, 255, 52);
        let outer = Color::rgba(0, 0, 0, 108);

        let solid = shader_values_for(&pane, roles, false, edge, rim, outer);
        assert_eq!(solid.len(), DEPTH_ROW + 1);
        assert_eq!(solid[DEPTH_ROW], [0.0; 4]);
        assert_eq!(solid[EDGE_ROW], [0.0; 4]);
        assert_eq!(solid[EFFECTS_ROW], [0.0; 4]);
        assert_eq!(solid[0], [20.0, 0.0, 0.0, 0.0]);
        assert!((solid[FILL_ROW][3] - 1.0).abs() < 1e-6);
        assert!((solid[OUTER_ROW][3] - (108.0 / 255.0) * OUTER_SEPARATION_SCALE).abs() < 1e-5);

        let glass = shader_values_for(&pane, roles, true, edge, rim, outer);
        assert_eq!(glass[0], [20.0, 1.0, blur::INSET, 0.0]);
        assert_ne!(glass[DEPTH_ROW], solid[DEPTH_ROW]);
        assert!((glass[FILL_ROW][3] - blur::FILL).abs() < 1e-6);
    }

    #[test]
    fn matte_panes_skip_lighting_and_keep_the_opaque_surface() {
        let pane = Pane {
            width: 320.0,
            height: 64.0,
            radius: 20.0,
            united: None,
        };
        let clear = Color::rgba(0, 0, 0, 0);
        for tone in [crate::look::Tone::Light, crate::look::Tone::Dark] {
            let roles = theme::widget(tone, |_| None);
            let values = shader_values_for(&pane, roles, false, clear, clear, clear);
            assert_eq!(values[FILL_ROW], rgba(roles.surface));
            assert_eq!(values[RIM_ROW][3], 0.0);
            assert_eq!(values[LIT_ROW], [0.0; 4]);
        }
    }

    #[test]
    fn paper_keeps_its_rule_without_glass_lighting() {
        let pane = Pane {
            width: 440.0,
            height: 224.0,
            radius: 0.0,
            united: None,
        };
        for tone in [crate::look::Tone::Light, crate::look::Tone::Dark] {
            let p = theme::Palette::notebook(tone);
            let clear = Color::rgba(0, 0, 0, 0);
            let values = shader_values_for(&pane, p.shell(), false, clear, p.rule, clear);
            assert_eq!(values[FILL_ROW], rgba(p.paper));
            assert_eq!(values[RIM_ROW], rgba(p.rule));
            assert_eq!(values[LIT_ROW], [0.0; 4]);
            assert_eq!(values[EDGE_ROW], [0.0; 4]);
        }
    }

    #[test]
    fn transparent_glass_guards_against_zero_alpha_inside_the_blur_boundary() {
        let source = include_str!("../pane.wgsl");
        assert!(source.contains("seal / max(alpha, 1e-6)"));
    }

    #[test]
    fn glass_edge_matches_the_tinted_interior_at_the_blur_cutoff() {
        let pane = Pane {
            width: 440.0,
            height: 224.0,
            radius: 32.0,
            united: None,
        };
        let light = theme::ThemeRoles {
            surface: Color::rgb(235, 242, 250),
            primary: Color::rgb(10, 54, 85),
            ..theme::tint::paper(theme::tint::NEUTRAL)
        };
        let glass =
            |roles| shader_values_for(&pane, roles, true, Color::WHITE, Color::WHITE, Color::BLACK);
        let values = glass(light);
        assert_eq!(values[0][2], 0.5);
        for (actual, expected) in values[GLASS_EDGE_ROW].iter().zip([193.0, 205.0, 219.0]) {
            assert!((actual * 255.0 - expected).abs() < 3.0);
        }

        let dark = glass(theme::tint::roles(theme::tint::NEUTRAL));
        for (edge, fill) in dark[GLASS_EDGE_ROW].iter().zip(dark[FILL_ROW]).take(3) {
            let lift = edge - fill;
            assert!(lift > 0.0 && lift < 0.08);
        }
    }

    #[test]
    fn united_pane_clamps_radii_and_sets_join_rows() {
        let pane = Pane {
            width: 400.0,
            height: 100.0,
            radius: 99.0,
            united: Some(Body {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 40.0,
                radius: 50.0,
                join: Some(Join {
                    x: 180.0,
                    y: 20.0,
                    width: 60.0,
                    height: 30.0,
                    radius: 40.0,
                    blend: 12.0,
                }),
            }),
        };

        let values = shader_values_for(
            &pane,
            theme::tint::roles(theme::tint::NEUTRAL),
            true,
            Color::WHITE,
            Color::WHITE,
            Color::BLACK,
        );
        assert_eq!(values[0], [20.0, 1.0, blur::INSET, 1.0]);
        assert_eq!(values[BODY_ROW], [0.0, 0.0, 200.0, 40.0]);
        assert_eq!(values[BODY_ROW + 1], [180.0, 20.0, 60.0, 30.0]);
        assert_eq!(values[BODY_ROW + 2], [15.0, 12.0, 0.0, 0.0]);
    }
}
