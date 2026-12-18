//! The niri page's rows: each an option of niri's `config.kdl` (`settings::niri`) drawn by what it
//! takes. A press posts the change to the worker and the row says it is saving until the result
//! comes back; nothing here reads the file or calls the engine.

use super::*;

use crate::settings::niri::{Control, Current, Item, Number, Shown};

// the footer's words on the page
pub fn status(settings: &Settings, roles: &Palette) -> (String, Color) {
    let said =
        |(text, warns): (String, bool)| (text, if warns { roles.warning } else { roles.cobalt });

    // a change waiting for Keep comes first, then niri's own words, then what the monitors last did
    if let Some(trial) = settings.outputs.countdown() {
        return said(trial);
    }

    match settings.niri.status() {
        Some((text, true)) => (text, roles.warning),
        Some((text, false)) => (text, roles.graphite),
        None => match settings.outputs.notice.clone() {
            Some((text, true)) => (text, roles.warning),
            Some((text, false)) => (text, roles.graphite),
            None => (niri::STANDING.to_owned(), roles.graphite),
        },
    }
}

// why the rows cannot be read or changed, in one box
pub fn notices(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let niri = &settings.niri;
    let warning = roles.warning;

    let notice = if let Some(why) = &niri.unreadable {
        Some((format!("niri's config cannot be read: {why}"), warning))
    } else if let Some(why) = &niri.not_editable {
        Some((
            format!("niri's config is read-only here: {why}. The values shown are what it holds"),
            warning,
        ))
    } else if !niri.loaded {
        Some((
            String::from("Reading niri's config\u{2026}"),
            roles.graphite,
        ))
    } else {
        None
    };

    let mut items: Vec<Box<dyn Widget>> = notice
        .map(|(text, ink)| Box::new(super::notice(&text, ink)) as Box<dyn Widget>)
        .into_iter()
        .collect();

    // part of what niri reads, it reads once, when it starts
    if niri.loaded && niri.restart {
        items.push(Box::new(super::notice(
            "Some of this config (spawn-at-startup, environment) niri reads only when it starts, \
             so a change to it applies after a restart",
            roles.graphite,
        )));
    }

    items
}

// whether an option's name, help or path mentions the query from the start of a word, so a letter
// or two does not list every row; the page's own name counts only as the whole word "niri", which
// every row would otherwise carry
pub fn mentions(path: &str, query: &str) -> bool {
    let mentions = |text: &str| words(text).any(|word| word.starts_with(query));

    query == "niri"
        || niri::item(path)
            .is_some_and(|item| mentions(item.label) || mentions(item.help) || mentions(item.path))
}

/// Whether a recommended rule matches the search query.
pub fn mentions_rule(id: &str, query: &str) -> bool {
    let mentions = |text: &str| words(text).any(|word| word.starts_with(query));

    query == "niri"
        || mentions("rule")
        || mentions("rules")
        || mentions("layer-rule")
        || mentions(id)
        || crate::niri_config::preset(id)
            .is_some_and(|p| mentions(p.label) || mentions(p.description))
}

// the words of `text`, lowercased, with a path's separators counted as breaks
fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|char: char| !char.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

pub fn row(path: &'static str, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let item = niri::item(path).expect("the layout's niri rows are the page's options");
    let shown = settings.niri.shown(item);
    let enabled = shown.editable && !shown.busy;

    let control = match &item.control {
        Control::Flag | Control::Drawn { .. } => flag(item, &shown, enabled, settings, roles),
        Control::Number(spec) => number(item, spec, &shown, enabled, settings, roles),
        Control::Choice { options, .. } => {
            let chosen = match &shown.current {
                Current::Text(text) => text.as_str(),
                _ => "",
            };
            let choose = move |option: &'static str| {
                niri::change(path, vec![(path, Some(niri::quoted(option)))]);
            };

            segmented(
                format!("choice niri {path}"),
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

pub fn rule_row(id: &'static str, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let preset = crate::niri_config::preset(id).expect("the layout's rule rows are presets");
    let status = settings
        .niri
        .rule_status(id)
        .cloned()
        .unwrap_or(crate::niri_config::RuleStatus::Missing);

    let busy = settings.niri.is_busy(id);
    let on = matches!(
        status,
        crate::niri_config::RuleStatus::Active | crate::niri_config::RuleStatus::Included(_)
    );
    let is_included = matches!(status, crate::niri_config::RuleStatus::Included(_));
    let enabled = settings.niri.editable() && !busy && !is_included;

    let switch_id = format!("switch niri rule {id}");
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
                    niri::remove_rule(id);
                } else {
                    niri::apply_rule(id);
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

    let detail = match &status {
        crate::niri_config::RuleStatus::Included(path) => {
            Some(format!("Set by {}, an include", path.display()))
        }
        _ => None,
    };

    let label = Label {
        node: id,
        hover_id: format!("row niri rule {id}"),
        title: preset.label.to_owned(),
        help: preset.description.to_owned(),
        marks,
        detail,
        keys: settings
            .inspect
            .then(|| vec![String::from("layer-rule  (niri config.kdl)")]),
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

    // a change is kept in the page until Save, so the row itself says it is not in the file yet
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
    } else if shown.default && settings.niri.loaded && shown.owner.is_none() {
        marks.push(Box::new(
            Text::new("default")
                .size(theme::text::LABEL_SMALL)
                .color(roles.graphite)
                .weight(theme::text::MEDIUM),
        ));
    }

    if shown.set && shown.editable && !shown.busy {
        marks.push(link(
            format!("reset niri {path}"),
            "reset",
            "Reset",
            settings,
            roles,
            move || {
                niri::change(path, niri::reset_changes(item));
            },
        ));
    }

    let detail = shown.owner.clone().or_else(|| match &shown.current {
        Current::Foreign(raw) => Some(format!(
            "The file has {raw}, which this control cannot show; setting it replaces that"
        )),
        _ => None,
    });
    let keys = settings.inspect.then(|| {
        item.paths()
            .iter()
            .map(|path| format!("{path}  (niri config.kdl)"))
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

// a switch for a flag, or for a ring, border or shadow
fn flag(
    item: &'static Item,
    shown: &Shown,
    enabled: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let path = item.path;
    let on = matches!(shown.current, Current::Flag(true));
    let switch_id = format!("switch niri {path}");
    let hovered = settings.is_hovered(&switch_id);
    let track = switch_track(on, hovered, roles);

    if !enabled {
        return Box::new(track.opacity(theme::DISABLED));
    }

    pressed(
        track,
        switch_id,
        move || match item.control {
            Control::Drawn { .. } => niri::change(path, niri::drawn_changes(item, !on)),
            _ => niri::change(path, vec![(path, (!on).then(|| String::from("true")))]),
        },
        TARGET / 2.0,
        roles,
    )
}

// a value that cannot be changed now, as text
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
        niri::input(item),
        example,
        roles,
        move |text| {
            let text = text.trim();
            let value = (!text.is_empty()).then(|| niri::quoted(text));

            niri::change(path, vec![(path, value)]);
        },
    ))
}

// a number: `-`, the number to type over and its unit, `+`, in one outlined capsule; Up and Down step it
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
                    format!("{} {unit}", niri::format_number(*value, decimals))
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

            niri::change(
                path,
                vec![(path, Some(niri::format_number(value, decimals)))],
            );
        }
    };
    let base = value.unwrap_or(least);
    let id = niri::input(item);

    let unit = Text::new(unit)
        .size(theme::text::LABEL)
        .color(roles.graphite)
        .weight(theme::text::MEDIUM);
    let middle = NUMBER + 4.0 + fixed(Widget::width(&unit)) + 2.0 * 8.0;
    let inside = FIELD - 2.0;

    let side = |node: &'static str, sign: &str, value: f64| {
        let side_id = format!("niri stepper {id} {node}");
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
                // Up raises the number, as the arrows of a number field do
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
                                            niri::change(path, vec![(path, None)]);
                                        } else if let Some(value) = text
                                            .parse::<f64>()
                                            .ok()
                                            .filter(|value| value.is_finite())
                                        {
                                            to(value)();
                                        } else {
                                            Settings::write().niri.refuse(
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

// The chords the config itself writes: what each does, and a field that stages a rename of it for
// Save. The rows come from the file, not from the layout's static list, so the ids they need are
// interned. A bind an include owns, and a `/-` one, are not in the list: the engine refuses those.
pub fn bindings(settings: &Settings, roles: &Palette) -> Column {
    let niri = &settings.niri;
    let mut items: Vec<Box<dyn Widget>> = vec![
        Box::new(section_heading("Key bindings", roles)),
        Box::new(wrapped(
            Text::new(
                "The chords niri's own config binds. A new chord in a row and Enter stages a \
                 rename; Save writes every staged one, changing only the chord, never the action, \
                 its options or the comments around it",
            )
            .size(theme::text::LABEL)
            .color(roles.graphite)
            .weight(theme::text::MEDIUM),
            content(),
        )),
    ];

    let active: Vec<&str> = niri.bindings().iter().map(|b| b.chord.as_str()).collect();
    sync_active_binds(&active);

    if niri.bindings().is_empty() {
        let said = if niri.loaded {
            "niri's own config binds no keys; a bind in an included file is not renamed here"
        } else {
            "Reading niri's config\u{2026}"
        };

        items.push(Box::new(ruled(
            vec![readonly(said.to_owned(), roles)],
            roles,
        )));
    } else {
        let mut card: Vec<Box<dyn Widget>> = Vec::new();
        for bind in niri.bindings() {
            card.push(bind_row(bind, settings, roles));
        }
        items.push(Box::new(ruled(card, roles)));
    }

    Column::new(items).width(content()).gap(HEADING)
}

// one bind: its chord and what it does, and the field that stages a new chord
fn bind_row(
    bind: &crate::niri_config::Binding,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    const WIDE: f32 = 240.0;

    let chord = bind.chord.clone();
    let pending = settings.niri.rebind_pending(&bind.chord).map(str::to_owned);
    let mut marks: Vec<Box<dyn Widget>> = Vec::new();

    if pending.is_some() {
        marks.push(Box::new(
            Text::new("Not saved")
                .size(theme::text::LABEL_SMALL)
                .color(roles.link)
                .weight(theme::text::SEMIBOLD),
        ));
    }

    let slot = bind_slot(&chord);

    let control: Box<dyn Widget> = if settings.niri.editable() {
        let id = rebind_slot_id(slot);
        let old = chord.clone();

        show_staged(slot, id, pending.as_deref());

        Box::new(
            Column::new(children![
                rebind_field(
                    &chord,
                    id,
                    WIDE,
                    "New chord, like Mod+B",
                    roles,
                    move |text| {
                        niri::rebind(old.clone(), text);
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
        hover_id: format!("niri bind {chord}"),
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
    "niri-rebind-",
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
    "niri-bind-",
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
const REBIND_OVERFLOW: &str = "niri-rebind-overflow";
const BIND_OVERFLOW: &str = "niri-bind-overflow";

#[derive(Default)]
struct BindSlots {
    by_chord: HashMap<String, usize>,
    // what each rebind field was last given: a staged chord is set once, so a chord typed by hand
    // is not undone by the next draw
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

// a staged chord is the field's value, not only its placeholder
fn show_staged(slot: Option<usize>, id: &'static str, pending: Option<&str>) {
    let Some(slot) = slot else {
        TextInput::set_text(id, pending.unwrap_or(""));
        return;
    };
    BIND_SLOT_STATE.with_borrow_mut(|state| {
        let wanted = pending.map(str::to_owned);
        if state.fields.get(&slot) != Some(&wanted) {
            TextInput::set_text(id, wanted.as_deref().unwrap_or(""));
            state.fields.insert(slot, wanted);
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
    let token = ring::register(Stop::new(format!("field niri rebind {chord}")).input(id));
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
        let first = bind_slot("Mod+K").unwrap();
        let second = bind_slot("Mod+S").unwrap();
        assert_ne!(first, second);
        let first_id = rebind_slot_id(Some(first));
        show_staged(Some(first), first_id, Some("Mod+B"));
        assert_eq!(TextInput::text(first_id), "Mod+B");

        sync_active_binds(&["Mod+S"]);
        assert!(TextInput::text(first_id).is_empty());
        assert_eq!(bind_slot("Mod+T"), Some(first));
        sync_active_binds(&[]);
    }

    #[test]
    fn a_query_is_matched_from_the_start_of_a_word_and_not_inside_one() {
        // "aps" is inside a word of the row, so it finds nothing
        assert!(!mentions("layout.gaps", "aps"));
        assert!(mentions("layout.gaps", "gap"));
        assert!(mentions("layout.gaps", "gaps"));
    }

    #[test]
    fn a_letter_or_two_finds_the_words_it_starts_and_not_every_row() {
        // the page's own name would otherwise carry every row
        assert!(!mentions("layout.gaps", "ni"));
        assert!(!mentions("layout.gaps", "iri"));
        assert!(mentions("layout.gaps", "niri"));
    }

    #[test]
    fn a_path_is_matched_by_its_words() {
        assert!(mentions("layout.border.width", "border"));
        assert!(mentions("layout.border.width", "width"));
        assert!(!mentions("layout.border.width", "der"));
    }
}
