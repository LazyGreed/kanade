//! Animate only the active shell palette. Exports and swatches read settled roles directly.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::{Color, Config, ThemeRoles, contrast, contrasting_ink, interpolate, over};
use crate::island::motion::Mode;

const FADE: Duration = Duration::from_millis(240);

thread_local! {
    static OUTPUTS: RefCell<HashMap<String, Fade>> = RefCell::default();
}

pub(super) fn visible(name: &str, config: &Config, target: ThemeRoles) -> ThemeRoles {
    let (roles, moving) = OUTPUTS.with_borrow_mut(|outputs| {
        sample(outputs, name, config, target, kanade_runtime::clock::now())
    });
    if moving {
        kanade_runtime::request_frame();
    }
    roles
}

struct Fade {
    from: ThemeRoles,
    to: ThemeRoles,
    start: Instant,
    duration: Duration,
}

fn sample(
    outputs: &mut HashMap<String, Fade>,
    name: &str,
    config: &Config,
    target: ThemeRoles,
    now: Instant,
) -> (ThemeRoles, bool) {
    if config.island.motion == Mode::Reduced || config.appearance.high_contrast {
        outputs.remove(name);
        return (target, false);
    }
    let Some(fade) = outputs.get_mut(name) else {
        outputs.insert(
            name.to_owned(),
            Fade {
                from: target,
                to: target,
                start: now,
                duration: Duration::ZERO,
            },
        );
        return (target, false);
    };
    let elapsed = now.saturating_duration_since(fade.start);
    let shown = if elapsed >= fade.duration || fade.from == fade.to {
        fade.to
    } else {
        let t = elapsed.as_secs_f32() / fade.duration.as_secs_f32();
        blend(fade.from, fade.to, t * t * (3.0 - 2.0 * t))
    };
    if fade.to != target {
        *fade = Fade {
            from: shown,
            to: target,
            start: now,
            duration: config.animation_duration(FADE),
        };
    }
    if shown == target && fade.from != target {
        // Quantization can reach the destination before the nominal end of the fade.
        fade.from = target;
    }
    (shown, shown != target)
}

fn blend(a: ThemeRoles, b: ThemeRoles, t: f32) -> ThemeRoles {
    let surface = interpolate(a.surface, b.surface, t);
    // Opposite inks would meet the surface halfway through a tone change.
    let initial_ink = contrasting_ink(a.surface);
    let ink_t = if initial_ink == contrasting_ink(b.surface) {
        t
    } else if initial_ink == contrasting_ink(surface) {
        0.0
    } else {
        1.0
    };
    let foreground = |from: Color, to: Color, ground: Color, minimum: f32| {
        let ink = interpolate(from, to, ink_t);
        if contrast(over(ink, ground), ground) >= minimum {
            ink
        } else {
            contrasting_ink(ground)
        }
    };
    let primary = foreground(a.primary, b.primary, surface, 3.0);
    let on_surface = foreground(a.on_surface, b.on_surface, surface, 4.5);
    let on_surface_variant = foreground(a.on_surface_variant, b.on_surface_variant, surface, 4.5);
    // A raised step can cross the ink switch before the base surface does.
    let container = |from, to| {
        let fill = interpolate(from, to, t);
        let ground = over(fill, surface);
        if [on_surface, on_surface_variant]
            .into_iter()
            .all(|ink| contrast(over(ink, ground), ground) >= 4.5)
            && contrast(primary, ground) >= 3.0
        {
            fill
        } else {
            surface
        }
    };
    ThemeRoles {
        primary,
        on_primary: foreground(a.on_primary, b.on_primary, primary, 4.5),
        surface,
        on_surface,
        on_surface_variant,
        surface_container: container(a.surface_container, b.surface_container),
        surface_container_high: container(a.surface_container_high, b.surface_container_high),
        outline: interpolate(a.outline, b.outline, t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ISLAND_DARK as DARK, ISLAND_LIGHT as LIGHT};

    #[test]
    fn tone_changes_keep_text_and_controls_readable_in_both_directions() {
        use crate::look::Tone::{Dark, Light};
        use crate::theme::{Palette, tint, widget};

        for (dark, light) in [
            (widget(Dark, |_| None), widget(Light, |_| None)),
            (
                Palette::notebook(Dark).shell(),
                Palette::notebook(Light).shell(),
            ),
            (tint::roles(tint::NEUTRAL), tint::paper(tint::NEUTRAL)),
            (DARK, LIGHT),
        ] {
            for (from, to) in [(dark, light), (light, dark)] {
                for step in 0..=100 {
                    let t = step as f32 / 100.0;
                    let frame = blend(from, to, t);
                    assert_eq!(frame.surface, interpolate(from.surface, to.surface, t));
                    for ground in [
                        frame.surface,
                        over(frame.surface_container, frame.surface),
                        frame.track(),
                    ] {
                        for ink in [frame.on_surface, frame.on_surface_variant] {
                            assert!(contrast(over(ink, ground), ground) >= 4.5);
                        }
                        assert!(contrast(frame.primary, ground) >= 3.0);
                    }
                    assert!(contrast(frame.on_primary, frame.primary) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn retargets_from_the_current_rgba_without_crossing_outputs() {
        let mut outputs = HashMap::new();
        let config = Config::default();
        let start = Instant::now();
        let mut draw = |name, target, now| sample(&mut outputs, name, &config, target, now);
        assert_eq!(draw("a", DARK, start), (DARK, false));
        assert_eq!(draw("a", LIGHT, start), (DARK, true));
        let half = start + FADE / 2;
        let (mid, moving) = draw("a", LIGHT, half);
        assert!(moving);
        assert_eq!(mid.surface.red(), 123);
        assert_eq!(mid.outline.alpha(), 58);
        assert_eq!(draw("b", LIGHT, half), (LIGHT, false));
        assert_eq!(draw("a", DARK, half), (mid, true));
        assert_eq!(draw("a", DARK, half + FADE), (DARK, false));
    }

    #[test]
    fn speed_scales_interrupted_fades_without_restarting_settled_outputs() {
        for (speed, millis) in [(50, 480), (100, 240), (200, 120)] {
            let mut outputs = HashMap::new();
            let mut config = Config {
                animation_speed: speed,
                ..Config::default()
            };
            let start = Instant::now();
            let duration = Duration::from_millis(millis);
            let half = start + duration / 2;
            let mid = blend(DARK, LIGHT, 0.5);
            let mut draw = |target, now| sample(&mut outputs, "a", &config, target, now);
            assert_eq!(draw(DARK, start), (DARK, false));
            assert_eq!(draw(LIGHT, start), (DARK, true));
            assert_eq!(draw(DARK, half), (mid, true));
            assert_eq!(draw(DARK, start + duration), (blend(mid, DARK, 0.5), true));
            let end = half + duration;
            assert_eq!(draw(DARK, end), (DARK, false));
            config.animation_speed = 50;
            assert_eq!(sample(&mut outputs, "a", &config, DARK, end), (DARK, false));
        }
    }

    #[test]
    fn a_one_channel_change_stays_settled_after_rounding() {
        let mut outputs = HashMap::new();
        let config = Config::default();
        let start = Instant::now();
        use crate::theme::tint;
        let from = tint::roles(tint::NEUTRAL);
        let to = ThemeRoles {
            outline: Color::rgba(255, 255, 255, from.outline.alpha() + 1),
            ..from
        };
        sample(&mut outputs, "a", &config, from, start);
        assert!(sample(&mut outputs, "a", &config, to, start).1);
        let now = start + FADE * 3 / 4;
        assert_eq!(sample(&mut outputs, "a", &config, to, now), (to, false));
        assert_eq!(outputs["a"].from, to);
    }

    #[test]
    fn accessibility_cancels_animation_and_discards_stale_colors() {
        let mut reduced = Config::default();
        reduced.island.motion = Mode::Reduced;
        let mut contrast = Config::default();
        contrast.appearance.high_contrast = true;
        for bypass in [reduced, contrast] {
            let mut outputs = HashMap::new();
            let config = Config::default();
            let now = Instant::now();
            sample(&mut outputs, "a", &config, DARK, now);
            assert!(sample(&mut outputs, "a", &config, LIGHT, now).1);
            assert_eq!(
                sample(&mut outputs, "a", &bypass, LIGHT, now),
                (LIGHT, false)
            );
            assert!(outputs.is_empty());
        }
    }
}
