//! Shared files carry appearance preferences and passive plugin v1 snapshots.

mod catalog;

use std::process::ExitCode;
use std::time::Duration;

use toml::{Table, Value};
use ureq::{Agent, http::Uri};

use super::{Reply, keyed, preset};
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
    widget_arguments(widget)
}

fn widget_arguments(widget: &Table) -> Result<Vec<String>, String> {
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

    pub(crate) fn load_file(file: std::fs::File, label: &str) -> Result<Self, String> {
        Self::from_theme(&preset::load_file(file, label)?)
    }

    fn from_theme(document: &Table) -> Result<Self, String> {
        let appearance = preset::checked(document)?;
        if appearance.contains_key("app_overrides") {
            return Err("Remove appearance.app_overrides before importing a theme.".into());
        }
        let name = document
            .get("name")
            .and_then(Value::as_str)
            .ok_or("expected a theme name")?
            .to_owned();
        Ok(Self {
            name,
            appearance: appearance.clone(),
        })
    }
}

struct Pack<'a> {
    widgets: Vec<(&'a str, Vec<String>)>,
    theme: Option<Table>,
}

impl<'a> Pack<'a> {
    fn checked(document: &'a Table) -> Result<Self, String> {
        preset::check_header(document)?;
        for key in document.keys() {
            if !matches!(key.as_str(), "version" | "name" | "widgets" | "appearance") {
                return Err(format!("unknown pack field {key:?}"));
            }
        }
        let entries = document
            .get("widgets")
            .and_then(Value::as_array)
            .filter(|entries| (1..=3).contains(&entries.len()))
            .ok_or("expected 1 to 3 [[widgets]] entries")?;
        let mut widgets = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let number = index + 1;
            let widget = entry
                .as_table()
                .ok_or_else(|| format!("widget {number}: expected a table"))?;
            let args = widget_arguments(widget).map_err(|why| format!("widget {number}: {why}"))?;
            let id = widget
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("widget {number}: expected widget.id"))?;
            if widgets.iter().any(|(previous, _)| *previous == id) {
                return Err(format!("duplicate widget ID {id}"));
            }
            widgets.push((id, args));
        }
        let theme = if document.contains_key("appearance") {
            let mut theme = document.clone();
            theme.remove("widgets");
            crate::settings::theme_pack::Draft::from_theme(&theme)?;
            Some(theme)
        } else {
            None
        };
        Ok(Self { widgets, theme })
    }

    // The Desk cannot reserve slots. Defer persistent settings until all shows succeed.
    fn apply(
        &self,
        mut send: impl FnMut(&[String]) -> Result<Reply, String>,
        save_theme: impl FnOnce(&Table) -> Result<String, String>,
    ) -> Result<String, String> {
        let total = self.widgets.len();
        for (shown, (id, args)) in self.widgets.iter().enumerate() {
            let problem = match send(args) {
                Ok(Reply::Done(_)) => continue,
                Ok(Reply::Refused(why)) => why,
                Ok(Reply::Unknown(why)) | Err(why) => format!("outcome uncertain: {why}"),
            };
            return Err(format!(
                "pack stopped at {id}: {problem}. {shown} of {total} widgets confirmed. Settings unchanged."
            ));
        }
        let mut result = format!("Desk widgets accepted: {total}.\n");
        if let Some(theme) = &self.theme {
            let message = save_theme(theme)
                .map_err(|why| format!("{total} widgets accepted, but theme failed: {why}"))?;
            result.push_str(&message);
        }
        Ok(result)
    }
}

fn checked_kind(document: &Table) -> Result<&'static str, String> {
    if document.contains_key("widgets") {
        Pack::checked(document)?;
        Ok("widget pack")
    } else if document.contains_key("widget") {
        arguments(document)?;
        Ok("widget")
    } else {
        preset::checked(document)?;
        Ok("theme")
    }
}

fn checked_text(document: &Table) -> Result<String, String> {
    checked_kind(document)?;
    toml::to_string(document).map_err(|error| error.to_string())
}

const CATALOG: &[(&str, &str, &str)] = &[
    (
        "dusk",
        "Dark plum with a warm amber accent",
        include_str!("../../examples/community/dusk.toml"),
    ),
    (
        "paper",
        "Light ivory with a deep green accent",
        include_str!("../../examples/community/paper.toml"),
    ),
    (
        "study",
        "Reading progress and notes, also applies a dark theme",
        include_str!("../../examples/community/study.toml"),
    ),
    (
        "meeting",
        "Screen sharing and follow-up checklist for meetings",
        include_str!("../../examples/community/meeting.toml"),
    ),
    (
        "reading",
        "Chapter progress for 15 minutes",
        include_str!("../../examples/community/reading.toml"),
    ),
    (
        "break",
        "Screen break reminder for 5 minutes",
        include_str!("../../examples/community/break.toml"),
    ),
];

fn bundled(id: &str) -> Result<Table, String> {
    let (_, _, source) = CATALOG
        .iter()
        .find(|(key, _, _)| *key == id)
        .ok_or("Unknown catalog ID. Run kanade community catalog to list entries.")?;
    preset::read(source.as_bytes())
}

fn search(terms: &[&str]) -> Result<String, String> {
    let query = terms.join(" ").to_ascii_lowercase();
    let mut results = String::new();
    for (id, description, source) in CATALOG {
        let kind = checked_kind(&preset::read(source.as_bytes())?)?;
        let row = format!("{id}\t{kind}\t{description}\n");
        let searchable = row.to_ascii_lowercase();
        if query
            .split_whitespace()
            .all(|term| searchable.contains(term))
        {
            results.push_str(&row);
        }
    }
    if results.is_empty() {
        results
            .push_str("No matching catalog entries. Run kanade community catalog to list all.\n");
    }
    Ok(results)
}

pub(super) fn catalog(args: &[&str]) -> ExitCode {
    match args {
        [] | ["list"] => keyed(search(&[])),
        ["search", terms @ ..] if !terms.is_empty() => keyed(search(terms)),
        ["inspect", id] => keyed(bundled(id).and_then(|document| checked_text(&document))),
        ["import" | "apply", id] => import_document(bundled(id)),
        ["apply-installed", id] => import_document(catalog::installed(id)),
        _ => keyed(catalog::manage(args)),
    }
}

pub(super) fn inspect(path: &str) -> Result<String, String> {
    checked_text(&preset::load(path)?)
}

pub(super) fn import(path: &str) -> ExitCode {
    import_document(preset::load(path))
}

fn import_document(source: Result<Table, String>) -> ExitCode {
    match source {
        Ok(document) if document.contains_key("widgets") => {
            keyed(Pack::checked(&document).and_then(|pack| pack.apply(super::call, preset::apply)))
        }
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

    const STUDY: &str = include_str!("../../examples/community/study.toml");

    #[test]
    fn catalog_entries_are_unique_and_inspectable() {
        let mut ids = std::collections::HashSet::new();
        for (id, _, _) in CATALOG {
            assert!(ids.insert(id));
            let document = bundled(id).unwrap();
            let text = checked_text(&document).unwrap();
            assert_eq!(preset::read(text.as_bytes()).unwrap(), document);
        }
        for unknown in [
            "",
            "../study",
            "examples/community/study.toml",
            "https://example.org",
        ] {
            assert!(bundled(unknown).is_err());
        }
    }

    #[test]
    fn catalog_search_matches_all_words_across_id_kind_and_description() {
        assert_eq!(search(&[]).unwrap().lines().count(), CATALOG.len());
        for (query, prefix) in [
            ("LIGHT theme", "paper\ttheme\t"),
            ("pack notes", "study\twidget pack\t"),
            ("reading chapter", "reading\twidget\t"),
        ] {
            let result = search(&[query]).unwrap();
            assert_eq!(result.lines().count(), 1);
            assert!(result.starts_with(prefix));
        }
        assert!(
            search(&["paper", "widget"])
                .unwrap()
                .starts_with("No matching")
        );
    }

    #[test]
    fn pack_round_trip_sends_only_show_then_saves_appearance() {
        let exported = inspect(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/community/study.toml"
        ))
        .unwrap();
        let document = preset::read(exported.as_bytes()).unwrap();
        assert_eq!(document, STUDY.parse::<Table>().unwrap());
        let pack = Pack::checked(&document).unwrap();
        let mut sent = Vec::new();
        let report = pack
            .apply(
                |args| {
                    let words: Vec<_> = args.iter().map(String::as_str).collect();
                    assert_eq!(&words[..5], ["activity", "plugin", "v1", "widget", "show"]);
                    assert!(super::super::parse(&words).is_ok());
                    sent.push(args[5].clone());
                    Ok(Reply::Done(String::new()))
                },
                |theme| {
                    assert_eq!(
                        preset::checked(theme).unwrap(),
                        document["appearance"].as_table().unwrap()
                    );
                    Ok("saved".into())
                },
            )
            .unwrap();
        assert_eq!(sent, ["org.example.study.book", "org.example.study.notes"]);
        assert!(report.ends_with("saved"));
    }

    #[test]
    fn pack_rejects_invalid_members_before_dispatch() {
        for source in [
            STUDY.replace("version = 1", "version = 2"),
            STUDY.replace("Study desk", " "),
            STUDY.replace("study.notes", "study.book"),
            STUDY.replace("600", "0"),
            STUDY.replace("noise = 4", "noise = 101"),
            STUDY.replace("noise = 4", "app_overrides = 'foot=dark'"),
            format!("command='run'\n{STUDY}"),
            format!("{STUDY}command='run'"),
            format!("{STUDY}[widget]\nid='extra'"),
            "version=1\nname='A'\nwidgets=[]".into(),
            "version=1\nname='A'\nwidgets=[1]".into(),
            format!(
                "{STUDY}[[widgets]]\nid='c'\nseconds=1\ntext='c'\n[[widgets]]\nid='d'\nseconds=1\ntext='d'"
            ),
        ] {
            let document = preset::read(source.as_bytes()).unwrap();
            assert!(checked_text(&document).is_err(), "{source}");
        }
    }

    #[test]
    fn failed_show_stops_import_and_skips_settings() {
        let document = STUDY.parse::<Table>().unwrap();
        let pack = Pack::checked(&document).unwrap();
        let error = pack
            .apply(
                |args| {
                    if args[5].ends_with("book") {
                        Ok(Reply::Done(String::new()))
                    } else {
                        Ok(Reply::Refused("Desk full".into()))
                    }
                },
                |_| panic!("unexpected settings write"),
            )
            .unwrap_err();
        assert!(error.contains("org.example.study.notes: Desk full"));
        assert!(error.contains("1 of 2"));
        let error = pack
            .apply(
                |_| Ok(Reply::Done(String::new())),
                |_| Err("read only".into()),
            )
            .unwrap_err();
        assert!(error.contains("2 widgets accepted, but theme failed: read only"));
    }

    #[test]
    fn widgets_without_theme_never_write_settings() {
        let mut document = STUDY.parse::<Table>().unwrap();
        document.remove("appearance");
        Pack::checked(&document)
            .unwrap()
            .apply(
                |_| Ok(Reply::Done(String::new())),
                |_| panic!("unexpected settings write"),
            )
            .unwrap();
    }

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
