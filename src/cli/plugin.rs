//! Only an explicit run can start a sandboxed producer and publish one passive request.

mod manifest;
mod sandbox;

use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::digest::{SHA256, digest};
use serde::Deserialize;

use super::{Reply, call};
use crate::sources::live;

const SOURCE_LIMIT: u64 = 16 * 1024;

fn source(path: &Path, state_limit: Option<u64>) -> Result<String, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| format!("cannot open local plugin: {e}"))?;
    read_file(
        file,
        state_limit.unwrap_or(SOURCE_LIMIT),
        state_limit.map(|_| 0o077),
    )
}

fn read_file(file: std::fs::File, limit: u64, restricted: Option<u32>) -> Result<String, String> {
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if restricted.is_some_and(|mask| {
        meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & mask != 0
    }) {
        return Err("unsafe plugin file owner or permissions".into());
    }
    if !meta.is_file() {
        return Err("expected a regular plugin file".into());
    }
    let mut script = String::new();
    file.take(limit + 1)
        .read_to_string(&mut script)
        .map_err(|e| format!("cannot read UTF-8 plugin: {e}"))?;
    if script.len() as u64 > limit || script.trim().is_empty() || script.contains('\0') {
        return Err(format!(
            "expected a nonempty plugin file up to {limit} bytes without NUL bytes"
        ));
    }
    Ok(script)
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Document {
    Desk { version: u8, widget: Widget },
    Activity { version: u8, island: Island },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Island {
    id: String,
    title: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Widget {
    id: String,
    seconds: u16,
    text: String,
    #[serde(default)]
    value: String,
    percent: Option<u8>,
}

fn arguments(scope: &str, output: &[u8]) -> Result<Vec<String>, String> {
    let data = std::str::from_utf8(output).map_err(|_| "expected UTF-8 plugin output")?;
    let invalid = "expected version 1 and exactly one widget or island in JSON or TOML";
    let document: Document = if data.trim_start().starts_with('{') {
        serde_json::from_str(data).map_err(|_| invalid)?
    } else {
        toml::from_str(data).map_err(|_| invalid)?
    };
    let scoped = |id: &str| {
        if id.len() > 32 || !live::valid_id(id) {
            return Err(
                "expected id with 1–32 ASCII letters, digits, periods, underscores or hyphens",
            );
        }
        Ok(format!("{scope}.{id}"))
    };
    let Widget {
        id,
        seconds,
        text,
        value,
        percent,
    } = match document {
        Document::Desk { version: 1, widget } => widget,
        Document::Activity {
            version: 1,
            island: Island { id, title },
        } => {
            if title.chars().count() > live::TITLE || title.chars().any(char::is_control) {
                return Err(format!(
                    "expected a single-line Island title up to {} characters",
                    live::TITLE
                ));
            }
            let id = scoped(&id)?;
            let words = ["plugin", "v1", "island", "start", &id, &title];
            if !matches!(
                live::Request::parse(&words),
                Some(live::Request::Start { .. })
            ) {
                return Err("expected an Island activity with a nonempty title".into());
            }
            return Ok(std::iter::once("activity")
                .chain(words)
                .map(String::from)
                .collect());
        }
        _ => return Err("expected plugin output version 1".into()),
    };
    let id = scoped(&id)?;
    if !(1..=3600).contains(&seconds) || percent.is_some_and(|n| n > 100) {
        return Err("expected widget.seconds 1–3600 and optional percent 0–100".into());
    }
    if text.chars().count() > 48
        || value.chars().count() > 24
        || text.chars().chain(value.chars()).any(char::is_control)
    {
        return Err("expected single-line text and value up to 48 and 24 characters".into());
    }
    let mut args = vec![
        "activity".into(),
        "plugin".into(),
        "v1".into(),
        "widget".into(),
        "show".into(),
        id,
        seconds.to_string(),
        text,
        value,
    ];
    if let Some(n) = percent {
        args.push(format!("{n}%"));
    }
    let words: Vec<_> = args[1..].iter().map(String::as_str).collect();
    if !matches!(live::Request::parse(&words), Some(live::Request::Widget(_))) {
        return Err("expected a valid Desk widget with nonempty text".into());
    }
    Ok(args)
}

pub(super) fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["inspect", path] => {
            let script = source(Path::new(path), None)?;
            let permission =
                sdk_permission(&script, None)?.unwrap_or("widget or island (legacy script)");
            Ok(format!("{}Permission: {permission}\n", preview(&script)))
        }
        ["run", path] => execute(&source(Path::new(path), None)?, None),
        _ => manifest::run(args),
    }
}

fn scope(script: &str) -> String {
    format!(
        "local.{}",
        URL_SAFE_NO_PAD.encode(&digest(&SHA256, script.as_bytes()).as_ref()[..16])
    )
}

fn preview(script: &str) -> String {
    let preview = script
        .lines()
        .map(|line| line.escape_debug().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{} ({} bytes, not executed)\n{preview}\n",
        scope(script),
        script.len()
    )
}

const SDK: &str = include_str!("plugin/sdk.sh");

fn sdk_permission(script: &str, manifest: Option<&str>) -> Result<Option<&'static str>, String> {
    let mut permission = None;
    for line in script.lines() {
        let Some(comment) = line.trim_start().strip_prefix('#') else {
            continue;
        };
        let header = comment.trim_start();
        if header.split_whitespace().next() != Some("kanade-sdk") {
            continue;
        }
        permission =
            match (permission, header.trim_end()) {
                (None, "kanade-sdk v1 widget") => Some("widget"),
                (None, "kanade-sdk v1 island") => Some("island"),
                _ => return Err(
                    "expected one '# kanade-sdk v1 widget' or '# kanade-sdk v1 island' declaration"
                        .into(),
                ),
            };
    }
    if permission
        .zip(manifest)
        .is_some_and(|(kind, output)| kind != output)
    {
        return Err("SDK permission must match the manifest output".into());
    }
    Ok(permission)
}

fn produce_request(
    script: &str,
    manifest: Option<&str>,
    produce: impl FnOnce(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<String>, String> {
    let declared = sdk_permission(script, manifest)?;
    let permission = manifest.or(declared);
    let output = match declared {
        Some(_) => produce(&format!("{SDK}\n{script}"))?,
        None => produce(script)?,
    };
    let request = arguments(&scope(script), &output)?;
    if permission.is_some_and(|kind| kind != request[3]) {
        return Err("producer output differs from the declared permission".into());
    }
    Ok(request)
}

fn execute(script: &str, output_kind: Option<&str>) -> Result<String, String> {
    let request = produce_request(script, output_kind, sandbox::produce)?;
    match call(&request)? {
        Reply::Done(_) if request[3] == "island" => Ok(format!("Started {}\n", request[5])),
        Reply::Done(_) => Ok(format!(
            "Showing {} for {} seconds\n",
            request[5], request[6]
        )),
        Reply::Refused(reason) | Reply::Unknown(reason) => Err(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_reads_the_source_without_running_it() {
        let preview = run(&["inspect", "examples/plugins/focus.sh"]).unwrap();
        assert!(preview.starts_with("local.") && preview.contains("printf"));
        assert!(run(&["import", "examples/plugins/focus.sh"]).is_err());
        assert!(run(&["inspect", "examples/plugins"]).is_err());
    }

    #[test]
    fn sdk_inspection_and_run_agree_on_one_permission() {
        let script = include_str!("../../examples/plugins/practice.sh");
        let preview = run(&["inspect", "examples/plugins/practice.sh"]).unwrap();
        assert!(preview.ends_with("Permission: widget\n"));
        let widget = br#"{"version":1,"widget":{"id":"a","seconds":5,"text":"Read"}}"#;
        let island = br#"{"version":1,"island":{"id":"a","title":"Read"}}"#;
        let request = produce_request(script, None, |source| {
            assert!(source.starts_with(SDK) && source.ends_with(script));
            Ok(widget.to_vec())
        })
        .unwrap();
        assert_eq!(request[5], format!("{}.a", scope(script)));
        assert!(produce_request(script, None, |_| Ok(island.to_vec())).is_err());
        let activity = "# kanade-sdk v1 island\nkanade_island a Read";
        assert!(produce_request(activity, None, |_| Ok(widget.to_vec())).is_err());
        assert_eq!(
            produce_request(activity, None, |_| Ok(island.to_vec())).unwrap()[3],
            "island"
        );
        assert!(produce_request("legacy", Some("widget"), |_| Ok(island.to_vec())).is_err());
        assert!(
            produce_request("legacy", None, |source| {
                assert_eq!(source, "legacy");
                Ok(island.to_vec())
            })
            .is_ok()
        );
    }

    #[test]
    fn sdk_prefix_in_legacy_comments_is_not_a_declaration() {
        let legacy = "# kanade-sdk-example\n# kanade-sdk2 v1 island\nexit 0";
        assert_eq!(sdk_permission(legacy, None).unwrap(), None);
        let script = format!("# kanade-sdk v1 widget\n{legacy}");
        assert_eq!(sdk_permission(&script, None).unwrap(), Some("widget"));
    }

    #[test]
    fn invalid_sdk_headers_fail_before_sandbox_start() {
        for header in [
            "",
            "v2 widget",
            "v1 network",
            "v1 widget island",
            "v1 widget\n# kanade-sdk v1 widget",
            "v1 island\n# kanade-sdk v1 widget",
        ] {
            let script = format!("#!/bin/sh\n# kanade-sdk {header}\nexit 0");
            assert!(sdk_permission(&script, None).is_err());
            assert!(produce_request(&script, None, |_| panic!("started sandbox")).is_err());
        }
    }

    #[test]
    fn both_formats_can_only_show_a_scoped_expiring_widget() {
        for data in [
            r#"{"version":1,"widget":{"id":"a","seconds":5,"text":"Read","percent":1}}"#,
            "version=1\n[widget]\nid='a'\nseconds=5\ntext='Read'\npercent=1",
        ] {
            assert_eq!(
                arguments("local.test", data.as_bytes()).unwrap(),
                [
                    "activity",
                    "plugin",
                    "v1",
                    "widget",
                    "show",
                    "local.test.a",
                    "5",
                    "Read",
                    "",
                    "1%"
                ]
            );
        }
    }

    #[test]
    fn island_output_only_starts_one_scoped_activity() {
        let valid = r#"{"version":1,"island":{"id":"job","title":"Reading"}}"#;
        for data in [valid, "version=1\n[island]\nid='job'\ntitle='Reading'"] {
            assert_eq!(
                arguments("local.test", data.as_bytes()).unwrap(),
                [
                    "activity",
                    "plugin",
                    "v1",
                    "island",
                    "start",
                    "local.test.job",
                    "Reading"
                ]
            );
        }
        for bad in [
            valid.replace("Reading", " "),
            valid.replace("Reading", &"a".repeat(live::TITLE + 1)),
            valid.replace("Reading", r#"Read","command":"true"#),
            valid.replace("job", "../job"),
            valid.replace(
                "island",
                r#"widget":{"id":"job","seconds":5,"text":"Read"},"island"#,
            ),
            valid.replace('1', "2"),
        ] {
            assert!(arguments("local.test", bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn malformed_or_active_output_is_rejected_before_ipc() {
        let valid = r#"{"version":1,"widget":{"id":"a","seconds":5,"text":"Read"}}"#;
        for bad in [
            valid.replace("Read", " "),
            valid.replace("Read", "line\\nremove"),
            valid.replace("Read", &"a".repeat(49)),
            valid.replace("Read", r#"Read","command":"true"#),
            valid.replace("Read", r#"Read","percent":101,"value":"ok"#),
            valid.replace("Read", r#"Read","text":"duplicate"#),
            valid.replace("widget", "actions"),
            valid.replace("5", "0"),
            valid.replace("5", "3601"),
            valid.replace("5", r#""5""#),
            valid.replace("a", "a/b"),
            valid.repeat(2),
            "version=1\n[widget]\nid='a'\nseconds=5\ntext='Read'\nexec='true'".into(),
        ] {
            assert!(arguments("local.test", bad.as_bytes()).is_err(), "{bad}");
        }
        assert!(arguments("local.test", &[255]).is_err());
    }
}
