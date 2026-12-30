//! Umbriel's output IPC properties and validated config persistence.

use super::{Edit, Output, Port, RunError, Session, Vrr};
use crate::sources::{json::Json, umbriel};
use crate::umbriel_config::{self, Editor};

pub const KEYS: &[&str] = &["enabled", "mode", "position", "scale", "transform", "vrr"];

pub fn editor() -> Result<Editor<'static>, String> {
    Ok(Editor {
        file: umbriel_config::target(None)?,
        state: umbriel_config::state()?,
        validate: &umbriel_config::validate_umbriel,
        now_ms: umbriel_config::now_ms,
    })
}

pub fn path(output: &str, key: &str) -> String {
    format!("output.{}.{key}", crate::sources::json::quote(output))
}

fn vrr(vrr: Vrr) -> &'static str {
    match vrr {
        Vrr::Off => "disabled",
        Vrr::On => "always",
        Vrr::OnDemand => "fullscreen",
    }
}

pub fn property(edit: &Edit) -> (&'static str, Json) {
    match edit {
        Edit::Enabled(value) => ("enabled", Json::from(*value)),
        Edit::Mode(mode) => ("mode", Json::from(mode.text())),
        Edit::Scale(value) => ("scale", Json::from(*value)),
        Edit::Transform(value) => ("transform", Json::from(value.name())),
        Edit::Vrr(value) => ("vrr", Json::from(vrr(*value))),
        Edit::Position(x, y) => ("position", serde_json::json!([x, y])),
    }
}

/// The controller's command vocabulary also describes its recovery plan.
pub fn properties(args: &[String]) -> Result<serde_json::Map<String, Json>, String> {
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    let (key, value) = match words.as_slice() {
        ["on"] => ("enabled", Json::from(true)),
        ["off"] => ("enabled", Json::from(false)),
        ["mode", mode] => ("mode", Json::from(*mode)),
        ["scale", scale] => (
            "scale",
            Json::from(scale.parse::<f64>().map_err(|e| e.to_string())?),
        ),
        ["transform", transform] => ("transform", Json::from(*transform)),
        ["vrr", "off"] => ("vrr", Json::from("disabled")),
        ["vrr", "on"] => ("vrr", Json::from("always")),
        ["vrr", "--on-demand", "on"] => ("vrr", Json::from("fullscreen")),
        ["position", "set", "--", x, y] => (
            "position",
            serde_json::json!([
                x.parse::<i32>().map_err(|e| e.to_string())?,
                y.parse::<i32>().map_err(|e| e.to_string())?
            ]),
        ),
        _ => return Err("unsupported Umbriel output property".into()),
    };
    Ok([(key.to_owned(), value)].into_iter().collect())
}

pub fn run(output: &str, args: &[String]) -> Result<(), RunError> {
    let properties = properties(args).map_err(RunError::Refused)?;
    umbriel::set_output(output, &properties).map_err(|why| {
        if why.starts_with("umbriel rejected request:") {
            RunError::Refused(why)
        } else {
            RunError::Unanswered(why)
        }
    })
}

pub(super) const UNSUPPORTED: &str = "umbriel rejected request: unknown action: output-set";

enum RuntimeValue {
    Auto,
    Configured,
    Override(Json),
}

const SCALE_EPSILON: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OverrideKind {
    Mode,
    Scale,
    Transform,
    Enabled,
    Vrr,
}

impl OverrideKind {
    pub const ALL: [Self; 5] = [
        Self::Mode,
        Self::Scale,
        Self::Transform,
        Self::Enabled,
        Self::Vrr,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Mode => "mode",
            Self::Scale => "scale",
            Self::Transform => "transform",
            Self::Enabled => "enabled",
            Self::Vrr => "vrr",
        }
    }

    pub fn json_key(self) -> &'static str {
        match self {
            Self::Mode => "mode_override",
            Self::Scale => "scale_override",
            Self::Transform => "transform_override",
            Self::Enabled => "enabled_override",
            Self::Vrr => "vrr_override",
        }
    }

    /// Umbriel 1.1.0 leaves `mode` and `transform` active after `config-unset` alone; `vrr`
    /// revert behavior is unverifiable on headless outputs, so treat it conservatively too.
    pub fn restores_before_unset(self) -> bool {
        matches!(self, Self::Mode | Self::Transform | Self::Vrr)
    }

    pub fn from_edit(edit: &Edit) -> Option<Self> {
        match edit {
            Edit::Mode(_) => Some(Self::Mode),
            Edit::Scale(_) => Some(Self::Scale),
            Edit::Transform(_) => Some(Self::Transform),
            Edit::Enabled(_) => Some(Self::Enabled),
            Edit::Vrr(_) => Some(Self::Vrr),
            Edit::Position(..) => None,
        }
    }

    fn valid_value(self, value: &Json) -> bool {
        match self {
            Self::Mode => value.as_str().is_some_and(|text| !text.is_empty()),
            Self::Scale => value.as_f64().is_some_and(f64::is_finite),
            Self::Transform => value
                .as_str()
                .is_some_and(|name| super::Transform::from_name(name).is_some()),
            Self::Enabled => value.is_boolean(),
            Self::Vrr => value.as_str().is_some_and(|mode| {
                matches!(mode, "disabled" | "always" | "fullscreen" | "fullscreen_any")
            }),
        }
    }

    fn values_match(self, a: &Json, b: &Json) -> bool {
        match self {
            Self::Scale => match (a.as_f64(), b.as_f64()) {
                (Some(left), Some(right)) => {
                    left.is_finite() && right.is_finite() && (left - right).abs() <= SCALE_EPSILON
                }
                _ => false,
            },
            _ => a == b,
        }
    }

    fn previous_value(self, previous: &super::Previous) -> Result<Json, String> {
        match self {
            Self::Mode => previous
                .mode
                .as_deref()
                .map(Json::from)
                .ok_or_else(|| "is on a custom mode".into()),
            Self::Scale => previous
                .scale
                .is_finite()
                .then(|| Json::from(previous.scale))
                .ok_or_else(|| "has an invalid current scale".into()),
            Self::Transform => Ok(Json::from(previous.transform.name())),
            Self::Enabled => Ok(Json::from(previous.enabled)),
            Self::Vrr => Ok(Json::from(vrr(previous.vrr))),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct PropertyOverride {
    pub kind: OverrideKind,
    pub output: String,
    pub previous: Json,
    /// Override values Kanade may have left live (target, plus prior or `previous` on retry).
    pub expected: Vec<Json>,
}

impl PropertyOverride {
    pub fn to_json(&self) -> Json {
        serde_json::json!({
            "output": self.output,
            "previous": self.previous,
            "expected": self.expected,
        })
    }

    pub fn from_json(kind: OverrideKind, json: &Json) -> Option<Self> {
        let output = json.get("output")?.as_str()?.to_owned();
        let previous = json.get("previous")?.clone();
        if !kind.valid_value(&previous) {
            return None;
        }
        let expected: Vec<Json> = json.get("expected")?.as_array()?.to_vec();
        if expected.is_empty() || !expected.iter().all(|value| kind.valid_value(value)) {
            return None;
        }
        Some(Self {
            kind,
            output,
            previous,
            expected,
        })
    }

    pub fn with_expected_previous(&self) -> Self {
        Self {
            expected: vec![self.previous.clone()],
            ..self.clone()
        }
    }

    fn matches(&self, value: &Json) -> bool {
        self.expected
            .iter()
            .any(|expected| self.kind.values_match(expected, value))
    }
}

fn runtime_value(port: &dyn Port, name: &str, key: &str) -> Result<RuntimeValue, String> {
    let full_key = path(name, key);
    let request = serde_json::json!({"cmd":"config-get","args":[full_key]});
    let reply = port.position_request(&request.to_string())?;
    if let Some(err) = reply["err"].as_str() {
        return if err.starts_with("unknown config key: ") {
            Ok(RuntimeValue::Auto)
        } else {
            Err(err.to_owned())
        };
    }
    let active = &reply["ok"];
    match active["override"].as_bool() {
        Some(true) => Ok(RuntimeValue::Override(active["value"].clone())),
        Some(false) => Ok(RuntimeValue::Configured),
        None => Err(format!(
            "Cannot determine whether {full_key} has a runtime override"
        )),
    }
}

fn change_value(
    port: &dyn Port,
    name: &str,
    key: &str,
    value: Option<String>,
) -> Result<(), String> {
    let full_key = path(name, key);
    let unset = value.is_none();
    let request = match value {
        Some(toml_value) => {
            serde_json::json!({"cmd":"config-set","args":[full_key, toml_value]})
        }
        None => serde_json::json!({"cmd":"config-unset","args":[full_key]}),
    };
    let reply = port.position_request(&request.to_string())?;
    if unset
        && reply["err"]
            .as_str()
            .is_some_and(|e| e.starts_with("no runtime override at "))
    {
        return Ok(());
    }
    umbriel::decode_response(&reply.to_string())
}

pub(super) fn verify_positions(
    port: &dyn Port,
    positions: &[(String, [i32; 2])],
) -> Result<(), String> {
    for (name, coords) in positions {
        if !matches!(runtime_value(port, name, "position")?, RuntimeValue::Override(value) if value == serde_json::json!(coords))
        {
            return Err(format!("{name} position changed outside Settings"));
        }
    }
    Ok(())
}

pub(super) fn clear_positions(
    port: &dyn Port,
    positions: &[(String, [i32; 2])],
) -> Result<(), String> {
    for (name, coords) in positions {
        if matches!(runtime_value(port, name, "position")?, RuntimeValue::Override(value) if value == serde_json::json!(coords))
        {
            change_value(port, name, "position", None)?;
        }
    }
    Ok(())
}

pub(super) fn verify_override(
    port: &dyn Port,
    prop: Option<&PropertyOverride>,
) -> Result<(), String> {
    let Some(prop) = prop else {
        return Ok(());
    };
    let key = prop.kind.key();
    if !matches!(
        runtime_value(port, &prop.output, key)?,
        RuntimeValue::Override(value) if prop.matches(&value)
    ) {
        return Err(format!("{} {key} changed outside Settings", prop.output));
    }
    Ok(())
}

/// Clears an owned runtime override. When `restore` is true, reapplies `previous` first before
/// calling `config-unset`. On error, the bool reports whether `config-set previous` already
/// succeeded before `config-unset` failed.
pub(super) fn clear_override(
    port: &dyn Port,
    prop: &PropertyOverride,
    restore: bool,
) -> Result<(), (String, bool)> {
    let key = prop.kind.key();
    let current = runtime_value(port, &prop.output, key).map_err(|why| (why, false))?;
    if !matches!(current, RuntimeValue::Override(value) if prop.matches(&value)) {
        return Ok(());
    }
    if restore {
        change_value(port, &prop.output, key, Some(prop.previous.to_string()))
            .map_err(|why| (why, false))?;
    }
    change_value(port, &prop.output, key, None).map_err(|why| (why, restore))
}

// Umbriel 1.0 places automatic outputs to the right of explicitly positioned ones.
// Pin the other screen first when that would move it away from the requested edge.
fn plan_positions(
    port: &dyn Port,
    session: &Session,
    outputs: &[Output],
    coords: [i32; 2],
) -> Result<Vec<(String, [i32; 2])>, String> {
    let name = &session.output;
    if session.positions.is_empty() {
        if matches!(
            runtime_value(port, name, "position")?,
            RuntimeValue::Override(_)
        ) {
            return Err(format!("{name} already has a runtime position override"));
        }
    } else {
        verify_positions(port, &session.positions)?;
    }
    let mut positions = vec![(name.clone(), coords)];
    if let Some(pin) = session.positions.get(1) {
        positions.push(pin.clone());
    } else {
        let mut others = outputs.iter().filter(|o| o.name != *name && o.enabled());
        if let Some(other) = others.next()
            && others.next().is_none()
            && let Some(rect) = other.logical
            && let Some(moving) = outputs
                .iter()
                .find(|o| o.name == *name)
                .and_then(|o| o.logical)
            && (coords[0].checked_add_unsigned(moving.width) != Some(rect.x) || rect.y != 0)
            && matches!(
                runtime_value(port, &other.name, "position")?,
                RuntimeValue::Auto
            )
            && !port.has_saved_position(&other.name)?
        {
            positions.push((other.name.clone(), [rect.x, rect.y]));
        }
    }
    Ok(positions)
}

pub(super) fn try_position(
    port: &dyn Port,
    session: &mut Session,
    file: &std::path::Path,
    outputs: &[Output],
    coords: [i32; 2],
) -> Result<(), RunError> {
    let positions = plan_positions(port, session, outputs, coords).map_err(RunError::Refused)?;
    // A crash before config-set replies can leave either target position live.
    let mut journal = positions.clone();
    journal.extend(session.positions.first().cloned());
    super::write_pending(
        file,
        &session.output,
        &session.previous,
        &[Edit::Position(coords[0], coords[1])],
        session.taken,
        false,
        &journal,
        session.property_override.as_ref(),
    )
    .map_err(RunError::Refused)?;
    let pinned = session.positions.get(1).is_some();
    session.positions = journal;
    // A failed second request can leave the first override live, even on refusal.
    if !pinned && let Some((name, position)) = positions.get(1) {
        change_value(
            port,
            name,
            "position",
            Some(serde_json::json!(position).to_string()),
        )
        .map_err(RunError::Unanswered)?;
    }
    change_value(
        port,
        &session.output,
        "position",
        Some(serde_json::json!(coords).to_string()),
    )
    .map_err(RunError::Unanswered)?;
    session.positions = positions;
    Ok(())
}

pub(super) fn try_override(
    port: &dyn Port,
    session: &mut Session,
    file: &std::path::Path,
    edit: &Edit,
    vrr_raw: Option<&str>,
) -> Result<(), RunError> {
    let kind = OverrideKind::from_edit(edit)
        .ok_or_else(|| RunError::Refused("unsupported Umbriel runtime override".into()))?;
    let key = kind.key();
    let (_, target) = property(edit);
    let name = session.output.clone();
    if !kind.valid_value(&target) {
        return Err(RunError::Refused(format!("{name}: invalid {key}")));
    }
    let (previous, expected) = match &session.property_override {
        None => {
            let previous = if kind == OverrideKind::Vrr
                && session.previous.vrr == Vrr::OnDemand
                && vrr_raw == Some("fullscreen_any")
            {
                Json::from("fullscreen_any")
            } else {
                kind.previous_value(&session.previous)
                    .map_err(|why| RunError::Refused(format!("{name} {why}")))?
            };
            if matches!(runtime_value(port, &name, key).map_err(RunError::Refused)?, RuntimeValue::Override(_))
            {
                return Err(RunError::Refused(format!(
                    "{name} already has a runtime {key} override"
                )));
            }
            (previous, Vec::new())
        }
        Some(current) => {
            if current.kind != kind {
                return Err(RunError::Refused(format!(
                    "Keep or revert the {} first",
                    current.kind.key()
                )));
            }
            verify_override(port, Some(current)).map_err(RunError::Refused)?;
            (current.previous.clone(), current.expected.clone())
        }
    };
    // A crash or timeout before config-set replies can leave either the target or prior value live.
    let mut journal_expected = vec![target.clone()];
    for prior in expected {
        if !kind.values_match(&prior, &target) {
            journal_expected.push(prior);
        }
    }
    let journal = PropertyOverride {
        kind,
        output: name.clone(),
        previous: previous.clone(),
        expected: journal_expected,
    };
    let field = edit.field();
    let mut applied: Vec<Edit> = session.edits.values().cloned().collect();
    applied.retain(|existing| existing.field() != field);
    applied.push(edit.clone());
    super::write_pending(
        file,
        &session.output,
        &session.previous,
        &applied,
        session.taken,
        false,
        &session.positions,
        Some(&journal),
    )
    .map_err(RunError::Refused)?;
    session.property_override = Some(journal);
    change_value(port, &name, key, Some(target.to_string())).map_err(RunError::Unanswered)?;
    session.property_override = Some(PropertyOverride {
        kind,
        output: name,
        previous,
        expected: vec![target],
    });
    Ok(())
}

pub(super) struct ResolvedTable {
    pub block: String,
    pub matched: Vec<String>,
    pub note: Option<String>,
}

pub(super) fn resolve_table(doc: &toml_edit::DocumentMut, output: &Output) -> ResolvedTable {
    let id = output.id();
    let matched: Vec<String> = doc
        .get("output")
        .and_then(toml_edit::Item::as_table_like)
        .map(|outputs| {
            outputs
                .iter()
                .filter(|(name, item)| item.is_table_like() && id.matches(name))
                .map(|(name, _)| name.to_owned())
                .collect()
        })
        .unwrap_or_default();
    if matched.is_empty() {
        return ResolvedTable {
            block: output.name.clone(),
            matched,
            note: None,
        };
    }
    if matched.len() == 1 {
        return ResolvedTable {
            block: matched[0].clone(),
            matched,
            note: None,
        };
    }
    let block = matched
        .iter()
        .find(|name| name.eq_ignore_ascii_case(&output.name))
        .cloned()
        .unwrap_or_else(|| matched[0].clone());
    let others = matched.len() - 1;
    let note = Some(format!(
        "{others} other output table{} match{} the same monitor; using [output.{}]",
        if others == 1 { "" } else { "s" },
        if others == 1 { "es" } else { "" },
        crate::sources::json::quote(&block),
    ));
    ResolvedTable {
        block,
        matched,
        note,
    }
}

pub(super) fn resolve_key(editor: &Editor, output: &Output) -> Result<String, String> {
    let text = match std::fs::read_to_string(&editor.file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(output.name.clone());
        }
        Err(error) => return Err(error.to_string()),
    };
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| error.to_string())?;
    Ok(resolve_table(&doc, output).block)
}

pub(super) fn has_saved_position(editor: &Editor, name: &str) -> Result<bool, String> {
    let key = path(name, "position");
    match editor.get(&key) {
        Ok(_) => Ok(true),
        Err(why) if why == format!("{key}: not set") => Ok(false),
        Err(why) => Err(why),
    }
}

pub fn write(
    editor: &Editor,
    output: &str,
    edits: &[&Edit],
    pin: Option<&(String, [i32; 2])>,
) -> Result<String, String> {
    let mut changes: Vec<_> = edits
        .iter()
        .map(|edit| {
            let (key, value) = property(edit);
            (path(output, key), value.to_string())
        })
        .collect();
    if let Some((name, coords)) = pin {
        let key = path(name, "position");
        if has_saved_position(editor, name)? {
            return Err(format!("{key} is already configured"));
        }
        changes.push((key, serde_json::json!(coords).to_string()));
    }
    editor.apply(
        &changes
            .iter()
            .map(|(path, value)| (path.as_str(), Some(value.as_str())))
            .collect::<Vec<_>>(),
    )
}

pub fn reload() -> Result<(), String> {
    use std::process::{Command, Stdio};
    let mut command = Command::new("umbriel");
    command.args(["msg", "config-reload"]).stdin(Stdio::null());
    match crate::appearance::child::run::<()>(
        command,
        "umbriel msg config-reload",
        std::time::Duration::from_secs(2),
        || None,
    ) {
        crate::appearance::child::Ran::Done(result) => result.map(|_| ()),
        crate::appearance::child::Ran::Superseded(()) => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Mode, Transform};
    use super::*;

    #[test]
    fn trial_and_config_use_the_same_properties() {
        for edit in [
            Edit::Enabled(false),
            Edit::Mode(Mode {
                width: 1920,
                height: 1080,
                refresh: 59940,
                preferred: true,
            }),
            Edit::Position(-1920, 10),
            Edit::Scale(1.25),
            Edit::Transform(Transform::R90),
            Edit::Vrr(Vrr::Off),
            Edit::Vrr(Vrr::On),
            Edit::Vrr(Vrr::OnDemand),
        ] {
            let (key, value) = property(&edit);
            assert_eq!(properties(&edit.args()).unwrap().get(key), Some(&value));
        }
    }

    #[test]
    fn config_round_trip_preserves_comments_and_undo_refuses_external_edits() {
        let dir =
            std::env::temp_dir().join(format!("kanade-umbriel-output-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        let original = "# user's config\n[layout]\ngap = 8 # keep\n";
        std::fs::write(&file, original).unwrap();
        let editor = Editor {
            file: file.clone(),
            state: dir.join("state"),
            validate: &|file| {
                std::fs::read_to_string(file)
                    .unwrap()
                    .parse::<toml_edit::DocumentMut>()
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            },
            now_ms: umbriel_config::now_ms,
        };
        let name = "DP.1";
        write(
            &editor,
            name,
            &[
                &Edit::Scale(2.0),
                &Edit::Position(-100, 20),
                &Edit::Vrr(Vrr::OnDemand),
            ],
            Some(&("DP-2".into(), [0, 0])),
        )
        .unwrap();
        assert!(has_saved_position(&editor, "DP-2").unwrap());
        assert_eq!(editor.get(&path(name, "scale")).unwrap(), "2.0");
        assert_eq!(editor.get(&path(name, "position")).unwrap(), "[-100,20]");
        assert_eq!(editor.get(&path(name, "vrr")).unwrap(), "\"fullscreen\"");
        assert!(
            std::fs::read_to_string(&file)
                .unwrap()
                .contains("gap = 8 # keep")
        );
        assert_eq!(editor.get(&path("DP-2", "position")).unwrap(), "[0,0]");
        editor.undo().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        write(&editor, name, &[&Edit::Enabled(false)], None).unwrap();
        std::fs::write(
            &file,
            format!("{}\n# hand edit\n", std::fs::read_to_string(&file).unwrap()),
        )
        .unwrap();
        assert!(editor.undo().is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mode_override_json_round_trip_and_rejects_empty_expected() {
        let mode = PropertyOverride {
            kind: OverrideKind::Mode,
            output: "HDMI-A-5".into(),
            previous: serde_json::json!("2560x1440@59.951"),
            expected: vec![
                serde_json::json!("2560x1440@143.954"),
                serde_json::json!("2560x1440@119.998"),
            ],
        };
        assert_eq!(
            PropertyOverride::from_json(OverrideKind::Mode, &mode.to_json()),
            Some(mode)
        );

        let legacy = serde_json::json!({
            "output": "eDP-1",
            "previous": "1920x1080@144.001",
            "previous_configured": true,
            "expected": ["1920x1080@60.001"],
        });
        assert_eq!(
            PropertyOverride::from_json(OverrideKind::Mode, &legacy),
            Some(PropertyOverride {
                kind: OverrideKind::Mode,
                output: "eDP-1".into(),
                previous: serde_json::json!("1920x1080@144.001"),
                expected: vec![serde_json::json!("1920x1080@60.001")],
            })
        );

        let empty = serde_json::json!({
            "output": "eDP-1",
            "previous": "1920x1080@144.001",
            "expected": [],
        });
        assert_eq!(
            PropertyOverride::from_json(OverrideKind::Mode, &empty),
            None
        );
    }

    #[test]
    fn scale_and_other_override_json_validation() {
        let scale = PropertyOverride {
            kind: OverrideKind::Scale,
            output: "HDMI-A-5".into(),
            previous: serde_json::json!(1.0),
            expected: vec![serde_json::json!(2.0), serde_json::json!(1.25)],
        };
        assert_eq!(
            PropertyOverride::from_json(OverrideKind::Scale, &scale.to_json()),
            Some(scale.clone())
        );
        assert!(scale.matches(&serde_json::json!(2)));
        assert!(scale.matches(&serde_json::json!(2.0)));
        assert!(scale.matches(&serde_json::json!(1.25)));
        assert!(!scale.matches(&serde_json::json!("2.0")));
        assert!(!scale.matches(&serde_json::json!(1.5)));

        let minimal = serde_json::json!({
            "output": "eDP-1",
            "previous": 1,
            "expected": [2],
        });
        assert_eq!(
            PropertyOverride::from_json(OverrideKind::Scale, &minimal),
            Some(PropertyOverride {
                kind: OverrideKind::Scale,
                output: "eDP-1".into(),
                previous: serde_json::json!(1),
                expected: vec![serde_json::json!(2)],
            })
        );
        assert_eq!(
            PropertyOverride::from_json(
                OverrideKind::Scale,
                &serde_json::json!({"output": "eDP-1", "previous": 1.0, "expected": []})
            ),
            None
        );
        assert_eq!(
            PropertyOverride::from_json(
                OverrideKind::Scale,
                &serde_json::json!({"output": "eDP-1", "previous": 1.0, "expected": ["1.5"]})
            ),
            None
        );
        assert_eq!(
            PropertyOverride::from_json(
                OverrideKind::Scale,
                &serde_json::json!({"output": "eDP-1", "previous": "1.0", "expected": [1.5]})
            ),
            None
        );

        let transform = serde_json::json!({
            "output": "HDMI-A-5",
            "previous": "normal",
            "expected": ["flipped-270"],
        });
        assert!(PropertyOverride::from_json(OverrideKind::Transform, &transform).is_some());
        assert_eq!(
            PropertyOverride::from_json(
                OverrideKind::Transform,
                &serde_json::json!({"output": "HDMI-A-5", "previous": "normal", "expected": ["flip-90"]})
            ),
            None
        );

        let enabled = serde_json::json!({
            "output": "HDMI-A-5",
            "previous": true,
            "expected": [false],
        });
        assert!(PropertyOverride::from_json(OverrideKind::Enabled, &enabled).is_some());
        assert_eq!(
            PropertyOverride::from_json(
                OverrideKind::Enabled,
                &serde_json::json!({"output": "HDMI-A-5", "previous": true, "expected": ["off"]})
            ),
            None
        );

        let vrr = serde_json::json!({
            "output": "eDP-1",
            "previous": "disabled",
            "expected": ["fullscreen"],
        });
        assert!(PropertyOverride::from_json(OverrideKind::Vrr, &vrr).is_some());
        assert_eq!(
            PropertyOverride::from_json(
                OverrideKind::Vrr,
                &serde_json::json!({"output": "eDP-1", "previous": "disabled", "expected": ["on-demand"]})
            ),
            None
        );
    }
}
