//! The Wallpapers Surface: the wallpaper folder (`wallpaper.directory`) as a grid of pictures,
//! searched by file name as it is typed. It opens only from IPC, a keybind or the Launcher, so it
//! always holds the keyboard, like the Clipboard: typing searches, the arrow keys move a ring over
//! the pictures and Shuffle below them, and Enter presses what the ring is on.
//!
//! Each picture is a small copy the runtime decodes off the draw thread and keeps in a bounded
//! cache, a quiet tile until it is ready; one it cannot decode shows a crossed picture. The
//! wallpaper showing is marked. Pressing a picture sets it through `wallpaper::set`, so Matugen
//! follows. The picker stays open during the configured transition and reports failed changes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Cursor, End, Image, ImageState, Key, Keyboard, Layer, LayerWindow, Monitor, Parent,
    Rectangle, Row, Scroll, Stack, Start, Text, Widget, WindowSize, Zone, children,
};
use kanade_runtime::{
    Column, MutexExt,
    service::{self, Service, Write},
};

use crate::icon::Icon;
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::lock;
use crate::sources::wallpaper::transition::{self, Choice, View};
use crate::sources::wallpaper::{self, From, Output, Picked, Unset};
use crate::sources::wallpaper_moving::effects::{self, Effects};
use crate::sources::wallpaper_moving::{self, Pause};
use crate::theme::space::{INSET, TARGET};
use crate::theme::{self, radius};
use crate::view;

use super::grid::{self, Place};
use super::search::{self, FIELD};
use super::visit::Visited;
use super::{Outline, RING, store};

// the content's width, which the grid fills, as wide as the largest body (`island.width`)
fn width() -> f32 {
    view::largest().width - 2.0 * INSET
}

const FOOTER: f32 = 28.0;
const GAP: f32 = 12.0;

// what the grid scrolls in, as tall as the largest body (`island.height`) leaves
fn room() -> f32 {
    view::largest().height - 2.0 * INSET - FIELD - FOOTER - 2.0 * GAP
}

const LEAST: usize = 2;
const TILE_GAP: f32 = 10.0;

// the pictures are as a screen is, 16 by 10
const ASPECT: f32 = 10.0 / 16.0;

// decoded at twice their size, crisp at scale 2
const SCALE: f32 = 2.0;

// the mark on the wallpaper showing, in its corner
const BADGE: f32 = 20.0;
const BADGE_INSET: f32 = 6.0;

// Shuffle, after the count in the footer
const SHUFFLE: f32 = 84.0;

// pixels per wheel line
const WHEEL: f32 = 40.0;

// how many pictures a row holds
fn columns() -> usize {
    columns_for(width(), crate::config::get().wallpaper_density)
}

fn columns_for(width: f32, density: &str) -> usize {
    let minimum = match density {
        "compact" => 105.0,
        "large" => 180.0,
        _ => 140.0,
    };
    (((width + TILE_GAP) / (minimum + TILE_GAP)).floor() as usize).max(LEAST)
}

fn tile_width() -> f32 {
    let columns = columns() as f32;

    (width() - (columns - 1.0) * TILE_GAP) / columns
}

fn tile_height() -> f32 {
    (tile_width() * ASPECT).round()
}

fn step() -> f32 {
    tile_height() + TILE_GAP
}

// how many whole rows a screenful holds, at least one, as PageUp and PageDown move
fn page() -> usize {
    ((room() / step()).floor() as usize).max(1)
}

fn rows(count: usize) -> usize {
    count.div_ceil(columns())
}

fn content(count: usize) -> f32 {
    let rows = rows(count);
    if rows == 0 {
        return 0.0;
    }

    rows as f32 * tile_height() + rows.saturating_sub(1) as f32 * TILE_GAP + RING
}

// how far `count` pictures can scroll: none while they fit
fn most(count: usize) -> f32 {
    (content(count) - room()).max(0.0)
}

fn top(row: usize) -> f32 {
    row as f32 * step()
}

// the least scroll from `offset` that shows `row` whole
fn reveal(offset: f32, row: usize) -> f32 {
    let top = top(row);

    offset.min(top).max(top + tile_height() + RING - room())
}

// the rows any part of shows at `offset`, as a range; only these are built
fn shown(offset: f32, count: usize) -> (usize, usize) {
    let rows = rows(count);
    let first = (offset / step()).floor() as usize;
    let end = ((offset + room()) / step()).ceil() as usize;

    (first.min(rows), end.min(rows))
}

// The rows that fit whole, or the row to reveal in the wheel's direction.
fn wheel_rows(offset: f32, count: usize, lines: f32) -> (usize, usize) {
    let last = rows(count).saturating_sub(1);
    let first = (offset / step()).ceil() as usize;
    let end = ((offset + room() + TILE_GAP - RING) / step()).floor() as usize;

    if first >= end {
        let row = if lines < 0.0 {
            first.saturating_sub(1)
        } else {
            first
        }
        .min(last);
        return (row, row);
    }
    (first.min(last), (end - 1).min(last))
}

/*
 * the query, the ring and the scroll for one visit of the Surface (`IslandService::visit`), so every
 * opening starts on the wallpaper showing. Written by input, and by a set telling how it went
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pick {
    visit: u64,
    query: String,

    // in the pictures the query finds; none is the one showing, else the first
    selected: Option<usize>,

    // the ring is on Shuffle, below the grid
    shuffle: bool,

    // how far the grid scrolled, in pixels
    offset: f32,

    setting: Setting,
    choice: Choice,

    // the sets asked from this visit, and the last one that settled: awww may settle one before
    // its press writes Waiting, and an older one after a newer press
    asked: u64,
    settled: u64,
}

// the last set asked from this visit, from its press until awww showed it or failed
#[derive(Debug, Clone, Default, PartialEq)]
enum Setting {
    #[default]
    Idle,
    Waiting(PathBuf),

    // why, in a few words
    Failed(String),
}

impl Service for Pick {
    fn new() -> Self {
        Pick::default()
    }

    fn listen() {}
}

impl Visited for Pick {
    fn visit(&self) -> u64 {
        self.visit
    }

    fn begin(visit: u64) -> Self {
        Pick {
            visit,
            ..Pick::default()
        }
    }
}

// what the ring is on: a picture, by its place in what the query finds, or Shuffle
#[derive(Debug, Clone, Copy, PartialEq)]
enum At {
    Tile(usize),
    Shuffle,
}

// what Enter or a click presses
#[derive(Debug, Clone, PartialEq)]
enum Press {
    Set(PathBuf, usize),
    Shuffle,
}

impl Pick {
    /*
     * what the view draws for `found`, with `current` showing: the selection on a picture found,
     * the one showing until a key moves it, scrolled to show it whole
     */
    fn bounded(mut self, found: &[PathBuf], current: &[PathBuf]) -> Pick {
        let count = found.len();

        let selected = self
            .selected
            .or_else(|| found.iter().position(|path| current.contains(path)))
            .unwrap_or(0)
            .min(count.saturating_sub(1));

        self.selected = Some(selected);
        self.shuffle = self.shuffle || count == 0;
        self.offset = self.offset.clamp(0.0, most(count));

        if !self.shuffle {
            self.offset = reveal(self.offset, selected / columns()).clamp(0.0, most(count));
        }

        self
    }

    fn picked(&self, from: Option<From>) -> Picked {
        Picked {
            from,
            choice: self.choice,
        }
    }

    fn at(&self) -> At {
        if self.shuffle {
            At::Shuffle
        } else {
            At::Tile(self.selected.unwrap_or(0))
        }
    }

    fn put(mut self, at: At, count: usize) -> Pick {
        match at {
            At::Shuffle => self.shuffle = true,
            At::Tile(index) => {
                self.shuffle = false;
                self.selected = Some(index);
                self.offset = reveal(self.offset, index / columns()).clamp(0.0, most(count));
            }
        }

        self
    }

    /*
     * the pick after a key, already bounded, and whether it presses what the ring is on, none when
     * the key is not for the Surface. Space types, as in the Launcher, so only Enter presses
     */
    fn step(self, key: Key, count: usize) -> Option<(Pick, bool)> {
        match key {
            Key::Character(letter) => Some((self.typed(Some(letter)), false)),
            Key::Space => Some((self.typed(Some(' ')), false)),
            Key::Backspace => Some((self.typed(None), false)),
            Key::Enter => Some((self, true)),
            Key::Up
            | Key::Down
            | Key::Left
            | Key::Right
            | Key::PageUp
            | Key::PageDown
            | Key::Tab
            | Key::Home
            | Key::End => {
                let targets = targets(count);
                let at = self.at();

                // a key that moves nowhere is still the Surface's, so it never reaches the window
                let Some(place) = grid::find(&targets, &at) else {
                    return Some((self, false));
                };

                let to = match key {
                    Key::PageUp | Key::PageDown => grid::paged(place, key, page(), &targets),
                    _ => grid::moved(place, key, &targets),
                }
                .unwrap_or(place);
                let Place { row, column } = to;

                Some((self.put(targets[row][column].0, count), false))
            }
            _ => None,
        }
    }

    // a letter typed, or the last one erased; a new query finds new pictures, so it starts at the top
    fn typed(mut self, letter: Option<char>) -> Pick {
        match letter {
            Some(letter) => self.query.push(letter),
            None => {
                self.query.pop();
            }
        }

        self.selected = Some(0);
        self.shuffle = false;
        self.offset = 0.0;

        self
    }

    // scrolled by the wheel, the selection kept on a row that shows whole
    fn wheel(mut self, lines: f32, count: usize) -> Pick {
        let most = most(count);

        self.offset = (self.offset.clamp(0.0, most) + lines * WHEEL).clamp(0.0, most);

        if let Some(selected) = self.selected
            && count > 0
        {
            let (first, last) = wheel_rows(self.offset, count, lines);
            let columns = columns();
            let row = (selected / columns).clamp(first, last);

            self.selected = Some((row * columns + selected % columns).min(count - 1));
        }

        self
    }

    // what Enter presses, from the pictures the query finds
    fn press(&self, found: &[PathBuf]) -> Option<Press> {
        match self.at() {
            At::Shuffle => Some(Press::Shuffle),
            At::Tile(index) => found.get(index).map(|path| Press::Set(path.clone(), index)),
        }
    }
}

/*
 * the ring's targets as rows, each with where its middle is across from 0 to 1: the pictures a row
 * at a time, then Shuffle at the end of the footer
 */
fn targets(count: usize) -> Vec<Vec<(At, f32)>> {
    let columns = columns();

    let mut rows: Vec<Vec<(At, f32)>> = (0..count)
        .collect::<Vec<_>>()
        .chunks(columns)
        .map(|row| {
            row.iter()
                .map(|&index| {
                    let across = ((index % columns) as f32 + 0.5) / columns as f32;

                    (At::Tile(index), across)
                })
                .collect()
        })
        .collect();

    rows.push(vec![(At::Shuffle, 1.0)]);

    rows
}

// what a search last found, so the view, which runs every frame of a morph, searches again only
// when the query or the folder changed
#[derive(Default)]
struct Memo {
    query: String,
    images: std::sync::Arc<Vec<PathBuf>>,
    found: Vec<PathBuf>,
}

static MEMO: LazyLock<Mutex<Memo>> = LazyLock::new(Mutex::default);

/*
 * the pictures whose file name holds every word of the query, in any case, in the folder's order;
 * a query of only spaces finds them all
 */
fn found(query: &str) -> Vec<PathBuf> {
    let images = wallpaper::images();
    let mut memo = MEMO.locked();

    if memo.query != query || !std::sync::Arc::ptr_eq(&memo.images, &images) {
        let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();

        memo.found = images
            .iter()
            .filter(|path| {
                let name = name(path).to_lowercase();

                terms.iter().all(|term| name.contains(term.as_str()))
            })
            .cloned()
            .collect();
        memo.query = query.to_owned();
        memo.images = images;
    }

    memo.found.clone()
}

fn name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/*
 * the query's finds, the wallpaper showing and the ring bounded to both, as one read: the grid and
 * the full-resolution preview behind it always agree on the picture focused
 */
fn picking(monitor: &str, visit: u64) -> (Vec<PathBuf>, Vec<PathBuf>, Pick) {
    let current = wallpaper::showing_on(&Output::Named(monitor.to_owned()));
    let pick = Pick::read().of(visit);
    let found = found(&pick.query);
    let pick = pick.bounded(&found, &current);

    (found, current, pick)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Browse(PathBuf),
    Pending,
    Shuffle,
}

impl Pick {
    // Publish the ring and pending target together, before set() queues the job.
    fn select(&mut self, press: &Press) {
        match press {
            Press::Set(path, index) => {
                self.shuffle = false;
                self.selected = Some(*index);
                self.setting = Setting::Waiting(path.clone());
            }
            Press::Shuffle => self.shuffle = true,
        }
    }

    fn target(&self, found: &[PathBuf]) -> Option<Target> {
        match self.at() {
            At::Shuffle => Some(Target::Shuffle),
            At::Tile(index) => {
                let path = found.get(index)?;
                if matches!(&self.setting, Setting::Waiting(wanted) if wanted == path) {
                    Some(Target::Pending)
                } else {
                    Some(Target::Browse(still_of(path)))
                }
            }
        }
    }
}

/*
 * derived preview targets per monitor so unrelated IslandService writes (hover, attend(), morphs)
 * only wake kanade-wallpaper-preview when its target actually changes
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Preview {
    by: HashMap<String, (u64, Target)>,
}

impl Service for Preview {
    fn new() -> Self {
        Preview::default()
    }

    fn listen() {}
}

// last full-resolution picture shown per monitor in the active visit, held while the next loads
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    visit: u64,
    path: PathBuf,
}

static SHOWN: LazyLock<Mutex<HashMap<String, Shown>>> = LazyLock::new(Mutex::default);

pub(super) fn clear_cache() {
    *MEMO.locked() = Memo::default();
    SHOWN.locked().clear();
}

// Only extract the focused video's poster. Keep at most one decoder and one
// replaceable request while the user moves through the grid.
#[derive(Default)]
struct Poster {
    wanted: Option<PathBuf>,
    running: bool,
    failed: bool,
}

impl Service for Poster {
    fn new() -> Self {
        Self::default()
    }
}

impl Poster {
    fn select(&mut self, wanted: Option<PathBuf>) -> bool {
        if self.wanted == wanted {
            return false;
        }
        self.wanted = wanted;
        self.failed = false;
        if self.running || self.wanted.is_none() {
            return false;
        }
        self.running = true;
        true
    }

    fn finish(&mut self, path: &Path, failed: bool) -> bool {
        if self.wanted.as_deref().is_some_and(|next| next != path) {
            return false;
        }
        self.running = false;
        self.failed = self.wanted.is_some() && failed;
        true
    }
}

fn request_poster(path: Option<PathBuf>) {
    let mut poster = Poster::write();
    if !poster.select(path) {
        poster.quiet();
        return;
    }
    poster.quiet();
    if std::thread::Builder::new()
        .name("wallpaper-poster".into())
        .spawn(|| {
            loop {
                let path = {
                    let mut poster = Poster::write();
                    poster.quiet();
                    let Some(path) = poster.wanted.clone() else {
                        poster.running = false;
                        return;
                    };
                    path
                };
                let failed = wallpaper_moving::preview_still(&path).is_err();
                let mut poster = Poster::write();
                if poster.finish(&path, failed) {
                    return;
                }
                poster.quiet();
            }
        })
        .is_err()
    {
        poster.running = false;
        poster.failed = true;
    }
}

fn still_of(path: &Path) -> PathBuf {
    wallpaper_moving::cached_still(path).unwrap_or_else(|| path.to_owned())
}

fn resolve_preview(
    previous: Option<Shown>,
    focused: Option<(u64, PathBuf)>,
    mut state_of: impl FnMut(&Path) -> ImageState,
) -> (Option<Shown>, Option<PathBuf>) {
    let Some((visit, wanted)) = focused else {
        return (None, None);
    };

    match state_of(&wanted) {
        ImageState::Ready => {
            let shown = Shown {
                visit,
                path: wanted.clone(),
            };
            (Some(shown), Some(wanted))
        }
        ImageState::Loading => {
            // `state_of(&wanted)` already queued/prioritized `wanted` and subscribed to `Decoded`
            let keep = previous
                .filter(|prev| prev.visit == visit)
                .filter(|prev| state_of(&prev.path) == ImageState::Ready);
            let path = keep.as_ref().map(|prev| prev.path.clone());
            (keep, path)
        }
        ImageState::Failed => (None, None),
    }
}

fn sync_preview() {
    let monitors = kanade_runtime::Monitors::read().all().to_vec();

    SHOWN
        .locked()
        .retain(|name, _| monitors.iter().any(|monitor| monitor.name == *name));

    let (expanded_on, is_wallpapers, overview, visit, expanded_monitors) = {
        let island = IslandService::read();
        let expanded_on = island.expanded_on().map(str::to_owned);
        let is_wallpapers = island.surface() == Some(Surface::Wallpapers);
        let overview = island.overview();
        let visit = island.visit();
        let expanded_monitors: Vec<String> = monitors
            .iter()
            .filter(|monitor| {
                island.presentation(&monitor.name) == Presentation::Expanded(Surface::Wallpapers)
            })
            .map(|monitor| monitor.name.clone())
            .collect();

        (
            expanded_on,
            is_wallpapers,
            overview,
            visit,
            expanded_monitors,
        )
    };

    let mut next = HashMap::new();

    if !lock::holds() && !overview && is_wallpapers {
        for monitor in &monitors {
            if expanded_on.as_deref() == Some(monitor.name.as_str())
                && expanded_monitors.contains(&monitor.name)
                && !view::covered(monitor, || false)
            {
                let (found, _, pick) = picking(&monitor.name, visit);
                if let Some(target) = pick.target(&found) {
                    next.insert(monitor.name.clone(), (visit, target));
                }
            }
        }
    }

    if next.is_empty() {
        let island = IslandService::read();
        let hovered = monitors
            .iter()
            .find(|m| island.inside(&m.name) && Effects::configured(&m.name).interactive());
        effects::point(hovered.and_then(|m| {
            let (x, y) = view::on_screen(&m.name, (0.0, 0.0))?;
            Some((m.name.clone(), (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0))))
        }));
    }
    request_poster(next.values().find_map(|(_, target)| match target {
        Target::Browse(path) if wallpaper_moving::is_video_name(path) => Some(path.clone()),
        _ => None,
    }));
    let mut preview = Preview::write();
    if preview.by == next {
        preview.quiet();
    } else {
        transition::cancel_preview();
        preview.by = next;
    }
}

pub fn start() {
    service::watch::<kanade_runtime::Monitors>(sync_preview);
    service::watch::<IslandService>(sync_preview);
    service::watch::<Pick>(sync_preview);
    service::watch::<Poster>(sync_preview);
    service::watch::<wallpaper::Shown>(sync_preview);
    service::watch::<crate::sources::fullscreen::Fullscreen>(sync_preview);
    service::watch::<kanade_runtime::Toplevels>(sync_preview);
    service::watch::<crate::lock::Said>(sync_preview);
    sync_preview();
}

pub fn reload() {
    transition::cancel_preview();
    effects::point(None);
    sync_preview();
}

/*
 * the picture the ring is on, full-resolution on the output behind the Island while the Wallpapers
 * Surface is open, so its crop, mood and palette are judged before it is set. It takes no pointer
 * and no keyboard, sits on the Top layer under the Island and the rest of the shell and over normal
 * windows, and shows nothing while the Surface is closed, under the lock, over a fullscreen window
 * and in the overview. The window stays mapped with an empty child when it shows nothing, so its
 * layer order, fixed when it was created before the other windows, never changes. It draws from
 * `Preview` and keeps the visit's last ready picture while the next loads, from the runtime's
 * bounded image cache. Explicit transition previews use the setter's decode limits.
 */
pub fn preview(monitor: &Monitor) -> LayerWindow {
    let focused = Preview::read().by.get(&monitor.name).cloned();
    let focused = focused.filter(|_| !lock::holds());
    let previous = SHOWN.locked().get(&monitor.name).cloned();
    let (transition, wanted) = match focused {
        Some((visit, Target::Browse(path))) => (
            transition::preview_frame(&monitor.name, &path)
                .or_else(|| transition::frame(&monitor.name, View::Preview(&path))),
            Some((visit, path)),
        ),
        Some((visit, Target::Pending)) => {
            // A cached tile could otherwise replace the source before the setter finishes decoding.
            let layer = transition::frame(&monitor.name, View::Pending);
            let held = previous
                .as_ref()
                .filter(|p| p.visit == visit && layer.is_none())
                .map(|p| (visit, p.path.clone()));
            (layer, held)
        }
        Some((_, Target::Shuffle)) => (transition::frame(&monitor.name, View::Pending), None),
        None => (None, None),
    };
    // Once the layer takes over, never reveal its old source again while the final cover loads.
    let previous = previous.filter(|_| transition.is_none());
    let (cover_w, cover_h) = effects::cover_size(&monitor.name);
    let sized = |path: &Path| {
        let image = Image::cover(path);
        if cover_w > 0 && cover_h > 0 {
            image.thumbnail(cover_w, cover_h)
        } else {
            image
        }
    };
    let (next_shown, path) = resolve_preview(previous, wanted, |path| {
        let poster = Poster::read();
        if poster.running && poster.wanted.as_deref() == Some(path) {
            ImageState::Loading
        } else {
            sized(path).state()
        }
    });

    {
        let mut shown = SHOWN.locked();
        match next_shown {
            Some(entry) => {
                shown.insert(monitor.name.clone(), entry);
            }
            None => {
                shown.remove(&monitor.name);
            }
        }
    }

    let image = transition.or_else(|| path.as_deref().map(sized));
    let visible = image.is_some();
    let child: Box<dyn Widget> = match image {
        Some(image) => Effects::active(monitor).render(monitor, image),
        None => Box::new(Rectangle::new().width(0.0).height(0.0)),
    };

    shell().visible(visible).child(child)
}

fn motion_control(monitor: &str) -> bool {
    crate::config::on(monitor).wallpaper_moving
        || Effects::configured(monitor) != Effects::default()
}

fn display_control(monitor: &str) -> bool {
    wallpaper_moving::pause_reason().is_none()
        && (kanade_runtime::Monitors::read().all().len() > 1
            || wallpaper_moving::display_paused(monitor))
}

fn search_row(monitor: &str, query: &str) -> Row {
    let local_control = motion_control(monitor) && display_control(monitor);
    let control_width = if local_control { 148.0 } else { 176.0 };
    let mut items = Vec::<Box<dyn Widget>>::new();
    let mut field = width();
    if motion_control(monitor) {
        let (label, automatic) = match wallpaper_moving::pause_reason() {
            None => ("Pause motion  Ctrl+M", false),
            Some(Pause::Manual) => ("Resume motion  Ctrl+M", false),
            Some(Pause::PowerSaver) => ("Paused · Power Saver", true),
            Some(Pause::LowBattery) => ("Paused · Low battery", true),
        };
        let button = |label: &'static str, automatic: bool| {
            Rectangle::new()
                .width(control_width)
                .height(FIELD)
                .radius(theme::panel_radius(FIELD / 2.0))
                .border(1.0, theme::island().surface_container_high)
                .align_child(Center, Center)
                .semantics(|| Semantics::new(Role::Button, label).disabled(automatic))
                .child(
                    Text::new(label)
                        .size(theme::text::LABEL_SMALL)
                        .weight(theme::text::SEMIBOLD)
                        .color(theme::island().on_surface),
                )
        };
        if local_control {
            let local = if wallpaper_moving::display_paused(monitor) {
                "Resume here  Ctrl+D"
            } else {
                "Pause here  Ctrl+D"
            };
            let name = monitor.to_owned();
            items.push(Box::new(
                button(local, false)
                    .cursor(Cursor::Pointer)
                    .on_click(super::on_left(move || {
                        wallpaper_moving::toggle_display(&name)
                    })),
            ));
            field -= control_width + GAP;
        }
        let control = button(label, automatic);
        let control = if automatic {
            control
        } else {
            control
                .cursor(Cursor::Pointer)
                .on_click(super::on_left(wallpaper_moving::toggle_pause))
        };
        items.push(Box::new(control));
        field -= control_width + GAP;
    }
    items.insert(
        0,
        Box::new(search::field(
            Icon::Search,
            query,
            "Search wallpapers",
            field,
        )),
    );
    Row::new(items)
        .width(width())
        .height(FIELD)
        .gap(GAP)
        .align(Center)
}

/*
 * the window behind the grid: the whole output, above normal windows and under the Island and the
 * rest of the shell on its layer, with neither pointer nor keyboard. It is mapped from the start
 * and never unmapped, so a picture shown later cannot remap it above them
 */
fn shell() -> LayerWindow {
    LayerWindow::new()
        .width(WindowSize::Full)
        .height(WindowSize::Full)
        .layer(Layer::Top)
        .keyboard(Keyboard::None)
        .space(Zone::Ignore)
        .namespace("kanade-wallpaper-preview")
        .click_through()
}

// the view's own read of the visit, so this never reads IslandService again
pub fn surface(monitor: &str, visit: u64) -> Rectangle {
    let (found, current, pick) = picking(monitor, visit);
    let all = wallpaper::images().len();

    let grid: Box<dyn Widget> = if all == 0 {
        Box::new(missing(monitor))
    } else if found.is_empty() {
        Box::new(search::state(
            Icon::Picture,
            "No matching wallpapers",
            &format!("Nothing found for \u{201c}{}\u{201d}", pick.query.trim()),
            width(),
            room(),
        ))
    } else {
        Box::new(tiles(monitor, &found, &current, &pick))
    };

    let shape = view::largest();

    let mut body = Rectangle::new().width(shape.width).height(shape.height);
    if Effects::configured(monitor).interactive() {
        let output = monitor.to_owned();
        body = body.on_move(move |at| {
            effects::point(Some((
                output.clone(),
                (
                    (at.x / shape.width).clamp(0.0, 1.0),
                    (at.y / shape.height).clamp(0.0, 1.0),
                ),
            )));
        });
    }
    body.padding(INSET)
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::Region, "wallpapers"))
        .child(
            Column::new(vec![
                Box::new(view::rise(0, search_row(monitor, &pick.query))) as Box<dyn Widget>,
                Box::new(view::rise(1, grid)),
                Box::new(view::rise(2, footer(monitor, &pick, &found, &current, all))),
            ])
            .width(width())
            .gap(GAP),
        )
}

// the folder has no picture: it is not set, not there, or holds none
fn missing(monitor: &str) -> Rectangle {
    let (title, detail) = match wallpaper::directory() {
        None => (
            String::from("No wallpaper folder"),
            String::from("Set the wallpaper folder in Settings"),
        ),
        Some(directory) if !directory.is_dir() => (
            String::from("Wallpaper folder not found"),
            format!("{} is not a folder", directory.display()),
        ),
        Some(directory) => (
            String::from("No wallpapers"),
            format!("Add images to {}", directory.display()),
        ),
    };

    search::state_with(
        Icon::Picture,
        &title,
        &detail,
        Some(search::settings_pill(monitor, search::DATA)),
        width(),
        room(),
    )
}

/*
 * the rows of pictures scrolled `offset` down, clipped to the grid; a thumb in the inset says where
 * while they do not all fit
 */
fn tiles(monitor: &str, found: &[PathBuf], current: &[PathBuf], pick: &Pick) -> Stack {
    let count = found.len();
    let columns = columns();
    let (first, end) = shown(pick.offset, count);
    let ring = (!pick.shuffle).then_some(pick.selected).flatten();

    let rows: Vec<Box<dyn Widget>> = (first..end)
        .map(|row| {
            let pictures: Vec<Box<dyn Widget>> = (row * columns..((row + 1) * columns).min(count))
                .map(|index| {
                    let path = &found[index];

                    Box::new(tile(
                        monitor,
                        pick.visit,
                        path,
                        index,
                        ring == Some(index),
                        current.contains(path),
                    )) as Box<dyn Widget>
                })
                .collect();

            Box::new(Row::new(pictures).gap(TILE_GAP)) as Box<dyn Widget>
        })
        .collect();

    let listed = content(count).min(room());

    let viewport = Rectangle::new()
        .width(width())
        .height(listed)
        .clip()
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::List, "pictures"))
        .on_scroll({
            let monitor = monitor.to_owned();

            move |Scroll { y, .. }| wheel(&monitor, y)
        })
        .child(
            Rectangle::new()
                .width(width())
                .height(top(end - first) + RING)
                .align_child(Start, Start)
                .translate(0.0, RING + top(first) - pick.offset)
                .child(Column::new(rows).width(width()).gap(TILE_GAP)),
        );

    let mut layers = children![viewport];

    let most = most(count);

    if most > 0.0 {
        let length = (room() * room() / content(count)).max(TARGET);
        let at = (room() - length) * pick.offset / most;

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
 * a picture: a quiet tile while it decodes, a crossed picture for one that cannot be, marked when it
 * is the wallpaper showing. Pressing it sets it
 */
fn tile(
    monitor: &str,
    visit: u64,
    path: &Path,
    index: usize,
    ring: bool,
    current: bool,
) -> Rectangle {
    let (width, height) = (tile_width(), tile_height());
    let video = wallpaper_moving::is_video_name(path);
    let poster_failed = video && {
        let poster = Poster::read();
        poster.failed && poster.wanted.as_deref() == Some(path)
    };
    let still = still_of(path);
    let tile = Rectangle::new()
        .width(width)
        .height(height)
        .radius(theme::panel_radius(radius::TILE))
        .fill(theme::island().surface_container);

    let tile = if video && still == path && wallpaper_moving::moving(path) {
        let icon = if poster_failed {
            Icon::Picture.crossed(16.0).opacity(theme::DISABLED)
        } else {
            Icon::Play.on(18.0, theme::island().on_surface)
        };
        tile.align_child(Center, Center).child(icon)
    } else {
        let picture = Image::cover(&still).thumbnail(
            (width * SCALE).round() as u32,
            (height * SCALE).round() as u32,
        );
        match picture.state() {
            ImageState::Ready => tile.fill(picture),
            ImageState::Loading => tile,
            ImageState::Failed => tile
                .align_child(Center, Center)
                .child(Icon::Picture.crossed(16.0).opacity(theme::DISABLED)),
        }
    };

    let tile = if current {
        tile.padding(BADGE_INSET).align_child(End, Start).child(
            Rectangle::new()
                .width(BADGE)
                .height(BADGE)
                .radius(BADGE / 2.0)
                .fill(theme::island().primary)
                .align_child(Center, Center)
                .child(Icon::Check.on(14.0, theme::island().on_primary)),
        )
    } else {
        tile
    };

    let monitor = monitor.to_owned();
    let path = path.to_owned();

    tile.border_if(ring)
        .cursor(Cursor::Pointer)
        .identity(&path)
        .semantics(|| {
            Semantics::new(Role::Item, if video { "video" } else { "picture" })
                .content(name(&path))
                .selected(current)
        })
        .on_click(super::on_left(move || {
            run(&monitor, visit, Press::Set(path.clone(), index));
        }))
}

fn cycle_transition(monitor: &str, visit: u64) {
    if !transition::can_preview(monitor) {
        return;
    }
    transition::cancel_preview();
    let mut pick = Pick::write();
    if pick.visit != visit {
        *pick = Pick::begin(visit);
    }
    pick.choice = pick.choice.next();
    drop(pick);
    IslandService::write().attend(monitor, Instant::now());
}

fn transition_button(label: &str, action: &str, press: impl Fn() + 'static) -> Rectangle {
    Rectangle::new()
        .width(124.0)
        .height(FOOTER)
        .radius(theme::panel_radius(FOOTER / 2.0))
        .border(1.0, theme::island().surface_container_high)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, action.to_owned()))
        .on_click(super::on_left(press))
        .child(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface)
                .weight(theme::text::SEMIBOLD),
        )
}

/*
 * what the ring is on, or how the last set went, how many pictures there are, of how many while
 * searching, and Shuffle, faded while there is nothing else to show
 */
fn footer(monitor: &str, pick: &Pick, found: &[PathBuf], current: &[PathBuf], all: usize) -> Row {
    let (said, failed) = match &pick.setting {
        Setting::Failed(why) => (format!("Not set: {why}"), true),
        Setting::Waiting(path) => (format!("Setting {}", name(path)), false),
        Setting::Idle if pick.shuffle => (String::from("A wallpaper at random"), false),
        Setting::Idle => (
            pick.selected
                .and_then(|index| found.get(index))
                .map(|path| name(path))
                .unwrap_or_default(),
            false,
        ),
    };

    let count = match all {
        _ if !pick.query.trim().is_empty() => format!("{} of {all}", found.len()),
        1 => String::from("1 wallpaper"),
        all => format!("{all} wallpapers"),
    };

    let label = Text::new("Shuffle")
        .size(theme::text::LABEL_SMALL)
        .color(theme::island().on_surface)
        .weight(theme::text::SEMIBOLD);

    let pill = Rectangle::new()
        .width(SHUFFLE)
        .height(FOOTER)
        .radius(theme::panel_radius(FOOTER / 2.0))
        .align_child(Center, Center)
        .child(label);

    let pill = if pick.shuffle {
        pill.border(RING, theme::island().on_surface)
    } else {
        pill.border(1.0, theme::island().surface_container_high)
    };

    // another than the one showing needs two
    let pill = pill.semantics(|| Semantics::new(Role::Button, "shuffle").disabled(all <= 1));

    let pill = if all > 1 {
        let monitor = monitor.to_owned();
        let visit = pick.visit;

        pill.cursor(Cursor::Pointer)
            .on_click(super::on_left(move || run(&monitor, visit, Press::Shuffle)))
    } else {
        pill.opacity(theme::DISABLED)
    };

    let trial = trial_pair(monitor, pick, found, current);
    let said = if trial.is_some() {
        transition::preview_status()
            .map(str::to_owned)
            .unwrap_or(said)
    } else {
        said
    };
    let said = Text::new(said)
        .size(theme::text::LABEL_SMALL)
        .color(if failed {
            theme::island().on_surface
        } else {
            theme::island().on_surface_variant
        })
        .weight(if failed {
            theme::text::SEMIBOLD
        } else {
            theme::text::MEDIUM
        })
        .elide();

    let mut items = children![Column::new(children![said]).width(Parent)];
    if trial.is_none() || width() >= 600.0 {
        items.push(Box::new(
            Text::new(count)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::MEDIUM),
        ));
    }
    if transition::can_preview(monitor) && all > 0 {
        let label = match pick.choice {
            Choice::Configured => "Default",
            Choice::Ripple => "Ripple",
            Choice::Dissolve => "Dissolve",
            Choice::Radial => "Radial",
        };
        let visit = pick.visit;
        let output = monitor.to_owned();
        items.push(Box::new(transition_button(
            &format!("{label}  Ctrl+T"),
            &format!("Change transition (Ctrl+T), current {label}"),
            move || cycle_transition(&output, visit),
        )));
    }
    if let Some((source, target, index)) = trial {
        let output = monitor.to_owned();
        let picked = pick.picked(at_tile(monitor, pick, index));
        items.push(Box::new(transition_button(
            "Preview  Ctrl+P",
            "Preview transition (Ctrl+P)",
            move || transition::preview(&output, source.clone(), target.clone(), picked),
        )));
    }
    items.push(Box::new(pill));
    Row::new(items)
        .width(width())
        .height(FOOTER)
        .gap(GAP)
        .align(Center)
}

fn trial_pair(
    monitor: &str,
    pick: &Pick,
    found: &[PathBuf],
    current: &[PathBuf],
) -> Option<(PathBuf, PathBuf, usize)> {
    if pick.shuffle || matches!(pick.setting, Setting::Waiting(_)) {
        return None;
    }
    let index = pick.selected?;
    let target = found.get(index)?;
    let source = current.first()?;
    if source == target || !transition::can_preview(monitor) {
        return None;
    }
    Some((source.clone(), target.clone(), index))
}

/*
 * a key while this island shows Wallpapers; false for one it does not use, which the window's own
 * keys then get. A key it uses keeps the held island open for another hold
 */
pub fn key(monitor: &str, key: Key) -> bool {
    let visit = {
        let island = IslandService::read();

        if island.presentation(monitor) != Presentation::Expanded(Surface::Wallpapers) {
            return false;
        }

        island.visit()
    };

    if key == Key::Shortcut('d') && motion_control(monitor) && display_control(monitor) {
        wallpaper_moving::toggle_display(monitor);
        IslandService::write().attend(monitor, Instant::now());
        return true;
    }

    if key == Key::Shortcut('m') && motion_control(monitor) {
        if matches!(wallpaper_moving::pause_reason(), None | Some(Pause::Manual)) {
            wallpaper_moving::toggle_pause();
            IslandService::write().attend(monitor, Instant::now());
        }
        return true;
    }

    if key == Key::Shortcut('t') && !wallpaper::images().is_empty() {
        cycle_transition(monitor, visit);
        return true;
    }

    // Enter on the empty state presses its way out
    if key == Key::Enter && wallpaper::images().is_empty() {
        search::open_settings(monitor, search::DATA);
        return true;
    }

    let current = wallpaper::showing_on(&Output::Named(monitor.to_owned()));
    let pick = Pick::read().of(visit);
    let found = found(&pick.query);

    let pick = pick.bounded(&found, &current);
    if key == Key::Shortcut('p') {
        if let Some((source, target, index)) = trial_pair(monitor, &pick, &found, &current) {
            transition::preview(
                monitor,
                source,
                target,
                pick.picked(at_tile(monitor, &pick, index)),
            );
            IslandService::write().attend(monitor, Instant::now());
        }
        return true;
    }
    let Some((mut pick, presses)) = pick.step(key, found.len()) else {
        return false;
    };

    let press = presses.then(|| pick.press(&found)).flatten();

    // a failed set is said until the next key
    if matches!(pick.setting, Setting::Failed(_)) {
        pick.setting = Setting::Idle;
    }

    store(pick);

    IslandService::write().attend(monitor, Instant::now());

    if let Some(press) = press {
        run(monitor, visit, press);
    }

    true
}

// Effects that use an origin take it from the selected tile or the Shuffle button.
fn run(monitor: &str, visit: u64, press: Press) {
    let (picked, done, set) = {
        let monitor = monitor.to_owned();
        let mut pick = Pick::write();

        // a click before any key finds the last visit's state
        if pick.visit != visit {
            *pick = Pick::begin(visit);
        }

        pick.asked += 1;
        let set = pick.asked;

        let from = match &press {
            Press::Set(_, index) => at_tile(&monitor, &pick, *index),
            Press::Shuffle => at_shuffle(&monitor),
        };

        pick.select(&press);

        let done: wallpaper::Done = Box::new(move |result: Result<(), Unset>| {
            settled(visit, set, result.map_err(|unset| unset.brief()))
        });

        (Some(pick.picked(from)), done, set)
    };

    // the monitor's own wallpaper, the others as they are, unless one is set for all
    let output = wallpaper::picked_on(monitor);

    let started = match press {
        Press::Set(path, _) => wallpaper::set(path.clone(), output, picked, Some(done))
            .map(|()| path)
            .map_err(|unset| String::from(unset.brief())),
        Press::Shuffle => wallpaper::shuffle(output, picked, Some(done)),
    };

    let mut pick = Pick::write();

    if pick.visit == visit && pick.asked == set && pick.settled != set {
        pick.setting = match started {
            Ok(path) => Setting::Waiting(path),
            Err(why) => Setting::Failed(why),
        };
    }
}

// how the set asked in `visit` went, on the wallpaper's thread; nothing once that visit is over
fn settled(visit: u64, asked: u64, set: Result<(), &str>) {
    let mut pick: Write<Pick> = Pick::write();

    if pick.visit != visit || pick.asked != asked {
        return;
    }

    pick.settled = asked;

    pick.setting = match set {
        Ok(()) => Setting::Idle,
        Err(why) => Setting::Failed(why.to_owned()),
    };
}

// Screen coordinates of the center of picture `index` for the transition origin.
fn at_tile(monitor: &str, pick: &Pick, index: usize) -> Option<From> {
    let columns = columns();
    let x = INSET + (index % columns) as f32 * (tile_width() + TILE_GAP) + tile_width() / 2.0;
    let y = INSET + FIELD + GAP + RING + top(index / columns) - pick.offset + tile_height() / 2.0;

    from(monitor, x, y)
}

// the middle of Shuffle on the screen
fn at_shuffle(monitor: &str) -> Option<From> {
    let shape = view::largest();
    let x = shape.width - INSET - SHUFFLE / 2.0;
    let y = shape.height - INSET - FOOTER / 2.0;

    from(monitor, x, y)
}

// a point of the body as awww takes it, counted up from the bottom
fn from(monitor: &str, x: f32, y: f32) -> Option<From> {
    let (x, y) = view::on_screen(monitor, (x, y))?;

    Some(From { x, y: 1.0 - y })
}

// down scrolls further down the grid
fn wheel(monitor: &str, lines: f32) {
    let visit = IslandService::read().visit();

    let current = wallpaper::showing_on(&Output::Named(monitor.to_owned()));
    let pick = Pick::read().of(visit);
    let found = found(&pick.query);

    store(pick.bounded(&found, &current).wheel(lines, found.len()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_choice_survives_search_and_is_captured_per_request_and_visit() {
        let mut pick = Pick::begin(7);
        pick.choice = Choice::Ripple;
        let request = pick.picked(None);
        pick.choice = pick.choice.next();
        let pick = pick.typed(Some('a'));
        assert_eq!(request.choice, Choice::Ripple);
        assert_eq!(pick.of(7).choice, Choice::Dissolve);
        assert_eq!(pick.of(8).choice, Choice::Configured);
    }

    #[test]
    fn gallery_density_changes_the_row_size() {
        assert_eq!(columns_for(480.0, "compact"), 4);
        assert_eq!(columns_for(480.0, "balanced"), 3);
        assert_eq!(columns_for(480.0, "large"), 2);
        assert_eq!(columns_for(300.0, "large"), LEAST);
    }

    #[test]
    fn single_wheel_ticks_reach_both_ends_between_large_rows() {
        // Isolate the installed island size and density from other tests.
        const CHILD: &str = "KANADE_TEST_GALLERY_WHEEL";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "surfaces::wallpapers::tests::single_wheel_ticks_reach_both_ends_between_large_rows"])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }

        let mut config = crate::config::Config::default();
        config.largest.width = 590;
        config.largest.height = 330;
        config.wallpaper_density = "large";
        crate::config::install(config);
        let found = ["a", "b", "c", "d"].map(PathBuf::from);
        assert_eq!(columns(), 2);
        assert_eq!(most(found.len()), 156.0);
        let mut pick = Pick::begin(1).bounded(&found, &[]);
        for (lines, selected, offset) in [(1.0, 2, 156.0), (-1.0, 0, 0.0)] {
            for _ in 0..4 {
                pick = pick.wheel(lines, found.len()).bounded(&found, &[]);
            }
            assert_eq!(pick.selected, Some(selected));
            assert_eq!(pick.offset, offset);
        }
    }

    // a page moves the ring a screenful of whole rows in the key's direction, keeps it visible,
    // clamps at either end and never wraps
    #[test]
    fn a_page_jumps_a_screenful_of_rows_without_wrapping() {
        let columns = columns();
        let page = page();
        let count = (page + 2) * columns + 1;
        let found: Vec<PathBuf> = (0..count)
            .map(|at| PathBuf::from(format!("{at}.png")))
            .collect();

        assert!(page >= 1);
        assert!(page * columns < count);

        let pick = Pick::begin(1).bounded(&found, &[]);
        assert_eq!(pick.selected, Some(0));

        let (down, presses) = pick
            .clone()
            .step(Key::PageDown, count)
            .expect("PageDown is its own");
        assert!(!presses);
        assert_eq!(down.selected, Some(page * columns));

        let row = down.selected.unwrap() / columns;
        let (first, end) = shown(down.offset, count);
        assert!((first..end).contains(&row), "the ring stays in view");

        let (up, _) = down.step(Key::PageUp, count).expect("PageUp is its own");
        assert_eq!(up.selected, Some(0));

        // at the top a page up stays, rather than wrapping to the bottom
        let (top, _) = pick.step(Key::PageUp, count).expect("PageUp is its own");
        assert_eq!(top.selected, Some(0));

        // at the bottom a page down clamps to the last picture, rather than wrapping to the first
        let last = Pick {
            selected: Some(count - 1),
            offset: most(count),
            ..Pick::begin(1)
        };
        let (bottom, _) = last
            .step(Key::PageDown, count)
            .expect("PageDown is its own");
        assert_eq!(bottom.selected, Some(count - 1));
    }

    #[test]
    fn pressing_holds_the_preview_until_settled_but_navigation_still_browses() {
        let found = [PathBuf::from("a.png"), PathBuf::from("b.png")];
        let mut click = Pick::begin(1);
        click.select(&Press::Set(found[1].clone(), 1));
        assert_eq!(click.target(&found), Some(Target::Pending));
        let first = Pick::begin(1).bounded(&found, &[]);
        let (right, _) = first.step(Key::Right, found.len()).unwrap();
        assert_eq!(right.target(&found), Some(Target::Browse(found[1].clone())));
        let (mut enter, pressed) = right.step(Key::Enter, found.len()).unwrap();
        assert!(pressed);
        enter.select(&enter.press(&found).unwrap());
        assert_eq!(enter.target(&found), Some(Target::Pending));
        let (left, _) = enter.step(Key::Left, found.len()).unwrap();
        assert_eq!(left.target(&found), Some(Target::Browse(found[0].clone())));
        click.setting = Setting::Idle;
        assert_eq!(click.target(&found), Some(Target::Browse(found[1].clone())));
        click.select(&Press::Shuffle);
        assert_eq!(click.target(&found), Some(Target::Shuffle));
    }

    #[test]
    fn poster_worker_skips_stale_failures_and_stops_on_close() {
        let mut poster = Poster::default();
        assert!(poster.select(Some("a.mp4".into())));
        assert!(!poster.select(Some("b.mp4".into())));
        assert!(!poster.finish(Path::new("a.mp4"), true));
        assert!(!poster.failed);
        assert!(poster.finish(Path::new("b.mp4"), true));
        assert!(poster.failed);
        assert!(!poster.select(Some("b.mp4".into())));
        assert!(poster.select(Some("c.mp4".into())));
        assert!(!poster.select(None));
        assert!(poster.finish(Path::new("c.mp4"), true));
        assert!(!poster.running && !poster.failed);
    }

    #[test]
    fn preview_holds_the_visits_last_ready_picture_while_the_next_loads() {
        let a = PathBuf::from("a.png");
        let b = PathBuf::from("b.png");
        let c = PathBuf::from("c.png");
        let shown_a = Shown {
            visit: 1,
            path: a.clone(),
        };
        let shown_b = Shown {
            visit: 1,
            path: b.clone(),
        };

        // initial loading target with no prior picture draws nothing
        let out = resolve_preview(None, Some((1, a.clone())), |_| ImageState::Loading);
        assert_eq!(out, (None, None));

        // A ready becomes the visit's last ready picture
        let out = resolve_preview(None, Some((1, a.clone())), |p| {
            if p == a {
                ImageState::Ready
            } else {
                ImageState::Loading
            }
        });
        assert_eq!(out, (Some(shown_a.clone()), Some(a.clone())));

        // stepping to B while B loads checks B first (queuing/prioritizing it) and keeps A
        let mut probed = Vec::new();
        let out = resolve_preview(Some(shown_a.clone()), Some((1, b.clone())), |p| {
            probed.push(p.to_path_buf());
            if p == a {
                ImageState::Ready
            } else {
                ImageState::Loading
            }
        });
        assert_eq!(probed, vec![b.clone(), a.clone()]);
        assert_eq!(out, (Some(shown_a.clone()), Some(a.clone())));

        // once B is ready, preview switches to B
        let out = resolve_preview(Some(shown_a), Some((1, b.clone())), |p| {
            if p == b {
                ImageState::Ready
            } else {
                ImageState::Loading
            }
        });
        assert_eq!(out, (Some(shown_b.clone()), Some(b.clone())));

        // a new visit does not leak the previous visit's picture while C loads
        let out = resolve_preview(Some(shown_b.clone()), Some((2, c.clone())), |p| {
            if p == b {
                ImageState::Ready
            } else {
                ImageState::Loading
            }
        });
        assert_eq!(out, (None, None));

        // a failed target clears Shown immediately instead of holding the old picture
        let out = resolve_preview(Some(shown_b.clone()), Some((1, c)), |_| ImageState::Failed);
        assert_eq!(out, (None, None));

        // None (Shuffle, closed, locked, covered, overview) clears Shown immediately
        let out = resolve_preview(Some(shown_b), None, |_| ImageState::Ready);
        assert_eq!(out, (None, None));
    }
}
