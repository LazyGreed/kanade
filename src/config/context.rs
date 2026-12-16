//! Temporary shell profiles. The rule file lives below the layer directory so Settings never merges it.
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::{env, fs};

use serde::{Deserialize, Deserializer, de};

use super::{Appearance, DayTime, Profile};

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
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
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
                .any(|rule| matches!(rule.when, Trigger::Time(..)))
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
        self.select(now).map(Action::Profile).or_else(|| {
            self.workflows
                .iter()
                .find(|rule| rule.when.matches(now))
                .map(|rule| rule.action)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Profile(Profile),
    Saver,
    Performance,
}

impl Action {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Profile(p) => p.name(),
            Self::Saver => "saver",
            Self::Performance => "performance",
        }
    }

    pub(crate) fn apply(self, base: &Appearance) -> Appearance {
        if let Self::Profile(profile) = self {
            return base.with_context(profile);
        }
        let mut next = base.clone();
        next.blur_enabled = false;
        if self == Self::Saver {
            next.finish = next.finish.solid(next.tone);
        }
        next
    }
}

#[derive(Clone)]
enum Trigger {
    Workspace(String),
    Index(u32),
    App(String),
    Time(DayTime, DayTime),
    Battery(u8),
    Charging,
}

impl Trigger {
    fn matches(&self, now: &Snapshot) -> bool {
        match self {
            Self::Workspace(name) => now.workspace_name.as_ref() == Some(name),
            Self::Index(n) => now.workspace_index == Some(*n),
            Self::App(id) => now.app.as_ref() == Some(id),
            Self::Time(start, end) => now.time.is_some_and(|t| in_window(*start, *end, t)),
            Self::Battery(limit) => now.battery.is_some_and(|pct| pct <= *limit),
            Self::Charging => now.charging,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Workflow {
    when: Trigger,
    action: Action,
}

impl Workflow {
    pub(crate) fn new(kind: &str, value: &str, action: &str) -> io::Result<Self> {
        let action = match action {
            "saver" => Action::Saver,
            "performance" => Action::Performance,
            name if Profile::NAMES.contains(&name) => Action::Profile(Profile::named(name)),
            _ => return Err(io::Error::other("Unknown automation action")),
        };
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
                "charging" if value.is_empty() => Trigger::Charging,
                _ => return Err(io::Error::other("Invalid automation trigger or value")),
            };
        Ok(Self { when, action })
    }

    pub(crate) fn fields(&self) -> (&'static str, String, &'static str) {
        let (kind, value) = match &self.when {
            Trigger::Workspace(s) => ("workspace", s.clone()),
            Trigger::App(s) => ("app", s.clone()),
            Trigger::Index(n) => ("index", n.to_string()),
            Trigger::Time(s, e) => ("time", format!("{s}-{e}")),
            Trigger::Battery(n) => ("battery", n.to_string()),
            Trigger::Charging => ("charging", String::new()),
        };
        (kind, value, self.action.key())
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

    fn parse(text: String) -> io::Result<Self> {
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
            action: String,
        }
        let document: Document =
            toml::from_str(&text).map_err(|e| io::Error::other(e.message().to_owned()))?;
        let rules = document
            .rule
            .into_iter()
            .map(|e| Workflow::new(&e.when, &e.value, &e.action))
            .collect::<io::Result<_>>()?;
        Ok(Self {
            source: Some(text),
            rules,
        })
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
            let (when, arg, action) = rule.fields();
            let i = index.unwrap_or_else(|| {
                tables.push(Table::new());
                tables.len() - 1
            });
            let table = tables.get_mut(i).unwrap();
            for (key, v) in [("when", when), ("value", arg.as_str()), ("action", action)] {
                let mut item = value(v);
                if let Some(old) = table.get(key).and_then(Item::as_value) {
                    *item.as_value_mut().unwrap().decor_mut() = old.decor().clone();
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
        assert_eq!(rules.action(&now), Some(Action::Profile(Profile::Glass)));
        rules.work = None;
        assert!(rules.enabled());
        assert_eq!(rules.action(&now), Some(Action::Performance));
        now.app = Some("editor-extra".into());
        assert_eq!(rules.action(&now), Some(Action::Profile(Profile::Studio)));
        now.workspace_name = None;
        assert_eq!(rules.action(&now), Some(Action::Profile(Profile::Notebook)));
        now.workspace_index = None;
        assert_eq!(rules.action(&now), Some(Action::Saver));
        now.battery = None;
        now.charging = true;
        assert_eq!(rules.action(&now), Some(Action::Performance));
        now.charging = false;
        assert_eq!(rules.action(&now), Some(Action::Profile(Profile::Custom)));
        now.time = Some(DayTime::parse("07:00").unwrap());
        assert_eq!(rules.action(&now), None);
    }

    #[test]
    fn invalid_or_executable_workflows_are_rejected() {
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
        let time = Workflow::new("time", "22:00-07:00", "saver").unwrap();
        let edited = first.save(&path, Some(0), Some(time.clone())).unwrap();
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
