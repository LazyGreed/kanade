//! The Clipboard Surface: the clipboard history, newest first, searched as it is typed.
//! It opens only from IPC or a keybind, so it always holds the keyboard, like the Launcher: typing
//! searches, the arrow keys move a ring over each entry, its pin, its delete and the footer, and Enter
//! presses what the ring is on. Pressing an entry copies it and closes the island once it is on the
//! clipboard, or says it was not copied; pressing its pin pins it, or unpins it. It says
//! when the history is empty and when nothing matches. Text shows as its first words; an image as
//! a thumbnail, once its preview is written to tmpfs (`sources::clipboard::preview`), else its kind
//! and size. Only the pins are kept across restarts; the rest of the history never leaves
//! memory.

mod picture;
mod transform;
use picture::Edit;
use transform::Transform;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Image, ImageState, Key, Padding, Parent, Rectangle, Row, Scroll, Size,
    SpaceBetween, Stack, Start, Text, Widget, children,
};
use kanade_runtime::{
    MutexExt,
    service::{self, Service},
};

use crate::icon::Icon;
use crate::island::activity::{
    Activity, Detail, Ended, Id, Interrupt, Job, Kind, Lifetime, Priority, Scope,
};
use crate::island::geometry;
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::sources::clipboard::{self, Clipboard, Content, Entry, PIN_BYTES, PINS, pins, preview};
use crate::theme::space::{INSET, TARGET};
use crate::theme::{self, DISABLED, radius};
use crate::view;

use super::visit::Visited;
use super::{Outline, RING, confirm, store};

// the content's width, which every row fills, as wide as the largest body (`island.width`)
fn width() -> f32 {
    view::largest().width - 2.0 * INSET
}

const FIELD: f32 = 44.0;
const FOOTER: f32 = 28.0;
const GAP: f32 = 12.0;

// what the rows scroll in, as tall as the largest body (`island.height`) leaves
fn room() -> f32 {
    view::largest().height - 2.0 * INSET - FIELD - FOOTER - 2.0 * GAP
}

// what a state, as an empty history, takes of the list
const STATE: f32 = 120.0;

// `ROWS` at a time in the least largest body, more in a taller one
const LEAST_LIST: f32 = geometry::CALENDAR.height - 2.0 * INSET - FIELD - FOOTER - 2.0 * GAP;

const ROWS: usize = 4;
const ROW_GAP: f32 = 6.0;
const ROW: f32 = (LEAST_LIST - (ROWS - 1) as f32 * ROW_GAP) / ROWS as f32;
const ROW_INSET: f32 = 8.0;

// a row's mark, a kind icon or a picture's thumbnail, and the thumbnail's corners
const ICON: f32 = 32.0;
const ICON_GAP: f32 = 12.0;
const THUMB_RADIUS: f32 = 6.0;

// the pixels a thumbnail is kept at per point, as the Wallpapers' tiles
const SCALE: f32 = 2.0;

// the most of a text a row shows; it is elided to its width anyway
const PREVIEW: usize = 200;

// pixels per wheel line
const WHEEL: f32 = 40.0;

// what Clear all is held as, and how wide its pill is
const CLEAR: &str = "clipboard clear";
const PILL: f32 = 96.0;

/*
 * the query, the ring and the scroll for one visit of the Surface (`IslandService::visit`), so every
 * opening starts empty at the top. Written by input only, never by the view
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Search {
    visit: u64,
    query: String,
    pinned_only: bool,
    collection: Option<String>,
    panel: Panel,

    // in the entries the query finds
    selected: usize,

    // The action selected within the row.
    stop: Stop,

    // the ring is on Reset search or Clear all, below the rows
    footer: bool,

    // how far the rows scrolled, in pixels
    offset: f32,

    copying: Copying,

    // a pin was refused, the pins being at their cap; said until the next key
    full: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
enum Panel {
    #[default]
    List,
    Collection(u64, String),
    Image(u64, Edit),
    Studio(u64, Transform),
}

// the ring's stops on an entry, in the order Right and Tab go
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Stop {
    #[default]
    Entry,
    Pin,
    Collection,
    Delete,
}

impl Stop {
    fn next(self) -> Stop {
        match self {
            Stop::Entry => Stop::Pin,
            Stop::Pin => Stop::Collection,
            Stop::Collection | Stop::Delete => Stop::Delete,
        }
    }

    fn previous(self) -> Stop {
        match self {
            Stop::Entry | Stop::Pin => Stop::Entry,
            Stop::Collection => Stop::Pin,
            Stop::Delete => Stop::Collection,
        }
    }
}

// an entry's copy, from its press until it is on the clipboard or failed
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Copying {
    #[default]
    Idle,
    Waiting,
    Failed,
}

impl Service for Search {
    fn new() -> Self {
        Search::default()
    }

    fn listen() {}
}

// what the ring presses; a copy holds the entry as it was pressed, which the history may drop meanwhile
#[derive(Debug, Clone, PartialEq, Eq)]
enum Press {
    Copy(Content),
    Studio(u64),

    // pins the entry, or unpins it if it is
    Pin(u64),
    Collection(u64),
    Save(u64, String),
    Image(u64, Edit),
    Remove(u64),
    Clear,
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
    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn footer_enabled(&self, unpinned: bool) -> bool {
        self.searching() || (!self.pinned_only && unpinned)
    }

    fn reset_query(mut self) -> Self {
        self.query.clear();
        self.reset()
    }

    /*
     * the search after a key and whether it presses what the ring is on, none when the key is not
     * for the Surface. `count` is how many entries the query finds and `any` whether the footer
     * has an action before the key. Space types, as in the Launcher, so
     * only Enter presses
     */
    fn step(mut self, key: Key, count: usize, any: bool) -> Option<(Search, bool)> {
        let last = count.saturating_sub(1);

        match key {
            Key::Shortcut('f') => return Some((self.filtered(), false)),
            Key::Character(letter) => return Some((self.typed(Some(letter)), false)),
            Key::Space => return Some((self.typed(Some(' ')), false)),
            Key::Backspace => return Some((self.typed(None), false)),
            Key::Enter => {
                let presses = if self.footer { any } else { count > 0 };

                return Some((self, presses));
            }
            Key::Shortcut('p' | 'g') if !self.footer && count > 0 => {
                self.stop = if key == Key::Shortcut('p') {
                    Stop::Pin
                } else {
                    Stop::Collection
                };
                return Some((self, true));
            }
            Key::PageUp | Key::PageDown => {
                let page = whole(0.0, count).1.max(1);
                self.selected = if key == Key::PageUp {
                    self.selected.saturating_sub(page)
                } else {
                    (self.selected + page).min(last)
                };
                self.footer = false;
            }
            Key::Up if self.footer && count > 0 => {
                self.footer = false;
                self.selected = last;
            }
            Key::Up => self.selected = self.selected.saturating_sub(1),
            Key::Down if self.footer => {}
            Key::Down if self.selected < last => self.selected += 1,
            Key::Down => self.footer = any,
            Key::Left if !self.footer => self.stop = self.stop.previous(),
            Key::Right if !self.footer && count > 0 => self.stop = self.stop.next(),
            Key::Left | Key::Right => {}
            Key::BackTab if self.footer && count > 0 => {
                self.footer = false;
                self.selected = last;
                self.stop = Stop::Delete;
            }
            Key::BackTab if self.stop != Stop::Entry => self.stop = self.stop.previous(),
            Key::BackTab if self.selected > 0 => {
                self.selected -= 1;
                self.stop = Stop::Delete;
            }
            Key::BackTab if any => self.footer = true,
            Key::BackTab => {
                self.selected = last;
                self.stop = Stop::Delete;
            }
            Key::Tab if self.footer => {
                self.footer = false;
                self.selected = 0;
                self.stop = Stop::Entry;
            }
            Key::Tab if self.stop != Stop::Delete && count > 0 => self.stop = self.stop.next(),
            Key::Tab if self.selected < last => {
                self.selected += 1;
                self.stop = Stop::Entry;
            }
            Key::Tab => {
                self.footer = any;
                if !any {
                    self.selected = 0;
                }
                self.stop = Stop::Entry;
            }
            Key::Home => {
                self.footer = false;
                self.selected = 0;
            }
            Key::End => {
                self.footer = false;
                self.selected = last;
            }
            _ => return None,
        }

        if !self.footer {
            self.offset = reveal(self.offset.clamp(0.0, most(count)), self.selected);
        }

        Some((self, false))
    }

    fn input(mut self, key: Key, entries: &[Entry]) -> Option<(Self, Option<Press>)> {
        match &mut self.panel {
            Panel::Collection(id, name) => {
                let mut press = None;
                match key {
                    Key::Shortcut('g') => self.panel = Panel::List,
                    Key::Enter => press = Some(Press::Save(*id, name.trim().to_owned())),
                    Key::Backspace => {
                        name.pop();
                    }
                    Key::Space if name.len() < pins::NAME_BYTES => name.push(' '),
                    Key::Character(c)
                        if !c.is_control() && name.len() + c.len_utf8() <= pins::NAME_BYTES =>
                    {
                        name.push(c)
                    }
                    _ => {}
                }
                return Some((self, press));
            }
            Panel::Studio(id, mode) => {
                let mut press = None;
                match key {
                    Key::Backspace | Key::Shortcut('t') => self.panel = Panel::List,
                    Key::Right | Key::Tab => *mode = mode.cycle(true),
                    Key::Left | Key::BackTab => *mode = mode.cycle(false),
                    Key::Enter => {
                        press = entries
                            .iter()
                            .find(|entry| entry.id == *id)
                            .and_then(|entry| transformed(entry, *mode).ok())
                            .map(|text| Press::Copy(Content::Text(text)));
                    }
                    _ => {}
                }
                return Some((self, press));
            }
            Panel::Image(id, mode) => {
                let entry = entries.iter().find(|e| e.id == *id);
                let mut press = None;
                match key {
                    Key::Backspace | Key::Shortcut('i' | 't') => self.panel = Panel::List,
                    Key::Shortcut('g') if entry.is_some() => press = Some(Press::Collection(*id)),
                    Key::Enter => {
                        press = entry.and_then(|e| picture::copy(e, *mode)).map(Press::Copy)
                    }
                    Key::Right | Key::Tab | Key::Left | Key::BackTab
                        if entry.is_some_and(picture::supported) =>
                    {
                        *mode = mode.cycle(matches!(key, Key::Right | Key::Tab));
                    }
                    Key::Left => self.panel = Panel::List,
                    _ => {}
                }
                return Some((self, press));
            }
            Panel::List => {}
        }
        if key == Key::Shortcut('n') {
            return Some((
                self.next_collection(&collections(entries, &pins::names())),
                None,
            ));
        }
        let any = self.footer_enabled(entries.iter().any(|entry| !entry.pinned));
        let found = self.results(entries);
        let search = self.bounded(found.len(), any);
        if matches!(key, Key::Shortcut('i' | 't')) {
            let press = found
                .get(search.selected)
                .map(|&at| &entries[at])
                .filter(|_| !search.footer)
                .and_then(|entry| match (key, &entry.content) {
                    (Key::Shortcut('i'), Content::Image { .. }) => {
                        Some(Press::Image(entry.id, Edit::Original))
                    }
                    (Key::Shortcut('t'), Content::Image { .. }) if picture::supported(entry) => {
                        Some(Press::Image(entry.id, Edit::Rotate))
                    }
                    (Key::Shortcut('t'), Content::Text(_)) => Some(Press::Studio(entry.id)),
                    _ => None,
                });
            return Some((search, press));
        }
        let (search, presses) = search.step(key, found.len(), any)?;
        if presses && search.footer && search.searching() {
            return Some((search.reset_query(), None));
        }
        let press = presses
            .then(|| search.press(entries, &found, any))
            .flatten();
        Some((search, press))
    }

    fn filtered(mut self) -> Self {
        self.collection = None;
        self.pinned_only = !self.pinned_only;
        self.reset()
    }

    // a letter typed, or the last one erased; a new query finds new entries, so it starts at the top
    fn typed(mut self, letter: Option<char>) -> Search {
        match letter {
            Some(letter) => self.query.push(letter),
            None => {
                self.query.pop();
            }
        }

        self.reset()
    }

    fn reset(mut self) -> Self {
        self.selected = 0;
        self.stop = Stop::Entry;
        self.footer = false;
        self.offset = 0.0;

        self
    }

    // scrolled by the wheel, the selection kept on a row that shows whole
    fn wheel(mut self, lines: f32, count: usize) -> Search {
        let most = most(count);

        self.offset = (self.offset.clamp(0.0, most) + lines * WHEEL).clamp(0.0, most);

        let (first, last) = whole(self.offset, count);
        self.selected = self.selected.clamp(first, last);

        self
    }

    /*
     * fewer entries leave the selection on the last row, and a disabled footer loses the ring
     */
    fn bounded(mut self, count: usize, any: bool) -> Search {
        self.selected = self.selected.min(count.saturating_sub(1));

        if count == 0 {
            self.stop = Stop::Entry;
        }

        self.footer = self.footer && any;
        self.offset = self.offset.clamp(0.0, most(count));

        self
    }

    /*
     * the ring on the entry `id` among the entries found, at its pin: a pin or an unpin moves the
     * entry (to the top of the pins, or of the rest), and the ring goes with it. Where it is no
     * longer found, the ring stays on the entry at its place, or the last
     */
    fn following(mut self, entries: &[Entry], found: &[usize], id: u64) -> Search {
        match found.iter().position(|&at| entries[at].id == id) {
            Some(at) => {
                self.selected = at;
                self.stop = Stop::Pin;
                self.footer = false;
                self.offset = reveal(self.offset.clamp(0.0, most(found.len())), at);
            }
            None => {
                self.selected = self.selected.min(found.len().saturating_sub(1));
                self.stop = Stop::Entry;
                self.offset = self.offset.clamp(0.0, most(found.len()));
            }
        }

        self
    }

    // what Enter presses, from the entries the query finds; Clear all is held to act, and `any` is
    // whether there is anything for it to clear
    fn press(&self, entries: &[Entry], found: &[usize], any: bool) -> Option<Press> {
        if self.footer {
            return any.then_some(Press::Clear);
        }

        // the one pressed is copied, as the history may drop it before the copy runs; no other is
        let entry = entries.get(*found.get(self.selected)?)?;

        Some(match self.stop {
            Stop::Entry => Press::Copy(entry.content.clone()),
            Stop::Pin => Press::Pin(entry.id),
            Stop::Collection => Press::Collection(entry.id),
            Stop::Delete => Press::Remove(entry.id),
        })
    }
}

// how far `count` rows can scroll: none while they fit
fn most(count: usize) -> f32 {
    (content(count) - room()).max(0.0)
}

fn content(count: usize) -> f32 {
    count as f32 * ROW + count.saturating_sub(1) as f32 * ROW_GAP
}

// how tall `count` entries found ask the body to be, or a state for none; the island caps it
fn asks(count: usize) -> f32 {
    let list = if count == 0 { STATE } else { content(count) };

    2.0 * INSET + FIELD + list + FOOTER + 2.0 * GAP
}

// the list as tall as its rows, scrolling once they reach past the room
fn listed(count: usize) -> f32 {
    content(count).min(room())
}

/*
 * tells the island how tall the Clipboard asks to be: a new visit lists the whole history, the one
 * open what its query found. After each change of the history or the search, never from a view
 */
pub fn fit() {
    let _ordered = super::fitting();
    let visit = IslandService::read().visit();

    let (fresh, open) = {
        // borrowed, so a history of pictures is not copied to count it
        let clipboard = Clipboard::read();
        let entries = clipboard.entries();
        let search = Search::read().of(visit);

        if !matches!(search.panel, Panel::Studio(id, _) if entries.iter().any(|entry| entry.id == id))
        {
            MEMO.locked().studio = None;
        }
        if !matches!(search.panel, Panel::Image(id, mode) if mode != Edit::Original && entries.iter().any(|e| e.id == id))
        {
            picture::clear();
        }
        (
            asks(entries.len()),
            match search.panel {
                Panel::Image(..) => view::largest().height,
                Panel::Studio(..) => 2.0 * INSET + STATE + 2.0 * (TARGET + GAP),
                Panel::Collection(..) => 2.0 * INSET + STATE + FIELD + 2.0 * GAP + TARGET,
                Panel::List => asks(search.results(entries).len()),
            },
        )
    };

    super::ask(Surface::Clipboard, fresh, Some((visit, open)));
}

// at start: the body follows the history and the search from now on
pub fn start() {
    service::watch::<Clipboard>(fit);
    service::watch::<Search>(fit);
    fit();
}

fn top(row: usize) -> f32 {
    row as f32 * (ROW + ROW_GAP)
}

// the least scroll from `offset` that shows `row` whole
fn reveal(offset: f32, row: usize) -> f32 {
    let top = top(row);

    offset.min(top).max(top + ROW - room())
}

// the rows any part of shows at `offset`, as a range; only these are built
fn shown(offset: f32, count: usize) -> (usize, usize) {
    let step = ROW + ROW_GAP;
    let first = (offset / step).floor() as usize;
    let end = ((offset + room()) / step).ceil() as usize;

    (first.min(count), end.min(count))
}

// the first and last rows that show whole at `offset`
fn whole(offset: f32, count: usize) -> (usize, usize) {
    let step = ROW + ROW_GAP;
    let first = (offset / step).ceil() as usize;
    let last = ((offset + room() + ROW_GAP) / step).floor() as usize;

    (
        first.min(count.saturating_sub(1)),
        last.saturating_sub(1).min(count.saturating_sub(1)),
    )
}

/*
 * whether an entry answers the query: every word of it, in any case, somewhere in the text, or in
 * an image's kind ("image png"). A query of only spaces finds every entry
 */
pub(super) fn matches(content: &Content, query: &str) -> bool {
    match content {
        Content::Text(text) => query.split_whitespace().all(|term| contains(text, term)),
        Content::Image { mime, .. } => {
            let kind = format!("image {}", mime.trim_start_matches("image/"));

            query.split_whitespace().all(|term| contains(&kind, term))
        }
    }
}

/*
 * whether `text` holds `term` in any case; a text may be megabytes, so an ASCII term, the usual
 * one, is found without lowering a copy of it
 */
fn contains(text: &str, term: &str) -> bool {
    if !term.is_ascii() {
        return text.to_lowercase().contains(&term.to_lowercase());
    }

    let term = term.as_bytes();

    text.as_bytes()
        .windows(term.len())
        .any(|window| window.eq_ignore_ascii_case(term))
}

fn matches_entry(entry: &Entry, query: &str, names: &pins::Names) -> bool {
    match names.get(&entry.id).filter(|_| entry.pinned) {
        Some(name) => query
            .split_whitespace()
            .all(|word| contains(name, word) || matches(&entry.content, word)),
        None => matches(&entry.content, query),
    }
}

fn collections(entries: &[Entry], names: &pins::Names) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for entry in entries.iter().filter(|e| e.pinned) {
        if let Some(name) = names.get(&entry.id) {
            *counts.entry(name.clone()).or_default() += 1;
        }
    }
    counts
}

impl Search {
    fn drop_empty_collection(&mut self, counts: &BTreeMap<String, usize>) {
        if self
            .collection
            .as_ref()
            .is_some_and(|name| !counts.contains_key(name))
        {
            self.collection = None;
        }
    }

    fn next_collection(mut self, counts: &BTreeMap<String, usize>) -> Self {
        self.collection = counts
            .keys()
            .find(|name| {
                self.collection
                    .as_ref()
                    .is_none_or(|current| *name > current)
            })
            .cloned();
        self.pinned_only = true;
        self.reset()
    }

    fn results(&self, entries: &[Entry]) -> Vec<usize> {
        self.results_in(entries, &pins::names())
    }

    fn results_in(&self, entries: &[Entry], names: &pins::Names) -> Vec<usize> {
        let mut found = found_at(entries, &self.query);
        if self.pinned_only {
            found.retain(|&at| entries[at].pinned);
            if let Some(name) = &self.collection
                && collections(entries, names).contains_key(name)
            {
                found.retain(|&at| names.get(&entries[at].id) == Some(name));
            }
        }
        found
    }
}

/*
 * what a search last found, so the view, which runs every frame of a morph, searches again only
 * when the query or the history changed, and what each entry shows, by id, as an entry never changes
 */
#[derive(Default)]
struct Memo {
    query: String,
    ids: Vec<u64>,
    names: pins::Names,
    found: Vec<usize>,
    rows: HashMap<u64, Summary>,
    studio: Option<StudioPreview>,
}

struct StudioPreview {
    id: u64,
    mode: Transform,
    rules: Option<String>,
    result: Result<Arc<str>, &'static str>,
}

fn transformed(entry: &Entry, mode: Transform) -> Result<Arc<str>, &'static str> {
    let Content::Text(text) = &entry.content else {
        return Err("Select text");
    };
    let config = crate::config::get();
    let rules = config.clipboard_exclude.as_deref();
    studio_result(entry.id, text, mode, rules)
}

fn studio_result(
    id: u64,
    text: &str,
    mode: Transform,
    rules: Option<&str>,
) -> Result<Arc<str>, &'static str> {
    if let Some(preview) = &MEMO.locked().studio
        && preview.id == id
        && preview.mode == mode
        && preview.rules.as_deref() == rules
    {
        return preview.result.clone();
    }
    let result = mode.apply(text, clipboard::ENTRY_BYTES).and_then(|text| {
        let text: Arc<str> = text.into();
        if Content::Text(text.clone()).excluded(rules) {
            Err("Blocked by clipboard exclusions")
        } else {
            Ok(text)
        }
    });
    MEMO.locked().studio = Some(StudioPreview {
        id,
        mode,
        rules: rules.map(str::to_owned),
        result: result.clone(),
    });
    result
}

static MEMO: LazyLock<Mutex<Memo>> = LazyLock::new(Mutex::default);

pub(super) fn clear_cache() {
    picture::clear();
    *MEMO.locked() = Memo::default();
}

// tests that read the one memo take turns
#[cfg(test)]
pub(super) static MEMO_TURN: Mutex<()> = Mutex::new(());

/*
 * where in `entries` the query finds them, scanned again only when the query or the history
 * changed: the Launcher asks on every redraw, and a history holds up to 64 MiB
 */
pub(super) fn found_at(entries: &[Entry], query: &str) -> Vec<usize> {
    let names = pins::names();
    let mut memo = MEMO.locked();

    let same = memo.query == query
        && memo.names == names
        && memo.ids.len() == entries.len()
        && memo
            .ids
            .iter()
            .zip(entries)
            .all(|(id, entry)| *id == entry.id);

    if !same {
        memo.query = query.to_owned();
        memo.ids = entries.iter().map(|entry| entry.id).collect();
        memo.names = names;
        memo.found = (0..entries.len())
            .filter(|&at| matches_entry(&entries[at], query, &memo.names))
            .collect();

        // what the history forgot is never shown again
        let ids: HashSet<u64> = memo.ids.iter().copied().collect();
        memo.rows.retain(|id, _| ids.contains(id));
    }

    memo.found.clone()
}

// what a row says about its entry
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Summary {
    pub(super) title: String,
    pub(super) detail: String,

    // the title says what the entry is rather than showing it, like "Image"
    named: bool,
}

pub(super) fn summary(entry: &Entry) -> Summary {
    let mut memo = MEMO.locked();

    memo.rows
        .entry(entry.id)
        .or_insert_with(|| summarize(&entry.content))
        .clone()
}

/*
 * text as its first words, its whitespace one space, and what it is: a link or file, else how many lines or
 * characters it has; an
 * image as its kind and size
 */
fn summarize(content: &Content) -> Summary {
    match content {
        Content::Text(text) => {
            let mut title = String::new();

            for word in text.split_whitespace() {
                if title.chars().count() >= PREVIEW {
                    break;
                }

                if !title.is_empty() {
                    title.push(' ');
                }

                title.extend(word.chars().take(PREVIEW));
            }

            let lines = text.lines().count();
            let trimmed = text.trim();
            let one = !trimmed.contains(char::is_whitespace);

            let detail = if lines > 1 {
                format!("{lines} lines")
            } else if one && trimmed.starts_with("file://") {
                String::from("File")
            } else if one && (trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
                String::from("Link")
            } else {
                plural(text.chars().count(), "character")
            };

            if title.is_empty() {
                Summary {
                    title: String::from("Blank text"),
                    detail,
                    named: true,
                }
            } else {
                Summary {
                    title,
                    detail,
                    named: false,
                }
            }
        }
        Content::Image { mime, bytes } => {
            let kind = mime.trim_start_matches("image/");
            let kind = kind.split(['+', ';']).next().unwrap_or(kind);

            Summary {
                title: String::from("Image"),
                detail: format!("{}, {}", kind.to_uppercase(), size(bytes.len())),
                named: true,
            }
        }
    }
}

fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

// in decimal units, like the file managers
fn size(bytes: usize) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.1} kB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

// the view's own read of the visit, so this never reads IslandService again
pub fn surface(monitor: &str, visit: u64) -> Rectangle {
    // the history is borrowed for the whole draw: an entry may hold 16 MiB, and the view only reads
    let clipboard = Clipboard::read();
    let entries = clipboard.entries();
    let search = Search::read().of(visit);
    if search.panel != Panel::List {
        return panel(monitor, entries, &search);
    }
    let found = search.results(entries);
    let pinned = entries.iter().filter(|entry| entry.pinned).count();
    let search = {
        let any = search.footer_enabled(entries.len() > pinned);
        search.bounded(found.len(), any)
    };

    let list: Box<dyn Widget> = if entries.is_empty() {
        Box::new(state("Clipboard is empty", ""))
    } else if search.pinned_only && pinned == 0 {
        Box::new(state("No pins yet", "Switch to all entries to pin a copy"))
    } else if found.is_empty() {
        Box::new(state(
            "No matching entries",
            &format!("Nothing found for \u{201c}{}\u{201d}", search.query.trim()),
        ))
    } else {
        Box::new(list(monitor, entries, &found, &search))
    };

    let shape = view::largest();

    let counts = collections(entries, &pins::names());
    let mut header = children![
        super::search::field(
            Icon::Search,
            &search.query,
            if search.pinned_only {
                "Search pins"
            } else {
                "Search clipboard"
            },
            width() - PILL - GAP - if counts.is_empty() { 0.0 } else { 140.0 + GAP }
        ),
        button(
            if search.pinned_only {
                "All entries"
            } else {
                "Pins only"
            },
            move || {
                let search = Search::read().of(visit);
                store(search.filtered());
            }
        ),
    ];
    if !counts.is_empty() {
        let (name, count) = search
            .collection
            .as_ref()
            .and_then(|name| counts.get(name).map(|n| (name.as_str(), *n)))
            .unwrap_or(("Collections", counts.len()));
        header.push(Box::new(
            Rectangle::new()
                .width(140.0)
                .height(TARGET)
                .radius(theme::panel_radius(TARGET / 2.0))
                .fill(theme::island().surface_container)
                .cursor(Cursor::Pointer)
                .align_child(Center, Center)
                .semantics(|| {
                    Semantics::new(Role::Button, "Next collection")
                        .content(format!("{name} ({count})"))
                })
                .child(
                    Row::new(children![
                        Text::new(name)
                            .size(theme::text::LABEL_SMALL)
                            .color(theme::island().on_surface)
                            .elide(),
                        Text::new(format!("({count}) ›"))
                            .size(theme::text::LABEL_SMALL)
                            .color(theme::island().on_surface),
                    ])
                    .width(120.0)
                    .align(Center)
                    .gap(4.0),
                )
                .on_click(super::on_left(move || {
                    let search = Search::read().of(visit);
                    store(search.next_collection(&counts));
                })),
        ));
    }
    let sections = vec![
        Box::new(view::rise(0, Row::new(header).gap(GAP).align(Center))) as Box<dyn Widget>,
        Box::new(view::rise(1, list)),
        Box::new(view::rise(
            2,
            footer(&search, found.len(), entries.len(), pinned),
        )),
    ];

    Rectangle::new()
        .width(shape.width)
        .height(shape.height)
        .padding(INSET)
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::Region, "clipboard"))
        .child(Column::new(sections).width(width()).gap(GAP))
}

fn button(label: &'static str, click: impl Fn() + 'static) -> Rectangle {
    sized_button(label, TARGET, click)
}

fn sized_button(label: &'static str, height: f32, click: impl Fn() + 'static) -> Rectangle {
    Rectangle::new()
        .width(PILL)
        .height(height)
        .radius(theme::panel_radius(height / 2.0))
        .fill(theme::island().surface_container)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, label))
        .on_click(super::on_left(click))
        .child(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .weight(theme::text::SEMIBOLD)
                .color(theme::island().on_surface),
        )
}

fn back(visit: u64) {
    let search = Search::read().of(visit);
    store(Search {
        panel: Panel::List,
        ..search
    });
}

fn panel(monitor: &str, entries: &[Entry], search: &Search) -> Rectangle {
    let visit = search.visit;
    let id = match search.panel {
        Panel::Image(id, _) | Panel::Collection(id, _) | Panel::Studio(id, _) => id,
        Panel::List => unreachable!(),
    };
    let entry = entries.iter().find(|entry| entry.id == id);
    let monitor = monitor.to_owned();
    let mut controls = children![button("Back", move || back(visit))];
    let mut body: Vec<Box<dyn Widget>> = Vec::new();
    match (&search.panel, entry) {
        (Panel::Collection(_, name), Some(entry)) => {
            let hint = if entry.pinned {
                "Empty name keeps the pin outside collections"
            } else {
                "Saving pins this entry"
            };
            body.push(Box::new(state("Collection", hint)));
            body.push(Box::new(super::search::field(
                Icon::Folder,
                name,
                "Collection name",
                width(),
            )));
            let name = name.clone();
            controls.push(Box::new(button("Save", move || {
                run(&monitor, visit, Press::Save(id, name.clone()))
            })));
        }
        (Panel::Studio(_, mode), Some(entry)) => {
            let choices = Transform::ALL
                .into_iter()
                .map(|choice| {
                    let button = button(choice.label(), move || {
                        let mut search = Search::read().of(visit);
                        if matches!(search.panel, Panel::Studio(current, _) if current == id) {
                            search.panel = Panel::Studio(id, choice);
                            if search.copying == Copying::Failed {
                                search.copying = Copying::Idle;
                            }
                            store(search);
                        }
                    })
                    .border_if(choice == *mode);
                    Box::new(button) as Box<dyn Widget>
                })
                .collect();
            body.push(Box::new(Row::new(choices).gap(GAP)));
            match transformed(entry, *mode) {
                Ok(text) => {
                    let sample: String = text
                        .chars()
                        .take(PREVIEW)
                        .map(|ch| match ch {
                            '\n' => '↵',
                            '\r' => '␍',
                            '\t' => '⇥',
                            c => c,
                        })
                        .collect();
                    body.push(Box::new(state(
                        &format!("{} · {} bytes", mode.label(), text.len()),
                        &sample,
                    )));
                    let mode = *mode;
                    controls.push(Box::new(button("Copy", move || {
                        let search = Search::read().of(visit);
                        if search.panel == Panel::Studio(id, mode) {
                            key(&monitor, Key::Enter);
                        }
                    })));
                    if search.copying == Copying::Failed {
                        controls.push(Box::new(
                            Text::new("Copy failed").color(theme::island().on_surface),
                        ));
                    }
                }
                Err(reason) => body.push(Box::new(state(mode.label(), reason))),
            }
        }
        (Panel::Image(_, mode), Some(entry)) => {
            let mode = *mode;
            let mut h = view::largest().height - 2.0 * INSET - TARGET - GAP;
            if picture::supported(entry) {
                h -= TARGET + GAP;
                let choices = Edit::ALL
                    .into_iter()
                    .map(|choice| {
                        let selected = choice == mode;
                        let button = button(choice.label(), move || {
                            let mut search = Search::read().of(visit);
                            if matches!(search.panel, Panel::Image(current, _) if current == id) {
                                search.panel = Panel::Image(id, choice);
                                if search.copying == Copying::Failed {
                                    search.copying = Copying::Idle;
                                }
                                store(search);
                            }
                        })
                        .semantics(|| {
                            Semantics::new(Role::Button, choice.label()).selected(selected)
                        })
                        .border_if(selected);
                        Box::new(button) as Box<dyn Widget>
                    })
                    .collect();
                body.push(Box::new(Row::new(choices).gap(GAP)));
            }
            let tile = Rectangle::new()
                .width(width())
                .height(h)
                .align_child(Center, Center);
            let mut can_copy = mode == Edit::Original;
            let (tile, status) = if mode == Edit::Original {
                preview::request(entry);
                let image = preview::path(id).map(|path| {
                    Image::contain(path).thumbnail((width() * SCALE) as u32, (h * SCALE) as u32)
                });
                match image {
                    Some(picture) if picture.state() == ImageState::Ready => {
                        (tile.fill(picture), "Original image".to_owned())
                    }
                    Some(picture) if picture.state() == ImageState::Loading => (
                        tile.child(state("Loading preview", "")),
                        "Loading preview".into(),
                    ),
                    _ => (
                        tile.child(state("Preview unavailable", &summary(entry).detail)),
                        "Preview unavailable".into(),
                    ),
                }
            } else {
                match picture::preview(entry, mode) {
                    Some(Ok(output)) => {
                        can_copy = true;
                        let status = format!(
                            "{} PNG, {} by {} pixels",
                            mode.label(),
                            output.bitmap.width(),
                            output.bitmap.height()
                        );
                        (tile.fill(Image::contain_bitmap(output.bitmap)), status)
                    }
                    Some(Err(reason)) => (tile.child(state(mode.label(), reason)), reason.into()),
                    None => (
                        tile.child(state("Preparing preview", mode.label())),
                        "Preparing preview".into(),
                    ),
                }
            };
            body.push(Box::new(tile.semantics(|| {
                Semantics::new(Role::Region, "Image preview").label(status)
            })));
            let target = monitor.clone();
            controls.push(Box::new(button("Collection", move || {
                run(&target, visit, Press::Collection(id))
            })));
            if can_copy {
                controls.push(Box::new(button("Copy", move || {
                    if Search::read().of(visit).panel == Panel::Image(id, mode) {
                        key(&monitor, Key::Enter);
                    }
                })));
            }
            if search.copying == Copying::Failed {
                controls.push(Box::new(
                    Text::new("Copy failed").color(theme::island().on_surface),
                ));
            }
        }
        _ => body.push(Box::new(state("Entry no longer available", ""))),
    }
    body.push(Box::new(Row::new(controls).gap(GAP).align(Center)));
    Rectangle::new()
        .width(view::largest().width)
        .height(view::largest().height)
        .padding(INSET)
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::Region, "clipboard"))
        .child(Column::new(body).width(width()).align(Center).gap(GAP))
}

// what it means, in the middle of where the rows go
fn state(title: &str, detail: &str) -> Rectangle {
    let mut children = children![
        Icon::Clipboard.draw(28.0),
        Text::new(title)
            .size(theme::text::BODY)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD),
    ];

    if !detail.is_empty() {
        let detail = Text::new(detail)
            .size(theme::text::LABEL_SMALL)
            .color(theme::island().on_surface_variant)
            .weight(theme::text::MEDIUM);

        // centred while it fits, elided only when a long query does not, since elided text fills its
        // width
        let detail = match detail.width() {
            Size::Fixed(natural) if natural <= width() => detail,
            _ => detail.elide(),
        };

        children.push(Box::new(detail));
    }

    Rectangle::new()
        .width(width())
        .height(STATE.min(room()))
        .align_child(Center, Center)
        .child(Column::new(children).gap(6.0).align(Center))
}

/*
 * the rows scrolled `offset` down, clipped to the list; a thumb in the inset says where while they
 * do not all fit
 */
fn list(monitor: &str, entries: &[Entry], found: &[usize], search: &Search) -> Stack {
    let most = most(found.len());
    let visual = super::smooth_scroll::visual(
        "clipboard::list",
        search.offset,
        most,
        kanade_runtime::clock::now(),
    );
    let (first, end) = shown(visual, found.len());
    let rows = &found[first..end];

    // only the rows any part of shows get a preview written
    for &at in rows {
        preview::request(&entries[at]);
    }

    let names = pins::names();
    let column = Column::new(
        rows.iter()
            .zip(first..)
            .map(|(&at, index)| {
                let ring = (index == search.selected && !search.footer).then_some(search.stop);

                Box::new(row(
                    monitor,
                    search.visit,
                    &entries[at],
                    ring,
                    names.get(&entries[at].id),
                )) as Box<dyn Widget>
            })
            .collect(),
    )
    .width(width())
    .gap(ROW_GAP);

    let viewport = Rectangle::new()
        .width(width())
        .height(listed(found.len()))
        .clip()
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::List, "entries"))
        .on_scroll(|Scroll { y, .. }| wheel(y))
        .child(
            Rectangle::new()
                .width(width())
                .height(content(end - first))
                .align_child(Start, Start)
                .translate(0.0, top(first) - visual)
                .child(column),
        );

    let mut layers = children![viewport];

    if most > 0.0 {
        let length = (room() * room() / content(found.len())).max(TARGET);
        let at = (room() - length) * visual / most;

        layers.push(Box::new(
            Rectangle::new()
                .width(3.0)
                .height(length)
                .radius(radius::HAIRLINE)
                .fill(theme::island().surface_container_high)
                .translate(width() + 7.0, at),
        ));
    }

    Stack::new(layers)
        .width(width())
        .height(listed(found.len()))
}

/*
 * the entry's kind or thumbnail, what it holds and how much, and a pin and a delete at the end.
 * `ring` is where the ring is when it is on this row: on the entry, its pin or its delete. Pressing
 * the entry copies it
 */
fn row(
    monitor: &str,
    visit: u64,
    entry: &Entry,
    ring: Option<Stop>,
    name: Option<&String>,
) -> Rectangle {
    let mut summary = summary(entry);
    if let Some(name) = name.filter(|_| entry.pinned) {
        summary.detail = format!("{name} · {}", summary.detail);
    }
    let id = entry.id;
    let folder_monitor = monitor.to_owned();
    let mark = if matches!(entry.content, Content::Image { .. }) {
        let monitor = monitor.to_owned();
        mark(entry)
            .cursor(Cursor::Pointer)
            .semantics(|| Semantics::new(Role::Button, "preview"))
            .on_click(super::on_left(move || {
                run(&monitor, visit, Press::Image(id, Edit::Original))
            }))
    } else {
        let monitor = monitor.to_owned();
        mark(entry)
            .cursor(Cursor::Pointer)
            .semantics(|| Semantics::new(Role::Button, "Transform text"))
            .on_click(super::on_left(move || {
                run(&monitor, visit, Press::Studio(id))
            }))
    };

    let title = Text::new(&summary.title)
        .size(theme::text::BODY)
        .color(if summary.named {
            theme::island().on_surface_variant
        } else {
            theme::island().on_surface
        })
        .weight(theme::text::SEMIBOLD)
        .elide();

    if ring.is_some() && (matches!(entry.content, Content::Text(_)) || picture::supported(entry)) {
        summary.detail = format!("Ctrl+T Transform · {}", summary.detail);
    }
    let detail = Text::new(&summary.detail)
        .size(theme::text::LABEL_SMALL)
        .color(theme::island().on_surface_variant)
        .weight(theme::text::MEDIUM)
        .elide();

    let row = Rectangle::new()
        .width(width())
        .height(ROW)
        .radius(theme::panel_radius(radius::ROW))
        .padding(Padding {
            top: 0.0,
            right: ROW_INSET,
            bottom: 0.0,
            left: ROW_INSET,
        })
        .align_child(Start, Center)
        .cursor(Cursor::Pointer)
        .child(
            Row::new(children![
                mark,
                Column::new(children![title, detail]).width(Parent).gap(1.0),
                pin(monitor, visit, entry, ring == Some(Stop::Pin)),
                Rectangle::new()
                    .width(TARGET)
                    .height(TARGET)
                    .radius(TARGET / 2.0)
                    .align_child(Center, Center)
                    .cursor(Cursor::Pointer)
                    .semantics(|| Semantics::new(Role::Button, "collection"))
                    .on_click(super::on_left(move || run(
                        &folder_monitor,
                        visit,
                        Press::Collection(id)
                    )))
                    .child(Icon::Folder.on(20.0, theme::island().on_surface_variant))
                    .border_if(ring == Some(Stop::Collection)),
                delete(entry.id, ring == Some(Stop::Delete)),
            ])
            .width(Parent)
            .gap(ICON_GAP)
            .align(Center),
        );

    let row = if ring.is_some() {
        row.fill(theme::island().surface_container)
    } else {
        row
    };
    let row = row.border_if(ring == Some(Stop::Entry));

    let monitor = monitor.to_owned();
    let entry = entry.clone();

    row.identity(entry.id)
        .semantics(|| Semantics::new(Role::Item, "entry").content(summary.title.as_str()))
        .on_click(super::on_left(move || {
            run(&monitor, visit, Press::Copy(entry.content.clone()));
        }))
}

/*
 * what stands for the entry at the start of its row: the kind's icon, or for a picture its
 * thumbnail once the preview is written and decoded, a quiet tile while it decodes
 */
fn mark(entry: &Entry) -> Rectangle {
    let icon = |kind: Icon| {
        Rectangle::new()
            .width(ICON)
            .height(ICON)
            .align_child(Center, Center)
            .child(kind.on(20.0, theme::island().on_surface_variant))
    };

    let Content::Image { .. } = entry.content else {
        return icon(Icon::Text);
    };

    let Some(path) = preview::path(entry.id) else {
        return icon(Icon::Picture);
    };

    let picture = Image::cover(path).thumbnail((ICON * SCALE) as u32, (ICON * SCALE) as u32);

    let tile = Rectangle::new()
        .width(ICON)
        .height(ICON)
        .radius(THUMB_RADIUS)
        .fill(theme::island().surface_container_high);

    match picture.state() {
        ImageState::Ready => tile.fill(picture),
        ImageState::Loading => tile,
        ImageState::Failed => icon(Icon::Picture),
    }
}

// a round target with a pin, filled while the entry is pinned; pressed to pin it or unpin it
fn pin(monitor: &str, visit: u64, entry: &Entry, ring: bool) -> Rectangle {
    let (id, pinned) = (entry.id, entry.pinned);
    let monitor = monitor.to_owned();

    let (icon, ink) = if pinned {
        (Icon::Pinned, theme::island().on_surface)
    } else {
        (Icon::Pin, theme::island().on_surface_variant)
    };

    Rectangle::new()
        .width(TARGET)
        .height(TARGET)
        .radius(TARGET / 2.0)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, "pin").checked(pinned))
        .on_click(super::on_left(move || {
            run(&monitor, visit, Press::Pin(id));
        }))
        .child(icon.on(20.0, ink))
        .border_if(ring)
}

// a round target with a cross, pressed to forget the entry
fn delete(id: u64, ring: bool) -> Rectangle {
    Rectangle::new()
        .width(TARGET)
        .height(TARGET)
        .radius(TARGET / 2.0)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, "delete"))
        .on_click(super::on_left(move || clipboard::remove(id)))
        .child(Icon::Dismiss.on(20.0, theme::island().on_surface_variant))
        .border_if(ring)
}

fn footer(search: &Search, found: usize, all: usize, pinned: usize) -> Row {
    let count = match all {
        _ if search.copying == Copying::Failed => String::from("The entry was not copied"),
        _ if search.full => format!("Pins are full: at most {PINS}, {} MiB", PIN_BYTES >> 20),
        0 => String::from("0 entries"),
        _ if search.pinned_only => format!("{found} of {pinned} pinned"),
        _ if search.searching() => format!("{found} of {all}"),
        1 if pinned > 0 => String::from("1 entry, pinned"),
        all if pinned > 0 => format!("{all} entries, {pinned} pinned"),
        1 => String::from("1 entry"),
        all => format!("{all} entries"),
    };

    let pill = if search.searching() {
        let visit = search.visit;
        sized_button("Reset search", FOOTER, move || {
            let search = Search::read().of(visit);
            store(search.reset_query());
        })
    } else {
        clear_button(search.visit, search.footer_enabled(all > pinned))
    };
    let pill = if search.footer {
        pill.border(RING, theme::island().on_surface)
    } else {
        pill.border(1.0, theme::island().surface_container_high)
    };

    Row::new(children![
        Text::new(count)
            .size(theme::text::LABEL_SMALL)
            .color(theme::island().on_surface_variant)
            .weight(theme::text::MEDIUM),
        pill,
    ])
    .width(width())
    .height(FOOTER)
    .justify(SpaceBetween)
    .align(Center)
}

// The filter can change between drawing a hold target and its timer firing.
fn clear_history(visit: u64) {
    let search = Search::read().of(visit);
    if !search.searching() && !search.pinned_only && search.panel == Panel::List {
        clipboard::clear();
    }
}

fn clear_button(visit: u64, enabled: bool) -> Rectangle {
    let ink = theme::island().on_surface;

    let label = Rectangle::new()
        .width(PILL)
        .height(FOOTER)
        .align_child(Center, Center)
        .child(
            Text::new("Clear all")
                .size(theme::text::LABEL_SMALL)
                .color(ink)
                .weight(theme::text::SEMIBOLD),
        );

    let pill = Rectangle::new()
        .width(PILL)
        .height(FOOTER)
        .radius(theme::panel_radius(FOOTER / 2.0))
        .clip()
        .child(confirm::behind(
            CLEAR,
            PILL,
            FOOTER,
            theme::signals().critical,
            label,
        ));

    // kept for the hold, so a press by name, which is a tap, clears nothing
    let pill = pill.semantics(|| Semantics::new(Role::Button, "clear").disabled(!enabled));

    if enabled {
        confirm::target(
            pill.cursor(Cursor::Pointer),
            CLEAR,
            Arc::new(move || clear_history(visit)),
        )
    } else {
        pill.opacity(DISABLED)
    }
}

/*
 * a key while this island shows the Clipboard; false for one it does not use, which the window's
 * own keys then get. A key it uses keeps the held island open for another hold
 */
pub fn key(monitor: &str, key: Key) -> bool {
    let visit = {
        let island = IslandService::read();

        if island.presentation(monitor) != Presentation::Expanded(Surface::Clipboard) {
            return false;
        }

        island.visit()
    };

    // the history is read to answer the key, and let go of before the Search and the island are
    // written
    let (mut search, press) = {
        let clipboard = Clipboard::read();
        let entries = clipboard.entries();
        let Some(action) = Search::read().of(visit).input(key, entries) else {
            return false;
        };
        action
    };

    // a failed copy and a refused pin are said until the next key
    if search.copying == Copying::Failed {
        search.copying = Copying::Idle;
    }

    search.full = false;

    store(search);

    IslandService::write().attend(monitor, Instant::now());

    if let Some(press) = press {
        run(monitor, visit, press);
    }

    true
}

/*
 * a copied entry goes back on the clipboard to be pasted elsewhere, so the island closes out of
 * the way once it is there; a pin, a delete or Clear all leaves it open on what is left. One copy at
 * a time
 */
fn run(monitor: &str, visit: u64, press: Press) {
    match press {
        Press::Copy(content) => {
            let search = Search::read().of(visit);

            if search.copying == Copying::Waiting {
                return;
            }

            store(Search {
                copying: Copying::Waiting,
                ..search
            });

            let monitor = monitor.to_owned();
            clipboard::restore_content(content, move |done| copied(&monitor, visit, done));
        }
        Press::Pin(id) => toggle(visit, id, None),
        Press::Save(id, name) => toggle(visit, id, Some(name.trim())),
        Press::Collection(id) | Press::Image(id, _) | Press::Studio(id) => {
            let search = Search::read().of(visit);
            let panel = if matches!(press, Press::Studio(_)) {
                Panel::Studio(id, Transform::Trim)
            } else if let Press::Image(_, mode) = press {
                Panel::Image(id, mode)
            } else {
                Panel::Collection(id, pins::names().remove(&id).unwrap_or_default())
            };
            let mut search = {
                let clipboard = Clipboard::read();
                let entries = clipboard.entries();
                let found = search.results(entries);
                search.following(entries, &found, id)
            };
            search.stop = Stop::Entry;
            store(Search { panel, ..search });
        }
        Press::Remove(id) => {
            clipboard::remove(id);
            let mut search = Search::read().of(visit);
            search.drop_empty_collection(&collections(Clipboard::read().entries(), &pins::names()));
            store(search);
        }
        Press::Clear => confirm::press(CLEAR, Arc::new(move || clear_history(visit))),
    }
}

/*
 * pins the entry, or unpins it if it is; a pin past the caps is refused, which the footer says until
 * the next key
 */
fn toggle(visit: u64, id: u64, collection: Option<&str>) {
    let pinned = Clipboard::read()
        .entries()
        .iter()
        .any(|entry| entry.id == id && entry.pinned);

    let full = if let Some(name) = collection {
        pins::assign(id, name).is_err()
    } else if pinned {
        clipboard::unpin(id);
        false
    } else {
        clipboard::pin(id).is_err()
    };

    // read apart, since `store` writes; the entry moved, so the ring follows it
    let mut search = Search::read().of(visit);

    let follow = {
        let clipboard = Clipboard::read();
        let entries = clipboard.entries();
        search.drop_empty_collection(&collections(entries, &pins::names()));
        let found = search.results(entries);

        search.following(entries, &found, id)
    };

    store(Search {
        full,
        panel: Panel::List,
        ..follow
    });
}

fn confirmation() -> Activity {
    Activity::new(
        Id::new(Kind::Live, "clipboard copied"),
        Priority::Actionable,
        Lifetime::Transient(Duration::from_secs(2)),
        Scope::FocusedOutput,
        Interrupt::None,
    )
    .expect("a transient confirmation without interruption is valid")
    .with_detail(Detail::Live(Job {
        title: String::from("Copied to clipboard"),
        ended: Some(Ended::Done),
        ..Job::default()
    }))
}

/*
 * how the copy pressed in `visit` went, on the clipboard's thread: closes the island, or says it
 * was not copied. Nothing once that visit is over, so it never closes another
 */
fn copied(monitor: &str, visit: u64, done: bool) {
    let open = {
        let island = IslandService::read();

        island.visit() == visit
            && island.presentation(monitor) == Presentation::Expanded(Surface::Clipboard)
    };

    if !open {
        return;
    }

    if done {
        view::collapse(monitor);
        IslandService::write().post(confirmation(), Instant::now());
        return;
    }

    // read apart, since `store` writes
    let search = Search::read().of(visit);

    store(Search {
        copying: Copying::Failed,
        ..search
    });
}

// down scrolls further down the list
fn wheel(lines: f32) {
    let visit = IslandService::read().visit();

    let search = Search::read().of(visit);

    let (count, any) = {
        let clipboard = Clipboard::read();
        let entries = clipboard.entries();

        (
            search.results(entries).len(),
            search.footer_enabled(entries.iter().any(|entry| !entry.pinned)),
        )
    };

    store(search.bounded(count, any).wheel(lines, count));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, text: &str) -> Entry {
        Entry {
            id,
            content: Content::Text(text.into()),
            pinned: false,
        }
    }

    #[test]
    fn collection_words_mix_with_content_and_unpin_drops_membership() {
        let names = pins::Names::from([(9, "Team Notes".into())]);
        let mut item = entry(9, "weekly plan");
        item.pinned = true;
        assert!(matches_entry(&item, "PLAN team", &names));
        assert!(!matches_entry(&item, "team budget", &names));
        item.pinned = false;
        assert!(!matches_entry(&item, "team", &names));
    }

    #[test]
    fn copy_confirmation_is_brief_and_does_not_reopen_the_island() {
        let notice = confirmation();
        assert_eq!(notice.interrupt(), Interrupt::None);
        assert_eq!(
            notice.lifetime(),
            Lifetime::Transient(Duration::from_secs(2))
        );
        assert!(notice.actions().is_empty());
        assert!(
            matches!(notice.detail(), Detail::Live(job) if job.title == "Copied to clipboard" && job.detail.is_empty())
        );
    }

    #[test]
    fn collection_cycle_counts_pins_and_keeps_search_after_last_unpin() {
        let _turn = MEMO_TURN.locked();
        let names = pins::Names::from([(11, "A".into()), (12, "A".into()), (13, "B".into())]);
        let mut entries = [entry(11, "note"), entry(12, "task"), entry(13, "note")];
        for item in &mut entries {
            item.pinned = true;
        }
        let counts = collections(&entries, &names);
        assert_eq!(counts["A"], 2);
        let mut search = Search {
            query: "note".into(),
            ..Search::default()
        }
        .next_collection(&counts);
        assert_eq!(search.results_in(&entries, &names), [0]);
        assert_eq!(
            search
                .clone()
                .next_collection(&counts)
                .results_in(&entries, &names),
            [2]
        );
        entries[0].pinned = false;
        assert!(search.results_in(&entries, &names).is_empty());
        entries[1].pinned = false;
        search.drop_empty_collection(&collections(&entries, &names));
        assert!(search.collection.is_none() && search.pinned_only);
        assert_eq!(search.query, "note");
        assert_eq!(search.results_in(&entries, &names), [2]);
    }

    #[test]
    fn pinned_filter_keeps_query_and_never_offers_to_clear_hidden_history() {
        let _turn = MEMO_TURN.locked();
        let mut entries = [entry(101, "note"), entry(102, "note")];
        entries[0].pinned = true;
        let search = Search {
            query: "note".into(),
            selected: 1,
            ..Search::default()
        }
        .filtered();
        assert_eq!(search.results(&entries), [0]);
        assert_eq!(search.query, "note");
        let (search, _) = search.input(Key::Down, &entries).unwrap();
        assert!(search.footer);
        let (reset, press) = search.clone().input(Key::Enter, &entries).unwrap();
        assert_eq!(press, None);
        assert!(reset.pinned_only && reset.query.is_empty());
        assert!(!reset.input(Key::Down, &entries).unwrap().0.footer);
        let (search, _) = search.input(Key::Up, &entries).unwrap();
        assert_eq!(
            search.input(Key::Shortcut('p'), &entries).unwrap().1,
            Some(Press::Pin(101))
        );
    }

    #[test]
    fn footer_resets_partial_and_empty_searches_before_clear_can_be_held() {
        let _turn = MEMO_TURN.locked();
        let entries = [entry(201, "visible"), entry(202, "hidden")];
        for query in ["visible", "missing"] {
            let search = Search {
                query: query.into(),
                ..Search::default()
            };
            let (search, _) = search.input(Key::Down, &entries).unwrap();
            assert!(search.footer);
            let (reset, press) = search.input(Key::Enter, &entries).unwrap();
            assert_eq!(press, None);
            assert_eq!(reset, Search::default());
            let (search, _) = reset.input(Key::BackTab, &entries).unwrap();
            let (_, press) = search.input(Key::Enter, &entries).unwrap();
            assert_eq!(press, Some(Press::Clear));
        }
    }

    #[test]
    fn panel_input_preserves_search_and_targets_the_original_id() {
        let search = Search {
            query: "png".into(),
            panel: Panel::Collection(7, "Work".into()),
            ..Search::default()
        };
        let (search, press) = search.input(Key::Enter, &[]).unwrap();
        assert_eq!(press, Some(Press::Save(7, "Work".into())));
        let (mut search, _) = search.input(Key::Shortcut('g'), &[]).unwrap();
        assert_eq!(search.panel, Panel::List);
        assert_eq!(search.query, "png");
        search.panel = Panel::Image(7, Edit::Original);
        assert_eq!(
            search.input(Key::Enter, &[entry(8, "other")]).unwrap().1,
            None
        );
    }

    #[test]
    fn image_actions_keep_the_original_collection_target_and_query() {
        let mut image = Entry {
            id: 399,
            pinned: true,
            content: Content::Image {
                mime: "image/png".into(),
                bytes: Arc::from(&b"png"[..]),
            },
        };
        let search = Search {
            query: "png".into(),
            panel: Panel::Image(399, Edit::Original),
            ..Search::default()
        };
        let entries = std::slice::from_ref(&image);
        assert_eq!(
            search.clone().input(Key::Enter, entries).unwrap().1,
            Some(Press::Copy(image.content.clone()))
        );
        let (search, press) = search.input(Key::BackTab, entries).unwrap();
        assert_eq!(press, None);
        assert_eq!(search.panel, Panel::Image(399, Edit::Gray));
        assert_eq!(search.clone().input(Key::Enter, entries).unwrap().1, None);
        assert_eq!(
            search.clone().input(Key::Shortcut('g'), entries).unwrap().1,
            Some(Press::Collection(399))
        );
        let (search, _) = search.input(Key::Backspace, entries).unwrap();
        assert_eq!(search.query, "png");
        assert_eq!(search.panel, Panel::List);
        image.content = Content::Image {
            mime: "image/jpeg".into(),
            bytes: Arc::from(&b"jpg"[..]),
        };
        assert_eq!(
            Search::default()
                .input(Key::Shortcut('t'), &[image])
                .unwrap()
                .1,
            None
        );
    }

    #[test]
    fn studio_previews_before_copy_and_keeps_the_original_pin() {
        let _turn = MEMO_TURN.locked();
        let mut entries = [entry(301, "  Straße  ")];
        entries[0].pinned = true;
        let original = entries.clone();
        let search = Search {
            query: "Stra".into(),
            ..Search::default()
        };
        let (mut search, press) = search.input(Key::Shortcut('t'), &entries).unwrap();
        assert_eq!(press, Some(Press::Studio(301)));
        search.panel = Panel::Studio(301, Transform::Trim);
        let (search, press) = search.input(Key::Right, &entries).unwrap();
        assert_eq!(press, None);
        assert_eq!(search.panel, Panel::Studio(301, Transform::Upper));
        let (search, press) = search.input(Key::Enter, &entries).unwrap();
        assert_eq!(
            press,
            Some(Press::Copy(Content::Text("  STRASSE  ".into())))
        );
        assert_eq!(entries, original);
        assert_eq!(
            search
                .clone()
                .input(Key::Enter, &[entry(302, "other")])
                .unwrap()
                .1,
            None
        );
        let (search, _) = search.input(Key::Backspace, &entries).unwrap();
        assert_eq!(search.panel, Panel::List);
        assert_eq!(search.query, "Stra");
    }

    #[test]
    fn studio_rechecks_exclusions_when_whitespace_changes_or_rules_reload() {
        let _turn = MEMO_TURN.locked();
        let text = "team\nnotes";
        let rules = Some("Team Notes");
        assert!(studio_result(310, text, Transform::Trim, rules).is_ok());
        assert!(studio_result(310, text, Transform::SingleLine, None).is_ok());
        assert!(studio_result(310, text, Transform::SingleLine, rules).is_err());
    }

    #[test]
    fn studio_routes_png_to_image_edits_and_rejects_empty_text() {
        let _turn = MEMO_TURN.locked();
        let image = Entry {
            id: 311,
            pinned: false,
            content: Content::Image {
                mime: "image/png".into(),
                bytes: Arc::from(&b"pic"[..]),
            },
        };
        assert_eq!(
            Search::default()
                .input(Key::Shortcut('t'), &[image])
                .unwrap()
                .1,
            Some(Press::Image(311, Edit::Rotate))
        );
        let search = Search {
            panel: Panel::Studio(312, Transform::Trim),
            ..Search::default()
        };
        assert_eq!(
            search.input(Key::Enter, &[entry(312, " \n")]).unwrap().1,
            None
        );
    }

    #[test]
    fn search_matches_all_words_in_text_or_image_kind() {
        let text = Content::Text("two lines\nONE".into());
        assert!(matches(&text, "one TWO"));
        assert!(!matches(&text, "one three"));
        let image = Content::Image {
            mime: "image/png".into(),
            bytes: Arc::from(&b"hidden"[..]),
        };
        assert!(matches(&image, "PNG image"));
        assert!(!matches(&image, "hidden"));
    }

    // the Launcher asks on every redraw: an unchanged history and query are not scanned again, and
    // what the history forgot loses its summary
    #[test]
    fn a_search_scans_only_when_the_query_or_history_changed() {
        let _turn = MEMO_TURN.locked();
        let entries = [entry(7, "gone soon"), entry(8, "stays")];

        for entry in &entries {
            summary(entry);
        }

        assert_eq!(found_at(&entries, "stays"), [1]);

        // same ids and query: the answer comes from the memo, not from the text
        let changed = [entry(7, "stays"), entry(8, "other")];
        assert_eq!(found_at(&changed, "stays"), [1]);

        assert_eq!(found_at(&entries[1..], "stays"), [0]);

        let memo = MEMO.locked();
        assert!(!memo.rows.contains_key(&7));
        assert!(memo.rows.contains_key(&8));
    }
}
