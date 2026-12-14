//! Shared files contain either a preset or one passive plugin v1 snapshot.

use std::process::ExitCode;
use std::time::Duration;

use toml::{Table, Value};
use ureq::{Agent, http::Uri};

use super::{keyed, preset};
use crate::sources::{body, live};

fn field(widget: &Table, key: &str, limit: usize) -> Result<String, String> {
    widget
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| s.chars().count() <= limit && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(|| format!("widget.{key}: expected one line up to {limit} characters"))
}

// Only the fixed `show` verb crosses IPC. The file cannot choose an action or replace another widget.
fn arguments(document: &Table) -> Result<Vec<String>, String> {
    if document.len() != 2 || document.get("version").and_then(Value::as_integer) != Some(1) {
        return Err("expected only version = 1 and [widget]".into());
    }
    let widget = document
        .get("widget")
        .and_then(Value::as_table)
        .ok_or("expected [widget]")?;
    for key in widget.keys() {
        if !matches!(
            key.as_str(),
            "id" | "seconds" | "text" | "value" | "percent"
        ) {
            return Err(format!("unknown widget field {key:?}"));
        }
    }
    let seconds = widget
        .get("seconds")
        .and_then(Value::as_integer)
        .filter(|n| (1..=3600).contains(n))
        .ok_or("expected widget.seconds from 1 to 3600")?;
    let mut args = vec![
        "activity".into(),
        "plugin".into(),
        "v1".into(),
        "widget".into(),
        "show".into(),
        field(widget, "id", 64)?,
        seconds.to_string(),
        field(widget, "text", 48)?,
    ];
    if widget.contains_key("value") {
        args.push(field(widget, "value", 24)?);
    } else if widget.contains_key("percent") {
        args.push(String::new());
    }
    if let Some(value) = widget.get("percent") {
        let percent = value
            .as_integer()
            .filter(|n| (0..=100).contains(n))
            .ok_or("expected widget.percent from 0 to 100")?;
        args.push(format!("{percent}%"));
    }
    let words: Vec<_> = args[1..].iter().map(String::as_str).collect();
    if !matches!(live::Request::parse(&words), Some(live::Request::Widget(_))) {
        return Err("expected a valid plugin widget ID and nonempty text".into());
    }
    Ok(args)
}

impl crate::settings::theme_pack::Draft {
    pub(crate) fn load(path: &str) -> Result<Self, String> {
        Self::from_theme(&preset::load(path)?)
    }

    fn from_theme(document: &Table) -> Result<Self, String> {
        let appearance = preset::checked(document)?;
        if appearance.contains_key("app_overrides") {
            return Err("Remove appearance.app_overrides before importing a theme.".into());
        }
        Ok(Self {
            name: document["name"].as_str().unwrap().to_owned(),
            appearance: appearance.clone(),
        })
    }
}

fn checked_text(document: &Table) -> Result<String, String> {
    if document.contains_key("widget") {
        arguments(document)?;
    } else {
        preset::checked(document)?;
    }
    toml::to_string(document).map_err(|error| error.to_string())
}

pub(super) fn inspect(path: &str) -> Result<String, String> {
    checked_text(&preset::load(path)?)
}

pub(super) fn import(path: &str) -> ExitCode {
    match preset::load(path) {
        Ok(document) if document.contains_key("widget") => match arguments(&document) {
            Ok(args) => super::run(&args),
            Err(error) => keyed(Err(error)),
        },
        Ok(document) => keyed(preset::apply(&document)),
        Err(error) => keyed(Err(error)),
    }
}

fn snapshot(id: &str, seconds: &str, text: &str, rest: &[&str]) -> Result<String, String> {
    let mut widget = Table::from_iter([
        ("id".to_owned(), Value::String(id.into())),
        (
            "seconds".to_owned(),
            Value::Integer(seconds.parse().map_err(|_| "expected whole seconds")?),
        ),
        ("text".to_owned(), Value::String(text.into())),
    ]);
    if let Some(value) = rest.first() {
        widget.insert("value".into(), Value::String((*value).into()));
    }
    if let Some(percent) = rest.get(1) {
        widget.insert(
            "percent".into(),
            Value::Integer(percent.parse().map_err(|_| "expected a whole percent")?),
        );
    }
    checked_text(&Table::from_iter([
        ("version".to_owned(), Value::Integer(1)),
        ("widget".to_owned(), Value::Table(widget)),
    ]))
}

pub(super) fn export_widget(
    path: &str,
    id: &str,
    seconds: &str,
    text: &str,
    rest: &[&str],
) -> Result<String, String> {
    preset::save(path, &snapshot(id, seconds, text, rest)?)?;
    Ok(format!("Exported widget to {path}\n"))
}

fn address(url: &str) -> Result<&str, String> {
    let invalid = "expected an HTTPS URL without credentials or a fragment";
    if url.len() > 4096 || url.contains('#') {
        return Err(invalid.into());
    }
    let uri = url.parse::<Uri>().map_err(|_| invalid)?;
    if uri.scheme_str() != Some("https")
        || uri.host().is_none_or(str::is_empty)
        || uri.authority().is_some_and(|a| a.as_str().contains('@'))
    {
        return Err(invalid.into());
    }
    Ok(url)
}

pub(super) fn download(url: &str, path: &str) -> Result<String, String> {
    let agent: Agent = Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .get(address(url)?)
        .call()
        .map_err(|_| "HTTPS download failed")?;
    if response.status() != 200 {
        return Err(format!(
            "download returned HTTP {}",
            response.status().as_u16()
        ));
    }
    let text = body::text(response.body_mut(), preset::LIMIT as u64)
        .map_err(|_| "could not read download as UTF-8 within 16 KiB")?;
    let document = preset::read(text.as_bytes())?;
    preset::save(path, &checked_text(&document)?)?;
    Ok(format!(
        "Saved {path}. Inspect it with kanade community inspect before importing.\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_refuses_non_theme_and_invalid_preferences() {
        use crate::settings::theme_pack::Draft;
        for extra in [
            "sync=true",
            "app_overrides='foot=off'",
            "surface='blue'",
            "noise=101",
            "[widget]\nid='test'",
        ] {
            let source = format!("version=1\nname='Test'\n[appearance]\ntone='dark'\n{extra}");
            assert!(
                Draft::from_theme(&preset::read(source.as_bytes()).unwrap()).is_err(),
                "{extra}"
            );
        }
    }

    #[test]
    fn examples_validate_and_dispatch_only_a_passive_widget() {
        let theme = include_str!("../../examples/community/dusk.toml");
        let widget = include_str!("../../examples/community/reading.toml");
        for source in [theme, widget] {
            let document = preset::read(source.as_bytes()).unwrap();
            assert_eq!(
                checked_text(&document).unwrap().parse::<Table>().unwrap(),
                document
            );
        }
        let args = arguments(&widget.parse().unwrap()).unwrap();
        assert_eq!(
            args,
            [
                "activity",
                "plugin",
                "v1",
                "widget",
                "show",
                "org.example.reading",
                "900",
                "Reading",
                "Chapter 3 of 5",
                "60%"
            ]
        );
        assert!(super::super::parse(&args.iter().map(String::as_str).collect::<Vec<_>>()).is_ok());
    }

    #[test]
    fn widget_export_preserves_literal_text_and_optional_progress() {
        let text = snapshot("demo", "1", "$(date)", &["", "0"]).unwrap();
        let mut document = text.parse::<Table>().unwrap();
        document
            .get_mut("widget")
            .unwrap()
            .as_table_mut()
            .unwrap()
            .remove("value");
        assert_eq!(&arguments(&document).unwrap()[7..], ["$(date)", "", "0%"]);
        assert!(snapshot("demo", "1", "ok", &[]).is_ok());
        assert!(snapshot("demo", "1", &"a".repeat(49), &[]).is_err());
    }

    #[test]
    fn refuses_mixed_or_invalid_data() {
        let valid = "version=1\n[widget]\nid='demo'\nseconds=10\ntext='Done'";
        for invalid in [
            "version=2",
            "id='launcher.demo'",
            "seconds=0",
            "seconds=3601",
            "text=' '",
            "text=42",
            "text=\"line\\nbreak\"",
        ] {
            let key = invalid.split_once('=').unwrap().0;
            let original = valid.lines().find(|line| line.starts_with(key)).unwrap();
            assert!(
                checked_text(&valid.replace(original, invalid).parse().unwrap()).is_err(),
                "{invalid}"
            );
        }
        for extra in [
            "command='run'",
            "percent=101",
            "percent=-1",
            "value=5",
            "[appearance]\nspacing=90",
            "[hooks]",
        ] {
            assert!(
                checked_text(&format!("{valid}\n{extra}").parse().unwrap()).is_err(),
                "{extra}"
            );
        }
    }

    #[test]
    fn only_explicit_https_addresses() {
        assert!(address("https://example.org/share.toml?v=1").is_ok());
        for url in [
            "file:///tmp/theme",
            "http://example.org",
            "https://user@example.org",
            "https://example.org/#fragment",
            "theme.toml",
        ] {
            assert!(address(url).is_err());
        }
    }
}
