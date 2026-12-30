//! Displays tries hardware changes through the compositor and asks to keep them (`settings::outputs`). A press posts to
//! the worker. Appearance changes go directly through Kanade's settings and Undo.

use super::*;

use crate::settings::outputs::{
    self, BoundingBox, CanvasFit, Disconnected, Edit, Monitor, Rect, SCALES, SNAP_THRESHOLD,
    Transform, Vrr, canvas::drop_position,
};

pub use outputs::PAGE;

const CANVAS_HEIGHT: f32 = 184.0;
const CANVAS_PADDING: f32 = 20.0;

// the section: a heading and a card for each monitor, or why there are none
pub fn section(settings: &Settings, roles: &Palette) -> Column {
    let state = &settings.outputs;
    let mut items: Vec<Box<dyn Widget>> = Vec::new();

    if let Some(why) = &state.error {
        items.push(Box::new(notice(why, roles.warning)));
    } else if !state.loaded {
        items.push(plain(
            "Asking the compositor for its outputs\u{2026}",
            roles,
        ));
    } else if state.monitors.is_empty() {
        items.push(plain("The compositor lists no outputs", roles));
    }

    if !state.monitors.is_empty() {
        items.push(canvas_view(settings, roles));
    }

    for monitor in &state.monitors {
        items.push(monitor_view(monitor, settings, roles));
    }

    if !state.disconnected.is_empty() {
        items.push(Box::new(
            Text::new("Disconnected monitors")
                .size(theme::text::TITLE)
                .color(roles.ink)
                .weight(theme::text::SEMIBOLD),
        ));

        for disc in &state.disconnected {
            items.push(disconnected_view(disc, settings, roles));
        }
    }

    Column::new(items).width(content()).gap(SECTIONS)
}

// Revert and Keep, while a change waits for one of them
pub fn actions(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    if settings.outputs.trial.is_none() {
        return Vec::new();
    }

    vec![
        super::pill(
            "revert",
            "Revert",
            false,
            true,
            settings,
            roles,
            outputs::revert,
        ),
        super::pill("keep", "Keep", true, true, settings, roles, outputs::keep),
    ]
}

/// The footer's words while a trial runs or after Keep/Revert.
pub fn status(settings: &Settings, roles: &Palette) -> Option<(String, Color)> {
    if let Some((text, warns)) = settings.outputs.countdown() {
        return Some((text, if warns { roles.warning } else { roles.cobalt }));
    }

    if let Some((text, warns)) = &settings.outputs.notice {
        return Some((
            text.clone(),
            if *warns {
                roles.warning
            } else {
                roles.graphite
            },
        ));
    }

    None
}

fn plain(text: &str, roles: &Palette) -> Box<dyn Widget> {
    Box::new(
        Text::new(text)
            .size(theme::text::BODY)
            .color(roles.graphite)
            .weight(theme::text::MEDIUM),
    )
}

// a value that cannot be changed now, as text
// why a monitor's controls do nothing, if they do not
fn blocker(settings: &Settings, monitor: &Monitor) -> Option<String> {
    let state = &settings.outputs;

    if let Some(why) = &state.blocked {
        return Some(format!("The compositor's config is read-only here: {why}"));
    }

    if let Some(owner) = &monitor.config.owner {
        return Some(format!("{owner}; Kanade does not change it"));
    }

    state
        .trial
        .as_ref()
        .filter(|trial| trial.output != monitor.output.name)
        .map(|trial| format!("Keep or revert the change to {} first", trial.output))
}

fn monitor_view(monitor: &Monitor, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let output = &monitor.output;
    let name = output.name.clone();
    let state = &settings.outputs;
    let trial = state
        .trial
        .as_ref()
        .is_some_and(|trial| trial.output == name);
    let blocked = blocker(settings, monitor);
    let acts = blocked.is_none();
    let on = output.enabled();

    // the only one that is on stays on
    let alone = on
        && state
            .monitors
            .iter()
            .all(|other| other.output.name == name || !other.output.enabled());

    let mut marks: Vec<Box<dyn Widget>> = vec![Box::new(
        Text::new(name.clone())
            .size(theme::text::LABEL)
            .color(roles.graphite)
            .weight(theme::text::MEDIUM),
    )];

    if trial {
        marks.push(Box::new(
            Text::new("Trying")
                .size(theme::text::LABEL_SMALL)
                .color(roles.link)
                .weight(theme::text::SEMIBOLD),
        ));
    }

    let mut others = state
        .monitors
        .iter()
        .filter(|m| m.output.name != name)
        .filter_map(|m| m.output.logical);
    if acts
        && let Some(moving) = output.logical
        && let Some(other) = others.next()
        && others.next().is_none()
    {
        for (left, label, node) in [
            (true, "Move left", "move-left"),
            (false, "Move right", "move-right"),
        ] {
            let (x, y) = moving.rect().beside(other.rect(), left);
            if (x, y) != (moving.x, moving.y) {
                let target = name.clone();
                marks.push(link(
                    format!("{node} output {name}"),
                    node,
                    label,
                    settings,
                    roles,
                    move || outputs::edit(&target, Edit::Position(x, y)),
                ));
            }
        }
    }

    if acts && monitor.config.set && state.trial.is_none() {
        let reset = name.clone();

        marks.push(link(
            format!("reset output {name}"),
            "reset",
            "Reset",
            settings,
            roles,
            move || outputs::reset(&reset),
        ));
    }

    let heading = flow(
        std::iter::once(Box::new(
            Text::new(output.product())
                .size(theme::text::TITLE)
                .color(roles.ink)
                .weight(theme::text::SEMIBOLD),
        ) as Box<dyn Widget>)
        .chain(marks)
        .collect(),
        content(),
        10.0,
    );

    let block = format!(
        "Saved in the output configuration for {}",
        monitor.config.block
    );
    let detail = [blocked.clone(), monitor.config.note.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(". ");
    let mut head = children![heading];

    head.push(Box::new(wrapped(
        Text::new(if detail.is_empty() { block } else { detail })
            .size(theme::text::LABEL_SMALL)
            .color(if blocked.is_some() {
                roles.warning
            } else {
                roles.graphite
            })
            .weight(theme::text::MEDIUM),
        content(),
    )));

    let mut rows: Vec<Box<dyn Widget>> = vec![
        enabled_row(monitor, acts, alone, settings, roles),
        mode_row(monitor, acts && on, settings, roles),
        scale_row(monitor, acts && on, settings, roles),
        transform_row(monitor, acts && on, settings, roles),
    ];
    if output.vrr_supported {
        rows.push(vrr_row(monitor, acts && on, settings, roles));
    }
    rows.push(position_row(monitor, acts && on, settings, roles));
    rows.push(appearance(&name, settings, roles));

    let selected = settings.outputs.selected.as_deref() == Some(&name);
    if selected {
        head.push(Box::new(
            Rectangle::new()
                .width(content())
                .height(2.0)
                .fill(roles.cobalt),
        ));
    }
    Box::new(
        Column::new(vec![
            Box::new(Column::new(head).width(content()).gap(2.0)),
            Box::new(ruled(rows, roles)),
        ])
        .width(content())
        .gap(HEADING),
    )
}

fn appearance_path(name: &str, field: &str) -> Vec<String> {
    vec![
        "output".into(),
        name.into(),
        "appearance".into(),
        field.into(),
    ]
}

fn preview_label(style: &crate::config::Appearance) -> String {
    format!(
        "{} finish, {} tone, {} shape, {} accent",
        style.finish.name(),
        style.tone.name(),
        style.shape.name(),
        style.accent.name()
    )
}

const PROFILE_FIELDS: [&str; 3] = ["finish", "shape", "accent"];

fn profile_edits(
    name: &str,
    style: Option<&crate::config::Appearance>,
) -> Vec<crate::settings::file::Entry> {
    let values = style.map(|a| [a.finish.name(), a.shape.name(), a.accent.name()]);
    PROFILE_FIELDS
        .into_iter()
        .enumerate()
        .map(|(index, field)| {
            (
                appearance_path(name, field),
                values.map(|v| toml::Value::String(v[index].into())),
            )
        })
        .collect()
}

fn profile_actions(
    name: &str,
    style: &crate::config::Appearance,
    settings: &Settings,
    roles: &Palette,
) -> Column {
    use crate::look::Profile;
    // Resolve the built-in profiles once, before any display-specific contrast adjustment.
    static PRESETS: std::sync::LazyLock<[(&str, crate::config::Appearance); 3]> =
        std::sync::LazyLock::new(|| {
            [
                ("Studio", Profile::Studio),
                ("Notebook", Profile::Notebook),
                ("Glass", Profile::Glass),
            ]
            .map(|(title, profile)| {
                let mut config = crate::config::Config::default();
                config.appearance.profile = profile;
                config.refresh_tone(0);
                (title, config.appearance)
            })
        });
    let mut actions = Vec::new();
    for &(title, ref preset) in PRESETS.iter() {
        let mut preview = style.clone();
        preview.finish = if style.high_contrast {
            preset.finish.solid(style.tone)
        } else {
            preset.finish
        };
        preview.shape = preset.shape;
        preview.accent = preset.accent;
        let sample = previews::finish_preview(preview.finish.name(), &preview);
        let label = format!("Apply {title} to {name}: {}", preview_label(&preview));
        let target = name.to_owned();
        actions.push(button(
            Rectangle::new()
                .width(128.0)
                .height(86.0)
                .semantics(move || {
                    Semantics::new(Role::Button, "output-profile").label(label.clone())
                })
                .align_child(Center, Center)
                .child(
                    Column::new(vec![
                        sample,
                        Box::new(
                            Text::new(title)
                                .size(theme::text::LABEL)
                                .color(roles.link)
                                .weight(theme::text::SEMIBOLD),
                        ),
                    ])
                    .align(Center)
                    .gap(4.0),
                ),
            format!("output {name} profile {title}"),
            move || change_all(profile_edits(&target, Some(preset))),
            Some(roles.rule),
            settings,
            roles,
        ));
    }
    if PROFILE_FIELDS
        .iter()
        .any(|field| settings.set_here(&appearance_path(name, field)))
    {
        let target = name.to_owned();
        actions.push(link(
            format!("inherit output {name} profile"),
            "inherit-profile",
            "Inherit profile",
            settings,
            roles,
            move || change_all(profile_edits(&target, None)),
        ));
    }
    flow(actions, content(), 10.0)
}

fn connected(settings: &Settings, target: &crate::niri_config::OutputId) -> bool {
    settings
        .outputs
        .monitor(&target.connector)
        .is_some_and(|m| m.output.id() == *target)
}

fn output_setting(name: &str, key: &str) -> Option<(&'static crate::config::Setting, Vec<String>)> {
    let setting = crate::config::setting(key).ok()?;
    if !setting.tail.per_output {
        return None;
    }
    let mut path = vec!["output".into(), name.into()];
    path.extend(key.split('.').map(String::from));
    Some((setting, path))
}

fn island_sample(name: &str, config: &crate::config::Config, roles: &Palette) -> Box<dyn Widget> {
    use crate::icon::Icon;
    let expansion = transitions::display_expansion(name, config);
    let style = &config.appearance;
    let height = 26.0 + expansion * 18.0;
    let radius = theme::corner(style, style.finish, 14.0).min(height / 2.0);
    let icon = match config.island_layout {
        "media" => Icon::Music,
        "timers" => Icon::Stopwatch,
        _ => Icon::Island,
    };
    let body = Rectangle::new()
        .width(76.0 + 32.0 * expansion)
        .height(height)
        .radius(radius)
        .fill(roles.ink)
        .align_child(Center, Center)
        .child(
            Row::new(children![
                icon.on(16.0 + 4.0 * expansion, roles.paper),
                Rectangle::new()
                    .width(32.0)
                    .height(3.0)
                    .radius(1.5)
                    .fill(roles.paper)
            ])
            .align(Center)
            .gap(8.0),
        );
    let mut parts = children![body];
    if config.island_layout == "auto" {
        parts.push(Box::new(
            Rectangle::new()
                .width(26.0)
                .height(26.0)
                .radius(13.0)
                .fill(roles.ink)
                .align_child(Center, Center)
                .child(Icon::Music.on(14.0, roles.paper)),
        ));
    }
    Box::new(
        Rectangle::new()
            .width(144.0)
            .height(48.0)
            .align_child(Center, Center)
            .child(Row::new(parts).align(Center).gap(5.0)),
    )
}

fn output_switch(
    settings: &Settings,
    path: &[String],
    effective: bool,
) -> (bool, Option<&'static str>) {
    use crate::settings::file::at;
    use toml::Value;

    let on = at(&settings.file, path)
        .and_then(Value::as_bool)
        .or_else(|| at(&settings.config, path).and_then(Value::as_bool))
        .unwrap_or(effective);
    let policy = match (on, effective) {
        (false, true) => Some("Forced on by policy"),
        (true, false) => Some("Forced off by policy"),
        _ => None,
    };
    (on, policy)
}

fn appearance(name: &str, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    use crate::config::Kind;
    use toml::Value;

    let read = settings.read.on(name);
    // Only the running config includes desktop and environment motion policy.
    let runtime = crate::config::on(name);
    let style = &read.appearance;
    let sample = previews::finish_preview(style.finish.name(), style);
    let label = preview_label(style);
    let mut rows = children![flow(
        children![
            Text::new("Kanade appearance")
                .size(theme::text::BODY_LARGE)
                .weight(theme::text::SEMIBOLD)
                .color(roles.ink),
            Rectangle::new()
                .width(sample.width())
                .height(sample.height())
                .semantics(
                    move || Semantics::new(Role::Region, "finish-preview").label(label.clone())
                )
                .child(sample)
        ],
        content(),
        10.0
    )];
    rows.push(Box::new(wrapped(
        Text::new("Apply a finish, corner style and accent to this display")
            .size(theme::text::LABEL_SMALL)
            .color(roles.graphite),
        content(),
    )));
    rows.push(Box::new(profile_actions(name, style, settings, roles)));
    let target = settings.outputs.monitor(name).map(|m| m.output.id());
    for key in [
        "appearance.finish",
        "appearance.tone",
        "appearance.shape",
        "appearance.radius",
        "appearance.accent",
        "appearance.custom_accent",
        "island.layout",
        "appearance.motion",
        "animation.speed",
        "reduced_motion",
    ] {
        let Some((setting, path)) = output_setting(name, key) else {
            continue;
        };
        let saved = settings.set_here(&path);
        let id = format!("output {name} {}", key.replace('.', " "));
        let from_config = settings.set_in_config(&path);
        let target = target.clone();
        let write_path = path.clone();
        let write = move |value| {
            if target
                .as_ref()
                .is_some_and(|target| connected(&Settings::read(), target))
            {
                change(write_path.clone(), value);
            }
        };
        let inherit = write.clone();
        let mut policy = None;
        let control = match &setting.kind {
            Kind::Choice(options, value) => segmented(
                id.clone(),
                options,
                (value.get)(&read),
                settings,
                roles,
                true,
                move |choice| write(Some(Value::String(choice.into()))),
            ),
            Kind::Switch(field) => {
                let (on, forced) = output_switch(settings, &path, (field.get)(&runtime));
                policy = forced;
                switch(id.clone(), on, settings, roles, move || {
                    write(Some(Value::Boolean(!on)))
                })
            }
            Kind::Pixels(range, field) | Kind::Percent(range, field) => {
                let (axis, unit) = if key == "appearance.radius" {
                    ('r', "px")
                } else {
                    ('v', "%")
                };
                let input = outputs::input(name, axis);
                let value = (field.get)(&read);
                let hint = format!("{value} {unit}");
                text_field(input, 96.0, &hint, roles, move |text| {
                    let Some(value) = text
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|value| (range.least..=range.most).contains(value))
                    else {
                        Settings::write().refused = Some(format!(
                            "Not saved: expected a whole number from {} to {}",
                            range.least, range.most
                        ));
                        return;
                    };
                    write(Some(Value::Integer(value.into())));
                    if Settings::read().refused.is_none() {
                        TextInput::set_text(input, "");
                    }
                })
            }
            Kind::Text(_) if saved || read.appearance.accent == crate::look::Accent::Custom => {
                let input = outputs::input(name, 'c');
                let color = read
                    .appearance
                    .custom_accent
                    .as_deref()
                    .unwrap_or("#RRGGBB");
                text_field(input, 116.0, color, roles, move |text| {
                    let color = text.trim();
                    write((!color.is_empty()).then(|| Value::String(color.into())));
                    if Settings::read().refused.is_none() {
                        TextInput::set_text(input, "");
                    }
                })
            }
            _ => continue,
        };
        let mut items = children![
            Rectangle::new()
                .width(110.0)
                .height(30.0)
                .align_child(Start, Center)
                .child(
                    Text::new(setting.label)
                        .size(theme::text::LABEL)
                        .weight(theme::text::SEMIBOLD)
                        .color(roles.ink)
                )
        ];
        items.push(control);
        if let Some(label) = policy {
            items.push(readonly(label.into(), roles));
        }
        if saved {
            items.push(link(
                format!("inherit {id}"),
                "inherit",
                "Inherit",
                settings,
                roles,
                move || inherit(None),
            ));
        } else {
            let origin = if from_config {
                "From config"
            } else {
                "Inherited"
            };
            items.push(Box::new(
                Text::new(origin)
                    .size(theme::text::LABEL_SMALL)
                    .color(roles.graphite),
            ));
        }
        rows.push(Box::new(flow(items, content(), 10.0)));
        if key == "island.layout" {
            let motion = if runtime.island.motion == crate::island::motion::Mode::Reduced {
                "Reduced motion".to_string()
            } else {
                format!("Animation speed · {}%", runtime.animation_speed)
            };
            rows.push(Box::new(flow(
                vec![
                    island_sample(name, &runtime, roles),
                    readonly(motion, roles),
                ],
                content(),
                10.0,
            )));
        }
    }
    Box::new(Column::new(rows).width(content()).gap(8.0))
}

fn row_label(
    monitor_name: &str,
    node: &'static str,
    title: &str,
    help: &str,
    off: Option<String>,
) -> Label {
    let suffix = node.strip_prefix("output-").unwrap_or(node);
    Label {
        node,
        hover_id: format!("{monitor_name}-{suffix}"),
        title: title.to_owned(),
        help: help.to_owned(),
        marks: Vec::new(),
        detail: None,
        keys: None,
        value: None,
        off,
        hint: None,
        direct_nav: None,
    }
}

fn enabled_row(
    monitor: &Monitor,
    acts: bool,
    alone: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let output = &monitor.output;
    let name = output.name.clone();
    let on = output.enabled();
    let switch_id = format!("switch output {name} enabled");
    let hovered = settings.is_hovered(&switch_id);
    let track = switch_track(on, hovered, roles);
    let control: Box<dyn Widget> = if !acts || alone {
        Box::new(track.opacity(theme::DISABLED))
    } else {
        pressed(
            track,
            switch_id,
            move || outputs::edit(&name, Edit::Enabled(!on)),
            TARGET / 2.0,
            roles,
        )
    };

    labeled(
        row_label(
            &output.name,
            "output-enabled",
            "Enabled",
            "Turns the monitor on or off. The last one that is on cannot be turned off",
            (alone && acts).then(|| String::from("It is the only monitor that is on")),
        ),
        control,
        true,
        settings,
        roles,
    )
}

fn mode_row(
    monitor: &Monitor,
    acts: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let output = &monitor.output;
    let name = output.name.clone();
    let open = settings.outputs.mode_open.as_deref() == Some(name.as_str());
    let current = output.current_mode();
    let shown = current.map_or_else(
        || {
            String::from(if output.enabled() {
                "Custom mode"
            } else {
                "Off"
            })
        },
        |mode| mode.label(),
    );
    let help = "The resolution and refresh rate, from what the monitor reports";

    if !acts {
        return labeled(
            row_label(&output.name, "output-mode", "Mode", help, None),
            readonly(shown, roles),
            true,
            settings,
            roles,
        );
    }

    let toggle = {
        let name = name.clone();

        move || {
            let mut settings = Settings::write();

            settings.outputs.mode_open = if open { None } else { Some(name.clone()) };
        }
    };
    let text = Text::new(format!(
        "{shown}  {}",
        if open { "\u{25b4}" } else { "\u{25be}" }
    ))
    .size(theme::text::LABEL)
    .color(roles.ink)
    .weight(theme::text::SEMIBOLD);
    let width = fixed(Widget::width(&text)) + 2.0 * 12.0;
    let chooser = button(
        Rectangle::new()
            .width(width)
            .height(FIELD)
            .fill(roles.paper)
            .semantics(|| Semantics::new(Role::Button, "mode"))
            .align_child(Center, Center)
            .child(text),
        format!("output {name} mode"),
        toggle,
        Some(roles.graphite),
        settings,
        roles,
    );

    if !open {
        return labeled(
            row_label(&output.name, "output-mode", "Mode", help, None),
            chooser,
            true,
            settings,
            roles,
        );
    }

    let mut lines: Vec<Box<dyn Widget>> = vec![chooser];

    for mode in &output.modes {
        let here = current.is_some_and(|current| current.text() == mode.text());
        let mode = *mode;
        let pick = {
            let name = name.clone();

            move || {
                Settings::write().outputs.mode_open = None;
                outputs::edit(&name, Edit::Mode(mode));
            }
        };
        let mut words = children![
            Text::new(mode.label())
                .size(theme::text::LABEL)
                .color(roles.ink)
                .weight(if here {
                    theme::text::SEMIBOLD
                } else {
                    theme::text::MEDIUM
                }),
        ];
        for (mark, shown) in [(here, "current"), (mode.preferred, "preferred")] {
            if mark {
                words.push(Box::new(
                    Text::new(shown)
                        .size(theme::text::LABEL_SMALL)
                        .color(roles.graphite)
                        .weight(theme::text::MEDIUM),
                ));
            }
        }

        let line = Rectangle::new()
            .width(content())
            .height(32.0)
            .padding(sides(12.0))
            .semantics(|| Semantics::new(Role::Item, "mode").content(mode.text()))
            .align_child(Start, Center)
            .child(Row::new(words).gap(10.0).align(Center));
        let mode_id = format!("output {name} mode {}", mode.text());
        let hovered = settings.is_hovered(&mode_id);
        let line = if here {
            if hovered {
                line.fill(roles.paper)
            } else {
                line.fill(roles.inset).border(2.0, roles.cobalt)
            }
        } else if hovered {
            line.fill(roles.inset)
        } else {
            line.fill(roles.paper)
        };

        lines.push(button_styled(
            line, mode_id, pick, None, false, settings, roles,
        ));
    }

    labeled(
        row_label(&output.name, "output-mode", "Mode", help, None),
        Box::new(Column::new(lines).width(content()).gap(4.0)),
        false,
        settings,
        roles,
    )
}

fn scale_step(scale: f64, direction: f64) -> Option<f64> {
    let (least, most, step) = SCALES;
    let can_step = if direction < 0.0 {
        scale > least + 1e-6
    } else {
        scale < most - 1e-6
    };
    can_step.then(|| (((scale / step).round() + direction) * step).clamp(least, most))
}

fn scale_row(
    monitor: &Monitor,
    acts: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let output = &monitor.output;
    let name = output.name.clone();
    let scale = output.logical.map_or(1.0, |logical| logical.scale);
    let help = "Makes everything larger: 2 is twice the size. the compositor rounds it to a scale the screen can show";

    let control: Box<dyn Widget> = if acts {
        // the next multiple of the step, clamped to `SCALES`
        let by = |direction: f64| {
            scale_step(scale, direction).map(|to| {
                let name = name.clone();
                move || outputs::edit(&name, Edit::Scale(to))
            })
        };
        let submit = {
            let name = name.clone();

            move |text: String| match text.trim().parse::<f64>() {
                Ok(scale) if scale.is_finite() => outputs::edit(&name, Edit::Scale(scale)),
                _ => {
                    Settings::write().outputs.notice =
                        Some((String::from("Scale: expected a number, as 1.25"), true));
                }
            }
        };

        capsule(
            outputs::input(&name, 's'),
            format!("output {name} scale"),
            by(-1.0),
            by(1.0),
            submit,
            settings,
            roles,
        )
    } else {
        readonly(format!("{}\u{d7}", niri::format_number(scale, 4)), roles)
    };

    labeled(
        row_label(&output.name, "output-scale", "Scale", help, None),
        control,
        true,
        settings,
        roles,
    )
}

fn transform_row(
    monitor: &Monitor,
    acts: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let output = &monitor.output;
    let name = output.name.clone();
    let current = output
        .logical
        .map_or(Transform::Normal, |logical| logical.transform);
    let help = "Turns or flips the picture, counter-clockwise";

    if !acts {
        return labeled(
            row_label(&output.name, "output-transform", "Transform", help, None),
            readonly(current.label().to_owned(), roles),
            true,
            settings,
            roles,
        );
    }

    let rows: Vec<Box<dyn Widget>> = Transform::ALL
        .chunks(4)
        .enumerate()
        .map(|(at, group)| {
            let group = group.to_vec();
            let chosen = group.iter().position(|&transform| transform == current);
            let name = name.clone();

            chips(
                format!("output {name} transform {at}"),
                group.iter().map(|t| t.label().to_owned()).collect(),
                chosen,
                move |index| outputs::edit(&name, Edit::Transform(group[index])),
                settings,
                roles,
            )
        })
        .collect();

    labeled(
        row_label(&output.name, "output-transform", "Transform", help, None),
        Box::new(Column::new(rows).gap(6.0)),
        true,
        settings,
        roles,
    )
}

fn vrr_row(monitor: &Monitor, acts: bool, settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let output = &monitor.output;
    let name = output.name.clone();
    let hint = monitor.config.vrr;
    let current = Vrr::of(output.vrr_enabled, hint);
    let help = "Follows the frame rate of what is drawn. On demand turns it on only while a window that asks for it is shown";

    let control: Box<dyn Widget> = if acts {
        chips(
            format!("output {name} vrr"),
            Vrr::ALL.iter().map(|vrr| vrr.label().to_owned()).collect(),
            Vrr::ALL.iter().position(|&vrr| vrr == current),
            move |index| outputs::edit(&name, Edit::Vrr(Vrr::ALL[index])),
            settings,
            roles,
        )
    } else {
        readonly(current.label().to_owned(), roles)
    };

    labeled(
        row_label(
            &output.name,
            "output-vrr",
            "Variable refresh rate",
            help,
            None,
        ),
        control,
        true,
        settings,
        roles,
    )
}

fn position_row(
    monitor: &Monitor,
    acts: bool,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let output = &monitor.output;
    let name = output.name.clone();
    let help = "Where the monitor sits among the others, in logical pixels from the top left. Both are set together";

    let control: Box<dyn Widget> = if acts {
        let apply = {
            let name = name.clone();

            move || match outputs::typed_position(&name) {
                Ok((x, y)) => outputs::edit(&name, Edit::Position(x, y)),
                Err(why) => Settings::write().outputs.notice = Some((why, true)),
            }
        };
        let field = |axis: char| {
            let id = outputs::input(&name, axis);
            let apply = apply.clone();

            Row::new(children![
                Text::new(axis.to_ascii_uppercase().to_string())
                    .size(theme::text::LABEL)
                    .color(roles.graphite)
                    .weight(theme::text::SEMIBOLD),
                position_field(id, roles, apply),
            ])
            .gap(6.0)
            .align(Center)
        };

        Box::new(
            Row::new(children![
                field('x'),
                field('y'),
                link(
                    format!("apply output {name} position"),
                    "apply",
                    "Apply",
                    settings,
                    roles,
                    apply.clone()
                ),
            ])
            .gap(12.0)
            .align(Center),
        )
    } else {
        let (x, y) = output
            .logical
            .map_or((0, 0), |logical| (logical.x, logical.y));

        readonly(format!("{x}, {y}"), roles)
    };

    labeled(
        row_label(&output.name, "output-position", "Position", help, None),
        control,
        true,
        settings,
        roles,
    )
}

// a whole number, kept as typed for Apply; Enter applies
fn position_field(
    id: &'static str,
    roles: &Palette,
    apply: impl Fn() + Clone + 'static,
) -> Box<dyn Widget> {
    let token = ring::register(Stop::new(format!("field {id}")).input(id));

    outlined(
        Rectangle::new()
            .width(84.0)
            .height(FIELD)
            .fill(roles.paper)
            .padding(sides(10.0))
            .align_child(Start, Center)
            .child(
                TextInput::new(id)
                    .width(Parent)
                    .size(theme::text::LABEL)
                    .color(roles.ink)
                    .on_change(move |text| outputs::typed(id, text))
                    .on_submit(move |text| {
                        outputs::typed(id, text);
                        apply();
                    }),
            ),
        token,
        Some(roles.graphite),
        roles,
    )
}

// options side by side in a trough, the chosen one filled; one stop, Left and Right choose
fn chips(
    id: String,
    labels: Vec<String>,
    chosen: Option<usize>,
    pick: impl Fn(usize) + Clone + 'static,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    const HEIGHT: f32 = 30.0;

    let count = labels.len();
    let segments: Vec<Box<dyn Widget>> = labels
        .into_iter()
        .enumerate()
        .map(|(index, label)| {
            let here = chosen == Some(index);
            let seg_id = format!("{id} {index}");
            let hovered = settings.is_hovered(&seg_id);
            let hover_seg = seg_id.clone();
            let text = Text::new(label.clone())
                .size(theme::text::LABEL)
                .color(if here { roles.paper } else { roles.ink })
                .weight(theme::text::SEMIBOLD);
            let width = fixed(Widget::width(&text)) + 24.0;
            let pick = pick.clone();
            let segment = Rectangle::new()
                .width(width)
                .height(HEIGHT)
                .semantics(move || {
                    Semantics::new(Role::Tab, "option")
                        .label(label)
                        .selected(here)
                })
                .align_child(Center, Center);
            let segment = segment
                .cursor(Cursor::Pointer)
                .on_hover(move |inside| hover(hover_seg.clone(), inside))
                .on_click(left(move || pick(index)))
                .child(text);

            Box::new(if here {
                if hovered {
                    segment.fill(hover_primary(roles))
                } else {
                    segment.fill(roles.cobalt)
                }
            } else if hovered {
                segment.fill(hover_wash(roles))
            } else {
                segment
            }) as Box<dyn Widget>
        })
        .collect();

    let trough = option_group(segments, roles);
    let at = chosen.unwrap_or(0);
    let token = ring::register(Stop::new(id).step(move |direction| {
        let next = (at as i32 + direction).clamp(0, count as i32 - 1);

        pick(next as usize);
    }));

    halo(trough, token, 0.0, roles)
}

// `-`, a number to type over, `+`, in one outlined capsule; Up and Down step it
fn capsule<L, M>(
    input: &'static str,
    id: String,
    less: Option<L>,
    more: Option<M>,
    submit: impl Fn(String) + 'static,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget>
where
    L: Fn() + Clone + 'static,
    M: Fn() + Clone + 'static,
{
    const SIDE: f32 = 30.0;
    const NUMBER: f32 = 64.0;

    let middle = NUMBER + 2.0 * 8.0;
    let inside = FIELD - 2.0;
    let side = |node: &'static str, sign: &str, press: Option<Box<dyn Fn()>>| -> Box<dyn Widget> {
        let base = Rectangle::new()
            .width(SIDE)
            .height(inside)
            .semantics(|| Semantics::new(Role::Button, node).disabled(press.is_none()))
            .align_child(Center, Center);
        let label = Text::new(sign)
            .size(theme::text::BODY)
            .color(roles.ink)
            .weight(theme::text::SEMIBOLD);
        let Some(press) = press else {
            return Box::new(base.child(label).opacity(theme::DISABLED));
        };
        let side_id = format!("capsule {id} {node}");
        let hovered = settings.is_hovered(&side_id);
        let hover_id = side_id.clone();
        let mut btn = base
            .cursor(Cursor::Pointer)
            .on_hover(move |inside| hover(hover_id.clone(), inside))
            .on_click(left(press));
        if hovered {
            btn = btn.fill(hover_wash(roles));
        }
        Box::new(btn.child(label))
    };
    let divider = || Rectangle::new().width(1.0).height(inside).fill(roles.rule);
    let (down, up) = (less.clone(), more.clone());
    let token = ring::register(Stop::new(id.clone()).input(input).step(move |direction| {
        // Up raises the number, as the arrows of a number field do
        if direction < 0 {
            if let Some(up) = &up {
                up();
            }
        } else if let Some(down) = &down {
            down();
        }
    }));

    outlined(
        Rectangle::new()
            .width(2.0 * SIDE + middle + 2.0 + 2.0)
            .height(FIELD)
            .fill(roles.paper)
            .align_child(Center, Center)
            .child(
                Row::new(children![
                    side(
                        "less",
                        "\u{2212}",
                        less.map(|f| Box::new(f) as Box<dyn Fn()>)
                    ),
                    divider(),
                    Rectangle::new()
                        .width(middle)
                        .height(inside)
                        .padding(sides(8.0))
                        .align_child(Start, Center)
                        .child(
                            TextInput::new(input)
                                .width(NUMBER)
                                .size(theme::text::LABEL)
                                .color(roles.ink)
                                .on_change(move |text| outputs::typed(input, text))
                                .on_submit(submit)
                        ),
                    divider(),
                    side("more", "+", more.map(|f| Box::new(f) as Box<dyn Fn()>)),
                ])
                .align(Center),
            ),
        token,
        Some(roles.graphite),
        roles,
    )
}

fn preview_guides(mut layout: Vec<Rect>, index: usize) -> (Option<i32>, Option<i32>) {
    if index >= layout.len() {
        return (None, None);
    }
    let moving = layout.remove(index);
    outputs::canvas::guides(moving, &layout)
}

fn canvas_view(settings: &Settings, roles: &Palette) -> Box<dyn Widget> {
    let state = &settings.outputs;
    let canvas_w = content();
    let canvas_h = CANVAS_HEIGHT;

    let enabled: Vec<&Monitor> = state
        .monitors
        .iter()
        .filter(|m| m.output.enabled())
        .collect();

    if enabled.is_empty() {
        let empty_box = Rectangle::new()
            .width(canvas_w)
            .height(canvas_h)
            .fill(roles.inset)
            .border(1.0, roles.graphite)
            .semantics(|| Semantics::new(Role::Region, "outputs-canvas"))
            .align_child(Center, Center)
            .child(plain("All monitors are currently disabled", roles));
        return Box::new(empty_box);
    }

    let rects: Vec<Rect> = enabled
        .iter()
        .filter_map(|m| m.output.logical.map(|l| l.rect()))
        .collect();
    let bbox = BoundingBox::of(&rects);
    let fit = CanvasFit::new(bbox, canvas_w, canvas_h, CANVAS_PADDING);

    let mut layers: Vec<Box<dyn Widget>> = Vec::new();

    let dragged_output = state.drag.as_ref().map(|d| d.output.as_str());
    // Fit the full preview separately: moving a screen past the outer edge can put
    // it entirely outside the original canvas. Keep the press targets stationary.
    let preview = state
        .drag
        .as_ref()
        .filter(|d| d.current_logical != d.original_logical)
        .map(|drag| {
            let (monitors, layout): (Vec<_>, Vec<_>) = enabled
                .iter()
                .filter_map(|m| {
                    let mut rect = m.output.logical?.rect();
                    if m.output.name == drag.output {
                        (rect.x, rect.y) = drag.current_logical;
                    }
                    Some((*m, rect))
                })
                .unzip();
            (
                CanvasFit::new(BoundingBox::of(&layout), canvas_w, canvas_h, CANVAS_PADDING),
                monitors,
                layout,
            )
        });

    for monitor in &enabled {
        let name = monitor.output.name.clone();
        let Some(logical) = monitor.output.logical else {
            continue;
        };
        let selected = state.selected.as_deref() == Some(&name);
        let is_dragged = dragged_output == Some(&name);
        let (cx, cy, cw, ch) = fit.to_canvas(logical.x, logical.y, logical.width, logical.height);

        let others: Vec<Rect> = enabled
            .iter()
            .filter(|m| m.output.name != name)
            .filter_map(|m| m.output.logical.map(|l| l.rect()))
            .collect();

        let blocked = blocker(settings, monitor).is_some();

        let mut box_rect = monitor_box(monitor, cw, ch, selected && !is_dragged, is_dragged, roles)
            .identity(("canvas-monitor", &name))
            .semantics(move || Semantics::new(Role::Button, format!("canvas-{name}")))
            .translate(cx, cy);

        let n_click = monitor.output.name.clone();
        let n_drag = monitor.output.name.clone();
        let n_end = monitor.output.name.clone();

        if !blocked {
            let snap_threshold = ((12.0 / fit.scale).round() as i32).max(SNAP_THRESHOLD);
            box_rect = box_rect
                .cursor(if is_dragged {
                    Cursor::Grabbing
                } else {
                    Cursor::Grab
                })
                .on_drag_end(move |released| {
                    outputs::drag_end(&n_end, released);
                })
                .on_drag(move |point| {
                    let current_drag = Settings::read().outputs.drag.clone();
                    if let Some(drag) = current_drag.filter(|d| d.output == n_drag) {
                        let dx = point.x - drag.start_offset.0;
                        let dy = point.y - drag.start_offset.1;
                        let d_log_x = (dx / fit.scale).round() as i32;
                        let d_log_y = (dy / fit.scale).round() as i32;
                        let cand_x = drag.original_logical.0 + d_log_x;
                        let cand_y = drag.original_logical.1 + d_log_y;
                        let pointer = fit.to_logical(cx + point.x, cy + point.y);
                        let (sx, sy) = drop_position(
                            logical.rect(),
                            pointer,
                            (cand_x, cand_y),
                            &others,
                            snap_threshold,
                        );
                        outputs::drag_update(&n_drag, (sx, sy));
                        return;
                    }
                    outputs::drag_start(&n_drag, (point.x, point.y), (logical.x, logical.y));
                })
                .on_click(move |_| {
                    outputs::select(&n_click);
                });
        } else {
            box_rect = box_rect.on_click(move |_| {
                outputs::select(&n_click);
            });
        }

        layers.push(Box::new(box_rect));
    }

    if let Some((fit, monitors, layout)) = preview {
        let mut boxes: Vec<Box<dyn Widget>> = monitors
            .iter()
            .zip(layout.iter().copied())
            .map(|(m, r)| {
                let (x, y, w, h) = fit.to_canvas(r.x, r.y, r.width, r.height);
                Box::new(
                    monitor_box(
                        m,
                        w,
                        h,
                        dragged_output == Some(&m.output.name),
                        false,
                        roles,
                    )
                    .translate(x, y),
                ) as Box<dyn Widget>
            })
            .collect();
        if let Some(index) = monitors
            .iter()
            .position(|m| Some(m.output.name.as_str()) == dragged_output)
        {
            let (vertical, horizontal) = preview_guides(layout, index);
            if let Some(x) = vertical {
                let x = fit.offset_x + x as f32 * fit.scale;
                boxes.push(Box::new(
                    Rectangle::new()
                        .width(1.0)
                        .height(canvas_h)
                        .fill(roles.link)
                        .translate(x.round(), 0.0),
                ));
            }
            if let Some(y) = horizontal {
                let y = fit.offset_y + y as f32 * fit.scale;
                boxes.push(Box::new(
                    Rectangle::new()
                        .width(canvas_w)
                        .height(1.0)
                        .fill(roles.link)
                        .translate(0.0, y.round()),
                ));
            }
        }
        layers.push(Box::new(
            Rectangle::new()
                .width(canvas_w)
                .height(canvas_h)
                .inert(true)
                .fill(roles.inset)
                .child(Stack::new(boxes).width(canvas_w).height(canvas_h)),
        ));
    }

    let container = Rectangle::new()
        .width(canvas_w)
        .height(canvas_h)
        .fill(roles.inset)
        .border(1.0, roles.graphite)
        .semantics(|| Semantics::new(Role::Region, "outputs-canvas"))
        .clip()
        .child(Stack::new(layers).width(canvas_w).height(canvas_h));

    Box::new(container)
}

fn monitor_box(
    monitor: &Monitor,
    width: f32,
    height: f32,
    selected: bool,
    ghost: bool,
    roles: &Palette,
) -> Rectangle {
    let output = &monitor.output;
    let Some(logical) = output.logical else {
        return Rectangle::new().width(0.0).height(0.0);
    };

    let connector = &output.name;
    let label = Text::new(connector.clone())
        .size(theme::text::LABEL)
        .weight(theme::text::SEMIBOLD)
        .color(if ghost {
            roles.graphite
        } else if selected {
            roles.link
        } else {
            roles.ink
        });

    let res_scale = format!(
        "{} \u{d7} {} \u{b7} {}x",
        logical.width,
        logical.height,
        crate::settings::niri::format_number(logical.scale, 2)
    );
    let sub = Text::new(res_scale)
        .size(theme::text::LABEL_SMALL)
        .color(roles.graphite);

    let mut items: Vec<Box<dyn Widget>> = Vec::new();
    if height >= 24.0 && width >= 32.0 {
        if fixed(Widget::width(&label)) > width - 8.0 {
            items.push(Box::new(
                Rectangle::new()
                    .width(width - 8.0)
                    .height(fixed(Widget::height(&label)))
                    .child(label.elide()),
            ));
        } else {
            items.push(Box::new(label));
        }
        if height >= 44.0 && fixed(Widget::width(&sub)) <= width - 8.0 {
            items.push(Box::new(sub));
        }
    }
    let content = Column::new(items).align(Center).gap(2.0);

    let rect = Rectangle::new()
        .width(width)
        .height(height)
        .align_child(Center, Center)
        .child(content);

    if ghost {
        rect.fill(roles.inset)
            .opacity(0.4)
            .border(1.0, roles.graphite)
    } else if selected {
        rect.fill(roles.inset).border(2.0, roles.cobalt)
    } else {
        rect.fill(roles.paper).border(1.0, roles.graphite)
    }
}

fn disconnected_view(
    disconnected: &Disconnected,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let name = disconnected.name.clone();
    let state = &settings.outputs;
    let blocked = state.blocked.is_some();
    let acts = !blocked && state.trial.is_none();

    let mut marks: Vec<Box<dyn Widget>> = vec![Box::new(
        Text::new("Disconnected")
            .size(theme::text::LABEL_SMALL)
            .color(roles.graphite)
            .weight(theme::text::MEDIUM),
    )];

    if acts && disconnected.config.set {
        let reset_name = name.clone();
        marks.push(link(
            format!("reset disconnected output {name}"),
            "reset",
            "Reset",
            settings,
            roles,
            move || outputs::reset(&reset_name),
        ));
    }

    let heading = flow(
        std::iter::once(Box::new(
            Text::new(name.clone())
                .size(theme::text::TITLE)
                .color(roles.ink)
                .weight(theme::text::SEMIBOLD),
        ) as Box<dyn Widget>)
        .chain(marks)
        .collect(),
        content(),
        10.0,
    );

    let block = format!(
        "Saved in the output configuration for {}",
        disconnected.config.block
    );
    let detail = [
        state
            .blocked
            .clone()
            .map(|w| format!("The compositor's config is read-only here: {w}")),
        disconnected.config.owner.clone(),
        disconnected.config.note.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(". ");

    let head = vec![
        Box::new(heading) as Box<dyn Widget>,
        Box::new(wrapped(
            Text::new(if detail.is_empty() { block } else { detail })
                .size(theme::text::LABEL_SMALL)
                .color(if state.blocked.is_some() {
                    roles.warning
                } else {
                    roles.graphite
                })
                .weight(theme::text::MEDIUM),
            content(),
        )),
    ];

    let mut rows: Vec<Box<dyn Widget>> = Vec::new();

    let keys = [
        (
            "mode",
            "Mode",
            "The display mode configured for this monitor",
        ),
        ("scale", "Scale", "The UI scale configured for this monitor"),
        (
            "position",
            "Position",
            "The desktop position configured for this monitor",
        ),
        (
            "transform",
            "Transform",
            "The rotation configured for this monitor",
        ),
        (
            "variable-refresh-rate",
            "Variable refresh rate",
            "VRR setting configured for this monitor",
        ),
        (
            "off",
            "Off",
            "Whether the monitor is configured to be disabled",
        ),
        (
            "enabled",
            "Enabled",
            "Whether the monitor is configured to be enabled",
        ),
        (
            "vrr",
            "Variable refresh rate",
            "VRR setting configured for this monitor",
        ),
    ];

    for (key, title, help) in keys {
        if let Some(reading) = disconnected.config.readings.get(key) {
            let val = match reading {
                crate::niri_config::Reading::Own(v)
                | crate::niri_config::Reading::Included(v, _)
                | crate::niri_config::Reading::Overridden(v, _) => Some(v.clone()),
                crate::niri_config::Reading::Unset => None,
            };

            if let Some(val) = val {
                rows.push(labeled(
                    row_label(&name, key, title, help, None),
                    readonly(val, roles),
                    false,
                    settings,
                    roles,
                ));
            }
        }
    }

    if rows.is_empty() {
        rows.push(plain("No managed properties set in this block", roles));
    }

    Box::new(
        Column::new(vec![
            Box::new(Column::new(head).width(content()).gap(2.0)),
            Box::new(ruled(rows, roles)),
        ])
        .width(content())
        .gap(HEADING),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_preview_follows_overrides_and_reset() {
        use crate::config::{Config, apply_table};

        let mut config = Config::default();
        let table = "[appearance]\nfinish='paper'\ntone='light'\nshape='square'\naccent='finish'\n\
                     [output.external.appearance]\nfinish='mono'\ntone='dark'\naccent='wallpaper'"
            .parse()
            .unwrap();
        assert!(apply_table(&mut config, &table).is_empty());
        let inherited = preview_label(&config.on("internal").appearance);
        assert_eq!(
            inherited,
            "paper finish, light tone, square shape, finish accent"
        );
        assert_eq!(
            preview_label(&config.on("external").appearance),
            "mono finish, dark tone, square shape, wallpaper accent"
        );
        config.outputs.remove("external");
        assert_eq!(preview_label(&config.on("external").appearance), inherited);
    }

    #[test]
    fn display_profile_buttons_offer_inheritance_only_for_local_profile_edits() {
        let mut settings = Settings::default();
        let _output = theme::Output::for_test(settings.read.clone());
        let roles = Palette::notebook(settings.read.appearance.tone);
        for (field, can_reset) in [("tone", false), ("shape", true)] {
            settings.file = format!(
                "[output.DP-1.appearance]\n{field}='{}'",
                if can_reset { "square" } else { "light" }
            )
            .parse()
            .unwrap();
            ring::begin();
            let _ = profile_actions("DP-1", &settings.read.appearance, &settings, &roles);
            for title in ["Studio", "Notebook", "Glass"] {
                assert!(ring::has_stop(&format!("output DP-1 profile {title}")));
            }
            assert_eq!(ring::has_stop("inherit output DP-1 profile"), can_reset);
        }
    }

    #[test]
    fn display_profile_only_changes_three_local_choices() {
        use crate::config::{Config, apply_table};
        let mut config = Config::default();
        let table = "[appearance]\nfinish='paper'\n[output.'DP.1'.appearance]\ntone='light'\ncustom_accent='#aa3344'\nopacity=80".parse().unwrap();
        assert!(apply_table(&mut config, &table).is_empty());
        let mut glass = Config::default();
        glass.appearance.profile = crate::look::Profile::Glass;
        glass.refresh_tone(0);
        let edits = profile_edits("DP.1", Some(&glass.appearance));
        let reset = profile_edits("DP.1", None);
        assert_eq!(edits.len(), 3);
        let mut fields = toml::Table::new();
        for ((path, value), (clear, removed)) in edits.into_iter().zip(reset) {
            assert_eq!(path, clear);
            assert_eq!(&path[..3], ["output", "DP.1", "appearance"]);
            assert!(removed.is_none());
            fields.insert(path[3].clone(), value.unwrap());
        }
        let mut overlay: toml::Table = "[output.'DP.1'.appearance]".parse().unwrap();
        overlay["output"]["DP.1"]["appearance"] = toml::Value::Table(fields);
        assert!(apply_table(&mut config, &overlay).is_empty());
        let display = config.on("DP.1");
        assert_eq!(
            preview_label(&display.appearance),
            "blur finish, light tone, rounded shape, wallpaper accent"
        );
        assert_eq!(display.appearance.custom_accent.as_deref(), Some("#aa3344"));
        assert_eq!(display.appearance.opacity, 80);
        assert_eq!(config.on("other").appearance.finish.name(), "paper");
    }

    #[test]
    fn output_controls_keep_connector_literal_and_skip_unsupported_keys() {
        assert_eq!(
            output_setting("DP.1", "island.layout").unwrap().1,
            ["output", "DP.1", "island", "layout"]
        );
        assert_eq!(
            output_setting("DP.1", "appearance.radius").unwrap().1,
            appearance_path("DP.1", "radius")
        );
        assert!(output_setting("DP.1", "unknown").is_none());
        assert!(output_setting("DP.1", "island.priorities").is_none());
        for key in ["appearance.motion", "animation.speed", "reduced_motion"] {
            assert_eq!(
                output_setting("DP.1", key).is_some(),
                crate::config::setting(key).unwrap().tail.per_output
            );
        }
    }

    #[test]
    fn old_display_actions_expire_on_disconnect_or_replacement() {
        let mut settings = Settings::default();
        let output = outputs::Output {
            name: "DP-1".into(),
            make: None,
            model: None,
            serial: Some("123".into()),
            modes: Vec::new(),
            current: None,
            vrr_supported: false,
            vrr_enabled: false,
            logical: None,
        };
        let target = output.id();
        settings.outputs.monitors.push(Monitor {
            output,
            config: Default::default(),
        });
        assert!(connected(&settings, &target));
        settings.outputs.monitors[0].output.serial = Some("456".into());
        assert!(!connected(&settings, &target));
        settings.outputs.monitors.clear();
        assert!(!connected(&settings, &target));
    }

    #[test]
    fn forced_motion_keeps_the_saved_switch_editable() {
        let path = ["output", "DP.1", "reduced_motion"].map(String::from);
        let mut settings = Settings {
            file: "[output.'DP.1']\nreduced_motion = false".parse().unwrap(),
            config: "[output.'DP.1']\nreduced_motion = true".parse().unwrap(),
            ..Default::default()
        };
        assert_eq!(
            output_switch(&settings, &path, true),
            (false, Some("Forced on by policy"))
        );
        settings.file = "[output.'DP.1']\nreduced_motion = true".parse().unwrap();
        assert_eq!(
            output_switch(&settings, &path, false),
            (true, Some("Forced off by policy"))
        );
        assert_eq!(output_switch(&settings, &path, true), (true, None));
        settings.file.clear();
        assert_eq!(
            output_switch(&settings, &path, false),
            (true, Some("Forced off by policy"))
        );
        settings.config.clear();
        assert_eq!(output_switch(&settings, &path, true), (true, None));
        assert_eq!(output_switch(&settings, &path, false), (false, None));
    }

    #[test]
    fn preview_guides_skip_stale_indices_and_keep_snapped_edges() {
        let left = Rect {
            x: 0,
            y: 0,
            width: 100,
            height: 80,
        };
        let right = Rect { x: 100, ..left };
        assert_eq!(preview_guides(vec![left], 1), (None, None));
        assert_eq!(preview_guides(vec![left, right], 1), (Some(100), Some(0)));
    }

    #[test]
    fn scale_step_respects_bounds_and_clamps_rounded_scales() {
        assert_eq!(scale_step(0.5, -1.0), None);
        assert_eq!(scale_step(0.5, 1.0), Some(0.75));
        assert_eq!(scale_step(4.0, 1.0), None);
        assert_eq!(scale_step(4.0, -1.0), Some(3.75));
        assert_eq!(scale_step(0.6, -1.0), Some(0.5));
        assert_eq!(scale_step(3.9, 1.0), Some(4.0));
        assert_eq!(scale_step(1.25, 1.0), Some(1.5));
        assert_eq!(scale_step(1.25, -1.0), Some(1.0));
    }
}
