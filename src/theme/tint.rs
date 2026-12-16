//! The finishes' roles: the Island, Dock and Banners' ramp, taken from one hue,
//! the wallpaper's: dark for Blur, light for light Blur. Built in OKLCH so the steps are
//! even to the eye whatever the hue, and the contrast of text on them does not depend on it.

use kanade_runtime::Color;

use super::ThemeRoles;

// the hue and chroma of the wallpaper's source color, in OKLCH
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source {
    // degrees
    pub hue: f32,

    pub chroma: f32,
}

// Missing and near-gray sources use the same cool slate.
pub const NEUTRAL: Source = Source {
    hue: 265.0,
    chroma: 0.0,
};

// Near gray, a single channel rounding error can swing the measured hue.
const ACHROMATIC: f32 = 0.015;
const FULL: f32 = 0.10;
const SLATE_SHARE: f32 = 0.4;

// L and C of the surface, and the lightness of each step above it
const SURFACE: (f32, f32) = (0.16, 0.05);
const CONTAINER: f32 = 0.05;
const HIGH: f32 = 0.10;

impl Source {
    pub fn of(color: Color) -> Self {
        let [_, a, b] = oklab(color);

        Source {
            hue: b.atan2(a).to_degrees().rem_euclid(360.0),
            chroma: a.hypot(b),
        }
    }

    fn ramp(self) -> impl Fn(f32, f32) -> Color {
        let t = ((self.chroma - ACHROMATIC) / (FULL - ACHROMATIC)).clamp(0.0, 1.0);
        let weight = t * t * (3.0 - 2.0 * t);
        // Blend the Oklab axes so hues opposite slate can pass through gray.
        let slate = SLATE_SHARE * (1.0 - weight);
        let (slate_b, slate_a) = NEUTRAL.hue.to_radians().sin_cos();
        let (source_b, source_a) = self.hue.to_radians().sin_cos();
        let a = slate * slate_a + weight * source_a;
        let b = slate * slate_b + weight * source_b;
        move |lightness, chroma| from_oklab(lightness, chroma * a, chroma * b)
    }
}

/*
 * the roles on a surface tinted toward `source`: opaque steps, since a pane is solid, the text
 * nearly white, and one accent, `primary`, light enough to stand on the surface
 */
pub fn roles(source: Source) -> ThemeRoles {
    let color = source.ramp();
    let (lightness, chroma) = SURFACE;

    ThemeRoles {
        primary: color(0.84, 0.11),
        on_primary: color(0.2, chroma * 1.2),
        surface: color(lightness, chroma),
        on_surface: color(0.96, 0.008),
        on_surface_variant: color(0.82, 0.02),
        surface_container: color(lightness + CONTAINER, chroma * 1.1),
        surface_container_high: color(lightness + HIGH, chroma * 1.15),
        outline: super::TINT_OUTLINE,
    }
}

/*
 * light Blur's roles toward `source`: the same steps turned over, so the surface is near white and each
 * container a step darker, the text near black and the accent a dark ink that stands on the
 * surface
 */
pub fn paper(source: Source) -> ThemeRoles {
    let color = source.ramp();

    ThemeRoles {
        primary: color(0.32, 0.075),
        on_primary: color(0.97, 0.01),
        surface: color(0.96, 0.015),
        on_surface: color(0.17, 0.018),
        on_surface_variant: color(0.34, 0.02),
        surface_container: color(0.92, 0.02),
        surface_container_high: color(0.875, 0.025),
        outline: super::PAPER_OUTLINE,
    }
}

// a hair lighter than the surface, which the pane's fill is at its top edge
pub fn lit(surface: Color) -> Color {
    let [lightness, a, b] = oklab(surface);
    let lift = if lightness > 0.6 { 0.018 } else { 0.032 };

    from_oklab((lightness + lift).min(1.0), a, b)
}

fn oklab(color: Color) -> [f32; 3] {
    let [r, g, b] = super::channels(color).map(linear);
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();

    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn from_oklab(lightness: f32, a: f32, b: f32) -> Color {
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);

    let channel = |linear: f32| (encode(linear.clamp(0.0, 1.0)) * 255.0).round() as u8;

    Color::rgb(
        channel(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s),
        channel(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s),
        channel(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s),
    )
}

fn linear(channel: f32) -> f32 {
    if channel <= 0.040_45 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{contrast, over};

    const RAMPS: [fn(Source) -> ThemeRoles; 2] = [roles, paper];

    fn sources() -> impl Iterator<Item = Source> {
        (0..360).step_by(15).flat_map(|hue| {
            [0.0, 0.03, 0.06, 0.15].map(|chroma| Source {
                hue: hue as f32,
                chroma,
            })
        })
    }

    // the text and the accent hold their contrast on every step of each ramp, whatever the wallpaper
    #[test]
    fn text_reads_on_every_step_whatever_the_hue() {
        for (source, ramp) in sources().flat_map(|source| RAMPS.map(|ramp| (source, ramp))) {
            let roles = ramp(source);
            let steps = [
                roles.surface,
                roles.surface_container,
                roles.surface_container_high,
            ];

            for step in steps {
                assert!(contrast(roles.on_surface, step) >= 7.0, "{source:?}");
                assert!(
                    contrast(roles.on_surface_variant, step) >= 4.5,
                    "{source:?}"
                );
            }

            assert!(contrast(roles.primary, roles.surface) >= 4.5, "{source:?}");
            assert!(
                contrast(roles.on_primary, roles.primary) >= 4.5,
                "{source:?}"
            );
            assert!(
                contrast(over(roles.outline, roles.surface), roles.surface) >= 1.5,
                "{source:?}"
            );
        }
    }

    // the text and accent stay readable through Blur's translucent fill even over an opposing
    // pure-black (light tone) or pure-white (dark tone) backdrop, whatever the wallpaper
    #[test]
    fn blur_text_reads_over_opposing_backdrops() {
        for source in sources() {
            for (ramp, backdrop) in [(roles(source), Color::WHITE), (paper(source), Color::BLACK)] {
                let ground = over(
                    crate::theme::faded(ramp.surface, crate::pane::BLUR_FILL),
                    backdrop,
                );
                assert!(contrast(ramp.on_surface, ground) >= 7.0, "{source:?}");
                assert!(
                    contrast(ramp.on_surface_variant, ground) >= 4.5,
                    "{source:?}"
                );
                assert!(contrast(ramp.primary, ground) >= 4.5, "{source:?}");
            }
        }
    }

    #[test]
    fn blur_keeps_cool_slate_surfaces_without_a_wallpaper() {
        assert_eq!(roles(NEUTRAL).surface, Color::rgb(9, 13, 22));
        assert_eq!(paper(NEUTRAL).surface, Color::rgb(240, 242, 246));
    }

    #[test]
    fn tint_is_continuous_across_the_hue_opposite_slate() {
        for ramp in RAMPS {
            let primary = |hue| {
                let source = Source {
                    hue,
                    chroma: 0.0575,
                };
                let color = ramp(source).primary;
                [color.red(), color.green(), color.blue()]
            };
            for (a, b) in primary(84.99).into_iter().zip(primary(85.01)) {
                assert!(a.abs_diff(b) <= 1);
            }
        }
    }

    #[test]
    fn near_gray_is_hue_independent_and_muted_sources_keep_less_tint() {
        for ramp in RAMPS {
            let neutral = ramp(NEUTRAL);
            for color in [Color::BLACK, Color::WHITE, Color::rgb(127, 129, 128)] {
                assert_eq!(ramp(Source::of(color)), neutral);
            }
            for hue in [30.0, 140.0, 270.0] {
                let palette = |chroma| ramp(Source { hue, chroma });
                assert_eq!(palette(ACHROMATIC), neutral);
                let chroma = |c| Source::of(palette(c).primary).chroma;
                assert!(chroma(0.05) < chroma(FULL));
                assert_eq!(palette(FULL), palette(0.25));
            }
            // Aligned hues gain chroma throughout the blend. Opposing hues can cancel.
            let slate = |chroma| ramp(Source { chroma, ..NEUTRAL });
            let chroma = |c| Source::of(slate(c).primary).chroma;
            assert!(chroma(0.0) < chroma(0.05));
            assert!(chroma(0.05) < chroma(FULL));
        }
    }

    #[test]
    fn a_source_is_read_back_from_its_color() {
        let source = Source::of(Color::rgb(0x90, 0xa9, 0xcb));

        assert!((source.hue - 255.0).abs() < 10.0, "{source:?}");
        assert!(source.chroma > 0.04 && source.chroma < 0.09, "{source:?}");
    }

    #[test]
    fn lit_raises_top_surface_lightness_in_both_dark_and_light_ramps() {
        for source in [
            NEUTRAL,
            Source {
                hue: 220.0,
                chroma: 0.08,
            },
        ] {
            for surface in [roles(source).surface, paper(source).surface] {
                let [l_base, _, _] = oklab(surface);
                let [l_lit, _, _] = oklab(lit(surface));
                assert!(l_lit > l_base, "lit({surface:?}) must be lighter than base");
                assert!(l_lit <= 1.0);
            }
        }
    }
}
