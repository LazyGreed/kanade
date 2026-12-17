//! The Files Surface: the desktop's recent files as a shelf, searched by name and folder
//! as it is typed. It opens from IPC, a keybind or the Launcher, so it always holds the keyboard,
//! like the Clipboard: typing searches, the arrow keys move a ring, and Enter opens the file with
//! `xdg-open`, through the Launcher's own opener, so an address that begins with a dash is refused
//! there rather than run. Right opens the folder it is in, and Ctrl+R reads the shelf again.
//!
//! It is a shelf, never a manager: nothing is deleted, renamed, moved or copied, and no file is read
//! beyond its name, its folder and when it was last written. The shelf is read when the Surface
//! opens, off the draw thread (`sources::shelf`), never on a frame.

mod clips;

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Instant;

use kanade_runtime::service::{self, Service};
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Key, Padding, Parent, Rectangle, Row, Scroll, Stack, Start, Text,
    Widget, children,
};

use crate::icon::Icon;
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::sources::shelf::{self, Recent, Shelf};
use crate::theme::space::{INSET, TARGET};
use crate::theme::{self, radius};
use crate::view;

use super::launcher::web;
use super::search::{self, FIELD};
use super::visit::Visited;
use super::{Outline, RING, store};

// the content's width, which every row fills, as wide as the largest body (`island.width`)
fn width() -> f32 {
    view::largest().width - 2.0 * INSET
}

const FOOTER: f32 = 28.0;
const GAP: f32 = 12.0;

// what the rows scroll in, as tall as the largest body (`island.height`) leaves
fn room() -> f32 {
    view::largest().height - 2.0 * INSET - FIELD - FOOTER - 2.0 * GAP
}

// what the empty state takes of the list
const STATE: f32 = 120.0;

const ROW: f32 = 40.0;
const ROW_GAP: f32 = 2.0;
const ROW_INSET: f32 = 10.0;

// the folder target at the end of a row, and the mark at its start
const FOLDER: f32 = TARGET;
const MARK: f32 = 20.0;
const MARK_GAP: f32 = 12.0;

// pixels per wheel line
const WHEEL: f32 = 40.0;

// how wide the footer's Refresh pill is
const PILL: f32 = 84.0;

/*
 * the query, the ring and the scroll for one visit of the Surface (`IslandService::visit`), so
 * every opening starts empty at the top. Written by input only, never by the view
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lookup {
    visit: u64,
    query: String,
    picker: Option<Vec<u64>>,

    // in the files the query finds
    selected: usize,

    // how far the rows scrolled, in pixels
    offset: f32,

    // Copy status or opening error, until the next key.
    message: Option<String>,
}

impl Service for Lookup {
    fn new() -> Self {
        Lookup::default()
    }

    fn listen() {}
}

impl Visited for Lookup {
    fn visit(&self) -> u64 {
        self.visit
    }

    fn begin(visit: u64) -> Self {
        Lookup {
            visit,
            ..Lookup::default()
        }
    }
}

// what a key asks of the file the ring is on
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    File,
    Folder,
}

impl Lookup {
    // a letter typed, or the last one erased; a new query finds other files, so it starts at the top
    fn typed(mut self, letter: Option<char>) -> Lookup {
        match letter {
            Some(letter) => self.query.push(letter),
            None => {
                self.query.pop();
            }
        }

        self.selected = 0;
        self.offset = 0.0;
        self.message = None;

        self
    }

    // the lookup after a key, and what it presses, none for a key the Surface does not use
    fn step(mut self, key: Key, count: usize, content: f32) -> Option<(Lookup, Option<Press>)> {
        let last = count.saturating_sub(1);

        self.message = None;

        match key {
            Key::Character(letter) => return Some((self.typed(Some(letter)), None)),
            Key::Space => return Some((self.typed(Some(' ')), None)),
            Key::Backspace => return Some((self.typed(None), None)),
            Key::Enter if count > 0 => return Some((self, Some(Press::File))),
            Key::Right if count > 0 => return Some((self, Some(Press::Folder))),
            Key::Enter | Key::Right | Key::Left | Key::PageUp | Key::PageDown => {}
            Key::Up => self.selected = self.selected.saturating_sub(1),
            Key::Down if self.selected < last => self.selected += 1,
            Key::Tab if self.selected < last => self.selected += 1,
            Key::Tab | Key::Home => self.selected = 0,
            Key::End => self.selected = last,
            _ => return None,
        }

        self.offset = reveal(self.offset, self.selected, content);

        Some((self, None))
    }

    // scrolled by the wheel, the selection kept on a row that shows whole
    fn wheel(mut self, lines: f32, count: usize, content: f32) -> Lookup {
        self.offset = (self.offset + lines * WHEEL).clamp(0.0, most(content));

        let (first, last) = whole(self.offset, count);
        self.selected = self.selected.clamp(first, last);

        self
    }

    // what the view draws: fewer files found leave the selection on the last
    fn bounded(mut self, count: usize, content: f32) -> Lookup {
        self.selected = self.selected.min(count.saturating_sub(1));
        self.offset = self.offset.clamp(0.0, most(content));

        self
    }
}

fn content(count: usize) -> f32 {
    if count == 0 {
        0.0
    } else {
        count as f32 * ROW + (count - 1) as f32 * ROW_GAP + RING
    }
}

// how far `count` rows can scroll: none while they fit
fn most(content: f32) -> f32 {
    (content - room()).max(0.0)
}

fn top(row: usize) -> f32 {
    row as f32 * (ROW + ROW_GAP)
}

// the least scroll from `offset` that shows `row` whole
fn reveal(offset: f32, row: usize, content: f32) -> f32 {
    let top = top(row);

    offset
        .min(top)
        .max(top + ROW + RING - room())
        .clamp(0.0, most(content))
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

enum Item {
    File(Recent),
    Clip(crate::sources::clipboard::Entry),
}

enum Action {
    Open(PathBuf),
    Clip(u64),
}

struct Results {
    rows: Vec<Item>,
    total: usize,
    staged: usize,
}

fn found(shelf: &Shelf, lookup: &Lookup) -> Results {
    let ids = lookup.picker.as_deref().unwrap_or_else(|| shelf.clips());
    let clips = clips::entries(ids);
    let mut total = clips.len();
    let staged = shelf.staged() + total;
    let mut rows: Vec<_> = clips
        .into_iter()
        .filter(|entry| clips::matches(entry, &lookup.query))
        .map(Item::Clip)
        .collect();
    if lookup.picker.is_none() {
        for file in shelf.rows() {
            total += 1;
            if file.matches(&lookup.query) {
                rows.push(Item::File(file.clone()));
            }
        }
    }
    Results {
        rows,
        total,
        staged,
    }
}

fn stage(visit: u64, paths: Vec<PathBuf>) {
    shelf::stage(paths);
    store(Lookup::begin(visit));
}

pub(crate) fn stage_from_dock(monitor: &str, paths: Vec<PathBuf>) {
    let visit = dock_visit(&mut IslandService::write(), monitor, Instant::now());
    if let Some(visit) = visit {
        stage(visit, paths);
    }
}

fn dock_visit(island: &mut IslandService, monitor: &str, now: Instant) -> Option<u64> {
    let files = Presentation::Expanded(Surface::Files);
    if island.presentation(monitor) != files {
        island.open(monitor, Surface::Files, now);
    }
    // Auth and the overview may have refused the request.
    (island.presentation(monitor) == files).then(|| island.visit())
}

#[test]
fn dock_drop_reuses_files_and_respects_overview() {
    let now = Instant::now();
    let mut island = IslandService::for_inspection(Default::default(), Default::default(), now);
    let monitor = "inspection";
    let visit = dock_visit(&mut island, monitor, now).unwrap();
    assert_eq!(
        island.presentation(monitor),
        Presentation::Expanded(Surface::Files)
    );
    assert_eq!(dock_visit(&mut island, monitor, now), Some(visit));
    island.set_niri(Some(monitor.into()), true, now);
    assert_eq!(dock_visit(&mut island, monitor, now), None);
}

// the view's own read of the visit, so this never reads IslandService again
pub fn surface(_monitor: &str, visit: u64) -> Rectangle {
    let shelf = Shelf::read().clone();
    let lookup = Lookup::read().of(visit);
    let results = found(&shelf, &lookup);
    let files = &results.rows;
    let content = content(files.len());
    let lookup = lookup.bounded(files.len(), content);
    let picking = lookup.picker.is_some();

    let list: Box<dyn Widget> = if picking && results.total == 0 {
        Box::new(search::state(
            Icon::Clipboard,
            "Clipboard history is empty",
            "Copy text or an image, then reopen Clips",
            width(),
            STATE.min(room()),
        ))
    } else if results.total == 0 {
        Box::new(search::state(
            Icon::Folder,
            "No recent files",
            "Drop local files here to stage them",
            width(),
            STATE.min(room()),
        ))
    } else if files.is_empty() {
        Box::new(search::state(
            Icon::Search,
            "No matches",
            &format!("Nothing found for \u{201c}{}\u{201d}", lookup.query.trim()),
            width(),
            STATE.min(room()),
        ))
    } else {
        Box::new(list(files, &lookup, content, &shelf))
    };

    let shape = view::largest();

    Rectangle::new()
        .width(shape.width)
        .height(shape.height)
        .padding(INSET)
        .align_child(Start, Start)
        .identity(("files", visit, shelf.generation(), picking))
        .semantics(|| Semantics::new(Role::Region, "files"))
        .on_drop(move |paths| stage(visit, paths))
        .child(
            Column::new(vec![
                Box::new(view::rise(
                    0,
                    search::field(
                        Icon::Search,
                        &lookup.query,
                        if picking {
                            "Choose a clip to stage"
                        } else {
                            "Search files and clips"
                        },
                        width(),
                    ),
                )) as Box<dyn Widget>,
                Box::new(view::rise(1, list)),
                Box::new(view::rise(2, footer(&lookup, &results, &shelf))),
            ])
            .width(width())
            .gap(GAP),
        )
}

/*
 * the rows scrolled `offset` down, clipped to the list; a thumb in the inset says where while they
 * do not all fit
 */
fn list(files: &[Item], lookup: &Lookup, content: f32, shelf: &Shelf) -> Stack {
    let (first, end) = shown(lookup.offset, files.len());
    let listed = content.min(room());

    let rows: Vec<Box<dyn Widget>> = files[first..end]
        .iter()
        .zip(first..)
        .map(|(file, at)| {
            let fade = super::edge_fade(top(at), ROW, lookup.offset, room());

            Box::new(
                match file {
                    Item::File(file) => row(
                        file,
                        at == lookup.selected,
                        lookup.visit,
                        shelf.is_staged(&file.path),
                    ),
                    Item::Clip(entry) => clips::row(entry, at == lookup.selected, lookup),
                }
                .opacity(fade)
                .translate(0.0, top(at) - lookup.offset),
            ) as Box<dyn Widget>
        })
        .collect();

    let viewport = Rectangle::new()
        .width(width())
        .height(listed)
        .clip()
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::List, "files"))
        .on_scroll(|Scroll { y, .. }| wheel(y))
        .child(Stack::new(rows).width(width()).height(listed));

    let mut layers = children![viewport];
    let most = most(content);

    if most > 0.0 {
        let length = (room() * room() / content).max(TARGET);
        let at = (room() - length) * lookup.offset / most;

        layers.push(Box::new(
            Rectangle::new()
                .width(3.0)
                .height(length)
                .radius(radius::HAIRLINE)
                .fill(theme::island().surface_container_high)
                .translate(width() + 7.0, at),
        ));
    }

    Stack::new(layers).width(width()).height(listed)
}

/*
 * the file's name, the folder it is in, and a folder target that opens that folder; `ring` is true on
 * the row the keyboard is on. Pressing the row opens the file
 */
fn row(file: &Recent, ring: bool, visit: u64, staged: bool) -> Rectangle {
    let path = file.path.clone();
    let folder = parent(&file.path);

    row_frame(ring)
        .identity(&file.path)
        .drag_file(file.path.clone())
        .semantics(|| {
            if staged {
                Semantics::new(Role::Item, "staged file")
            } else {
                Semantics::new(Role::Item, "file").content(file.name.as_str())
            }
        })
        .on_click(super::on_left(move || open(&path, visit)))
        .child(
            Row::new(children![
                Icon::Text.on(MARK, theme::island().on_surface_variant),
                Column::new(children![
                    Text::new(&file.name)
                        .size(theme::text::BODY)
                        .color(theme::island().on_surface)
                        .elide(),
                    Text::new(if staged {
                        format!("Staged · {}", file.folder)
                    } else {
                        file.folder.clone()
                    })
                    .size(theme::text::LABEL_SMALL)
                    .color(theme::island().on_surface_variant)
                    .weight(theme::text::MEDIUM)
                    .elide(),
                ])
                .width(Parent)
                .gap(1.0),
                folder_target(folder, visit),
            ])
            .width(Parent)
            .gap(MARK_GAP)
            .align(Center),
        )
}

fn row_frame(ring: bool) -> Rectangle {
    Rectangle::new()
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
        .border_if(ring)
}

// the round target that opens the folder the row is in, so the pointer has what Right has
fn folder_target(folder: PathBuf, visit: u64) -> Rectangle {
    Rectangle::new()
        .width(FOLDER)
        .height(FOLDER)
        .radius(FOLDER / 2.0)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, "folder"))
        .on_click(super::on_left(move || open(&folder, visit)))
        .child(Icon::Folder.on(MARK, theme::island().on_surface_variant))
}

fn parent(path: &Path) -> PathBuf {
    path.parent()
        .map_or_else(|| path.to_path_buf(), Path::to_path_buf)
}

// how many files there are, of how many while searching, and Refresh
fn footer(lookup: &Lookup, results: &Results, shelf: &Shelf) -> Row {
    let all = results.total;
    let found = results.rows.len();
    let count = match &lookup.message {
        Some(message) => message.clone(),
        None if lookup.picker.is_some() => format!("{found} of {all} clips"),
        None if shelf.pending() => String::from("Checking files"),
        None if shelf.rejected => String::from("Could not stage files"),
        None if !lookup.query.trim().is_empty() => format!("{found} of {all}"),
        None if results.staged > 0 => format!("{} staged", results.staged),
        None if all == 0 => String::from("No recent files"),
        None => match all {
            1 => String::from("1 recent file"),
            all => format!("{all} recent files"),
        },
    };
    let mut items = children![
        Text::new(count)
            .size(theme::text::LABEL_SMALL)
            .color(theme::island().on_surface_variant)
            .weight(theme::text::MEDIUM)
            .elide()
    ];
    if lookup.picker.is_some() {
        items.push(Box::new(action("Back", "back to shelf", clips::toggle)));
    } else {
        if results.staged > 0 || shelf.pending() || shelf.rejected {
            items.push(Box::new(action("Clear", "clear staged items", clear)));
        }
        if clips::enabled() {
            items.push(Box::new(action(
                "Clips",
                "add from clipboard history",
                clips::toggle,
            )));
        }
        items.push(Box::new(action("Refresh", "refresh", shelf::refresh)));
    }
    Row::new(items)
        .width(width())
        .height(FOOTER)
        .justify(kanade_runtime::SpaceBetween)
        .align(Center)
}

fn clear() {
    Shelf::write().clear_staged();
    let visit = IslandService::read().visit();
    store(Lookup::begin(visit));
}

fn action(text: &'static str, name: &'static str, press: fn()) -> Rectangle {
    let label = Rectangle::new()
        .width(PILL)
        .height(FOOTER)
        .align_child(Center, Center)
        .child(
            Text::new(text)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface)
                .weight(theme::text::SEMIBOLD),
        );

    super::pill_face(
        Rectangle::new()
            .width(PILL)
            .height(FOOTER)
            .radius(theme::panel_radius(FOOTER / 2.0)),
    )
    .cursor(Cursor::Pointer)
    .semantics(|| Semantics::new(Role::Button, name))
    .on_click(super::on_left(press))
    .child(label)
}

// down scrolls further down the list
fn wheel(lines: f32) {
    let visit = IslandService::read().visit();
    let lookup = Lookup::read().of(visit);
    let count = found(&Shelf::read(), &lookup).rows.len();
    let content = content(count);

    store(lookup.bounded(count, content).wheel(lines, count, content));
}

/*
 * a key while this island shows the Files: `r` with ctrl held reads the shelf again, and false for a
 * key the Surface does not use, which the window's own keys then get
 */
pub fn key(monitor: &str, key: Key) -> bool {
    let visit = {
        let island = IslandService::read();

        if island.presentation(monitor) != Presentation::Expanded(Surface::Files) {
            return false;
        }

        island.visit()
    };

    // the shelf is read to answer the key, and let go of before the Lookup and the island are
    // written
    let (lookup, press) = {
        let shelf = Shelf::read();
        let lookup = Lookup::read().of(visit);
        if key == Key::Shortcut('l') {
            drop(shelf);
            clear();
            IslandService::write().attend(monitor, Instant::now());
            return true;
        }
        if key == Key::Shortcut('v') && clips::enabled() {
            drop(shelf);
            clips::toggle();
            IslandService::write().attend(monitor, Instant::now());
            return true;
        }
        let files = found(&shelf, &lookup).rows;
        let content = content(files.len());
        let count = files.len();

        if key == Key::Shortcut('r') {
            drop(shelf);
            shelf::refresh();
            store(Lookup {
                message: None,
                ..lookup.of(visit)
            });
            IslandService::write().attend(monitor, Instant::now());

            return true;
        }

        let Some((lookup, press)) = lookup.bounded(count, content).step(key, count, content) else {
            return false;
        };

        let press = press.and_then(|press| match (&files[lookup.selected], press) {
            (Item::File(file), Press::File) => Some(Action::Open(file.path.clone())),
            (Item::File(file), Press::Folder) => Some(Action::Open(parent(&file.path))),
            (Item::Clip(entry), Press::File) => Some(Action::Clip(entry.id)),
            (Item::Clip(_), Press::Folder) => None,
        });

        (lookup, press)
    };

    let picking = lookup.picker.is_some();
    store(lookup);

    IslandService::write().attend(monitor, Instant::now());

    match press {
        Some(Action::Open(path)) => open(&path, visit),
        Some(Action::Clip(id)) => clips::activate(id, visit, picking),
        None => {}
    }

    true
}

/*
 * opens a file, or the folder it is in, with `xdg-open` through the Launcher's own opener, so the
 * dash guard and the argv with no shell are the Launcher's. Off the draw thread, as
 * an opener may live as long as the app it started; the Surface says it was not opened if it was not
 */
fn open(path: &Path, visit: u64) {
    let Some(address) = path.to_str().map(str::to_owned) else {
        failed(visit, String::from("unsupported filename"));
        return;
    };

    // a path that is not absolute is no address of this machine's, and one that begins with a dash
    // is an option of the opener's own, which `browse` refuses
    if !address.starts_with('/') {
        failed(visit, String::from("not a path this machine holds"));

        return;
    }

    let opened = thread::Builder::new()
        .name(String::from("files-open"))
        .spawn(move || {
            if let Err(why) = web::browse(&address) {
                failed(visit, why);
            }
        });

    if let Err(error) = opened {
        failed(visit, error.to_string());
    }
}

// why the file was not opened, for the footer, until the next key; nothing once that visit is over
fn failed(visit: u64, why: String) {
    let lookup = Lookup::read().of(visit);

    if lookup.visit == visit {
        store(Lookup {
            message: Some(format!("Not opened: {why}")),
            ..lookup
        });
    }
}

/*
 * at start: the shelf is read once whenever the Surface opens, on a thread of its own. The watcher
 * runs before a draw, so it must not read the list itself
 */
pub fn start() {
    service::watch::<IslandService>(follow);
}

fn follow() {
    let open = {
        let island = IslandService::read();

        (island.surface(), island.visit())
    };

    if let (Some(Surface::Files), visit) = open {
        shelf::opened(visit);
    }
}
