//! Recent files join ordinary results. Clipboard history requires an explicit search.

use kanade_runtime::service::Service;

use super::provider::{self, Action, Answer, Fit, LauncherProvider, Mark};
use crate::icon::Icon;
use crate::modules;
use crate::sources::clipboard::{Clipboard, Entry};
use crate::sources::shelf::{Recent, Shelf};
use crate::surfaces::clipboard;

#[derive(Debug, PartialEq)]
pub(super) enum Scope<'a> {
    Files(&'a str),
    Clips(&'a str),
}

impl<'a> Scope<'a> {
    pub(super) fn parse(query: &'a str) -> Option<Self> {
        let (prefix, term) = query.trim().split_once(':')?;
        if prefix.eq_ignore_ascii_case("clip") {
            Some(Self::Clips(term.trim()))
        } else if prefix.eq_ignore_ascii_case("files") {
            Some(Self::Files(term.trim()))
        } else {
            None
        }
    }

    pub(super) fn answers(&self) -> Vec<Answer> {
        match *self {
            Self::Files(term) if modules::on("files-surface") => {
                provider::ordered(files(&Shelf::read().files, term), term)
            }
            Self::Clips(term) if !term.is_empty() && modules::on("clipboard-surface") => {
                clips(Clipboard::read().entries(), term)
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn empty(&self) -> &'static str {
        match self {
            Self::Files(_) if !modules::on("files-surface") => "Files disabled",
            Self::Files(_) => "No matching recent files",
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
        files(&Shelf::read().files, query)
    }
}

fn files(recent: &[Recent], term: &str) -> Vec<Answer> {
    recent
        .iter()
        .filter_map(|file| {
            let path = file.path.to_str().filter(|path| path.starts_with('/'))?;
            // A filename can match by initials even when no literal term occurs in the path.
            let fit = provider::fit(term, &file.name)
                .or_else(|| file.matches(term).then_some(Fit::Anywhere))?;
            Some(Answer {
                fit,
                filler: false,
                title: file.name.clone(),
                detail: format!("File · {}", file.folder),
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
    use kanade_runtime::MutexExt;

    #[test]
    fn history_requires_a_scope_and_search_text() {
        for query in ["", "clip", "clipboard", "notes clip:secret", ">", "?clip:x"] {
            assert_eq!(Scope::parse(query), None);
        }
        assert_eq!(Scope::parse(" CLIP: a:b "), Some(Scope::Clips("a:b")));
        assert!(Scope::parse("clip: ").unwrap().answers().is_empty());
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
