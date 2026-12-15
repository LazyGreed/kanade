//! Only an explicit local run can start a producer. Its sole request is a Desk show.

mod sandbox;

use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::digest::{SHA256, digest};
use serde::Deserialize;

use super::{Reply, call};
use crate::sources::live;

const SOURCE_LIMIT: u64 = 16 * 1024;

fn source(path: &str) -> Result<String, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| format!("cannot open local plugin: {e}"))?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("expected a regular plugin file".into());
    }
    let mut script = String::new();
    file.take(SOURCE_LIMIT + 1)
        .read_to_string(&mut script)
        .map_err(|e| format!("cannot read UTF-8 plugin: {e}"))?;
    if script.len() as u64 > SOURCE_LIMIT || script.trim().is_empty() || script.contains('\0') {
        return Err("expected a nonempty shell script up to 16 KiB without NUL bytes".into());
    }
    Ok(script)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u8,
    widget: Widget,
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
    let document: Document = if data.trim_start().starts_with('{') {
        serde_json::from_str(data).map_err(|_| "expected one JSON object with version and widget (id, seconds, text, optional value and percent)")?
    } else {
        toml::from_str(data).map_err(|_| "expected version and [widget] (id, seconds, text, optional value and percent) in TOML or JSON")?
    };
    if document.version != 1 {
        return Err("expected plugin output version 1".into());
    }
    let Widget {
        id,
        seconds,
        text,
        value,
        percent,
    } = document.widget;
    if id.len() > 32 || !live::valid_id(&id) {
        return Err(
            "expected widget.id with 1–32 ASCII letters, digits, periods, underscores or hyphens"
                .into(),
        );
    }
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
        format!("{scope}.{id}"),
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
    let [verb @ ("inspect" | "run"), path] = args else {
        return Err("usage: kanade plugin inspect <file> | kanade plugin run <file>".into());
    };
    let script = source(path)?;
    let scope = format!(
        "local.{}",
        URL_SAFE_NO_PAD.encode(&digest(&SHA256, script.as_bytes()).as_ref()[..16])
    );
    if *verb == "inspect" {
        let preview = script
            .lines()
            .map(|line| line.escape_debug().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(format!(
            "{scope} ({} bytes, not executed)\n{preview}\n",
            script.len()
        ));
    }
    let output = sandbox::produce(&script)?;
    let request = arguments(&scope, &output)?;
    match call(&request)? {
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
