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
        if self.start < self.end {
            self.start <= at && at < self.end
        } else {
            self.start <= at || at < self.end
        }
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
    pub workspace_name: Option<String>,
    pub workspace_index: Option<u32>,
    pub time: Option<DayTime>,
}

impl Rules {
    pub(crate) fn read(problems: &mut Vec<String>, applied: &mut Vec<PathBuf>) -> Self {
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
    }

    pub(crate) fn enabled(&self) -> bool {
        self.presentation.is_some()
            || self.gaming.is_some()
            || self.work.is_some()
            || self.battery.is_some()
            || !self.workspace.is_empty()
            || self.timed()
    }

    pub(crate) fn select(&self, now: &Snapshot) -> Option<Profile> {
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
