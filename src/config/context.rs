//! Temporary shell profiles. The rule file lives below the layer directory so Settings never merges it.
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::{env, fs};

use serde::{Deserialize, Deserializer, de};

use super::{Appearance, DayTime, Profile};
use crate::look::Corners;

const LIMIT: u64 = 16 * 1024;

pub(crate) fn path() -> Option<PathBuf> {
    super::base(
        "XDG_CONFIG_HOME",
        ".config",
        env::var("HOME").ok().as_deref(),
    )
    .map(|dir| dir.join("kanade/automation/contexts.toml"))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rules {
    presentation: Option<Presentation>,
    gaming: Option<Apps>,
    work: Option<Apps>,
    battery: Option<Battery>,
    #[serde(default)]
    workspace: Vec<Workspace>,
    #[serde(default)]
    time: Vec<Window>,
    #[serde(skip)]
    workflows: Vec<Workflow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Presentation {
    #[serde(deserialize_with = "profile")]
    profile: Profile,
    #[serde(default, deserialize_with = "apps")]
    fullscreen_apps: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Apps {
    #[serde(deserialize_with = "profile")]
    profile: Profile,
    #[serde(deserialize_with = "apps")]
    apps: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Battery {
    #[serde(deserialize_with = "profile")]
    profile: Profile,
    at_or_below: Option<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Workspace {
    #[serde(deserialize_with = "profile")]
    profile: Profile,
    name: Option<String>,
    index: Option<std::num::NonZeroU32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    #[serde(deserialize_with = "profile")]
    profile: Profile,
    #[serde(deserialize_with = "time")]
    start: DayTime,
    #[serde(deserialize_with = "time")]
    end: DayTime,
}

impl Window {
    fn contains(&self, at: DayTime) -> bool {
        in_window(self.start, self.end, at)
    }
}

fn time<'de, D: Deserializer<'de>>(d: D) -> Result<DayTime, D::Error> {
    DayTime::parse(&String::deserialize(d)?).map_err(de::Error::custom)
}

fn profile<'de, D: Deserializer<'de>>(d: D) -> Result<Profile, D::Error> {
    let name = String::deserialize(d)?;
    if !Profile::NAMES.contains(&name.as_str()) {
        return Err(de::Error::unknown_variant(&name, Profile::NAMES));
    }
    Ok(Profile::named(&name))
}

fn apps<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let ids = Vec::<String>::deserialize(d)?;
    if ids.is_empty()
        || ids
            .iter()
            .any(|id| id.is_empty() || id.trim() != id || id.contains(char::is_control))
    {
        return Err(de::Error::custom(
            "expected a nonempty list of app IDs without surrounding whitespace or control characters",
        ));
    }
    Ok(ids)
}

#[derive(Default)]
pub(crate) struct Snapshot {
    pub app: Option<String>,
    pub fullscreen: bool,
    pub casting: bool,
    pub battery: Option<u8>,
    pub charging: bool,
    pub weather: Option<&'static str>,
    pub workspace_name: Option<String>,
    pub workspace_index: Option<u32>,
    pub time: Option<DayTime>,
}

impl Rules {
    pub(crate) fn read(problems: &mut Vec<String>, applied: &mut Vec<PathBuf>) -> Self {
        let mut rules = Self::read_contexts(problems, applied);
        if let Some(file) = workflow_path() {
            match WorkflowFile::load(&file) {
                Ok(data) => {
                    if data.source.is_some() {
                        applied.push(file);
                    }
                    rules.workflows = data.rules;
                }
                Err(error) => problems.push(format!("{}: {error}", file.display())),
            }
        }
        rules
    }

    fn read_contexts(problems: &mut Vec<String>, applied: &mut Vec<PathBuf>) -> Self {
        let Some(path) = path() else {
            return Self::default();
        };
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW).bits() as i32,
            )
            .open(&path);
        if let Err(error) = &file
            && error.kind() == io::ErrorKind::NotFound
        {
            return Self::default();
        }
        match file.and_then(|file| {
            if !file.metadata()?.is_file() {
                return Err(io::Error::other("expected a regular file"));
            }
            let mut text = String::new();
            file.take(LIMIT + 1).read_to_string(&mut text)?;
            Self::parse(&text)
        }) {
            Ok(rules) => {
                applied.push(path);
                rules
            }
            Err(error) => {
                problems.push(format!("{}: {error}", path.display()));
                Self::default()
            }
        }
    }

    fn parse(text: &str) -> io::Result<Self> {
        if text.len() as u64 > LIMIT {
            return Err(io::Error::other("context rules exceed 16 KiB"));
        }
        let rules: Self =
            toml::from_str(text).map_err(|error| io::Error::other(error.message().to_owned()))?;
        if rules
            .battery
            .as_ref()
            .and_then(|b| b.at_or_below)
            .is_some_and(|n| n > 100)
        {
            return Err(io::Error::other("battery.at_or_below must be 0 to 100"));
        }
        for rule in &rules.workspace {
            if rule.name.is_some() == rule.index.is_some()
                || rule
                    .name
                    .as_ref()
                    .is_some_and(|name| name.trim().is_empty() || name.contains(char::is_control))
            {
                return Err(io::Error::other(
                    "workspace requires either a nonempty name or a positive index",
                ));
            }
        }
        if rules.time.iter().any(|rule| rule.start == rule.end) {
            return Err(io::Error::other("time.start and time.end must differ"));
        }
        Ok(rules)
    }

    pub(crate) fn timed(&self) -> bool {
        !self.time.is_empty()
            || self
                .workflows
                .iter()
                .flat_map(Workflow::triggers)
                .any(|trigger| matches!(trigger, Trigger::Time(..) | Trigger::Weather(_)))
    }

    pub(crate) fn uses_weather(&self) -> bool {
        self.workflows
            .iter()
            .flat_map(Workflow::triggers)
            .any(|trigger| matches!(trigger, Trigger::Weather(_)))
    }

    pub(crate) fn enabled(&self) -> bool {
        !self.workflows.is_empty()
            || self.presentation.is_some()
            || self.gaming.is_some()
            || self.work.is_some()
            || self.battery.is_some()
            || !self.workspace.is_empty()
            || self.timed()
    }

    pub(crate) fn action(&self, now: &Snapshot) -> Option<Action> {
        self.select(now).map(Action::profile).or_else(|| {
            self.workflows
                .iter()
                .filter_map(|rule| Some((rule.priority, rule.choose(now)?)))
                .min_by_key(|(priority, _)| *priority)
                .map(|(_, action)| action.resolve(now))
        })
    }

    fn select(&self, now: &Snapshot) -> Option<Profile> {
        let focused = |ids: &[String]| now.app.as_ref().is_some_and(|id| ids.contains(id));
        if let Some(rule) = &self.presentation
            && (now.casting || now.fullscreen && focused(&rule.fullscreen_apps))
        {
            return Some(rule.profile);
        }
        if let Some(rule) = &self.gaming
            && now.fullscreen
            && focused(&rule.apps)
        {
            return Some(rule.profile);
        }
        if let Some(rule) = &self.work
            && focused(&rule.apps)
        {
            return Some(rule.profile);
        }
        // Focus beats power, then local time. Within a list the first match wins.
        if let Some(rule) = self.workspace.iter().find(|rule| {
            rule.name
                .as_ref()
                .is_some_and(|name| now.workspace_name.as_ref() == Some(name))
                || rule
                    .index
                    .is_some_and(|index| now.workspace_index == Some(index.get()))
        }) {
            return Some(rule.profile);
        }
        if let Some(rule) = &self.battery
            && now
                .battery
                .is_some_and(|level| level <= rule.at_or_below.unwrap_or(100))
        {
            return Some(rule.profile);
        }
        let at = now.time?;
        self.time
            .iter()
            .find(|rule| rule.contains(at))
            .map(|rule| rule.profile)
    }
}

fn in_window(start: DayTime, end: DayTime, at: DayTime) -> bool {
    if start < end {
        start <= at && at < end
    } else {
        start <= at || at < end
    }
}

pub(crate) fn workflow_path() -> Option<PathBuf> {
    path().map(|p| p.with_file_name("workflows.toml"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Action {
    profile: Option<Profile>,
    corners: Option<Corners>,
    power: Option<Power>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Power {
    Saver,
    Performance,
    Adaptive,
    Dynamic,
}

impl Action {
    pub(crate) fn profile(profile: Profile) -> Self {
        Self {
            profile: Some(profile),
            ..Self::default()
        }
    }

    pub(crate) fn steps(self) -> [&'static str; 3] {
        [
            self.profile.map_or("keep", Profile::name),
            self.corners.map_or("keep", Corners::name),
            match self.power {
                None => "keep",
                Some(Power::Saver) => "saver",
                Some(Power::Performance) => "performance",
                Some(Power::Adaptive) => "adaptive",
                Some(Power::Dynamic) => "dynamic",
            },
        ]
    }

    pub(crate) fn parse<'a>(steps: impl IntoIterator<Item = &'a str>) -> io::Result<Self> {
        let mut steps = steps.into_iter().peekable();
        let profile = steps
            .next_if(|s| Profile::NAMES.contains(s))
            .map(Profile::named);
        let corners = steps
            .next_if(|s| Corners::NAMES.contains(s))
            .map(Corners::named);
        let power = match steps.next() {
            None => None,
            Some("saver") => Some(Power::Saver),
            Some("performance") => Some(Power::Performance),
            Some("adaptive") => Some(Power::Adaptive),
            Some("dynamic") => Some(Power::Dynamic),
            _ => {
                return Err(io::Error::other(
                    "Expected a profile, corner style and power mode, in that order",
                ));
            }
        };
        if steps.next().is_some() {
            return Err(io::Error::other("Power mode must be the last step"));
        }
        let action = Self {
            profile,
            corners,
            power,
        };
        if action == Self::default() {
            return Err(io::Error::other("Choose at least one action"));
        }
        Ok(action)
    }

    fn resolve(mut self, now: &Snapshot) -> Self {
        if self.power == Some(Power::Dynamic) {
            self.power = match now.battery {
                Some(0..=20) => Some(Power::Saver),
                _ if now.fullscreen || now.casting => Some(Power::Performance),
                _ => None,
            };
        } else if self.power == Some(Power::Adaptive) {
            self.power = now.battery.map(|pct| {
                if pct <= 20 {
                    Power::Saver
                } else {
                    Power::Performance
                }
            });
        }
        self
    }

    pub(crate) fn apply(self, base: &Appearance) -> Appearance {
        let mut next = self
            .profile
            .map_or_else(|| base.clone(), |p| base.with_context(p));
        if let Some(corners) = self.corners {
            next.shape = corners;
        }
        if matches!(self.power, Some(Power::Saver | Power::Performance)) {
            next.blur_enabled = false;
        }
        if self.power == Some(Power::Saver) {
            next.finish = next.finish.solid(next.tone);
        }
        next
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Priority {
    High,
    Normal,
    Low,
}

#[derive(Clone)]
enum Trigger {
    Workspace(String),
    Index(u32),
    App(String),
    Time(DayTime, DayTime),
    Battery(u8),
    Charging,
    Weather(&'static str),
}

pub(crate) const WEATHER: &[&str] = &["clear", "cloudy", "fog", "rain", "snow", "storm"];

impl Trigger {
    fn parse(kind: &str, value: &str) -> io::Result<Self> {
        let when =
            match kind {
                "workspace" | "app" => {
                    if value.is_empty()
                        || value.trim() != value
                        || value.len() > 256
                        || value.contains(char::is_control)
                    {
                        return Err(io::Error::other(
                            "Enter a name or app ID without surrounding spaces (up to 256 bytes)",
                        ));
                    }
                    if kind == "workspace" {
                        Trigger::Workspace(value.into())
                    } else {
                        Trigger::App(value.into())
                    }
                }
                "index" => Trigger::Index(
                    value
                        .parse::<u32>()
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or_else(|| io::Error::other("Enter a positive workspace number"))?,
                ),
                "time" => {
                    let (start, end) = value.split_once('-').ok_or_else(|| {
                        io::Error::other("Enter a time range such as 22:00-07:00")
                    })?;
                    let start = DayTime::parse(start).map_err(io::Error::other)?;
                    let end = DayTime::parse(end).map_err(io::Error::other)?;
                    if start == end {
                        return Err(io::Error::other("Start and end times must differ"));
                    }
                    Trigger::Time(start, end)
                }
                "battery" => {
                    Trigger::Battery(value.parse::<u8>().ok().filter(|n| *n <= 100).ok_or_else(
                        || io::Error::other("Enter a battery percentage from 0 to 100"),
                    )?)
                }
                "weather" => Trigger::Weather(
                    WEATHER
                        .iter()
                        .copied()
                        .find(|&key| key == value)
                        .ok_or_else(|| io::Error::other("Unknown weather condition"))?,
                ),
                "charging" if value.is_empty() => Trigger::Charging,
                _ => return Err(io::Error::other("Invalid automation trigger or value")),
            };
        Ok(when)
    }

    fn fields(&self) -> (&'static str, String) {
        match self {
            Trigger::Workspace(s) => ("workspace", s.clone()),
            Trigger::App(s) => ("app", s.clone()),
            Trigger::Index(n) => ("index", n.to_string()),
            Trigger::Time(s, e) => ("time", format!("{s}-{e}")),
            Trigger::Battery(n) => ("battery", n.to_string()),
            Trigger::Charging => ("charging", String::new()),
            Trigger::Weather(key) => ("weather", (*key).into()),
        }
    }

    fn matches(&self, now: &Snapshot) -> bool {
        match self {
            Self::Workspace(name) => now.workspace_name.as_ref() == Some(name),
            Self::Index(n) => now.workspace_index == Some(*n),
            Self::App(id) => now.app.as_ref() == Some(id),
            Self::Time(start, end) => now.time.is_some_and(|t| in_window(*start, *end, t)),
            Self::Battery(limit) => now.battery.is_some_and(|pct| pct <= *limit),
            Self::Charging => now.charging,
            Self::Weather(key) => now.weather == Some(*key),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Workflow {
    when: Trigger,
    condition: Option<Trigger>,
    otherwise: Option<Action>,
    action: Action,
    priority: Priority,
}

impl Workflow {
    #[cfg(test)]
    fn new(kind: &str, value: &str, action: &str) -> io::Result<Self> {
        Self::build(kind, value, Action::parse([action])?, "normal")
    }

    pub(crate) fn build(
        kind: &str,
        value: &str,
        action: Action,
        priority: &str,
    ) -> io::Result<Self> {
        let priority = match priority {
            "high" => Priority::High,
            "normal" => Priority::Normal,
            "low" => Priority::Low,
            _ => return Err(io::Error::other("Unknown priority")),
        };
        Ok(Self {
            when: Trigger::parse(kind, value)?,
            condition: None,
            otherwise: None,
            action,
            priority,
        })
    }

    fn triggers(&self) -> impl Iterator<Item = &Trigger> {
        std::iter::once(&self.when).chain(self.condition.iter())
    }

    fn choose(&self, now: &Snapshot) -> Option<Action> {
        if !self.when.matches(now) {
            return None;
        }
        if let Some(condition) = &self.condition {
            // An unavailable sensor is not evidence for the opposite branch.
            match condition {
                Trigger::Weather(_) if now.weather.is_none() => return None,
                Trigger::Time(..) if now.time.is_none() => return None,
                Trigger::Battery(_) | Trigger::Charging
                    if now.battery.is_none() && !now.charging =>
                {
                    return None;
                }
                _ => {}
            }
            if !condition.matches(now) {
                return self.otherwise;
            }
        }
        Some(self.action)
    }

    pub(crate) fn branch(
        mut self,
        kind: &str,
        value: &str,
        otherwise: Option<Action>,
    ) -> io::Result<Self> {
        self.condition = Some(Trigger::parse(kind, value)?);
        self.otherwise = otherwise;
        Ok(self)
    }

    pub(crate) fn branch_fields(&self) -> Option<(&'static str, String, Option<Action>)> {
        let (kind, value) = self.condition.as_ref()?.fields();
        Some((kind, value, self.otherwise))
    }

    pub(crate) fn fields(&self) -> (&'static str, String, Action, &'static str) {
        let (kind, value) = self.when.fields();
        (
            kind,
            value,
            self.action,
            match self.priority {
                Priority::High => "high",
                Priority::Normal => "normal",
                Priority::Low => "low",
            },
        )
    }
}

#[derive(Clone, Default)]
pub(crate) struct WorkflowFile {
    source: Option<String>,
    pub(crate) rules: Vec<Workflow>,
}

impl WorkflowFile {
    pub(crate) fn load(path: &std::path::Path) -> io::Result<Self> {
        use rustix::fs::OFlags;
        let file = match fs::OpenOptions::new()
            .read(true)
            .custom_flags((OFlags::NONBLOCK | OFlags::NOFOLLOW).bits() as i32)
            .open(path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("Expected a regular workflows file"));
        }
        let mut text = String::new();
        file.take(LIMIT + 1).read_to_string(&mut text)?;
        Self::parse(text)
    }

    pub(crate) fn parse(text: String) -> io::Result<Self> {
        if text.len() as u64 > LIMIT {
            return Err(io::Error::other("Workflows exceed 16 KiB"));
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Document {
            #[serde(default)]
            rule: Vec<Entry>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Entry {
            when: String,
            value: String,
            action: Steps,
            #[serde(rename = "if")]
            condition: Option<String>,
            if_value: Option<String>,
            #[serde(rename = "else")]
            otherwise: Option<Steps>,
            priority: Option<String>,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Steps {
            One(String),
            Many(Vec<String>),
        }
        let document: Document =
            toml::from_str(&text).map_err(|e| io::Error::other(e.message().to_owned()))?;
        let rules = document
            .rule
            .into_iter()
            .map(|e| {
                let parse = |steps| match steps {
                    Steps::One(key) => Action::parse([key.as_str()]),
                    Steps::Many(keys) => Action::parse(keys.iter().map(String::as_str)),
                };
                let rule = Workflow::build(
                    &e.when,
                    &e.value,
                    parse(e.action)?,
                    e.priority.as_deref().unwrap_or("normal"),
                )?;
                match (e.condition, e.if_value, e.otherwise) {
                    (None, None, None) => Ok(rule),
                    (Some(kind), Some(value), otherwise) => {
                        rule.branch(&kind, &value, otherwise.map(parse).transpose()?)
                    }
                    _ => Err(io::Error::other("Use if and if_value together before else")),
                }
            })
            .collect::<io::Result<_>>()?;
        Ok(Self {
            source: Some(text),
            rules,
        })
    }

    fn lock(path: &std::path::Path) -> io::Result<fs::File> {
        let dir = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        fs::create_dir_all(dir)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_else(|| std::borrow::Cow::Borrowed("workflows.toml"));
        let lock_path = dir.join(format!(".{name}.lock"));
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(lock_path)?;
        file.lock()?;
        Ok(file)
    }

    pub(crate) fn save(
        &self,
        path: &std::path::Path,
        index: Option<usize>,
        replacement: Option<Workflow>,
    ) -> io::Result<Self> {
        use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};
        let mut doc = self
            .source
            .as_deref()
            .unwrap_or_default()
            .parse::<DocumentMut>()
            .map_err(|e| io::Error::other(e.message().to_owned()))?;
        let tables = doc
            .entry("rule")
            .or_insert(Item::ArrayOfTables(ArrayOfTables::new()))
            .as_array_of_tables_mut()
            .ok_or_else(|| io::Error::other("Use [[rule]] tables to edit workflows"))?;
        if index.is_some_and(|i| i >= tables.len()) {
            return Err(io::Error::other("Rule no longer exists"));
        }
        if let Some(rule) = replacement {
            let (when, arg, action, priority) = rule.fields();
            let i = index.unwrap_or_else(|| {
                tables.push(Table::new());
                tables.len() - 1
            });
            let table = tables
                .get_mut(i)
                .ok_or_else(|| io::Error::other("Rule no longer exists"))?;
            let encode = |action: Action| {
                let steps: Vec<_> = action
                    .steps()
                    .into_iter()
                    .filter(|s| *s != "keep")
                    .collect();
                match steps.as_slice() {
                    [one] => value(*one),
                    _ => value(steps.into_iter().collect::<toml_edit::Array>()),
                }
            };
            let branch = rule.branch_fields();
            for (key, mut item) in [
                ("when", value(when)),
                ("value", value(arg.as_str())),
                ("action", encode(action)),
                (
                    "if",
                    branch
                        .as_ref()
                        .map_or(Item::None, |(kind, _, _)| value(*kind)),
                ),
                (
                    "if_value",
                    branch
                        .as_ref()
                        .map_or(Item::None, |(_, arg, _)| value(arg.as_str())),
                ),
                ("else", rule.otherwise.map_or(Item::None, encode)),
                ("priority", value(priority)),
            ] {
                if item.is_none() {
                    table.remove(key);
                    continue;
                }
                if key == "priority" && priority == "normal" && !table.contains_key(key) {
                    continue;
                }
                if let Some(old) = table.get(key).and_then(Item::as_value)
                    && let Some(new_val) = item.as_value_mut()
                {
                    *new_val.decor_mut() = old.decor().clone();
                }
                table.insert(key, item);
            }
        } else if let Some(i) = index {
            tables.remove(i);
        } else {
            return Err(io::Error::other("Select a rule to remove"));
        }
        let text = doc.to_string();
        let next = Self::parse(text.clone())?;
        let _lock = Self::lock(path)?;
        let staged = crate::atomic::stage(path, text.as_bytes(), crate::atomic::Mode::Private)?;
        if Self::load(path)?.source != self.source {
            return Err(io::Error::other(
                "Workflows changed on disk. Reload before saving.",
            ));
        }
        staged.commit(path)?;
        Ok(next)
    }
}

impl Appearance {
    pub(crate) fn with_context(&self, profile: Profile) -> Self {
        let mut next = self.clone();
        if let Some(manual) = self.requested {
            (next.finish, next.shape, next.accent) = (manual.finish, manual.shape, manual.accent);
        }
        next.profile = profile;
        next.apply_profile();
        next.apply_contrast();
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_and_exit_follow_priority_instead_of_file_order() {
        let rules = Rules::parse(
            r#"
            [battery]
            profile = "studio"
            at_or_below = 25
            [work]
            profile = "notebook"
            apps = ["editor", "game"]
            [gaming]
            profile = "glass"
            apps = ["game"]
            [presentation]
            profile = "custom"
            fullscreen_apps = ["slides"]
        "#,
        )
        .unwrap();
        let mut now = Snapshot {
            app: Some("game".into()),
            fullscreen: true,
            casting: true,
            battery: Some(25),
            ..Snapshot::default()
        };
        assert_eq!(rules.select(&now), Some(Profile::Custom));
        now.casting = false;
        assert_eq!(rules.select(&now), Some(Profile::Glass));
        now.fullscreen = false;
        assert_eq!(rules.select(&now), Some(Profile::Notebook));
        now.app = Some("game-other".into());
        assert_eq!(rules.select(&now), Some(Profile::Studio));
        now.battery = Some(26);
        assert_eq!(rules.select(&now), None);
        now.app = Some("slides".into());
        now.fullscreen = true;
        assert_eq!(rules.select(&now), Some(Profile::Custom));
        assert_eq!(Rules::default().select(&now), None);
    }

    #[test]
    fn focused_workspace_precedes_battery_and_time_but_yields_to_apps() {
        let rules = Rules::parse(
            r#"
            [[time]]
            start = "09:00"
            end = "17:00"
            profile = "custom"
            [battery]
            profile = "studio"
            [[workspace]]
            name = "Code"
            profile = "notebook"
            [[workspace]]
            index = 2
            profile = "glass"
            [work]
            apps = ["editor"]
            profile = "studio"
        "#,
        )
        .unwrap();
        let mut now = Snapshot {
            app: Some("editor".into()),
            workspace_name: Some("Code".into()),
            workspace_index: Some(2),
            time: Some(DayTime::parse("09:00").unwrap()),
            battery: Some(20),
            ..Snapshot::default()
        };
        assert_eq!(rules.select(&now), Some(Profile::Studio));
        now.app = None;
        assert_eq!(rules.select(&now), Some(Profile::Notebook));
        now.workspace_name = Some("code".into());
        assert_eq!(rules.select(&now), Some(Profile::Glass));
        now.workspace_index = None;
        assert_eq!(rules.select(&now), Some(Profile::Studio));
        now.battery = None;
        assert_eq!(rules.select(&now), Some(Profile::Custom));
        now.time = Some(DayTime::parse("17:00").unwrap());
        assert_eq!(rules.select(&now), None);
    }

    #[test]
    fn local_windows_cross_midnight_and_fall_through_at_the_end() {
        let rules = Rules::parse(
            r#"
            [[time]]
            start = "22:45"
            end = "06:15"
            profile = "studio"
            [[time]]
            start = "06:00"
            end = "08:30"
            profile = "glass"
        "#,
        )
        .unwrap();
        assert!(rules.enabled());
        assert_eq!(rules.select(&Snapshot::default()), None);
        let at = |time| {
            rules.select(&Snapshot {
                time: Some(DayTime::parse(time).unwrap()),
                ..Snapshot::default()
            })
        };
        assert_eq!(at("22:44"), None);
        assert_eq!(at("22:45"), Some(Profile::Studio));
        assert_eq!(at("00:00"), Some(Profile::Studio));
        assert_eq!(at("06:14"), Some(Profile::Studio));
        assert_eq!(at("06:15"), Some(Profile::Glass));
        assert_eq!(at("08:30"), None);
    }

    #[test]
    fn workflows_yield_to_contexts_and_use_first_match() {
        let mut rules = Rules::parse("[work]\napps=['editor']\nprofile='glass'").unwrap();
        rules.workflows = [
            ("app", "editor", "performance"),
            ("workspace", "Code", "studio"),
            ("index", "2", "notebook"),
            ("battery", "20", "saver"),
            ("charging", "", "performance"),
            ("time", "22:00-07:00", "custom"),
        ]
        .into_iter()
        .map(|(kind, value, action)| Workflow::new(kind, value, action).unwrap())
        .collect();
        assert!(rules.timed());
        let mut now = Snapshot {
            app: Some("editor".into()),
            workspace_name: Some("Code".into()),
            workspace_index: Some(2),
            battery: Some(20),
            time: Some(DayTime::parse("00:00").unwrap()),
            ..Snapshot::default()
        };
        assert_eq!(rules.action(&now), Some(Action::profile(Profile::Glass)));
        rules.work = None;
        assert!(rules.enabled());
        assert_eq!(
            rules.action(&now),
            Some(Action::parse(["performance"]).unwrap())
        );
        now.app = Some("editor-extra".into());
        assert_eq!(rules.action(&now), Some(Action::profile(Profile::Studio)));
        now.workspace_name = None;
        assert_eq!(rules.action(&now), Some(Action::profile(Profile::Notebook)));
        now.workspace_index = None;
        assert_eq!(rules.action(&now), Some(Action::parse(["saver"]).unwrap()));
        now.battery = None;
        now.charging = true;
        assert_eq!(
            rules.action(&now),
            Some(Action::parse(["performance"]).unwrap())
        );
        now.charging = false;
        assert_eq!(rules.action(&now), Some(Action::profile(Profile::Custom)));
        now.time = Some(DayTime::parse("07:00").unwrap());
        assert_eq!(rules.action(&now), None);
    }

    #[test]
    fn higher_priority_app_adapts_then_yields_to_workspace() {
        let file = WorkflowFile::parse(
            r#"
            [[rule]]
            when = "workspace"
            value = "Code"
            action = "studio"
            [[rule]]
            when = "app"
            value = "editor"
            priority = "high"
            action = ["glass", "square", "adaptive"]
        "#
            .into(),
        )
        .unwrap();
        let rules = Rules {
            workflows: file.rules,
            ..Rules::default()
        };
        let mut now = Snapshot {
            app: Some("editor".into()),
            workspace_name: Some("Code".into()),
            battery: Some(21),
            ..Snapshot::default()
        };
        let base = Appearance {
            blur_enabled: true,
            ..Appearance::default()
        };
        let current = |snapshot: &Snapshot| rules.action(snapshot).unwrap().apply(&base);
        let active = current(&now);
        assert_eq!(active.profile, Profile::Glass);
        assert_eq!(active.shape, Corners::Square);
        assert!(!active.blur_enabled);
        assert_eq!(active.finish, crate::look::Finish::Blur);
        now.battery = Some(20);
        assert_eq!(current(&now).finish, active.finish.solid(active.tone));
        now.battery = None;
        assert!(current(&now).blur_enabled);
        now.app = None;
        assert_eq!(current(&now), base.with_context(Profile::Studio));
        now.workspace_name = None;
        assert_eq!(rules.action(&now), None);
    }

    #[test]
    fn branches_stay_within_event_and_skip_missing_weather() {
        let file = WorkflowFile::parse(
            r#"
            [[rule]]
            when = "time"
            value = "22:00-07:00"
            if = "weather"
            if_value = "rain"
            action = ["notebook", "dynamic"]
            else = "glass"
            [[rule]]
            when = "app"
            value = "editor"
            action = "studio"
        "#
            .into(),
        )
        .unwrap();
        let rules = Rules {
            workflows: file.rules,
            ..Rules::default()
        };
        assert!(rules.timed() && rules.uses_weather());
        let mut now = Snapshot {
            app: Some("editor".into()),
            time: Some(DayTime::parse("00:01").unwrap()),
            ..Snapshot::default()
        };
        assert_eq!(rules.action(&now), Some(Action::profile(Profile::Studio)));
        now.weather = Some("clear");
        assert_eq!(rules.action(&now), Some(Action::profile(Profile::Glass)));
        now.weather = Some("rain");
        assert_eq!(rules.action(&now), Some(Action::profile(Profile::Notebook)));
        now.fullscreen = true;
        assert_eq!(rules.action(&now).unwrap().power, Some(Power::Performance));
        now.battery = Some(20);
        assert_eq!(rules.action(&now).unwrap().power, Some(Power::Saver));
        now.time = Some(DayTime::parse("07:00").unwrap());
        assert_eq!(rules.action(&now), Some(Action::profile(Profile::Studio)));
    }

    #[test]
    fn conditional_time_arms_clock_and_false_without_else_yields() {
        let rule = Workflow::new("app", "editor", "glass")
            .unwrap()
            .branch("time", "08:00-12:00", None)
            .unwrap();
        let rules = Rules {
            workflows: vec![rule],
            ..Rules::default()
        };
        assert!(rules.timed());
        assert!(!rules.uses_weather());
        let now = Snapshot {
            app: Some("editor".into()),
            time: Some(DayTime::parse("12:00").unwrap()),
            ..Snapshot::default()
        };
        assert_eq!(rules.action(&now), None);
    }

    #[test]
    fn invalid_or_executable_workflows_are_rejected() {
        for fields in [
            "action=[]",
            "action='studio'\nelse='glass'",
            "action='studio'\nif='charging'",
            "action='studio'\nif_value='rain'",
            "action='studio'\nif='weather'\nif_value='unknown'",
            "action='studio'\nif='weather'\nif_value='rain'\nelse=['exec']",
            "action=['studio','exec']",
            "action=['studio','glass']",
            "action=['saver','square']",
            "action='glass'\npriority='urgent'",
        ] {
            assert!(
                WorkflowFile::parse(format!("[[rule]]\nwhen='app'\nvalue='editor'\n{fields}"))
                    .is_err()
            );
        }
        for (kind, value, action) in [
            ("app", " ", "studio"),
            ("workspace", "Code\n", "studio"),
            ("index", "0", "glass"),
            ("time", "07:00-07:00", "custom"),
            ("battery", "101", "saver"),
            ("charging", "10", "performance"),
            ("app", "editor", "exec"),
            ("unknown", "", "studio"),
        ] {
            assert!(Workflow::new(kind, value, action).is_err());
        }
        assert!(
            WorkflowFile::parse(
                "[[rule]]\nwhen='app'\nvalue='editor'\naction='studio'\ncommand='foo'".into()
            )
            .is_err()
        );
        assert!(WorkflowFile::parse(" ".repeat(LIMIT as usize + 1)).is_err());
    }

    #[test]
    fn editor_round_trips_and_refuses_stale_or_linked_files() {
        let dir = env::temp_dir().join(format!("kanade-workflows-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("workflows.toml");
        let empty = WorkflowFile::load(&path).unwrap();
        let app = Workflow::new("app", "editor", "studio").unwrap();
        let first = empty.save(&path, None, Some(app.clone())).unwrap();
        assert!(empty.save(&path, None, Some(app)).is_err());
        let time = Workflow::build(
            "time",
            "22:00-07:00",
            Action::parse(["notebook", "rounded", "saver"]).unwrap(),
            "low",
        )
        .unwrap();
        let branched = time
            .clone()
            .branch(
                "weather",
                "snow",
                Some(Action::parse(["glass", "dynamic"]).unwrap()),
            )
            .unwrap();
        let saved = first.save(&path, Some(0), Some(branched.clone())).unwrap();
        assert_eq!(
            WorkflowFile::load(&path).unwrap().rules[0].branch_fields(),
            branched.branch_fields()
        );
        let edited = saved.save(&path, Some(0), Some(time.clone())).unwrap();
        assert!(edited.rules[0].branch_fields().is_none());
        let loaded = WorkflowFile::load(&path).unwrap();
        assert_eq!(loaded.rules[0].fields(), time.fields());
        assert!(first.save(&path, Some(0), None).is_err());
        edited.save(&path, Some(0), None).unwrap();
        assert!(WorkflowFile::load(&path).unwrap().rules.is_empty());
        let link = dir.join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(WorkflowFile::load(&link).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn read_contexts_rejects_symlink_with_nofollow() {
        let dir = env::temp_dir().join(format!("kanade-contexts-symlink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let real = dir.join("real.toml");
        let link = dir.join("contexts.toml");
        fs::write(
            &real,
            "[battery]
profile = 'glass'
",
        )
        .unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let opened = fs::OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW).bits() as i32,
            )
            .open(&link);
        assert!(opened.is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_rule_rejects_the_whole_file() {
        for text in [
            "[work]\nprofile='glass'\napps=[]",
            "[gaming]\nprofile='glass'\napps=[' ']",
            "[presentation]\nprofile='studio'\ncommand='foo'",
            "[work]\nprofile='unknown'\napps=['editor']",
            "[battery]\nprofile='glass'\nat_or_below=101",
            "[battery]\nprofile='glass'\n[other]",
            "[[workspace]]\nprofile='glass'\nindex=0",
            "[[workspace]]\nprofile='glass'\nname=' '",
            "[[workspace]]\nprofile='glass'\nname='code'\nindex=2",
            "[[workspace]]\nprofile='glass'",
            "[[time]]\nprofile='glass'\nstart='24:00'\nend='06:00'",
            "[[time]]\nprofile='glass'\nstart='06:00'\nend='06:00'",
        ] {
            assert!(Rules::parse(text).is_err(), "{text}");
        }
    }
}
