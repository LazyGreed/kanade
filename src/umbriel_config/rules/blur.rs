use super::{RulePreset, edit, namespace};
use crate::sources::binds::{PANE_NAMESPACES, PANE_PATTERN, covers};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

macro_rules! surface {
    ($id:literal, $name:literal, $label:literal) => {
        RulePreset {
            id: concat!("blur-", $id),
            label: concat!($label, " blur"),
            description: concat!("Blur behind ", $name),
            toml_body: concat!(
                "[[layer_rule]] # Managed by Kanade\n",
                "match.namespace = \"^",
                $name,
                "$\"\n",
                "blur = true\nblur_optimized = false\nblur_ignore_alpha = 0.5\nblur_popups = true\n"
            ),
        }
    };
}

pub(crate) const SURFACES: [RulePreset; PANE_NAMESPACES.len()] = [
    surface!("island", "kanade", "Island"),
    surface!("dock", "kanade-dock", "Dock"),
    surface!("dock-menu", "kanade-dock-menu", "Dock menu"),
    surface!("banners", "kanade-banners", "Notification banner"),
    surface!("launcher", "kanade-launcher", "Launcher"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Coverage {
    #[default]
    Missing,
    Managed,
    Custom(bool),
}

impl Coverage {
    pub fn enabled(self) -> bool {
        matches!(self, Self::Managed | Self::Custom(true))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BlurRules {
    pub surfaces: [Coverage; SURFACES.len()],
    pub blurs_island_shadow: bool,
    pub blurs_banner_shadow: bool,
}

thread_local! {
    #[cfg(test)]
    static LAST_SURFACE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
    static SURFACE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Set the layer namespace for the duration of a view, including any nested fills.
pub(crate) fn with_surface<T>(name: &'static str, draw: impl FnOnce() -> T) -> T {
    struct Restore(Option<&'static str>);
    impl Drop for Restore {
        fn drop(&mut self) {
            #[cfg(test)]
            LAST_SURFACE.set(SURFACE.get());
            SURFACE.set(self.0);
        }
    }
    let _restore = Restore(SURFACE.replace(Some(name)));
    draw()
}

#[test]
fn window_builders_restore_the_parent_surface() {
    let monitor = kanade_runtime::Monitor {
        name: "test-panels".into(),
        width: 1920,
        height: 1080,
    };
    let builders: [fn(&kanade_runtime::Monitor) -> kanade_runtime::LayerWindow; 5] = [
        crate::view::island,
        crate::dock::window,
        crate::dock::context_window,
        crate::banners::window,
        crate::surfaces::launcher::detached::window,
    ];
    with_surface("parent", || {
        for (name, build) in PANE_NAMESPACES.into_iter().zip(builders) {
            drop(build(&monitor));
            assert_eq!(LAST_SURFACE.take(), Some(name));
            assert_eq!(SURFACE.get(), Some("parent"));
        }
    });
    assert_eq!(SURFACE.get(), None);
}

#[test]
fn blur_summary_distinguishes_disabled_from_missing() {
    let mut rules = BlurRules::default();
    assert_eq!(rules.summary(), "missing");
    rules.surfaces[0] = Coverage::Custom(false);
    assert_eq!(rules.summary(), "disabled");
    rules.surfaces.fill(Coverage::Custom(false));
    assert_eq!(rules.summary(), "disabled");
}

impl BlurRules {
    pub fn summary(self) -> String {
        let enabled = self.surfaces.iter().filter(|s| s.enabled()).count();
        let total = self.surfaces.len();
        match enabled {
            0 if self.surfaces.contains(&Coverage::Custom(false)) => "disabled".into(),
            0 => "missing".into(),
            n if n == total => "active".into(),
            _ => format!("partial {enabled}/{total}"),
        }
    }

    pub fn surface_statuses(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        SURFACES
            .into_iter()
            .zip(self.surfaces)
            .map(|(surface, coverage)| {
                let status = match coverage {
                    Coverage::Missing => "missing",
                    Coverage::Managed => "managed",
                    Coverage::Custom(true) => "custom (on)",
                    Coverage::Custom(false) => "custom (off)",
                };
                (surface.id, status)
            })
    }

    pub fn current_surface_enabled(self) -> bool {
        let Some(name) = SURFACE.get() else {
            return self.surfaces.into_iter().all(Coverage::enabled);
        };
        PANE_NAMESPACES
            .iter()
            .position(|&ns| ns == name)
            .is_some_and(|i| self.surfaces[i].enabled())
    }
}

fn covers_surface(pattern: &str, name: &str) -> bool {
    match pattern {
        "^kanade-dock(-menu)?$" | "^kanade-dock(-menu|)$" => {
            matches!(name, "kanade-dock" | "kanade-dock-menu")
        }
        _ => covers(pattern, name) == Some(true),
    }
}

// Unmarked single-surface rules are user-owned even when their settings match ours.
// Only the exact combined presets shipped before marking are also removable.
fn managed(table: &Table) -> bool {
    let Some(pattern) = namespace(table) else {
        return false;
    };
    let combined = matches!(
        pattern,
        PANE_PATTERN | "^kanade(-dock|-banners)?$" | "^kanade(-banners|-dock)?$"
    );
    let marked = table
        .decor()
        .suffix()
        .and_then(|s| s.as_str())
        .is_some_and(|s| s.trim() == "# Managed by Kanade")
        && PANE_NAMESPACES
            .iter()
            .any(|name| pattern == format!("^{name}$"));
    (combined || marked)
        && table.len() == 5
        && table
            .get("match")
            .and_then(Item::as_table)
            .is_some_and(|m| m.is_dotted() && m.len() == 1)
        && table.get("blur").and_then(Item::as_bool) == Some(true)
        && table.get("blur_optimized").and_then(Item::as_bool) == Some(false)
        && table.get("blur_ignore_alpha").and_then(Item::as_float) == Some(0.5)
        && table.get("blur_popups").and_then(Item::as_bool) == Some(true)
}

pub fn matches_preset(table: &Table, id: &str) -> bool {
    managed(table)
        && (id == "blur-kanade"
            || SURFACES
                .iter()
                .zip(PANE_NAMESPACES)
                .any(|(p, name)| p.id == id && covers_surface(namespace(table).unwrap(), name)))
}

pub(crate) fn blur_rules(text: &str) -> BlurRules {
    edit::unbom(text)
        .1
        .parse::<DocumentMut>()
        .map(|doc| inspect(&doc))
        .unwrap_or_default()
}

fn inspect(doc: &DocumentMut) -> BlurRules {
    let mut rules = BlurRules::default();
    let mut visit = |table: &Table| {
        let Some(pattern) = namespace(table) else {
            return;
        };
        let Some(enabled) = table.get("blur").and_then(Item::as_bool) else {
            return;
        };
        let owned = managed(table);
        let shadow = enabled
            && table
                .get("blur_ignore_alpha")
                .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
                .is_some_and(|a| a < 0.5);
        for (slot, name) in rules.surfaces.iter_mut().zip(PANE_NAMESPACES) {
            if !covers_surface(pattern, name) {
                continue;
            }
            *slot = if owned {
                Coverage::Managed
            } else {
                Coverage::Custom(enabled)
            };
            match name {
                "kanade" => rules.blurs_island_shadow = shadow,
                "kanade-banners" => rules.blurs_banner_shadow = shadow,
                _ => {}
            }
        }
    };
    match doc.get("layer_rule") {
        Some(Item::ArrayOfTables(tables)) => tables.iter().for_each(visit),
        Some(Item::Table(table)) => visit(table),
        _ => {}
    }
    rules
}

pub(super) fn change(text: &str, id: &str, apply: bool) -> Result<Option<String>, String> {
    let (bom, body) = edit::unbom(text);
    let mut doc = body
        .parse::<DocumentMut>()
        .map_err(|e| format!("cannot parse TOML: {e}"))?;
    let mut rules = ArrayOfTables::new();
    if apply {
        let before = inspect(&doc);
        let position = match doc.get("layer_rule") {
            Some(Item::ArrayOfTables(tables)) => tables.get(0).and_then(Table::position),
            Some(Item::Table(table)) => table.position(),
            _ => None,
        };
        for (surface, coverage) in SURFACES.iter().zip(before.surfaces) {
            if (id == "blur-kanade" || id == surface.id) && coverage == Coverage::Missing {
                rules.push(surface_table(surface, position)?);
            }
        }
        if rules.is_empty() {
            return Ok(None);
        }
        // Defaults precede even custom regexes whose coverage we cannot determine.
        match doc.get("layer_rule") {
            Some(Item::ArrayOfTables(tables)) => rules.extend(tables.iter().cloned()),
            Some(Item::Table(table)) => rules.push(table.clone()),
            None => {}
            _ => return Err("cannot add layer_rule to non-table".into()),
        }
    } else {
        let Some(Item::ArrayOfTables(tables)) = doc.get("layer_rule") else {
            return Ok(None);
        };
        let mut changed = false;
        for table in tables {
            if !super::matches_preset(table, id) {
                rules.push(table.clone());
                continue;
            }
            changed = true;
            if id != "blur-kanade" {
                let pattern = namespace(table).unwrap();
                for (surface, name) in SURFACES.iter().zip(PANE_NAMESPACES) {
                    if surface.id != id && covers_surface(pattern, name) {
                        rules.push(surface_table(surface, table.position())?);
                    }
                }
            }
        }
        if !changed {
            return Ok(None);
        }
    }
    doc.insert("layer_rule", Item::ArrayOfTables(rules));
    Ok(Some(format!("{bom}{doc}")))
}

fn surface_table(surface: &RulePreset, position: Option<isize>) -> Result<Table, String> {
    let snippet = surface
        .toml_body
        .parse::<DocumentMut>()
        .map_err(|e| e.to_string())?;
    let mut table = snippet["layer_rule"][0].as_table().unwrap().clone();
    table.set_position(position);
    Ok(table)
}
