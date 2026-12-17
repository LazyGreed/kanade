use super::*;

// a parsed file, each key with the line it is set on
pub(super) type Table = BTreeMap<String, Entry>;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Entry {
    pub(super) line: usize,
    pub(super) node: Node,
}

// a table merges with the one below it; anything else replaces what is below
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Node {
    Table(Table),
    Value(Value),
}

impl Node {
    pub(super) fn value(&self) -> Value {
        match self {
            Node::Table(table) => Value::Table(plain(table)),
            Node::Value(value) => value.clone(),
        }
    }
}

// a parsed file as plain TOML, without its lines
pub(super) fn plain(table: &Table) -> toml::Table {
    table
        .iter()
        .map(|(key, entry)| (key.clone(), entry.node.value()))
        .collect()
}

// plain TOML as a parsed file, each key on no line
pub(super) fn entries(table: &toml::Table) -> Table {
    table
        .iter()
        .map(|(key, value)| {
            let node = match value {
                Value::Table(table) => Node::Table(entries(table)),
                value => Node::Value(value.clone()),
            };

            (key.clone(), Entry { line: 0, node })
        })
        .collect()
}

/*
 * the settings file's text in the current layout, for the Settings window to change a key of and
 * write back whole; one it cannot read whole is refused, so a write never drops what it held
 */
pub fn settings_table(text: &str) -> Result<toml::Table, String> {
    versioned_table(text).map(|(_, table)| table)
}

pub(crate) fn versioned_table(text: &str) -> Result<(usize, toml::Table), String> {
    let parsed = DeTable::parse(text).map_err(|error| {
        let line = error.span().map_or(1, |span| line(text, span.start));

        format!("{line}: not valid TOML: {}", error.message().trim_end())
    })?;

    let mut problems = Vec::new();
    let mut table = tree(text, parsed.into_inner(), &mut problems);

    if let Some((line, problem)) = problems.into_iter().next() {
        return Err(format!("{line}: {problem}"));
    }

    let version =
        migrate(&mut table, MIGRATIONS).map_err(|(line, problem)| format!("{line}: {problem}"))?;

    Ok((version, plain(&table)))
}

pub(crate) fn user_layer_paths() -> Result<Vec<PathBuf>, String> {
    let mut problems = Vec::new();
    let paths = files(env::var("HOME").ok().as_deref(), false, &mut problems);
    match problems.into_iter().next() {
        Some(problem) => Err(problem),
        None => Ok(paths),
    }
}

// sets each key of a table as a layer would, and says what did not apply
pub fn apply_table(config: &mut Config, table: &toml::Table) -> Vec<String> {
    let home = env::var("HOME").ok();
    let mut problems = Vec::new();

    apply(
        config,
        &entries(table),
        "",
        home.as_deref(),
        &mut Scope::Global,
        &mut problems,
    );

    problems.into_iter().map(|(_, problem)| problem).collect()
}

// takes a file from the layout at its index plus one to the next, before it applies
pub(super) type Migration = fn(&mut Table);

// the current layout is the last one migrated to
pub(super) const MIGRATIONS: &[Migration] = &[
    // 2: notifications show as Banners, with no `timings.toast`
    |table| {
        if let Some(Node::Table(timings)) = table.get_mut("timings").map(|entry| &mut entry.node) {
            timings.remove("toast");
        }
    },
    // 3: privacy dots have no `privacy.style` choice, only `privacy.indicators`
    |table| {
        if let Some(Node::Table(privacy)) = table.get_mut("privacy").map(|entry| &mut entry.node) {
            privacy.remove("style");
        }
    },
    // 4: the old material names select Frosted Glass; 5 drops the key
    |_| {},
    // 5: the Island, Dock and Banners are solid black, with no `appearance.material` or
    // `appearance.highlight`
    |table| {
        for_each_appearance(table, |appearance| {
            appearance.remove("material");
            appearance.remove("highlight");
        })
    },
    // 6: map the removed Liquid Glass finish to Mono and drop refraction
    |table| {
        for_each_appearance(table, |appearance| {
            if let Some(finish) = appearance.get_mut("finish")
                && matches!(&finish.node, Node::Value(Value::String(value)) if value == "liquid-glass")
            {
                finish.node = Node::Value(Value::String(Finish::Mono.name().to_owned()));
            }

            appearance.remove("refraction");
        })
    },
];

pub fn canonical_finish(value: &mut Value) {
    if value.as_str() == Some("tinted-solid") {
        *value = Value::from(Finish::Mono.name());
    }
}

// the `schema_version` this build writes and reads up to
pub const SCHEMA_VERSION: usize = MIGRATIONS.len() + 1;

/*
 * applies one file over the config and returns what in it did not apply, as `(line, what)` in line
 * order, and whether any of it did: parse, migrate, then set each key, so a later file's key
 * replaces this one's. A file that is not TOML, or of a `schema_version` this build has no migration
 * from, says how to read none of it, so nothing of it applied
 */
pub(super) fn layer(
    config: &mut Config,
    text: &str,
    migrations: &[Migration],
    home: Option<&str>,
) -> (Vec<(usize, String)>, bool) {
    let mut problems = Vec::new();
    let mut applied = true;

    match DeTable::parse(text) {
        Ok(table) => {
            let mut table = tree(text, table.into_inner(), &mut problems);

            match migrate(&mut table, migrations) {
                Ok(_) => apply(config, &table, "", home, &mut Scope::Global, &mut problems),
                Err(problem) => {
                    problems = vec![problem];
                    applied = false;
                }
            }
        }
        Err(error) => {
            let line = error.span().map_or(1, |span| line(text, span.start));
            let message = error.message().trim_end();

            problems.push((
                line,
                format!("not valid TOML, skipped this file: {message}"),
            ));
            applied = false;
        }
    }

    problems.sort_by_key(|&(line, _)| line);

    (problems, applied)
}

pub(super) fn line(text: &str, offset: usize) -> usize {
    text.get(..offset)
        .map_or(0, |before| before.matches('\n').count())
        + 1
}

pub(super) fn tree(text: &str, table: DeTable, problems: &mut Vec<(usize, String)>) -> Table {
    let mut out = Table::new();

    for (key, value) in table {
        let line = line(text, key.span().start);
        let span = value.span();

        let node = match value.into_inner() {
            DeValue::Table(table) => Node::Table(tree(text, table, problems)),
            other => {
                let value = ValueDeserializer::from(toml::Spanned::new(span, other));

                match Value::deserialize(value) {
                    Ok(value) => Node::Value(value),
                    Err(error) => {
                        problems.push((line, format!("{key}: {}", error.message().trim_end())));
                        continue;
                    }
                }
            }
        };

        out.insert(key.into_inner().into_owned(), Entry { line, node });
    }

    out
}

/*
 * brings a file to the current layout, from its `schema_version` or else version 1; a version this
 * build has no migration from says how to read none of the file, so the whole file is skipped
 */
pub(super) fn migrate(
    table: &mut Table,
    migrations: &[Migration],
) -> Result<usize, (usize, String)> {
    let current = migrations.len() + 1;

    let from = match table.remove("schema_version") {
        None => 1,
        Some(entry) => {
            let version = match &entry.node {
                Node::Value(Value::Integer(version)) => usize::try_from(*version).ok(),
                _ => None,
            };

            match version {
                Some(version) if (1..=current).contains(&version) => version,
                Some(version) if version > current => {
                    return Err((
                        entry.line,
                        format!(
                            "schema_version {version} is newer than this Kanade reads \
                             ({current}), skipped this file"
                        ),
                    ));
                }
                _ => {
                    return Err((
                        entry.line,
                        format!(
                            "schema_version: expected 1 to {current}, found {}, skipped this file",
                            entry.node.value()
                        ),
                    ));
                }
            }
        }
    };

    for migration in &migrations[from - 1..] {
        migration(table);
    }

    // The old spelling is valid even in current-version files. Normalize before Settings rewrites them.
    for_each_appearance(table, |appearance| {
        if let Some(Node::Value(value)) = appearance.get_mut("finish").map(|entry| &mut entry.node)
        {
            canonical_finish(value);
        }
    });
    Ok(from)
}

// Output overrides share the file's version. Leave malformed sections for validation.
fn for_each_appearance(table: &mut Table, change: fn(&mut Table)) {
    let visit = |scope: &mut Table| {
        if let Some(Node::Table(appearance)) =
            scope.get_mut("appearance").map(|entry| &mut entry.node)
        {
            change(appearance);
        }
    };
    visit(table);
    if let Some(Node::Table(outputs)) = table.get_mut("output").map(|entry| &mut entry.node) {
        for output in outputs.values_mut() {
            if let Node::Table(keys) = &mut output.node {
                visit(keys);
            }
        }
    }
}
