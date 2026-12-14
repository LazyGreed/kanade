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
    let high = shell.track();
    let highest = mix(high, p.ink, 0.05);
    let (dim, bright) = match tone {
        Tone::Dark => (p.paper, highest),
        Tone::Light => (highest, p.paper),
    };
    let shadow = theme::SEMANTIC.island_surface;
    let readable = |color| {
        readable_on(
            color,
            p.ink,
            &[p.paper, p.inset, high, highest],
            a.high_contrast,
        )
    };
    for (key, color) in [
        ("surface", p.paper),
        ("on_surface", p.ink),
        ("surface_variant", high),
        ("on_surface_variant", readable(p.graphite)),
        ("surface_dim", dim),
        ("surface_bright", bright),
        ("surface_container_lowest", p.paper),
        ("surface_container_low", mix(p.paper, p.inset, 0.5)),
        ("surface_container", p.inset),
        ("surface_container_high", high),
        ("surface_container_highest", highest),
        ("outline", shell.edge()),
        ("outline_variant", p.rule),
        ("hover", shell.hover()),
        ("on_hover", p.ink),
        ("shadow", shadow),
        ("scrim", shadow),
    ] {
        roles.insert(key.to_owned(), hex(color));
    }

    // Keep selection backgrounds subdued and reserve warning and error hues for signals.
    for (name, color, on) in [
        ("primary", shell.primary, shell.on_primary),
        (
            "secondary",
            readable(mix(p.graphite, p.cobalt, 0.35)),
            p.paper,
        ),
        ("tertiary", readable(p.warning), p.paper),
        ("error", readable(p.critical), p.paper),
    ] {
        let container = mix(p.paper, color, 0.18);
        roles.insert(name.to_owned(), hex(color));
        roles.insert(format!("on_{name}"), hex(on));
        roles.insert(format!("{name}_container"), hex(container));
        roles.insert(
            format!("on_{name}_container"),
            hex(readable_on(color, p.ink, &[container], a.high_contrast)),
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
        let normal = readable_on(base, p.ink, &[p.paper], a.high_contrast);
        let strong = roles
            .get(&bright)
            .and_then(|s| matugen::hex(s))
            .unwrap_or_else(|| mix(normal, p.ink, 0.32));
        roles.insert(key, hex(normal));
        roles.insert(
            bright,
            hex(readable_on(strong, p.ink, &[p.paper], a.high_contrast)),
        );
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
                            assert!(key.starts_with("ansi_") || roles.contains_key(key), "{key}");
                        }
                    }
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
