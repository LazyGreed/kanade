use super::*;

/*
 * one key a Module owns, which the registry lists with the Module; others may read it too. It is the
 * key's whole definition: reading a file, checking a value, the default, the docs (`defaults`),
 * a reload's pending restart and the Settings app all follow from it
 */
pub struct Setting {
    // dotted: `timings.hover` is `hover` in `[timings]`
    pub key: &'static str,

    // what Settings calls it
    pub label: &'static str,

    // what it does, a line for the docs and `kanade config defaults`
    pub help: &'static str,

    // what it takes, which says how it is checked and shown, and where in `Config` it goes
    pub kind: Kind,

    // the four a key usually leaves alone, which `Tail::DEFAULT` fills
    pub tail: Tail,
}

// what a key usually leaves alone: the four that differ from key to key
pub struct Tail {
    // a shorter line for Settings when `help` is written for the docs; none shows `help`
    pub hint: Option<&'static str>,

    // a TOML value worth writing, for a key whose default sets nothing
    pub example: Option<&'static str>,

    // read only at start: a reload keeps the running value and reports the new one pending
    pub restart: bool,

    // an output may override it in `[output."<name>"]`; never a table or a key that takes a restart
    pub per_output: bool,
}

impl Tail {
    pub const DEFAULT: Tail = Tail {
        hint: None,
        example: None,
        restart: false,
        per_output: false,
    };
}

// where in `Config` a key's value goes, as the one type its Kind reads
pub struct Field<T> {
    pub get: fn(&Config) -> T,
    pub set: fn(&mut Config, T),
}

impl<T> Field<T> {
    pub(super) fn copy(&self, from: &Config, to: &mut Config) {
        (self.set)(to, (self.get)(from));
    }
}

// the strings a Choice takes, and the label the settings window shows for those that need one
pub struct Choices {
    pub names: &'static [&'static str],
    labels: &'static [(&'static str, &'static str)],
}

impl Choices {
    pub const fn named(names: &'static [&'static str]) -> Self {
        Self { names, labels: &[] }
    }

    pub const fn labeled(
        names: &'static [&'static str],
        labels: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self { names, labels }
    }

    pub fn label(&self, name: &str) -> Option<&'static str> {
        self.labels
            .iter()
            .find_map(|&(named, label)| (named == name).then_some(label))
    }
}

// what a key takes; each checks a value the one way, with one wording
pub enum Kind {
    // true or false
    Switch(Field<bool>),

    // whole milliseconds, SHORTEST to LONGEST
    Millis(Field<Duration>),

    // whole logical pixels in a range
    Pixels(Range, Field<u32>),

    // whole percent in a range
    Percent(Range, Field<u32>),

    // whole seconds in a range, 0 being never
    Seconds(Range, Field<u32>),
    // whole minutes in a range
    Minutes(Range, Field<Duration>),
    // a color temperature, whole kelvin in a range
    Kelvin(Range, Field<u32>),
    // a whole number of something else in a range
    Count(Count, Field<u32>),

    // one of these strings
    Choice(Choices, Field<&'static str>),

    // a file or directory, a leading `~/` the home directory; unset is none
    Path(Field<Option<String>>),

    // a line of text, not empty; unset is none
    Text(Field<Option<String>>),

    // a PAM service file name in PAM's directories: letters, digits, dots, dashes and underscores,
    // up to 64, not starting with a dot or a dash, no path or whitespace; unset is none
    PamService(Field<Option<String>>),

    // a DRM render node, `/dev/dri/renderD` and a number (`render_node`); unset is none. A name that
    // is anything else would reach a program as its `-d` argument or inside a `-init_hw_device`
    Node(Field<Option<String>>),

    // `[latitude, longitude]` in degrees; unset is none
    Location(Field<Option<Location>>),

    // a time of day as "HH:MM"; unset is none
    DayTime(Field<Option<DayTime>>),

    // a list of `.desktop` file ids, the `.desktop` optional, each kept once; a layer replaces the
    // list below
    DesktopIds(Field<Vec<String>>),

    // a list of files or directories, a leading `~/` the home directory, each kept once; a layer
    // replaces the list below
    Paths(Field<Vec<String>>),

    // a list of words as given, like app ids, none empty, each kept once; a layer replaces the list below
    Words(Field<Vec<String>>),

    // a list of public calendar feeds, `https://` or `webcal://` addresses (`feed`), each kept once;
    // a layer replaces the list below. An error never repeats an address, which may hold a secret
    Urls(Field<Vec<String>>),

    // a table of app id = `.desktop` file id, merged over the layers below by app id
    AppIds(Field<BTreeMap<String, String>>),

    // a table of gesture name = a Kanade verb (`gesture::check`), merged over the layers below by name
    Gestures(Field<BTreeMap<String, String>>),

    // a table of Module name = true or false, merged by name; the Field holds the ones off
    Modules(Field<Vec<&'static str>>),

    // a table of Desk face name = where it stands, `{ x = 100, y = 200 }`, merged over the layers
    // below by face
    DeskPlaces(Field<BTreeMap<&'static str, Spot>>),

    // a list of notification rules, each a table; a layer replaces the list below
    Rules(Field<Vec<Rule>>),

    // a list of Launcher quicklinks, each a table; a layer replaces the list below
    Quicklinks(Field<Vec<Quicklink>>),

    // a command as a list of strings, the program first, run without a shell (`hooks`); an empty
    // list is none, and a layer replaces the list below
    Argv(Field<Vec<String>>),

    // the Controls tiles, `name` or `name:size` each, at least one; a layer replaces the list below
    Tiles(Field<Vec<Placed>>),

    // a list of these names, each kept once, in the order given; a layer replaces the list below
    Names(&'static [&'static str], Field<Vec<&'static str>>),
}

impl Kind {
    // stores a value, or says why it will not, keeping what was there; `home` expands a `~/`
    pub(super) fn set(
        &self,
        config: &mut Config,
        value: &Value,
        home: Option<&str>,
    ) -> Result<(), String> {
        match self {
            Kind::Switch(field) => {
                (field.set)(config, value.as_bool().ok_or("expected true or false")?);
            }
            Kind::Millis(field) => (field.set)(config, millis(value)?),
            Kind::Pixels(range, field) => (field.set)(config, pixels(value, *range)?),
            Kind::Percent(range, field) => (field.set)(config, percent(value, *range)?),
            Kind::Seconds(range, field) => (field.set)(config, seconds(value, *range)?),
            Kind::Minutes(range, field) => (field.set)(config, minutes(value, *range)?),
            Kind::Kelvin(range, field) => (field.set)(config, kelvin(value, *range)?),
            Kind::Count(count, field) => (field.set)(config, counted(value, *count)?),
            Kind::Choice(options, field) => {
                let expected = format!(
                    "expected {}",
                    options
                        .names
                        .iter()
                        .map(|option| format!("\"{option}\""))
                        .collect::<Vec<_>>()
                        .join(" or ")
                );
                let found = value.as_str().ok_or_else(|| expected.clone())?;
                let option = options
                    .names
                    .iter()
                    .find(|&&option| option == found)
                    .ok_or_else(|| format!("{expected}, found \"{found}\""))?;

                (field.set)(config, option);
            }
            Kind::Path(field) => {
                let path = value.as_str().ok_or("expected a \"path\"")?;
                (field.set)(config, Some(expand(path, home)));
            }
            Kind::Text(field) => {
                let text = value
                    .as_str()
                    .filter(|text| !text.trim().is_empty() && !text.contains('\n'))
                    .ok_or("expected a line of text")?;
                (field.set)(config, Some(text.trim().to_owned()));
            }
            Kind::PamService(field) => {
                let text = value.as_str();

                match text {
                    Some("") => (field.set)(config, None),
                    Some(service) if pam_service(service) => {
                        (field.set)(config, Some(service.to_owned()))
                    }
                    _ => return Err(String::from("expected a PAM service file name, not a path")),
                }
            }
            Kind::Node(field) => {
                let text = value.as_str();

                match text {
                    Some("") => (field.set)(config, None),
                    Some(node) if render_node(node) => (field.set)(config, Some(node.to_owned())),
                    _ => {
                        return Err(format!(
                            "expected a render node like \"/dev/dri/renderD128\", found {value}"
                        ));
                    }
                }
            }
            Kind::Location(field) => (field.set)(config, Some(Location::read(value)?)),
            Kind::DayTime(field) => {
                let text = value.as_str().ok_or(DayTime::EXPECTED)?;
                (field.set)(config, Some(DayTime::parse(text)?));
            }
            Kind::DesktopIds(field) => {
                let list = value
                    .as_array()
                    .ok_or("expected a list of \"desktop file id\"s")?;
                let mut ids: Vec<String> = Vec::new();

                for id in list {
                    let id = id
                        .as_str()
                        .filter(|id| !id.is_empty())
                        .map(desktop)
                        .ok_or_else(|| format!("expected a \"desktop file id\", found {id}"))?;

                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }

                (field.set)(config, ids);
            }
            Kind::Words(field) => {
                let list = value.as_array().ok_or("expected a list of \"app id\"s")?;
                let mut words: Vec<String> = Vec::new();

                for word in list {
                    let word = word
                        .as_str()
                        .map(str::trim)
                        .filter(|word| !word.is_empty())
                        .ok_or_else(|| format!("expected an \"app id\", found {word}"))?;

                    if !words.iter().any(|kept| kept == word) {
                        words.push(word.to_owned());
                    }
                }

                (field.set)(config, words);
            }
            Kind::Paths(field) => {
                let list = value.as_array().ok_or("expected a list of \"path\"s")?;
                let mut paths: Vec<String> = Vec::new();

                for path in list {
                    let path = path
                        .as_str()
                        .filter(|path| !path.is_empty())
                        .map(|path| expand(path, home))
                        .ok_or_else(|| format!("expected a \"path\", found {path}"))?;

                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }

                (field.set)(config, paths);
            }
            Kind::Urls(field) => {
                let list = value.as_array().ok_or(FEEDS_EXPECTED)?;
                let mut urls: Vec<String> = Vec::new();

                for (at, url) in list.iter().enumerate() {
                    let url = url
                        .as_str()
                        .ok_or(FEEDS_EXPECTED)
                        .and_then(feed)
                        .map_err(|why| format!("entry {}: {why}", at + 1))?;

                    if !urls.contains(&url) {
                        urls.push(url);
                    }
                }

                if urls.len() > FEEDS {
                    return Err(format!("at most {FEEDS} addresses"));
                }

                (field.set)(config, urls);
            }
            Kind::AppIds(field) => {
                let table = value
                    .as_table()
                    .ok_or("expected a table of app id = \"desktop file id\"")?;
                let mut apps = (field.get)(config);

                // checked whole first, so a bad one keeps all of its file's below
                let mut given = BTreeMap::new();
                for (app_id, id) in table {
                    let id = id
                        .as_str()
                        .filter(|id| !id.is_empty())
                        .ok_or_else(|| format!("{app_id}: expected a \"desktop file id\""))?;

                    given.insert(app_id.clone(), desktop(id));
                }

                apps.extend(given);
                (field.set)(config, apps);
            }
            Kind::Gestures(field) => {
                let table = value
                    .as_table()
                    .ok_or("expected a table of name = \"kanade verb\"")?;
                let mut gestures = (field.get)(config);

                // checked whole first, so a bad one keeps all of its file's below
                let mut given = BTreeMap::new();
                for (name, verb) in table {
                    if !gesture::valid_name(name) {
                        return Err(format!("{name}: a name is {}", gesture::NAME_RULE));
                    }

                    let verb = verb
                        .as_str()
                        .ok_or_else(|| format!("{name}: expected a \"kanade verb\""))?;
                    let words = gesture::check(verb).map_err(|why| format!("{name}: {why}"))?;

                    given.insert(name.clone(), words.join(" "));
                }

                gestures.extend(given);
                (field.set)(config, gestures);
            }
            Kind::Modules(field) => {
                let table = value.as_table().ok_or("expected a table")?;
                let mut off = (field.get)(config);

                for (name, value) in table {
                    turn(&mut off, name, value)?;
                }

                (field.set)(config, off);
            }
            Kind::DeskPlaces(field) => {
                let expected = || {
                    format!(
                        "expected a table of {} = {{ x = 100, y = 200 }}",
                        quoted(DESK_FACES)
                    )
                };
                let table = value.as_table().ok_or_else(expected)?;
                let mut places = (field.get)(config);

                // checked whole first, so a bad face keeps all of its file's below
                let mut given = BTreeMap::new();
                for (face, value) in table {
                    let named = DESK_FACES
                        .iter()
                        .find(|&&known| known == face)
                        .ok_or_else(|| format!("unknown face {face:?}, {}", expected()))?;

                    given.insert(*named, Spot::read(face, value)?);
                }

                places.extend(given);
                (field.set)(config, places);
            }
            Kind::Rules(field) => (field.set)(config, Rule::read_all(value)?),
            Kind::Quicklinks(field) => {
                let mut links = quicklinks_cfg::read_all(value)?;

                // no shell is run, so a leading `~/` in a word is expanded here rather than by one
                for link in &mut links {
                    if let quicklinks_cfg::Target::Argv(argv) = &mut link.target {
                        for word in argv {
                            *word = expand(word, home);
                        }
                    }
                }

                (field.set)(config, links);
            }
            Kind::Tiles(field) => {
                let list = value
                    .as_array()
                    .ok_or("expected a list of \"tile\"s or \"tile:size\"s")?
                    .iter()
                    .map(|tile| {
                        tile.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| format!("expected a \"tile\", found {tile}"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;

                (field.set)(config, tiles::parse(&list)?);
            }
            Kind::Names(known, field) => {
                let expected = || format!("expected a list of {}", quoted(known));
                let mut names: Vec<&'static str> = Vec::new();

                for name in value.as_array().ok_or_else(expected)? {
                    let name = name.as_str().ok_or_else(expected)?;
                    let name = known
                        .iter()
                        .find(|&&known| known == name)
                        .ok_or_else(|| format!("unknown name {name:?}, {}", expected()))?;

                    if !names.contains(name) {
                        names.push(name);
                    }
                }

                (field.set)(config, names);
            }
            Kind::Argv(field) => {
                let mut argv = hooks::argv(value)?;

                // no shell is run, so only the program's own `~/` is expanded
                if let Some(program) = argv.first_mut() {
                    *program = expand(program, home);
                }

                (field.set)(config, argv);
            }
        }

        Ok(())
    }

    // the value as TOML, none for one that sets nothing, like an empty list
    pub fn value(&self, config: &Config) -> Option<Value> {
        let value = match self {
            Kind::Switch(field) => Value::Boolean((field.get)(config)),
            Kind::Millis(field) => {
                Value::Integer(i64::try_from((field.get)(config).as_millis()).ok()?)
            }
            Kind::Pixels(_, field)
            | Kind::Percent(_, field)
            | Kind::Seconds(_, field)
            | Kind::Kelvin(_, field)
            | Kind::Count(_, field) => Value::Integer(i64::from((field.get)(config))),
            Kind::Minutes(_, field) => {
                Value::Integer(i64::try_from((field.get)(config).as_secs() / 60).ok()?)
            }
            Kind::Choice(_, field) => Value::String((field.get)(config).to_owned()),
            Kind::Path(field) | Kind::Text(field) | Kind::Node(field) | Kind::PamService(field) => {
                Value::String((field.get)(config)?)
            }
            Kind::Location(field) => (field.get)(config)?.value(),
            Kind::DayTime(field) => Value::String((field.get)(config)?.to_string()),
            Kind::DesktopIds(field)
            | Kind::Paths(field)
            | Kind::Urls(field)
            | Kind::Words(field)
            | Kind::Argv(field) => {
                Value::Array((field.get)(config).into_iter().map(Value::String).collect())
            }
            Kind::AppIds(field) | Kind::Gestures(field) => Value::Table(
                (field.get)(config)
                    .into_iter()
                    .map(|(app_id, id)| (app_id, Value::String(id)))
                    .collect(),
            ),
            Kind::Modules(field) => Value::Table(
                (field.get)(config)
                    .into_iter()
                    .map(|name| (name.to_owned(), Value::Boolean(false)))
                    .collect(),
            ),
            Kind::DeskPlaces(field) => Value::Table(
                (field.get)(config)
                    .into_iter()
                    .map(|(face, spot)| (face.to_owned(), spot.value()))
                    .collect(),
            ),
            Kind::Rules(field) => {
                Value::Array((field.get)(config).iter().map(Rule::value).collect())
            }
            Kind::Quicklinks(field) => quicklinks_cfg::value(&(field.get)(config)),
            Kind::Names(_, field) => Value::Array(
                (field.get)(config)
                    .into_iter()
                    .map(|name| Value::String(name.to_owned()))
                    .collect(),
            ),
            Kind::Tiles(field) => Value::Array(
                (field.get)(config)
                    .iter()
                    .map(|placed| Value::String(placed.to_string()))
                    .collect(),
            ),
        };

        match &value {
            Value::Array(list) if list.is_empty() => None,
            Value::Table(table) if table.is_empty() => None,
            _ => Some(value),
        }
    }

    // `from`'s value into `to`
    pub(super) fn copy(&self, from: &Config, to: &mut Config) {
        match self {
            Kind::Switch(field) => field.copy(from, to),
            Kind::Millis(field) => field.copy(from, to),
            Kind::Pixels(_, field)
            | Kind::Percent(_, field)
            | Kind::Seconds(_, field)
            | Kind::Kelvin(_, field)
            | Kind::Count(_, field) => field.copy(from, to),
            Kind::Minutes(_, field) => field.copy(from, to),
            Kind::Choice(_, field) => field.copy(from, to),
            Kind::Path(field) | Kind::Text(field) | Kind::Node(field) | Kind::PamService(field) => {
                field.copy(from, to)
            }
            Kind::Location(field) => field.copy(from, to),
            Kind::DayTime(field) => field.copy(from, to),
            Kind::DesktopIds(field)
            | Kind::Paths(field)
            | Kind::Urls(field)
            | Kind::Words(field) => field.copy(from, to),
            Kind::AppIds(field) | Kind::Gestures(field) => field.copy(from, to),
            Kind::Modules(field) => field.copy(from, to),
            // an output's own places stand over the ones the layers below gave, face by face
            Kind::DeskPlaces(field) => {
                let mut places = (field.get)(to);

                places.extend((field.get)(from));
                (field.set)(to, places);
            }
            Kind::Rules(field) => field.copy(from, to),
            Kind::Quicklinks(field) => field.copy(from, to),
            Kind::Argv(field) => field.copy(from, to),
            Kind::Names(_, field) => field.copy(from, to),
            Kind::Tiles(field) => field.copy(from, to),
        }
    }

    // a table of its own keys, which a file writes as `[key]`
    pub fn table(&self) -> bool {
        matches!(
            self,
            Kind::AppIds(_) | Kind::Gestures(_) | Kind::Modules(_) | Kind::DeskPlaces(_)
        )
    }
}

pub const ISLAND: &[Setting] = &[
    Setting {
        key: "reduced_motion",
        label: "Reduce motion",
        help: "the island snaps to its new shape and fades its content; the fade is 80 ms at 100% animation speed; KANADE_REDUCED_MOTION=1 or 0 overrides it",
        kind: Kind::Switch(Field {
            get: |config| config.island.motion == Mode::Reduced,
            set: |config, reduced| {
                config.island.motion = if reduced { Mode::Reduced } else { Mode::Spring };
            },
        }),
        tail: Tail {
            hint: Some("Snap to new shapes instead of morphing"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "clock",
        label: "Clock format",
        help: "the time an idle island shows: \"24h\" (14:05) or \"12h\" (2:05 PM)",
        kind: Kind::Choice(
            Choices::labeled(&["24h", "12h"], &[("24h", "14:05"), ("12h", "2:05 PM")]),
            Field {
                get: |config| match config.clock {
                    Hours::TwentyFour => "24h",
                    Hours::Twelve => "12h",
                },
                set: |config, hours| {
                    config.clock = match hours {
                        "12h" => Hours::Twelve,
                        _ => Hours::TwentyFour,
                    };
                },
            },
        ),
        tail: Tail {
            hint: Some("How an idle Island writes the time"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timings.hover",
        label: "Peek delay",
        help: "pointer resting on a Compact island before it peeks",
        kind: Kind::Millis(Field {
            get: |config| config.island.hover,
            set: |config, hover| config.island.hover = hover,
        }),
        tail: Tail {
            hint: Some("How long the pointer rests before a Peek"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timings.expand",
        label: "Expansion",
        help: "morph to a larger form",
        kind: Kind::Millis(Field {
            get: |config| config.island.expand,
            set: |config, expand| config.island.expand = expand,
        }),
        tail: Tail {
            hint: Some("How long growing to a larger form takes"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timings.surface_change",
        label: "Content change",
        help: "one Surface replacing another, and a new track dissolving in",
        kind: Kind::Millis(Field {
            get: |config| config.island.surface_change,
            set: |config, change| config.island.surface_change = change,
        }),
        tail: Tail {
            hint: Some("How long one Surface takes to replace another"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timings.collapse",
        label: "Collapse",
        help: "morph to a smaller form",
        kind: Kind::Millis(Field {
            get: |config| config.island.collapse,
            set: |config, collapse| config.island.collapse = collapse,
        }),
        tail: Tail {
            hint: Some("How long shrinking to a smaller form takes"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timings.grace",
        label: "Leave delay",
        help: "pointer out before a Peek or Surface collapses",
        kind: Kind::Millis(Field {
            get: |config| config.island.grace,
            set: |config, grace| config.island.grace = grace,
        }),
        tail: Tail {
            hint: Some("How long the Island waits after the pointer leaves"),
            ..Tail::DEFAULT
        },
    },
    // the island's, since `workspace` reads it as well as `osd`
    Setting {
        key: "timings.osd",
        label: "Feedback duration",
        help: "the OSD, and a workspace switch on the island",
        kind: Kind::Millis(Field {
            get: |config| config.osd,
            set: |config, osd| config.osd = osd,
        }),
        tail: Tail {
            hint: Some("How long volume, brightness and workspace changes show"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "theme.palette",
        label: "Legacy palette image",
        help: "accepted from older config files; no longer changes the shell theme",
        kind: Kind::Path(Field {
            get: |config| config.palette.clone(),
            set: |config, palette| config.palette = palette,
        }),
        tail: Tail {
            hint: None,
            example: Some("\"~/Pictures/wallpaper.jpg\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "shell.mode",
        label: "Arrangement",
        help: "separate keeps the Island and Dock in their own positions; combined puts both in one shell, with apps on either side",
        kind: Kind::Choice(
            Choices::named(ShellMode::NAMES),
            Field {
                get: |config| config.shell.mode.name(),
                set: |config, name| config.shell.mode = ShellMode::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Keep the Island and Dock apart, or join them in one shell"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "shell.edge",
        label: "Combined edge",
        help: "which top or bottom edge the combined shell hangs from; stored while Separate is active",
        kind: Kind::Choice(
            Choices::named(&["top", "bottom"]),
            Field {
                get: |config| config.shell.anchor.edge.name(),
                set: |config, name| config.shell.anchor.edge = Edge::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Top or bottom edge the joined shell hangs from"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "shell.align",
        label: "Combined position",
        help: "where along that edge the combined shell sits; stored while Separate is active",
        kind: Kind::Choice(
            Choices::named(Along::NAMES),
            Field {
                get: |config| config.shell.anchor.along.name(),
                set: |config, name| config.shell.anchor.along = Along::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Where along that edge the joined shell sits"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.tone",
        label: "Color tone",
        help: "selects light or dark for Settings and all three finishes",
        kind: Kind::Choice(
            Choices::named(Tone::NAMES),
            Field {
                get: |config| config.appearance.tone.name(),
                set: |config, name| config.appearance.tone = Tone::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Light or dark for Settings, apps and all finishes"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.finish",
        label: "Finish",
        help: "\"mono\" uses wallpaper neutrals or gray with the selected accent. \"paper\" uses warm paper or charcoal with cobalt accents, independent of wallpaper and artwork. \"blur\" uses a wallpaper tint over compositor blur on niri 26.04 with ext_background_effect or Umbriel with the blur-kanade layer rule. Elsewhere the tint stays opaque",
        kind: Kind::Choice(
            Choices::named(Finish::NAMES),
            Field {
                get: |config| config.appearance.finish.name(),
                set: |config, name| config.appearance.finish = Finish::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Material for the Custom profile"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.tone_mode",
        label: "Automatic tone",
        help: "Manual uses Color tone. Schedule follows local switch times. Sun uses weather.location and falls back to Schedule without a location or daily sunrise and sunset.",
        kind: Kind::Choice(
            Choices::named(ToneMode::NAMES),
            Field {
                get: |c| c.appearance.tone_mode.name(),
                set: |c, v| c.appearance.tone_mode = ToneMode::named(v),
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.light_at",
        label: "Light at",
        help: "Local time for light mode, 07:00 if empty",
        kind: Kind::DayTime(Field {
            get: |c| c.appearance.light_at,
            set: |c, v| c.appearance.light_at = v,
        }),
        tail: Tail {
            example: Some("\"07:00\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.dark_at",
        label: "Dark at",
        help: "Local time for dark mode, 19:00 if empty",
        kind: Kind::DayTime(Field {
            get: |c| c.appearance.dark_at,
            set: |c, v| c.appearance.dark_at = v,
        }),
        tail: Tail {
            example: Some("\"19:00\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.profile",
        label: "Profile",
        help: "Studio uses balanced Mono, Notebook uses square Paper and Glass uses rounded Blur with wallpaper accents. Custom restores your finish, shape and accent.",
        kind: Kind::Choice(
            Choices::named(Profile::NAMES),
            Field {
                get: |c| c.appearance.profile.name(),
                set: |c, v| c.appearance.profile = Profile::named(v),
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.profile_mode",
        label: "Automatic profile",
        help: "Manual uses Profile. Schedule uses Light at and Dark at. Sun follows the weather location and falls back to those times.",
        kind: Kind::Choice(
            Choices::named(ToneMode::NAMES),
            Field {
                get: |c| c.appearance.profile_mode.name(),
                set: |c, v| c.appearance.profile_mode = ToneMode::named(v),
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.day_profile",
        label: "Day profile",
        help: "Profile from the light time or sunrise until night",
        kind: Kind::Choice(
            Choices::named(Profile::NAMES),
            Field {
                get: |c| c.appearance.day_profile.name(),
                set: |c, v| c.appearance.day_profile = Profile::named(v),
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.night_profile",
        label: "Night profile",
        help: "Profile from the dark time or sunset until day",
        kind: Kind::Choice(
            Choices::named(Profile::NAMES),
            Field {
                get: |c| c.appearance.night_profile.name(),
                set: |c, v| c.appearance.night_profile = Profile::named(v),
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.shape",
        label: "Corners",
        help: "In Custom, follow the finish or choose rounded, balanced or square corners",
        kind: Kind::Choice(
            Choices::named(Corners::NAMES),
            Field {
                get: |c| c.appearance.shape.name(),
                set: |c, v| c.appearance.shape = Corners::named(v),
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.opacity",
        label: "Opacity",
        help: "Surface opacity in percent",
        kind: Kind::Percent(
            Range {
                least: 50,
                most: 100,
            },
            Field {
                get: |c| c.appearance.opacity,
                set: |c, v| c.appearance.opacity = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.spacing",
        label: "Spacing",
        help: "Spacing between items as a percentage of the default",
        kind: Kind::Percent(
            Range {
                least: 80,
                most: 120,
            },
            Field {
                get: |c| c.appearance.spacing,
                set: |c, v| c.appearance.spacing = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.radius",
        label: "Corner radius",
        help: "Use 0 to follow the corner style or set a radius in pixels",
        kind: Kind::Pixels(
            Range { least: 0, most: 48 },
            Field {
                get: |c| c.appearance.radius,
                set: |c, v| c.appearance.radius = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.blur_enabled",
        label: "Background blur",
        help: "Allow background blur on supported compositors",
        kind: Kind::Switch(Field {
            get: |c| c.appearance.blur_enabled,
            set: |c, v| c.appearance.blur_enabled = v,
        }),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.accent",
        label: "Accent",
        help: "In Custom, use the finish, wallpaper or a custom color adjusted for contrast",
        kind: Kind::Choice(
            Choices::named(Accent::NAMES),
            Field {
                get: |c| c.appearance.accent.name(),
                set: |c, v| c.appearance.accent = Accent::named(v),
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.custom_accent",
        label: "Custom color",
        help: "Enter #RRGGBB for the Custom accent. Leave empty to use the finish",
        kind: Kind::Text(Field {
            get: |c| c.appearance.custom_accent.clone(),
            set: |c, v| c.appearance.custom_accent = v,
        }),
        tail: Tail {
            example: Some("\"#485BFF\""),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.surface",
        label: "Surface color",
        help: "Enter #RRGGBB or leave empty to follow the finish",
        kind: Kind::Text(Field {
            get: |c| c.appearance.surface.clone(),
            set: |c, v| c.appearance.surface = v,
        }),
        tail: Tail {
            example: Some("\"#20242A\""),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.foreground",
        label: "Text color",
        help: "Enter #RRGGBB or leave empty for automatic text color",
        kind: Kind::Text(Field {
            get: |c| c.appearance.foreground.clone(),
            set: |c, v| c.appearance.foreground = v,
        }),
        tail: Tail {
            example: Some("\"#F5F5F6\""),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.gradient_end",
        label: "Gradient end color",
        help: "Enter #RRGGBB to blend from the surface color or leave empty for a solid surface",
        kind: Kind::Text(Field {
            get: |c| c.appearance.gradient_end.clone(),
            set: |c, v| c.appearance.gradient_end = v,
        }),
        tail: Tail {
            example: Some("\"#38405A\""),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.gradient_angle",
        label: "Gradient angle",
        help: "Set the gradient direction in degrees",
        kind: Kind::Count(
            Count {
                range: Range {
                    least: 0,
                    most: 359,
                },
                unit: "°",
                expected: "whole degrees",
            },
            Field {
                get: |c| c.appearance.gradient_angle,
                set: |c, v| c.appearance.gradient_angle = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.noise",
        label: "Noise",
        help: "Adjust the amount of grain on surfaces",
        kind: Kind::Percent(
            Range {
                least: 0,
                most: 100,
            },
            Field {
                get: |c| c.appearance.noise,
                set: |c, v| c.appearance.noise = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.ambient",
        label: "Ambient light",
        help: "Adjust the strength of ambient lighting",
        kind: Kind::Percent(
            Range {
                least: 0,
                most: 100,
            },
            Field {
                get: |c| c.appearance.ambient,
                set: |c, v| c.appearance.ambient = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.app_overrides",
        label: "App tone overrides",
        help: "Set kitty, foot, luciole, browser, niri or umbriel to dark, light, inherit or off (e.g. kitty=dark,foot=off). Leave empty to clear overrides.",
        kind: Kind::Text(Field {
            get: |c| {
                (!c.appearance.app_overrides.is_empty()).then(|| c.appearance.app_overrides.clone())
            },
            set: |c, v| c.appearance.app_overrides = v.unwrap_or_default(),
        }),
        tail: Tail {
            example: Some("\"kitty=dark,foot=light\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.sync",
        label: "Sync desktop appearance",
        help: "shares the global tone, finish, accent and supported corner shapes with GTK, Qt, KDE, niri, Umbriel, Kitty, Foot, Luciole and browser chrome. Restart GTK and Qt apps after changes",
        kind: Kind::Switch(Field {
            get: |config| config.appearance.sync,
            set: |config, sync| config.appearance.sync = sync,
        }),
        tail: Tail {
            hint: Some("Match supported apps to the global appearance"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.accessibility",
        label: "Follow desktop accessibility",
        help: "follow the desktop's reduced motion and higher contrast preferences (the settings portal): the first turns reduced_motion on, the second makes the Island, Dock and Banners a solid finish, with nothing written to your files; reduced_motion = true or KANADE_REDUCED_MOTION=1 win over a desktop that does not ask, KANADE_REDUCED_MOTION=0 over one that does; the desktop is followed live while the shell runs, and turning this on or off applies at the next reload, which Settings makes, without a restart",
        kind: Kind::Switch(Field {
            get: |config| config.appearance.accessibility,
            set: |config, follow| config.appearance.accessibility = follow,
        }),
        tail: Tail {
            hint: Some("Reduce motion and raise contrast when the desktop asks"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "animation.speed",
        label: "Animation speed",
        help: "100% is unchanged; higher values are faster. Interaction delays and countdowns do not change",
        kind: Kind::Percent(
            ANIMATION_SPEED,
            Field {
                get: |config| config.animation_speed,
                set: |config, speed| config.animation_speed = speed,
            },
        ),
        tail: Tail {
            hint: Some("How fast the shell animates; 100% is the default"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.motion",
        label: "Spring character",
        help: "how the Island and Dock settle: \"bouncy\" like macOS, \"smooth\" with no overshoot, \"snappy\", or \"playful\"",
        kind: Kind::Choice(
            Choices::named(Bounce::NAMES),
            Field {
                get: |config| Bounce::of(config.island.damping).name(),
                set: |config, name| config.island.damping = Bounce::named(name).damping(),
            },
        ),
        tail: Tail {
            hint: Some("How the Island and Dock settle into place"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.font",
        label: "Font",
        help: "installed family for shell labels; unset uses Open Sauce One. A family without a static SemiBold face renders regular weights",
        kind: Kind::Text(Field {
            get: |config| config.appearance.font.clone(),
            set: |config, font| config.appearance.font = font,
        }),
        tail: Tail {
            hint: Some("Typeface for the shell's labels"),
            example: Some("\"Open Sauce One\""),
            // the runtime takes the font as the app starts
            restart: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.icon_theme",
        label: "Icon theme",
        help: "Installed icon theme to use when appearance sync is on",
        kind: Kind::Text(Field {
            get: |c| c.appearance.icon_theme.clone(),
            set: |c, v| c.appearance.icon_theme = v,
        }),
        tail: Tail {
            example: Some("\"Papirus\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.cursor_theme",
        label: "Cursor theme",
        help: "Installed cursor theme to use when appearance sync is on",
        kind: Kind::Text(Field {
            get: |c| c.appearance.cursor_theme.clone(),
            set: |c, v| c.appearance.cursor_theme = v,
        }),
        tail: Tail {
            example: Some("\"Adwaita\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.scale",
        label: "Interface size",
        help: "the size of everything Kanade draws, on top of each output's own scale: 100% is unchanged, 125% a quarter larger. Windows already open keep their size; the lock screen is not scaled",
        kind: Kind::Percent(
            UI_SCALE,
            Field {
                get: |config| config.appearance.scale,
                set: |config, scale| config.appearance.scale = scale,
            },
        ),
        tail: Tail {
            hint: Some("Make the whole shell smaller or larger; 100% is the default"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.edge",
        label: "Edge",
        help: "the edge of the screen the Island hangs from",
        kind: Kind::Choice(
            Choices::named(Edge::NAMES),
            Field {
                get: |config| config.island_place.anchor.edge.name(),
                set: |config, name| config.island_place.anchor.edge = Edge::named(name),
            },
        ),
        tail: Tail {
            hint: None,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.align",
        label: "Side",
        help: "where along its edge the Island sits",
        kind: Kind::Choice(
            Choices::named(Along::NAMES),
            Field {
                get: |config| config.island_place.anchor.along.name(),
                set: |config, name| config.island_place.anchor.along = Along::named(name),
            },
        ),
        tail: Tail {
            hint: None,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.layout",
        label: "Island layout",
        help: "Choose automatic, compact or expanded layout for the Island",
        kind: Kind::Choice(
            Choices::named(&["auto", "compact", "expanded"]),
            Field {
                get: |c| c.island_layout,
                set: |c, v| c.island_layout = v,
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "island.width",
        label: "Largest width",
        help: "how wide the Surfaces with a list grow, as their content asks",
        kind: Kind::Pixels(
            Largest::WIDTH,
            Field {
                get: |config| config.largest.width,
                set: |config, px| config.largest.width = px,
            },
        ),
        tail: Tail {
            hint: Some("How wide a list Surface can grow"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.height",
        label: "Largest height",
        help: "how tall the Surfaces with a list grow, as their content asks",
        kind: Kind::Pixels(
            Largest::HEIGHT,
            Field {
                get: |config| config.largest.height,
                set: |config, px| config.largest.height = px,
            },
        ),
        tail: Tail {
            hint: Some("How tall a list Surface can grow"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.autohide",
        label: "Hide at Rest",
        help: "an idle Island slides past its edge, back as the pointer touches the edge under it or anything shows",
        kind: Kind::Switch(Field {
            get: |config| config.island_place.autohide,
            set: |config, on| config.island_place.autohide = on,
        }),
        tail: Tail {
            hint: Some("Slide away while idle, back at the screen edge"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.reserve",
        label: "Keep windows clear",
        help: "windows keep off the Island's strip of the screen, unless it autohides; off, it floats over them",
        kind: Kind::Switch(Field {
            get: |config| config.island_place.reserve,
            set: |config, on| config.island_place.reserve = on,
        }),
        tail: Tail {
            hint: Some("Keep windows out from under the Island"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.wheel",
        label: "Wheel sets the volume",
        help: "the wheel over the Island sets the volume while it shows Media or the volume; over anything else it does nothing",
        kind: Kind::Switch(Field {
            get: |config| config.island_wheel,
            set: |config, on| config.island_wheel = on,
        }),
        tail: Tail {
            hint: Some("Scroll over the Island to set the volume"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.device_events",
        label: "Device events",
        help: "a Bluetooth device connecting or going, the charger plugged in or out, a new sound output and a Wi-Fi network joined show on the Island for a moment, each while its Module is on",
        kind: Kind::Switch(Field {
            get: |config| config.device_events,
            set: |config, on| config.device_events = on,
        }),
        tail: Tail {
            hint: Some("Show a device connecting or a charger plugged in"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "bar.on",
        label: "Bar",
        help: "draw the Island's small forms as a bar along its edge: the time and date leading, the battery and capture dots trailing, instead of a pill around its content; along a left or right edge it stays upright",
        kind: Kind::Switch(Field {
            get: |config| config.bar.on,
            set: |config, on| config.bar.on = on,
        }),
        tail: Tail {
            hint: Some("Draw the Island as a bar along its edge"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "bar.width",
        label: "Bar length",
        help: "how much of the output's width the bar spans",
        kind: Kind::Percent(
            Bar::WIDTH,
            Field {
                get: |config| config.bar.width,
                set: |config, width| config.bar.width = width,
            },
        ),
        tail: Tail {
            hint: Some("How far across the screen the bar reaches"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "rest.clock",
        label: "Clock at Rest",
        help: "an idle Island shows the time; with it and the battery off, the Island hides as it does with autohide",
        kind: Kind::Switch(Field {
            get: |config| config.rest.clock,
            set: |config, on| config.rest.clock = on,
        }),
        tail: Tail {
            hint: Some("Show the time while idle"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "rest.battery",
        label: "Battery at Rest",
        help: "an idle Island shows the battery's percent after the time",
        kind: Kind::Switch(Field {
            get: |config| config.rest.battery,
            set: |config, on| config.rest.battery = on,
        }),
        tail: Tail {
            hint: Some("Show the battery after the time"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "rest.peek.battery",
        label: "Battery in the clock's Peek",
        help: "the time's Peek shows the battery's percent beside the time, where an autohidden Island is seen",
        kind: Kind::Switch(Field {
            get: |config| config.rest.peek_battery,
            set: |config, on| config.rest.peek_battery = on,
        }),
        tail: Tail {
            hint: Some("Show the battery in the time's Peek"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "rest.peek.weather",
        label: "Weather in the clock's Peek",
        help: "the time's Peek shows the weather beside the date",
        kind: Kind::Switch(Field {
            get: |config| config.rest.weather,
            set: |config, on| config.rest.weather = on,
        }),
        tail: Tail {
            hint: Some("Show the weather beside the date"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "rest.peek.agenda",
        label: "Agenda in the clock's Peek",
        help: "the time's Peek shows the next event beside the date",
        kind: Kind::Switch(Field {
            get: |config| config.rest.agenda,
            set: |config, on| config.rest.agenda = on,
        }),
        tail: Tail {
            hint: Some("Show the next event beside the date"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "privacy.indicators",
        label: "Capture indicators",
        help: "dots at the Island's trailing end while a microphone, camera or screen cast is in use, and the apps named in Controls, with whether a cast captures a window or a screen; not shown over a fullscreen window",
        kind: Kind::Switch(Field {
            get: |config| config.privacy_indicators,
            set: |config, on| config.privacy_indicators = on,
        }),
        tail: Tail {
            hint: Some("Mark a microphone, camera or screen cast in use"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "clipboard.exclude",
        label: "Exclude from clipboard history",
        help: "Skip text containing any of these comma-separated phrases, ignoring case",
        kind: Kind::Text(Field {
            get: |c| c.clipboard_exclude.clone(),
            set: |c, v| c.clipboard_exclude = v,
        }),
        tail: Tail {
            example: Some("\"private, confidential\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "banners.entrance",
        label: "Banner entrance",
        help: "how a Banner comes in: \"morph\" out from under the Island, \"drop\" from the edge, or \"fade\"",
        kind: Kind::Choice(
            Choices::named(Entrance::NAMES),
            Field {
                get: |config| config.entrance.name(),
                set: |config, name| config.entrance = Entrance::named(name),
            },
        ),
        tail: Tail {
            hint: Some("How a Banner arrives"),
            ..Tail::DEFAULT
        },
    },
    // the island's, since it cannot be turned off
    Setting {
        key: "modules",
        label: "Modules",
        help: "every Module is on unless set to false here; idle, dictation and screen-time are off unless set to true",
        kind: Kind::Modules(Field {
            get: |config| config.off.clone(),
            set: |config, off| config.off = off,
        }),
        tail: Tail {
            hint: None,
            // the runtime registers windows only at start
            restart: true,
            ..Tail::DEFAULT
        },
    },
];

pub const NOTIFICATIONS: &[Setting] = &[
    Setting {
        key: "notifications.sound",
        label: "Notification sounds",
        help: "a notification arriving plays the sound it names, else a default, through pw-play or canberra-gtk-play; never under Do Not Disturb",
        kind: Kind::Switch(Field {
            get: |config| config.notification_sound,
            set: |config, on| config.notification_sound = on,
        }),
        tail: Tail {
            hint: Some("Play a sound for each notification"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.fullscreen_silence",
        label: "Silence in fullscreen",
        help: "while a fullscreen window covers the focused output, a non-Critical Banner waits and no notification sound plays; a Critical one, and one a rule lets bypass Do Not Disturb, still shows; waiting Banners show when it no longer covers, without the sound again",
        kind: Kind::Switch(Field {
            get: |config| config.notification_fullscreen_silence,
            set: |config, on| config.notification_fullscreen_silence = on,
        }),
        tail: Tail {
            hint: Some("Hold quiet Banners while a fullscreen window covers the focused output"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.sound_file",
        label: "Default sound",
        help: "the sound of a notification whose sender and urgency name none: an absolute file path (a leading ~/ is your home) or a freedesktop sound name; unset plays message-new-instant, and a missing file is noted and replaced by it",
        kind: Kind::Path(Field {
            get: |config| config.notification_sounds.file.clone(),
            set: |config, file| config.notification_sounds.file = file,
        }),
        tail: Tail {
            hint: Some("Sound file or name; empty for the default"),
            example: Some("\"~/Music/ding.oga\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.sound_volume",
        label: "Sound volume",
        help: "the volume of a notification sound, for that sound alone and never the system volume; 0 plays none, and a rule's volume goes over it",
        kind: Kind::Percent(
            SOUND_VOLUME,
            Field {
                get: |config| config.notification_sounds.volume,
                set: |config, volume| config.notification_sounds.volume = volume,
            },
        ),
        tail: Tail {
            hint: Some("Volume of notification sounds"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.sound_low",
        label: "Low urgency sound",
        help: "the sound of a Low notification whose sender names none: a file, a freedesktop sound name or \"off\"; unset follows sound_file",
        kind: Kind::Path(Field {
            get: |config| config.notification_sounds.low.clone(),
            set: |config, sound| config.notification_sounds.low = sound,
        }),
        tail: Tail {
            hint: None,
            example: Some("\"off\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.sound_normal",
        label: "Normal urgency sound",
        help: "the sound of a Normal notification whose sender names none: a file, a freedesktop sound name or \"off\"; unset follows sound_file",
        kind: Kind::Path(Field {
            get: |config| config.notification_sounds.normal.clone(),
            set: |config, sound| config.notification_sounds.normal = sound,
        }),
        tail: Tail {
            hint: None,
            example: Some("\"message-new-instant\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.sound_critical",
        label: "Critical urgency sound",
        help: "the sound of a Critical notification whose sender names none: a file, a freedesktop sound name or \"off\"; unset follows sound_file; never under Do Not Disturb",
        kind: Kind::Path(Field {
            get: |config| config.notification_sounds.critical.clone(),
            set: |config, sound| config.notification_sounds.critical = sound,
        }),
        tail: Tail {
            hint: None,
            example: Some("\"~/Music/alarm.oga\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.rules",
        label: "Notification rules",
        help: "per app: the first rule whose app, desktop_entry, category and summary piece all match, ignoring case, sets banner, history, sound (false, a file or a sound name), volume (%), bypass_dnd, timeout (ms) and urgency",
        kind: Kind::Rules(Field {
            get: |config| config.notification_rules.clone(),
            set: |config, rules| config.notification_rules = rules,
        }),
        tail: Tail {
            hint: None,
            example: Some(
                "[{ app = \"Slack\", banner = false }, { summary = \"battery\", bypass_dnd = true }]",
            ),
            ..Tail::DEFAULT
        },
    },
];

pub const OSD: &[Setting] = &[Setting {
    key: "osd.layout",
    label: "Keyboard layout switch",
    help: "a keyboard layout switch shows as an OSD, with two or more layouts",
    kind: Kind::Switch(Field {
        get: |config| config.osd_layout,
        set: |config, on| config.osd_layout = on,
    }),
    tail: Tail {
        hint: Some("Show a keyboard layout switch"),
        ..Tail::DEFAULT
    },
}];

// the corner of an output a Desk widget stands in
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

impl Corner {
    pub const NAMES: &[&str] = &["top-left", "top-right", "bottom-left", "bottom-right"];

    pub fn name(self) -> &'static str {
        match self {
            Corner::TopLeft => "top-left",
            Corner::TopRight => "top-right",
            Corner::BottomLeft => "bottom-left",
            Corner::BottomRight => "bottom-right",
        }
    }

    pub fn named(name: &str) -> Corner {
        match name {
            "top-left" => Corner::TopLeft,
            "top-right" => Corner::TopRight,
            "bottom-left" => Corner::BottomLeft,
            _ => Corner::BottomRight,
        }
    }

    pub fn top(self) -> bool {
        matches!(self, Corner::TopLeft | Corner::TopRight)
    }

    pub fn left(self) -> bool {
        matches!(self, Corner::TopLeft | Corner::BottomLeft)
    }
}

// the Desk's faces, as `desk.place` names them, in the order the corner stack draws them
pub const DESK_FACES: &[&str] = &["clock", "weather", "agenda", "notes", "media"];

// where a Desk face stands on one output: its top left corner, in whole logical pixels from the
// output's own. A face given none stands in the corner stack
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub x: i32,
    pub y: i32,
    pub size: Option<(u32, u32)>,
}

impl Spot {
    // as far from an output's corner as a place may be, which is past any output's size
    const FAR: i64 = 100_000;

    pub fn new(x: i32, y: i32) -> Self {
        Spot { x, y, size: None }
    }

    fn read(face: &str, value: &Value) -> Result<Self, String> {
        let table = value
            .as_table()
            .ok_or_else(|| format!("{face}: expected {{ x = 100, y = 200 }}"))?;
        let whole = |key: &str| {
            table
                .get(key)
                .and_then(Value::as_integer)
                .filter(|at| (-Self::FAR..=Self::FAR).contains(at))
                .map(|at| at as i32)
                .ok_or_else(|| {
                    format!(
                        "{face}: expected {key} as whole px, {}-{} away",
                        -Self::FAR,
                        Self::FAR
                    )
                })
        };
        let (x, y) = (whole("x")?, whole("y")?);

        if let Some(key) = table
            .keys()
            .find(|key| !matches!(key.as_str(), "x" | "y" | "width" | "height"))
        {
            return Err(format!("{face}: unknown dimension or coordinate {key}"));
        }
        let mut spot = Self::new(x, y);
        if table.contains_key("width") || table.contains_key("height") {
            let dimension = |key: &str| {
                table
                    .get(key)
                    .and_then(Value::as_integer)
                    .filter(|v| (1..=Self::FAR).contains(v))
                    .map(|v| v as u32)
                    .ok_or_else(|| {
                        format!("{face}: expected {key} in whole px from 1 to {}", Self::FAR)
                    })
            };
            spot.size = Some((dimension("width")?, dimension("height")?));
        }
        Ok(spot)
    }

    pub fn value(self) -> Value {
        let mut table = toml::Table::new();

        table.insert(String::from("x"), Value::Integer(i64::from(self.x)));
        table.insert(String::from("y"), Value::Integer(i64::from(self.y)));
        if let Some((width, height)) = self.size {
            table.insert(String::from("width"), Value::Integer(i64::from(width)));
            table.insert(String::from("height"), Value::Integer(i64::from(height)));
        }

        Value::Table(table)
    }
}

pub const DESK: &[Setting] = &[
    Setting {
        key: "desk.clock",
        label: "Desk clock",
        help: "the time and date in large plain text on the desktop, under every window, one per output; the clock itself takes no click",
        kind: Kind::Switch(Field {
            get: |config| config.desk_clock,
            set: |config, on| config.desk_clock = on,
        }),
        tail: Tail {
            hint: Some("Show a clock on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.clock_corner",
        label: "Desk clock corner",
        help: "the corner of the output the Desk stands in",
        kind: Kind::Choice(
            Choices::named(Corner::NAMES),
            Field {
                get: |config| config.desk_clock_corner.name(),
                set: |config, name| config.desk_clock_corner = Corner::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Where the Desk stands"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.media",
        label: "Desk media buttons",
        help: "previous, play or pause and next buttons for the player on the desktop, under every window, one set per output; only the buttons take the pointer; needs the media Module",
        kind: Kind::Switch(Field {
            get: |config| config.desk_media,
            set: |config, on| config.desk_media = on,
        }),
        tail: Tail {
            hint: Some("Show media buttons on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.weather",
        label: "Desk weather",
        help: "the temperature and condition on the desktop, from the forecast already fetched; nothing while the weather Module is off or there is no forecast; takes no click",
        kind: Kind::Switch(Field {
            get: |config| config.desk_weather,
            set: |config, on| config.desk_weather = on,
        }),
        tail: Tail {
            hint: Some("Show the weather on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.agenda",
        label: "Desk agenda",
        help: "the next event's time on the desktop, from the calendar; nothing while the calendar Module is off or there is no event; takes no click",
        kind: Kind::Switch(Field {
            get: |config| config.desk_agenda,
            set: |config, on| config.desk_agenda = on,
        }),
        tail: Tail {
            hint: Some("Show the next event's time on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.agenda_titles",
        label: "Desk agenda titles",
        help: "the next event's title on the Desk agenda; off, the line is the time and the countdown; the title only when this is on",
        kind: Kind::Switch(Field {
            get: |config| config.desk_agenda_titles,
            set: |config, on| config.desk_agenda_titles = on,
        }),
        tail: Tail {
            hint: Some("Show event titles on the Desk"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.media_titles",
        label: "Desk media titles",
        help: "the playing track's title and artist on the desktop; off, neither is shown, and the player is not read for them; needs the media Module",
        kind: Kind::Switch(Field {
            get: |config| config.desk_media_titles,
            set: |config, on| config.desk_media_titles = on,
        }),
        tail: Tail {
            hint: Some("Show the track title and artist on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.notes",
        label: "Desk notes",
        help: "your notes on the desktop, newest last, in $XDG_STATE_HOME/kanade/desk-notes; a click on the card types into it in place and Escape keeps it; off, the card is not drawn and the file is not read",
        kind: Kind::Switch(Field {
            get: |config| config.desk_notes,
            set: |config, on| config.desk_notes = on,
        }),
        tail: Tail {
            hint: Some("Show notes you can type on the desktop"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "desk.place",
        label: "Desk face places",
        help: "set x and y in pixels from the output’s top left, optionally with width and height, for clock, weather, agenda, media or notes. Drag the bar to move a face or the diagonal grip to resize it",
        kind: Kind::DeskPlaces(Field {
            get: |config| config.desk_place.clone(),
            set: |config, place| config.desk_place = place,
        }),
        tail: Tail {
            hint: None,
            example: Some("{ clock = { x = 40, y = 40 } }"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
];

pub const WINDOWS: &[Setting] = &[Setting {
    key: "windows.apps",
    label: "App matching",
    help: "app id = the .desktop file it belongs to, where Kanade's guess is wrong",
    kind: Kind::AppIds(Field {
        get: |config| config.apps.clone(),
        set: |config, apps| config.apps = apps,
    }),
    tail: Tail {
        hint: Some("Name the .desktop file of an app Kanade mismatches"),
        example: Some("{ jetbrains-idea = \"intellij-idea-ultimate-edition\" }"),
        ..Tail::DEFAULT
    },
}];

pub const GESTURES: &[Setting] = &[Setting {
    key: "gestures",
    label: "Gestures",
    help: "gesture name = the Kanade verb it runs, like \"island collapse\"; record a gesture with `kanade gesture record <name>`; never a program, which a hook or a verb of yours runs; file only",
    kind: Kind::Gestures(Field {
        get: |config| config.gestures.clone(),
        set: |config, gestures| config.gestures = gestures,
    }),
    tail: Tail {
        hint: None,
        example: Some("{ circle = \"launcher open\", check = \"island collapse\" }"),
        ..Tail::DEFAULT
    },
}];

pub const DOCK: &[Setting] = &[
    Setting {
        key: "dock.pinned",
        label: "Pinned apps",
        help: ".desktop file ids, in the Dock's order",
        kind: Kind::DesktopIds(Field {
            get: |config| config.pinned.clone(),
            set: |config, pinned| config.pinned = pinned,
        }),
        tail: Tail {
            hint: None,
            example: Some("[\"firefox\", \"kitty\"]"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.edge",
        label: "Edge",
        help: "the edge of the screen the Dock sits on; beside the Island, on its edge and side or either centered, it sits further in than the Island; wherever the Island grows over it, as an open Surface, it steps aside and fades back as the Island closes",
        kind: Kind::Choice(
            Choices::named(Edge::NAMES),
            Field {
                get: |config| config.dock_place.anchor.edge.name(),
                set: |config, name| config.dock_place.anchor.edge = Edge::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Which screen edge the Dock sits on"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.align",
        label: "Side",
        help: "where along its edge the Dock sits",
        kind: Kind::Choice(
            Choices::named(Along::NAMES),
            Field {
                get: |config| config.dock_place.anchor.along.name(),
                set: |config, name| config.dock_place.anchor.along = Along::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Where along its edge the Dock sits"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.autohide",
        label: "Hide until needed",
        help: "the Dock hides until the pointer touches the edge under it; beside the Island it always shows, as the pointer could not reach past the Island; merged with it, it folds into the Island as `merge = \"fold\"` does",
        kind: Kind::Switch(Field {
            get: |config| config.dock_place.autohide,
            set: |config, on| config.dock_place.autohide = on,
        }),
        tail: Tail {
            hint: Some("Hide until the pointer touches the edge"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.reserve",
        label: "Keep windows clear",
        help: "windows keep off the Dock's strip of the screen, unless it autohides; off, it floats over them",
        kind: Kind::Switch(Field {
            get: |config| config.dock_place.reserve,
            set: |config, on| config.dock_place.reserve = on,
        }),
        tail: Tail {
            hint: Some("Keep windows out from under the Dock"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.magnification",
        label: "Magnification",
        help: "how much an icon grows under the pointer, its neighbors less",
        kind: Kind::Choice(
            Choices::named(Magnify::NAMES),
            Field {
                get: |config| config.magnify.name(),
                set: |config, name| config.magnify = Magnify::named(name),
            },
        ),
        tail: Tail {
            hint: Some("How much an icon grows under the pointer"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.size",
        label: "Icon size",
        help: "how big the icons are at rest; the gaps between and how far the swell under the pointer reaches grow with them",
        kind: Kind::Choice(
            Choices::named(DockSize::NAMES),
            Field {
                get: |config| config.dock_size.name(),
                set: |config, name| config.dock_size = DockSize::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Icon size at rest"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.merge",
        label: "Join the Island",
        help: "how the Dock and the Island join where they share an edge and a side, along a top or bottom edge: crown, the Island rising from the Dock's middle; keystone, the Island the Dock's middle piece; fold, the Dock unfolding out of the Island under the pointer; off, the Dock beside the Island, further in",
        kind: Kind::Choice(
            Choices::named(Merge::NAMES),
            Field {
                get: |config| config.merge.name(),
                set: |config, name| config.merge = Merge::named(name),
            },
        ),
        tail: Tail {
            hint: Some("How the Dock joins the Island on a shared edge"),
            ..Tail::DEFAULT
        },
    },
];

pub const WALLPAPER: &[Setting] = &[
    Setting {
        key: "wallpaper.directory",
        label: "Wallpaper folder",
        help: "the images the Wallpapers Surface shows, else ~/Pictures/Wallpapers; an empty folder is filled once from the Favorites list at https://github.com/ItsTerm1n4l/Wallpapers",
        kind: Kind::Path(Field {
            get: |config| config.wallpapers.clone(),
            set: |config, wallpapers| config.wallpapers = wallpapers,
        }),
        tail: Tail {
            hint: Some("Images the Wallpapers Surface shows"),
            example: Some("\"~/Pictures/Wallpapers\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "wallpaper.density",
        label: "Wallpaper gallery density",
        help: "Thumbnail size in the wallpaper picker",
        kind: Kind::Choice(
            Choices::named(&["compact", "balanced", "large"]),
            Field {
                get: |config| config.wallpaper_density,
                set: |config, name| config.wallpaper_density = name,
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "wallpaper.collections",
        label: "Wallpaper collections",
        help: "Local TOML file listing wallpaper collections",
        kind: Kind::Path(Field {
            get: |c| c.wallpaper_collections.clone(),
            set: |c, v| c.wallpaper_collections = v,
        }),
        tail: Tail {
            example: Some("\"~/Pictures/collections.toml\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "wallpaper.per_monitor",
        label: "Wallpaper per monitor",
        help: "on, a wallpaper picked in the shell (the Wallpapers Surface, `kanade wallpaper shuffle`) is set on that monitor alone; off, on every monitor. `kanade wallpaper set --output` names one either way",
        kind: Kind::Switch(Field {
            get: |config| config.wallpaper_per_monitor,
            set: |config, on| config.wallpaper_per_monitor = on,
        }),
        tail: Tail {
            hint: Some("Pick a wallpaper for each monitor, or one for all"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "wallpaper.transition",
        label: "Transition",
        help: "contagion, outline, ripple, liquid, ink, pixelate, burn and depth animate in Kanade. For awww transitions, \"simple\" fades at its own pace, \"fade\" fades, \"wipe\" sweeps across, \"grow\" opens a circle and \"outer\" closes one, from the tile chosen on the Wallpapers Surface, else the middle, and \"random\" lets awww pick one each time",
        kind: Kind::Choice(
            Choices::named(Transition::KINDS),
            Field {
                get: |config| config.transition.kind,
                set: |config, kind| config.transition.kind = kind,
            },
        ),
        tail: Tail {
            hint: Some("How the wallpaper changes to a new image"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "wallpaper.moving",
        label: "Moving wallpapers",
        help: "on, a moving image or video picked as the wallpaper is drawn by Kanade, at the speed it was made at, and pauses while the session is locked, the compositor's overview is open or a fullscreen or maximized window covers its monitor; off, awww shows such a file as its first picture",
        kind: Kind::Switch(Field {
            get: |config| config.wallpaper_moving,
            set: |config, on| config.wallpaper_moving = on,
        }),
        tail: Tail {
            hint: Some("Play animated GIFs, APNGs and local videos"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "wallpaper.parallax",
        label: "Wallpaper parallax",
        help: "shift the wallpaper to give the desktop a sense of depth",
        kind: Kind::Switch(Field {
            get: |config| config.wallpaper_parallax,
            set: |config, on| config.wallpaper_parallax = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "wallpaper.gradient",
        label: "Wallpaper gradient",
        help: "shade the wallpaper with a color gradient",
        kind: Kind::Switch(Field {
            get: |config| config.wallpaper_gradient,
            set: |config, on| config.wallpaper_gradient = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "wallpaper.glow",
        label: "Wallpaper glow",
        help: "add a soft glow to the wallpaper",
        kind: Kind::Switch(Field {
            get: |config| config.wallpaper_glow,
            set: |config, on| config.wallpaper_glow = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "wallpaper.transition_duration",
        label: "Transition length",
        help: "how long a transition other than \"simple\" takes",
        kind: Kind::Millis(Field {
            get: |config| config.transition.duration,
            set: |config, duration| config.transition.duration = duration,
        }),
        tail: Tail {
            hint: Some("How long a transition takes"),
            ..Tail::DEFAULT
        },
    },
];

pub const TIMER: &[Setting] = &[
    Setting {
        key: "timer.pomodoro.work",
        label: "Focus",
        help: "how long a pomodoro's focus lasts, unless `kanade timer pomodoro` says",
        kind: Kind::Count(
            Pomodoro::MINUTES,
            Field {
                get: |config| config.pomodoro.work,
                set: |config, minutes| config.pomodoro.work = minutes,
            },
        ),
        tail: Tail {
            hint: Some("Length of a focus round"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timer.pomodoro.break",
        label: "Break",
        help: "how long the break after a focus lasts",
        kind: Kind::Count(
            Pomodoro::MINUTES,
            Field {
                get: |config| config.pomodoro.short,
                set: |config, minutes| config.pomodoro.short = minutes,
            },
        ),
        tail: Tail {
            hint: Some("Break after a focus round"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timer.pomodoro.long_break",
        label: "Long break",
        help: "how long the break after the last round's focus lasts",
        kind: Kind::Count(
            Pomodoro::MINUTES,
            Field {
                get: |config| config.pomodoro.long,
                set: |config, minutes| config.pomodoro.long = minutes,
            },
        ),
        tail: Tail {
            hint: Some("Break after the last round"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timer.pomodoro.rounds",
        label: "Rounds",
        help: "how many focus rounds come before a long break",
        kind: Kind::Count(
            Pomodoro::ROUNDS,
            Field {
                get: |config| config.pomodoro.rounds,
                set: |config, rounds| config.pomodoro.rounds = rounds,
            },
        ),
        tail: Tail {
            hint: Some("Focus rounds before the long break"),
            ..Tail::DEFAULT
        },
    },
];

pub const CALENDAR: &[Setting] = &[
    Setting {
        key: "calendar.week_start",
        label: "First day of the week",
        help: "Start each calendar row on Monday or Sunday",
        kind: Kind::Choice(
            Choices::named(&["monday", "sunday"]),
            Field {
                get: |config| config.week_start,
                set: |config, name| config.week_start = name,
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "calendar.paths",
        label: "Calendar files",
        help: "iCalendar (.ics) files and directories of them, read recursively, else \
           $XDG_DATA_HOME/calendars",
        kind: Kind::Paths(Field {
            get: |config| config.calendars.clone(),
            set: |config, calendars| config.calendars = calendars,
        }),
        tail: Tail {
            hint: Some("Calendar files and folders to read"),
            example: Some("[\"~/.local/share/calendars\", \"~/Documents/holidays.ics\"]"),
            ..Tail::DEFAULT
        },
    },
];

// the longest lead `calendar.reminder` takes, a week
pub const REMINDER: Range = Range {
    least: 0,
    most: 7 * 24 * 60,
};

pub const REMINDERS: &[Setting] = &[Setting {
    key: "calendar.reminder",
    label: "Default reminder",
    help: "minutes before a timed event with no reminders of its own to remind of it, 0 for none",
    kind: Kind::Minutes(
        REMINDER,
        Field {
            get: |config| Duration::from_secs(u64::from(config.reminder) * 60),
            set: |config, lead| {
                config.reminder = u32::try_from(lead.as_secs() / 60).unwrap_or(u32::MAX)
            },
        },
    ),
    tail: Tail {
        hint: Some("Minutes ahead to remind of an event; 0 for none"),
        ..Tail::DEFAULT
    },
}];

// how many feeds `calendar.subscriptions` takes
pub const FEEDS: usize = 16;

pub(super) const FEEDS_EXPECTED: &str = "expected a list of https:// or webcal:// addresses";

// how often a feed is fetched: from half an hour to a day
pub const SUBSCRIPTION_INTERVAL: Range = Range {
    least: 30,
    most: 24 * 60,
};

pub const SUBSCRIPTIONS: &[Setting] = &[
    Setting {
        key: "calendar.subscriptions",
        label: "Subscriptions",
        help: "https:// (or webcal://) addresses of public iCalendar feeds, fetched into read-only \
               calendars; an address may hold a secret, so none is logged or shown",
        kind: Kind::Urls(Field {
            get: |config| config.subscriptions.clone(),
            set: |config, urls| config.subscriptions = urls,
        }),
        tail: Tail {
            hint: Some("Add a calendar feed address, then Enter"),
            example: Some(
                "[\"https://example.org/holidays.ics\", \"webcal://example.org/team.ics\"]",
            ),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "calendar.subscription_interval",
        label: "Subscription interval",
        help: "minutes between fetches of each subscription, at least 30",
        kind: Kind::Minutes(
            SUBSCRIPTION_INTERVAL,
            Field {
                get: |config| Duration::from_secs(u64::from(config.subscription_interval) * 60),
                set: |config, every| {
                    config.subscription_interval =
                        u32::try_from(every.as_secs() / 60).unwrap_or(u32::MAX)
                },
            },
        ),
        tail: Tail {
            hint: Some("Minutes between fetches of a feed"),
            ..Tail::DEFAULT
        },
    },
];

pub const WEATHER: &[Setting] = &[
    Setting {
        key: "weather.location",
        label: "Location",
        help: "where the weather is for, as [latitude, longitude] in degrees, north and east \
               positive; unset fetches nothing. Settings finds it from a place name",
        kind: Kind::Location(Field {
            get: |config| config.location,
            set: |config, location| config.location = location,
        }),
        tail: Tail {
            hint: Some("Latitude and longitude the weather is for"),
            example: Some("[52.52, 13.41]"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "weather.place",
        label: "Place name",
        help: "the location's name, which the Weather Surface shows",
        kind: Kind::Text(Field {
            get: |config| config.place.clone(),
            set: |config, place| config.place = place,
        }),
        tail: Tail {
            hint: Some("Name the Weather Surface shows"),
            example: Some("\"Berlin\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "weather.units",
        label: "Units",
        help: "°C and km/h, or °F and mph",
        kind: Kind::Choice(
            Choices::labeled(
                &["metric", "imperial"],
                &[
                    ("metric", "\u{00b0}C \u{00b7} km/h"),
                    ("imperial", "\u{00b0}F \u{00b7} mph"),
                ],
            ),
            Field {
                get: |config| match config.units {
                    Units::Metric => "metric",
                    Units::Imperial => "imperial",
                },
                set: |config, units| {
                    config.units = match units {
                        "imperial" => Units::Imperial,
                        _ => Units::Metric,
                    };
                },
            },
        ),
        tail: Tail {
            hint: Some("Metric or imperial"),
            ..Tail::DEFAULT
        },
    },
];

pub const MEDIA: &[Setting] = &[
    Setting {
        key: "media.artwork_shape",
        label: "Artwork shape",
        help: "Album artwork in the full media player",
        kind: Kind::Choice(
            Choices::labeled(
                &["theme", "square", "rounded", "circle"],
                &[("theme", "Theme default")],
            ),
            Field {
                get: |config| config.artwork_shape,
                set: |config, name| config.artwork_shape = name,
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "media.visualizer",
        label: "Media visualizer",
        help: "what moves beside a playing track",
        kind: Kind::Choice(
            Choices::named(Visualizer::NAMES),
            Field {
                get: |config| config.visualizer.name(),
                set: |config, name| config.visualizer = Visualizer::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What moves beside a playing track"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "media.lyrics",
        label: "Synced lyrics",
        help: "the current line of a playing track's synced lyrics on the Media Surface, from a .lrc file beside a local track, or also from LRCLIB, which is told the track's title, artist, album and length",
        kind: Kind::Choice(
            Choices::named(LyricsSource::NAMES),
            Field {
                get: |config| config.lyrics.name(),
                set: |config, name| config.lyrics = LyricsSource::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Show the current lyric line; lrclib asks the internet"),
            ..Tail::DEFAULT
        },
    },
];

pub const UI: &[Setting] = &[Setting {
    key: "ui.describe",
    label: "UI tree",
    help: "what `kanade ui describe` says of the windows, and so what an agent or script can read: \"structure\" is roles, names, states and places with every label and value `<redacted>`; \"content\" adds what notifications, the clipboard, the calendar and lyrics show (never a password), for debugging on this machine; \"off\" refuses `kanade ui` entirely",
    kind: Kind::Choice(
        Choices::named(UiDescribe::NAMES),
        Field {
            get: |config| config.ui_describe.name(),
            set: |config, name| config.ui_describe = UiDescribe::named(name),
        },
    ),
    tail: Tail {
        hint: Some("What the UI tree says; content shows notification and clipboard text"),
        ..Tail::DEFAULT
    },
}];

pub const LAUNCHER: &[Setting] = &[
    Setting {
        key: "launcher.actions",
        label: "App actions",
        help: "an app's own actions, like a browser's New Private Window, are rows of the Launcher once two letters are typed",
        kind: Kind::Switch(Field {
            get: |config| config.launcher_actions,
            set: |config, on| config.launcher_actions = on,
        }),
        tail: Tail {
            hint: Some("List an app's own actions in the Launcher"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "launcher.commands",
        label: "Commands",
        help: "Kanade's own commands, like Toggle Caffeine or Screenshot Area, are rows of the Launcher once two letters of their name are typed; pressing one runs it",
        kind: Kind::Switch(Field {
            get: |config| config.launcher_commands,
            set: |config, on| config.launcher_commands = on,
        }),
        tail: Tail {
            hint: Some("List Kanade's own commands in the Launcher"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "launcher.style",
        label: "Where it opens",
        help: "\"island\" opens the Launcher in the Island's own body; \"detached\" opens it in a window of its own, centred on the focused output",
        kind: Kind::Choice(
            Choices::labeled(
                LauncherStyle::NAMES,
                &[("island", "In the Island"), ("detached", "Centred window")],
            ),
            Field {
                get: |config| config.launcher_style.name(),
                set: |config, name| config.launcher_style = LauncherStyle::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Open the Launcher in the Island or on its own"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "launcher.quicklinks",
        label: "Quicklinks",
        help: "your own rows in the Launcher, each a title and a target: a url opened in the default browser, or an argv list run directly with no shell, a leading `~/` in a word being your home directory; `passes_query = true` adds the typed query as one last word and hides the row until something is typed, and a row that fits nothing does not hide the web's rows; a layer replaces the list below; file only",
        kind: Kind::Quicklinks(Field {
            get: |config| config.quicklinks.clone(),
            set: |config, links| config.quicklinks = links,
        }),
        tail: Tail {
            hint: None,
            example: Some(
                "[{ title = \"GitHub\", url = \"https://github.com\" }, { title = \"Notes\", argv = [\"kitty\", \"-e\", \"vim\", \"~/notes.md\"] }, { title = \"Look up\", argv = [\"lookup\"], passes_query = true }]",
            ),
            ..Tail::DEFAULT
        },
    },
];

pub const SETTINGS: &[Setting] = &[Setting {
    key: "settings.health_notice",
    label: "Health notice",
    help: "tell once, at the first start with checks that need attention, to open Settings' Health page",
    kind: Kind::Switch(Field {
        get: |config| config.health_notice,
        set: |config, on| config.health_notice = on,
    }),
    tail: Tail {
        hint: Some("Tell once when checks need attention"),
        ..Tail::DEFAULT
    },
}];

pub const SCREEN_LIMIT: Range = Range {
    least: 0,
    most: 24 * 60,
};

pub const SCREEN_TIME: &[Setting] = &[
    Setting {
        key: "screen-time.limit",
        label: "Daily limit",
        help: "minutes of focused time before one notice that day, 0 for none",
        kind: Kind::Minutes(
            SCREEN_LIMIT,
            Field {
                get: |config| config.screen_time_limit,
                set: |config, limit| config.screen_time_limit = limit,
            },
        ),
        tail: Tail {
            hint: Some("Minutes before one notice; 0 for none"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "screen-time.titles",
        label: "Remember titles",
        help: "keep the focused window's title in the private screen-time file, off so only the app id is kept",
        kind: Kind::Switch(Field {
            get: |config| config.screen_time_titles,
            set: |config, on| config.screen_time_titles = on,
        }),
        tail: Tail {
            hint: Some("Keep window titles in the private file"),
            ..Tail::DEFAULT
        },
    },
];

pub const LIVE_STALE: Range = Range {
    least: 1,
    most: 1440,
};

pub const LIVE: &[Setting] = &[Setting {
    key: "live.stale",
    label: "Withdraw after",
    help: "how long a live Activity from `kanade activity` shows without a word from its program",
    kind: Kind::Minutes(
        LIVE_STALE,
        Field {
            get: |config| config.live_stale,
            set: |config, stale| config.live_stale = stale,
        },
    ),
    tail: Tail {
        hint: Some("How long to keep a live Activity its program stopped updating"),
        ..Tail::DEFAULT
    },
}];

// the longest `lock.grace`, so a lock the idle Module asked for is never open for long
pub const LOCK_GRACE: Range = Range { least: 0, most: 30 };

pub const LOCK: &[Setting] = &[
    Setting {
        key: "lock.backdrop",
        label: "Backdrop",
        help: "what the lock screen shows behind the clock: the wallpaper awww shows on that output \"blurred\", sharp as \"wallpaper\", \"dimmed\", or \"solid\"; solid also stands in for a wallpaper that is not png, jpeg, webp, gif or svg",
        kind: Kind::Choice(
            Choices::named(LockBackdrop::NAMES),
            Field {
                get: |config| config.lock_backdrop.name(),
                set: |config, name| config.lock_backdrop = LockBackdrop::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What shows behind the lock screen clock"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.placement",
        label: "Placement",
        help: "Position the lock screen content horizontally",
        kind: Kind::Choice(
            Choices::named(&["auto", "left", "center", "right"]),
            Field {
                get: |c| c.lock_placement,
                set: |c, v| c.lock_placement = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.clock_layout",
        label: "Clock layout",
        help: "Arrange the time on the lock screen",
        kind: Kind::Choice(
            Choices::named(&["classic", "stacked", "compact"]),
            Field {
                get: |c| c.lock_clock_layout,
                set: |c, v| c.lock_clock_layout = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.widgets",
        label: "Lock screen widgets",
        help: "Show battery status, weather or both while locked",
        kind: Kind::Choice(
            Choices::named(&["none", "battery", "weather", "both"]),
            Field {
                get: |c| c.lock_widgets,
                set: |c, v| c.lock_widgets = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.clock_size",
        label: "Clock size",
        help: "size of the time on the lock screen in logical pixels",
        kind: Kind::Pixels(
            Range {
                least: 64,
                most: 112,
            },
            Field {
                get: |config| config.lock_clock_size,
                set: |config, size| config.lock_clock_size = size,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.avatar",
        label: "Avatar",
        help: "show the account picture or initial above the lock screen password field",
        kind: Kind::Switch(Field {
            get: |config| config.lock_avatar,
            set: |config, on| config.lock_avatar = on,
        }),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.depth",
        label: "Clock depth",
        help: "layer the clock with the lock screen background",
        kind: Kind::Switch(Field {
            get: |config| config.lock_depth,
            set: |config, on| config.lock_depth = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "lock.animated",
        label: "Animated background",
        help: "allow motion in the lock screen background",
        kind: Kind::Switch(Field {
            get: |config| config.lock_animated,
            set: |config, on| config.lock_animated = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "lock.spectrum",
        label: "Audio spectrum",
        help: "show an audio spectrum on the lock screen",
        kind: Kind::Switch(Field {
            get: |config| config.lock_spectrum,
            set: |config, on| config.lock_spectrum = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "lock.media",
        label: "Media player",
        help: "what anyone can see and use while locked: \"controls\" for playback buttons, \"details\" to also show title, artist, artwork and progress with seeking, or \"off\" to hide the player",
        kind: Kind::Choice(
            Choices::named(LockMedia::NAMES),
            Field {
                get: |config| config.lock_media.name(),
                set: |config, name| config.lock_media = LockMedia::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Details shows titles, artists and artwork to anyone while locked"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.pam_service",
        label: "PAM service",
        help: "the PAM service that checks the password, a file of that name in /etc/pam.d; unset uses login. Letters, digits, dots, dashes and underscores. Only the first hidden prompt gets the password; an echoed or later one fails the check, and PAM's own messages show under the field. A name with no file refuses every lock",
        kind: Kind::PamService(Field {
            get: |config| config.lock_pam.clone(),
            set: |config, service| config.lock_pam = service,
        }),
        tail: Tail {
            hint: Some("PAM service that checks the lock screen password"),
            example: Some("\"login\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.grace",
        label: "Grace",
        help: "seconds after the idle Module locks the session in which any key, click, scroll or pointer movement unlocks it without a password; never for `kanade lock`, a lock before sleep or a lock asked again after a failure; 0 is none",
        kind: Kind::Seconds(
            LOCK_GRACE,
            Field {
                get: |config| config.lock_grace,
                set: |config, seconds| config.lock_grace = seconds,
            },
        ),
        tail: Tail {
            hint: Some("Seconds after an idle lock when input unlocks without a password; 0 none"),
            ..Tail::DEFAULT
        },
    },
];

pub const SDDM_BLUR: Range = Range {
    least: 0,
    most: 128,
};
pub const SDDM_DIM: Range = Range {
    least: 0,
    most: 100,
};

// the login screen's look (`kanade sddm`); nothing here touches the system, which only `kanade sddm
// status` says how to do, with root
pub const SDDM: &[Setting] = &[
    Setting {
        key: "sddm.theme",
        label: "Theme",
        help: "the SDDM theme `kanade sddm` writes its look for, by its directory name; unset is Kanade's own, kanade",
        kind: Kind::Text(Field {
            get: |config| config.sddm_theme.clone(),
            set: |config, theme| config.sddm_theme = theme,
        }),
        tail: Tail {
            hint: Some("SDDM theme the login screen's look is written for"),
            example: Some("\"kanade\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.background",
        label: "Background",
        help: "what the login screen shows behind the clock: the wallpaper awww shows when `kanade sddm sync` runs, the image at sddm.background_path, the solid color sddm.surface, or \"none\", which writes no picture",
        kind: Kind::Choice(
            Choices::named(SddmBackground::NAMES),
            Field {
                get: |config| config.sddm_background.name(),
                set: |config, name| config.sddm_background = SddmBackground::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What shows behind the login screen clock"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.background_path",
        label: "Background image",
        help: "the image for sddm.background \"path\": png, jpeg, webp, gif or svg, a symbolic link to one is followed; its first frame",
        kind: Kind::Path(Field {
            get: |config| config.sddm_background_path.clone(),
            set: |config, path| config.sddm_background_path = path,
        }),
        tail: Tail {
            hint: Some("Image for the login screen when its background is a path"),
            example: Some("\"~/Pictures/login.png\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.surface",
        label: "Surface color",
        help: "the login screen's color where there is no picture, #rrggbb; unset is the theme's own",
        kind: Kind::Text(Field {
            get: |config| config.sddm_surface.clone(),
            set: |config, surface| config.sddm_surface = surface,
        }),
        tail: Tail {
            hint: Some("Login screen color where there is no picture"),
            example: Some("\"#0c0d11\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.blur",
        label: "Blur",
        help: "how far the login screen's picture is blurred, in pixels of the picture; 32 is the lock screen's, 0 is sharp",
        kind: Kind::Pixels(
            SDDM_BLUR,
            Field {
                get: |config| config.sddm_blur,
                set: |config, blur| config.sddm_blur = blur,
            },
        ),
        tail: Tail {
            hint: Some("Blur of the login screen's picture; 0 sharp"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.dim",
        label: "Dim",
        help: "how dark the login screen's picture is made, whole percent of black over it; 0 is none",
        kind: Kind::Percent(
            SDDM_DIM,
            Field {
                get: |config| config.sddm_dim,
                set: |config, dim| config.sddm_dim = dim,
            },
        ),
        tail: Tail {
            hint: Some("Black shade over the login screen's picture, percent"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.sync",
        label: "Keep in sync",
        help: "whether the shell writes the login screen's picture again whenever the wallpaper changes, with sddm.background \"wallpaper\", once root has made the overlay directory (`kanade sddm status` prints the command); off by default, as the file is readable by the login screen's own user and by anyone who can read the overlay directory, so it holds a picture of your desktop",
        kind: Kind::Switch(Field {
            get: |config| config.sddm_sync,
            set: |config, on| config.sddm_sync = on,
        }),
        tail: Tail {
            hint: Some("Write the login screen's picture whenever the wallpaper changes"),
            ..Tail::DEFAULT
        },
    },
];

// whole seconds each idle stage waits, up to a day, 0 being never
pub const IDLE_SECONDS: Range = Range {
    least: 0,
    most: 86_400,
};

pub(super) fn stage(after: Option<Duration>) -> u32 {
    after.map_or(0, |after| {
        u32::try_from(after.as_secs()).unwrap_or(u32::MAX)
    })
}

pub(super) fn after(seconds: u32) -> Option<Duration> {
    (seconds > 0).then(|| Duration::from_secs(u64::from(seconds)))
}

// what the idle Module does, and when
pub const IDLE: &[Setting] = &[
    Setting {
        key: "idle.dim",
        label: "Dim after",
        help: "seconds idle before the screens fade toward dark, until the lock; any input brings them back; 0 is never",
        kind: Kind::Seconds(
            IDLE_SECONDS,
            Field {
                get: |config| stage(config.idle.dim),
                set: |config, seconds| config.idle.dim = after(seconds),
            },
        ),
        tail: Tail {
            hint: Some("Idle time before the screens fade toward dark; 0 never"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "idle.lock",
        label: "Lock after",
        help: "seconds idle before the session locks, as `kanade lock` does; 0 is never",
        kind: Kind::Seconds(
            IDLE_SECONDS,
            Field {
                get: |config| stage(config.idle.lock),
                set: |config, seconds| config.idle.lock = after(seconds),
            },
        ),
        tail: Tail {
            hint: Some("Idle time before the session locks; 0 never"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "idle.screen_off",
        label: "Screens off after",
        help: "seconds idle before niri powers the monitors off, back on at any input; never before the lock holds; 0 is never",
        kind: Kind::Seconds(
            IDLE_SECONDS,
            Field {
                get: |config| stage(config.idle.screen_off),
                set: |config, seconds| config.idle.screen_off = after(seconds),
            },
        ),
        tail: Tail {
            hint: Some("Idle time before the monitors switch off; 0 never"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "idle.suspend",
        label: "Suspend after",
        help: "seconds idle before the machine suspends, through logind; never before the lock holds; 0 is never",
        kind: Kind::Seconds(
            IDLE_SECONDS,
            Field {
                get: |config| stage(config.idle.suspend),
                set: |config, seconds| config.idle.suspend = after(seconds),
            },
        ),
        tail: Tail {
            hint: Some("Idle time before the machine suspends; 0 never"),
            ..Tail::DEFAULT
        },
    },
];

pub const BATTERY: &[Setting] = &[
    Setting {
        key: "battery.low",
        label: "Low battery",
        help: "at or below, a draining battery shows on the island",
        kind: Kind::Percent(
            Battery::LOW,
            Field {
                get: |config| config.battery.low,
                set: |config, low| config.battery.low = low,
            },
        ),
        tail: Tail {
            hint: Some("Show the battery on the Island at or below this"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "battery.critical",
        label: "Critical battery",
        help: "at or below, the battery interrupts and battery.critical_action counts down; one above battery.low counts as battery.low",
        kind: Kind::Percent(
            Battery::CRITICAL,
            Field {
                get: |config| config.battery.critical,
                set: |config, critical| config.battery.critical = critical,
            },
        ),
        tail: Tail {
            hint: Some("Count down to the critical action at or below this"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "battery.critical_action",
        label: "When critical",
        help: "what a draining critical battery does after a 60 s countdown that Cancel or a charger stops: \"none\", \"suspend\", \"hibernate\" or \"poweroff\"",
        kind: Kind::Choice(
            Choices::labeled(
                CriticalAction::NAMES,
                &[
                    ("none", "Nothing"),
                    ("suspend", "Sleep"),
                    ("hibernate", "Hibernate"),
                    ("poweroff", "Power off"),
                ],
            ),
            Field {
                get: |config| config.battery.critical_action.name(),
                set: |config, name| config.battery.critical_action = CriticalAction::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What a critical battery does after a 60 s countdown"),
            ..Tail::DEFAULT
        },
    },
];

pub const BRIGHTNESS: &[Setting] = &[Setting {
    key: "brightness.backend",
    label: "Brightness backend",
    help: "what sets the brightness: \"backlight\", an external monitor over \"ddcci\" (DDC/CI, needs the i2c-dev module and access to /dev/i2c-*), or \"auto\" for the backlight, else a monitor",
    kind: Kind::Choice(
        Choices::labeled(
            Backend::NAMES,
            &[
                ("auto", "Automatic"),
                ("backlight", "Backlight"),
                ("ddcci", "Monitor (DDC/CI)"),
            ],
        ),
        Field {
            get: |config| config.brightness_backend.name(),
            set: |config, name| config.brightness_backend = Backend::named(name),
        },
    ),
    tail: Tail {
        hint: Some("Backlight or an external monitor over DDC/CI"),
        restart: true,
        ..Tail::DEFAULT
    },
}];

pub const CAPTURE: &[Setting] = &[
    Setting {
        key: "capture.annotate",
        label: "Annotate screenshots",
        help: "a screenshot `capture screenshot` saved opens in an editor on the focused output, to draw rectangles and arrows and save a copy beside it; off, only the saved notice shows. The pointer draws; Escape closes without writing and Ctrl+Z takes back the last shape",
        kind: Kind::Switch(Field {
            get: |config| config.capture_annotate,
            set: |config, on| config.capture_annotate = on,
        }),
        tail: Tail {
            hint: Some("Open a saved screenshot in the annotation editor"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "recording.quality",
        label: "Recording quality",
        help: "how much of the picture a screen recording keeps: \"low\", \"medium\", \"high\" or \"max\". Each is one fixed quantizer for the encoder in use, so a still screen costs nothing and a busy one what it needs; each step changes the size of a busy picture by about a quarter",
        kind: Kind::Choice(
            Choices::labeled(
                Quality::NAMES,
                &[
                    ("low", "Low"),
                    ("medium", "Medium"),
                    ("high", "High"),
                    ("max", "Max"),
                ],
            ),
            Field {
                get: |config| config.recording.quality.name(),
                set: |config, name| config.recording.quality = Quality::named(name),
            },
        ),
        tail: Tail {
            hint: Some("How much of the picture a recording keeps"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "recording.encoder",
        label: "Recording encoder",
        help: "what encodes a screen recording as H.264: \"vaapi\" (the GPU through VA-API: Intel, AMD), \"nvenc\" (an NVIDIA GPU), \"software\" (libx264 on the CPU), or \"auto\" for the first that works, in that order; NVENC is not tried while VA-API works, so an NVIDIA GPU that sleeps stays asleep. One that does not work gives way to software, which `kanade doctor` and the log say. Read when a recording starts",
        kind: Kind::Choice(
            Choices::labeled(
                Preference::NAMES,
                &[
                    ("auto", "Automatic"),
                    ("vaapi", "VA-API (Intel, AMD)"),
                    ("nvenc", "NVENC (NVIDIA)"),
                    ("software", "Software (CPU)"),
                ],
            ),
            Field {
                get: |config| config.recording.encoder.name(),
                set: |config, name| config.recording.encoder = Preference::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What encodes a recording"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "recording.device",
        label: "Recording render node",
        help: "the DRM render node VA-API encodes on, like /dev/dri/renderD128; unset finds an Intel or AMD one, the GPU that drives the display first, and never an NVIDIA one",
        kind: Kind::Node(Field {
            get: |config| config.recording.device.clone(),
            set: |config, device| config.recording.device = device,
        }),
        tail: Tail {
            hint: Some("Render node for VA-API; unset finds one"),
            example: Some("\"/dev/dri/renderD128\""),
            ..Tail::DEFAULT
        },
    },
];

pub const DICTATE: &[Setting] = &[
    Setting {
        key: "dictate.insert",
        label: "Insert dictation",
        help: "where a dictation's text goes: \"copy\" puts it on the clipboard, \"paste\" puts it there and sends Ctrl+V to the focused window, \"type\" types it with wtype. Either of the last two falls back to the clipboard, marked sensitive, when the window in front is not the one you started in, is in dictate.never_in, or wtype fails",
        kind: Kind::Choice(
            Choices::labeled(
                Insertion::NAMES,
                &[("copy", "Copy"), ("paste", "Paste"), ("type", "Type")],
            ),
            Field {
                get: |config| config.dictate.insert.name(),
                set: |config, name| config.dictate.insert = Insertion::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What to do with the text"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dictate.never_in",
        label: "Never insert into",
        help: "app ids, as niri names them (`niri msg windows`), whose windows only ever get the clipboard, like a password manager",
        kind: Kind::Words(Field {
            get: |config| config.dictate.never_in.clone(),
            set: |config, apps| config.dictate.never_in = apps,
        }),
        tail: Tail {
            hint: None,
            example: Some("[\"org.keepassxc.KeePassXC\"]"),
            ..Tail::DEFAULT
        },
    },
];

pub const NIGHT_LIGHT: &[Setting] = &[
    Setting {
        key: "night-light.mode",
        label: "Night light",
        help: "warms the screen through wlsunset: \"off\", \"on\" all day, or on a \"schedule\" from sunset to sunrise",
        kind: Kind::Choice(
            Choices::labeled(
                NightMode::NAMES,
                &[("off", "Off"), ("on", "Always"), ("schedule", "Schedule")],
            ),
            Field {
                get: |config| config.night_light.mode.name(),
                set: |config, name| config.night_light.mode = NightMode::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Warm the screen at night"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "night-light.temperature",
        label: "Warmth",
        help: "the screen's color temperature while warm; lower is warmer, 6500 is neutral",
        kind: Kind::Kelvin(
            NightLight::TEMPERATURE,
            Field {
                get: |config| config.night_light.temperature,
                set: |config, kelvin| config.night_light.temperature = kelvin,
            },
        ),
        tail: Tail {
            hint: Some("Lower is warmer; 6500 is neutral"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "night-light.sunset",
        label: "Warm from",
        help: "when the schedule warms the screen, as \"HH:MM\"; with night-light.sunrise it is the schedule, else the sun at weather.location is",
        kind: Kind::DayTime(Field {
            get: |config| config.night_light.sunset,
            set: |config, time| config.night_light.sunset = time,
        }),
        tail: Tail {
            hint: Some("When the screen turns warm"),
            example: Some("\"20:00\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "night-light.sunrise",
        label: "Neutral from",
        help: "when the schedule turns the screen neutral again, as \"HH:MM\"",
        kind: Kind::DayTime(Field {
            get: |config| config.night_light.sunrise,
            set: |config, time| config.night_light.sunrise = time,
        }),
        tail: Tail {
            hint: Some("When the screen turns neutral again"),
            example: Some("\"07:00\""),
            ..Tail::DEFAULT
        },
    },
];

// the names as `"a", "b"`, for what a key expects
pub(super) fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("{name:?}"))
        .collect::<Vec<_>>()
        .join(", ")
}

// what `focus.auto` takes
pub(super) const FOCUS_AUTO: &[&str] = &["cast"];

pub const FOCUS: &[Setting] = &[
    Setting {
        key: "focus.dnd",
        label: "Do Not Disturb",
        help: "Focus turns Do Not Disturb on, and off again if it was off before",
        kind: Kind::Switch(Field {
            get: |config| config.focus.dnd,
            set: |config, on| config.focus.dnd = on,
        }),
        tail: Tail {
            hint: Some("Focus quiets the Banners"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "focus.caffeine",
        label: "Caffeine",
        help: "Focus keeps the session awake, and releases it again if it was not held before",
        kind: Kind::Switch(Field {
            get: |config| config.focus.caffeine,
            set: |config, on| config.focus.caffeine = on,
        }),
        tail: Tail {
            hint: Some("Focus keeps the session awake"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "focus.night_light",
        label: "Night light",
        help: "Focus warms the screen, and turns the night light off again if it was off before",
        kind: Kind::Switch(Field {
            get: |config| config.focus.night_light,
            set: |config, on| config.focus.night_light = on,
        }),
        tail: Tail {
            hint: Some("Focus warms the screen"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "focus.auto",
        label: "Automatic Focus",
        help: "what turns Focus on by itself, and off again when it ends, only if nobody turned Focus on or off meanwhile: \"cast\" is a screen cast running (needs the privacy Module); empty is never",
        kind: Kind::Names(
            FOCUS_AUTO,
            Field {
                get: |config| {
                    if config.focus.cast {
                        vec!["cast"]
                    } else {
                        Vec::new()
                    }
                },
                set: |config, names| config.focus.cast = names.contains(&"cast"),
            },
        ),
        tail: Tail {
            hint: None,
            example: Some("[\"cast\"]"),
            ..Tail::DEFAULT
        },
    },
];

pub const CONTROLS: &[Setting] = &[Setting {
    key: "controls.tiles",
    label: "Controls tiles",
    help: "the switches the Controls Surface shows, in order, each \"name\" or \"name:size\" (wifi, bluetooth, caffeine, dnd, night-light, focus, charge-limit, power-profile; half, full or icon, where wifi and bluetooth have no icon); at most three rows, a tile this machine cannot use, like the charge limit without a battery that has one, is left out; the pencil in Controls edits them",
    kind: Kind::Tiles(Field {
        get: |config| config.tiles.clone(),
        set: |config, tiles| config.tiles = tiles,
    }),
    tail: Tail {
        hint: Some("Their order and size; add one, like focus or wifi:full, then Enter"),
        ..Tail::DEFAULT
    },
}];

// a desktop file id, given with or without its `.desktop`
pub(super) fn desktop(id: &str) -> String {
    match id.strip_suffix(".desktop") {
        Some(_) => id.to_owned(),
        None => format!("{id}.desktop"),
    }
}

pub(super) fn millis(value: &Value) -> Result<Duration, String> {
    let ms = value.as_integer().ok_or("expected milliseconds")?;

    u64::try_from(ms)
        .ok()
        .filter(|ms| (SHORTEST..=LONGEST).contains(ms))
        .map(Duration::from_millis)
        .ok_or_else(|| format!("{ms} is outside {SHORTEST}-{LONGEST} ms"))
}

pub(super) fn pixels(value: &Value, range: Range) -> Result<u32, String> {
    let px = value.as_integer().ok_or("expected whole pixels")?;

    u32::try_from(px)
        .ok()
        .filter(|px| (range.least..=range.most).contains(px))
        .ok_or_else(|| format!("{px} is outside {}-{} px", range.least, range.most))
}

pub fn scale_animation(duration: Duration, speed: u32) -> Duration {
    duration.mul_f64(100.0 / f64::from(speed.clamp(ANIMATION_SPEED.least, ANIMATION_SPEED.most)))
}

pub(super) fn seconds(value: &Value, range: Range) -> Result<u32, String> {
    let seconds = value.as_integer().ok_or("expected whole seconds")?;

    u32::try_from(seconds)
        .ok()
        .filter(|seconds| (range.least..=range.most).contains(seconds))
        .ok_or_else(|| format!("{seconds} is outside {}-{} s", range.least, range.most))
}

pub(super) fn minutes(value: &Value, range: Range) -> Result<Duration, String> {
    let minutes = value.as_integer().ok_or("expected whole minutes")?;

    u32::try_from(minutes)
        .ok()
        .filter(|minutes| (range.least..=range.most).contains(minutes))
        .map(|minutes| Duration::from_secs(u64::from(minutes) * 60))
        .ok_or_else(|| format!("{minutes} is outside {}-{} min", range.least, range.most))
}

/*
 * a feed address as the calendar fetches it: `webcal://` is `https://`, `http://` is refused, and
 * nothing else is taken. The reasons never repeat the address, which may hold a secret
 */
pub fn feed(text: &str) -> Result<String, &'static str> {
    const LONGEST: usize = 2048;

    let text = text.trim();
    let scheme = |name: &str| {
        text.get(..name.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(name))
    };

    let rest = if scheme("https://") {
        &text["https://".len()..]
    } else if scheme("webcal://") {
        &text["webcal://".len()..]
    } else if scheme("http://") {
        return Err("http:// is refused, as the feed would be read in the clear; use https://");
    } else {
        return Err("expected an https:// or webcal:// address");
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();

    if text.len() > LONGEST {
        return Err("the address is over 2048 bytes");
    }
    if host.is_empty() || host.starts_with(':') {
        return Err("the address has no host");
    }

    let url = format!("https://{rest}");
    if url
        .bytes()
        .any(|byte| byte.is_ascii_control() || byte == b' ')
        || url.parse::<ureq::http::Uri>().is_err()
    {
        return Err("not a valid address");
    }

    Ok(url)
}

pub(super) fn kelvin(value: &Value, range: Range) -> Result<u32, String> {
    let kelvin = value.as_integer().ok_or("expected whole kelvin")?;

    u32::try_from(kelvin)
        .ok()
        .filter(|kelvin| (range.least..=range.most).contains(kelvin))
        .ok_or_else(|| format!("{kelvin} is outside {}-{} K", range.least, range.most))
}

pub(super) fn percent(value: &Value, range: Range) -> Result<u32, String> {
    let percent = value.as_integer().ok_or("expected whole percent")?;

    u32::try_from(percent)
        .ok()
        .filter(|percent| (range.least..=range.most).contains(percent))
        .ok_or_else(|| format!("{percent} is outside {}-{} %", range.least, range.most))
}

pub(super) fn counted(value: &Value, count: Count) -> Result<u32, String> {
    let number = value
        .as_integer()
        .ok_or_else(|| format!("expected {}", count.expected))?;
    let Range { least, most } = count.range;

    u32::try_from(number)
        .ok()
        .filter(|number| (least..=most).contains(number))
        .ok_or_else(|| format!("{number} is outside {least}-{most} {}", count.unit))
}

// one `[modules]` entry over the Modules off: a Module in the registry on or off by name
pub(super) fn turn(off: &mut Vec<&'static str>, name: &str, value: &Value) -> Result<(), String> {
    let module = modules::ALL
        .iter()
        .find(|module| module.name == name)
        .ok_or_else(|| format!("unknown module modules.{name}"))?;

    match value {
        Value::Boolean(false) if module.name == modules::CORE => Err(format!(
            "modules.{name}: the core module cannot be turned off"
        )),
        Value::Boolean(on) => {
            off.retain(|&other| other != module.name);

            if !on {
                off.push(module.name);
            }

            Ok(())
        }
        _ => Err(format!("modules.{name}: expected true or false")),
    }
}

/*
 * the keys a restart would change between the running config and a read one; a key of each
 * Module for `modules`
 */
pub fn pending(running: &Config, read: &Config) -> Vec<String> {
    let mut pending = Vec::new();

    for setting in settings().filter(|setting| setting.tail.restart) {
        let (was, will) = (setting.kind.value(running), setting.kind.value(read));

        match &setting.kind {
            Kind::Modules(_) => pending.extend(
                modules::ALL
                    .iter()
                    .filter(|module| running.off(module.name) != read.off(module.name))
                    .map(|module| format!("modules.{}", module.name)),
            ),
            _ if was != will => pending.push(setting.key.to_owned()),
            _ => {}
        }
    }

    pending
}

// a read config with the running value of each key that needs a restart
pub fn restarted(running: &Config, read: Config) -> Config {
    let mut next = read;

    for setting in settings().filter(|setting| setting.tail.restart) {
        setting.kind.copy(running, &mut next);
    }

    next
}

/*
 * the defaults as a config file, every key with what it does, one that sets nothing commented
 * with an example: what `kanade config defaults` prints and the wiki's Configuration page shows
 */
pub fn defaults() -> String {
    let config = Config::default();
    let mut sections: Vec<(&str, Vec<String>)> = vec![("", Vec::new())];

    for setting in settings() {
        let (section, key) = match setting.key.rsplit_once('.') {
            _ if setting.kind.table() => (setting.key, ""),
            Some((section, key)) => (section, key),
            None => ("", setting.key),
        };

        let mut lines = Vec::new();
        let mut help = String::from(setting.help);

        match setting.kind {
            Kind::Millis(_) => help.push_str(&format!(", ms {SHORTEST}-{LONGEST}")),
            Kind::Pixels(range, _) => {
                help.push_str(&format!(", px {}-{}", range.least, range.most))
            }
            Kind::Percent(range, _) => {
                help.push_str(&format!(", % {}-{}", range.least, range.most))
            }
            Kind::Seconds(range, _) => {
                help.push_str(&format!(", s {}-{}", range.least, range.most))
            }
            Kind::Minutes(range, _) => {
                help.push_str(&format!(", min {}-{}", range.least, range.most))
            }
            Kind::Kelvin(range, _) => help.push_str(&format!(", K {}-{}", range.least, range.most)),
            Kind::Count(count, _) => help.push_str(&format!(
                ", {} {}-{}",
                count.unit, count.range.least, count.range.most
            )),
            _ => {}
        }
        if setting.tail.restart {
            help.push_str(", takes a restart");
        }
        if setting.tail.per_output {
            help.push_str(", per output");
        }
        lines.push(format!("# {help}"));

        // a key that sets nothing by default shows its example, commented
        let (comment, value) = match setting.kind.value(&config) {
            Some(value) => ("", Some(value)),
            None => (
                "# ",
                setting.tail.example.map(|example| {
                    example
                        .parse::<Value>()
                        .expect("a setting's example is a TOML value")
                }),
            ),
        };

        match value {
            Some(Value::Table(table)) if setting.kind.table() => lines.extend(
                table
                    .iter()
                    .map(|(key, value)| format!("{comment}{key} = {value}")),
            ),
            Some(value) => lines.push(format!("{comment}{key} = {value}")),
            None => {}
        }

        match sections.iter_mut().find(|(name, _)| *name == section) {
            Some((_, entries)) => entries.push(lines.join("\n")),
            None => sections.push((section, vec![lines.join("\n")])),
        }
    }

    // an output's own keys, each with its default, commented
    let mut output = vec![String::from(
        "# for the output of this name only, over the keys above from any file",
    )];
    for setting in settings().filter(|setting| setting.tail.per_output) {
        if let Some(value) = setting.kind.value(&config) {
            output.push(format!("# {} = {value}", setting.key));
        }
    }
    sections.push(("output.\"eDP-1\"", vec![output.join("\n")]));

    sections
        .into_iter()
        .filter(|(_, entries)| !entries.is_empty())
        .map(|(section, entries)| match section {
            "" => entries.join("\n\n"),
            section => format!("[{section}]\n{}", entries.join("\n")),
        })
        .collect::<Vec<_>>()
        .join("\n\n")
        + "\n"
}
