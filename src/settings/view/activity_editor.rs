use super::*;

const KEY: &str = "island.priorities";
const HEIGHT: f32 = ENTRY;
const MODES: Choices = Choices::named(&["automatic", "custom"]);

const COLLAPSED: Choices = Choices::labeled(
    &["auto", "compact", "expand"],
    &[
        ("auto", "Allow satellites"),
        ("compact", "One activity"),
        ("expand", "Expand"),
    ],
);
const EXPANSION: Choices = Choices::labeled(
    &["expanded", "media", "timers"],
    &[
        ("expanded", "All persistent"),
        ("media", "Media only"),
        ("timers", "Timers only"),
    ],
);
const CONTENT: Choices = Choices::named(config::ISLAND_ACTIVITIES);

const SIZES: Choices = Choices::named(&["compact", "standard", "wide"]);

fn preset(name: &str) -> config::Largest {
    match name {
        "compact" => config::Largest {
            width: config::Largest::WIDTH.least,
            height: config::Largest::HEIGHT.least,
        },
        "standard" => config::Largest::default(),
        "wide" => config::Largest {
            width: 720,
            height: 440,
        },
        _ => unreachable!("unknown list size"),
    }
}

fn size_changes(from: config::Largest, to: config::Largest) -> Vec<(Vec<String>, Option<Value>)> {
    [
        ("island.width", from.width, to.width),
        ("island.height", from.height, to.height),
    ]
    .into_iter()
    .filter(|(_, old, new)| old != new)
    .map(|(key, _, new)| (path(key, None), Some(Value::Integer(new.into()))))
    .collect()
}

fn layout_choice(choice: &'static str, current: &'static str) -> &'static str {
    match choice {
        "expand" if EXPANSION.names.contains(&current) => current,
        "expand" => "expanded",
        other => other,
    }
}

pub(super) fn layout(
    id: String,
    chosen: &'static str,
    settings: &Settings,
    roles: &Palette,
    choose: impl Fn(&'static str) + Clone + 'static,
) -> Box<dyn Widget> {
    let expanded = EXPANSION.names.contains(&chosen);
    let select = choose.clone();
    let mut rows = vec![
        readonly("Collapsed layout".into(), roles),
        segmented(
            id,
            &COLLAPSED,
            if expanded { "expand" } else { chosen },
            settings,
            roles,
            true,
            move |choice| select(layout_choice(choice, chosen)),
        ),
    ];
    if expanded {
        rows.push(readonly("Expand when this activity leads".into(), roles));
        rows.push(cards(
            "island expansion".into(),
            &EXPANSION,
            chosen,
            settings,
            roles,
            |option| preview(option, roles),
            choose,
        ));
    } else {
        rows.push(preview(chosen, roles));
    }
    let size = settings.read.largest;
    let selected = SIZES
        .names
        .iter()
        .copied()
        .find(|name| preset(name) == size)
        .unwrap_or("custom");
    rows.push(readonly(
        format!(
            "List size limit · {} × {} px ({})",
            size.width,
            size.height,
            humanized(selected)
        ),
        roles,
    ));
    let appearance = &settings.read.appearance;
    rows.push(cards(
        "island list size".into(),
        &SIZES,
        selected,
        settings,
        roles,
        |name| {
            let shape = preset(name).shape();
            let radius = appearance.shape.radius(appearance.finish, shape.radius);
            Box::new(
                Rectangle::new()
                    .width(84.0)
                    .height(54.0)
                    .align_child(Center, Center)
                    .child(
                        Rectangle::new()
                            .width(shape.width / 9.0)
                            .height(shape.height / 9.0)
                            .radius(radius / 9.0)
                            .fill(roles.ink),
                    ),
            )
        },
        move |name| {
            let changes = size_changes(size, preset(name));
            if !changes.is_empty() {
                change_all(changes);
            }
        },
    ));
    Box::new(Column::new(rows).width(content()).gap(scaled(6.0)))
}

fn preview(mode: &str, roles: &Palette) -> Box<dyn Widget> {
    let expanded = matches!(mode, "media" | "timers" | "expanded");
    let icon = match mode {
        "media" => Icon::Music,
        "timers" => Icon::Stopwatch,
        _ => Icon::Island,
    };
    let line = |w: f32| {
        Rectangle::new()
            .width(w)
            .height(3.0)
            .radius(1.5)
            .fill(roles.paper)
    };
    let mut lines = children![line(34.0)];
    if expanded {
        lines.push(Box::new(line(22.0)));
    }
    let body = Rectangle::new()
        .width(if expanded { 98.0 } else { 74.0 })
        .height(if expanded { 42.0 } else { 24.0 })
        .radius(12.0)
        .fill(roles.ink)
        .align_child(Center, Center)
        .child(
            Row::new(children![
                icon.on(if expanded { 20.0 } else { 14.0 }, roles.paper),
                Column::new(lines).gap(5.0)
            ])
            .align(Center)
            .gap(8.0),
        );
    let mut parts = children![body];
    if mode == "auto" {
        parts.push(Box::new(
            Rectangle::new()
                .width(24.0)
                .height(24.0)
                .radius(12.0)
                .fill(roles.ink)
                .align_child(Center, Center)
                .child(Icon::Music.on(14.0, roles.paper)),
        ));
    }
    Box::new(
        Rectangle::new()
            .width(136.0)
            .height(54.0)
            .align_child(Center, Center)
            .child(Row::new(parts).gap(4.0)),
    )
}

fn order(saved: &[String]) -> Vec<String> {
    let mut names = saved.to_vec();
    for &name in config::ISLAND_ACTIVITIES {
        if !saved.iter().any(|item| item == name) {
            names.push(name.to_owned());
        }
    }
    names
}

fn destination(from: usize, y: f32, len: usize) -> usize {
    (from as f32 + (y / HEIGHT).floor()).clamp(0.0, (len - 1) as f32) as usize
}

fn reordered(mut names: Vec<String>, from: usize, to: usize) -> Vec<String> {
    let moved = names.remove(from);
    names.insert(to, moved);
    names
}

fn save(names: &[String]) {
    change(path(KEY, None), Some(strings(names)));
}

pub(super) fn editor(settings: &Settings, roles: &Palette) -> Column {
    let saved = &settings.read.island_priorities;
    let names = order(saved);
    let custom = names.clone();
    let mut rows = vec![segmented(
        format!("field settings {KEY}"),
        &MODES,
        if saved.is_empty() {
            "automatic"
        } else {
            "custom"
        },
        settings,
        roles,
        true,
        move |mode| save(if mode == "automatic" { &[] } else { &custom }),
    )];
    let priorities = names.clone();
    rows.push(readonly("Preferred content when available".into(), roles));
    rows.push(segmented(
        "island preferred content".into(),
        &CONTENT,
        saved.first().map_or("", String::as_str),
        settings,
        roles,
        true,
        move |name| {
            if let Some(from) = priorities.iter().position(|item| item == name) {
                save(&reordered(priorities.clone(), from, 0));
            }
        },
    ));
    for (index, name) in names.iter().enumerate() {
        let len = names.len();
        let (held, target) = settings
            .activity_drag
            .map_or((false, false), |(from, to)| (from == index, to == index));
        let label = format!("{}. {}", index + 1, humanized(name));
        let handle = Rectangle::new()
            .width(content() - 140.0)
            .height(HEIGHT)
            .identity((KEY, name))
            .fill(if target { roles.inset } else { roles.paper })
            .cursor(if held { Cursor::Grabbing } else { Cursor::Grab })
            .semantics(|| Semantics::new(Role::Item, "activity priority").content(&label))
            .on_drag(move |point| {
                Settings::write().activity_drag = Some((index, destination(index, point.y, len)));
            })
            .on_drag_end(move |released| {
                let mut settings = Settings::write();
                let drag = settings.activity_drag.take();
                if released
                    && let Some((from, to)) = drag
                    && from == index
                    && from != to
                {
                    let names = order(&settings.read.island_priorities);
                    drop(settings);
                    save(&reordered(names, from, to));
                }
            })
            .align_child(Start, Center)
            .child(
                Text::new(label)
                    .size(theme::text::BODY)
                    .color(if held || target {
                        roles.link
                    } else {
                        roles.ink
                    }),
            );
        let mut actions = Vec::new();
        for (title, to) in [
            ("Up", index.checked_sub(1)),
            ("Down", (index + 1 < len).then_some(index + 1)),
        ] {
            if let Some(to) = to {
                let next = reordered(names.clone(), index, to);
                actions.push(text_button(
                    format!("{title} {KEY} {name}"),
                    title,
                    title,
                    settings,
                    roles,
                    move || save(&next),
                ));
            }
        }
        rows.push(Box::new(
            Row::new(children![handle, Row::new(actions).gap(6.0)])
                .width(content())
                .align(Center)
                .justify(SpaceBetween),
        ));
    }
    Column::new(rows).width(content())
}

#[test]
fn list_presets_fit_schema_and_only_write_changed_dimensions() {
    use config::Largest;
    let standard = Largest::default();
    assert_eq!(preset("standard"), standard);
    for &name in SIZES.names {
        let size = preset(name);
        assert!((Largest::WIDTH.least..=Largest::WIDTH.most).contains(&size.width));
        assert!((Largest::HEIGHT.least..=Largest::HEIGHT.most).contains(&size.height));
        assert!(size_changes(size, size).is_empty());
    }
    assert_eq!(
        size_changes(standard, preset("compact")),
        vec![(
            path("island.height", None),
            Some(Value::Integer(Largest::HEIGHT.least.into()))
        )]
    );
    assert_eq!(
        size_changes(standard, preset("wide")),
        vec![
            (path("island.width", None), Some(Value::Integer(720))),
            (path("island.height", None), Some(Value::Integer(440))),
        ]
    );
}

#[test]
fn expansion_preserves_specific_choices_and_collapsing_replaces_them() {
    assert_eq!(layout_choice("expand", "compact"), "expanded");
    for &choice in EXPANSION.names {
        assert_eq!(layout_choice("expand", choice), choice);
        assert_eq!(layout_choice("auto", choice), "auto");
        assert_eq!(layout_choice("compact", choice), "compact");
    }
}

#[test]
fn dragging_and_stepping_insert_at_the_same_position() {
    let names = order(&["media".into(), "timer".into()]);
    assert_eq!(names.len(), config::ISLAND_ACTIVITIES.len());
    assert_eq!(destination(0, -5.0, names.len()), 0);
    assert_eq!(destination(1, 999.0, names.len()), names.len() - 1);
    assert_eq!(destination(1, HEIGHT - 1.0, names.len()), 1);
    let moved = reordered(names.clone(), 0, destination(0, HEIGHT * 2.5, names.len()));
    assert_eq!(&moved[..3], ["timer", "recording", "media"]);
    assert_eq!(reordered(moved, 2, 0), names);
}
