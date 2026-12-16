//! Per-visit search state, selection tracking, action panel state, and display highlight guard.

use std::sync::Mutex;

use kanade_runtime::service::Service;
use kanade_runtime::{Key, single_line};

use super::super::visit::Visited;
use super::actions::{Act, Panel};
use super::layout::{Layout, NOTE, OFFER, ROW_GAP, WHEEL, available_room, snapped_room};
use super::provider::Action;
use super::rank::Found;

/*
 * the query, the selection and the scroll for one visit of the Surface (`IslandService::visit`),
 * so every opening starts empty at the top. Written by input only, never by the view
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Search {
    pub(super) visit: u64,
    pub(super) query: String,
    pub(super) caret: usize,
    pub(super) anchor: Option<usize>,
    pub(super) dragging: bool,
    pub(super) query_scroll: f32,

    // in the answers the query finds
    pub(super) selected: usize,
    // A background refresh can insert a file above the row the user chose.
    pub(super) selected_action: Option<Action>,

    // how far the rows scrolled, in pixels
    pub(super) offset: f32,

    pub(super) pressing: Pressing,

    // the actions `Ctrl+K` opened over the selected answer, none while the list shows
    pub(super) panel: Option<Panel>,
    pub(super) panel_generation: u64,

    // where the panel's ring is, and how far its rows scrolled
    pub(super) chosen: usize,
    pub(super) panel_offset: f32,

    // a pin or unpin the settings file refused, with why, said under the panel's rows
    pub(super) note: Option<String>,
}

/*
 * a copy or a wallpaper, from its press until it is done or failed, of the answer pressed; so the
 * row of that answer says it failed, whichever is selected by then
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) enum Pressing {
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
pub(super) enum Intent {
    Idle,
    Selected,
    At(usize),
    Offer,
    Panel,
    Paste,
    Copy,
}

// Keep the last highlight outside Search so drawing never triggers a service update.
pub(super) static DISPLAYED: Mutex<Option<Highlight>> = Mutex::new(None);

pub(super) enum Highlight {
    List(ListHighlight),
    Panel {
        visit: u64,
        query: String,
        generation: u64,
        offers: Vec<Option<Act>>,
    },
}

pub(super) struct ListHighlight {
    pub(super) visit: u64,
    pub(super) query: String,
    pub(super) action: Action,
    pub(super) numbered: Vec<Action>,
}

impl Highlight {
    pub(super) fn shown(search: &Search, found: &Found) -> Option<Self> {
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
    pub(super) fn selection(&self) -> Option<std::ops::Range<usize>> {
        let anchor = self.anchor?;
        (anchor != self.caret).then_some(anchor.min(self.caret)..anchor.max(self.caret))
    }

    pub(super) fn delete_selection(&mut self) -> bool {
        let selection = self.selection();
        self.anchor = None;
        let Some(range) = selection else { return false };
        self.caret = range.start;
        self.query.drain(range);
        true
    }

    pub(super) fn drag_query(&mut self, at: usize, scroll: f32) {
        if !self.dragging {
            self.anchor = Some(at);
            self.dragging = true;
        }
        self.caret = at;
        self.query_scroll = scroll;
    }

    // what its row says when pressing `action` failed, none when it did not
    pub(super) fn failed(&self, action: &Action) -> Option<String> {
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
            Action::Run(_) | Action::Chain(_) => Some(why.clone()),
            Action::Launch(..) | Action::Perform(..) => Some(format!("Not launched: {why}")),
            Action::Focus(_) | Action::Choose(_) => None,
        }
    }

    // starts one press for this visit unless another press is still in flight
    pub(super) fn press_waiting(&mut self, visit: u64, action: Action) -> bool {
        if self.visit != visit || matches!(self.pressing, Pressing::Waiting(_)) {
            return false;
        }

        self.pressing = Pressing::Waiting(action);
        true
    }

    // `Failed` is shown by the selected result until the next key
    pub(super) fn press_failed(&mut self, visit: u64, action: Action, why: String) {
        if self.visit == visit
            && matches!(&self.pressing, Pressing::Waiting(waiting) if *waiting == action)
        {
            self.pressing = Pressing::Failed(action, why);
        }
    }

    // an `action` that opens another Surface was refused, for `why`; nothing once the visit is over
    pub(super) fn open_refused(&mut self, visit: u64, action: Action, why: &str) {
        if self.visit == visit {
            self.pressing = Pressing::Failed(action, String::from(why));
        }
    }

    /*
     * the search after a key and what it asks for, none when the key is not for the Launcher;
     * `layout` is what the query finds before the key
     */
    pub(super) fn step(mut self, key: Key, layout: &Layout) -> Option<(Search, Intent)> {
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
            Key::Shortcut('s') if super::choose::of(self.visit).is_none() => {
                self.query = super::local::Scope::next(&self.query);
                self.caret = self.query.len();
                self.anchor = None;
                self.dragging = false;
                self.query_scroll = 0.0;
                self.selected_action = None;
                self.selected = 0;
                self.offset = 0.0;
                Some((self, Intent::Idle))
            }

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
    pub(super) fn opened(mut self, layout: &Layout) -> Option<(Search, Intent)> {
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
    pub(super) fn stepped_panel(mut self, key: Key) -> Option<(Search, Intent)> {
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
    pub(super) fn pasted(mut self, text: &str) -> Option<Search> {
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

    pub(super) fn open_panel(&mut self, panel: Panel) {
        self.panel_generation = self.panel_generation.wrapping_add(1);
        self.panel = Some(panel);
        self.chosen = 0;
        self.panel_offset = 0.0;
    }

    // the actions closed, the selection where it was
    pub(super) fn closed(&mut self) {
        self.panel = None;
        self.chosen = 0;
        self.panel_offset = 0.0;
    }

    // the rows of the actions as tall as they ask, before the room caps them
    pub(super) fn offers(&self) -> f32 {
        let rows = self.panel.as_ref().map_or(0, |panel| panel.offers.len());

        (rows as f32 * (OFFER + ROW_GAP) - ROW_GAP).max(0.0)
    }

    // the room the rows scroll in: snapped to whole offer rows within what the note leaves
    pub(super) fn panel_room(&self) -> f32 {
        snapped_room((available_room() - self.note_room()).max(OFFER), OFFER)
    }

    // what a note under the rows takes, none while there is nothing to say
    pub(super) fn note_room(&self) -> f32 {
        match self.note.is_some() {
            true => NOTE + ROW_GAP,
            false => 0.0,
        }
    }

    // how far the rows can scroll: none while they fit
    pub(super) fn panel_most(&self) -> f32 {
        (self.offers() - self.panel_room()).max(0.0)
    }

    // the rows as tall as they show, scrolling once they reach past the room
    pub(super) fn panel_listed(&self) -> f32 {
        self.offers().min(self.panel_room())
    }

    // the least scroll from the one now that shows the row at `at` whole
    pub(super) fn reveal_offer(&self, at: usize) -> f32 {
        let top = at as f32 * (OFFER + ROW_GAP);

        self.panel_offset
            .min(top)
            .max(top + OFFER - self.panel_room())
            .clamp(0.0, self.panel_most())
    }

    // the rows scrolled by the wheel, the ring left where it is
    pub(super) fn scrolled_offers(mut self, lines: f32) -> Search {
        self.panel_offset = (self.panel_offset + lines * WHEEL).clamp(0.0, self.panel_most());

        self
    }

    // scrolled by the wheel, the selection kept on a row that shows whole
    pub(super) fn wheel(mut self, lines: f32, layout: &Layout) -> Search {
        let most = layout.most();

        self.offset = (self.offset.clamp(0.0, most) + lines * WHEEL).clamp(0.0, most);

        let (first, last) = layout.whole(self.offset);
        self.selected = self.selected.clamp(first, last);

        self
    }

    pub(super) fn displayed_offer(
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

    pub(super) fn guarded_intent(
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

    pub(super) fn follow_selection(mut self, found: &Found, layout: &Layout) -> Self {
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
    pub(super) fn bounded(mut self, layout: &Layout) -> Search {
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
