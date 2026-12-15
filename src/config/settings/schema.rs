use super::super::*;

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
    pub(in crate::config) fn copy(&self, from: &Config, to: &mut Config) {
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
    pub(in crate::config) fn set(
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
    pub(in crate::config) fn copy(&self, from: &Config, to: &mut Config) {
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
