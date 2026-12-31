use super::*;

pub fn settings() -> impl Iterator<Item = &'static Setting> {
    modules::ALL.iter().flat_map(|module| module.settings)
}

// the setting a dotted key names, or why none does
pub fn setting(key: &str) -> Result<&'static Setting, String> {
    settings()
        .find(|setting| setting.key == key)
        .ok_or_else(|| unknown(key, key, false))
}

// `unknown key`, with the nearest key or section when one is close, as `shown` names it
pub(super) fn unknown(shown: &str, path: &str, per_output: bool) -> String {
    let known = settings().filter(|setting| !per_output || setting.tail.per_output);
    let candidates = known.flat_map(|setting| {
        setting
            .key
            .match_indices('.')
            .map(|(at, _)| &setting.key[..at])
            .chain([setting.key])
    });
    let limit = (path.len() / 4).clamp(1, 2);

    match candidates
        .map(|candidate| (distance(path, candidate), candidate))
        .filter(|&(distance, _)| (1..=limit).contains(&distance))
        .min_by_key(|&(distance, _)| distance)
    {
        Some((_, near)) => format!("unknown key {shown}, did you mean {near}?"),
        None => format!("unknown key {shown}"),
    }
}

// how many single-character edits turn `from` into `to`
pub(super) fn distance(from: &str, to: &str) -> usize {
    let to: Vec<char> = to.chars().collect();
    let mut row: Vec<usize> = (0..=to.len()).collect();

    for (at, from) in from.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = at + 1;

        for (to_at, &to) in to.iter().enumerate() {
            let above = row[to_at + 1];

            row[to_at + 1] = (diagonal + usize::from(from != to))
                .min(above + 1)
                .min(row[to_at] + 1);
            diagonal = above;
        }
    }

    row[to.len()]
}

/*
 * the files that set a key and apply, in layer order, the last of which gives its value; none when
 * the defaults do. A file that does not read whole is `layers`' to report
 */
pub fn origin(setting: &Setting) -> Vec<PathBuf> {
    let home = env::var("HOME").ok();
    let mut config = Config::default();
    let mut origin = Vec::new();

    for path in files(home.as_deref(), true, &mut Vec::new()) {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };

        if let Ok(table) = settings_table(&text)
            && let Some(value) = setting
                .key
                .split('.')
                .try_fold(&Value::Table(table), |value, key| value.get(key))
        {
            let nested = setting
                .key
                .split('.')
                .rev()
                .fold(value.clone(), |inner, key| {
                    Value::Table(toml::Table::from_iter([(key.to_owned(), inner)]))
                });

            if let Value::Table(nested) = nested
                && apply_table(&mut config.clone(), &nested).is_empty()
            {
                origin.push(path.clone());
            }
        }

        layer(&mut config, &text, MIGRATIONS, home.as_deref());
    }

    origin
}

// what a file alone would not apply, as `(line, what)`; the file is no layer, so it is read over the defaults
pub fn check(text: &str) -> Vec<(usize, String)> {
    let home = env::var("HOME").ok();

    layer(&mut Config::default(), text, MIGRATIONS, home.as_deref()).0
}

// the keys a table may set: any, or for an output the keys marked per output, noting each it sets
pub(super) enum Scope<'a> {
    Global,
    Output {
        name: &'a str,
        keys: &'a mut Vec<&'static str>,
    },
}

impl Scope<'_> {
    // a key as the file names it
    fn shown(&self, path: &str) -> String {
        match self {
            Scope::Global => path.to_owned(),
            Scope::Output { name, .. } => format!("output.{name}.{path}"),
        }
    }
}

fn validate_value(key: &str, value: &Value) -> Result<(), String> {
    if key == "island.priorities" {
        let list = value
            .as_array()
            .ok_or("expected a list of activity names")?;
        for (index, item) in list.iter().enumerate() {
            let name = item.as_str().ok_or("expected an activity name")?;
            if !ISLAND_ACTIVITIES.contains(&name) {
                return Err(format!("unknown activity {name:?}"));
            }
            if list[..index].contains(item) {
                return Err(format!("duplicate activity {name:?}"));
            }
        }
        return Ok(());
    }
    let Some(raw) = value.as_str() else {
        return Ok(());
    };
    let text = raw.trim();
    match key {
        "appearance.app_overrides" => {
            let mut apps = std::collections::HashSet::new();
            for pair in raw.split(',') {
                let Some((app, tone)) = pair.split_once('=') else {
                    return Err("expected comma-separated app=mode entries".into());
                };
                let app = app.trim();
                if !matches!(
                    app,
                    "kitty" | "foot" | "luciole" | "browser" | "niri" | "umbriel" | "obs"
                ) {
                    return Err(format!("unknown app {app:?}"));
                }
                if !matches!(tone.trim(), "dark" | "light" | "inherit" | "off")
                    || pair.contains(char::is_control)
                {
                    return Err(format!("expected dark, light, inherit or off for {app}"));
                }
                if !apps.insert(app) {
                    return Err(format!("duplicate tone override for {app}"));
                }
            }
            Ok(())
        }
        "appearance.icon_theme" | "appearance.cursor_theme"
            if raw.len() > 128
                || matches!(text, "" | "." | "..")
                || !raw
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ._+-".contains(c)) =>
        {
            Err("expected an installed theme name of up to 128 bytes".into())
        }
        "wallpaper.collections"
            if raw.len() > 4096
                || text.is_empty()
                || raw.contains("://")
                || raw.contains(char::is_control) =>
        {
            Err("expected a local path to a TOML file".into())
        }
        "clipboard.exclude"
            if raw.len() > 4096
                || raw.contains(char::is_control)
                || text.split(',').count() > 64
                || text.split(',').any(|s| s.trim().is_empty()) =>
        {
            Err("expected up to 64 comma-separated phrases in 4096 bytes".into())
        }
        _ => Ok(()),
    }
}

// sets each key of a table at `prefix` that a Module owns, and names every other
pub(super) fn apply(
    config: &mut Config,
    table: &Table,
    prefix: &str,
    home: Option<&str>,
    scope: &mut Scope,
    problems: &mut Vec<(usize, String)>,
) {
    for (key, entry) in table {
        let path = match prefix {
            "" => key.clone(),
            prefix => format!("{prefix}.{key}"),
        };
        let shown = scope.shown(&path);

        if matches!(scope, Scope::Global) && path == "output" {
            outputs(config, entry, home, problems);
            continue;
        }

        let inside = |setting: &Setting| {
            setting
                .key
                .strip_prefix(path.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
        };

        match settings().find(|setting| setting.key == path) {
            Some(setting) if matches!(scope, Scope::Output { .. }) && !setting.tail.per_output => {
                problems.push((entry.line, format!("{shown}: cannot be set per output")));
            }
            // each Module on its own line, so one bad entry keeps the others
            Some(Setting {
                kind: Kind::Modules(field),
                ..
            }) => match &entry.node {
                Node::Table(table) => {
                    let mut off = (field.get)(config);

                    for (name, entry) in table {
                        if let Err(what) = turn(&mut off, name, &entry.node.value()) {
                            problems.push((entry.line, what));
                        }
                    }

                    (field.set)(config, off);
                }
                Node::Value(_) => problems.push((entry.line, format!("{path}: expected a table"))),
            },
            Some(setting)
                if matches!(
                    setting.key,
                    "appearance.custom_accent"
                        | "appearance.surface"
                        | "appearance.foreground"
                        | "appearance.gradient_end"
                ) && !entry.node.value().as_str().is_some_and(|s| {
                    s.strip_prefix('#').is_some_and(|hex| {
                        hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                }) =>
            {
                problems.push((entry.line, format!("{shown}: expected a color as #RRGGBB")));
            }
            Some(Setting {
                key: "appearance.app_overrides",
                kind: Kind::Text(field),
                ..
            }) if entry.node.value().as_str() == Some("") => (field.set)(config, None),
            Some(setting) => {
                let value = entry.node.value();
                if let Err(what) = validate_value(setting.key, &value)
                    .and_then(|()| setting.kind.set(config, &value, home))
                {
                    problems.push((entry.line, format!("{shown}: {what}")));
                } else if let Scope::Output { keys, .. } = scope
                    && !keys.contains(&setting.key)
                {
                    keys.push(setting.key);
                }
            }
            None if settings().any(inside) => match &entry.node {
                Node::Table(table) => apply(config, table, &path, home, scope, problems),
                Node::Value(_) => {
                    problems.push((entry.line, format!("{shown}: expected a table")));
                }
            },
            None => problems.push((
                entry.line,
                unknown(&shown, &path, matches!(scope, Scope::Output { .. })),
            )),
        }
    }
}

// `[output."<name>"]` tables, each over what the layers below gave that output
pub(super) fn outputs(
    config: &mut Config,
    entry: &Entry,
    home: Option<&str>,
    problems: &mut Vec<(usize, String)>,
) {
    let Node::Table(table) = &entry.node else {
        problems.push((
            entry.line,
            String::from("output: expected a table of outputs"),
        ));
        return;
    };

    for (name, entry) in table {
        let Node::Table(keys) = &entry.node else {
            problems.push((entry.line, format!("output.{name}: expected a table")));
            continue;
        };

        let mut output = config.outputs.remove(name).unwrap_or_default();
        let mut scope = Scope::Output {
            name,
            keys: &mut output.keys,
        };

        apply(&mut output.values, keys, "", home, &mut scope, problems);

        // none set keeps none, so an empty table changes nothing
        if !output.keys.is_empty() {
            config.outputs.insert(name.clone(), output);
        }
    }
}

// a leading `~/` is the home directory, as a shell would have it
pub(super) fn expand(path: &str, home: Option<&str>) -> String {
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => format!("{}/{rest}", home.trim_end_matches('/')),
        _ => path.to_owned(),
    }
}

// whether `text` is a DRM render node: `/dev/dri/renderD` and digits, nothing else
pub(super) fn render_node(text: &str) -> bool {
    text.strip_prefix("/dev/dri/renderD").is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

// whether `name` is a file name in PAM's directories and no path: letters, digits, dots, dashes and
// underscores, up to 64, not starting with a dot or a dash
pub(super) fn pam_service(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(['.', '-'])
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}
