//! Resolve solid colors before accent selection. Pane effects follow the visible (possibly
//! transitioning) colors, so the contrast check uses the ink actually drawn this frame.

use kanade_runtime::service::Service;

use super::{
    Appearance, Color, ThemeRoles, contrast, contrasting_ink, luminance, mix, readable_on,
};
use crate::appearance::hex;
use crate::look::Finish;

// Signed edge correction. Dark surfaces need light at the lip, light ones need shade.
// Compare encoded channels, matching the wallpaper service's mean luma.
fn edge_balance(surface: Color, light: f32) -> f32 {
    if !light.is_finite() {
        return 0.0;
    }
    let [r, g, b] = super::channels(surface);
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let separation = (luma - light).abs().clamp(0.0, 1.0);
    (1.0 - separation) * (1.0 - 2.0 * luma)
}

impl ThemeRoles {
    pub(crate) fn edge_balance(self) -> f32 {
        super::OUTPUT.with_borrow(|frame| {
            let Some(frame) = frame else { return 0.0 };
            if frame.config.appearance.high_contrast {
                return 0.0;
            }
            crate::sources::wallpaper::Shown::read()
                .on(&frame.name)
                .and_then(|image| image.light)
                .map_or(0.0, |light| edge_balance(self.surface, light))
        })
    }

    pub(crate) fn personalized(mut self, a: &Appearance, wallpaper: Option<Color>) -> Self {
        if a.high_contrast {
            return self;
        }
        let surface = a.surface.as_deref().and_then(hex);
        let foreground = a.foreground.as_deref().and_then(hex);
        let ambient = wallpaper.filter(|_| a.ambient != 0);
        if surface.is_none() && foreground.is_none() && ambient.is_none() {
            return self;
        }
        self.surface = surface.unwrap_or(self.surface);
        if let Some(light) = ambient {
            // Reflect a fraction of the wallpaper's primary even at full strength.
            self.surface = mix(
                self.surface,
                light,
                0.24 * a.ambient.min(100) as f32 / 100.0,
            );
        }
        let ink = contrasting_ink(self.surface);
        let requested = foreground.unwrap_or(self.on_surface);
        self.on_surface = readable_on(requested, ink, &[self.surface], false);
        if surface.is_some() || ambient.is_some() {
            // An arbitrary surface may reverse the finish's polarity. Rebuild the steps
            // from that surface, keeping text readable even on mid-gray backgrounds.
            let step = |amount| {
                let raised = mix(self.surface, self.on_surface, amount);
                if contrast(self.on_surface, raised) >= 4.5 {
                    raised
                } else {
                    mix(self.surface, contrasting_ink(ink), amount)
                }
            };
            self.surface_container = step(0.055);
            self.surface_container_high = step(0.10);
            self.outline = mix(self.surface, self.on_surface, 0.24);
        }
        let grounds = self.grounds();
        self.on_surface = readable_on(self.on_surface, ink, &grounds, false);
        self.on_surface_variant = readable_on(
            mix(self.surface, self.on_surface, 0.74),
            ink,
            &grounds,
            false,
        );
        self.primary = readable_on(self.primary, ink, &grounds, false);
        self.on_primary = self.surface;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PaneEffects {
    pub end: Color,
    pub axis: [f32; 2],
    pub grain: f32,
    pub opacity: f32,
}

pub(crate) fn effects(a: &Appearance, roles: ThemeRoles, opacity: f32) -> Option<PaneEffects> {
    if a.high_contrast {
        return None;
    }
    let start = roles.surface;
    let custom = a.surface.is_some() || a.foreground.is_some() || a.ambient != 0;
    let mut end = a.gradient_end.as_deref().and_then(hex).unwrap_or(start);
    let grain = a.noise.min(100) as f32 * 0.12;
    let mut angle = a.gradient_angle;
    if !custom && end == start && grain == 0.0 {
        if a.finish != Finish::Mono || opacity < 1.0 || a.gradient_end.is_some() {
            return None;
        }
        end = mix(start, roles.surface_container, 0.35);
        if angle == 0 {
            angle = 90;
        }
    }

    // Bound every interpolated color, including the brightest and darkest grain samples.
    // Two saturated endpoints alone can pass while their midpoint fails against dark ink.
    let base = luminance(start);
    let mut min = 0.0_f32;
    let mut max = 1.0_f32;
    for (ink, ratio) in [
        (roles.on_surface, 4.5),
        (roles.on_surface_variant, 4.5),
        (roles.primary, 3.0),
    ] {
        let light = luminance(ink);
        if light > base {
            max = max.min((light + 0.05) / ratio - 0.05);
        } else {
            min = min.max((light + 0.05) * ratio - 0.05);
        }
    }
    let safe = |end: Color, grain: f32, alpha: f32| {
        let spread = grain.ceil() as u8;
        let bound = |upper: bool| {
            let channel = |x: u8, y: u8| {
                if upper {
                    x.max(y).saturating_add(spread)
                } else {
                    x.min(y).saturating_sub(spread)
                }
            };
            let color = Color::rgb(
                channel(start.red(), end.red()),
                channel(start.green(), end.green()),
                channel(start.blue(), end.blue()),
            );
            let backdrop = if upper { super::WHITE } else { super::BLACK };
            luminance(mix(backdrop, color, alpha))
        };
        (min <= 0.0 || bound(false) >= min) && (max >= 1.0 || bound(true) <= max)
    };
    let strength = strongest(|t| safe(mix(start, end, t), grain * t, 1.0));
    let end = mix(start, end, strength);
    let grain = grain * strength;
    let opacity = if opacity < 1.0 {
        1.0 - strongest(|t| safe(end, grain, 1.0 - t * (1.0 - opacity))) * (1.0 - opacity)
    } else {
        opacity
    };
    let (sin, cos) = (angle as f32).to_radians().sin_cos();
    Some(PaneEffects {
        end,
        axis: [cos, sin],
        grain: 2.0 * grain / 255.0,
        opacity,
    })
}

// Eight bisections resolve a full 8-bit channel. Most palettes pass on the first check.
fn strongest(safe: impl Fn(f32) -> bool) -> f32 {
    if safe(1.0) {
        return 1.0;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..8 {
        let mid = (low + high) * 0.5;
        if safe(mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    low
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::Tone;
    use crate::theme::widget;

    #[test]
    fn matching_wallpapers_need_opposite_edges_and_strong_contrast_needs_neither() {
        for (surface, light, sign) in [(Color::BLACK, 0.0, 1.0), (Color::WHITE, 1.0, -1.0)] {
            assert!((edge_balance(surface, light) - sign).abs() < 1e-5);
            assert!(edge_balance(surface, 1.0 - light).abs() < 1e-5);
            assert_eq!(edge_balance(surface, f32::NAN), 0.0);
        }
    }

    #[test]
    fn paper_grain_starts_at_zero_and_increases_with_noise() {
        let mut a = Appearance::default();
        a.finish = Finish::Paper;
        for tone in [Tone::Dark, Tone::Light] {
            let paper = crate::theme::Palette::notebook(tone).shell();
            a.noise = 0;
            assert_eq!(effects(&a, paper, 1.0), None);
            a.noise = 1;
            let paint = effects(&a, paper, 1.0).unwrap();
            assert_eq!(paint.end, paper.surface);
            assert!(paint.grain > 0.0);
        }
    }

    #[test]
    fn mono_defaults_to_a_restrained_tonal_gradient() {
        let mut a = Appearance::default();
        a.finish = Finish::Mono;
        for tone in [Tone::Dark, Tone::Light] {
            let mono = widget(tone, |_| None);
            let paint = effects(&a, mono, 1.0).unwrap();
            assert_ne!(paint.end, mono.surface);
            assert_ne!(paint.end, mono.surface_container);
            assert!(paint.axis[1] > 0.999);
            assert_eq!(paint.grain, 0.0);
            assert_eq!(effects(&a, mono, 0.65), None);
            a.high_contrast = true;
            assert_eq!(effects(&a, mono, 1.0), None);
            a.high_contrast = false;
        }
    }

    #[test]
    fn gradients_follow_the_selected_axis_and_leave_plain_panes_alone() {
        let mut a = Appearance::default();
        let roles = widget(Tone::Dark, |_| None);
        a.finish = Finish::Blur;
        assert_eq!(effects(&a, roles, 1.0), None);
        a.finish = Finish::Paper;
        a.gradient_end = Some("#253040".into());
        a.gradient_angle = 90;
        assert_eq!(effects(&a, roles, 1.0).unwrap().grain, 0.0);
        a.noise = 80;
        let paint = effects(&a, roles, 1.0).unwrap();
        assert_eq!(paint.end, hex("#253040").unwrap());
        assert!(paint.axis[0].abs() < 1e-6 && paint.axis[1] > 0.999);
        assert!(paint.grain > 0.0);
        a.high_contrast = true;
        assert_eq!(effects(&a, roles, 1.0), None);
    }

    #[test]
    fn two_readable_endpoints_can_have_an_unreadable_midpoint() {
        let mut a = Appearance::default();
        a.surface = Some("#ff0000".into());
        a.foreground = Some("#000000".into());
        a.gradient_end = Some("#009900".into());
        let roles = widget(Tone::Light, |_| None).personalized(&a, None);
        let end = hex("#009900").unwrap();
        assert!(contrast(roles.on_surface, end) >= 4.5);
        assert!(contrast(roles.on_surface, mix(roles.surface, end, 0.5)) < 4.5);
        let paint = effects(&a, roles, 1.0).unwrap();
        assert_ne!(paint.end, end);
        for i in 0..=16 {
            let fill = mix(roles.surface, paint.end, i as f32 / 16.0);
            assert!(contrast(roles.on_surface, fill) >= 4.5);
        }
    }

    #[test]
    fn opposing_gradient_and_backdrop_keep_ink_readable_in_both_directions() {
        let mut a = Appearance::default();
        for (tone, opposite) in [(Tone::Dark, "#ffffff"), (Tone::Light, "#000000")] {
            let roles = widget(tone, |_| None);
            a.gradient_end = Some(opposite.into());
            a.noise = 100;
            let paint = effects(&a, roles, 0.5).unwrap();
            let backdrop = hex(opposite).unwrap();
            assert_ne!(paint.end, backdrop);
            assert_ne!(paint.end, roles.surface);
            assert!(paint.opacity > 0.5);
            let spread = (paint.grain * 127.5).round() as u8;
            for i in 0..=16 {
                let fill = mix(roles.surface, paint.end, i as f32 / 16.0);
                let grain = |x: u8| {
                    if tone == Tone::Dark {
                        x.saturating_add(spread)
                    } else {
                        x.saturating_sub(spread)
                    }
                };
                let noisy = Color::rgb(grain(fill.red()), grain(fill.green()), grain(fill.blue()));
                let ground = mix(backdrop, noisy, paint.opacity);
                for text in [roles.on_surface, roles.on_surface_variant] {
                    assert!(contrast(text, ground) >= 4.5);
                }
            }
        }
    }
}
