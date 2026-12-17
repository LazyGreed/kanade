//! Ranking a query across the Launcher's providers, and the memo that keeps the last ranking
//! while nothing it depends on changed: a frame of a morph ranks nothing again.

use std::sync::{Arc, LazyLock, Mutex};

use kanade_runtime::MutexExt;

use super::apps::{Actions, Apps as AppsProvider};
use super::calculator::Calculator;
use super::choose::{self, Choices};
use super::commands;
use super::commands::Rec;
use super::destinations;
use super::destinations::{Destination, Destinations};
use super::local::{Files, Scope, exact_stem};
use super::provider::{self, Action, Answer, Fit, LauncherProvider};
use super::quicklinks::{Quicklink, Quicklinks};
use super::web;
use super::windows;
use super::{Layout, Section};
use crate::config;
use crate::sources;
use crate::sources::apps::App;

// what the providers find for the query in `visit`: best first, or, with nothing typed, the
// empty query's sections under a heading each
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Found {
    pub(super) answers: Vec<Answer>,

    // a heading over the answers it starts at, in the order they list
    pub(super) sections: Vec<Section>,
}

impl Found {
    // what a query finds, with no heading
    pub(super) fn ranked(answers: Vec<Answer>) -> Found {
        Found {
            answers,
            sections: Vec::new(),
        }
    }

    pub(super) fn layout(&self) -> Layout {
        Layout::of(&self.sections, self.answers.len())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.answers.is_empty()
    }

    pub(super) fn get(&self, at: usize) -> Option<&Answer> {
        self.answers.get(at)
    }
}

/*
 * the empty query's sections, in the order the plan gives them: the Recents by frecency, then the
 * Quicklinks, local shortcuts, Kanade's Commands, the open Windows and the Apps. A recent is taken
 * out of the section it would list in, so nothing lists twice, and a recent that no longer exists is
 * left out
 */
fn sections(
    apps: &[App],
    key: &Inputs,
    recording: Rec,
    quicklinks: &[Quicklink],
    destinations: &Destinations,
    titles: &[windows::Entry],
) -> Found {
    let commands = commands(key.launcher_commands, recording);
    let apps = AppsProvider(apps);

    let mut found_apps = apps.find("");
    let mut found_commands = commands.find("");
    let mut found_destinations = destinations.find("");
    let found_windows = windows::Titles(titles).find("");

    // the Recents, highest score first, each taken from the answers it would list among
    let recent = sources::recents::with(|usage| {
        usage
            .recent(crate::clock::unix_seconds())
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    });

    let mut recents = Vec::new();

    for key in recent {
        let key = key.as_str();
        let found = if key.starts_with("command:") {
            &mut found_commands
        } else if key.starts_with("destination:") {
            &mut found_destinations
        } else {
            &mut found_apps
        };

        if let Some(at) = found
            .iter()
            .position(|answer| kept(answer).as_deref() == Some(key))
        {
            let mut answer = found.remove(at);
            answer.fit = Fit::Recent;
            recents.push(answer);
        }
    }

    // Only enabled destinations left after removing Recents. Never preview file or clipboard data.
    found_destinations.retain(|answer| {
        matches!(
            answer.action,
            Action::Open(
                Destination::Controls
                    | Destination::Files
                    | Destination::Settings("appearance" | "displays")
            )
        )
    });

    gathered([
        ("Recents", recents),
        ("Quicklinks", Quicklinks(quicklinks).find("")),
        ("Shortcuts", found_destinations),
        ("Commands", found_commands),
        ("Windows", found_windows),
        ("Apps", found_apps),
    ])
}

/*
 * the sections laid out in the order given, each under its heading, and none for a section that
 * found nothing: a heading over no answers says nothing
 */
pub(super) fn gathered(sections: impl IntoIterator<Item = (&'static str, Vec<Answer>)>) -> Found {
    let mut answers = Vec::new();
    let mut placed = Vec::new();

    for (title, found) in sections {
        if found.is_empty() {
            continue;
        }

        placed.push(Section {
            title,
            at: answers.len(),
        });
        answers.extend(found);
    }

    Found {
        answers,
        sections: placed,
    }
}

// the key `sources::recents` keeps an answer under, none for one it never tracks
fn kept(answer: &Answer) -> Option<String> {
    match &answer.action {
        Action::Launch(_, id) | Action::Perform(_, id, _) => Some(sources::recents::app(id)),
        Action::Run(verb) => Some(sources::recents::command(verb)),
        Action::Open(destination) => Some(sources::recents::destination(destination.name())),
        _ => None,
    }
}

/*
 * rank by Fit, then launch class, keeping the match score order within a class. Score
 * alone must not decide across classes: `fit` may read an alias while the score reads the title.
 */
pub(super) fn learned_first(
    answers: &mut [Answer],
    query: &str,
    now: i64,
    usage: &sources::recents::Usage,
) {
    let query = query.trim().to_lowercase();

    answers.sort_by_cached_key(|answer| {
        let learned = kept(answer).map_or(0, |key| usage.learned(&key, &query, now));

        // For equally good matches, prefer navigation over an unlearned side effect.
        (
            answer.filler,
            answer.fit,
            std::cmp::Reverse(learned),
            answer.action.needs_review() || matches!(answer.action, Action::Perform(..)),
            !exact_stem(answer, &query),
        )
    });
}

/*
 * what the providers last found for a query, and what that depended on. The view runs every frame of
 * a morph (`crates/runtime/src/wayland/redraw.rs`), so ranking eight providers and sorting them
 * again each frame is work the frame does not change: it is kept until one of its inputs does
 */
#[derive(Default)]
struct Memo {
    key: Option<Inputs>,

    /*
     * the apps that `found` was ranked for, kept beside the key and compared rather than hashed: a
     * compare stops at the first app that differs, while hashing every name and action would cost
     * about as much as the ranking it saves. Only a ranking that runs copies them
     */
    apps: Vec<App>,

    // the user's quicklinks that `found` was ranked for, compared and kept the same way: so a config
    // reload that changes them ranks again, and a frame that changes nothing copies none of them
    quicklinks: Vec<Quicklink>,
    found: Arc<Found>,
    layout: Arc<Layout>,
}

// everything a ranking depends on besides its query, so a change to any of it ranks again
#[derive(Default, PartialEq, Eq)]
struct Inputs {
    visit: u64,

    // the query as typed, before trimming
    query: String,

    // the query's case is its own: the fit folds it, the recents do not
    recording: Rec,

    // whether the apps were read yet, and the two config switches
    read: bool,
    actions: bool,
    launcher_commands: bool,

    // what the ranking read off the services is not compared here: a write of one of them drops
    // the ranking through `forget`, so the frame reads none of it while the ranking stands

    /*
     * the second the ranking was made in. A score decays with the clock, and the queries that
     * launched an app are remembered for a while, so the answer is worked out again once a second
     * at most: fresh enough to watch, and a frame of a morph never re-ranks
     */
    now: i64,
}

static MEMO: LazyLock<Mutex<Memo>> = LazyLock::new(Mutex::default);

pub(super) fn clear_cache() {
    *MEMO.locked() = Memo::default();
}

/*
 * what was ranked is dropped, so the next draw ranks again. Called from a watcher: what a Service
 * was written with is not always what a ranking's inputs show, and the writes that leave them equal
 * are the ones a comparison alone would miss
 */
pub(super) fn forget() {
    MEMO.locked().key = None;
}

/*
 * `visit` supplies provider results, or only dmenu lines; `read` gates web until apps are loaded.
 * The answer and its layout are kept from the prior frame; every input it depends on is read each
 * frame, so a change re-ranks and draws the window that shows it.
 */
pub(super) fn found_with_layout(
    visit: u64,
    apps: &[App],
    query: &str,
    recording: Rec,
    read: bool,
) -> (Arc<Found>, Arc<Layout>) {
    found_with_layout_at(
        crate::clock::unix_seconds(),
        visit,
        apps,
        query,
        recording,
        read,
    )
}

// `found` at a given second, which is one of the ranking's inputs: a test that holds it steady is
// not re-ranked by the wall clock turning over between two of its calls
#[cfg(test)]
pub(super) fn found_at(
    now: i64,
    visit: u64,
    apps: &[App],
    query: &str,
    recording: Rec,
    read: bool,
) -> Arc<Found> {
    found_with_layout_at(now, visit, apps, query, recording, read).0
}

fn found_with_layout_at(
    now: i64,
    visit: u64,
    apps: &[App],
    query: &str,
    recording: Rec,
    read: bool,
) -> (Arc<Found>, Arc<Layout>) {
    if let Some((_, choices)) = choose::of(visit) {
        let found = Found::ranked(provider::ranked(&[&Choices(&choices)], query));
        let layout = found.layout();
        return (Arc::new(found), Arc::new(layout));
    }

    let config = config::get();

    // the Launcher holds no frecency key for a quicklink, so they list in config order within a Fit;
    // compared by borrow, so a frame that changes nothing copies none of them
    let quicklinks = &config.quicklinks;

    let mut memo = MEMO.locked();
    let same = memo.key.as_ref().is_some_and(|cached| {
        cached.visit == visit
            && cached.query == query
            && cached.recording == recording
            && cached.read == read
            && cached.actions == config.launcher_actions
            && cached.launcher_commands == config.launcher_commands
            && cached.now == now
    }) && memo.apps == apps
        && memo.quicklinks == *quicklinks;

    if !same {
        let key = Inputs {
            visit,
            query: query.to_owned(),
            recording,
            read,
            actions: config.launcher_actions,
            launcher_commands: config.launcher_commands,
            now,
        };
        let ranked = rank(apps, query, recording, read, &key, quicklinks);
        let layout = ranked.layout();
        memo.found = Arc::new(ranked);
        memo.layout = Arc::new(layout);
        memo.key = Some(key);
        memo.apps = apps.to_vec();
        memo.quicklinks = quicklinks.clone();
    }

    // one reference each, so a frame that changes nothing copies no answer or layout
    (Arc::clone(&memo.found), Arc::clone(&memo.layout))
}

// what the providers find now, which `found` keeps until its inputs change
fn rank(
    apps: &[App],
    query: &str,
    recording: Rec,
    read: bool,
    key: &Inputs,
    quicklinks: &[Quicklink],
) -> Found {
    if query.trim().starts_with('?') {
        if !key.launcher_commands {
            return Found::default();
        }
        let rest = query.trim()[1..].trim();
        let provider = commands(true, recording);
        let mut ranked = provider::ordered(provider.find_any(rest), rest);

        // Learned queries order commands that fit alike.
        sources::recents::with(|usage| learned_first(&mut ranked, query, key.now, usage));

        return Found::ranked(ranked);
    }

    // Scoped queries stay local even if the module is off or nothing matches.
    if let Some(scope) = Scope::parse(query) {
        let mut answers = scope.answers(apps, recording);
        if matches!(
            scope,
            Scope::Apps(_) | Scope::Actions(_) | Scope::Settings(_)
        ) {
            sources::recents::with(|usage| learned_first(&mut answers, query, key.now, usage));
        }
        return Found::ranked(answers);
    }

    // read only when a ranking is made, never on the frames that reuse one
    let destinations = destinations();
    let titles = windows::titles();

    grouped(
        query,
        || sections(apps, key, recording, quicklinks, &destinations, &titles),
        || {
            let mut ranked = provider::ranked(
                &[
                    &Calculator,
                    &AppsProvider(apps),
                    &Actions(apps, key.actions),
                    &windows::Titles(&titles),
                    &destinations,
                    &Quicklinks(quicklinks),
                    &commands(key.launcher_commands, recording),
                    &Files,
                ],
                query,
            );

            sources::recents::with(|usage| learned_first(&mut ranked, query, key.now, usage));

            Found::ranked(offered(query, ranked, read, web::openable))
        },
    )
}

/*
 * what a typed query lists: what the providers found, or, when none of them actually fits it, the
 * web's two rows after any filler. The fallback lives here, off the providers' own list, so a
 * provider can never answer it and the web can never outrank an answer. A filler is a
 * row offered for any text, like a passing quicklink its title does not fit, so it is no answer and
 * does not keep the web away. `openable` is asked only when the web is offered, so a
 * query the providers answer reads no PATH
 */
pub(super) fn offered(
    query: &str,
    ranked: Vec<Answer>,
    read: bool,
    openable: impl FnOnce() -> bool,
) -> Vec<Answer> {
    let answered = ranked.iter().any(|answer| !answer.filler);

    match answered || !read {
        true => ranked,
        false => {
            let mut offered = ranked;
            offered.extend(web::offers(query, openable));
            offered
        }
    }
}

/*
 * the answers a query finds: with nothing typed the empty query's sections, and the ranking
 * itself for anything typed; each is built only when it is the one to list, so a typed query never
 * asks the providers for an empty one
 */
pub(super) fn grouped(
    query: &str,
    sections: impl FnOnce() -> Found,
    ranked: impl FnOnce() -> Found,
) -> Found {
    if query.trim().is_empty() {
        sections()
    } else {
        ranked()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_search_offers_enabled_shortcuts_once_and_no_private_contents() {
        let empty = |destinations: Destinations| {
            sections(&[], &Inputs::default(), Rec::Idle, &[], &destinations, &[])
        };
        assert!(empty(Destinations::default()).is_empty());
        let found = empty(Destinations {
            controls: true,
            files: true,
            clipboard: true,
            ..Default::default()
        });
        for destination in [Destination::Controls, Destination::Files] {
            let action = Action::Open(destination);
            assert_eq!(
                found
                    .answers
                    .iter()
                    .filter(|row| row.action == action)
                    .count(),
                1
            );
        }
        assert!(
            found
                .answers
                .iter()
                .all(|row| matches!(row.action, Action::Open(_)))
        );
        assert!(
            found
                .answers
                .iter()
                .filter(|row| row.fit != Fit::Recent)
                .all(|row| matches!(
                    row.action,
                    Action::Open(Destination::Controls | Destination::Files)
                ))
        );
    }
}
