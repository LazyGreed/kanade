use crate::config::{
    DESK_FACES, DayTime,
    context::{Rules, Workflow},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn normalize(name: &str, text: &str) -> Option<String> {
    match name {
        "desk-canvas.json" | "desk-backgrounds.json" => {
            type Canvas = BTreeMap<String, (bool, Vec<String>)>;
            type Backgrounds = BTreeMap<String, Vec<String>>;
            let valid = |monitor: &str, faces: &[String]| {
                !monitor.contains(char::is_control)
                    && faces.iter().all(|s| DESK_FACES.contains(&s.as_str()))
                    && faces.iter().collect::<BTreeSet<_>>().len() == faces.len()
            };
            if name == "desk-canvas.json" {
                let prefs: Canvas = serde_json::from_str(text).ok()?;
                if prefs.iter().all(|(key, (_, faces))| valid(key, faces)) {
                    return serde_json::to_string(&prefs).ok();
                }
            } else {
                let prefs: Backgrounds = serde_json::from_str(text).ok()?;
                if prefs.iter().all(|(key, faces)| valid(key, faces)) {
                    return serde_json::to_string(&prefs).ok();
                }
            }
            None
        }
        "dock-design.json" if text.len() <= 1024 => {
            let prefs: BTreeMap<String, String> = serde_json::from_str(text).ok()?;
            for (key, value) in &prefs {
                match (key.as_str(), value.as_str()) {
                    ("curve", "classic" | "focused" | "broad")
                    | ("indicator", "adaptive" | "dot" | "bar")
                    | ("separator", "line" | "short" | "gap")
                    | ("icons", "original" | "tile" | "circle") => (),
                    _ => return None,
                }
            }
            serde_json::to_string(&prefs).ok()
        }
        "contexts.toml" | "workflows.toml" if text.len() <= 16384 => {
            let table = text.parse::<toml::Table>().ok()?;
            if name == "contexts.toml" {
                toml::from_str::<Rules>(text).ok()?;
                if table
                    .get("battery")
                    .and_then(|b| b.get("at_or_below"))
                    .and_then(toml::Value::as_integer)
                    .is_some_and(|n| n > 100)
                {
                    return None;
                }
                for rule in table
                    .get("workspace")
                    .and_then(toml::Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let name = rule.get("name").and_then(toml::Value::as_str);
                    if name.is_some() == rule.get("index").is_some()
                        || name.is_some_and(|n| n.trim().is_empty() || n.contains(char::is_control))
                    {
                        return None;
                    }
                }
                for rule in table
                    .get("time")
                    .and_then(toml::Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if DayTime::parse(rule.get("start")?.as_str()?).ok()?
                        == DayTime::parse(rule.get("end")?.as_str()?).ok()?
                    {
                        return None;
                    }
                }
            } else {
                if table.keys().any(|k| k != "rule") {
                    return None;
                }
                if let Some(rules) = table.get("rule") {
                    for rule in rules.as_array()? {
                        let fields = rule.as_table()?;
                        if fields.len() != 3 {
                            return None;
                        }
                        Workflow::new(
                            fields.get("when")?.as_str()?,
                            fields.get("value")?.as_str()?,
                            fields.get("action")?.as_str()?,
                        )
                        .ok()?;
                    }
                }
            }
            toml::to_string(&table).ok().filter(|s| s.len() <= 16384)
        }
        _ => None,
    }
}
