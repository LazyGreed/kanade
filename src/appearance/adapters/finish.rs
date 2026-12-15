//! Expand the shell's finish into opaque client colors without changing the Matugen cache.

use kanade_runtime::Color;

use super::{Appearance, BTreeMap, Generation, Scheme, Tone};
use crate::appearance::matugen;
use crate::theme::{self, Palette, ThemeRoles, mix, readable_on};

pub(super) fn scheme(
    a: &Appearance,
    generation: Option<&Generation>,
    cached: Option<&Scheme>,
) -> Scheme {
    let mut output = generation
        .map(|g| &g.scheme)
        .or(cached)
        .cloned()
        .unwrap_or_else(|| Generation::fallback(Default::default()).scheme);
    let palettes = generation.and_then(|g| g.palettes.as_ref());
    for (tone, roles) in [
        (Tone::Dark, &mut output.dark),
        (Tone::Light, &mut output.light),
    ] {
        let shell = matugen::effective_roles(palettes, a, tone);
        expand(roles, shell, a, tone);
    }
    output
}

fn hex(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue())
}

fn expand(roles: &mut BTreeMap<String, String>, shell: ThemeRoles, a: &Appearance, tone: Tone) {
    let p = Palette::from_roles(shell, tone, a.high_contrast);
    // Mid-tone custom surfaces can leave no room to raise a background toward
    // the text. Limit that step before choosing a common ink for all clients.
    let strongest_ink = theme::contrasting_ink(p.paper);
    let ink = readable_on(p.ink, strongest_ink, &[p.paper], a.high_contrast);
    let ground = |color| readable_on(color, p.paper, &[ink], a.high_contrast);
    let inset = ground(p.inset);
    let low = ground(mix(p.paper, inset, 0.5));
    let high = ground(shell.track());
    let highest = ground(mix(high, ink, 0.05));
    let hover = ground(shell.hover());
    let (dim, bright) = match tone {
        Tone::Dark => (p.paper, highest),
        Tone::Light => (highest, p.paper),
    };
    let shadow = theme::SEMANTIC.island_surface;
    let grounds = [p.paper, low, inset, high, highest, hover];
    let readable = |color| readable_on(color, ink, &grounds, a.high_contrast);
    let on_paper = |color| readable_on(color, ink, &[p.paper], a.high_contrast);
    let primary = on_paper(shell.primary);
    let variant = readable(p.graphite);
    let edge = shell.edge();
    for (key, color) in [
        ("surface", p.paper),
        ("on_surface", ink),
        ("surface_variant", high),
        ("on_surface_variant", variant),
        ("primary_text", readable(primary)),
        ("disabled_text", readable(edge)),
        ("breeze_neutral", readable(theme::BREEZE_NEUTRAL)),
        ("breeze_positive", readable(theme::BREEZE_POSITIVE)),
        ("surface_dim", dim),
        ("surface_bright", bright),
        ("surface_container_lowest", p.paper),
        ("surface_container_low", low),
        ("surface_container", inset),
        ("surface_container_high", high),
        ("surface_container_highest", highest),
        ("outline", edge),
        ("outline_variant", p.rule),
        ("hover", hover),
        ("on_hover", ink),
        ("shadow", shadow),
        ("scrim", shadow),
    ] {
        roles.insert(key.to_owned(), hex(color));
    }

    let ansi_text = |color| {
        if !a.high_contrast || theme::contrast(ink, p.paper) >= 7.0 {
            return on_paper(color);
        }
        // Near the endpoints, a 1/32 step can skip every readable tint.
        (0..=255)
            .map(|i| mix(color, ink, i as f32 / 255.0))
            .find(|&candidate| theme::contrast(candidate, p.paper) >= 4.5)
            .unwrap_or(ink)
    };
    let (black, white, bright_white) = match tone {
        Tone::Dark => (highest, variant, ink),
        Tone::Light => (variant, p.rule, highest),
    };
    // ANSI grays double as backgrounds. Two readable grays on the same side
    // of the surface can reach at most strongest_contrast / 4.5 against each other.
    let strongest_contrast = theme::contrast(strongest_ink, p.paper);
    let collapsed = 1.1;
    let no_room = if a.high_contrast {
        strongest_contrast < 7.0
    } else {
        strongest_contrast <= 4.5 * collapsed
    };
    for (prefix, dark, light) in [
        ("ansi_", black, white),
        ("ansi_bright_", edge, bright_white),
    ] {
        let (dark, light) = (on_paper(dark), on_paper(light));
        let (dark, light) = if no_room && theme::contrast(dark, light) <= collapsed {
            theme::maximum_contrast_pair()
        } else if !a.high_contrast && dark == light {
            let (black, white) = theme::maximum_contrast_pair();
            let mut grays = (0..=255)
                .map(|v| Color::rgb(v, v, v))
                .filter(|&gray| theme::contrast(gray, p.paper) >= 4.5);
            if strongest_ink == black {
                (black, grays.next_back().unwrap_or(black))
            } else {
                (grays.next().unwrap_or(white), white)
            }
        } else {
            (dark, light)
        };
        roles.insert(format!("{prefix}black"), hex(dark));
        roles.insert(format!("{prefix}white"), hex(light));
    }

    // Keep selection backgrounds subdued and reserve warning and error hues for signals.
    for (name, color, on) in [
        ("primary", primary, shell.on_primary),
        (
            "secondary",
            readable(mix(p.graphite, p.cobalt, 0.35)),
            p.paper,
        ),
        ("tertiary", readable(p.warning), p.paper),
        ("error", readable(p.critical), p.paper),
    ] {
        let container = ground(mix(p.paper, color, 0.18));
        let on = readable_on(on, p.paper, &[color], a.high_contrast);
        roles.insert(name.to_owned(), hex(color));
        roles.insert(format!("on_{name}"), hex(on));
        roles.insert(format!("{name}_container"), hex(container));
        roles.insert(
            format!("on_{name}_container"),
            hex(readable_on(color, ink, &[container], a.high_contrast)),
        );
    }
    for (name, seed) in theme::TERMINAL_HUES {
        let key = format!("kanade_{name}");
        let bright = format!("on_{key}_container");
        let base = roles
            .get(&key)
            .map(String::as_str)
            .and_then(matugen::hex)
            .unwrap_or_else(|| matugen::hex(seed).expect("terminal hue"));
        let normal = ansi_text(base);
        let strong = roles
            .get(&bright)
            .and_then(|s| matugen::hex(s))
            .unwrap_or_else(|| mix(normal, ink, 0.32));
        let strong = ansi_text(strong);
        roles.insert(key, hex(normal));
        roles.insert(bright, hex(strong));
        let ansi = match tone {
            Tone::Dark => strong,
            Tone::Light => normal,
        };
        roles.insert(format!("ansi_bright_{name}"), hex(ansi));
    }
    roles.insert("kanade_finish".into(), a.finish.name().into());
    roles.insert(
        "kanade_radius".into(),
        format!("{}px", a.shape.radius(a.finish, 12.0)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::{Accent, Corners, Finish};
    use std::collections::BTreeSet;

    #[test]
    fn cold_start_covers_clients_and_matches_shell_in_both_tones() {
        let mut a = Appearance::default();
        for finish in [Finish::Mono, Finish::Paper, Finish::Blur] {
            a.finish = finish;
            for high_contrast in [false, true] {
                a.high_contrast = high_contrast;
                let output = scheme(&a, None, None);
                for (tone, roles) in [(Tone::Dark, &output.dark), (Tone::Light, &output.light)] {
                    let expected = matugen::effective_roles(None, &a, tone);
                    assert_eq!(roles["primary"], hex(expected.primary));
                    assert_eq!(roles["surface"], hex(expected.surface));
                    assert_eq!(roles["on_surface"], hex(expected.on_surface));
                    assert_eq!(roles["kanade_finish"], finish.name());
                    assert_eq!(
                        roles["kanade_radius"],
                        if finish == Finish::Paper {
                            "0px"
                        } else {
                            "12px"
                        }
                    );
                    let color = |key: &str| matugen::hex(&roles[key]).unwrap();
                    for key in [
                        "primary",
                        "secondary",
                        "tertiary",
                        "error",
                        "surface",
                        "hover",
                        "primary_container",
                        "secondary_container",
                        "tertiary_container",
                        "error_container",
                    ] {
                        let ratio = theme::contrast(color(key), color(&format!("on_{key}")));
                        assert!(
                            ratio >= if high_contrast { 7.0 } else { 4.5 },
                            "{key} {finish:?} {tone:?} {ratio}"
                        );
                    }
                    for key in [
                        "shadow",
                        "scrim",
                        "surface_container_low",
                        "surface_container",
                        "surface_container_high",
                        "surface_container_highest",
                        "outline_variant",
                        "on_surface_variant",
                    ] {
                        color(key);
                    }
                    let mut hues = BTreeSet::new();
                    for (name, _) in theme::TERMINAL_HUES {
                        for key in [
                            format!("kanade_{name}"),
                            format!("on_kanade_{name}_container"),
                        ] {
                            assert!(theme::contrast(color(&key), expected.surface) >= 4.5);
                        }
                        hues.insert(&roles[&format!("kanade_{name}")]);
                    }
                    assert_eq!(hues.len(), 6);
                    for template in [
                        include_str!("templates/gtk.css"),
                        include_str!("templates/kde.colors"),
                        include_str!("templates/qtct.conf"),
                        include_str!("templates/niri.kdl"),
                        include_str!("templates/umbriel.toml"),
                        include_str!("templates/kitty.conf"),
                    ] {
                        for field in template.split("{{").skip(1) {
                            let (key, _) = field.split_once("}}").unwrap();
                            assert!(roles.contains_key(key), "{key}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn client_text_survives_reversed_and_mid_tone_surfaces() {
        let mut a = Appearance::default();
        a.accent = Accent::Custom;
        for surface in [
            "#101010", "#606060", "#757575", "#777777", "#909090", "#fafafa",
        ] {
            a.surface = Some(surface.into());
            a.foreground = a.surface.clone();
            a.custom_accent = a.surface.clone();
            let output = scheme(&a, None, None);
            for roles in [&output.dark, &output.light] {
                assert_eq!(roles["surface"], surface);
                let check = |fg: &str, bg: &str| {
                    let color = |key: &str| matugen::hex(&roles[key]).unwrap();
                    assert!(
                        theme::contrast(color(fg), color(bg)) >= 4.5,
                        "{surface} {fg} on {bg}"
                    );
                };
                for bg in [
                    "surface",
                    "surface_container_low",
                    "surface_container",
                    "surface_container_high",
                    "surface_container_highest",
                    "hover",
                ] {
                    for fg in [
                        "on_surface",
                        "on_surface_variant",
                        "primary_text",
                        "disabled_text",
                        "breeze_positive",
                        "breeze_neutral",
                        "error",
                        "tertiary",
                    ] {
                        check(fg, bg);
                    }
                }
                for bg in [
                    "primary",
                    "primary_container",
                    "secondary_container",
                    "hover",
                ] {
                    check(&format!("on_{bg}"), bg);
                }
                for (name, _) in theme::TERMINAL_HUES {
                    check(&format!("kanade_{name}"), "surface");
                    check(&format!("ansi_bright_{name}"), "surface");
                }
                for (black, white) in [
                    ("ansi_black", "ansi_white"),
                    ("ansi_bright_black", "ansi_bright_white"),
                ] {
                    if matches!(surface, "#757575" | "#777777") {
                        check(black, white);
                    } else {
                        check(black, "surface");
                        check(white, "surface");
                    }
                }
            }
        }
    }

    #[test]
    fn light_paper_keeps_ansi_grays_readable_on_default_and_custom_surfaces() {
        let mut a = Appearance::default();
        a.finish = Finish::Paper;
        for surface in [None, Some("#fafafa"), Some("#dedede")] {
            a.surface = surface.map(Into::into);
            let roles = scheme(&a, None, None).light;
            assert_eq!(roles["surface"], surface.unwrap_or("#f7f7f2"));
            let paper = matugen::hex(&roles["surface"]).unwrap();
            for key in [
                "ansi_black",
                "ansi_white",
                "ansi_bright_black",
                "ansi_bright_white",
            ] {
                let gray = matugen::hex(&roles[key]).unwrap();
                assert!(theme::contrast(gray, paper) >= 4.5, "{surface:?} {key}");
            }
        }
    }

    #[test]
    fn normal_ansi_grays_stay_distinct_and_readable_across_grayscale() {
        let mut a = Appearance::default();
        a.high_contrast = false;
        for tone in [Tone::Dark, Tone::Light] {
            let mut shell = matugen::effective_roles(None, &a, tone);
            for v in 0..=255 {
                let surface = Color::rgb(v, v, v);
                shell.surface = surface;
                let mut roles = BTreeMap::new();
                expand(&mut roles, shell, &a, tone);
                for prefix in ["ansi_", "ansi_bright_"] {
                    let gray = |name| matugen::hex(&roles[&format!("{prefix}{name}")]).unwrap();
                    let (dark, light) = (gray("black"), gray("white"));
                    assert_ne!(dark, light, "{tone:?} {v} {prefix}");
                    if theme::contrast(theme::contrasting_ink(surface), surface) > 4.95 {
                        for color in [dark, light] {
                            assert!(
                                theme::contrast(color, surface) >= 4.5,
                                "{tone:?} {v} {prefix}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn normal_contrast_keeps_opposing_ansi_grays_on_custom_mid_gray() {
        let mut a = Appearance::default();
        a.high_contrast = false;
        a.surface = Some("#777777".into());
        let output = scheme(&a, None, None);
        for roles in [&output.dark, &output.light] {
            assert_eq!(roles["surface"], "#777777");
            assert_eq!(roles["ansi_black"], "#000000");
            assert_eq!(roles["ansi_bright_black"], "#000000");
            assert_eq!(roles["ansi_white"], "#ffffff");
            assert_eq!(roles["ansi_bright_white"], "#ffffff");
        }
    }

    #[test]
    fn high_contrast_mid_tones_keep_ansi_pairs_and_hues_distinct() {
        let mut a = Appearance::default();
        a.high_contrast = true;
        for surface in ["#757575", "#777777"] {
            for tone in [Tone::Dark, Tone::Light] {
                // High contrast skips manual overrides, so supply a mid-tone shell directly.
                let mut shell = matugen::effective_roles(None, &a, tone);
                shell.surface = matugen::hex(surface).unwrap();
                let mut roles = BTreeMap::new();
                expand(&mut roles, shell, &a, tone);
                assert_eq!(roles["surface"], surface);
                let color = |key: &str| matugen::hex(&roles[key]).unwrap();
                for (black, white) in [
                    ("ansi_black", "ansi_white"),
                    ("ansi_bright_black", "ansi_bright_white"),
                ] {
                    assert!(theme::contrast(color(black), color(white)) >= 7.0);
                }
                for prefix in ["kanade_", "ansi_bright_"] {
                    let mut hues = BTreeSet::new();
                    for (name, _) in theme::TERMINAL_HUES {
                        let key = format!("{prefix}{name}");
                        assert!(theme::contrast(color(&key), color("surface")) >= 4.5);
                        hues.insert(&roles[&key]);
                    }
                    assert_eq!(hues.len(), 6, "{surface} {prefix}");
                }
            }
        }
    }

    #[test]
    fn custom_accent_and_shape_leave_cached_scheme_untouched() {
        let mut a = Appearance::default();
        a.shape = Corners::Balanced;
        a.accent = Accent::Custom;
        a.custom_accent = Some("#ff6677".into());
        let mut cached = Generation::fallback("old".into()).scheme;
        cached.dark.insert("primary".into(), "#112233".into());
        let result = scheme(&a, None, Some(&cached));
        assert_eq!(result.dark["kanade_radius"], "10px");
        assert_eq!(result.dark["primary"], "#ff6677");
        assert_eq!(cached.dark["primary"], "#112233");
        let failed = Generation::fallback("new".into());
        assert_eq!(
            scheme(&a, Some(&failed), Some(&cached)).wallpaper,
            failed.scheme.wallpaper
        );
    }
}
