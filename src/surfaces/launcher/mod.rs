//! The Launcher Surface: a search over its providers, the apps `sources::apps` lists and their own
//! actions, the open windows (`windows`), the calculator, where Kanade goes (Wi-Fi, Bluetooth, each
//! Surface, Settings and each setting), and commands (`commands`, Kanade's own verbs), best answer
//! first. A typed `@`, `:` or `>` opens the Surface of that name at once, and `?` lists the command
//! table alone.
//! It opens only from IPC or a keybind, so it always holds the keyboard: typing searches, the arrow
//! keys move the selection, Enter presses the selected answer and a click the one clicked. An app
//! starts and the island closes; a value is copied, and the island closes once it is, or says it was
//! not; a command runs through the socket and closes the island once answered, or says `Not run`. It
//! says when the apps are still being found and when nothing matches. With nothing typed it lists
//! sections, a heading over each: the Recents (by frecency), then Kanade's Commands, the open Windows
//! and the Apps. `Ctrl+K` opens the actions of the selected answer (`actions`) in the list's place,
//! `Ctrl+1` through `Ctrl+9` press the nth answer, and `kanade dmenu` opens it on a script's lines
//! alone (`choose`). A query nothing answers offers to search Google for it or open it in the
//! browser (`web`).

#[cfg(test)]
use std::sync::Arc;

use std::sync::Mutex;
use std::thread;
use std::time::Instant;

use kanade_runtime::MutexExt;
use kanade_runtime::service::{self, Service};
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, End, Image, Key, Padding, Parent, Rectangle, Row, Scroll, Size,
    SpaceBetween, Stack, Start, Text, TextLine, Widget, children, paste, single_line,
};

use crate::config;
use crate::icon::Icon;
use crate::island::geometry;
use crate::island::presentation::{Input, Presentation, Surface};
use crate::island::service::IslandService;
use crate::settings;
use crate::sources::apps::Apps;
use crate::sources::bluetooth::Adapter;
use crate::sources::network::Connectivity;
use crate::sources::niri::{self, Acted};
use crate::sources::system::Radio;
use crate::sources::{self, clipboard, live, recording};
use crate::theme::space::{INSET, TARGET};
use crate::theme::{self, ThemeRoles, radius};
use crate::{modules, view};

use super::visit::Visited;
use super::{capture, controls, store};

mod actions;
mod apps;
mod browser;
mod calculator;
pub mod choose;
mod commands;
mod destinations;
pub mod detached;
mod local;
mod provider;
pub mod quicklinks;
mod rank;
pub mod ready;
mod units;
pub mod web;
pub mod windows;

use actions::{Act, Offer, Panel};
#[cfg(test)]
use apps::Apps as AppsProvider;
use choose::Choosing;
use commands::{Commands, Rec};
use destinations::{Destination, Destinations};
use provider::{Action, Answer, Mark};
#[cfg(test)]
use provider::{Fit, LauncherProvider};
#[cfg(test)]
use quicklinks::{Quicklink, Quicklinks};

use rank::{Found, forget, found_with_layout};

#[cfg(test)]
use rank::{found_at, gathered, grouped, learned_first, offered};

// the memo is dropped on a config or appearance change, from outside this module
pub(super) fn clear_cache() {
    rank::clear_cache();
}

// the content's width, which every row fills, as wide as the largest body (`island.width`)
fn width() -> f32 {
    view::largest().width - 2.0 * INSET
}

const FIELD: f32 = 50.0;
const FIELD_INSET: f32 = 10.0;
const DIVIDER: f32 = 1.0;
const GAP: f32 = 6.0;
const HEADER_CHROME: f32 = FIELD + DIVIDER + 2.0 * GAP;
const HINT_SPACE: f32 = 44.0;

// raw vertical list room left by the largest body (`island.height`)
fn available_room() -> f32 {
    (view::largest().height - 2.0 * INSET - HEADER_CHROME).max(ROW)
}

// snaps an available list height down to an exact integer count of full rows + gaps so the
// scroll viewport never clips a partial row at its bottom edge
fn snapped_room(available: f32, row_height: f32) -> f32 {
    let step = row_height + ROW_GAP;
    let count = ((available + ROW_GAP + 1e-3) / step).floor().max(1.0);
    (count * row_height + (count - 1.0) * ROW_GAP).min(available)
}

// what the rows scroll in: exact whole rows within what the largest body (`island.height`) leaves
fn room() -> f32 {
    snapped_room(available_room(), ROW)
}

// what a state, as no match, takes of the list
const STATE: f32 = 120.0;

// `ROWS` at a time in the least largest body, more in a taller one
const LEAST_LIST: f32 = geometry::CALENDAR.height - 2.0 * INSET - HEADER_CHROME;

const ROWS: usize = 5;
const ROW_GAP: f32 = 4.0;
const ROW: f32 = ((LEAST_LIST - (ROWS - 1) as f32 * ROW_GAP) / ROWS as f32) as u32 as f32;
const ROW_INSET: f32 = 10.0;

// a section's heading, above the answers it names
const HEADER: f32 = 24.0;

// a row of the actions `Ctrl+K` opens, and the line under them that says a pin was refused
const OFFER: f32 = 40.0;
const NOTE: f32 = 22.0;

const ICON: f32 = 28.0;
const ICON_GAP: f32 = 12.0;

// the typed text's size, and the caret after it
const QUERY: f32 = theme::text::TITLE_LARGE;
const CARET: f32 = 2.0;

// a calculator's value read out in dots this far apart and this round, and the return keycap's room
const DOT_PITCH: f32 = 3.5;
const DOT_RADIUS: f32 = 1.4;
const KEYCAP: f32 = 24.0;

const QUERY_START: f32 = FIELD_INSET + TARGET + ICON_GAP;

// pixels per wheel line
const WHEEL: f32 = 40.0;

/*
 * the query, the selection and the scroll for one visit of the Surface (`IslandService::visit`),
 * so every opening starts empty at the top. Written by input only, never by the view
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Search {
    visit: u64,
    query: String,
    caret: usize,
    anchor: Option<usize>,
    dragging: bool,
    query_scroll: f32,

    // in the answers the query finds
    selected: usize,
    // A background refresh can insert a file above the row the user chose.
    selected_action: Option<Action>,

    // how far the rows scrolled, in pixels
    offset: f32,

    pressing: Pressing,

    // the actions `Ctrl+K` opened over the selected answer, none while the list shows
    panel: Option<Panel>,
    panel_generation: u64,

    // where the panel's ring is, and how far its rows scrolled
    chosen: usize,
    panel_offset: f32,

    // a pin or unpin the settings file refused, with why, said under the panel's rows
    note: Option<String>,
}

/*
 * a copy or a wallpaper, from its press until it is done or failed, of the answer pressed; so the
 * row of that answer says it failed, whichever is selected by then
 */
#[derive(Debug, Clone, Default, PartialEq)]
enum Pressing {
    #[default]
    Idle,
    Waiting(Action),

    // with why
    Failed(Action, String),
}

/*
 * what a key asks for once the search has taken it: nothing, the answer the search selects, the nth
 * answer of the list (`Ctrl+1`), the row of the open panel its ring is on, the panel of the answer
 * selected, the clipboard's text read for the query (`Ctrl+V`), or the selected query copied
 * (`Ctrl+C`)
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Intent {
    Idle,
    Selected,
    At(usize),
    Offer,
    Panel,
    Paste,
    Copy,
}

// Keep the last highlight outside Search so drawing never triggers a service update.
static DISPLAYED: Mutex<Option<Highlight>> = Mutex::new(None);

enum Highlight {
    List(ListHighlight),
    Panel {
        visit: u64,
        query: String,
        generation: u64,
        offers: Vec<Option<Act>>,
    },
}

struct ListHighlight {
    visit: u64,
    query: String,
    action: Action,
    numbered: Vec<Action>,
}

impl Highlight {
    fn shown(search: &Search, found: &Found) -> Option<Self> {
        if let Some(panel) = &search.panel {
            return Some(Self::Panel {
                visit: search.visit,
                query: search.query.clone(),
                generation: search.panel_generation,
                offers: panel.offers.iter().map(|offer| offer.act.clone()).collect(),
            });
        }
        let row = found.get(search.selected)?;
        Some(Self::List(ListHighlight {
            visit: search.visit,
            query: search.query.clone(),
            action: row.action.clone(),
            numbered: found
                .answers
                .iter()
                .take(9)
                .map(|row| row.action.clone())
                .collect(),
        }))
    }
}

impl Service for Search {
    fn new() -> Self {
        Search::default()
    }

    fn listen() {}
}

impl Visited for Search {
    fn visit(&self) -> u64 {
        self.visit
    }

    fn begin(visit: u64) -> Self {
        Search {
            visit,
            ..Search::default()
        }
    }
}

impl Search {
    fn selection(&self) -> Option<std::ops::Range<usize>> {
        let anchor = self.anchor?;
        (anchor != self.caret).then_some(anchor.min(self.caret)..anchor.max(self.caret))
    }

    fn delete_selection(&mut self) -> bool {
        let selection = self.selection();
        self.anchor = None;
        let Some(range) = selection else { return false };
        self.caret = range.start;
        self.query.drain(range);
        true
    }

    fn drag_query(&mut self, at: usize, scroll: f32) {
        if !self.dragging {
            self.anchor = Some(at);
            self.dragging = true;
        }
        self.caret = at;
        self.query_scroll = scroll;
    }

    // what its row says when pressing `action` failed, none when it did not
    fn failed(&self, action: &Action) -> Option<String> {
        let Pressing::Failed(failed, why) = &self.pressing else {
            return None;
        };

        if failed != action {
            return None;
        }

        match action {
            Action::Copy(_) => Some(String::from("Not copied")),
            Action::Restore(_) => Some(String::from("Not restored")),
            Action::Browse(_) | Action::File(_) => Some(format!("Not opened: {why}")),
            Action::Quicklink(_) => Some(format!("Not run: {why}")),
            Action::Open(_) => Some(format!("Not opened: {why}")),
            // `dispatch` worded it, as it knows whether the verb may have run
            Action::Run(_) => Some(why.clone()),
            Action::Launch(..) | Action::Perform(..) => Some(format!("Not launched: {why}")),
            Action::Focus(_) | Action::Choose(_) => None,
        }
    }

    // starts one press for this visit unless another press is still in flight
    fn press_waiting(&mut self, visit: u64, action: Action) -> bool {
        if self.visit != visit || matches!(self.pressing, Pressing::Waiting(_)) {
            return false;
        }

        self.pressing = Pressing::Waiting(action);
        true
    }

    // `Failed` is shown by the selected result until the next key
    fn press_failed(&mut self, visit: u64, action: Action, why: String) {
        if self.visit == visit
            && matches!(&self.pressing, Pressing::Waiting(waiting) if *waiting == action)
        {
            self.pressing = Pressing::Failed(action, why);
        }
    }

    // an `action` that opens another Surface was refused, for `why`; nothing once the visit is over
    fn open_refused(&mut self, visit: u64, action: Action, why: &str) {
        if self.visit == visit {
            self.pressing = Pressing::Failed(action, String::from(why));
        }
    }

    /*
     * the search after a key and what it asks for, none when the key is not for the Launcher;
     * `layout` is what the query finds before the key
     */
    fn step(mut self, key: Key, layout: &Layout) -> Option<(Search, Intent)> {
        // the panel takes the keys it can act on, and Escape and Ctrl+K close it; a key it has no
        // use for closes it unacted, so the list is never typed under a panel no key opened for
        if self.panel.is_some() {
            return self.stepped_panel(key);
        }

        let last = layout.answers.len().saturating_sub(1);

        match key {
            Key::Character(letter) => self
                .pasted(&letter.to_string())
                .map(|next| (next, Intent::Idle)),
            Key::Space => self.pasted(" ").map(|next| (next, Intent::Idle)),
            Key::Shortcut('k') => self.opened(layout),

            // the clipboard's text comes later, on the event loop, and goes in at the caret
            Key::Shortcut('v') => Some((self, Intent::Paste)),

            Key::Shortcut('c') => self.selection().is_some().then_some((self, Intent::Copy)),

            /*
             * the nth answer, which nothing presses on a list shorter than n; any other letter
             * with ctrl is no key of the Launcher's
             */
            Key::Shortcut(letter) => {
                let at = letter
                    .to_digit(10)
                    .filter(|&digit| digit >= 1)
                    .map(|digit| digit as usize - 1)
                    .filter(|&at| at < layout.answers.len())?;

                self.selected = at;
                Some((self, Intent::At(at)))
            }
            Key::Backspace => {
                if self.delete_selection() {
                    self.selected = 0;
                    self.offset = 0.0;
                } else if self.caret > 0 {
                    let prev = self.query[..self.caret]
                        .char_indices()
                        .last()
                        .map(|(idx, _)| idx)
                        .unwrap_or(0);
                    self.query.drain(prev..self.caret);
                    self.caret = prev;
                    self.selected = 0;
                    self.offset = 0.0;
                }
                Some((self, Intent::Idle))
            }
            Key::Delete => {
                if self.delete_selection() {
                    self.selected = 0;
                    self.offset = 0.0;
                } else if self.caret < self.query.len() {
                    let len = self.query[self.caret..]
                        .chars()
                        .next()
                        .map(|c| c.len_utf8())
                        .unwrap_or(0);
                    self.query.drain(self.caret..self.caret + len);
                    self.selected = 0;
                    self.offset = 0.0;
                }
                Some((self, Intent::Idle))
            }
            Key::Left => {
                if let Some(range) = self.selection() {
                    self.anchor = None;
                    self.caret = range.start;
                } else if self.caret > 0 {
                    let prev = self.query[..self.caret]
                        .char_indices()
                        .last()
                        .map(|(idx, _)| idx)
                        .unwrap_or(0);
                    self.caret = prev;
                }
                Some((self, Intent::Idle))
            }
            Key::Right => {
                if let Some(range) = self.selection() {
                    self.anchor = None;
                    self.caret = range.end;
                } else if self.caret < self.query.len() {
                    let next = self.query[self.caret..]
                        .chars()
                        .next()
                        .map(|c| self.caret + c.len_utf8())
                        .unwrap_or(self.query.len());
                    self.caret = next;
                }
                Some((self, Intent::Idle))
            }
            Key::Home => {
                self.anchor = None;
                self.caret = 0;
                Some((self, Intent::Idle))
            }
            Key::End => {
                self.anchor = None;
                self.caret = self.query.len();
                Some((self, Intent::Idle))
            }
            Key::SelectAll => {
                if !self.query.is_empty() {
                    self.anchor = Some(0);
                    self.caret = self.query.len();
                }
                Some((self, Intent::Idle))
            }
            Key::Enter => Some((
                self,
                if layout.answers.is_empty() {
                    Intent::Idle
                } else {
                    Intent::Selected
                },
            )),
            Key::Up | Key::BackTab => {
                self.anchor = None;
                self.selected = self.selected.saturating_sub(1);
                self.offset = layout.reveal(self.offset, self.selected);
                Some((self, Intent::Idle))
            }
            Key::Down | Key::Tab => {
                self.anchor = None;
                self.selected = (self.selected + 1).min(last);
                self.offset = layout.reveal(self.offset, self.selected);
                Some((self, Intent::Idle))
            }
            _ => None,
        }
    }

    // `Ctrl+K`: the actions of the selected answer, or the list once they are open
    fn opened(mut self, layout: &Layout) -> Option<(Search, Intent)> {
        if layout.answers.is_empty() {
            return Some((self, Intent::Idle));
        }

        self.chosen = 0;
        self.panel_offset = 0.0;

        Some((self, Intent::Panel))
    }

    /*
     * arrows move the action ring; Enter, Space and clicks activate. Escape, `Ctrl+K` or an
     * unhandled key closes the panel. `Ctrl+V` pastes; `Ctrl+C` closes the panel and copies a fully
     * selected query.
     */
    fn stepped_panel(mut self, key: Key) -> Option<(Search, Intent)> {
        let last = self
            .panel
            .as_ref()
            .map_or(0, |panel| panel.offers.len().saturating_sub(1));

        match key {
            Key::Escape | Key::Shortcut('k') => {
                self.closed();
                Some((self, Intent::Idle))
            }
            Key::Shortcut('v') => {
                self.closed();
                Some((self, Intent::Paste))
            }
            Key::Shortcut('c') => {
                let copy = self.selection().is_some();

                self.closed();

                copy.then_some((self, Intent::Copy))
            }
            Key::Enter | Key::Space => Some((self, Intent::Offer)),
            Key::Up | Key::BackTab => {
                self.chosen = self.chosen.saturating_sub(1);
                self.panel_offset = self.reveal_offer(self.chosen);
                Some((self, Intent::Idle))
            }
            Key::Down | Key::Tab => {
                self.chosen = (self.chosen + 1).min(last);
                self.panel_offset = self.reveal_offer(self.chosen);
                Some((self, Intent::Idle))
            }
            Key::Shortcut(letter) => {
                let at = letter
                    .to_digit(10)
                    .filter(|&digit| digit >= 1)
                    .map(|digit| digit as usize - 1)
                    .filter(|&at| at <= last)?;

                self.chosen = at;
                self.panel_offset = self.reveal_offer(at);
                Some((self, Intent::Offer))
            }
            // a key the panel has no use for closes it, unacted, and the list takes nothing
            _ => {
                self.closed();
                Some((self, Intent::Idle))
            }
        }
    }

    // `Ctrl+V`: `text` goes in where the caret is, over the selection in the query
    fn pasted(mut self, text: &str) -> Option<Search> {
        let line = single_line(text);

        if line.is_empty() {
            return None;
        }

        self.delete_selection();

        self.selected_action = None;
        self.query.insert_str(self.caret, &line);
        self.caret += line.len();
        self.selected = 0;
        self.offset = 0.0;

        Some(self)
    }

    fn open_panel(&mut self, panel: Panel) {
        self.panel_generation = self.panel_generation.wrapping_add(1);
        self.panel = Some(panel);
        self.chosen = 0;
        self.panel_offset = 0.0;
    }

    // the actions closed, the selection where it was
    fn closed(&mut self) {
        self.panel = None;
        self.chosen = 0;
        self.panel_offset = 0.0;
    }

    // the rows of the actions as tall as they ask, before the room caps them
    fn offers(&self) -> f32 {
        let rows = self.panel.as_ref().map_or(0, |panel| panel.offers.len());

        (rows as f32 * (OFFER + ROW_GAP) - ROW_GAP).max(0.0)
    }

    // the room the rows scroll in: snapped to whole offer rows within what the note leaves
    fn panel_room(&self) -> f32 {
        snapped_room((available_room() - self.note_room()).max(OFFER), OFFER)
    }

    // what a note under the rows takes, none while there is nothing to say
    fn note_room(&self) -> f32 {
        match self.note.is_some() {
            true => NOTE + ROW_GAP,
            false => 0.0,
        }
    }

    // how far the rows can scroll: none while they fit
    fn panel_most(&self) -> f32 {
        (self.offers() - self.panel_room()).max(0.0)
    }

    // the rows as tall as they show, scrolling once they reach past the room
    fn panel_listed(&self) -> f32 {
        self.offers().min(self.panel_room())
    }

    // the least scroll from the one now that shows the row at `at` whole
    fn reveal_offer(&self, at: usize) -> f32 {
        let top = at as f32 * (OFFER + ROW_GAP);

        self.panel_offset
            .min(top)
            .max(top + OFFER - self.panel_room())
            .clamp(0.0, self.panel_most())
    }

    // the rows scrolled by the wheel, the ring left where it is
    fn scrolled_offers(mut self, lines: f32) -> Search {
        self.panel_offset = (self.panel_offset + lines * WHEEL).clamp(0.0, self.panel_most());

        self
    }

    // scrolled by the wheel, the selection kept on a row that shows whole
    fn wheel(mut self, lines: f32, layout: &Layout) -> Search {
        let most = layout.most();

        self.offset = (self.offset.clamp(0.0, most) + lines * WHEEL).clamp(0.0, most);

        let (first, last) = layout.whole(self.offset);
        self.selected = self.selected.clamp(first, last);

        self
    }

    fn displayed_offer(
        &self,
        displayed: Option<&Highlight>,
        generation: u64,
        index: usize,
    ) -> Option<&Act> {
        let Highlight::Panel {
            visit,
            query,
            generation: shown,
            offers,
        } = displayed?
        else {
            return None;
        };
        if *visit != self.visit
            || *query != self.query
            || *shown != generation
            || generation != self.panel_generation
        {
            return None;
        }
        let act = self.panel.as_ref()?.offers.get(index)?.act.as_ref()?;
        (offers.get(index)?.as_ref()? == act).then_some(act)
    }

    fn guarded_intent(
        &self,
        intent: Intent,
        found: &Found,
        displayed: Option<&Highlight>,
    ) -> Intent {
        if intent == Intent::Offer {
            return if self
                .displayed_offer(displayed, self.panel_generation, self.chosen)
                .is_some()
            {
                intent
            } else {
                Intent::Idle
            };
        }
        let shown = match displayed {
            Some(Highlight::List(row)) if row.visit == self.visit && row.query == self.query => {
                Some(row)
            }
            _ => None,
        };
        let expected = match intent {
            Intent::At(at) => shown.and_then(|shown| shown.numbered.get(at)),
            Intent::Selected | Intent::Panel => self
                .selected_action
                .as_ref()
                .or_else(|| shown.map(|shown| &shown.action)),
            _ => return intent,
        };
        if found
            .get(self.selected)
            .is_some_and(|row| Some(&row.action) == expected)
        {
            intent
        } else {
            Intent::Idle
        }
    }

    fn follow_selection(mut self, found: &Found, layout: &Layout) -> Self {
        if let Some(action) = &self.selected_action
            && !found
                .get(self.selected)
                .is_some_and(|row| row.action == *action)
            && let Some(at) = found.answers.iter().position(|row| row.action == *action)
        {
            self.selected = at;
            self.offset = layout.reveal(self.offset, at);
        }
        self.bounded(layout)
    }

    // what the view draws; a query no longer finding as many leaves the selection on the last one
    fn bounded(mut self, layout: &Layout) -> Search {
        self.selected = self.selected.min(layout.answers.len().saturating_sub(1));
        self.offset = self.offset.clamp(0.0, layout.most());
        self.caret = self.caret.min(self.query.len());
        while !self.query.is_char_boundary(self.caret) {
            self.caret = self.caret.saturating_sub(1);
        }
        if self
            .anchor
            .is_some_and(|at| !self.query.is_char_boundary(at))
        {
            self.anchor = None;
        }

        // the panel follows the answers: a query that finds nothing leaves no answer to act on
        if let Some(panel) = &self.panel {
            let rows = panel.offers.len().saturating_sub(1);

            self.chosen = self.chosen.min(rows);

            if layout.answers.is_empty() {
                self.panel = None;
            }
        }

        self.panel_offset = self.panel_offset.clamp(0.0, self.panel_most());

        self
    }
}

/*
 * the list as the search scrolls it: a row for each answer and, with nothing typed, a heading
 * before each section's first. A heading has its own height, so the rows below keep their place
 * whatever a section holds
 */
#[derive(Debug, Default, Clone, PartialEq)]
struct Layout {
    // each row top down, with its top and height
    rows: Vec<(Line, f32, f32)>,

    // the top of each answer's row
    answers: Vec<f32>,

    // the list's height, headings and gaps included
    content: f32,
}

// a row of the list: a section's heading, or the answer at that place
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Heading(&'static str),
    Answer(usize),
}

// a heading over a run of answers, and the answer it starts at
#[derive(Debug, Clone, PartialEq, Eq)]
struct Section {
    title: &'static str,
    at: usize,
}

impl Layout {
    // the answers alone, as a ranked query finds them
    #[cfg(test)]
    fn plain(count: usize) -> Layout {
        Layout::of(&[], count)
    }

    fn of(sections: &[Section], count: usize) -> Layout {
        let mut rows = Vec::with_capacity(count + sections.len());
        let mut answers = Vec::with_capacity(count);
        let mut top = 0.0;
        let mut next = sections.iter().peekable();

        for at in 0..count {
            // a section with nothing to list shows no heading
            while let Some(section) = next.peek()
                && section.at <= at
            {
                rows.push((Line::Heading(section.title), top, HEADER));
                top += HEADER + ROW_GAP;
                next.next();
            }

            answers.push(top);
            rows.push((Line::Answer(at), top, ROW));
            top += ROW + ROW_GAP;
        }

        Layout {
            rows,
            answers,
            content: (top - ROW_GAP).max(0.0),
        }
    }

    // how far the list can scroll: none while it fits
    fn most(&self) -> f32 {
        (self.content - room()).max(0.0)
    }

    // the list as tall as its rows, scrolling once they reach past the room
    fn listed(&self) -> f32 {
        self.content.min(room())
    }

    // the least scroll from `offset` that shows the answer at `at` whole
    fn reveal(&self, offset: f32, at: usize) -> f32 {
        let Some(&top) = self.answers.get(at) else {
            return offset.clamp(0.0, self.most());
        };

        offset
            .min(top)
            .max(top + ROW - room())
            .clamp(0.0, self.most())
    }

    // the first and last answers that show whole at `offset`, the nearest when none does
    fn whole(&self, offset: f32) -> (usize, usize) {
        let end = offset + room();
        let start = self.answers.partition_point(|&top| top < offset - 0.5);
        let mut first = None;
        let mut last = 0;

        for (at, &top) in self.answers[start..].iter().enumerate() {
            if top + ROW > end + 0.5 {
                break;
            }
            let index = start + at;
            first.get_or_insert(index);
            last = index;
        }

        first.map_or_else(
            || {
                let nearest = self
                    .answers
                    .partition_point(|&top| top + ROW <= offset)
                    .min(self.answers.len().saturating_sub(1));

                (nearest, nearest)
            },
            |first| (first, last),
        )
    }
}

// how tall a list `list` pixels high asks the body to be, or a state for none; the island caps it
fn asks(list: f32) -> f32 {
    let list = if list <= 0.0 { STATE } else { list };

    2.0 * INSET + HEADER_CHROME + list
}

/*
 * tells the island how tall the Launcher asks to be: a new visit lists the sections, the one open
 * what its query found. After each change of the apps or the search, never from a view
 */
pub fn fit() {
    let _ordered = super::fitting();
    let (visit, rec) = {
        let island = IslandService::read();

        (island.visit(), recorded(&island))
    };

    let (fresh, open) = {
        let apps = Apps::read();
        let search = Search::read().of(visit);
        let query = search.query.clone();

        // a new visit starts with nothing typed, so it lists the sections
        let read = apps.found();

        let fresh = asks(
            found_with_layout(visit, apps.list(), "", rec, read)
                .1
                .listed(),
        );

        // the actions stand in the list's place, as tall as their rows and the note under them
        let open = match search.panel.is_some() {
            true => {
                let (_, layout) = found_with_layout(visit, apps.list(), &query, rec, read);
                let search = search.bounded(&layout);

                asks(search.panel_listed() + search.note_room())
            }
            false if query.trim().is_empty() => fresh,
            false => asks(
                found_with_layout(visit, apps.list(), &query, rec, read)
                    .1
                    .listed(),
            ),
        };

        (fresh, open)
    };

    super::ask(Surface::Launcher, fresh, Some((visit, open)));
}

fn follow_files() {
    if !modules::on("files-surface") {
        return;
    }
    let visit = {
        let island = IslandService::read();
        island.open_launcher_on().map(|_| island.visit())
    };
    if let Some(visit) = visit
        && choose::of(visit).is_none()
    {
        sources::shelf::opened(visit);
        local::opened(visit);
    }
}

fn local_changed() {
    forget();
    if IslandService::read().open_launcher_on().is_some() {
        fit();
    }
}

// at start: the body follows the apps and the search from now on
pub fn start() {
    service::watch::<config::Reloads>(follow_style);
    follow_style();
    service::watch::<Connectivity>(follow_radios);
    service::watch::<Adapter>(follow_radios);
    follow_radios();
    service::watch::<Radios>(fit);
    service::watch::<Apps>(fit);
    service::watch::<Search>(fit);
    service::watch::<Choosing>(fit);
    service::watch::<windows::Held>(fit);

    // and the ranking follows them, ranking again when any is written
    service::watch::<Radios>(forget);
    service::watch::<Apps>(forget);
    service::watch::<windows::Held>(forget);
    service::watch::<clipboard::Clipboard>(local_changed);
    service::watch::<sources::shelf::Shelf>(local_changed);
    service::watch::<local::LocalFiles>(local_changed);
    service::watch::<IslandService>(follow_files);
    service::watch::<config::Reloads>(forget);
    service::watch::<IslandService>(choose::follow);
    service::watch::<IslandService>(ready::follow);
    fit();
}

/*
 * `launcher.style`, pushed in: `island/` never reads the config, so the place the Launcher opens is
 * a field of its own Service, set here at start and on each reload. A change while the Launcher is
 * open closes it where it is rather than moving it: the place it opens is not the place it stands
 */
fn follow_style() {
    let style = config::get().launcher_style;

    // the open Launcher, read under the same write that sets the style, so no opening lands between
    let open = {
        let mut island = IslandService::write();

        if island.launcher_style() == style {
            island.quiet();

            return;
        }

        island.set_launcher_style(style);

        island.open_launcher_on()
    };

    if let Some(monitor) = open {
        view::collapse(&monitor);
    }
}

// whether `key` hands the Launcher off to a prefix's Surface: only the key that typed
// the character does, only while the Surface's Module is on, and never in a dmenu's visit, whose
// stdin lines are the only provider
fn hands_off(visit: u64, key: Key, query: &str, offered: &Destinations) -> Option<Destination> {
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
 * whether the machine has each radio, as far as Wi-Fi and Bluetooth are on. A Service of its own,
 * so the Launcher draws again when a radio comes or goes and not on each state it takes
 */
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Radios {
    wifi: bool,
    bluetooth: bool,
}

impl Service for Radios {
    fn new() -> Self {
        Radios::default()
    }

    fn listen() {}
}

// a radio is read only with its Module on
fn follow_radios() {
    let radios = Radios {
        wifi: modules::on("network") && Connectivity::read().wifi != Radio::Missing,
        bluetooth: modules::on("bluetooth") && Adapter::read().radio != Radio::Missing,
    };

    let mut write = Radios::write();

    if *write == radios {
        write.quiet();
    } else {
        *write = radios;
    }
}

// where Kanade goes that exists now: its Module is on and, for a radio, the machine has one
fn destinations() -> Destinations {
    let controls = modules::on("controls");
    let radios = Radios::read();

    Destinations {
        wifi: controls && radios.wifi,
        bluetooth: controls && radios.bluetooth,
        notifications: modules::on("notification-surface"),
        controls,
        weather: modules::on("weather-surface"),
        tray: modules::on("tray"),
        session: modules::on("session"),
        timer: modules::on("timer-surface"),
        capture: modules::on("capture-surface"),
        clipboard: modules::on("clipboard-surface"),
        calendar: modules::on("calendar-surface"),
        wallpapers: modules::on("wallpaper-surface"),
        keys: modules::on("keys-surface"),
        window: modules::on("window-surface"),
        strip: modules::on("strip-surface"),
        emoji: modules::on("emoji-surface"),
        screen_time: modules::on("screen-time"),
        files: modules::on("files-surface"),
        settings: modules::on("settings"),
    }
}

// the verbs that exist now: their Module is on and, for a radio, the machine has one
fn commands(offered: bool, recording: Rec) -> Commands {
    if !offered {
        return Commands::default();
    }

    let radios = Radios::read();

    Commands {
        caffeine: modules::on("caffeine"),
        night_light: modules::on("night-light"),
        focus: modules::on("focus"),
        notifications: modules::on("notifications"),
        wifi: radios.wifi,
        bluetooth: radios.bluetooth,
        power: modules::on("power"),
        capture: modules::on("capture"),
        session: modules::on("session"),
        lock: modules::on("lock"),
        wallpaper: modules::on("wallpaper"),
        dictation: modules::on("dictation"),
        media: modules::on("media"),
        timer: modules::on("timer"),
        clipboard: modules::on("clipboard"),
        weather: modules::on("weather"),
        audio: modules::on("audio"),
        brightness: modules::on("brightness"),
        recording,
    }
}

// how the recording stands, from the island the caller already holds: a view never reads it again
pub fn recorded(island: &IslandService) -> Rec {
    let standing = recording::standing(island);

    match (standing.path, standing.paused) {
        (None, _) => Rec::Idle,
        (Some(_), true) => Rec::Paused,
        (Some(_), false) => Rec::Running {
            pausable: standing.pausable,
        },
    }
}

// the view's own read of the visit and the recording, so this never reads IslandService again
pub fn surface(monitor: &str, visit: u64, recording: Rec) -> Rectangle {
    let roles = theme::island();
    let apps = Apps::read();
    let search = Search::read().of(visit);
    let (found, layout) =
        found_with_layout(visit, apps.list(), &search.query, recording, apps.found());
    let search = search.follow_selection(&found, &layout);
    let choosing = choose::of(visit);

    let query = search.query.trim();
    let commands_mode = query.starts_with('?');

    let list: Box<dyn Widget> = if let Some(panel) = &search.panel {
        Box::new(panel_view(monitor, &search, panel, &roles))
    } else if !found.is_empty() {
        Box::new(list(monitor, &found, &layout, &search, &roles))
    } else if choosing.is_some() {
        Box::new(state(
            "No matching choices",
            &format!("Nothing found for \u{201c}{query}\u{201d}"),
            &roles,
        ))
    } else if let Some(scope) = local::Scope::parse(query) {
        Box::new(state(scope.empty(), "", &roles))
    } else if commands_mode && !config::get().launcher_commands {
        Box::new(state("Commands disabled", "", &roles))
    } else if !apps.found() && !commands_mode {
        // read once the Module starts, so only a Launcher opened at once waits
        Box::new(state("Finding apps", "", &roles))
    } else if let Some((title, detail)) = web::refused(query, web::openable) {
        // nothing answers it and the browser cannot be opened, so the row says why rather than
        // offering a search that would do nothing
        Box::new(state(title, &detail, &roles))
    } else {
        Box::new(state(
            if commands_mode {
                "No matching commands"
            } else {
                "No matching results"
            },
            &format!("Nothing found for \u{201c}{query}\u{201d}"),
            &roles,
        ))
    };

    *DISPLAYED.locked() = Highlight::shown(&search, &found);
    let hint = if search.panel.is_some() {
        Some("Esc")
    } else if !found.is_empty() {
        Some("^K")
    } else {
        None
    };

    let divider = Rectangle::new()
        .width(width())
        .height(DIVIDER)
        .fill(theme::faded(roles.outline, 0.30));

    let shape = view::largest();

    Rectangle::new()
        .width(shape.width)
        .height(shape.height)
        .padding(INSET)
        .align_child(Start, Start)
        .child(
            Column::new(vec![
                Box::new(view::rise(
                    0,
                    field(
                        monitor,
                        &search,
                        choosing
                            .as_ref()
                            .map(|(prompt, _)| prompt.as_deref().unwrap_or("Search choices")),
                        hint,
                        &roles,
                    ),
                )) as Box<dyn Widget>,
                Box::new(divider),
                Box::new(view::rise(1, list)),
            ])
            .width(width())
            .gap(GAP),
        )
}

/*
 * macOS Spotlight search header: crisp magnifying icon, prominent query text with accent caret,
 * and a quiet right-aligned shortcut keycap (`^K` / `Esc`)
 */
fn field(
    monitor: &str,
    search: &Search,
    choice_prompt: Option<&str>,
    hint: Option<&'static str>,
    roles: &ThemeRoles,
) -> Rectangle {
    let query = search.query.as_str();
    let visit = search.visit;
    let monitor = monitor.to_owned();
    let right_reserve = if hint.is_some() { HINT_SPACE } else { 0.0 };
    let room = (width() - 2.0 * FIELD_INSET - TARGET - ICON_GAP - CARET - right_reserve).max(40.0);

    let line = TextLine::weighted(query, QUERY, theme::text::MEDIUM);
    let caret = line.caret(search.caret);
    let scroll = search
        .query_scroll
        .clamp((caret - room).max(0.0), caret)
        .min((line.width() - room).max(0.0));
    let caret_widget = Rectangle::new()
        .width(CARET)
        .height(QUERY + 4.0)
        .radius(radius::HAIRLINE)
        .fill(roles.primary);

    let palette = choice_prompt.is_none().then(palette_hint);
    // A dmenu prompt comes from the client and must stay out of the public label.
    let label = palette.as_deref().unwrap_or("Search choices");
    let placeholder = choice_prompt.unwrap_or(label);
    let typed: Box<dyn Widget> = if query.is_empty() {
        Box::new(
            Row::new(children![
                caret_widget,
                // a dmenu's prompt may be wider than the field
                Rectangle::new()
                    .width(room)
                    .height(QUERY + 4.0)
                    .align_child(Start, Center)
                    .child(
                        Text::new(placeholder)
                            .size(QUERY)
                            .color(theme::faded(roles.on_surface_variant, 0.85))
                            .weight(theme::text::MEDIUM)
                            .elide(),
                    ),
            ])
            .align(Center),
        )
    } else {
        let height = QUERY + 4.0;
        let mut layers: Vec<Box<dyn Widget>> = Vec::new();
        if let Some(range) = search.selection() {
            for (left, right) in line.selection(range.start, range.end) {
                layers.push(Box::new(
                    Rectangle::new()
                        .width(right - left)
                        .height(height)
                        .translate(left - scroll, 0.0)
                        .fill(theme::faded(roles.primary, 0.30)),
                ));
            }
        }
        layers.push(Box::new(
            Rectangle::new()
                .width(line.width())
                .height(height)
                .translate(-scroll, 0.0)
                .align_child(Start, Center)
                .child(
                    Text::new(query)
                        .size(QUERY)
                        .color(roles.on_surface)
                        .weight(theme::text::MEDIUM),
                ),
        ));
        layers.push(Box::new(caret_widget.translate(caret - scroll, 0.0)));
        Box::new(
            Rectangle::new()
                .width(room + CARET)
                .height(height)
                .clip()
                .child(Stack::new(layers).width(room + CARET).height(height)),
        )
    };

    let lead = Row::new(vec![
        Box::new(
            Rectangle::new()
                .width(TARGET)
                .height(TARGET)
                .align_child(Center, Center)
                .child(Icon::Search.on(20.0, theme::faded(roles.on_surface_variant, 0.9))),
        ) as Box<dyn Widget>,
        typed,
    ])
    .gap(ICON_GAP)
    .align(Center);

    let mut bar_items: Vec<Box<dyn Widget>> = Vec::with_capacity(2);
    bar_items.push(Box::new(lead));
    if let Some(label) = hint {
        bar_items.push(Box::new(keycap(label, roles, false)));
    }

    Rectangle::new()
        .width(width())
        .height(FIELD)
        .padding(Padding {
            top: 0.0,
            right: FIELD_INSET,
            bottom: 0.0,
            left: FIELD_INSET,
        })
        .align_child(Start, Center)
        .semantics(|| {
            Semantics::new(Role::TextInput, "search")
                .label(label)
                .text(query)
                .focused(true)
        })
        .cursor(Cursor::Text)
        .on_drag(move |point| {
            if !showing(&monitor, visit) {
                return;
            }
            let mut search = Search::read().of(visit);
            let at = line.hit(point.x - QUERY_START + scroll);
            if search.query.is_char_boundary(at) {
                search.drag_query(at, scroll);
                store(search);
                IslandService::write().attend(&monitor, Instant::now());
            }
        })
        .on_drag_end(move |_| {
            let mut search = Search::read().clone();
            if search.visit == visit && search.dragging {
                search.dragging = false;
                if search.anchor == Some(search.caret) {
                    search.anchor = None;
                }
                store(search);
            }
        })
        .child(
            Row::new(bar_items)
                .width(Parent)
                .justify(SpaceBetween)
                .align(Center),
        )
}

fn palette_hint() -> String {
    let mut hint = String::from("apps: · = math");
    if modules::on("files-surface") {
        hint.push_str(" · files:");
    }
    if modules::on("settings") {
        hint.push_str(" · settings:");
    }
    if config::get().launcher_commands {
        hint.push_str(" · ? actions");
    }
    if modules::on("clipboard-surface") {
        hint.push_str(" · clip: history");
    }
    hint
}

// quiet macOS-style keyboard shortcut keycap pill (`↵`, `^K`, `Esc`, `^1`..`^9`)
fn keycap(label: &str, roles: &ThemeRoles, highlighted: bool) -> Rectangle {
    let (bg, fg) = if highlighted {
        (theme::faded(roles.on_surface, 0.14), roles.on_surface)
    } else {
        (
            theme::faded(roles.surface_container, 0.85),
            theme::faded(roles.on_surface_variant, 0.78),
        )
    };

    let width = (label.chars().count() as f32 * theme::text::LABEL_SMALL * 0.68 + 14.0)
        .ceil()
        .max(22.0);
    Rectangle::new()
        .width(width)
        .height(22.0)
        .radius(theme::panel_radius(radius::ART_COMPACT))
        .fill(bg)
        .padding(Padding {
            top: 0.0,
            right: 7.0,
            bottom: 0.0,
            left: 7.0,
        })
        .align_child(Center, Center)
        .child(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .color(fg)
                .weight(theme::text::SEMIBOLD),
        )
}

// what it means, in the middle of where the rows go
fn state(title: &str, detail: &str, roles: &ThemeRoles) -> Rectangle {
    let mut lines = children![
        Icon::Search.on(28.0, theme::faded(roles.on_surface_variant, 0.7)),
        Text::new(title)
            .size(theme::text::BODY)
            .color(roles.on_surface)
            .weight(theme::text::SEMIBOLD),
    ];

    if !detail.is_empty() {
        let text = Text::new(detail)
            .size(theme::text::LABEL_SMALL)
            .color(roles.on_surface_variant)
            .weight(theme::text::MEDIUM);

        // centred while it fits, elided only when a long query does not, since elided text fills
        // its width
        lines.push(Box::new(match text.width() {
            Size::Fixed(natural) if natural <= width() => text,
            _ => text.elide(),
        }));
    }

    Rectangle::new()
        .width(width())
        .height(STATE.min(room()))
        .align_child(Center, Center)
        .child(Column::new(lines).gap(6.0).align(Center))
}

/*
 * the actions of the answer the Launcher selected, in the list's place: a row for each, the accent
 * pill on the one Enter presses, scrolled by the wheel and pressed by a click, and under them why
 * a pin the settings file refused was not kept
 */
fn panel_view(monitor: &str, search: &Search, panel: &Panel, roles: &ThemeRoles) -> Stack {
    let end = search.panel_offset + search.panel_room();
    let step = OFFER + ROW_GAP;
    let first = (search.panel_offset / step).floor().max(0.0) as usize;

    let mut shown: Vec<Box<dyn Widget>> = Vec::with_capacity(8);
    for (offset, offer) in panel.offers.get(first..).unwrap_or(&[]).iter().enumerate() {
        let at = first + offset;
        let top = at as f32 * step;
        if top >= end {
            break;
        }
        if top + OFFER > search.panel_offset {
            let chosen = at == search.chosen;
            shown.push(Box::new(
                offer_row(monitor, search, at, offer, chosen, roles)
                    .translate(0.0, top - search.panel_offset),
            ));
        }
    }

    let viewport = Rectangle::new()
        .width(width())
        .height(search.panel_listed())
        .clip()
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::Menu, "actions"))
        .on_scroll(|Scroll { y, .. }| wheel_panel(y))
        .child(
            Stack::new(shown)
                .width(width())
                .height(search.panel_listed()),
        );

    let mut layers = children![viewport];

    let most = search.panel_most();

    if most > 0.0 {
        let length = (search.panel_room() * search.panel_room() / search.offers()).max(TARGET);
        let at = (search.panel_room() - length) * search.panel_offset / most;

        layers.push(Box::new(
            Rectangle::new()
                .width(3.0)
                .height(length)
                .radius(radius::HAIRLINE)
                .fill(theme::faded(roles.on_surface_variant, 0.35))
                .translate(width() + 7.0, at),
        ));
    }

    if let Some(note) = &search.note {
        layers.push(Box::new(
            Rectangle::new()
                .width(width())
                .height(NOTE)
                .align_child(Start, Center)
                .translate(0.0, search.panel_listed() + ROW_GAP)
                .child(
                    Text::new(note)
                        .size(theme::text::LABEL_SMALL)
                        .color(theme::signals().critical)
                        .weight(theme::text::MEDIUM)
                        .elide(),
                ),
        ));
    }

    Stack::new(layers)
        .width(width())
        .height(search.panel_listed() + search.note_room())
}

/*
 * one row of the actions: its name, what it acts on under it, and a subtle frosted selection pill
 * on the one Enter presses. A row that cannot act is dimmed and takes no press, its second line saying why
 */
fn offer_row(
    monitor: &str,
    search: &Search,
    index: usize,
    offer: &Offer,
    chosen: bool,
    roles: &ThemeRoles,
) -> Rectangle {
    let active_highlight = chosen && offer.act.is_some();

    let mut lines = children![
        Text::new(&offer.label)
            .size(theme::text::BODY)
            .color(roles.on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide()
    ];

    if !offer.detail.is_empty() {
        lines.push(Box::new(
            Text::new(&offer.detail)
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface_variant)
                .weight(theme::text::MEDIUM)
                .elide(),
        ));
    }

    let mut content: Vec<Box<dyn Widget>> = Vec::with_capacity(2);
    content.push(Box::new(Column::new(lines).width(Parent).gap(1.0)));

    if active_highlight {
        content.push(Box::new(keycap("\u{21b5}", roles, true)));
    } else if offer.act.is_some()
        && let Some(shortcut) = actions::shortcut(index)
    {
        content.push(Box::new(keycap(shortcut, roles, false)));
    }

    let row = Rectangle::new()
        .width(width())
        .height(OFFER)
        .radius(theme::panel_radius(radius::ROW))
        .padding(Padding {
            top: 0.0,
            right: ROW_INSET + 2.0,
            bottom: 0.0,
            left: ROW_INSET + ICON_GAP,
        })
        .align_child(Start, Center)
        .child(Row::new(content).width(Parent).gap(ICON_GAP).align(Center));

    let row = if active_highlight {
        row.fill(roles.surface_container_high)
    } else if chosen {
        row.fill(roles.surface_container)
    } else {
        row
    };

    if offer.act.is_none() {
        return row.opacity(theme::DISABLED);
    }

    let monitor = monitor.to_owned();
    let visit = search.visit;
    let generation = search.panel_generation;

    row.identity(("launcher-action", &offer.label))
        .cursor(Cursor::Pointer)
        .semantics(|| {
            Semantics::new(Role::MenuItem, "action")
                .label(offer.label.as_str())
                .selected(chosen)
        })
        .on_click(super::on_left(move || {
            act_on(&monitor, visit, generation, index);
        }))
}

/*
 * the rows scrolled `offset` down, clipped to the list; a thumb in the inset says where while they
 * do not all fit. Binary-searches the sorted layout so only visible rows are visited per frame.
 */
fn list(
    monitor: &str,
    found: &Found,
    layout: &Layout,
    search: &Search,
    roles: &ThemeRoles,
) -> Stack {
    let view_room = room();
    let most = layout.most();
    let visual = super::smooth_scroll::visual(
        "launcher::list",
        search.offset,
        most,
        kanade_runtime::clock::now(),
    );
    let end = visual + view_room;
    let first = layout
        .rows
        .partition_point(|(_, top, height)| top + height <= visual);

    let shown: Vec<Box<dyn Widget>> = layout.rows[first..]
        .iter()
        .take_while(|(_, top, _)| *top < end)
        .map(|(line, top, height)| {
            let at = top - visual;
            let shown = super::edge_fade(*top, *height, visual, view_room);

            match line {
                Line::Heading(title) => {
                    Box::new(heading(title, roles).opacity(shown).translate(0.0, at))
                        as Box<dyn Widget>
                }
                Line::Answer(index) => {
                    let answer = &found.answers[*index];
                    let selected = *index == search.selected;
                    let failed = search.failed(&answer.action);

                    Box::new(
                        row(
                            monitor,
                            search.visit,
                            &search.query,
                            answer,
                            selected,
                            failed.as_deref(),
                            roles,
                        )
                        .opacity(shown)
                        .translate(0.0, at),
                    ) as Box<dyn Widget>
                }
            }
        })
        .collect();

    let viewport = Rectangle::new()
        .width(width())
        .height(layout.listed())
        .clip()
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::List, "results"))
        .on_scroll(|Scroll { y, .. }| wheel(y))
        .child(Stack::new(shown).width(width()).height(layout.listed()));

    let mut layers = children![viewport];

    if most > 0.0 {
        let length = (view_room * view_room / layout.content).max(TARGET);
        let at = (view_room - length) * visual / most;

        layers.push(Box::new(
            Rectangle::new()
                .width(3.0)
                .height(length)
                .radius(radius::HAIRLINE)
                .fill(theme::faded(roles.on_surface_variant, 0.35))
                .translate(width() + 7.0, at),
        ));
    }

    Stack::new(layers).width(width()).height(layout.listed())
}

// subtle uppercase macOS Spotlight section header, zero-allocation for known section names
fn heading(title: &str, roles: &ThemeRoles) -> Rectangle {
    let label = match title {
        "Recents" => "RECENTS",
        "Quicklinks" => "QUICKLINKS",
        "Commands" => "COMMANDS",
        "Windows" => "WINDOWS",
        "Apps" => "APPS",
        other => other,
    };

    Rectangle::new()
        .width(width())
        .height(HEADER)
        .padding(Padding {
            top: 0.0,
            right: ROW_INSET,
            bottom: 2.0,
            left: ROW_INSET,
        })
        .align_child(Start, End)
        .child(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .color(theme::faded(roles.on_surface_variant, 0.78))
                .weight(theme::text::SEMIBOLD),
        )
}

/*
 * the answer's mark, title and subtitle (or failure notice); the selected row wears a subtle
 * frosted selection pill with crisp foreground contrast and a quiet return (`↵`) keycap hint
 */
fn row(
    monitor: &str,
    visit: u64,
    query: &str,
    answer: &Answer,
    selected: bool,
    failed: Option<&str>,
    roles: &ThemeRoles,
) -> Rectangle {
    let detail_color = if failed.is_some() {
        theme::signals().critical
    } else if selected {
        theme::faded(roles.on_surface, 0.78)
    } else {
        roles.on_surface_variant
    };

    let mut lines = children![title(answer, selected, roles)];

    let detail = failed.unwrap_or(&answer.detail);

    if !detail.is_empty() {
        lines.push(Box::new(
            Text::new(detail)
                .size(theme::text::LABEL_SMALL)
                .color(detail_color)
                .weight(theme::text::MEDIUM)
                .elide(),
        ));
    }

    let mut row_items: Vec<Box<dyn Widget>> = Vec::with_capacity(if selected { 3 } else { 2 });
    row_items.push(mark(&answer.mark, selected, roles));
    row_items.push(Box::new(Column::new(lines).width(Parent).gap(1.0)));
    if selected {
        let label = if answer.action.needs_review() {
            "Review"
        } else {
            "\u{21b5}"
        };
        row_items.push(Box::new(keycap(label, roles, true)));
    }

    let row = Rectangle::new()
        .width(width())
        .height(ROW)
        .radius(theme::panel_radius(radius::ROW))
        .padding(Padding {
            top: 0.0,
            right: ROW_INSET + 2.0,
            bottom: 0.0,
            left: ROW_INSET,
        })
        .align_child(Start, Center)
        .cursor(Cursor::Pointer)
        .child(
            Row::new(row_items)
                .width(Parent)
                .gap(ICON_GAP)
                .align(Center),
        );

    let row = if selected {
        row.fill(roles.surface_container_high)
    } else {
        row
    };

    let monitor = monitor.to_owned();
    let clicked = answer.clone();
    let query = query.to_owned();

    row.identity(&answer.action)
        .semantics(|| {
            Semantics::new(Role::Item, "result")
                .content(answer.title.as_str())
                .selected(selected)
        })
        .on_click(super::on_left(move || {
            activate(&monitor, visit, &clicked, &query);
        }))
}

/*
 * the answer's title: a value the dot matrix can read out, like a calculator's, as dots, while they
 * fit the room past the mark and the return keycap; else its text, elided. A glyph the matrix has
 * not got keeps the text, so nothing is cut
 */
fn title(answer: &Answer, selected: bool, roles: &ThemeRoles) -> Box<dyn Widget> {
    let hint = if selected { KEYCAP + ICON_GAP } else { 0.0 };
    let room = width() - 2.0 * ROW_INSET - 2.0 - ICON - 2.0 * ICON_GAP - hint;

    if answer.mark == Mark::Dots
        && let Some(dots) =
            theme::dots::text(&answer.title, DOT_PITCH, DOT_RADIUS, roles.on_surface)
        && matches!(dots.width(), Size::Fixed(wide) if wide <= room)
    {
        return Box::new(dots);
    }

    Box::new(
        Text::new(&answer.title)
            .size(theme::text::BODY)
            .color(roles.on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide(),
    )
}

/*
 * an app's icon, a wallpaper, a letter or sign on the quiet tile, or an emoji; nothing while an
 * image decodes, so no row shifts
 */
fn mark(mark: &Mark, selected: bool, roles: &ThemeRoles) -> Box<dyn Widget> {
    // decoded at twice its size, crisp at scale 2
    let pixels = (ICON * 2.0) as u32;

    match mark {
        Mark::Picture(path) => Box::new(
            Rectangle::new()
                .width(ICON)
                .height(ICON)
                .radius(radius::ICON)
                .clip()
                .fill(Image::contain(path).thumbnail(pixels, pixels)),
        ),
        Mark::Tile(sign) => Box::new(view::tile(None, sign, ICON, radius::ICON, roles)),
        // the title carries the dot matrix; its tile keeps the sign it reads out
        Mark::Dots => Box::new(view::tile(None, "=", ICON, radius::ICON, roles)),
        // on the plate a letter gets, so every mark without a picture shares one shape
        Mark::Icon(icon) => {
            let plate = if selected {
                theme::faded(roles.on_surface, 0.12)
            } else {
                roles.surface_container_high
            };

            Box::new(
                Rectangle::new()
                    .width(ICON)
                    .height(ICON)
                    .radius(radius::ICON)
                    .fill(plate)
                    .align_child(Center, Center)
                    .child(icon.on(ICON * 0.6, roles.on_surface)),
            )
        }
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
fn typed(monitor: &str, visit: u64, rec: Rec, key: Key) -> bool {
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
fn showing(monitor: &str, visit: u64) -> bool {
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
fn activate(monitor: &str, visit: u64, answer: &Answer, query: &str) {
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
fn act_on(monitor: &str, visit: u64, generation: u64, index: usize) {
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
fn wheel_panel(lines: f32) {
    let visit = IslandService::read().visit();
    let search = Search::read().of(visit);

    if search.panel.is_none() {
        return;
    }

    store(search.scrolled_offers(lines));
}

// what a row of the actions asked for
fn acted(monitor: &str, visit: u64, act: Act, query: &str) {
    match act {
        Act::Press(action) => {
            // the answer's own press closes the island itself, and a desktop action's does too;
            // only a verb that keeps the island (`Run`) leaves the actions open to be closed here
            close_panel(visit);
            press(monitor, visit, action, query);
        }

        Act::Copy(text) => {
            close_panel(visit);

            if !Search::write().press_waiting(visit, Action::Copy(text.clone())) {
                return;
            }

            let monitor = monitor.to_owned();
            let action = Action::Copy(text.clone());
            let done = move |done| pressed(&monitor, visit, action, done);

            // the action the press was registered with, which is the one `press_failed` matches
            let registered = Action::Copy(text.clone());

            if let Err(why) = copy(text, done) {
                Search::write().press_failed(visit, registered, why);
            }
        }

        Act::Pin { id, pinned } => pinned_to(visit, id, pinned),
    }
}

fn close_panel(visit: u64) {
    let mut search = Search::read().of(visit);

    if search.visit == visit {
        search.closed();
        store(search);
    }
}

/*
 * pins the app with desktop file id `id` to the Dock, or unpins it, through the settings file as the
 * Dock's own menu does; off the view thread, as the write may wait, and the Dock follows the reload.
 * A refusal is said under the answer's actions, which stay open to try another
 */
fn pinned_to(visit: u64, id: String, pinned: bool) {
    thread::spawn(move || match settings::set_pinned(&id, pinned) {
        Ok(()) => {}

        Err(why) => {
            eprintln!("launcher: cannot set the Dock's pin: {why}");

            let mut search = Search::read().of(visit);

            if search.visit == visit {
                search.note = Some(why);
                store(search);
            }
        }
    });
}

/*
 * what starts, is copied or set is in the way of nothing, so the island closes; a copy, a wallpaper
 * or a verb once it is done. One of those at a time
 */
fn press(monitor: &str, visit: u64, action: Action, query: &str) {
    if !showing(monitor, visit) || Search::read().of(visit).query != query {
        return;
    }

    if let Action::Choose(index) = action {
        choose::chosen(visit, index);
        view::collapse(monitor);
        return;
    }

    if let Action::Launch(launch, id) = &action {
        if !Search::write().press_waiting(visit, action.clone()) {
            return;
        }

        if let Err(why) = launch.validate() {
            Search::write().press_failed(visit, action.clone(), why);
            return;
        }

        let launch = launch.clone();
        let monitor = monitor.to_owned();
        let action_for_result = action.clone();

        sources::recents::used(&sources::recents::app(id), query);

        // off the view thread, as niri's or the bus's answer may take its patience
        thread::spawn(move || {
            let result = launch.run();
            if let Err(error) = &result {
                eprintln!("launcher: {launch:?}: {error}");
            }
            pressed(&monitor, visit, action_for_result, result);
        });

        return;
    }

    if let Action::Focus(id) = &action {
        let id = id.clone();

        // off the view thread, as the compositor's answer may take its patience
        thread::spawn(move || {
            if sources::umbriel::is_active() {
                if let Err(error) = sources::umbriel::focus_window(&id) {
                    eprintln!("launcher: focus {id}: {error}");
                }
            } else {
                match niri::act(&windows::focus(&id)) {
                    Ok(Acted::Done) => {}
                    Ok(Acted::Unknown(why)) => {
                        eprintln!("launcher: focus {id}: no clear answer: {why}")
                    }
                    Err(error) => eprintln!("launcher: focus {id}: {error}"),
                }
            }
        });

        view::collapse(monitor);
        return;
    }

    if let Action::Run(verb) = &action {
        // counted before it runs, as an app is: a verb that may have run was still asked for
        sources::recents::used(&sources::recents::command(verb), query);

        if commands::clears_island(verb) {
            run_cleared(monitor, verb);
            return;
        }
    }

    if let Action::Perform(launch, id, action_name) = &action {
        if !Search::write().press_waiting(visit, action.clone()) {
            return;
        }

        if let Err(why) = launch.validate() {
            Search::write().press_failed(visit, action.clone(), why);
            return;
        }

        let (launch, action_name) = (launch.clone(), action_name.clone());
        let monitor = monitor.to_owned();
        let action_for_result = action.clone();

        sources::recents::used(&sources::recents::app(id), query);

        // off the view thread, as the bus's or niri's answer may take its patience
        thread::spawn(move || {
            let result = launch.run_action(&action_name);
            if let Err(error) = &result {
                eprintln!("launcher: {launch:?} {action_name}: {error}");
            }
            pressed(&monitor, visit, action_for_result, result);
        });

        return;
    }

    // the island changes Surface, so this is no copy to wait on
    if let Action::Open(destination) = &action {
        let key = sources::recents::destination(destination.name());

        if let Err(why) = open(monitor, destination) {
            Search::write().open_refused(visit, action, why);
        } else {
            sources::recents::used(&key, query);
        }

        return;
    }

    let search = Search::read().of(visit);

    if matches!(search.pressing, Pressing::Waiting(_)) {
        return;
    }

    store(Search {
        pressing: Pressing::Waiting(action.clone()),
        ..search
    });

    let done = {
        let (monitor, action) = (monitor.to_owned(), action.clone());
        move |done| pressed(&monitor, visit, action, done)
    };

    let started = match &action {
        Action::File(path) => {
            let path = path.clone();
            thread::Builder::new()
                .name("launcher-file".into())
                .spawn(move || done(web::browse(&path)))
                .map(drop)
                .map_err(|error| error.to_string())
        }
        Action::Restore(id) => {
            let entry = clipboard::Clipboard::read()
                .entries()
                .iter()
                .find(|entry| entry.id == *id)
                .cloned();
            if let Some(entry) = entry {
                clipboard::restore(&entry, move |ok| {
                    done(if ok {
                        Ok(())
                    } else {
                        Err("restore failed".into())
                    })
                });
                Ok(())
            } else {
                Err("entry no longer available".into())
            }
        }
        Action::Copy(text) => copy(text.clone(), done),
        Action::Run(verb) => run(verb, done),
        Action::Browse(address) => browse(visit, address.clone(), done),
        Action::Quicklink(argv) => quicklink(argv.clone(), done),
        Action::Launch(..)
        | Action::Perform(..)
        | Action::Focus(_)
        | Action::Open(_)
        | Action::Choose(_) => Ok(()),
    };

    if let Err(why) = started {
        pressed(monitor, visit, action, Err(why));
    }
}

// the island shows another Surface, or Settings opens and the island closes; why not, as when the
// radio went since the tile was drawn
fn open(monitor: &str, destination: &Destination) -> Result<(), &'static str> {
    let mut island = IslandService::write();
    if island.detached_on().is_some() {
        island.input(monitor, Input::Collapse, Instant::now());
    }
    drop(island);

    match destination {
        Destination::Wifi => controls::open_wifi(monitor)
            .then_some(())
            .ok_or("Controls did not open"),
        Destination::Bluetooth => controls::open_bluetooth(monitor)
            .then_some(())
            .ok_or("Controls did not open"),
        Destination::Clipboard => {
            IslandService::write().open(monitor, Surface::Clipboard, Instant::now());
            Ok(())
        }
        Destination::Calendar => {
            IslandService::write().open(monitor, Surface::Calendar, Instant::now());
            Ok(())
        }
        Destination::Notifications => {
            IslandService::write().open(monitor, Surface::Notifications, Instant::now());
            Ok(())
        }
        Destination::Controls => {
            IslandService::write().open(monitor, Surface::Controls, Instant::now());
            Ok(())
        }
        Destination::Weather => {
            // an old forecast is fetched again, as when `kanade weather open` asks (`ipc::island`)
            sources::weather::opened();
            IslandService::write().open(monitor, Surface::Weather, Instant::now());
            Ok(())
        }
        Destination::Tray => {
            IslandService::write().open(monitor, Surface::Tray, Instant::now());
            Ok(())
        }
        Destination::Session => {
            IslandService::write().open(monitor, Surface::Session, Instant::now());
            Ok(())
        }
        Destination::Timer => {
            IslandService::write().open(monitor, Surface::Timer, Instant::now());
            Ok(())
        }
        Destination::Capture => {
            IslandService::write().open(monitor, Surface::Capture, Instant::now());
            Ok(())
        }
        Destination::Wallpapers => {
            IslandService::write().open(monitor, Surface::Wallpapers, Instant::now());
            Ok(())
        }
        Destination::Keys => {
            IslandService::write().open(monitor, Surface::Keys, Instant::now());
            Ok(())
        }
        Destination::Window => {
            IslandService::write().open(monitor, Surface::Window, Instant::now());
            Ok(())
        }
        Destination::Strip => {
            IslandService::write().open(monitor, Surface::Strip, Instant::now());
            Ok(())
        }
        Destination::Emoji => {
            IslandService::write().open(monitor, Surface::Emoji, Instant::now());
            Ok(())
        }
        Destination::ScreenTime => {
            IslandService::write().open(monitor, Surface::ScreenTime, Instant::now());
            Ok(())
        }
        Destination::Files => {
            IslandService::write().open(monitor, Surface::Files, Instant::now());
            Ok(())
        }
        Destination::Settings(page) => {
            settings::open(Some(page));
            view::collapse(monitor);
            Ok(())
        }
    }
}

// puts `text` on the clipboard off the draw thread, then tells `done` how it went; a refusal is
// logged here, so a caller that only copies has nothing left to say about it
fn copy(
    text: String,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    thread::Builder::new()
        .name("launcher-copy".into())
        .spawn(move || {
            let copied = clipboard::put(&text).map_err(|error| error.to_string());

            if let Err(why) = &copied {
                eprintln!("kanade: cannot copy from the Launcher ({why})");
            }

            done(copied);
        })
        .map(drop)
        .map_err(|error| {
            eprintln!("kanade: cannot copy from the Launcher ({error})");
            error.to_string()
        })
}

/*
 * runs a Kanade verb of the table (`commands`) through the shell's own socket, as the CLI and a
 * gesture do, so its Module gate and parse apply; the Launcher never calls a
 * source itself. Off the view thread, as the shell answers it there. Told to `done` once answered,
 * with the words its row shows if it was not
 */
fn run(
    verb: &'static [&'static str],
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    thread::Builder::new()
        .name("launcher-verb".into())
        .spawn(move || done(commands::dispatch(verb)))
        .map(drop)
        .map_err(|error| {
            eprintln!("launcher: cannot run {verb:?} ({error})");
            commands::not_run(&error.to_string())
        })
}

/*
 * opens `address` in the default browser through `xdg-open`, by argv with no shell, off
 * the view thread as an opener may live as long as the browser it started. Once the row is told it
 * opened, the browser window it went to is brought forward (`browser`), unless the wait is cut
 * short. The row says it is not opened if it is not; the query is never logged, here or anywhere
 */
fn browse(
    visit: u64,
    address: String,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    thread::Builder::new()
        .name("launcher-browse".into())
        .spawn(move || {
            // read before the opener runs, so a window it opens is told apart from one there
            let before = browser::before();
            let browsed = web::browse(&address);

            if let Err(why) = &browsed {
                eprintln!("launcher: opening the browser: {why}");
            }

            let opened = browsed.is_ok();
            done(browsed);

            if opened {
                browser::follow(visit, &address, before);
            }
        })
        .map(drop)
        .map_err(|error| {
            eprintln!("launcher: cannot open the browser ({error})");
            error.to_string()
        })
}

/*
 * runs a quicklink's argv directly, by argv with no shell, off the view thread. The row says it is
 * not run if it is not; the title and argv are never logged
 */
fn quicklink(
    argv: Vec<String>,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    thread::Builder::new()
        .name("launcher-quicklink".into())
        .spawn(move || {
            let ran = quicklinks::run(&argv);

            if let Err(why) = &ran {
                eprintln!("launcher: running a quicklink: {why}");
            }

            done(ran)
        })
        .map(drop)
        .map_err(|error| {
            eprintln!("launcher: cannot run a quicklink ({error})");
            error.to_string()
        })
}

/*
 * a verb that would catch the island in what it takes (`commands::clears_island`): the island
 * collapses, and the verb runs once it and the compositor's frame after it are gone, as the
 * Capture Surface does. The row is gone by then, so a failure shows as a failed Activity, as a
 * gesture's does
 */
fn run_cleared(monitor: &str, verb: &'static [&'static str]) {
    view::collapse(monitor);

    let spawned = thread::Builder::new()
        .name("launcher-verb".into())
        .spawn(move || {
            thread::sleep(capture::CLEAR);

            if let Err(why) = commands::dispatch(verb) {
                live::gesture(commands::title(verb), &why);
            }
        });

    if let Err(error) = spawned {
        eprintln!("launcher: cannot run {verb:?} ({error})");
    }
}

/*
 * how pressing `action` in `visit` went: closes the island, or says it failed. Nothing once that
 * visit is over, so it never closes another
 */
fn pressed(monitor: &str, visit: u64, action: Action, done: Result<(), String>) {
    match done {
        Ok(()) => IslandService::write().finish(monitor, visit, Surface::Launcher, Instant::now()),

        // checked and written under one guard, as a later visit may be writing its own Search
        Err(why) => Search::write().press_failed(visit, action, why),
    }
}

// down scrolls further down the list, or the actions' rows while they show
fn wheel(lines: f32) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::apps::App;
    use crate::sources::{launch, launch::Launch};
    use kanade_runtime::Key;
    use std::path::Path;

    // a list of one answer, as the search tests step over
    fn one() -> Layout {
        Layout::plain(1)
    }

    // an app that starts `command`, as the desktop scan reads one
    fn app(id: &str) -> App {
        let id = format!("{id}.desktop");

        let launch = Launch::of(&launch::Fields {
            id: &id,
            name: id.as_str(),
            icon: None,
            file: Path::new(""),
            exec: Some(id.as_str()),
            path: None,
            terminal: false,
            dbus_activatable: false,
        })
        .expect("an Exec starts");

        App {
            name: id.clone(),
            id,
            description: None,
            icon: None,
            icon_file: None,
            wm_class: None,
            launch,
            actions: Vec::new(),
        }
    }

    // an app with the name it shows and the description its desktop entry gives
    fn named(name: &str, description: &str) -> App {
        let id = format!("{name}.desktop");

        let launch = Launch::of(&launch::Fields {
            id: &id,
            name,
            icon: None,
            file: Path::new(""),
            exec: Some("run"),
            path: None,
            terminal: false,
            dbus_activatable: false,
        })
        .expect("an Exec starts");

        App {
            name: name.into(),
            id,
            description: Some(description.into()),
            icon: None,
            icon_file: None,
            wm_class: None,
            launch,
            actions: Vec::new(),
        }
    }

    /*
     * the ranked search end to end: a query's separators are spacing when the name runs its words
     * together, a real fit always leads a typo, and a typo is an answer, so the web's rows do not
     * follow it
     */
    #[test]
    fn separated_queries_and_typos_rank_after_real_fits() {
        let apps = [
            named("Firefox", "Web Browser"),
            named("LibreOffice", "Office Suite"),
            named("MyApp", "Notes"),
            named("Visual Studio Code", "Code Editor"),
            named("Fier Fox", "Fiction"),
        ];
        let provider = AppsProvider(&apps);
        let ranked = |query: &str| provider::ranked(&[&provider], query);
        let titles = |answers: &[Answer]| {
            answers
                .iter()
                .map(|answer| answer.title.clone())
                .collect::<Vec<_>>()
        };

        // a separator the name does not spell is spacing between the words it runs together
        let answers = ranked("libre office");
        assert_eq!(titles(&answers), ["LibreOffice"]);
        assert!(
            matches!(answers[0].fit, Fit::Exact | Fit::Prefix),
            "{:?}",
            answers[0].fit
        );

        let answers = ranked("my app");
        assert_eq!(titles(&answers), ["MyApp"]);
        assert!(
            matches!(answers[0].fit, Fit::Exact | Fit::Prefix),
            "{:?}",
            answers[0].fit
        );

        // Firefox's own entry says what the second term belongs to; LibreOffice's name says both
        // letters too, and it follows
        let answers = ranked("f b");
        assert_eq!(answers[0].title, "Firefox");
        assert_eq!(answers[0].fit, Fit::Anywhere);

        // an abbreviation keeps the tier the score gives it
        let answers = ranked("vsc");
        assert_eq!(titles(&answers), ["Visual Studio Code"]);

        // a real fit always leads a typo, and an exact name leads both
        let answers = ranked("firefox");
        assert_eq!(answers[0].title, "Firefox");
        assert_eq!(answers[0].fit, Fit::Exact);

        let answers = ranked("fierfox");
        assert_eq!(answers[0].title, "Fier Fox");
        assert_eq!(answers[0].fit, Fit::Terms);
        let typo = answers
            .iter()
            .find(|answer| answer.title == "Firefox")
            .expect("a typo answers the query");
        assert_eq!(typo.fit, Fit::Typo);
        assert!(!typo.filler);

        // a typo is a real answer, so the web's rows do not follow it
        let web = offered("fierfox", answers.clone(), true, || true);
        assert_eq!(web.len(), answers.len());
        assert!(
            web.iter()
                .all(|answer| !matches!(answer.action, Action::Browse(_)))
        );
    }

    /*
     * cached rankings follow their inputs: unchanged inputs reuse the answer; app changes rerank.
     * Window titles come from shared Services, so the test holds their write turn across reads.
     * The second is an input too, so the test holds it: a ranking is made again when the clock turns
     * over, and a test that straddled that would see it as a cache that forgot
     */
    #[test]
    fn the_ranking_follows_its_inputs() {
        let _turn = windows::TITLES_TURN.locked();

        let now = crate::clock::unix_seconds();
        let found = |visit, apps: &[App], query: &str, recording, read| {
            found_at(now, visit, apps, query, recording, read)
        };

        let (visit, rec) = (7, Rec::Idle);
        let one_app = [app("alpha")];

        let first = found(visit, &one_app, "al", rec, true);
        let again = found(visit, &one_app, "al", rec, true);

        assert_eq!(first, again);
        assert!(Arc::ptr_eq(&first, &again), "the frame after ranked again");

        // a typed query is another ranking, and the one after it is kept in turn
        let typed = found(visit, &one_app, "alpha", rec, true);
        assert!(!Arc::ptr_eq(&first, &typed));
        assert!(Arc::ptr_eq(
            &typed,
            &found(visit, &one_app, "alpha", rec, true)
        ));

        // an app that arrives is ranked, and answers beside the one before it
        let two = [app("alpha"), app("alpine")];
        let more = found(visit, &two, "al", rec, true);

        assert!(more.answers.len() > first.answers.len(), "{more:?}");

        // and one that leaves is ranked again, so its answer goes with it
        let fewer = found(visit, &one_app, "al", rec, true);

        assert_eq!(first, fewer);
        assert!(!Arc::ptr_eq(&first, &fewer), "a leaving app was not ranked");

        // a watcher's write drops what was ranked even when the inputs look the same, which is
        // what a Service written with what the ranking already read needs
        forget();
        let after = found(visit, &one_app, "al", rec, true);

        assert_eq!(first, after);
        assert!(
            !Arc::ptr_eq(&first, &after),
            "a dropped ranking was not ranked"
        );

        // and the next second ranks again, because a score decays with the clock
        let later = found_at(now + 1, visit, &one_app, "al", rec, true);

        assert_eq!(first, later);
        assert!(
            !Arc::ptr_eq(&after, &later),
            "a later second was not ranked"
        );
    }

    /*
     * ranking puts the query that started an answer ahead of the match score inside a Fit: the
     * score reads the title while `fit` may read an alias, so a class is observed intent where an
     * in-tier score is positional noise. Fit stays outer, and the match score still orders what no
     * class lifts
     */
    #[test]
    fn a_learned_query_leads_the_match_score_within_a_fit() {
        let now = crate::clock::unix_seconds();
        let apps = [app("Firefox"), app("Fable X")];
        let titles = |answers: &[Answer]| {
            answers
                .iter()
                .map(|answer| answer.title.clone())
                .collect::<Vec<_>>()
        };

        // both fit `fx` alike, and `Fable X` answers it better by the score alone
        let mut ranked = provider::ranked(&[&AppsProvider(&apps)], "fx");

        assert!(ranked.iter().all(|answer| answer.fit == Fit::Terms));
        assert_eq!(titles(&ranked), ["Fable X.desktop", "Firefox.desktop"]);

        // `Firefox` was started by `fx`, so it leads the better score, as the ranking orders it
        let mut usage = sources::recents::Usage::default();
        usage.start(&sources::recents::app("Firefox.desktop"), "fx", now);
        learned_first(&mut ranked, "fx", now, &usage);

        assert_eq!(titles(&ranked), ["Firefox.desktop", "Fable X.desktop"]);

        // the same class never lifts an answer over a better Fit
        usage.start(&sources::recents::app("Fable X.desktop"), "fx", now);
        let nearer = [app("fx"), app("Fable X")];
        let mut ranked = provider::ranked(&[&AppsProvider(&nearer)], "fx");
        learned_first(&mut ranked, "fx", now, &usage);

        assert_eq!(titles(&ranked), ["fx.desktop", "Fable X.desktop"]);
    }

    #[test]
    fn palette_abbreviations_respect_gates_and_enter_selects_the_ranked_action() {
        let apps = [named("New Leaf", ""), named("NL", "")];
        let commands = Commands {
            night_light: true,
            ..Default::default()
        };
        let found = Found::ranked(provider::ranked(&[&commands, &AppsProvider(&apps)], "nl"));
        assert_eq!(found.answers[0].title, "NL");
        assert_eq!(found.answers[0].fit, Fit::Exact);
        assert!(
            found
                .answers
                .iter()
                .any(|answer| answer.title == "New Leaf" && answer.fit == Fit::Terms)
        );

        let action = Action::Run(&["night-light", "toggle"]);
        let layout = found.layout();
        let mut search = Search::default().pasted("nl").unwrap();
        let at = found
            .answers
            .iter()
            .position(|answer| answer.action == action)
            .unwrap();
        for _ in 0..at {
            search = search.step(Key::Down, &layout).unwrap().0;
        }
        let (search, intent) = search.step(Key::Enter, &layout).unwrap();
        assert_eq!(intent, Intent::Selected);
        assert_eq!(found.get(search.selected).unwrap().action, action);
        assert_eq!(commands.find_any("nl")[0].action, action);
        assert!(Commands::default().find("nl").is_empty());

        let settings = Destinations {
            settings: true,
            ..Default::default()
        };
        assert!(settings.find("hc").iter().any(|answer| answer.action
            == Action::Open(Destination::Settings("health"))
            && answer.title == "Health Checks"));
        assert!(Destinations::default().find("hc").is_empty());
    }

    #[test]
    fn search_typing_and_caret_navigation() {
        let mut search = Search::default();

        for c in "hello".chars() {
            let (next, intent) = search.step(Key::Character(c), &one()).unwrap();
            assert_eq!(intent, Intent::Idle);
            search = next;
        }
        assert_eq!(search.query, "hello");
        assert_eq!(search.caret, 5);

        // Left arrow moves caret backwards
        let (next, _) = search.step(Key::Left, &one()).unwrap();
        search = next;
        assert_eq!(search.caret, 4);

        let (next, _) = search.step(Key::Left, &one()).unwrap();
        search = next;
        assert_eq!(search.caret, 3);

        // Home moves to start
        let (next, _) = search.step(Key::Home, &one()).unwrap();
        search = next;
        assert_eq!(search.caret, 0);

        // Left at 0 stays at 0
        let (next, _) = search.step(Key::Left, &one()).unwrap();
        search = next;
        assert_eq!(search.caret, 0);

        // Right moves forward
        let (next, _) = search.step(Key::Right, &one()).unwrap();
        search = next;
        assert_eq!(search.caret, 1);

        // End moves to query end
        let (next, _) = search.step(Key::End, &one()).unwrap();
        search = next;
        assert_eq!(search.caret, 5);

        // Right at query end stays at end
        let (next, _) = search.step(Key::Right, &one()).unwrap();
        search = next;
        assert_eq!(search.caret, 5);
    }

    #[test]
    fn enter_waits_for_a_refreshed_default_to_draw() {
        let search = Search::begin(7).pasted("file").unwrap();
        let original = Found::ranked(vec![answer("file-old")]);
        let shown = Highlight::shown(&search, &original);
        assert_eq!(
            search.guarded_intent(Intent::Selected, &original, shown.as_ref()),
            Intent::Selected
        );

        let refreshed = Found::ranked(vec![answer("file-new"), answer("file-old")]);
        let layout = refreshed.layout();
        let (search, intent) = search
            .follow_selection(&refreshed, &layout)
            .step(Key::Enter, &layout)
            .unwrap();
        assert_eq!(intent, Intent::Selected);
        assert_eq!(
            search.guarded_intent(Intent::Selected, &refreshed, shown.as_ref()),
            Intent::Idle
        );
        let redrawn = Highlight::shown(&search, &refreshed);
        assert_eq!(
            search.guarded_intent(Intent::Selected, &refreshed, redrawn.as_ref()),
            Intent::Selected
        );
    }

    #[test]
    fn ctrl_one_waits_for_a_refreshed_first_row_to_draw() {
        let search = Search::begin(7).pasted("file").unwrap();
        let original = Found::ranked(vec![answer("file-old")]);
        let shown = Highlight::shown(&search, &original);
        let refreshed = Found::ranked(vec![answer("file-new"), answer("file-old")]);
        let layout = refreshed.layout();
        let (search, intent) = search.step(Key::Shortcut('1'), &layout).unwrap();
        assert_eq!(intent, Intent::At(0));
        assert_eq!(
            search.guarded_intent(intent, &refreshed, shown.as_ref()),
            Intent::Idle
        );

        let redrawn = Highlight::shown(&search, &refreshed);
        let (search, intent) = search.step(Key::Shortcut('1'), &layout).unwrap();
        assert_eq!(
            search.guarded_intent(intent, &refreshed, redrawn.as_ref()),
            Intent::At(0)
        );
    }

    #[test]
    fn default_highlight_is_scoped_to_the_visit_and_query() {
        let search = Search::begin(7).pasted("file").unwrap();
        let found = Found::ranked(vec![answer("files")]);
        let shown = Highlight::shown(&search, &found);
        assert_eq!(
            Search::begin(8).pasted("file").unwrap().guarded_intent(
                Intent::Selected,
                &found,
                shown.as_ref()
            ),
            Intent::Idle
        );
        assert_eq!(
            search
                .pasted("s")
                .unwrap()
                .guarded_intent(Intent::Selected, &found, shown.as_ref()),
            Intent::Idle
        );
    }

    #[test]
    fn navigation_follows_the_chosen_action_after_files_arrive() {
        let search = Search {
            selected: 1,
            selected_action: Some(Action::Copy("target".into())),
            ..Default::default()
        };
        let found = Found::ranked(vec![answer("new"), answer("first"), answer("target")]);
        let search = search.follow_selection(&found, &found.layout());
        assert_eq!(search.selected, 2);
        assert!(
            search
                .pasted("new query")
                .unwrap()
                .selected_action
                .is_none()
        );
    }

    #[test]
    fn scopes_isolate_apps_calculation_and_settings() {
        let apps = [named("Wi-Fi", "")];
        let scoped = |query: &str| local::Scope::parse(query).unwrap().answers(&apps);
        assert!(matches!(
            scoped(" APPS: wi-fi ")[0].action,
            Action::Launch(..)
        ));
        assert!(scoped("apps:2+2").is_empty());
        assert_eq!(scoped("= 2+2")[0].action, Action::Copy("4".into()));
        assert!(scoped("= 1/0").is_empty());
        assert_eq!(
            local::Scope::parse("Settings: wifi"),
            Some(local::Scope::Settings("wifi"))
        );
        assert_eq!(
            local::Scope::parse("recent: a:b"),
            Some(local::Scope::Recent("a:b"))
        );
        assert!(local::Scope::parse("https://example.org").is_none());
    }

    #[test]
    fn confirmation_waits_for_each_panel_opening_to_draw() {
        let mut run = answer("Sleep");
        run.action = Action::Run(&["session", "suspend"]);
        let found = Found::ranked(vec![run.clone()]);
        let panel = actions::of(&run, &[], &[]);
        let mut search = Search::begin(7);
        let list = Highlight::shown(&search, &found);
        search.open_panel(panel.clone());
        let generation = search.panel_generation;
        let shown = Highlight::shown(&search, &found);
        for key in [Key::Enter, Key::Space, Key::Shortcut('1')] {
            let (next, intent) = search.clone().step(key, &found.layout()).unwrap();
            assert_eq!(intent, Intent::Offer);
            assert_eq!(
                next.guarded_intent(intent, &found, list.as_ref()),
                Intent::Idle
            );
            assert_eq!(
                next.guarded_intent(intent, &found, shown.as_ref()),
                Intent::Offer
            );
        }
        search.closed();
        search.open_panel(panel);
        assert_eq!(
            search.guarded_intent(Intent::Offer, &found, shown.as_ref()),
            Intent::Idle
        );
        let redrawn = Highlight::shown(&search, &found);
        assert!(
            search
                .displayed_offer(redrawn.as_ref(), generation, 0)
                .is_none()
        );
        assert_eq!(
            search.displayed_offer(redrawn.as_ref(), search.panel_generation, 0),
            Some(&Act::Press(run.action))
        );
        search.query.push('x');
        assert_eq!(
            search.guarded_intent(Intent::Offer, &found, redrawn.as_ref()),
            Intent::Idle
        );
    }

    #[test]
    fn tab_moves_without_running_and_escape_cancels_command_review() {
        let mut run = answer("Sleep");
        run.action = Action::Run(&["session", "suspend"]);
        let mut rows = [run.clone(), answer("Sleep timer")];
        learned_first(&mut rows, "sleep", 0, &sources::recents::Usage::default());
        assert!(!rows[0].action.needs_review());
        assert!(rows[1].action.needs_review());
        assert!(Action::Browse("https://example.org".into()).needs_review());
        assert!(Action::Quicklink(vec!["example".into()]).needs_review());
        let layout = Layout::plain(2);
        let (mut search, intent) = Search::default().step(Key::Tab, &layout).unwrap();
        assert_eq!((search.selected, intent), (1, Intent::Idle));
        let panel = actions::of(&run, &[], &[]);
        assert_eq!(panel.offers[0].label, "Confirm · Sleep");
        assert_eq!(panel.offers[0].act, Some(Act::Press(run.action)));
        search.panel = Some(panel);
        let (search, intent) = search.step(Key::Escape, &layout).unwrap();
        assert!(search.panel.is_none());
        assert_eq!(intent, Intent::Idle);
        let (search, intent) = search.step(Key::BackTab, &layout).unwrap();
        assert_eq!((search.selected, intent), (0, Intent::Idle));
    }

    #[test]
    fn local_query_edits_reset_selection_and_empty_rows_cannot_activate() {
        let rows = Layout::plain(2);
        let search = Search::default().pasted("clip:no").unwrap();
        let (search, intent) = search.step(Key::Shortcut('2'), &rows).unwrap();
        assert_eq!(intent, Intent::At(1));
        assert_eq!(search.selected, 1);
        let (search, _) = search.step(Key::Character('t'), &rows).unwrap();
        assert_eq!(search.selected, 0);
        let empty = Layout::plain(0);
        let (search, intent) = search.step(Key::Enter, &empty).unwrap();
        assert_eq!(intent, Intent::Idle);
        assert!(search.step(Key::Shortcut('1'), &empty).is_none());
    }

    #[test]
    fn search_insert_at_caret() {
        let mut search = Search::default();
        for c in "hllo".chars() {
            search = search.step(Key::Character(c), &one()).unwrap().0;
        }
        // Move caret to between 'h' and 'l'
        search = search.step(Key::Left, &one()).unwrap().0;
        search = search.step(Key::Left, &one()).unwrap().0;
        search = search.step(Key::Left, &one()).unwrap().0;
        assert_eq!(search.caret, 1);

        // Insert 'e'
        search = search.step(Key::Character('e'), &one()).unwrap().0;
        assert_eq!(search.query, "hello");
        assert_eq!(search.caret, 2);
    }

    #[test]
    fn search_backspace_and_delete_at_caret() {
        let mut search = Search::default();
        for c in "world".chars() {
            search = search.step(Key::Character(c), &one()).unwrap().0;
        }

        // Backspace at end
        search = search.step(Key::Backspace, &one()).unwrap().0;
        assert_eq!(search.query, "worl");
        assert_eq!(search.caret, 4);

        // Move to position 2 (after "wo")
        search = search.step(Key::Left, &one()).unwrap().0;
        search = search.step(Key::Left, &one()).unwrap().0;
        assert_eq!(search.caret, 2);

        // Delete deletes character after caret ('r')
        search = search.step(Key::Delete, &one()).unwrap().0;
        assert_eq!(search.query, "wol");
        assert_eq!(search.caret, 2);

        // Backspace deletes character before caret ('o')
        search = search.step(Key::Backspace, &one()).unwrap().0;
        assert_eq!(search.query, "wl");
        assert_eq!(search.caret, 1);

        // Home then Backspace does nothing
        search = search.step(Key::Home, &one()).unwrap().0;
        assert_eq!(search.caret, 0);
        search = search.step(Key::Backspace, &one()).unwrap().0;
        assert_eq!(search.query, "wl");
        assert_eq!(search.caret, 0);

        // End then Delete does nothing
        search = search.step(Key::End, &one()).unwrap().0;
        assert_eq!(search.caret, 2);
        search = search.step(Key::Delete, &one()).unwrap().0;
        assert_eq!(search.query, "wl");
        assert_eq!(search.caret, 2);
    }

    #[test]
    fn search_multibyte_utf8_caret() {
        let mut search = Search::default();
        for c in "café".chars() {
            search = search.step(Key::Character(c), &one()).unwrap().0;
        }
        assert_eq!(search.query, "café");
        assert_eq!(search.caret, 5); // 'é' is 2 bytes

        // Left moves across 'é' (2 bytes)
        search = search.step(Key::Left, &one()).unwrap().0;
        assert_eq!(search.caret, 3);

        // Backspace deletes 'f'
        search = search.step(Key::Backspace, &one()).unwrap().0;
        assert_eq!(search.query, "caé");
        assert_eq!(search.caret, 2);

        // Delete deletes 'é'
        search = search.step(Key::Delete, &one()).unwrap().0;
        assert_eq!(search.query, "ca");
        assert_eq!(search.caret, 2);
    }

    #[test]
    fn dragged_query_copies_and_replaces_just_the_highlight() {
        let query = "abéfg";
        let line = TextLine::weighted(query, QUERY, theme::text::MEDIUM);
        for (from, to) in [(1, 5), (5, 1)] {
            let mut search = Search::default().pasted(query).unwrap();
            search.drag_query(line.hit(line.caret(from)), 0.0);
            assert!(search.selection().is_none());
            search.drag_query(line.hit(line.caret(to)), 0.0);
            let (search, intent) = search.step(Key::Shortcut('c'), &one()).unwrap();
            assert_eq!(intent, Intent::Copy);
            let range = search.selection().unwrap();
            assert_eq!(&search.query[range.clone()], "béf");
            assert_eq!(
                line.selection(range.start, range.end),
                vec![(line.caret(1), line.caret(5))]
            );
            assert_eq!(search.clone().pasted("xy").unwrap().query, "axyg");
            for (key, result) in [
                (Key::Character('ç'), "açg"),
                (Key::Space, "a g"),
                (Key::Backspace, "ag"),
                (Key::Delete, "ag"),
            ] {
                let edited = search.clone().step(key, &one()).unwrap().0;
                assert_eq!(edited.query, result);
                assert!(edited.selection().is_none());
            }
            assert_eq!(search.clone().step(Key::Left, &one()).unwrap().0.caret, 1);
            assert_eq!(search.step(Key::Right, &one()).unwrap().0.caret, 5);
        }
    }

    #[test]
    fn search_select_all_and_replacement() {
        let mut search = Search::default();
        for c in "abc".chars() {
            search = search.step(Key::Character(c), &one()).unwrap().0;
        }
        assert_eq!(search.query, "abc");

        // Select all
        search = search.step(Key::SelectAll, &one()).unwrap().0;
        assert!(search.selection().is_some());

        // Typing replacement character replaces entire query
        search = search.step(Key::Character('z'), &one()).unwrap().0;
        assert_eq!(search.query, "z");
        assert_eq!(search.caret, 1);
        assert!(search.selection().is_none());

        // Select all then Backspace clears
        search = search.step(Key::SelectAll, &one()).unwrap().0;
        search = search.step(Key::Backspace, &one()).unwrap().0;
        assert_eq!(search.query, "");
        assert_eq!(search.caret, 0);
        assert!(search.selection().is_none());

        // Select all then Delete clears
        for c in "test".chars() {
            search = search.step(Key::Character(c), &one()).unwrap().0;
        }
        search = search.step(Key::SelectAll, &one()).unwrap().0;
        search = search.step(Key::Delete, &one()).unwrap().0;
        assert_eq!(search.query, "");
        assert_eq!(search.caret, 0);
        assert!(search.selection().is_none());

        // Select all then Left arrow cancels selection, caret at 0
        for c in "word".chars() {
            search = search.step(Key::Character(c), &one()).unwrap().0;
        }
        search = search.step(Key::SelectAll, &one()).unwrap().0;
        search = search.step(Key::Left, &one()).unwrap().0;
        assert!(search.selection().is_none());
        assert_eq!(search.caret, 0);

        // Select all then Right arrow cancels selection, caret at end
        search = search.step(Key::SelectAll, &one()).unwrap().0;
        search = search.step(Key::Right, &one()).unwrap().0;
        assert!(search.selection().is_none());
        assert_eq!(search.caret, 4);
    }

    #[test]
    fn late_press_failure_only_changes_the_matching_waiting_action() {
        let mut search = Search {
            visit: 42,
            pressing: Pressing::Waiting(Action::Copy(String::from("current"))),
            ..Search::default()
        };
        let pending = Action::Copy(String::from("current"));
        let late = Action::Copy(String::from("old"));

        search.press_failed(42, late, String::from("late error"));
        assert_eq!(search.pressing, Pressing::Waiting(pending.clone()));

        search.press_failed(42, pending.clone(), String::from("current error"));
        assert_eq!(
            search.pressing,
            Pressing::Failed(pending, String::from("current error"))
        );
    }

    #[test]
    fn launch_failure_formats_as_not_launched() {
        let mut search = Search {
            visit: 42,
            ..Search::default()
        };
        let action = Action::Launch(
            sources::launch::Launch::of(&sources::launch::Fields {
                id: "bad.desktop",
                name: "Bad",
                icon: None,
                file: std::path::Path::new("/usr/share/applications/bad.desktop"),
                exec: Some("bad-cmd"),
                path: Some("/nonexistent/directory/bad"),
                terminal: false,
                dbus_activatable: false,
            })
            .unwrap(),
            String::from("bad.desktop"),
        );

        assert!(search.press_waiting(42, action.clone()));
        search.press_failed(
            42,
            action.clone(),
            String::from("its Path /nonexistent/directory/bad is no directory"),
        );

        assert_eq!(
            search.failed(&action),
            Some(String::from(
                "Not launched: its Path /nonexistent/directory/bad is no directory"
            ))
        );
    }

    fn answer(title: &str) -> Answer {
        Answer {
            fit: Fit::Prefix,
            filler: false,
            title: title.to_owned(),
            detail: String::new(),
            mark: Mark::Tile(title.to_owned()),
            action: Action::Copy(title.to_owned()),
        }
    }

    // the empty query lists the five sections in order, a heading over each, and a
    // section that found nothing shows none
    #[test]
    fn sections_list_in_order_under_a_heading_each() {
        let found = gathered([
            ("Recents", vec![answer("Files")]),
            ("Commands", vec![answer("Toggle Caffeine")]),
            ("Windows", vec![answer("kanade")]),
            ("Apps", vec![answer("Blender"), answer("Zed")]),
        ]);

        let titles: Vec<&str> = found.sections.iter().map(|section| section.title).collect();
        assert_eq!(titles, ["Recents", "Commands", "Windows", "Apps"]);
        assert_eq!(found.answers.len(), 5);

        let headings: Vec<&str> = found
            .layout()
            .rows
            .iter()
            .filter_map(|(line, ..)| match line {
                Line::Heading(title) => Some(*title),
                Line::Answer(_) => None,
            })
            .collect();
        assert_eq!(headings, ["Recents", "Commands", "Windows", "Apps"]);

        // a section with nothing to list leaves no heading behind
        let empty = gathered([
            ("Recents", Vec::new()),
            ("Commands", vec![answer("Toggle Caffeine")]),
            ("Windows", Vec::new()),
            ("Apps", vec![answer("Blender")]),
        ]);

        let titles: Vec<&str> = empty.sections.iter().map(|section| section.title).collect();
        assert_eq!(titles, ["Commands", "Apps"]);
        assert_eq!(empty.sections[1].at, 1);
    }

    // a heading takes its own place above the answers it names, so the rows below keep their place
    // and the answers' rows are the ones the selection moves over
    #[test]
    fn a_heading_offsets_the_rows_below_it() {
        let found = gathered([
            ("Recents", vec![answer("Files")]),
            ("Commands", vec![answer("Toggle Caffeine")]),
            ("Windows", Vec::new()),
            ("Apps", vec![answer("Blender")]),
        ]);
        let layout = found.layout();

        // heading, Recents' answer, heading, Commands' answer, heading, Apps' answer
        assert_eq!(layout.rows.len(), 6);
        assert_eq!(layout.answers.len(), 3);
        assert!(layout.answers[0] < layout.answers[1]);
        assert!(layout.answers[1] < layout.answers[2]);
        assert_eq!(
            layout.answers[1] - layout.answers[0],
            ROW + ROW_GAP + HEADER + ROW_GAP
        );
        assert_eq!(
            layout.answers[0],
            layout.rows[0].1 + HEADER + ROW_GAP,
            "the first answer sits under its heading"
        );

        // a ranked query, with no headings, keeps its rows in single steps
        let ranked = Layout::plain(3);
        assert_eq!(ranked.rows.len(), 3);
        assert_eq!(ranked.answers[1] - ranked.answers[0], ROW + ROW_GAP);
    }

    // scrolling moves the selection over answers only, never onto a heading
    #[test]
    fn the_selection_moves_over_answers_only() {
        let found = gathered([
            ("Recents", vec![answer("Files")]),
            ("Commands", vec![answer("Toggle Caffeine")]),
            ("Windows", Vec::new()),
            ("Apps", vec![answer("Blender")]),
        ]);
        let layout = found.layout();

        let mut search = Search::default();
        for _ in 0..10 {
            search = search.step(Key::Down, &layout).unwrap().0;
        }
        assert_eq!(search.selected, 2, "the last answer, not a heading");

        for _ in 0..10 {
            search = search.step(Key::Up, &layout).unwrap().0;
        }
        assert_eq!(search.selected, 0);
    }

    // a typed query goes back to the ranking, and only then asks the providers for one: the
    // sections' closure panics if it is reached
    #[test]
    fn typing_a_character_lists_the_ranking_again() {
        let sections = || panic!("a typed query must not build the empty query's sections");
        let ranked = || Found::ranked(vec![answer("Files")]);

        assert_eq!(grouped("f", sections, ranked).sections, []);
        assert_eq!(
            grouped("    ", Found::default, ranked).answers,
            Vec::new(),
            "a query of spaces is nothing typed"
        );
    }

    // the web stands in for the ranking only when the ranking found nothing, so it never outranks
    // an answer and a provider never offers it
    #[test]
    fn the_web_is_offered_only_when_nothing_answers() {
        let files = vec![answer("Files")];

        assert_eq!(
            offered("nothing matches this", files.clone(), true, || true),
            files
        );

        let web = offered("nothing matches this", Vec::new(), true, || true);
        assert_eq!(web.len(), 2, "the search and the address");
        assert!(
            web.iter()
                .all(|answer| matches!(answer.action, Action::Browse(_)))
        );

        // a query no web row is offered for is still nothing at all
        assert_eq!(offered("x", Vec::new(), true, || true), Vec::new());

        // without the opener there is no row to press, and the state under the field says why
        assert_eq!(
            offered("nothing matches this", Vec::new(), true, || false),
            Vec::new()
        );

        // an app may still be the answer until the apps are read, so nothing is sent meanwhile
        assert_eq!(
            offered("nothing matches this", Vec::new(), false, || true),
            Vec::new(),
            "the web waits for the desktop scan"
        );
    }

    // a filler is offered for any text but fits none of it, so it does not stand in for an answer:
    // the web's rows still follow it, while a real fit keeps them away as before
    #[test]
    fn a_filler_row_does_not_keep_the_web_away() {
        let quicklinks = [Quicklink {
            title: String::from("Look up"),
            target: quicklinks::Target::Argv(vec![String::from("lookup")]),
            passes_query: true,
        }];
        let provider = Quicklinks(&quicklinks);
        let ranked = provider::ranked(&[&provider], "https://example.com");

        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].fit, Fit::Anywhere);
        assert!(ranked[0].filler);

        let web = offered("https://example.com", ranked, true, || true);
        assert_eq!(web.len(), 3, "the passing row and the web's two");
        assert!(matches!(web[0].action, Action::Quicklink(_)));
        assert!(
            web[1..]
                .iter()
                .all(|answer| matches!(answer.action, Action::Browse(_)))
        );

        // a prefix app match is a real answer, so no web row joins it
        let apps = [app("files")];
        let provider = AppsProvider(&apps);
        let ranked = provider::ranked(&[&provider], "files");

        assert!(ranked.iter().all(|answer| answer.fit == Fit::Prefix));
        assert!(!ranked.iter().any(|answer| answer.filler));
        assert_eq!(
            offered("files", ranked.clone(), true, || true),
            ranked,
            "a fit keeps the web away"
        );
    }

    #[test]
    fn a_typo_app_match_ranks_before_a_filler_quicklink() {
        let apps = [App {
            name: String::from("Firefox"),
            ..app("firefox")
        }];
        let quicklinks = [Quicklink {
            title: String::from("Look up"),
            target: quicklinks::Target::Argv(vec![String::from("lookup")]),
            passes_query: true,
        }];
        let apps_provider = AppsProvider(&apps);
        let quicklinks_provider = Quicklinks(&quicklinks);

        let mut ranked = provider::ranked(&[&apps_provider, &quicklinks_provider], "fierfox");
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].fit, Fit::Typo);
        assert!(!ranked[0].filler);
        assert!(ranked[1].filler);
        assert!(matches!(ranked[0].action, Action::Launch(_, _)));
        assert!(matches!(ranked[1].action, Action::Quicklink(_)));

        let usage = sources::recents::Usage::default();
        learned_first(&mut ranked, "fierfox", crate::clock::unix_seconds(), &usage);
        assert_eq!(ranked[0].fit, Fit::Typo);
        assert!(!ranked[0].filler);
        assert!(ranked[1].filler);
    }

    // only the key that typed a lone prefix hands off, and only while its Module is on: a pasted
    // prefix, or one a deletion leaves as the whole query, stays an ordinary search, and a dmenu's
    // visit keeps its stdin lines the only provider
    #[test]
    fn only_a_typed_lone_prefix_hands_off() {
        let on = Destinations {
            wallpapers: true,
            emoji: true,
            clipboard: true,
            files: true,
            ..Destinations::default()
        };
        let off = Destinations::default();

        assert_eq!(
            hands_off(0, Key::Character('@'), "@", &on),
            Some(Destination::Wallpapers)
        );
        assert_eq!(
            hands_off(0, Key::Character(':'), ":", &on),
            Some(Destination::Emoji)
        );
        assert_eq!(
            hands_off(0, Key::Character('>'), ">", &on),
            Some(Destination::Clipboard)
        );
        assert_eq!(
            hands_off(0, Key::Character('~'), "~", &on),
            Some(Destination::Files)
        );

        // a key that types nothing leaves the same query without handing off
        assert_eq!(hands_off(0, Key::Backspace, "@", &on), None);
        assert_eq!(hands_off(0, Key::Home, ":", &on), None);
        assert_eq!(hands_off(0, Key::Delete, ">", &on), None);
        assert_eq!(hands_off(0, Key::Delete, "~", &on), None);

        // a longer query, or one the prefix was typed into, is an ordinary search
        assert_eq!(hands_off(0, Key::Character('f'), "@f", &on), None);
        assert_eq!(hands_off(0, Key::Character('@'), "@bar", &on), None);
        assert_eq!(hands_off(0, Key::Character('~'), "~/", &on), None);

        // with the Module off the character stays an ordinary search
        assert_eq!(hands_off(0, Key::Character('@'), "@", &off), None);
        assert_eq!(hands_off(0, Key::Character(':'), ":", &off), None);
        assert_eq!(hands_off(0, Key::Character('~'), "~", &off), None);

        // a dmenu's visit answers from its stdin lines alone. This test writes the global
        // `Choosing`, and `found` branches on `choose::of(visit)`, so the visit must not collide
        // with any other test's `found`/`surface` visit (`the_ranking_follows_its_inputs` uses 7);
        // `u64::MAX` is taken by nothing, so a leftover global cannot rerank another test's visit.
        store(Choosing::showing(u64::MAX, &["one"]));
        assert_eq!(hands_off(u64::MAX, Key::Character('@'), "@", &on), None);
        store(Choosing::default());
    }

    #[test]
    fn exact_session_actions_lead_apps_and_the_menu() {
        use crate::cli::{self, Call};
        use crate::sources::session::Request;

        let menu = Destinations {
            session: true,
            ..Default::default()
        };
        let actions = Commands {
            session: true,
            lock: true,
            ..Default::default()
        };
        for (names, expected) in [
            (
                &["reboot", "restart", "REBOOT"][..],
                Call::Session(Request::Reboot { now: false }),
            ),
            (
                &["shutdown", "poweroff", "power off", "shut down"],
                Call::Session(Request::PowerOff { now: false }),
            ),
            (
                &["logout", "log out", "sign out"],
                Call::Session(Request::LogOut { now: false }),
            ),
            (&["sleep", "suspend"], Call::Session(Request::Sleep)),
            (&["lock"], Call::Lock),
        ] {
            for &name in names {
                let apps = [named(name, "")];
                let ranked = provider::ranked(&[&AppsProvider(&apps), &menu, &actions], name);
                let Action::Run(verb) = ranked[0].action else {
                    panic!("{name}: {ranked:?}")
                };
                assert!(
                    ranked
                        .iter()
                        .any(|row| matches!(row.action, Action::Launch(..)))
                );
                assert_eq!(actions.find_any(name)[0].action, Action::Run(verb));
                assert!(!commands::denied(verb));
                assert_eq!(cli::parse(verb).unwrap().1, expected, "{name}");
            }
        }
        for query in ["session", "power"] {
            let ranked = provider::ranked(&[&menu, &actions], query);
            assert_eq!(ranked[0].action, Action::Open(Destination::Session));
        }
        assert!(commands(false, Rec::Idle).find("reboot").is_empty());
    }

    // `?` lists commands from one letter, which an ordinary query never does
    #[test]
    fn question_mark_lists_commands_from_one_letter() {
        let commands = Commands {
            caffeine: true,
            ..Commands::default()
        };

        assert!(
            commands
                .find_any("c")
                .iter()
                .any(|answer| answer.title == "Toggle Caffeine"),
            "{:?}",
            commands.find_any("c")
        );

        // the same one-letter query finds nothing through `find`, which keeps FROM = 2
        assert!(commands.find("c").is_empty());

        // a command whose Module is off is never listed
        assert!(commands.find_any("w").is_empty());
    }

    #[test]
    fn snapped_room_fits_exact_integer_rows_and_keeps_reveal_aligned() {
        let step = ROW + ROW_GAP;

        // default largest body (400px) leaves 297px raw room, snapping cleanly to 6 full rows
        let default_avail = geometry::DEFAULT_LARGEST.height - 2.0 * INSET - HEADER_CHROME;
        let default_room = snapped_room(default_avail, ROW);
        assert!(default_room <= default_avail);
        assert_eq!(default_room, 6.0 * ROW + 5.0 * ROW_GAP);
        // 7th row starts strictly past the snapped viewport so it is never clipped mid-row
        assert!(6.0 * step >= default_room);

        // minimum largest body (CALENDAR = 330px) fits exactly `ROWS` (5) full rows
        let least_room = snapped_room(LEAST_LIST, ROW);
        assert!(least_room <= LEAST_LIST);
        assert_eq!(least_room, ROWS as f32 * ROW + (ROWS - 1) as f32 * ROW_GAP);

        // keyboard reveal stays aligned to whole-row steps with `room()`
        let view_room = room();
        let visible = ((view_room + ROW_GAP + 1e-3) / step).floor() as usize;
        assert_eq!(
            view_room,
            visible as f32 * ROW + (visible - 1) as f32 * ROW_GAP
        );
        let layout = Layout::plain(visible + 3);
        let scrolled = layout.reveal(0.0, visible);
        assert!((scrolled - step).abs() < 1e-4);
        assert_eq!(layout.whole(scrolled), (1, visible));
    }
}
