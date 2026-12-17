use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Rectangle, Row, ScrollArea, Start, Text, Widget, children,
};

use crate::config::Kind;
use crate::icon::Icon;
use crate::modules::{self, Module};
use crate::settings::layout::{MODULE_GROUPS, MODULES, PAGES, Page, Row as Line, pages_for};
use crate::settings::ring::{self, Stop};
use crate::settings::{Settings, hover, niri, turn_to_setting, umbriel};
use crate::sources::compositor::Compositor;
use crate::theme::{self, Palette};

use super::{
    PAD, content, fixed, help, hover_wash, left, niri_page, notices, outlined,
    section_view_matched, setting, sides, space, umbriel_page,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MatchReason {
    Key(String),
    Alias(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MatchScore {
    pub(crate) score: u32,
    pub(crate) reason: Option<MatchReason>,
}

pub(crate) const SCORE_EXACT_LABEL: u32 = 100;
pub(crate) const SCORE_PREFIX_LABEL: u32 = 80;
pub(crate) const SCORE_SUBSTRING_LABEL: u32 = 60;
pub(crate) const SCORE_SECTION_OR_PAGE: u32 = 50;
pub(crate) const SCORE_ALIAS: u32 = 40;
pub(crate) const SCORE_DESCRIPTION: u32 = 20;
pub(crate) const SCORE_CONFIG_KEY: u32 = 10;

fn lowercase(text: &str) -> Cow<'_, str> {
    if text.is_ascii() && !text.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.to_lowercase())
    }
}

pub(crate) fn is_word_start(text: &str, query: &str) -> bool {
    let text = lowercase(text);
    let query = lowercase(query);
    text.starts_with(query.as_ref())
        || text
            .split(|c: char| !c.is_alphanumeric())
            .any(|part| part.starts_with(query.as_ref()))
}

struct RowMetadata {
    labels: Vec<String>,
    descriptions: Vec<String>,
    config_keys: Vec<String>,
    aliases: Vec<&'static str>,
}

// Index only immutable schema text. Monitor names, bindings and editor
// availability are evaluated from the current snapshot in ranked().
fn index() -> &'static HashMap<&'static Line, RowMetadata> {
    static INDEX: OnceLock<HashMap<&'static Line, RowMetadata>> = OnceLock::new();
    INDEX.get_or_init(|| {
        PAGES
            .iter()
            .flat_map(|page| page.sections)
            .flat_map(|section| section.rows)
            .map(|row| (row, row_metadata(row)))
            .collect()
    })
}

fn row_metadata(row: &Line) -> RowMetadata {
    let mut labels = Vec::new();
    let mut descriptions = Vec::new();
    let mut keys = Vec::new();
    let mut aliases = Vec::new();

    match row {
        Line::Key(MODULES) => {
            keys.push(MODULES.to_string());
            aliases.extend(MODULE_ALIASES);
        }
        Line::Key(key) => {
            keys.push(key.to_string());
            if let Some(s) = setting(key) {
                labels.push(s.label.to_string());
                descriptions.push(help(s));
            }
            match *key {
                "appearance.tone" => aliases.extend(&["dark mode", "light mode", "theme", "color"]),
                "appearance.finish" => aliases.extend(&["transparency", "blur", "matte", "glass"]),
                "appearance.custom_accent"
                | "appearance.surface"
                | "appearance.foreground"
                | "appearance.gradient_end" => {
                    aliases.extend(&["palette", "color", "swatches", "theme editor"])
                }
                "appearance.font" => aliases.extend(&["font", "typography", "text", "typeface"]),
                "island.autohide" => aliases.extend(&["hide", "autohide", "collapse"]),
                "lock.lock-after" => {
                    aliases.extend(&["lock", "security", "screen lock", "auth", "password"])
                }
                "power.profile" => aliases.extend(&["battery", "power", "performance", "saving"]),
                _ => {}
            }
        }
        Line::Position { edge, align } => {
            keys.push(edge.to_string());
            keys.push(align.to_string());
            labels.push(
                match *edge {
                    "shell.edge" => "Combined position",
                    "island.edge" => "Separate Island position",
                    "dock.edge" => "Separate Dock position",
                    _ => "Position",
                }
                .to_string(),
            );
            descriptions.push("Which edge of the screen, and where along it".to_string());
            aliases.extend(&[
                "edge",
                "alignment",
                "top",
                "bottom",
                "left",
                "right",
                "dock placement",
                "bar",
            ]);
        }
        Line::Health => {
            labels.extend(["System health", "Check again"].map(String::from));
            descriptions.push(
                "Checks for required components, daemons, and system integration".to_string(),
            );
            aliases.extend(&["health", "doctor", "diagnostics", "status", "system check"]);
        }
        Line::Login => {
            labels.extend(["Login screen", "Refresh"].map(String::from));
            descriptions.push(
                "Display manager themes, greeter configuration, and login appearance".to_string(),
            );
            aliases.extend(&["login", "sddm", "greeter", "theme", "lock screen"]);
        }
        Line::Place => {
            labels
                .extend(["Weather location", "Find a place", "Use my location"].map(String::from));
            descriptions.push("Look up coordinates from a city name or IP address".to_string());
            aliases.extend(&[
                "weather",
                "place",
                "city",
                "location",
                "find",
                "ip address",
                "geocod",
            ]);
        }
        Line::Outputs => {
            labels.extend(
                [
                    "Displays",
                    "Disconnected monitors",
                    "Enabled",
                    "Mode",
                    "Scale",
                    "Transform",
                    "Variable refresh rate",
                    "Position",
                ]
                .map(String::from),
            );
            descriptions
                .push("Resolution, refresh rate, scaling, arrangements, and VRR".to_string());
            aliases.extend(&[
                "display",
                "displays",
                "monitor",
                "monitors",
                "resolution",
                "scale",
                "scaling",
                "refresh rate",
                "vrr",
                "outputs",
                "rotation",
                "orientation",
                "flip",
                "arrangement",
            ]);
        }
        Line::Niri(path) => {
            keys.push(path.to_string());
            if let Some(item) = niri::item(path) {
                labels.push(item.label.to_string());
                descriptions.push(item.help.to_string());
                descriptions.push(item.path.to_string());
            }
            aliases.extend(&["niri", "window manager", "compositor"]);
        }
        Line::NiriRule(id) => {
            keys.push(id.to_string());
            if let Some(preset) = crate::niri_config::preset(id) {
                labels.push(preset.label.to_string());
                descriptions.push(preset.description.to_string());
            }
            aliases.extend(&["niri", "window rule", "rules", "preset", "layer-rule"]);
        }
        Line::Umbriel(path) => {
            keys.push(path.to_string());
            if let Some(item) = umbriel::item(path) {
                labels.push(item.label.to_string());
                descriptions.push(item.help.to_string());
                descriptions.push(item.path.to_string());
            }
            aliases.extend(&["umbriel", "window manager", "compositor"]);
        }
        Line::UmbrielRule(id) => {
            keys.push(id.to_string());
            if let Some(preset) = crate::umbriel_config::rules::preset(id) {
                labels.push(preset.label.to_string());
                descriptions.push(preset.description.to_string());
            }
            aliases.extend(&["umbriel", "window rule", "rules", "preset", "layer-rule"]);
        }
    }

    for field in labels.iter_mut().chain(&mut descriptions) {
        *field = field.to_lowercase();
    }
    RowMetadata {
        labels,
        descriptions,
        config_keys: keys,
        aliases,
    }
}

pub(crate) fn score_row(
    row: &Line,
    section_title: &str,
    page_title: &str,
    query: &str,
    comp: Compositor,
) -> MatchScore {
    if (matches!(row, Line::Niri(_) | Line::NiriRule(_)) && comp != Compositor::Niri)
        || (matches!(row, Line::Umbriel(_) | Line::UmbrielRule(_)) && comp != Compositor::Umbriel)
    {
        return MatchScore {
            score: 0,
            reason: None,
        };
    }

    let normalized = lowercase(query.trim());
    let query = normalized.as_ref();
    if query.is_empty() {
        return MatchScore {
            score: 0,
            reason: None,
        };
    }

    let fallback;
    let RowMetadata {
        labels,
        descriptions,
        config_keys,
        aliases,
    } = match index().get(row) {
        Some(metadata) => metadata,
        None => {
            fallback = row_metadata(row);
            &fallback
        }
    };

    if matches!(row, Line::Key(MODULES)) && query != MODULES {
        return MatchScore {
            score: best_module(query).0,
            reason: None,
        };
    }

    if let Some(key) = config_keys
        .iter()
        .find(|key| key.eq_ignore_ascii_case(query))
    {
        return MatchScore {
            score: SCORE_EXACT_LABEL,
            reason: Some(MatchReason::Key(key.clone())),
        };
    }

    // 1. Exact label match (100)
    for label in labels {
        if label == query {
            return MatchScore {
                score: SCORE_EXACT_LABEL,
                reason: None,
            };
        }
    }

    // 2. Prefix / word start match in label (80)
    for label in labels {
        if is_word_start(label, query) {
            return MatchScore {
                score: SCORE_PREFIX_LABEL,
                reason: None,
            };
        }
    }

    // 3. Substring in label / module name (60)
    for label in labels {
        if label.contains(query) {
            return MatchScore {
                score: SCORE_SUBSTRING_LABEL,
                reason: None,
            };
        }
    }

    // Check secondary match dimensions
    let section_title = lowercase(section_title);
    let page_title = lowercase(page_title);
    let section_or_page_match = section_title.contains(query) || page_title.contains(query);
    let alias_match = aliases.iter().copied().find(|alias| alias.contains(query));
    let key_match = config_keys
        .iter()
        .find(|key| lowercase(key).contains(query));

    // 4. Section / page title match (50)
    if section_or_page_match {
        let reason = alias_match
            .map(|a| MatchReason::Alias(a.to_string()))
            .or_else(|| key_match.map(|k| MatchReason::Key(k.to_string())));
        return MatchScore {
            score: SCORE_SECTION_OR_PAGE,
            reason,
        };
    }

    // 5. Keyword / alias match (40)
    if let Some(alias) = alias_match {
        return MatchScore {
            score: SCORE_ALIAS,
            reason: Some(MatchReason::Alias(alias.to_string())),
        };
    }

    // 6. Description / help text match (20)
    if descriptions.iter().any(|desc| desc.contains(query)) {
        return MatchScore {
            score: SCORE_DESCRIPTION,
            reason: key_match.map(|k| MatchReason::Key(k.to_string())),
        };
    }

    // 7. Config key match (10)
    if let Some(key) = key_match {
        return MatchScore {
            score: SCORE_CONFIG_KEY,
            reason: Some(MatchReason::Key(key.to_string())),
        };
    }

    let fields = labels
        .iter()
        .chain(descriptions)
        .chain(config_keys)
        .map(String::as_str)
        .chain(aliases.iter().copied())
        .chain([section_title.as_ref(), page_title.as_ref()]);
    let score = terms(query, fields, SCORE_DESCRIPTION);
    if score == SCORE_FUZZY {
        return MatchScore {
            score: if terms(query, labels.iter().map(String::as_str), SCORE_DESCRIPTION) > 0 {
                SCORE_FUZZY_LABEL
            } else {
                SCORE_FUZZY
            },
            reason: None,
        };
    }
    if score > 0 {
        return MatchScore {
            score,
            reason: config_keys.first().cloned().map(MatchReason::Key),
        };
    }

    match row {
        Line::Niri(path) if niri_page::mentions(path, query) => {
            return MatchScore {
                score: SCORE_DESCRIPTION,
                reason: Some(MatchReason::Key(path.to_string())),
            };
        }
        Line::NiriRule(id) if niri_page::mentions_rule(id, query) => {
            return MatchScore {
                score: SCORE_ALIAS,
                reason: Some(MatchReason::Alias("niri rule".to_string())),
            };
        }
        Line::Umbriel(path) if umbriel_page::mentions(path, query) => {
            return MatchScore {
                score: SCORE_DESCRIPTION,
                reason: Some(MatchReason::Key(path.to_string())),
            };
        }
        Line::UmbrielRule(id) if umbriel_page::mentions_rule(id, query) => {
            return MatchScore {
                score: SCORE_ALIAS,
                reason: Some(MatchReason::Alias("umbriel rule".to_string())),
            };
        }
        _ => {}
    }

    MatchScore {
        score: 0,
        reason: None,
    }
}

pub(crate) fn row_stop_id(row: &Line) -> Option<String> {
    match row {
        Line::Key(MODULES) => Some(String::from("filter")),
        Line::Key("appearance.font") => Some(String::from("font")),
        Line::Key(key) => {
            let s = setting(key)?;
            match s.kind {
                Kind::Switch(_) => Some(format!("switch {key}")),
                Kind::Choice(..) => Some(format!("choice {key}")),
                Kind::Millis(..)
                | Kind::Pixels(..)
                | Kind::Percent(..)
                | Kind::Seconds(..)
                | Kind::Minutes(..)
                | Kind::Kelvin(..)
                | Kind::Count(..)
                | Kind::DayTime(..)
                | Kind::Path(..)
                | Kind::Text(..)
                | Kind::Node(..)
                | Kind::PamService(..)
                | Kind::Location(..)
                | Kind::DesktopIds(..)
                | Kind::Words(..)
                | Kind::Paths(..)
                | Kind::Urls(..)
                | Kind::AppIds(..)
                | Kind::Rules(..)
                | Kind::Tiles(..) => Some(format!("field settings {key}")),
                _ => None,
            }
        }
        Line::Niri(path) => {
            let item = niri::item(path)?;
            match item.control {
                niri::Control::Flag | niri::Control::Drawn { .. } => {
                    Some(format!("switch niri {path}"))
                }
                niri::Control::Choice { .. } => Some(format!("choice niri {path}")),
                niri::Control::Number(_) | niri::Control::Text { .. } => {
                    Some(format!("field settings niri {path}"))
                }
            }
        }
        Line::NiriRule(id) => Some(format!("switch niri rule {id}")),
        Line::Umbriel(path) => {
            let item = umbriel::item(path)?;
            match item.control {
                umbriel::Control::Flag(_) => Some(format!("switch umbriel {path}")),
                umbriel::Control::Choice { .. } => Some(format!("choice umbriel {path}")),
                umbriel::Control::Number(_) | umbriel::Control::Text { .. } => {
                    Some(format!("field settings umbriel {path}"))
                }
            }
        }
        Line::UmbrielRule(id) => Some(format!("switch umbriel rule {id}")),
        Line::Health => Some(String::from("check again")),
        Line::Login => Some("refresh login".into()),
        Line::Place => Some(format!("field {}", super::place::INPUT)),
        Line::Position { .. } | Line::Outputs => None,
    }
}

pub(crate) const SUGGESTED_PAGES: &[(&str, &str, Icon)] = &[
    ("Displays", "displays", Icon::Capture),
    ("Keyboard & shortcuts", "compositor", Icon::Columns),
    ("Appearance", "appearance", Icon::Palette),
    ("Network", "network", Icon::Wifi),
    ("Audio", "audio", Icon::Speaker(2)),
    ("Power", "power", Icon::Bolt),
];

pub(crate) fn quick_link(
    label: &'static str,
    target: &'static str,
    icon: Icon,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let id = format!("empty destination {target}");
    let hovered = settings.is_hovered(&id);
    let hover_id = id.clone();
    let focused = ring::is_at(&id);
    let press = move || {
        super::sidebar::leave_search();
        match target {
            "network" | "audio" => turn_to_setting("modules", &format!("switch modules.{target}")),
            _ => turn_to_setting(target, "pages"),
        }
    };

    let icon_widget = icon.on(14.0, roles.cobalt);
    let text_widget = Text::new(label)
        .size(theme::text::LABEL)
        .color(roles.ink)
        .weight(theme::text::SEMIBOLD);

    let width = 14.0 + 8.0 + fixed(Widget::width(&text_widget)) + 2.0 * 12.0;

    let row = Row::new(children![icon_widget, text_widget])
        .gap(8.0)
        .align(Center);

    let btn = Rectangle::new()
        .width(width)
        .height(34.0)
        .padding(sides(12.0))
        .align_child(Start, Center)
        .cursor(Cursor::Pointer)
        .on_hover(move |inside| hover(hover_id.clone(), inside))
        .semantics(move || Semantics::new(Role::Button, label).focused(focused))
        .on_click(left(press))
        .child(row);

    let btn = if hovered {
        btn.fill(hover_wash(roles))
    } else {
        btn.fill(roles.paper)
    };

    outlined(
        btn,
        ring::register(Stop::new(id).press(press)),
        Some(if hovered {
            roles.cobalt
        } else {
            roles.graphite
        }),
        roles,
    )
}

// Keep approximate results below every literal tier. Match within words so
// unrelated letters scattered through help text cannot form an abbreviation.
const SCORE_FUZZY: u32 = 5;
const SCORE_FUZZY_LABEL: u32 = 6;

fn terms<'a>(query: &str, fields: impl Iterator<Item = &'a str> + Clone, literal: u32) -> u32 {
    let mut score = literal;
    for term in query.split_whitespace() {
        if fields.clone().any(|field| field.contains(term)) {
            continue;
        }
        if !(4..=64).contains(&term.len())
            || !term.bytes().all(|c| c.is_ascii_alphanumeric())
            || !fields.clone().any(|field| {
                field
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| fuzzy_word(term, word))
            })
        {
            return 0;
        }
        score = SCORE_FUZZY;
    }
    score
}

fn fuzzy_word(term: &str, word: &str) -> bool {
    if word.len().abs_diff(term.len()) <= 1 && one_typo(term, word) {
        return true;
    }
    if word.len() <= term.len() || word.len() > 2 * term.len() || !word.starts_with(&term[..1]) {
        return false;
    }
    let mut letters = word.bytes();
    term.bytes()
        .all(|wanted| letters.any(|letter| letter == wanted))
}

fn one_typo(query: &str, word: &str) -> bool {
    let mut a = query.as_bytes();
    let mut b = word.as_bytes();
    while !a.is_empty() && a.first() == b.first() {
        a = &a[1..];
        b = &b[1..];
    }
    match (a, b) {
        ([_, rest @ ..], _) if rest == b => true,
        (_, [_, rest @ ..]) if rest == a => true,
        ([_, left @ ..], [_, right @ ..]) if left == right => true,
        ([x, y, left @ ..], [u, v, right @ ..]) => x == v && y == u && left == right,
        _ => false,
    }
}

fn suggested_page(query: &str, comp: Compositor) -> Option<&'static Page> {
    if query.len() < 4 || !query.is_ascii() {
        return None;
    }
    let query = query.to_ascii_lowercase();
    pages_for(comp).find(|page| {
        std::iter::once(page.title)
            .chain(page.sections.iter().map(|section| section.title))
            .flat_map(str::split_whitespace)
            .any(|word| one_typo(&query, &word.to_ascii_lowercase()))
    })
}

fn empty_state(query: &str, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let comp = crate::sources::compositor::active();
    let suggestion = suggested_page(query, comp);
    let mut message = format!("No results for “{query}”");
    if let Some(page) = suggestion {
        message.push_str(&format!(". Did you mean {}?", page.title));
    }
    let title = Text::new(message)
        .size(theme::text::TITLE)
        .color(roles.ink)
        .weight(theme::text::SEMIBOLD);

    let defaults = SUGGESTED_PAGES
        .iter()
        .copied()
        .filter(|(_, target, _)| *target != "compositor" || comp != Compositor::None)
        .filter(|(_, target, _)| suggestion.is_none_or(|page| page.name != *target));
    let buttons = suggestion
        .into_iter()
        .map(|page| (page.title, page.name, page.icon))
        .chain(defaults)
        .map(|(label, target, icon)| quick_link(label, target, icon, settings, roles))
        .collect();
    Box::new(
        Column::new(children![
            super::wrapped(title, content()),
            super::flow(buttons, content(), 10.0)
        ])
        .gap(16.0),
    )
}

const MODULE_ALIASES: &[&str] = &[
    "module",
    "modules",
    "extension",
    "extensions",
    "plugins",
    "widget",
    "widgets",
];

fn module_label(module: &Module) -> String {
    if module.name == modules::CORE {
        "Island core".into()
    } else {
        super::humanized(module.name)
    }
}

// A shared alias or group can match several switches. Only jump to a unique winner.
fn best_module(query: &str) -> (u32, Option<&'static str>) {
    let mut best = None;
    let mut high = 0;
    for module in modules::ALL {
        let score = module_score(module, query);
        if score > high {
            high = score;
            best = Some(module.name);
        } else if score == high {
            best = None;
        }
    }
    (high, best)
}

fn module_target(query: &str) -> Option<String> {
    best_module(query)
        .1
        .filter(|name| *name != modules::CORE)
        .map(|name| format!("switch {MODULES}.{name}"))
}

struct MatchedSection {
    page: &'static Page,
    title: &'static str,
    rows: Vec<(&'static Line, MatchScore)>,
    target: Option<String>,
    max_score: u32,
}

// Bindings come from the compositor file, outside the static page layout.
fn binding_match(page: &'static Page, settings: &Settings, query: &str) -> Option<MatchedSection> {
    match page.name {
        niri::PAGE => rank_bindings(
            page,
            query,
            settings.niri.editable(),
            settings
                .niri
                .bindings()
                .iter()
                .map(|bind| (bind.chord.as_str(), bind.action.as_str())),
        ),
        umbriel::PAGE => rank_bindings(
            page,
            query,
            settings.umbriel.editable(),
            settings
                .umbriel
                .bindings()
                .iter()
                .map(|bind| (bind.chord.as_str(), bind.action.as_str())),
        ),
        _ => None,
    }
}

fn rank_bindings<'a>(
    page: &'static Page,
    query: &str,
    editable: bool,
    bindings: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<MatchedSection> {
    let mut max_score = terms(
        query,
        [
            "key bindings",
            "keybindings",
            "keyboard shortcuts",
            lowercase(page.title).as_ref(),
        ]
        .into_iter(),
        SCORE_SECTION_OR_PAGE,
    );
    let mut best = None;
    for (chord, action) in bindings {
        let score = if chord.eq_ignore_ascii_case(query) || action.eq_ignore_ascii_case(query) {
            SCORE_EXACT_LABEL
        } else {
            terms(
                query,
                [lowercase(chord).as_ref(), lowercase(action).as_ref()].into_iter(),
                SCORE_SUBSTRING_LABEL,
            )
        };
        if score > max_score {
            max_score = score;
            best = Some(chord);
        }
    }
    if max_score == 0 {
        return None;
    }
    let target = best
        .filter(|_| editable)
        .map(|chord| format!("field {} rebind {chord}", page.name));
    Some(MatchedSection {
        page,
        title: "Key bindings",
        target,
        max_score,
        rows: vec![],
    })
}

// Link to the controls built outside layout.rs without starting their workers during search.
fn editor_match(page: &'static Page, settings: &Settings, query: &str) -> Option<MatchedSection> {
    let controls: &[(&'static str, &str, &str)] = match page.name {
        "marketplace" => &[
            (
                "Search marketplace",
                "themes widgets enabled plugins bundled installed catalog",
                "field Search marketplace",
            ),
            (
                "Install from file",
                "local catalog id absolute path toml",
                "market file",
            ),
            ("Refresh", "reload catalog", "market refresh"),
        ],
        "automation" => &[
            (
                "Rule trigger",
                "new rule condition workspace number focused app id local time power battery discharging plugged in",
                "automation event",
            ),
            (
                "Rule action",
                "profile performance save energy disable blur",
                "automation action",
            ),
            ("Save rule", "workflows", "automation save"),
            ("Reload rules", "refresh workflows", "automation reload"),
        ],
        "appearance" if settings.theme_pack.is_none() => &[
            (
                "New theme",
                "theme studio featured themes preview",
                "pill New theme",
            ),
            ("Import theme", "theme file or folder", "pill Import theme"),
            ("Browse folder", "local themes", "pill Browse folder"),
        ],
        "motion" => &[(
            "Animation Studio",
            "spring cubic bézier bezier handles easing curve replay",
            "studio easing",
        )],
        _ => return None,
    };
    let mut best = None;
    let page_title = lowercase(page.title);
    for &(title, aliases, stop) in controls {
        let label = lowercase(title);
        let score = if label == query {
            SCORE_EXACT_LABEL
        } else if label.contains(query) {
            SCORE_SUBSTRING_LABEL
        } else {
            terms(
                query,
                [label.as_ref(), aliases, page_title.as_ref()].into_iter(),
                SCORE_ALIAS,
            )
        };
        if score == 0 {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|m: &MatchedSection| score > m.max_score)
        {
            best = Some(MatchedSection {
                page,
                title,
                target: Some(stop.into()),
                max_score: score,
                rows: vec![],
            });
        }
    }
    best
}

// every row matching the search, ranked by match relevance
fn ranked(settings: &Settings, query: &str, comp: Compositor) -> Vec<MatchedSection> {
    let mut matched_sections = Vec::new();
    for page in pages_for(comp) {
        let title = lowercase(page.title);
        let page_score = if page.sections.is_empty() {
            terms(
                query,
                std::iter::once(title.as_ref()),
                SCORE_SECTION_OR_PAGE,
            )
        } else {
            0
        };
        if page_score > 0 {
            matched_sections.push(MatchedSection {
                page,
                title: "",
                target: None,
                max_score: page_score,
                rows: vec![],
            });
        } else {
            matched_sections.extend(editor_match(page, settings, query));
        }
        matched_sections.extend(binding_match(page, settings, query));
        // Keep the former page names searchable, including in multi-word queries.
        let title = match page.name {
            "shell" | "data" => Cow::Owned(format!("{title} {}", page.name)),
            _ => title,
        };
        for section in page.sections {
            let section_title = section.title.to_lowercase();
            let mut matched_rows: Vec<(&'static Line, MatchScore)> = Vec::new();
            let mut max_score = 0;

            for row in section.rows {
                let mut match_score = score_row(row, &section_title, &title, query, comp);
                if matches!(row, Line::Outputs) {
                    let names = settings
                        .outputs
                        .monitors
                        .iter()
                        .flat_map(|m| [m.output.name.clone(), m.output.product()])
                        .chain(settings.outputs.disconnected.iter().map(|m| m.name.clone()));
                    for name in names {
                        if name.eq_ignore_ascii_case(query) {
                            match_score.score = SCORE_EXACT_LABEL;
                        } else {
                            match_score.score = match_score.score.max(terms(
                                query,
                                std::iter::once(lowercase(&name).as_ref()),
                                SCORE_SUBSTRING_LABEL,
                            ));
                        }
                    }
                }
                if match_score.score > 0 {
                    max_score = max_score.max(match_score.score);
                    matched_rows.push((row, match_score));
                }
            }

            if !matched_rows.is_empty() {
                // sort rows within the section by relevance score descending
                matched_rows.sort_by_key(|a| std::cmp::Reverse(a.1.score));
                matched_sections.push(MatchedSection {
                    page,
                    title: section.title,
                    target: match matched_rows[0].0 {
                        Line::Key(MODULES) => {
                            module_target(query).or_else(|| row_stop_id(matched_rows[0].0))
                        }
                        row => row_stop_id(row),
                    },
                    rows: matched_rows,
                    max_score,
                });
            }
        }
    }

    // sort sections by their highest score descending (stable sort preserves layout order on ties)
    matched_sections.sort_by_key(|a| std::cmp::Reverse(a.max_score));

    matched_sections
}

pub(crate) fn results(settings: &Settings, roles: &Palette) -> Column {
    let query = settings.query.trim().to_lowercase();
    let matched_sections = ranked(settings, &query, crate::sources::compositor::active());
    let mut items: Vec<Box<dyn Widget>> = Vec::new();
    items.extend(notices(settings, roles));
    if matched_sections.iter().any(|m| m.page.name == niri::PAGE) {
        items.extend(niri_page::notices(settings, roles));
    }
    if matched_sections
        .iter()
        .any(|m| m.page.name == umbriel::PAGE)
    {
        items.extend(umbriel_page::notices(settings, roles));
    }
    let found = !matched_sections.is_empty();
    if found {
        let count: usize = matched_sections
            .iter()
            .map(|section| section.rows.len().max(1))
            .sum();
        let noun = if count == 1 { "match" } else { "matches" };
        items.insert(
            0,
            Box::new(super::wrapped(
                Text::new(format!("{count} {noun} for “{}”", settings.query.trim()))
                    .size(theme::text::BODY_LARGE)
                    .color(roles.graphite),
                content(),
            )),
        );
    }

    for matched in matched_sections {
        // Display trials revert outside the Displays page. Open it before offering edits.
        if matched.rows.is_empty() || matches!(matched.rows[0].0, Line::Outputs) {
            items.push(Box::new(ScrollArea::viewport_row(|| {
                super::found_heading(
                    matched.page,
                    matched.title,
                    matched.target.as_deref(),
                    settings,
                    roles,
                )
            })));
            continue;
        }
        items.push(Box::new(ScrollArea::viewport_row(|| {
            section_view_matched(
                matched.page,
                matched.title,
                matched.target.as_deref(),
                matched.rows,
                settings,
                Some(&query),
                roles,
            )
        })));
    }

    if !found {
        items.push(empty_state(settings.query.trim(), settings, roles));
    }

    // Keep the same spacing when focus moves from search into the results.
    let start = space(1.0);
    let marker: Box<dyn Widget> = match ring::search_arrival() {
        Some(token) => Box::new(kanade_runtime::Reveal::new(start, token)),
        None => Box::new(start),
    };
    items.insert(0, marker);
    items.push(Box::new(space(PAD)));

    super::body_column(items)
}

#[cfg(test)]
pub(crate) fn matches_for(row: &Line, query: &str, comp: Compositor) -> bool {
    score_row(row, "", "", query, comp).score > 0
}

pub(crate) fn module_matches(module: &Module, query: &str) -> bool {
    module_score(module, query) > 0
}

fn module_score(module: &Module, query: &str) -> u32 {
    static FIELDS: OnceLock<HashMap<&str, [String; 4]>> = OnceLock::new();
    let fields = FIELDS.get_or_init(|| {
        modules::ALL
            .iter()
            .map(|module| {
                let group = MODULE_GROUPS
                    .iter()
                    .find(|(_, names)| names.contains(&module.name))
                    .map_or("", |(group, _)| *group);
                (
                    module.name,
                    [
                        module_label(module).to_lowercase(),
                        format!("{MODULES}.{}", module.name),
                        module.about.to_lowercase(),
                        group.to_lowercase(),
                    ],
                )
            })
            .collect()
    });
    let [label, key, about, group] = &fields[module.name];
    if query == module.name || query == label || query == key {
        return SCORE_EXACT_LABEL;
    }
    if is_word_start(label, query) {
        return SCORE_PREFIX_LABEL;
    }
    if label.contains(query) || module.name.contains(query) {
        return SCORE_SUBSTRING_LABEL;
    }
    if MODULE_ALIASES.iter().any(|alias| alias.contains(query)) {
        return SCORE_ALIAS;
    }
    let names = [module.name, label.as_str(), key.as_str()];
    let score = terms(
        query,
        names
            .into_iter()
            .chain([about.as_str(), group.as_str()])
            .chain(MODULE_ALIASES.iter().copied()),
        SCORE_DESCRIPTION,
    );
    if score == SCORE_FUZZY && terms(query, names.into_iter(), SCORE_DESCRIPTION) > 0 {
        return SCORE_FUZZY_LABEL;
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_search_tracks_monitor_changes_and_compositor_visibility() {
        let mut settings = Settings::default();
        let query = "test-output-927";
        assert!(ranked(&settings, query, Compositor::None).is_empty());
        settings
            .outputs
            .disconnected
            .push(crate::settings::outputs::Disconnected {
                name: query.to_uppercase(),
                config: Default::default(),
            });
        let matched = ranked(&settings, query, Compositor::None);
        assert_eq!(matched[0].page.name, "displays");
        assert_eq!(matched[0].max_score, SCORE_EXACT_LABEL);
        settings.outputs.disconnected.clear();
        assert!(ranked(&settings, query, Compositor::None).is_empty());
        let row = Line::Niri("layout.gaps");
        assert!(index().contains_key(&row));
        assert!(matches_for(&row, "  GAP  ", Compositor::Niri));
        assert!(!matches_for(&row, "  GAP  ", Compositor::Umbriel));
        assert!(!matches_for(&row, "  ", Compositor::Niri));
    }

    #[test]
    fn typo_suggestions_only_navigate_to_available_pages() {
        use kanade_runtime::Key;

        assert!(suggested_page("unrelated", Compositor::None).is_none());
        assert!(suggested_page("umbirel", Compositor::Niri).is_none());
        assert_eq!(
            suggested_page("umbirel", Compositor::Umbriel).unwrap().name,
            "umbriel"
        );
        let settings = Settings {
            query: "Notifcations".into(),
            ..Default::default()
        };
        ring::begin();
        ring::set_at("search");
        results(&settings, &Palette::for_tone(crate::look::Tone::Dark));
        ring::key(Key::Down);
        assert!(!ring::has_stop("empty destination notifications"));
        assert!(ring::has_stop("switch notifications.sound"));
        ring::begin();
        ring::set_at("search");
        results(
            &Settings {
                query: "unrelatedxyz".into(),
                ..Default::default()
            },
            &Palette::for_tone(crate::look::Tone::Dark),
        );
        ring::key(Key::Down);
        assert!(ring::is_at("empty destination displays"));
        ring::key(Key::Escape);
        assert!(ring::is_at("search"));
    }

    #[test]
    fn fuzzy_results_reach_visible_controls() {
        for (query, stop) in [
            ("visulizer", "choice media.visualizer"),
            ("media visulaizer", "choice media.visualizer"),
            ("bluetoth", "switch modules.bluetooth"),
            ("brghtns", "switch modules.brightness"),
        ] {
            ring::begin();
            let settings = Settings {
                query: query.into(),
                ..Default::default()
            };
            results(&settings, &Palette::for_tone(crate::look::Tone::Dark));
            assert!(ring::has_stop(stop), "{query}");
            assert!(
                ranked(&settings, query, Compositor::None)
                    .iter()
                    .any(|section| section.target.as_deref() == Some(stop)),
                "{query}"
            );
        }
        assert!(!matches_for(
            &Line::Key(MODULES),
            "bluetoth brghtns",
            Compositor::None
        ));
        assert!(!matches_for(&Line::Outputs, "dsp", Compositor::None));
        let row = Line::Key("media.visualizer");
        let fuzzy = score_row(&row, "", "", "visulizer", Compositor::None);
        assert_eq!(fuzzy.score, SCORE_FUZZY_LABEL);
        assert!(score_row(&row, "", "", "media visualizer", Compositor::None).score > fuzzy.score);
        assert!(!matches_for(
            &Line::Niri("layout.gaps"),
            "gpas",
            Compositor::Umbriel
        ));
        assert!(matches_for(
            &Line::Niri("layout.gaps"),
            "gpas",
            Compositor::Niri
        ));
    }

    #[test]
    fn words_can_span_fields_but_must_match_the_same_row() {
        let row = Line::Key("appearance.tone");
        assert!(matches_for(&row, "tone   dark", Compositor::None));
        assert!(!matches_for(
            &row,
            "tone definitely_missing",
            Compositor::None
        ));
        let settings = Settings {
            query: "tone dark".into(),
            ..Default::default()
        };
        ring::begin();
        let _ = results(&settings, &Palette::for_tone(crate::look::Tone::Dark));
        assert!(ring::has_stop("choice appearance.tone"));
        assert!(ring::has_stop("jump to appearance appearance.tone"));
    }

    #[test]
    fn literal_binding_heading_beats_fuzzy_action_but_not_exact_binding() {
        let page = pages_for(Compositor::Niri)
            .find(|page| page.name == niri::PAGE)
            .unwrap();
        let query = "keyboard shortcuts";
        let fuzzy = ("Mod+K", r#"spawn "keyboard-shortcut""#);
        let action = rank_bindings(page, "spawn keyboard shortcuts", true, [fuzzy]).unwrap();
        assert_eq!(action.max_score, SCORE_FUZZY);
        assert_eq!(action.target.as_deref(), Some("field niri rebind Mod+K"));

        let heading = rank_bindings(page, query, true, [fuzzy]).unwrap();
        assert_eq!(heading.max_score, SCORE_SECTION_OR_PAGE);
        assert_eq!(heading.target, None);

        let exact = rank_bindings(page, query, true, [fuzzy, ("Mod+S", query)]).unwrap();
        assert_eq!(exact.max_score, SCORE_EXACT_LABEL);
        assert_eq!(exact.target.as_deref(), Some("field niri rebind Mod+S"));
    }

    #[test]
    fn ranked_results_follow_visible_layout_and_virtual_rows() {
        let settings = Settings::default();
        for comp in [Compositor::Niri, Compositor::Umbriel, Compositor::None] {
            for page in pages_for(comp) {
                assert!(
                    ranked(&settings, &page.title.to_lowercase(), comp)
                        .iter()
                        .any(|m| m.page.name == page.name),
                    "{}",
                    page.name
                );
            }
            let bindings = ranked(&settings, "keyboard shortcuts", comp);
            assert_eq!(
                bindings
                    .iter()
                    .filter(|m| m.title == "Key bindings")
                    .count(),
                usize::from(comp != Compositor::None)
            );
        }
        for (query, page) in [("data", "data"), ("shell", "shell"), ("doctor", "health")] {
            assert!(
                ranked(&settings, query, Compositor::None)
                    .iter()
                    .any(|m| m.page.name == page),
                "{query}"
            );
        }
        for (query, page) in [
            ("find a place", "data"),
            ("variable refresh rate", "displays"),
            ("check again", "health"),
            ("separate dock position", "dock"),
            ("appearance.tone", "appearance"),
            ("modules.audio", "modules"),
        ] {
            let matches = ranked(&settings, query, Compositor::None);
            assert_eq!(matches[0].page.name, page, "{query}");
            assert_eq!(matches[0].max_score, SCORE_EXACT_LABEL);
        }
    }

    #[test]
    fn editor_headings_route_to_controls_without_executing_them() {
        use kanade_runtime::Key;
        for (query, page, title, stop) in [
            (
                "Instal from file",
                "marketplace",
                "Install from file",
                "market file",
            ),
            (
                "Install from file",
                "marketplace",
                "Install from file",
                "market file",
            ),
            (
                "automation save energy",
                "automation",
                "Rule action",
                "automation action",
            ),
            (
                "cubic bézier",
                "motion",
                "Animation Studio",
                "studio easing",
            ),
            (
                "Import theme",
                "appearance",
                "Import theme",
                "pill Import theme",
            ),
        ] {
            let settings = Settings {
                query: query.into(),
                ..Default::default()
            };
            ring::begin();
            ring::set_at("search");
            results(&settings, &Palette::notebook(crate::look::Tone::Dark));
            ring::key(Key::Down);
            assert!(ring::is_at(&format!("open {page} {title}")), "{query}");
            let matches = ranked(&settings, &query.to_lowercase(), Compositor::None);
            assert_eq!(matches[0].target.as_deref(), Some(stop));
            ring::key(Key::Escape);
            assert!(ring::is_at("search"));
            assert!(!ring::has_stop(stop));
        }
        ring::reset();
    }

    #[test]
    fn module_matches_render_and_navigate_to_the_switch() {
        let roles = Palette::for_tone(crate::look::Tone::Dark);
        for query in ["modules.audio", "plugins", "audio"] {
            ring::begin();
            results(
                &Settings {
                    query: query.into(),
                    ..Default::default()
                },
                &roles,
            );
            assert!(ring::has_stop("switch modules.audio"), "{query}");
        }
        assert_eq!(
            module_target("google calendar").as_deref(),
            Some("switch modules.google-calendar")
        );
    }
}
