//! The Umbriel page's rows: each an option of Umbriel's `config.toml` (`settings::umbriel`)
//! drawn by what it takes. A change stages the edit in memory and the row says it is not saved;
//! Save writes every staged change in one transaction, and Discard drops them.

use super::*;

use crate::settings::umbriel::{self, Control, Current, Item, Number, Shown};

/// The footer's words on the page.
pub fn status(settings: &Settings, roles: &Palette) -> (String, Color) {
    match settings.umbriel.status() {
        Some((text, true)) => (text, roles.warning),
        Some((text, false)) => (text, roles.graphite),
        None => (umbriel::STANDING.to_owned(), roles.graphite),
    }
}

/// Why the rows cannot be read or changed, in one box.
pub fn notices(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let umbriel = &settings.umbriel;
    let warning = roles.warning;

    let mut items: Vec<Box<dyn Widget>> = Vec::new();

    if !umbriel.installed {
        items.push(Box::new(super::notice(
            "Umbriel was not found on PATH. Install Umbriel or check your PATH. Changes will still be validated for valid TOML syntax.",
            warning,
        )));
    }

    if umbriel.config_missing {
        items.push(Box::new(super::notice(
            "Missing ~/.config/umbriel/config.toml",
            warning,
        )));
        let create_btn = super::link(
            "create default config".into(),
            "create-default-config",
            "Create default configuration",
            settings,
            roles,
            umbriel::create_default,
        );
        items.push(create_btn);
    } else if let Some(why) = &umbriel.unreadable {
        items.push(Box::new(super::notice(
            &format!("Umbriel's config cannot be read: {why}"),
            warning,
        )));
    } else if let Some(why) = &umbriel.not_editable {
        items.push(Box::new(super::notice(
            &format!(
                "Umbriel's config is read-only here: {why}. The values shown are what it holds"
            ),
            warning,
        )));
    } else if !umbriel.loaded {
        items.push(Box::new(super::notice(
            "Reading Umbriel's config\u{2026}",
            roles.graphite,
        )));
    }

    items
}

/// Whether an option's name, help or path mentions the query from the start of a word.
pub fn mentions(path: &str, query: &str) -> bool {
    let mentions = |text: &str| words(text).any(|word| word.starts_with(query));

    query == "umbriel"
        || (path == DURATION
            && (mentions(PRESET_TITLE) || PRESETS.names.iter().any(|name| mentions(name))))
        || umbriel::item(path)
            .is_some_and(|item| mentions(item.label) || mentions(item.help) || mentions(item.path))
}

/// Whether a recommended rule matches the search query.
pub fn mentions_rule(id: &str, query: &str) -> bool {
    let mentions = |text: &str| words(text).any(|word| word.starts_with(query));

    query == "umbriel"
        || mentions("rule")
        || mentions("rules")
        || mentions("layer-rule")
        || mentions(id)
        || crate::umbriel_config::rules::preset(id)
            .is_some_and(|p| mentions(p.label) || mentions(p.description))
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|char: char| !char.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

pub fn row(path: &'static str, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let item = umbriel::item(path).expect("the layout's umbriel rows are the page's options");
    let shown = settings.umbriel.shown(item);
    let enabled = shown.editable && !shown.busy && !settings.umbriel.is_saving();

    let control = match &item.control {
        Control::Flag(_) => flag(item, &shown, enabled, settings, roles),
        Control::Number(spec) => number(item, spec, &shown, enabled, settings, roles),
        Control::Choice { options, .. } => {
            let chosen = match &shown.current {
                Current::Text(text) => text.as_str(),
                _ => "",
            };
            let choose = move |option: &'static str| {
                umbriel::change(path, vec![(path, Some(format!("\"{option}\"")))]);
            };

            segmented(
                format!("choice umbriel {path}"),
                options,
                chosen,
                settings,
                roles,
                enabled,
                choose,
            )
        }
        Control::Text { example } => text(item, example, &shown, enabled, roles),
    };

    let field = labeled(
        label(item, &shown, settings, roles),
        control,
        true,
        settings,
        roles,
    );
    if path == DURATION {
        let preset = animation_preset(&shown, enabled, settings, roles);
        Box::new(ruled(vec![field, preset], roles))
    } else {
        field
    }
}

const DURATION: &str = "animation.duration_ms";
const SCALE: &str = "animation.windows_minimize.scale";
const PRESET_TITLE: &str = "Animation preset";
static PRESETS: crate::config::Choices =
    crate::config::Choices::named(&["fade", "quick", "smooth"]);

fn preset_values(name: &str) -> (f64, f64) {
    match name {
        "fade" => (125.0, 1.0),
        "quick" => (150.0, 0.75),
        "smooth" => (250.0, 0.5),
        _ => unreachable!("only preset segments can be selected"),
    }
}

fn selected_preset(duration: &Current, scale: &Current) -> &'static str {
    PRESETS
        .names
        .iter()
        .copied()
        .find(|name| {
            let (ms, target) = preset_values(name);
            *duration == Current::Number(ms) && *scale == Current::Number(target)
        })
        .unwrap_or("")
}

fn animation_preset(
    duration: &Shown,
    enabled: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let scale = settings
        .umbriel
        .shown(umbriel::item(SCALE).expect("minimize scale control"));
    let control = segmented(
        "umbriel animation preset".into(),
        &PRESETS,
        selected_preset(&duration.current, &scale.current),
        settings,
        roles,
        enabled && scale.editable && !scale.busy,
        |name| {
            let (ms, target) = preset_values(name);
            // Stage by row so editing either number later replaces its own preset value.
            for (path, value) in [(DURATION, ms), (SCALE, target)] {
                umbriel::change(path, vec![(path, Some(value.to_string()))]);
            }
        },
    );
    let label = Label {
        node: "umbriel-animation-preset",
        hover_id: "row umbriel animation preset".into(),
        title: PRESET_TITLE.into(),
        help:
            "Set animation duration and minimize scale. Fade keeps floating windows at full size."
                .into(),
        marks: Vec::new(),
        detail: None,
        keys: settings
            .inspect
            .then(|| vec![DURATION.into(), SCALE.into()]),
        value: None,
        off: None,
        hint: None,
        direct_nav: None,
    };
    labeled(label, control, true, settings, roles)
}

#[test]
fn animation_presets_match_both_native_numbers() {
    for &name in PRESETS.names {
        let (ms, target) = preset_values(name);
        for (key, value) in [(DURATION, ms), (SCALE, target)] {
            let Control::Number(spec) = &umbriel::item(key).unwrap().control else {
                panic!("{key} must be numeric")
            };
            assert!((spec.least..=spec.most).contains(&value));
        }
        assert_eq!(
            selected_preset(&Current::Number(ms), &Current::Number(target)),
            name
        );
        assert!(mentions(DURATION, name));
    }
    assert_eq!(
        selected_preset(&Current::Number(125.0), &Current::Number(0.5)),
        ""
    );
    assert_eq!(selected_preset(&Current::Empty, &Current::Number(1.0)), "");
}

pub fn rule_row(id: &'static str, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    use crate::umbriel_config::rules::{Coverage, SURFACES};
    if id == "blur-kanade" {
        let rows = SURFACES
            .iter()
            .zip(settings.umbriel.blur.surfaces)
            .map(|(surface, coverage)| {
                let help = match coverage {
                    Coverage::Custom(_) => "Custom rule. Edit it in Umbriel’s config.toml.",
                    Coverage::Managed => "Managed by Kanade. Switch off to remove this rule.",
                    Coverage::Missing => "No rule. Switch on to add blur for this surface.",
                };
                rule_switch(
                    surface,
                    coverage.enabled(),
                    matches!(coverage, Coverage::Custom(_)),
                    help,
                    settings,
                    roles,
                )
            })
            .collect();
        return Box::new(ruled(rows, roles));
    }
    let preset =
        crate::umbriel_config::rules::preset(id).expect("the layout's rule rows are presets");
    let status = settings
        .umbriel
        .rule_status(id)
        .cloned()
        .unwrap_or(crate::umbriel_config::RuleStatus::Missing);

    let on = matches!(status, crate::umbriel_config::RuleStatus::Active);
    rule_switch(preset, on, false, preset.description, settings, roles)
}

fn rule_switch(
    preset: &crate::umbriel_config::rules::RulePreset,
    on: bool,
    custom: bool,
    help: &str,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let id = preset.id;
    let busy = settings.umbriel.is_busy(id);
    let enabled = !custom && settings.umbriel.editable() && !busy && !settings.umbriel.is_saving();

    let switch_id = format!("switch umbriel rule {id}");
    let hovered = settings.is_hovered(&switch_id);
    let track = super::switch_track(on, hovered, roles);

    let control: Box<dyn Widget> = if !enabled {
        Box::new(track.opacity(theme::DISABLED))
    } else {
        pressed(
            track,
            switch_id,
            move || {
                if on {
                    umbriel::remove_rule(id);
                } else {
                    umbriel::apply_rule(id);
                }
            },
            TARGET / 2.0,
            roles,
        )
    };

    let mut marks: Vec<Box<dyn Widget>> = Vec::new();
    if busy {
        marks.push(Box::new(
            Text::new("Saving\u{2026}")
                .size(theme::text::LABEL_SMALL)
                .color(roles.link)
                .weight(theme::text::SEMIBOLD),
        ));
    }

    let label = Label {
        node: id,
        hover_id: format!("row umbriel rule {id}"),
        title: preset.label.to_owned(),
        help: help.to_owned(),
        marks,
        detail: None,
        keys: settings
            .inspect
            .then(|| vec![String::from("layer_rule / overview  (umbriel config.toml)")]),
        value: None,
        off: None,
        hint: None,
        direct_nav: None,
    };

    labeled(label, control, true, settings, roles)
}

fn label(item: &'static Item, shown: &Shown, settings: &Settings, roles: &Palette) -> Label {
    let path = item.path;
    let mut marks: Vec<Box<dyn Widget>> = Vec::new();

    let mark = if shown.writing {
        Some("Saving\u{2026}")
    } else if shown.pending {
        Some("Not saved")
    } else if shown.busy {
        Some("Saving\u{2026}")
    } else {
        None
    };

    if let Some(mark) = mark {
        marks.push(Box::new(
            Text::new(mark)
                .size(theme::text::LABEL_SMALL)
                .color(roles.link)
                .weight(theme::text::SEMIBOLD),
        ));
    } else if shown.default && settings.umbriel.loaded {
        marks.push(Box::new(
            Text::new("default")
                .size(theme::text::LABEL_SMALL)
                .color(roles.graphite)
                .weight(theme::text::MEDIUM),
        ));
    }

    if shown.set && shown.editable && !shown.busy {
        marks.push(link(
            format!("reset umbriel {path}"),
            "reset",
            "Reset",
            settings,
            roles,
            move || {
                umbriel::change(path, umbriel::reset_changes(item));
            },
        ));
    }

    let detail = match &shown.current {
        Current::Foreign(raw) => Some(format!(
            "The file has {raw}, which this control cannot show; setting it replaces that"
        )),
        _ => None,
    };
    let keys = settings.inspect.then(|| {
        item.paths()
            .iter()
            .map(|path| format!("{path}  (umbriel config.toml)"))
            .collect::<Vec<_>>()
    });

    Label {
        node: path,
        hover_id: path.to_string(),
        title: item.label.to_owned(),
        help: item.help.to_owned(),
        marks,
        detail,
        keys,
        value: None,
        off: shown.refused.clone(),
        hint: None,
        direct_nav: None,
    }
}

fn flag(
    item: &'static Item,
    shown: &Shown,
    enabled: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let path = item.path;
    let on = matches!(shown.current, Current::Flag(true));
    let switch_id = format!("switch umbriel {path}");
    let hovered = settings.is_hovered(&switch_id);
    let track = switch_track(on, hovered, roles);

    if !enabled {
        return Box::new(track.opacity(theme::DISABLED));
    }

    pressed(
        track,
        switch_id,
        move || {
            let next_val = if !on { "true" } else { "false" };
            umbriel::change(path, vec![(path, Some(String::from(next_val)))]);
        },
        TARGET / 2.0,
        roles,
    )
}

fn text(
    item: &'static Item,
    example: &'static str,
    shown: &Shown,
    enabled: bool,
    roles: &Palette,
) -> Box<dyn Widget> {
    let path = item.path;

    if !enabled {
        return readonly(
            match &shown.current {
                Current::Text(text) | Current::Foreign(text) if !text.is_empty() => text.clone(),
                _ => String::from("Not set"),
            },
            roles,
        );
    }

    Box::new(field_with_hint(
        umbriel::input(item),
        example,
        roles,
        move |text| {
            let text = text.trim();
            let value = (!text.is_empty()).then(|| text.to_owned());

            umbriel::change(path, vec![(path, value)]);
        },
    ))
}

fn number(
    item: &'static Item,
    spec: &'static Number,
    shown: &Shown,
    enabled: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    const SIDE: f32 = 30.0;
    const NUMBER: f32 = 56.0;

    let path = item.path;
    let label = item.label;
    let &Number {
        least,
        most,
        step,
        decimals,
        unit,
        ..
    } = spec;
    let value = match shown.current {
        Current::Number(value) => Some(value),
        _ => None,
    };

    if !enabled {
        return readonly(
            match &shown.current {
                Current::Number(value) => {
                    format!("{} {unit}", umbriel::format_number(*value, decimals))
                }
                Current::Foreign(raw) => raw.clone(),
                _ => String::from("Not set"),
            },
            roles,
        );
    }

    let to = move |value: f64| {
        move || {
            let value = value.clamp(least, most);

            umbriel::change(
                path,
                vec![(path, Some(umbriel::format_number(value, decimals)))],
            );
        }
    };
    let base = value.unwrap_or(least);
    let id = umbriel::input(item);

    let unit = Text::new(unit)
        .size(theme::text::LABEL)
        .color(roles.graphite)
        .weight(theme::text::MEDIUM);
    let middle = NUMBER + 4.0 + fixed(Widget::width(&unit)) + 2.0 * 8.0;
    let inside = FIELD - 2.0;

    let side = |node: &'static str, sign: &str, value: f64| {
        let side_id = format!("umbriel stepper {id} {node}");
        let hovered = settings.is_hovered(&side_id);
        let hover_id = side_id.clone();
        let mut btn = Rectangle::new()
            .width(SIDE)
            .height(inside)
            .semantics(|| Semantics::new(Role::Button, node))
            .align_child(Center, Center)
            .cursor(Cursor::Pointer)
            .on_hover(move |inside| hover(hover_id.clone(), inside))
            .on_click(left(to(value)));
        if hovered {
            btn = btn.fill(hover_wash(roles));
        }
        btn.child(
            Text::new(sign)
                .size(theme::text::BODY)
                .color(roles.ink)
                .weight(theme::text::SEMIBOLD),
        )
    };
    let divider = || Rectangle::new().width(1.0).height(inside).fill(roles.rule);

    let token = ring::register(
        Stop::new(format!("field {id}"))
            .input(id)
            .step(move |direction| {
                if direction < 0 {
                    to(base + step)();
                } else {
                    to(base - step)();
                }
            }),
    );

    outlined(
        Rectangle::new()
            .width(2.0 * SIDE + middle + 2.0 + 2.0)
            .height(FIELD)
            .fill(roles.paper)
            .align_child(Center, Center)
            .child(
                Row::new(children![
                    side("less", "\u{2212}", base - step),
                    divider(),
                    Rectangle::new()
                        .width(middle)
                        .height(inside)
                        .padding(sides(8.0))
                        .align_child(Start, Center)
                        .child(
                            Row::new(children![
                                TextInput::new(id)
                                    .width(NUMBER)
                                    .size(theme::text::LABEL)
                                    .color(roles.ink)
                                    .on_submit(move |text| {
                                        let text = text.trim();
                                        if text.is_empty() {
                                            umbriel::change(path, vec![(path, None)]);
                                        } else if let Some(value) = text
                                            .parse::<f64>()
                                            .ok()
                                            .filter(|value| value.is_finite())
                                        {
                                            to(value)();
                                        } else {
                                            Settings::write().umbriel.refuse(
                                                path,
                                                format!("Not saved: {label}: expected a number"),
                                            );
                                        }
                                    }),
                                unit,
                            ])
                            .gap(4.0)
                            .align(Center),
                        ),
                    divider(),
                    side("more", "+", base + step),
                ])
                .align(Center),
            ),
        token,
        Some(roles.graphite),
        roles,
    )
}

/// Lists `[keybinds]` from Umbriel's `config.toml` and lets the user stage chord renames.
pub fn bindings(settings: &Settings, roles: &Palette) -> Column {
    let umb = &settings.umbriel;
    let mut items: Vec<Box<dyn Widget>> = vec![
        Box::new(section_heading("Key bindings", roles)),
        Box::new(wrapped(
            Text::new(
                "Chords bound in Umbriel's [keybinds] table. Enter a new chord to stage a rename; \
                 Save writes every staged rename while preserving actions and options",
            )
            .size(theme::text::LABEL)
            .color(roles.graphite)
            .weight(theme::text::MEDIUM),
            content(),
        )),
    ];

    if umb.bindings().is_empty() {
        let said = if umb.loaded {
            "Umbriel's config.toml has no [keybinds] entries"
        } else {
            "Reading Umbriel's config\u{2026}"
        };
        items.push(Box::new(ruled(
            vec![readonly(said.to_owned(), roles)],
            roles,
        )));
    } else {
        let mut card: Vec<Box<dyn Widget>> = Vec::with_capacity(umb.bindings().len());
        for bind in umb.bindings() {
            card.push(Box::new(ScrollArea::viewport_row(|| {
                bind_row(bind, settings, roles)
            })));
        }
        items.push(Box::new(ruled(card, roles)));
    }

    Column::new(items).width(content()).gap(HEADING)
}

fn bind_row(
    bind: &crate::umbriel_config::Binding,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    const WIDE: f32 = 240.0;

    let chord = &bind.chord;
    let pending = settings.umbriel.rebind_pending(chord);
    let mut marks: Vec<Box<dyn Widget>> = Vec::new();

    if pending.is_some() {
        marks.push(Box::new(
            Text::new("Not saved")
                .size(theme::text::LABEL_SMALL)
                .color(roles.link)
                .weight(theme::text::SEMIBOLD),
        ));
    }

    let control: Box<dyn Widget> = if settings.umbriel.editable() {
        let id = bind_row_id("rebind", chord);
        let old = chord.clone();

        show_staged_bind(id, pending);

        Box::new(
            Column::new(children![
                text_field(id, WIDE, "New chord, like Mod+B", roles, move |text| {
                    umbriel::rebind(old.clone(), text);
                }),
                Text::new("Enter stages the change")
                    .size(theme::text::LABEL_SMALL)
                    .color(roles.graphite)
                    .weight(theme::text::MEDIUM),
            ])
            .width(WIDE)
            .gap(4.0),
        )
    } else {
        readonly(String::from("Read-only here"), roles)
    };

    let label = Label {
        node: bind_row_id("bind", chord),
        hover_id: format!("umbriel bind {chord}"),
        title: chord.clone(),
        help: bind.action.clone(),
        marks,
        detail: pending.map(|new| format!("Save renames it to {new}")),
        keys: None,
        value: None,
        off: None,
        hint: None,
        direct_nav: None,
    };

    labeled(label, control, true, settings, roles)
}

thread_local! {
    static BIND_ROWS: RefCell<HashMap<String, &'static str>> = RefCell::new(HashMap::new());
    static BIND_FIELDS: RefCell<HashMap<&'static str, Option<String>>> = RefCell::new(HashMap::new());
}

fn show_staged_bind(id: &'static str, pending: Option<&str>) {
    BIND_FIELDS.with_borrow_mut(|fields| {
        if fields.get(id).map(Option::as_deref) != Some(pending) {
            TextInput::set_text(id, pending.unwrap_or(""));
            fields.insert(id, pending.map(str::to_owned));
        }
    });
}

fn bind_row_id(kind: &str, chord: &str) -> &'static str {
    let text = format!("umbriel {kind} {chord}");
    BIND_ROWS.with_borrow_mut(|rows| {
        if let Some(&id) = rows.get(&text) {
            return id;
        }
        let id = Box::leak(text.clone().into_boxed_str());
        rows.insert(text, id);
        id
    })
}
