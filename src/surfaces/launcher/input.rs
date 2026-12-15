//! Keyboard, paste, pointer activation, and wheel input handling for the Launcher Surface.

use std::time::Instant;

use kanade_runtime::service::Service;
use kanade_runtime::{Key, MutexExt, paste};

use crate::config;
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::sources::apps::Apps;

use super::super::store;
use super::super::visit::Visited;
use super::actions;
use super::choose;
use super::commands::Rec;
use super::destinations::{Destination, Destinations};
use super::execute::{acted, copy, open, press};
use super::provider::Answer;
use super::rank::found_with_layout;
use super::state::{DISPLAYED, Intent, Pressing, Search};
use super::{destinations, recorded};

// whether `key` hands the Launcher off to a prefix's Surface: only the key that typed
// the character does, only while the Surface's Module is on, and never in a dmenu's visit, whose
// stdin lines are the only provider
pub(super) fn hands_off(
    visit: u64,
    key: Key,
    query: &str,
    offered: &Destinations,
) -> Option<Destination> {
    if !matches!(key, Key::Character(_)) || choose::of(visit).is_some() {
        return None;
    }

    match query {
        "@" if offered.wallpapers => Some(Destination::Wallpapers),
        ":" if offered.emoji => Some(Destination::Emoji),
        ">" if offered.clipboard => Some(Destination::Clipboard),
        "~" if offered.files => Some(Destination::Files),
        _ => None,
    }
}

/*
 * a key while this island shows the Launcher; false for one it does not use, which the window's
 * own keys then get. A key it uses keeps the held island open for another hold
 */
pub fn key(monitor: &str, key: Key) -> bool {
    let (visit, rec) = {
        let island = IslandService::read();

        if island.presentation(monitor) != Presentation::Expanded(Surface::Launcher) {
            return false;
        }

        (island.visit(), recorded(&island))
    };

    typed(monitor, visit, rec, key)
}

/*
 * the keys a Launcher's visit takes, once something says it is the one showing: the search, its
 * sections and its actions, and the press the key came to. Both hosts call this, so a detached
 * Launcher searches and presses exactly as one in the Island does
 */
pub(super) fn typed(monitor: &str, visit: u64, rec: Rec, key: Key) -> bool {
    let search = Search::read().of(visit);
    let apps = Apps::read();
    let (found, layout) = found_with_layout(visit, apps.list(), &search.query, rec, apps.found());

    let search = search.follow_selection(&found, &layout);
    let navigating =
        search.panel.is_none() && matches!(key, Key::Up | Key::Down | Key::Tab | Key::BackTab);
    let Some((mut search, requested)) = search.step(key, &layout) else {
        return false;
    };
    let intent = search.guarded_intent(requested, &found, DISPLAYED.locked().as_ref());
    if intent != requested {
        // A refresh changed the target. Wait for the replacement to draw.
        search.selected_action = None;
    } else if navigating || matches!(intent, Intent::At(_)) {
        search.selected_action = found.get(search.selected).map(|row| row.action.clone());
    } else if matches!(key, Key::Backspace | Key::Delete) {
        search.selected_action = None;
    }

    let query = search.query.clone();

    // what `Ctrl+C` copies, read before the search is stored, which moves it
    let selected_query = search
        .selection()
        .map(|range| search.query[range].to_owned());

    // a failed press is said until the next key
    if matches!(search.pressing, Pressing::Failed(..)) {
        search.pressing = Pressing::Idle;
    }
    search.note = None;

    // the answer the panel acts on, or the row of it its ring is on; read before the search is
    // stored, which moves it
    let selected = search.selected;
    let panel = search.panel.clone();
    let offer = panel
        .as_ref()
        .and_then(|panel| panel.offers.get(search.chosen))
        .and_then(|offer| offer.act.clone());

    store(search);

    IslandService::write().attend(monitor, Instant::now());

    if intent == Intent::Idle {
        let destinations = destinations();
        if let Some(destination) = hands_off(visit, key, &query, &destinations) {
            let _ = open(monitor, &destination);
            return true;
        }
    }

    match intent {
        Intent::Idle => {}

        // `Ctrl+K` opens the actions of the answer selected now, which the view then draws
        Intent::Panel => {
            if let Some(answer) = found.get(selected) {
                opened(visit, answer);
            }
        }

        Intent::Selected | Intent::At(_) => {
            if let Some(answer) = found.get(selected) {
                activate(monitor, visit, answer, &query);
            }
        }

        Intent::Offer => {
            if let Some(act) = offer {
                acted(monitor, visit, act, &query);
            }
        }

        Intent::Paste => ask_for_paste(monitor, visit),

        Intent::Copy => {
            if let Some(selected) = selected_query {
                copied(selected);
            }
        }
    }

    true
}

/*
 * `Ctrl+V`: the runtime reads the clipboard's text on the event loop and calls back with it, which
 * is why the query is read again there rather than taken from the search this key stored. A visit
 * that ended, or a Launcher that is no longer showing, takes nothing; a clipboard that is not text
 * never calls back at all, and leaves the query as it was
 */
fn ask_for_paste(monitor: &str, visit: u64) {
    let monitor = monitor.to_owned();

    paste::request(Box::new(move |text| {
        // a visit that ended, or a Launcher that is no longer showing, takes nothing
        if !showing(&monitor, visit) {
            return;
        }

        // the read is its own statement, so the lock is given back before `store` takes it again
        let pasted = Search::read().of(visit).pasted(&text);

        // storing it draws the new query, and the watch on the search refits the list
        if let Some(search) = pasted {
            store(search);

            IslandService::write().attend(&monitor, Instant::now());
        }
    }));
}

/*
 * whether `visit` is still the Launcher this monitor shows, in either host: a paste or a
 * copy that lands after it closed changes nothing
 */
pub(super) fn showing(monitor: &str, visit: u64) -> bool {
    let island = IslandService::read();

    match island.detached_on() {
        Some((name, open)) => name == monitor && open == visit,
        None => {
            island.presentation(monitor) == Presentation::Expanded(Surface::Launcher)
                && island.visit() == visit
        }
    }
}

// `Ctrl+C` on the selected query: it goes on the clipboard off the draw thread, and a refusal only
// logs, in `copy`, as a Launcher answer's does
fn copied(text: String) {
    let _ = copy(text, |_| {});
}

// Mouse, Enter and numbered shortcuts all pass through the same review step.
pub(super) fn activate(monitor: &str, visit: u64, answer: &Answer, query: &str) {
    let search = Search::read().of(visit);
    if !showing(monitor, visit) || search.panel.is_some() || search.query != query {
        return;
    }
    if answer.action.needs_review() {
        opened(visit, answer);
    } else {
        press(monitor, visit, answer.action.clone(), query);
    }
}

fn opened(visit: u64, answer: &Answer) {
    let apps = Apps::read();
    let pinned = config::get().pinned.clone();
    let panel = actions::of(answer, apps.list(), &pinned);

    let mut search = Search::read().of(visit);

    if search.visit != visit {
        return;
    }

    search.open_panel(panel);
    store(search);
}

/*
 * a row of the actions pressed by pointer: the same as Enter on it, over the answer the Launcher
 * still has selected, and the query it was found by
 */
pub(super) fn act_on(monitor: &str, visit: u64, generation: u64, index: usize) {
    if !showing(monitor, visit) {
        return;
    }
    let search = Search::read().of(visit);
    let Some(act) = search.displayed_offer(DISPLAYED.locked().as_ref(), generation, index) else {
        return;
    };
    acted(monitor, visit, act.clone(), &search.query);
}

// the actions' rows scrolled by the wheel
pub(super) fn wheel_panel(lines: f32) {
    let visit = IslandService::read().visit();
    let search = Search::read().of(visit);

    if search.panel.is_none() {
        return;
    }

    store(search.scrolled_offers(lines));
}

// down scrolls further down the list, or the actions' rows while they show
pub(super) fn wheel(lines: f32) {
    let (visit, rec) = {
        let island = IslandService::read();

        (island.visit(), recorded(&island))
    };

    let search = Search::read().of(visit);

    if search.panel.is_some() {
        store(search.scrolled_offers(lines));
        return;
    }

    let apps = Apps::read();
    let (found, layout) = found_with_layout(visit, apps.list(), &search.query, rec, apps.found());
    let mut search = search
        .follow_selection(&found, &layout)
        .wheel(lines, &layout);
    search.selected_action = found.get(search.selected).map(|row| row.action.clone());
    store(search);
}
