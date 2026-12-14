//! Recommended rules and presets for Umbriel TOML configuration.

use toml_edit::{DocumentMut, Item, Table};
mod blur;
pub use blur::matches_preset;
pub(crate) use blur::{BlurRules, Coverage, SURFACES, blur_rules, with_surface};

use crate::umbriel_config::Editor;
use crate::umbriel_config::edit;

/// Status of a recommended rule in Umbriel's config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleStatus {
    Active,
    Missing,
}

/// Information about a recommended rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub status: RuleStatus,
}

/// A preset recommended rule definition.
#[derive(Debug, Clone, Copy)]
pub struct RulePreset {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub toml_body: &'static str,
}

pub const PRESETS: &[RulePreset] = &[
    RulePreset {
        id: "blur-kanade",
        label: "Blur behind Kanade surfaces",
        description: "Enable blur with popups blurred and non-optimized blur for Kanade Island, Dock, Dock menus, Banners and Launcher",
        toml_body: r#"[[layer_rule]]
match.namespace = "^kanade(-dock(-menu)?|-banners|-launcher)?$"
blur = true
blur_optimized = false
blur_ignore_alpha = 0.5
blur_popups = true
"#,
    },
    RulePreset {
        id: "overview-wallpaper",
        label: "Wallpaper in overview",
        description: "Keep wallpaper visible in the overview backdrop",
        toml_body: r#"[overview]
workspace_wallpaper = true
"#,
    },
];

pub fn preset(id: &str) -> Option<&'static RulePreset> {
    PRESETS.iter().chain(SURFACES.iter()).find(|p| p.id == id)
}

fn namespace(table: &Table) -> Option<&str> {
    table
        .get("match")
        .and_then(|m| match m {
            Item::Table(t) => t.get("namespace").and_then(|item| item.as_str()),
            Item::Value(toml_edit::Value::InlineTable(it)) => {
                it.get("namespace").and_then(|val| val.as_str())
            }
            _ => None,
        })
        .or_else(|| {
            // Also check match.namespace dotted
            table.get("match.namespace").and_then(|item| item.as_str())
        })
}

/// Checks whether a rule preset is active in the given TOML text.
pub fn is_rule_active(text: &str, id: &str) -> bool {
    if id == "blur-kanade" {
        return blur_rules(text).surfaces.into_iter().any(Coverage::enabled);
    }
    if let Some(i) = SURFACES.iter().position(|p| p.id == id) {
        return blur_rules(text).surfaces[i].enabled();
    }
    let (_, body) = edit::unbom(text);
    let Ok(doc) = body.parse::<DocumentMut>() else {
        return false;
    };

    match id {
        "overview-wallpaper" => doc
            .get("overview")
            .and_then(|t| match t {
                Item::Table(tbl) => tbl.get("workspace_wallpaper").and_then(|v| v.as_bool()),
                Item::Value(toml_edit::Value::InlineTable(it)) => {
                    it.get("workspace_wallpaper").and_then(|v| v.as_bool())
                }
                _ => None,
            })
            .unwrap_or(false),
        _ => false,
    }
}

/// Appends a rule preset to the TOML document.
pub fn apply_rule_to_text(text: &str, id: &str) -> Result<String, String> {
    preset(id).ok_or_else(|| format!("unknown rule: {id}"))?;
    let result = if id == "overview-wallpaper" {
        if is_rule_active(text, id) {
            return Ok(text.to_owned());
        }
        edit::set(text, "overview.workspace_wallpaper", "true")?
    } else {
        blur::change(text, id, true)?
    };
    Ok(result.unwrap_or_else(|| text.to_owned()))
}

/// Removes a rule preset from the TOML document.
pub fn remove_rule_from_text(text: &str, id: &str) -> Result<Option<String>, String> {
    if id == "overview-wallpaper" {
        return if is_rule_active(text, id) {
            edit::remove(text, "overview.workspace_wallpaper")
        } else {
            Ok(None)
        };
    }
    blur::change(text, id, false)
}

impl Editor<'_> {
    pub(crate) fn rules_with_blur(&self) -> Result<(Vec<RuleInfo>, BlurRules), String> {
        let text = match std::fs::read_to_string(&self.file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", self.file.display())),
        };

        let mut results = Vec::with_capacity(PRESETS.len());
        for p in PRESETS {
            let active = is_rule_active(&text, p.id);
            results.push(RuleInfo {
                id: p.id,
                label: p.label,
                description: p.description,
                status: if active {
                    RuleStatus::Active
                } else {
                    RuleStatus::Missing
                },
            });
        }

        Ok((results, blur_rules(&text)))
    }

    /// Applies a recommended rule preset.
    pub fn apply_rule(&self, id: &str) -> Result<String, String> {
        let p = preset(id).ok_or_else(|| format!("unknown rule: {id}"))?;
        self.change(true, |bytes| {
            let text =
                std::str::from_utf8(bytes).map_err(|_| String::from("the config is not UTF-8"))?;

            let new_text = apply_rule_to_text(text, id)?;
            if new_text == text {
                return Ok(crate::umbriel_config::Plan::Same(format!(
                    "{id} unchanged (active or custom)"
                )));
            }
            Ok(crate::umbriel_config::Plan::Write(
                new_text.into_bytes(),
                format!("applied {}", p.id),
            ))
        })
    }

    /// Removes a recommended rule preset.
    pub fn remove_rule(&self, id: &str) -> Result<String, String> {
        let _ = preset(id).ok_or_else(|| format!("unknown rule: {id}"))?;
        self.change(true, |bytes| {
            let text =
                std::str::from_utf8(bytes).map_err(|_| String::from("the config is not UTF-8"))?;

            let blur = id.starts_with("blur-");
            let change = if is_rule_active(text, id) {
                remove_rule_from_text(text, id)?
            } else {
                None
            };
            match change {
                Some(new_text) => Ok(crate::umbriel_config::Plan::Write(
                    new_text.into_bytes(),
                    if blur {
                        format!("removed managed {id} rules only (custom rules unchanged)")
                    } else {
                        format!("removed {id}")
                    },
                )),
                None if blur => Ok(crate::umbriel_config::Plan::Same(format!(
                    "{id} unchanged (no managed rules removed, custom rules preserved)"
                ))),
                None => Ok(crate::umbriel_config::Plan::Same(format!(
                    "{id} is not set"
                ))),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[general]
autostart = ["kanade"]

[[layer_rule]]
match.namespace = "^kanade(-dock|-banners)?$"
blur = true
blur_optimized = false
blur_ignore_alpha = 0.5
blur_popups = true
"#;

    #[test]
    fn blur_preset_and_distribution_keep_shadows_below_the_threshold() {
        for text in [
            preset("blur-kanade").unwrap().toml_body,
            include_str!("../../dist/umbriel/config.toml"),
        ] {
            let rules = blur_rules(text);
            assert!(rules.surfaces.into_iter().all(Coverage::enabled));
            assert!(!rules.blurs_island_shadow);
            assert!(!rules.blurs_banner_shadow);
            assert!(text.contains("blur_ignore_alpha = 0.5"));
        }
    }

    #[test]
    fn only_enabled_low_threshold_island_rules_blur_the_shadow() {
        let legacy = SAMPLE
            .replace("0.5", "0.08")
            .replace("optimized = false", "optimized = true");
        assert!(blur_rules(&legacy).blurs_island_shadow);
        assert!(!blur_rules(SAMPLE).blurs_island_shadow);
        assert!(!blur_rules(&legacy.replace("blur = true", "blur = false")).blurs_island_shadow);
        assert!(
            !blur_rules(&legacy.replace("^kanade(-dock|-banners)?$", "^kanade-dock$"))
                .blurs_island_shadow
        );
    }

    #[test]
    fn legacy_blur_only_affects_matching_shadows() {
        for (pattern, island, banner) in [
            ("^kanade(-dock|-banners)?$", true, true),
            ("^kanade-banners$", false, true),
            ("^kanade$", true, false),
        ] {
            let text = SAMPLE.replace("^kanade(-dock|-banners)?$", pattern);
            let legacy = blur_rules(&text.replace("0.5", "0.08"));
            assert_eq!(legacy.blurs_island_shadow, island, "{pattern}");
            assert_eq!(legacy.blurs_banner_shadow, banner, "{pattern}");
            assert!(!blur_rules(&text).blurs_banner_shadow, "{pattern}");
        }
    }

    #[test]
    fn split_custom_rules_survive_filling_gaps_and_removing_managed_rules() {
        let custom = r#"[[layer_rule]]
match.namespace = "^kanade$"
blur = true
blur_ignore_alpha = 0.5
[[layer_rule]]
match.namespace = "^kanade-dock(-menu)?$"
blur = true
[[layer_rule]]
match = { namespace = "^kanade-banners$" }
blur = true
blur_ignore_alpha = 0.08
[[layer_rule]]
match.namespace = "^not-kanade$"
blur = true
"#;
        let rules = blur_rules(custom);
        assert_eq!(
            rules.surfaces,
            [
                Coverage::Custom(true),
                Coverage::Custom(true),
                Coverage::Custom(true),
                Coverage::Custom(true),
                Coverage::Missing
            ]
        );
        assert!(!rules.blurs_island_shadow && rules.blurs_banner_shadow);
        assert!(with_surface("kanade-banners", || rules.current_surface_enabled()));
        assert!(!with_surface("kanade-launcher", || rules.current_surface_enabled()));
        assert_eq!(remove_rule_from_text(custom, "blur-kanade").unwrap(), None);
        let applied = apply_rule_to_text(custom, "blur-kanade").unwrap();
        assert_eq!(blur_rules(&applied).surfaces[4], Coverage::Managed);
        assert_eq!(
            apply_rule_to_text(&applied, "blur-kanade").unwrap(),
            applied
        );
        assert_eq!(
            remove_rule_from_text(&applied, "blur-kanade")
                .unwrap()
                .as_deref(),
            Some(custom)
        );
    }

    #[test]
    fn unmarked_split_rules_with_preset_values_remain_user_owned() {
        for surface in SURFACES {
            let custom = surface.toml_body.replace(" # Managed by Kanade", "");
            assert_eq!(remove_rule_from_text(&custom, surface.id).unwrap(), None);
            let applied = apply_rule_to_text(&custom, "blur-kanade").unwrap();
            assert_eq!(
                remove_rule_from_text(&applied, "blur-kanade").unwrap(),
                Some(custom)
            );
        }
    }

    #[test]
    fn splitting_combined_blur_preserves_dock_rule_precedence() {
        let combined = preset("blur-kanade").unwrap().toml_body;
        for enabled in [false, true] {
            let custom =
                format!("[[layer_rule]]\nmatch.namespace = \"^kanade-dock$\"\nblur = {enabled}\n");
            for (text, dock) in [
                (format!("{custom}{combined}"), Coverage::Managed),
                (format!("{combined}{custom}"), Coverage::Custom(enabled)),
            ] {
                let mut expected = [Coverage::Managed; 5];
                expected[1] = dock;
                assert_eq!(blur_rules(&text).surfaces, expected);
                let off = remove_rule_from_text(&text, "blur-banners")
                    .unwrap()
                    .unwrap();
                expected[3] = Coverage::Missing;
                assert_eq!(blur_rules(&off).surfaces, expected, "{text}");
                assert_eq!(off.matches(&custom).count(), 1);
            }
        }
    }

    #[test]
    fn custom_regex_keeps_precedence_after_split_and_apply() {
        let combined = preset("blur-kanade").unwrap().toml_body;
        let custom =
            "[[layer_rule]]\nmatch.namespace = '^kanade-(dock|banners)$'\nblur = false # keep\n";
        let off = remove_rule_from_text(&format!("{combined}{custom}"), "blur-launcher")
            .unwrap()
            .unwrap();
        let doc = off.parse::<DocumentMut>().unwrap();
        let names: Vec<_> = doc["layer_rule"]
            .as_array_of_tables()
            .unwrap()
            .iter()
            .map(|table| namespace(table).unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "^kanade$",
                "^kanade-dock$",
                "^kanade-dock-menu$",
                "^kanade-banners$",
                "^kanade-(dock|banners)$"
            ]
        );
        assert!(off.ends_with(custom));
        assert!(
            apply_rule_to_text(custom, "blur-kanade")
                .unwrap()
                .ends_with(custom)
        );
    }

    #[test]
    fn removing_banner_from_combined_preset_preserves_other_surfaces() {
        let original = preset("blur-kanade").unwrap().toml_body;
        let off = remove_rule_from_text(original, "blur-banners")
            .unwrap()
            .unwrap();
        for surface in SURFACES {
            assert_eq!(
                is_rule_active(&off, surface.id),
                surface.id != "blur-banners"
            );
        }
        let restored = apply_rule_to_text(&off, "blur-banners").unwrap();
        assert_eq!(blur_rules(&restored).surfaces, [Coverage::Managed; 5]);
        for custom in [
            format!("{original}extra = true\n"),
            original.replace("0.5", "0.1"),
            original.replace("blur = true", "blur = false"),
        ] {
            assert_eq!(remove_rule_from_text(&custom, "blur-kanade").unwrap(), None);
            assert_eq!(apply_rule_to_text(&custom, "blur-kanade").unwrap(), custom);
        }
    }

    #[test]
    fn detects_active_rule() {
        assert!(is_rule_active(SAMPLE, "blur-kanade"));
        assert!(!is_rule_active(SAMPLE, "overview-wallpaper"));
    }

    // the recommended rule covers every namespace Kanade draws a pane on; an old narrow rule
    // still reads active, so an existing config is not reported missing
    #[test]
    fn the_recommended_pattern_covers_every_kanade_namespace() {
        use crate::sources::binds::{PANE_NAMESPACES, PANE_PATTERN, covers};

        let body = preset("blur-kanade").unwrap().toml_body;
        assert!(body.contains(PANE_PATTERN));

        for namespace in PANE_NAMESPACES {
            assert_eq!(covers(PANE_PATTERN, namespace), Some(true), "{namespace}");
        }
        assert_eq!(covers(PANE_PATTERN, "kanade-settings"), Some(false));

        assert!(is_rule_active(SAMPLE, "blur-kanade"));
    }

    #[test]
    fn applies_and_removes_rule() {
        let applied = apply_rule_to_text(SAMPLE, "overview-wallpaper").unwrap();
        assert!(is_rule_active(&applied, "overview-wallpaper"));
        assert!(is_rule_active(&applied, "blur-kanade"));

        let removed = remove_rule_from_text(&applied, "overview-wallpaper")
            .unwrap()
            .unwrap();
        assert!(!is_rule_active(&removed, "overview-wallpaper"));
        assert!(is_rule_active(&removed, "blur-kanade"));
    }

    #[test]
    fn bom_prefixed_configs_preserve_bom_across_rule_operations() {
        let bare = "\u{feff}[general]\nautostart = [\"kanade\"]\n";
        assert!(!is_rule_active(bare, "blur-kanade"));
        assert!(!is_rule_active(bare, "overview-wallpaper"));

        let with_blur = apply_rule_to_text(bare, "blur-kanade").unwrap();
        assert!(with_blur.starts_with('\u{feff}'));
        assert!(is_rule_active(&with_blur, "blur-kanade"));
        assert_eq!(
            apply_rule_to_text(&with_blur, "blur-kanade").unwrap(),
            with_blur
        );

        let with_both = apply_rule_to_text(&with_blur, "overview-wallpaper").unwrap();
        assert!(with_both.starts_with('\u{feff}'));
        assert!(is_rule_active(&with_both, "blur-kanade"));
        assert!(is_rule_active(&with_both, "overview-wallpaper"));

        let without_blur = remove_rule_from_text(&with_both, "blur-kanade")
            .unwrap()
            .unwrap();
        assert!(without_blur.starts_with('\u{feff}'));
        assert!(!is_rule_active(&without_blur, "blur-kanade"));
        assert!(is_rule_active(&without_blur, "overview-wallpaper"));

        let without_either = remove_rule_from_text(&without_blur, "overview-wallpaper")
            .unwrap()
            .unwrap();
        assert!(without_either.starts_with('\u{feff}'));
        assert!(!is_rule_active(&without_either, "overview-wallpaper"));

        let sample_bom = format!("\u{feff}{SAMPLE}");
        assert!(is_rule_active(&sample_bom, "blur-kanade"));
        assert!(!is_rule_active(&sample_bom, "overview-wallpaper"));

        let sample_applied = apply_rule_to_text(&sample_bom, "overview-wallpaper").unwrap();
        assert!(sample_applied.starts_with('\u{feff}'));
        assert!(is_rule_active(&sample_applied, "overview-wallpaper"));
        assert!(is_rule_active(&sample_applied, "blur-kanade"));

        let sample_removed_overview = remove_rule_from_text(&sample_applied, "overview-wallpaper")
            .unwrap()
            .unwrap();
        assert!(sample_removed_overview.starts_with('\u{feff}'));
        assert!(!is_rule_active(
            &sample_removed_overview,
            "overview-wallpaper"
        ));
        assert!(is_rule_active(&sample_removed_overview, "blur-kanade"));

        let sample_removed_blur = remove_rule_from_text(&sample_removed_overview, "blur-kanade")
            .unwrap()
            .unwrap();
        assert!(sample_removed_blur.starts_with('\u{feff}'));
        assert!(!is_rule_active(&sample_removed_blur, "blur-kanade"));
    }
}
