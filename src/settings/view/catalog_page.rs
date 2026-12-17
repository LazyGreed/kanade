//! Offline catalog. Only the worker invokes Kanade, with the same validators as the CLI.

use std::process::Command;

use super::*;

mod preview;
mod screenshot;
use preview::Preview;

const FILTER: &str = "Search marketplace";
const LOCAL_ID: &str = "Local catalog ID";
const LOCAL_PATH: &str = "Local catalog file";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Bundled,
    Installed,
    Plugin,
}

impl Source {
    fn title(self) -> &'static str {
        match self {
            Self::Bundled => "Bundled",
            Self::Installed => "Installed",
            Self::Plugin => "Enabled plugins",
        }
    }

    fn list(self) -> &'static [&'static str] {
        match self {
            Self::Bundled => &["community", "catalog", "list"],
            Self::Installed => &["community", "catalog", "installed"],
            Self::Plugin => &["plugin", "list"],
        }
    }

    fn actions(self) -> &'static [Action] {
        use Action::*;
        match self {
            Self::Bundled => &[Inspect, Install, Apply],
            Self::Installed => &[Inspect, Apply, Remove],
            Self::Plugin => &[Inspect, Disable],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Inspect,
    Install,
    Apply,
    Remove,
    Disable,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Inspect => "Inspect",
            Self::Install => "Install",
            Self::Apply => "Apply",
            Self::Remove => "Remove",
            Self::Disable => "Disable",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    source: Source,
    id: String,
    detail: String,
}

impl Entry {
    fn can_preview(&self) -> bool {
        self.source != Source::Plugin
            && matches!(
                self.detail.split(" · ").next(),
                Some("theme" | "widget pack")
            )
    }

    fn matches(&self, query: &str) -> bool {
        let text = format!("{} {} {}", self.source.title(), self.id, self.detail).to_lowercase();
        query.split_whitespace().all(|word| text.contains(word))
    }

    fn arguments(&self, action: Action) -> Result<Vec<&str>, String> {
        use Action::*;
        use Source::*;
        let verb = match (self.source, action) {
            (Bundled, Inspect) => "inspect",
            (Bundled, Install) => "install",
            (Bundled, Apply) => "apply",
            (Installed, Inspect) => "inspect-installed",
            (Installed, Apply) => "apply-installed",
            (Installed, Remove) => "uninstall",
            (Plugin, Inspect) => return Ok(vec!["plugin", "inspect-named", &self.id]),
            (Plugin, Disable) => return Ok(vec!["plugin", "disable", &self.id]),
            _ => return Err("Unsupported marketplace action".into()),
        };
        Ok(vec!["community", "catalog", verb, &self.id])
    }
}

fn parse(source: Source, listing: &str) -> Result<Vec<Entry>, String> {
    if matches!(
        (source, listing.trim()),
        (Source::Installed, "No installed catalog entries.")
            | (Source::Plugin, "No enabled plugins.")
    ) {
        return Ok(Vec::new());
    }
    listing
        .lines()
        .map(|line| {
            let (id, detail) = line
                .split_once('\t')
                .ok_or("Expected a catalog ID and kind")?;
            if id.starts_with('.') || !crate::sources::live::valid_id(id) || detail.is_empty() {
                return Err("Invalid marketplace entry".into());
            }
            Ok(Entry {
                source,
                id: id.into(),
                detail: detail.replace('\t', " · "),
            })
        })
        .collect()
}

enum Job {
    Refresh,
    Preview(Entry),
    Entry(Entry, Action),
    File { id: String, path: String },
}

impl Job {
    fn run(&self) -> Result<String, String> {
        match self {
            Self::Refresh => Ok(String::new()),
            Self::Preview(entry) if entry.can_preview() => {
                invoke(&entry.arguments(Action::Inspect)?)
            }
            Self::Preview(_) => Err("Expected a theme or widget pack".into()),
            Self::Entry(entry, action) => invoke(&entry.arguments(*action)?),
            Self::File { id, path } => {
                if !std::path::Path::new(path).is_absolute() {
                    return Err("Enter an absolute path to a local TOML file.".into());
                }
                if id.starts_with('.') || !crate::sources::live::valid_id(id) {
                    return Err("Use 1–64 ASCII letters, digits, underscores, hyphens or non-leading periods for the ID.".into());
                }
                invoke(&["community", "catalog", "install-file", id, path])
            }
        }
    }
}

fn invoke(args: &[&str]) -> Result<String, String> {
    let output = Command::new("/proc/self/exe")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim_end().into())
    } else {
        let error = String::from_utf8_lossy(&output.stderr);
        Err(if error.trim().is_empty() {
            format!("Kanade exited with {}", output.status)
        } else {
            error.trim().into()
        })
    }
}

type Group = (Source, Result<Vec<Entry>, String>);

#[derive(Default)]
struct Marketplace {
    groups: Vec<Group>,
    busy: bool,
    message: Option<Result<String, String>>,
    preview: Option<(Entry, Preview)>,
    inspected: Option<(Entry, String)>,
    feedback: Option<Entry>,
    confirm: Option<Entry>,
    show_file: bool,
}

impl Service for Marketplace {
    const LISTENS: bool = !cfg!(test);

    fn new() -> Self {
        Self::default()
    }

    fn listen() {
        start(Job::Refresh);
    }
}

fn load_groups() -> Vec<Group> {
    [Source::Bundled, Source::Installed, Source::Plugin]
        .into_iter()
        .map(|source| {
            let entries = invoke(source.list()).and_then(|text| parse(source, &text));
            (source, entries)
        })
        .collect()
}

fn start(job: Job) {
    {
        let mut state = Marketplace::write();
        if state.busy {
            return;
        }
        state.busy = true;
        state.confirm = None;
        state.inspected = None;
        state.preview = None;
        state.message = None;
        state.feedback = None;
    }
    let worker = std::thread::Builder::new()
        .name("kanade-marketplace".into())
        .spawn(move || {
            let result = job.run();
            if let Job::Preview(entry) = job {
                let preview = result.and_then(|text| {
                    let home = std::env::var("HOME").ok();
                    let state =
                        crate::config::base("XDG_STATE_HOME", ".local/state", home.as_deref());
                    Preview::load(&entry, &text, state.as_deref())
                });
                let mut state = Marketplace::write();
                state.busy = false;
                match preview {
                    Ok(sample) => state.preview = Some((entry, sample)),
                    Err(error) => {
                        state.feedback = Some(entry);
                        state.message = Some(Err(error));
                    }
                }
                return;
            }
            let reload = matches!(job, Job::Refresh)
                || (result.is_ok()
                    && matches!(
                        job,
                        Job::File { .. }
                            | Job::Entry(_, Action::Install | Action::Remove | Action::Disable)
                    ));
            let groups = reload.then(load_groups);
            let mut state = Marketplace::write();
            state.busy = false;
            if let Some(groups) = groups {
                state.groups = groups;
            }
            match (job, result) {
                (Job::Entry(entry, Action::Inspect), Ok(text)) => {
                    state.inspected = Some((entry, text))
                }
                (Job::Refresh, _) => (),
                (job, result) => {
                    if let Job::Entry(entry, action) = job
                        && (result.is_err() || matches!(action, Action::Apply | Action::Install))
                    {
                        state.feedback = Some(entry);
                    }
                    state.message = Some(result);
                }
            }
        });
    if let Err(error) = worker {
        let mut state = Marketplace::write();
        state.busy = false;
        state.message = Some(Err(error.to_string()));
    }
}

fn entry_row(
    entry: &Entry,
    state: &Marketplace,
    settings: &Settings,
    roles: &Palette,
) -> Box<dyn Widget> {
    let mut items = children![wrapped(
        Text::new(&entry.id)
            .size(theme::text::BODY)
            .weight(theme::text::SEMIBOLD)
            .color(roles.ink),
        content()
    )];
    items.push(readonly(entry.detail.clone(), roles));
    let inspection = state.inspected.as_ref().filter(|(item, _)| item == entry);
    let confirming = state.confirm.as_ref() == Some(entry);
    let mut buttons = Vec::new();
    let preview = state.preview.as_ref().filter(|(item, _)| item == entry);
    if entry.can_preview() {
        let item = entry.clone();
        let close = preview.is_some();
        let label = if close { "Close preview" } else { "Preview" };
        buttons.push(text_button(
            format!("market {:?} {} Preview", entry.source, entry.id),
            label,
            label,
            settings,
            roles,
            move || {
                if close {
                    Marketplace::write().preview = None;
                } else {
                    start(Job::Preview(item.clone()));
                }
            },
        ));
    }
    for &action in entry.source.actions() {
        let destructive = matches!(action, Action::Remove | Action::Disable);
        let close = inspection.is_some() && action == Action::Inspect;
        let label = match action {
            Action::Inspect if close => "Close details",
            Action::Remove if confirming => "Confirm removal",
            Action::Disable if confirming => "Confirm disable",
            _ => action.label(),
        };
        let item = entry.clone();
        buttons.push(text_button(
            format!("market {:?} {} {label}", entry.source, entry.id),
            label,
            label,
            settings,
            roles,
            move || {
                if Marketplace::read().busy {
                    return;
                }
                if close {
                    Marketplace::write().inspected = None;
                } else if destructive && !confirming {
                    Marketplace::write().confirm = Some(item.clone());
                } else {
                    start(Job::Entry(item.clone(), action));
                }
            },
        ));
    }
    if confirming {
        buttons.push(text_button(
            format!("market cancel {}", entry.id),
            "Cancel",
            "Cancel",
            settings,
            roles,
            || Marketplace::write().confirm = None,
        ));
    }
    items.push(Box::new(flow(buttons, content(), 8.0)));
    if state.feedback.as_ref() == Some(entry)
        && let Some(result) = &state.message
    {
        items.push(feedback(result, roles));
    }
    if let Some((_, sample)) = preview {
        items.extend(sample.render(settings, roles));
    }
    if let Some((_, text)) = inspection {
        items.push(Box::new(wrapped(
            Text::new(text).size(theme::text::BODY).color(roles.ink),
            content(),
        )));
    }
    Box::new(Column::new(items).width(content()).gap(6.0))
}

fn feedback(result: &Result<String, String>, roles: &Palette) -> Box<dyn Widget> {
    match result {
        Ok(text) => Box::new(notice(text, roles.ink)),
        Err(text) => Box::new(notice(text, roles.warning)),
    }
}

pub(super) fn rows(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let state = Marketplace::read();
    let query = TextInput::text(FILTER).to_lowercase();
    let mut items = vec![input_field(
        TextInput::new(FILTER).on_change(|_| Marketplace::write().confirm = None),
        FILTER,
        content(),
        "Search themes, widgets and plugins",
        roles,
    )];
    if state.busy {
        items.push(readonly("Working…".into(), roles));
    }
    let toggle = if state.show_file {
        "Hide file fields"
    } else {
        "Install from file"
    };
    items.push(Box::new(flow(
        vec![
            text_button(
                "market refresh".into(),
                "Refresh",
                "Refresh",
                settings,
                roles,
                || start(Job::Refresh),
            ),
            text_button(
                "market file".into(),
                toggle,
                toggle,
                settings,
                roles,
                || {
                    let mut state = Marketplace::write();
                    state.show_file = !state.show_file;
                },
            ),
        ],
        content(),
        8.0,
    )));
    if state.show_file {
        items.push(text_field(
            LOCAL_ID,
            content(),
            "New catalog ID",
            roles,
            |_| {},
        ));
        items.push(text_field(
            LOCAL_PATH,
            content(),
            "Absolute path to a local TOML file",
            roles,
            |_| {},
        ));
        items.push(text_button(
            "market install file".into(),
            "Install file",
            "Install file",
            settings,
            roles,
            || {
                start(Job::File {
                    id: TextInput::text(LOCAL_ID),
                    path: TextInput::text(LOCAL_PATH),
                })
            },
        ));
    }
    if state.feedback.is_none()
        && let Some(result) = &state.message
    {
        items.push(feedback(result, roles));
    }
    for (source, listing) in &state.groups {
        items.push(Box::new(section_heading(source.title(), roles)));
        let entries = match listing {
            Err(error) => {
                items.push(Box::new(notice(error, roles.warning)));
                continue;
            }
            Ok(entries) => entries,
        };
        let mut matches = entries
            .iter()
            .filter(|entry| entry.matches(&query))
            .peekable();
        if matches.peek().is_none() {
            let empty = if entries.is_empty() {
                "No entries yet."
            } else {
                "No matches."
            };
            items.push(readonly(empty.into(), roles));
        }
        for (index, entry) in matches.enumerate() {
            if index > 0 {
                items.push(Box::new(hairline(content(), roles)));
            }
            items.push(entry_row(entry, &state, settings, roles));
        }
    }
    items
}

#[test]
fn plugin_controls_require_a_second_press_to_disable() {
    let item = parse(Source::Plugin, "focus\twidget").unwrap().remove(0);
    let mut state = Marketplace::default();
    let settings = Settings::default();
    let roles = Palette::notebook(crate::look::Tone::Dark);
    ring::begin();
    let _ = entry_row(&item, &state, &settings, &roles);
    assert!(ring::has_stop("market Plugin focus Inspect"));
    assert!(ring::has_stop("market Plugin focus Disable"));
    assert!(!ring::has_stop("market Plugin focus Apply"));
    state.confirm = Some(item.clone());
    ring::begin();
    let _ = entry_row(&item, &state, &settings, &roles);
    assert!(ring::has_stop("market Plugin focus Confirm disable"));
    assert!(ring::has_stop("market cancel focus"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_combines_words_and_keeps_the_copy_distinct() {
        let bundled = parse(Source::Bundled, "dusk\ttheme\tDark plum\n").unwrap();
        let local = parse(Source::Installed, "dusk\ttheme\n").unwrap();
        assert!(bundled[0].matches("plum dusk theme"));
        assert!(!bundled[0].matches("installed dusk"));
        assert!(local[0].matches("installed dusk"));
        assert_eq!(
            bundled[0].arguments(Action::Apply).unwrap(),
            ["community", "catalog", "apply", "dusk"]
        );
        assert_eq!(
            local[0].arguments(Action::Apply).unwrap(),
            ["community", "catalog", "apply-installed", "dusk"]
        );
        assert_eq!(local[0].arguments(Action::Remove).unwrap()[2], "uninstall");
        assert!(bundled[0].arguments(Action::Remove).is_err());
    }

    #[test]
    fn plugins_only_allow_named_inspection_and_disable() {
        let entries = parse(Source::Plugin, "focus\twidget\n").unwrap();
        let item = &entries[0];
        assert_eq!(item.source.actions(), &[Action::Inspect, Action::Disable]);
        assert_eq!(
            item.arguments(Action::Inspect).unwrap(),
            ["plugin", "inspect-named", "focus"]
        );
        assert_eq!(
            item.arguments(Action::Disable).unwrap(),
            ["plugin", "disable", "focus"]
        );
        for action in [Action::Install, Action::Apply, Action::Remove] {
            assert!(item.arguments(action).is_err());
        }
    }

    #[test]
    fn empty_and_invalid_listings_do_not_turn_into_actions() {
        assert!(
            parse(Source::Plugin, "No enabled plugins.\n")
                .unwrap()
                .is_empty()
        );
        assert!(
            parse(Source::Installed, "No installed catalog entries.\n")
                .unwrap()
                .is_empty()
        );
        assert!(parse(Source::Installed, "../bad\twidget").is_err());
        assert!(parse(Source::Plugin, "missing kind").is_err());
        assert!(
            Job::File {
                id: "test".into(),
                path: "relative.toml".into()
            }
            .run()
            .is_err()
        );
    }
}
