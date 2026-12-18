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
            .into_iter()
            .chain(umbriel::related(path))
            .any(|item| mentions(item.label) || mentions(item.help) || mentions(item.path))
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
    let first = field(item, settings, roles);
    let related = umbriel::related(path);
    if path == DURATION {
        return Box::new(ruled(vec![first, animation_preset(settings, roles)], roles));
    }
    if related.is_empty() {
        return first;
    }
    let mut rows = vec![first];
    rows.extend(related.iter().map(|item| field(item, settings, roles)));
    Box::new(ruled(rows, roles))
}

fn field(item: &'static Item, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let path = item.path;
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

    labeled(
        label(item, &shown, settings, roles),
        control,
        true,
        settings,
        roles,
    )
}

const DURATION: &str = "animation.duration_ms";
const PRESET_TITLE: &str = "Animation preset";
static PRESETS: crate::config::Choices =
    crate::config::Choices::named(&["fade", "quick", "smooth"]);

fn animation_preset(settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let state = &settings.umbriel;
    let selected = umbriel::AnimationPreset::ALL
        .iter()
        .copied()
        .find(|&preset| state.matches_preset(preset))
        .map(umbriel::AnimationPreset::name)
        .unwrap_or("");
    let fields = umbriel::preset_values(umbriel::AnimationPreset::Fade);
    let control = segmented(
        "umbriel animation preset".into(),
        &PRESETS,
        selected,
        settings,
        roles,
        state.editable()
            && !state.is_saving()
            && fields.iter().all(|(path, _)| !state.is_busy(path)),
        |name| {
            if let Some(preset) = umbriel::AnimationPreset::from_name(name) {
                Settings::write().umbriel.stage_preset(preset);
            }
        },
    );
    let label = Label {
        node: "umbriel-animation-preset",
        hover_id: "row umbriel animation preset".into(),
        title: PRESET_TITLE.into(),
        help:
            "Set opening style and scales. Replace opening, minimize and workspace curves with easeout and set their durations."
                .into(),
        marks: Vec::new(),
        detail: None,
        keys: settings
            .inspect
            .then(|| fields.iter().map(|(path, _)| (*path).into()).collect()),
        value: None,
        off: None,
        hint: None,
        direct_nav: None,
    };
    labeled(label, control, true, settings, roles)
}

#[test]
fn animation_search_finds_presets_and_related_controls() {
    for &name in PRESETS.names {
        assert!(mentions(DURATION, name));
    }
    assert!(mentions("animation.windows_opacity.enabled", "opening"));
    assert!(mentions("input.touchpad.sensitivity", "swipe"));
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

    let active: Vec<&str> = umb.bindings().iter().map(|b| b.chord.as_str()).collect();
    sync_active_binds(&active);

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

    let slot = bind_slot(chord);

    let control: Box<dyn Widget> = if settings.umbriel.editable() {
        let id = rebind_slot_id(slot);
        let old = chord.clone();

        show_staged_bind(slot, id, pending);

        Box::new(
            Column::new(children![
                rebind_field(
                    chord,
                    id,
                    WIDE,
                    "New chord, like Mod+B",
                    roles,
                    move |text| {
                        umbriel::rebind(old.clone(), text);
                    }
                ),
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
        node: bind_slot_id(slot),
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

macro_rules! bind_slot_table {
    ($prefix:literal, $($tens:literal),*) => {
        [
            $(
                concat!($prefix, $tens, "0"),
                concat!($prefix, $tens, "1"),
                concat!($prefix, $tens, "2"),
                concat!($prefix, $tens, "3"),
                concat!($prefix, $tens, "4"),
                concat!($prefix, $tens, "5"),
                concat!($prefix, $tens, "6"),
                concat!($prefix, $tens, "7"),
                concat!($prefix, $tens, "8"),
                concat!($prefix, $tens, "9"),
            )*
        ]
    };
}

const REBIND_SLOTS: [&str; 260] = bind_slot_table!(
    "umbriel-rebind-",
    "00",
    "01",
    "02",
    "03",
    "04",
    "05",
    "06",
    "07",
    "08",
    "09",
    "10",
    "11",
    "12",
    "13",
    "14",
    "15",
    "16",
    "17",
    "18",
    "19",
    "20",
    "21",
    "22",
    "23",
    "24",
    "25"
);
const BIND_SLOTS: [&str; 260] = bind_slot_table!(
    "umbriel-bind-",
    "00",
    "01",
    "02",
    "03",
    "04",
    "05",
    "06",
    "07",
    "08",
    "09",
    "10",
    "11",
    "12",
    "13",
    "14",
    "15",
    "16",
    "17",
    "18",
    "19",
    "20",
    "21",
    "22",
    "23",
    "24",
    "25"
);
const REBIND_OVERFLOW: &str = "umbriel-rebind-overflow";
const BIND_OVERFLOW: &str = "umbriel-bind-overflow";

#[derive(Default)]
struct BindSlots {
    by_chord: HashMap<String, usize>,
    fields: HashMap<usize, Option<String>>,
}

impl BindSlots {
    fn sync_active(&mut self, active: &[&str]) -> Vec<usize> {
        let mut freed = Vec::new();
        self.by_chord.retain(|chord, &mut slot| {
            let keep = active.contains(&chord.as_str());
            if !keep {
                freed.push(slot);
            }
            keep
        });
        for &slot in &freed {
            self.fields.remove(&slot);
        }
        freed
    }

    fn slot_for(&mut self, chord: &str) -> Option<usize> {
        if let Some(&slot) = self.by_chord.get(chord) {
            return Some(slot);
        }
        let free = (0..REBIND_SLOTS.len())
            .find(|slot| !self.by_chord.values().any(|&used| used == *slot))?;
        self.by_chord.insert(chord.to_owned(), free);
        Some(free)
    }
}

thread_local! {
    static BIND_SLOT_STATE: RefCell<BindSlots> = RefCell::new(BindSlots::default());
}

fn sync_active_binds(active: &[&str]) {
    let freed = BIND_SLOT_STATE.with_borrow_mut(|state| state.sync_active(active));
    for slot in freed {
        let id = REBIND_SLOTS[slot];
        TextInput::blur_if_focused(id);
        TextInput::set_text(id, "");
    }
}

fn bind_slot(chord: &str) -> Option<usize> {
    BIND_SLOT_STATE.with_borrow_mut(|state| state.slot_for(chord))
}

fn rebind_slot_id(slot: Option<usize>) -> &'static str {
    slot.map_or(REBIND_OVERFLOW, |i| REBIND_SLOTS[i])
}

fn bind_slot_id(slot: Option<usize>) -> &'static str {
    slot.map_or(BIND_OVERFLOW, |i| BIND_SLOTS[i])
}

fn show_staged_bind(slot: Option<usize>, id: &'static str, pending: Option<&str>) {
    let Some(slot) = slot else {
        TextInput::set_text(id, pending.unwrap_or(""));
        return;
    };
    BIND_SLOT_STATE.with_borrow_mut(|state| {
        if state.fields.get(&slot).map(Option::as_deref) != Some(pending) {
            TextInput::set_text(id, pending.unwrap_or(""));
            state.fields.insert(slot, pending.map(str::to_owned));
        }
    });
}

fn rebind_field(
    chord: &str,
    id: &'static str,
    width: f32,
    placeholder: &str,
    roles: &Palette,
    submit: impl Fn(String) + 'static,
) -> Box<dyn Widget> {
    let token = ring::register(Stop::new(format!("field umbriel rebind {chord}")).input(id));
    outlined(
        Rectangle::new()
            .width(width)
            .height(FIELD)
            .fill(roles.paper)
            .padding(sides(10.0))
            .align_child(Start, Center)
            .child(input_hint(
                TextInput::new(id)
                    .on_submit(submit)
                    .width(Parent)
                    .size(theme::text::LABEL)
                    .color(roles.ink),
                id,
                placeholder,
                theme::text::LABEL,
                roles,
            )),
        token,
        Some(roles.graphite),
        roles,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_slots_recycle_and_clear_removed_chords() {
        sync_active_binds(&[]);
        let first = bind_slot("Mod+A").unwrap();
        let second = bind_slot("Mod+B").unwrap();
        assert_ne!(first, second);
        let first_id = rebind_slot_id(Some(first));
        show_staged_bind(Some(first), first_id, Some("Mod+Z"));
        assert_eq!(TextInput::text(first_id), "Mod+Z");

        // Removing Mod+A frees its slot and resets its TextInput state.
        sync_active_binds(&["Mod+B"]);
        assert!(TextInput::text(first_id).is_empty());
        assert_eq!(bind_slot("Mod+C"), Some(first));
        sync_active_binds(&[]);
    }
}
