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

thread_local! {
    static RESIZE: std::cell::Cell<Option<(config::Largest, config::Largest)>> = const { std::cell::Cell::new(None) };
}

fn resized(start: config::Largest, dx: f32, dy: f32, scale: f32) -> config::Largest {
    let pixels = |original: u32, delta: f32, range: config::Range| {
        ((original as f32 + delta / scale).round() as u32).clamp(range.least, range.most)
    };
    config::Largest {
        width: pixels(start.width, dx, config::Largest::WIDTH),
        height: pixels(start.height, dy, config::Largest::HEIGHT),
    }
}

fn finish_resize(current: config::Largest, released: bool) -> Vec<(Vec<String>, Option<Value>)> {
    match RESIZE.take() {
        Some((start, end)) if released && start == current => size_changes(start, end),
        _ => Vec::new(),
    }
}

fn designer(
    size: config::Largest,
    appearance: &config::Appearance,
    roles: &Palette,
) -> Box<dyn Widget> {
    const PAD: f32 = 16.0;
    let scale = ((content() - 2.0 * PAD) / config::Largest::WIDTH.most as f32).min(0.32);
    let width = config::Largest::WIDTH.most as f32 * scale + 2.0 * PAD;
    let height = config::Largest::HEIGHT.most as f32 * scale + 2.0 * PAD;
    let shape = size.shape();
    let w = shape.width * scale;
    let h = shape.height * scale;
    let radius = theme::corner(appearance, appearance.finish, shape.radius);
    let label = format!("{} × {} px", size.width, size.height);
    let body = Rectangle::new()
        .width(w)
        .height(h)
        .radius(radius * scale)
        .fill(roles.ink)
        .translate(PAD, PAD)
        .align_child(Center, Center)
        .child(
            Text::new(label.clone())
                .size(theme::text::LABEL)
                .color(roles.paper),
        );
    let handle = Rectangle::new()
        .width(18.0)
        .height(18.0)
        .radius(9.0)
        .fill(roles.cobalt)
        .translate(PAD + w - 9.0, PAD + h - 9.0)
        .identity("island list designer")
        .cursor(Cursor::Grab)
        .semantics(|| Semantics::new(Role::Item, "Resize list").content(label.clone()))
        // Click-drag needs a click target and reports displacement from the original press.
        .on_click(|_| {})
        .on_click_drag(
            move || RESIZE.set(Some((size, size))),
            move |dx, dy| {
                RESIZE.set(Some((size, resized(size, dx, dy, scale))));
                kanade_runtime::request_frame();
            },
            |released| {
                let changes = finish_resize(Settings::read().read.largest, released);
                if !changes.is_empty() {
                    change_all(changes);
                }
                kanade_runtime::request_frame();
                true
            },
        );
    let canvas = Rectangle::new()
        .width(width)
        .height(height)
        .fill(roles.inset)
        .child(
            Stack::new(children![body, handle])
                .width(width)
                .height(height),
        );
    Box::new(
        Rectangle::new()
            .width(content())
            .height(height)
            .align_child(Center, Center)
            .child(canvas),
    )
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
    let saved = settings.read.largest;
    let size = RESIZE
        .get()
        .filter(|(start, _)| *start == saved)
        .map_or(saved, |(_, end)| end);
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
    rows.push(readonly(
        "Drag the lower-right corner, or enter exact dimensions under Size.".into(),
        roles,
    ));
    rows.push(designer(size, appearance, roles));
    let radius = config::setting("appearance.radius").unwrap();
    if !settings.searching()
        && let Kind::Pixels(range, _) = &radius.kind
    {
        rows.push(Box::new(flow(
            vec![
                readonly("Shared corner radius · 0 follows style".into(), roles),
                stepper(
                    radius,
                    appearance.radius.into(),
                    Steps {
                        least: range.least.into(),
                        most: range.most.into(),
                        step: 1,
                        unit: "px",
                        expected: "whole pixels",
                    },
                    settings,
                    roles,
                ),
            ],
            content(),
            8.0,
        )));
    }
    rows.push(cards(
        "island list size".into(),
        &SIZES,
        selected,
        settings,
        roles,
        |name| {
            let shape = preset(name).shape();
            let radius = theme::corner(appearance, appearance.finish, shape.radius);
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
            let changes = size_changes(saved, preset(name));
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
fn handle_taps_preserve_wide_size_and_drag_uses_only_displacement() {
    let wide = preset("wide");
    RESIZE.set(Some((wide, wide)));
    assert!(finish_resize(wide, true).is_empty());
    assert_eq!(resized(wide, 0.0, 0.0, 0.32), wide);
    let next = resized(wide, -8.0, 0.0, 0.25);
    assert_eq!(next.width, 688);
    assert_eq!(next.height, wide.height);
}

#[test]
fn resizing_clamps_and_commits_once_unless_cancelled_or_stale() {
    let start = preset("standard");
    assert_eq!(resized(start, -50.0, -100.0, 0.25), preset("compact"));
    let end = resized(start, 999.0, 10.0, 0.25);
    assert_eq!(end.width, config::Largest::WIDTH.most);
    assert_eq!(end.height, 440);
    RESIZE.set(Some((start, end)));
    assert!(finish_resize(start, false).is_empty());
    RESIZE.set(Some((start, end)));
    assert!(finish_resize(preset("wide"), true).is_empty());
    RESIZE.set(Some((start, end)));
    assert_eq!(finish_resize(start, true), size_changes(start, end));
    assert!(finish_resize(start, true).is_empty());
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
