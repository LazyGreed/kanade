//! Recent and local files join ordinary results. Clipboard history requires an explicit search.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use kanade_runtime::MutexExt;
use kanade_runtime::service::Service;

use super::apps::{Actions, Apps};
use super::calculator::Calculator;
use super::commands::Rec;
use super::destinations;
use super::provider::{self, Action, Answer, Fit, LauncherProvider, Mark};
use super::{commands, windows};
use crate::config;
use crate::icon::Icon;
use crate::modules;
use crate::sources::apps::App;
use crate::sources::clipboard::{Clipboard, Entry};
use crate::sources::shelf::{Recent, Shelf};
use crate::surfaces::clipboard;

#[derive(Debug, PartialEq)]
pub(super) enum Scope<'a> {
    Apps(&'a str),
    Assistant(&'a str),
    Chain(&'a str),
    Windows(&'a str),
    Actions(&'a str),
    Units(&'a str),
    Settings(&'a str),
    Calculate(&'a str),
    Recent(&'a str),
    Files(&'a str),
    Clips(&'a str),
}

impl<'a> Scope<'a> {
    pub(super) fn parse(query: &'a str) -> Option<Self> {
        let query = query.trim();
        if let Some(sum) = query.strip_prefix('=') {
            return Some(Self::Calculate(sum.trim()));
        }
        let (prefix, term) = query.split_once(':')?;
        let term = term.trim();
        Some(match prefix.to_ascii_lowercase().as_str() {
            "apps" => Self::Apps(term),
            "ask" => Self::Assistant(term),
            "chain" => Self::Chain(term),
            "windows" => Self::Windows(term),
            "actions" => Self::Actions(term),
            "calc" | "calculator" => Self::Calculate(term),
            "units" => Self::Units(term),
            "settings" => Self::Settings(term),
            "recent" => Self::Recent(term),
            "clip" => Self::Clips(term),
            "files" => Self::Files(term),
            _ => return None,
        })
    }

    pub(super) fn next(query: &'a str) -> String {
        let (prefix, term) = match Self::parse(query) {
            Some(Self::Apps(term)) => ("files:", term),
            Some(Self::Files(term) | Self::Recent(term)) => ("windows:", term),
            Some(Self::Windows(term)) => ("actions:", term),
            Some(Self::Actions(term)) => ("calc:", term),
            Some(Self::Calculate(term)) => ("units:", term),
            Some(
                Self::Assistant(term)
                | Self::Chain(term)
                | Self::Units(term)
                | Self::Settings(term)
                | Self::Clips(term),
            ) => ("apps:", term),
            None => ("apps:", query.trim()),
        };
        format!("{prefix} {term}")
    }

    pub(super) fn answers(&self, apps: &[App], recording: Rec) -> Vec<Answer> {
        match *self {
            Self::Assistant(term) => commands(config::get().launcher_commands, recording)
                .assistant(term)
                .into_iter()
                .collect(),
            Self::Chain(term) => commands(config::get().launcher_commands, recording)
                .chain(term)
                .into_iter()
                .collect(),
            Self::Apps(term) => provider::ranked(&[&Apps(apps)], term),
            Self::Settings(term) if modules::on("settings") => {
                provider::ordered(destinations::settings_matches(term), term)
            }
            Self::Windows(term) if modules::on("windows") => {
                provider::ordered(windows::Titles(&windows::titles()).matching(term), term)
            }
            Self::Actions(term) => {
                let config = config::get();
                let mut answers = Actions(apps, config.launcher_actions).scoped(term);
                if config.launcher_commands {
                    answers.extend(commands(true, recording).find_any(term));
                }
                provider::ordered(answers, term)
            }
            Self::Calculate(term) => Calculator.find(term),
            Self::Units(term) => Calculator::units(term),
            Self::Files(term) if !term.is_empty() && modules::on("files-surface") => combined(term),
            Self::Recent(term) | Self::Files(term) if modules::on("files-surface") => {
                ordered_files(files(&Shelf::read().files, term), term)
            }
            Self::Clips(term) if !term.is_empty() && modules::on("clipboard-surface") => {
                clips(Clipboard::read().entries(), term)
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn empty(&self) -> &'static str {
        match self {
            Self::Assistant(_) | Self::Chain(_) if !config::get().launcher_commands => {
                "Commands disabled"
            }
            Self::Assistant("") => "Try ask: quiet time then dim the screen",
            Self::Assistant(term) if super::intent::model::pending(term) => {
                "Checking the local model…"
            }
            Self::Assistant(_) => "Use 1–4 enabled actions separated by ‘then’",
            Self::Chain(_) => "Use 2–4 enabled steps, e.g. chain: dnd + dimmer",
            Self::Apps(_) => "No matching apps",
            Self::Windows(_) if !modules::on("windows") => "Windows disabled",
            Self::Windows(_) => "No matching windows",
            Self::Actions(_)
                if !config::get().launcher_actions && !config::get().launcher_commands =>
            {
                "Actions disabled"
            }
            Self::Actions(_) => "No matching actions",
            Self::Units(_) => "Try units: 5 km or units: 1 kWh to J",
            Self::Settings(_) if !modules::on("settings") => "Settings disabled",
            Self::Settings(_) => "No matching settings",
            Self::Calculate(_) => "Try = 12 * 8 or = 5 km to m",
            Self::Files(_) | Self::Recent(_) if !modules::on("files-surface") => "Files disabled",
            Self::Files("") | Self::Recent(_) => "No matching recent files",
            Self::Files(_) => "No matching files",
            Self::Clips(_) if !modules::on("clipboard-surface") => "Clipboard disabled",
            Self::Clips("") => "Type a clipboard search after clip:",
            Self::Clips(_) => "No matching clipboard entries",
        }
    }
}

pub(super) struct Files;

impl LauncherProvider for Files {
    fn find(&self, query: &str) -> Vec<Answer> {
        if query.chars().nth(1).is_none() || !modules::on("files-surface") {
            return Vec::new();
        }
        combined(query)
    }
}

// Keep one in-memory snapshot. Filesystem calls only happen on the scan worker.
#[derive(Default, Clone, PartialEq)]
pub(super) struct LocalFiles(Vec<Recent>);

impl Service for LocalFiles {
    fn new() -> Self {
        Self::default()
    }
    fn listen() {}
}

pub(super) fn opened(visit: u64) {
    static ASKED: Mutex<Option<u64>> = Mutex::new(None);
    static BUSY: AtomicBool = AtomicBool::new(false);
    if ASKED.locked().replace(visit) == Some(visit) || BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let started = std::thread::Builder::new()
        .name("launcher-files".into())
        .spawn(|| {
            let files = std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|home| home.is_absolute())
                .map(|home| scan(&home))
                .unwrap_or_default();
            *LocalFiles::write() = LocalFiles(files);
            BUSY.store(false, Ordering::Release);
        });
    if started.is_err() {
        BUSY.store(false, Ordering::Release);
    }
}

fn scan(home: &Path) -> Vec<Recent> {
    let mut found = Vec::new();
    for folder in ["Documents", "Desktop", "Downloads"] {
        let dir = home.join(folder);
        if !dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(256).flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.')
                || name.chars().any(char::is_control)
                || !entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                continue;
            }
            found.push(Recent {
                path: entry.path(),
                name,
                folder: format!("~/{folder}"),
                modified: 0,
            });
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

fn combined(term: &str) -> Vec<Answer> {
    let shelf = Shelf::read();
    let local = LocalFiles::read();
    merged(&shelf.files, &local.0, term)
}

fn merged(recent: &[Recent], local: &[Recent], term: &str) -> Vec<Answer> {
    let known: HashSet<_> = recent.iter().map(|file| &file.path).collect();
    let mut answers = files(recent, term);
    answers.extend(matching(
        local.iter().filter(|file| !known.contains(&file.path)),
        term,
        "Local",
    ));
    let mut answers = ordered_files(answers, term);
    answers.truncate(64);
    answers
}

fn ordered_files(answers: Vec<Answer>, term: &str) -> Vec<Answer> {
    let mut answers = provider::ordered(answers, term);
    if !term.is_empty() {
        let term = term.to_lowercase();
        answers.sort_by_cached_key(|answer| (answer.fit, !exact_stem(answer, &term)));
    }
    answers
}

pub(super) fn exact_stem(answer: &Answer, lowercase_term: &str) -> bool {
    answer.fit == Fit::Prefix
        && matches!(answer.action, Action::File(_))
        && Path::new(&answer.title)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.to_lowercase() == lowercase_term)
}

fn files(recent: &[Recent], term: &str) -> Vec<Answer> {
    matching(recent.iter(), term, "Recent")
}

fn matching<'a>(items: impl Iterator<Item = &'a Recent>, term: &str, kind: &str) -> Vec<Answer> {
    items
        .filter_map(|file| {
            let path = file.path.to_str().filter(|path| path.starts_with('/'))?;
            // A filename can match by initials even when no literal term occurs in the path.
            let fit = provider::fit(term, &file.name)
                .or_else(|| file.matches(term).then_some(Fit::Anywhere))?;
            Some(Answer {
                fit,
                filler: false,
                title: file.name.clone(),
                detail: format!("{kind} · {}", file.folder),
                mark: Mark::Icon(Icon::Text),
                action: Action::File(path.to_owned()),
            })
        })
        .collect()
}

fn clips(entries: &[Entry], term: &str) -> Vec<Answer> {
    let answers = clipboard::found_at(entries, term)
        .into_iter()
        .map(|index| {
            let entry = &entries[index];
            let summary = clipboard::summary(entry);
            Answer {
                fit: provider::fit(term, &summary.title).unwrap_or(Fit::Anywhere),
                filler: false,
                title: summary.title,
                detail: format!("Restore · {}", summary.detail),
                mark: Mark::Icon(Icon::Clipboard),
                action: Action::Restore(entry.id),
            }
        })
        .collect();
    provider::ordered(answers, term)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::clipboard::Content;
    use crate::surfaces::launcher::rank::learned_first;

    #[test]
    fn history_requires_a_scope_and_search_text() {
        for query in ["", "clip", "clipboard", "notes clip:secret", ">", "?clip:x"] {
            assert_eq!(Scope::parse(query), None);
        }
        assert_eq!(Scope::parse(" CLIP: a:b "), Some(Scope::Clips("a:b")));
        assert!(
            Scope::parse("clip: ")
                .unwrap()
                .answers(&[], Rec::Idle)
                .is_empty()
        );
    }

    #[test]
    fn scan_skips_hidden_files_symlinks_and_subdirectories() {
        use std::os::unix::fs::symlink;
        let home =
            std::env::temp_dir().join(format!("kanade-launcher-scan-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let docs = home.join("Documents");
        fs::create_dir(&docs).unwrap();
        fs::create_dir(docs.join("nested")).unwrap();
        for name in ["report.pdf", ".hidden", "nested/other.pdf"] {
            fs::write(docs.join(name), []).unwrap();
        }
        symlink(docs.join("report.pdf"), docs.join("link")).unwrap();
        symlink(&docs, home.join("Desktop")).unwrap();
        let found = scan(&home);
        fs::remove_dir_all(&home).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, docs.join("report.pdf"));
    }

    #[test]
    fn local_and_recent_matches_share_rank_and_deduplicate_by_path() {
        let file = |name: &str, folder: &str| Recent {
            name: name.into(),
            folder: folder.into(),
            path: format!("/{folder}/{name}").into(),
            modified: 0,
        };
        let recent = [file("report.pdf", "Desktop")];
        let local = [
            recent[0].clone(),
            file("report", "Documents"),
            file("report.pdf", "Downloads"),
        ];
        let ranked = merged(&recent, &local, "report");
        assert_eq!(ranked.len(), 3);
        assert_eq!(ranked[0].action, Action::File("/Documents/report".into()));
        assert_eq!(ranked[1].detail, "Recent · Desktop");
        assert_eq!(ranked[2].detail, "Local · Downloads");
        assert!(merged(&recent, &local, "missing").is_empty());
    }

    #[test]
    fn exact_stems_outrank_longer_prefixes_but_follow_literal_names() {
        let [prefix, stem, literal] =
            ["rePorting.pdf", "Report.pdf", "report"].map(|name| Recent {
                name: name.into(),
                folder: "Docs".into(),
                path: format!("/Docs/{name}").into(),
                modified: 0,
            });
        let answers = merged(&[prefix], &[stem, literal], "REPORT");
        assert_eq!(
            answers.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(),
            ["report", "Report.pdf", "rePorting.pdf"]
        );

        // The global scorer rewards the camel-case boundary in rePorting.
        let mut ranked = provider::ordered(answers, "REPORT");
        learned_first(&mut ranked, "REPORT", 0, &Default::default());
        assert_eq!(ranked[1].title, "Report.pdf");
    }

    #[test]
    fn files_rank_names_before_folder_matches_and_keep_absolute_paths() {
        let recent = ["/notes/a", "-notes", "/work/Notes"].map(|path| Recent {
            name: path.rsplit('/').next().unwrap().into(),
            folder: path.rsplit_once('/').unwrap_or_default().0.into(),
            path: path.into(),
            modified: 0,
        });
        let answers = provider::ordered(files(&recent, "notes"), "notes");
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0].action, Action::File("/work/Notes".into()));
        assert_eq!(answers[1].fit, Fit::Anywhere);
    }

    #[test]
    fn abbreviated_filenames_follow_literal_names_and_keep_folder_search() {
        let recent = ["Quarterly Budget Report.pdf", "QBR.pdf", "QBR"].map(|name| Recent {
            name: name.into(),
            folder: "Finance".into(),
            path: format!("/Finance/{name}").into(),
            modified: 0,
        });
        let Some(Scope::Files(term)) = Scope::parse("files: qbr") else {
            panic!("expected a file query");
        };
        let answers = provider::ordered(files(&recent, term), term);
        assert_eq!(
            answers.iter().map(|a| a.fit).collect::<Vec<_>>(),
            [Fit::Exact, Fit::Prefix, Fit::Terms]
        );
        assert_eq!(
            answers[2].action,
            Action::File("/Finance/Quarterly Budget Report.pdf".into())
        );
        assert_eq!(files(&recent, "finance budget")[0].fit, Fit::Anywhere);
        assert!(files(&recent, "rbq").is_empty());
    }

    #[test]
    fn clipboard_ranks_by_preview_but_restores_by_id() {
        let _turn = clipboard::MEMO_TURN.locked();
        clipboard::clear_cache();
        let entries = [(7, "some notes"), (42, "Notes")].map(|(id, text)| Entry {
            id,
            content: Content::Text(text.into()),
            pinned: false,
        });
        let answers = clips(&entries, "notes");
        assert_eq!(answers[0].action, Action::Restore(42));
        assert_eq!(answers[1].action, Action::Restore(7));
        assert!(clips(&entries, "absent").is_empty());
        clipboard::clear_cache();
    }
}
