use super::*;
use crate::config::{Config, Kind};
use crate::settings::fonts;

fn set(key: &'static str, value: Value) {
    theme_pack::edit(vec![(path(key, None), Some(value))]);
}

fn typefaces(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let id = theme_pack::FONT_SEARCH;
    let mut items = vec![input_field(
        TextInput::new(id).on_change(|_| Settings::write().theme_error = None),
        id,
        content(),
        "Search installed fonts",
        roles,
    )];
    let matches = fonts::matching(&settings.fonts, &TextInput::text(id));
    let mut buttons = Vec::new();
    for (index, family) in matches.into_iter().take(4).enumerate() {
        let family = family.to_owned();
        let tile = Rectangle::new()
            .width(((content() - 8.0) / 2.0).floor())
            .height(FIELD)
            .padding(sides(8.0))
            .align_child(Start, Center)
            .semantics(|| Semantics::new(Role::Button, "Preview font").content(family.clone()))
            .child(
                Text::new(family.clone())
                    .size(theme::text::BODY)
                    .color(roles.ink)
                    .elide(),
            );
        buttons.push(button(
            tile,
            format!("theme font {index}"),
            move || {
                set("appearance.font", Value::String(family.clone()));
            },
            Some(roles.rule),
            settings,
            roles,
        ));
    }
    if buttons.is_empty() {
        let message = if settings.fonts_loading {
            "Loading fonts…"
        } else {
            settings
                .fonts_error
                .as_deref()
                .unwrap_or("No matching installed fonts.")
        };
        items.push(readonly(message.into(), roles));
    } else {
        items.push(Box::new(flow(buttons, content(), 8.0)));
    }
    items.push(text_button(
        "theme inherit font".into(),
        "Inherit local font",
        "Inherit local font",
        settings,
        roles,
        || {
            theme_pack::edit(vec![(path("appearance.font", None), None)]);
        },
    ));
    items
}

fn number(
    key: &'static str,
    id: &'static str,
    preview: &Config,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let Some(setting) = setting(key) else {
        return Box::new(Rectangle::new().width(0.0).height(0.0));
    };
    let (range, value, step, unit) = match setting.kind {
        Kind::Pixels(range, ref field) => (range, (field.get)(preview), 1, "px"),
        Kind::Percent(range, ref field) => (range, (field.get)(preview), 5, "%"),
        Kind::Count(count, ref field) => (count.range, (field.get)(preview), 15, count.unit),
        _ => return Box::new(Rectangle::new().width(0.0).height(0.0)),
    };
    let adjust = |caption: &'static str, next: u32| {
        let next = next.clamp(range.least, range.most);
        text_button(
            format!("{id} {caption}"),
            caption,
            caption,
            settings,
            roles,
            move || {
                TextInput::set_text(id, &next.to_string());
                set(key, Value::Integer(next.into()));
            },
        )
    };
    let less = adjust("−", value.saturating_sub(step));
    let field = input_field(
        TextInput::new(id).on_change(move |text| {
            // Keep malformed input invalid until corrected so Apply cannot save a stale number.
            let value = Value::Integer(text.trim().parse().unwrap_or(-1));
            set(key, value);
        }),
        id,
        64.0,
        unit,
        roles,
    );
    let more = adjust("+", value + step);
    let label = Text::new(format!(
        "{}  {}–{}{}",
        setting.label, range.least, range.most, unit
    ))
    .size(theme::text::BODY)
    .color(roles.ink);
    let row = flow(
        vec![
            Box::new(label),
            Box::new(Row::new(vec![less, field, more]).gap(4.0).align(Center)),
        ],
        content(),
        8.0,
    );
    let valid = TextInput::text(id)
        .trim()
        .parse::<u32>()
        .is_ok_and(|n| (range.least..=range.most).contains(&n));
    if valid {
        Box::new(row)
    } else {
        Box::new(
            Column::new(children![
                row,
                notice("Enter a whole number in the range shown.", roles.warning)
            ])
            .gap(4.0),
        )
    }
}

pub(super) fn controls(
    preview: &Config,
    settings: &Settings,
    roles: &Palette,
) -> Vec<Box<dyn Widget>> {
    let a = &preview.appearance;
    let family = a.font.as_deref().unwrap_or(theme::FONT);
    let mut items = children![section_heading("Typography and spacing", roles)];
    items.push(readonly(format!("{family} · Restart Kanade after applying a font. Interface size scales the whole shell."), roles));
    items.extend(typefaces(settings, roles));
    let scene = previews::StudioPreview::new(a);
    for &(key, id) in theme_pack::NUMBERS {
        if key == "appearance.radius" {
            items.push(Box::new(section_heading("Corners", roles)));
            items.push(readonly(
                "Set the radius to 0 to follow the corner style.".into(),
                roles,
            ));
            if let Some(shape) = setting("appearance.shape")
                && let Kind::Choice(ref options, ref field) = shape.kind
            {
                items.push(segmented(
                    "theme appearance.shape".into(),
                    options,
                    (field.get)(preview),
                    settings,
                    roles,
                    true,
                    |name| set("appearance.shape", Value::String(name.into())),
                ));
            }
        }
        if key == "appearance.opacity" {
            items.push(Box::new(section_heading("Finish and shadows", roles)));
            items.push(readonly("Paper removes the shadow. Mono and Blur show depth where supported. Changing finish or corner style selects Custom.".into(), roles));
            if let Some(finish) = setting("appearance.finish")
                && let Kind::Choice(ref options, ref field) = finish.kind
            {
                items.push(cards(
                    "theme appearance.finish".into(),
                    options,
                    (field.get)(preview),
                    settings,
                    roles,
                    |name| previews::finish_preview(name, a),
                    |name| set("appearance.finish", Value::String(name.into())),
                ));
            }
            let enabled = a.blur_enabled;
            items.push(Box::new(
                Row::new(vec![
                    Box::new(
                        Text::new("Background blur")
                            .size(theme::text::BODY)
                            .color(roles.ink),
                    ),
                    switch(
                        "theme background blur".into(),
                        enabled,
                        settings,
                        roles,
                        move || set("appearance.blur_enabled", Value::Boolean(!enabled)),
                    ),
                ])
                .gap(12.0)
                .align(Center),
            ));
        }
        if key == "appearance.gradient_angle" {
            // Noise is part of the portable theme, but has no input in theme_pack::begin.
            const ID: &str = "Theme noise";
            let noise = settings
                .theme_pack
                .as_ref()
                .and_then(|draft| draft.appearance.get("noise"))
                .and_then(Value::as_integer)
                .unwrap_or(i64::from(a.noise));
            if !TextInput::is_focused(ID) && noise >= 0 && TextInput::text(ID) != noise.to_string()
            {
                TextInput::set_text(ID, &noise.to_string());
            }
            items.push(number("appearance.noise", ID, preview, settings, roles));
            items.push(readonly("Noise adds grain. Ambient light uses wallpaper colors when available. Higher contrast disables both effects.".into(), roles));
        }
        items.push(number(key, id, preview, settings, roles));
        if matches!(
            key,
            "appearance.spacing" | "appearance.radius" | "appearance.gradient_angle"
        ) {
            items.push(scene.island("Now playing"));
        }
    }
    items
}
