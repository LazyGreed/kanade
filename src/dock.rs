//! The Dock: the pinned apps, then the running apps that are not
//! pinned, on every monitor where `dock.edge` and `dock.align` put it, each with a dot while it
//! runs. A click focuses a running app's window, the next one if it has the focus already, or
//! launches an app that is not running. Right-click pins or unpins an app and opens its declared
//! Desktop Entry actions. It reads `windows`, which finds the pinned apps' entries and
//! every icon, so drawing reads no file, and the pointer over it: the icons near the
//! pointer grow as on macOS (`dock.magnification`) from their `dock.size`, and an autohidden Dock
//! comes out from its edge. It steps out of the way of the Island where it grows over it, as an
//! open Surface beside it, and fades back as it closes. It goes by its row at rest, so its own
//! icons grown under the pointer at the row's end may draw over the edge of an Island they near.
//! An autohide turned on or off slides it. It redraws when the apps, the pointer over it or the
//! config change, when an output comes or goes, and when the Island on its edge changes; it asks
//! for frames only while something it draws moves: its springs, a fade or slide, or the Island
//! moving near it.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Button, Center, Color, Column, Cursor, End, Horizontal, Layer, LayerWindow, Margin, Monitor,
    Monitors, Padding, Parent, Rectangle, Row as Line, Stack, Start, Vertical, Widget, Zone, clock,
    request_frame,
};
use kanade_runtime::{MutexExt, service::Service};

use crate::autohide::{DELAY, HIDE, REVEAL_DWELL, SHOW, TRIGGER};
use crate::config;
use crate::island::arbiter::SATELLITES;
use crate::island::geometry::{self, Hang, Rect, Shape};
use crate::island::motion::{CRITICAL, Mode, Spring};
use crate::island::satellites::{Satellites, Shown};
use crate::island::service::IslandService;
use crate::look::{Along, Anchor, DockSize, Edge, Magnify, Merge, Placement};
use crate::merge;
use crate::modules;
use crate::pane;
use crate::scene;
use crate::sources::compositor::{self, Compositor};
use crate::sources::icons;
use crate::sources::launch::Launch;
use crate::sources::niri::{self, Acted, Window, WindowId};
use crate::sources::umbriel;
use crate::sources::windows::{self, App, DesktopEntry, Windows};
use crate::theme::{self, ThemeRoles, radius};
use crate::view;

mod context_menu;
mod design;
pub(crate) mod feedback;
mod pointer;
mod row;

use pointer::*;
use row::*;

// the dot under a running app's icon, and the room around it
const DOT: f32 = 4.0;
const FOCUSED_DOT: f32 = 12.0;
const BELOW: f32 = 4.0;

// under the icon at rest: from the icon to the strip's edge, the dot between
const DOT_ROOM: f32 = BELOW + DOT + BELOW;

// from the monitor's edge
const EDGE_GAP: f32 = 4.0;

// between the pinned and the other running apps
const DIVIDER: f32 = 1.0;

// the side of the icon whose tile has the cards' radius::TILE corners; others round in proportion
const TILE_SIDE: f32 = 36.0;

/*
 * the Dock's measures at its `dock.size`, kept in dockbar's proportions: the gaps between the icons
 * and around them, and how far from the pointer an icon still grows, as its 200 px for 40 px icons;
 * with the icons pushed aside as they grow, about two neighbors on each side grow
 */
#[derive(Debug, Clone, Copy, PartialEq)]
struct Size {
    icon: f32,
    gap: f32,
    reach: f32,
    curve: design::Curve,
}

impl Size {
    fn of(size: DockSize) -> Self {
        let icon = size.icon();

        Self {
            icon,
            gap: (icon * 2.0 / 9.0).round(),
            reach: 5.0 * icon,
            curve: design::current().curve,
        }
    }

    // around the icons, as wide as between them
    const fn inset(self) -> f32 {
        self.gap
    }

    // the strip at rest, from its edge to the far side of its icons
    const fn body(self) -> f32 {
        self.inset() + self.icon + DOT_ROOM
    }
}

// how much of its way out the first icon of a folded Dock goes before the farthest starts, 0 to 1
const STAGGER: f32 = 0.3;

// how many times the icons' scales are laid out and measured again, past which none moves a pixel
const SETTLE_ROUNDS: usize = 8;

// how far past its height a Peek swings, as one growing into it, still leaving the Dock beside it
const SWING: f32 = 6.0;

// the Dock fading back in beside an Island closing past it
const FADE_IN: Duration = Duration::from_millis(220);

// how far past its place the Dock may swing coming out, kept in its window so none is cut off
const BOUNCE: f32 = 8.0;

// the icons grow fast under the pointer, as on macOS, and settle back a little slower
const GROW: Duration = Duration::from_millis(180);
const SHRINK: Duration = Duration::from_millis(260);

// critically-damped pointer smoothing so magnification glides smoothly across icons without popping
const POINTER_FOLLOW: Duration = Duration::from_millis(75);

// gentle vertical lift of magnified icons toward the pointer (macOS Dock wave feel)
const MAX_ICON_LIFT: f32 = 4.0;

// damped parabolic launch-bounce animation when launching or dropping files onto an app
const LAUNCH_BOUNCE_HOPS: u32 = 3;
const LAUNCH_BOUNCE_HOP: f32 = 0.34;
const LAUNCH_BOUNCE_HEIGHT: f32 = 10.0;
const LAUNCH_BOUNCE_DECAY: f32 = 0.60;

// refined macOS hairline divider height relative to the rest icon size
const DIVIDER_RATIO: f32 = 0.74;

// pill-rounded floating tray radius scaled to the Dock's rest depth
fn tray_radius(size: Size) -> f32 {
    let automatic = (size.body() * 0.28).clamp(radius::CARD, 22.0);
    theme::tray_radius(automatic).min(size.body() / 2.0)
}

// gentle upward lift proportional to an icon's normalized magnification growth
fn icon_lift(scale: f32, most: f32) -> f32 {
    if most <= 1.0 {
        return 0.0;
    }

    let t = ((scale - 1.0) / (most - 1.0)).clamp(0.0, 1.0);
    MAX_ICON_LIFT * t
}

// damped parabolic launch-bounce height at `elapsed`; None once all hops have settled
fn launch_bounce_offset(elapsed: Duration, speed: u32) -> Option<f32> {
    let hop_duration =
        config::scale_animation(Duration::from_secs_f32(LAUNCH_BOUNCE_HOP), speed).as_secs_f32();
    let total = LAUNCH_BOUNCE_HOPS as f32 * hop_duration;
    let t = elapsed.as_secs_f32();

    if t < 0.0 || t >= total {
        return None;
    }

    let hop = (t / hop_duration).floor() as u32;
    let u = (t - hop as f32 * hop_duration) / hop_duration;
    let amplitude = LAUNCH_BOUNCE_HEIGHT * LAUNCH_BOUNCE_DECAY.powi(hop as i32);

    Some(4.0 * u * (1.0 - u) * amplitude)
}

// active per-app launch bounce start times (kept outside Services so views never write)
static BOUNCES: LazyLock<Mutex<HashMap<String, LaunchBounce>>> = LazyLock::new(Default::default);

fn bounce_key(item: &Item) -> Option<String> {
    if let Some(pin) = &item.pin {
        return Some(format!("pin:{pin}"));
    }

    match &item.app {
        App::Desktop(entry) => Some(format!("desktop:{}", entry.id)),
        App::Unmatched(Some(app_id)) => Some(format!("app:{app_id}")),
        App::Unmatched(None) => item.windows.first().map(|w| format!("win:{}", w.id.0)),
    }
}

struct LaunchBounce {
    started: Instant,
    initial: f32,
}

impl LaunchBounce {
    fn height(&self, now: Instant, speed: u32) -> Option<f32> {
        // A frame can be stamped just before the click that requested it.
        let elapsed = now.saturating_duration_since(self.started);
        let height = launch_bounce_offset(elapsed, speed)?;
        let hop = config::scale_animation(Duration::from_secs_f32(LAUNCH_BOUNCE_HOP), speed);
        if elapsed < hop / 2 {
            // Relaunch from the current height, meeting the same apex at zero velocity.
            return Some(self.initial + height * (1.0 - self.initial / LAUNCH_BOUNCE_HEIGHT));
        }
        Some(height)
    }
}

fn trigger_bounce(item: &Item) {
    let config = config::get();
    if config.island.motion == Mode::Reduced {
        return;
    }

    if let Some(key) = bounce_key(item) {
        let started = Instant::now();
        let mut bounces = BOUNCES.locked();
        let initial = bounces
            .get(&key)
            .and_then(|bounce| bounce.height(started, config.animation_speed))
            .unwrap_or_default();
        bounces.insert(key, LaunchBounce { started, initial });
        drop(bounces);
        request_frame();
    }
}

fn active_bounce(item: &Item, now: Instant, config: &config::Config) -> f32 {
    let motion = config.island.motion;
    if motion == Mode::Reduced {
        return 0.0;
    }

    let Some(key) = bounce_key(item) else {
        return 0.0;
    };

    BOUNCES
        .locked()
        .get(&key)
        .and_then(|bounce| bounce.height(now, config.animation_speed))
        .unwrap_or_default()
}

fn has_active_bounce(now: Instant, config: &config::Config) -> bool {
    let mut bounces = BOUNCES.locked();
    if config.island.motion == Mode::Reduced {
        bounces.clear();
        return false;
    }
    bounces.retain(|_, bounce| bounce.height(now, config.animation_speed).is_some());
    !bounces.is_empty()
}

// how far a pinned icon travels before its press counts as a drag, so a click that wobbles still
// launches or focuses
const DRAG_THRESHOLD: f32 = 8.0;

// one app the Dock shows
#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    app: App,

    // its open windows, by id; none for a pinned app not running
    windows: Vec<Window>,

    // the desktop file id it is pinned by, none for an app running unpinned
    pin: Option<String>,
}

impl Item {
    fn pinned(&self) -> bool {
        self.pin.is_some()
    }

    // a pin no entry has, as of an app uninstalled or renamed: a placeholder that can be unpinned
    fn missing(&self) -> bool {
        self.pinned() && desktop(&self.app).is_none()
    }
}

/*
 * the pinned apps in their order, each with its windows, then the running apps none pins in the
 * order they opened. A pinned id no entry has stays as a placeholder, so it can be unpinned, and
 * `kanade status` names it
 */
fn items(windows: &Windows) -> Vec<Item> {
    let mut items: Vec<Item> = windows
        .pinned()
        .iter()
        .map(|pinned| match &pinned.entry {
            Some(entry) => Item {
                windows: windows
                    .running()
                    .iter()
                    .find(|running| desktop(&running.app).is_some_and(|it| it.id == entry.id))
                    .map(|running| running.windows.clone())
                    .unwrap_or_default(),
                app: App::Desktop(entry.clone()),
                pin: Some(pinned.id.clone()),
            },
            None => Item {
                app: App::Unmatched(None),
                windows: Vec::new(),
                pin: Some(pinned.id.clone()),
            },
        })
        .collect();

    items.extend(unpinned(windows).map(|running| Item {
        app: running.app.clone(),
        windows: running.windows.clone(),
        pin: None,
    }));

    items
}

fn unpinned(windows: &Windows) -> impl Iterator<Item = &windows::Running> {
    windows.running().iter().filter(|running| {
        !desktop(&running.app)
            .is_some_and(|entry| windows.pinned().iter().any(|pinned| pinned.id == entry.id))
    })
}

fn desktop(app: &App) -> Option<&DesktopEntry> {
    match app {
        App::Desktop(entry) => Some(entry),
        App::Unmatched(_) => None,
    }
}

// what a click on an item does
#[derive(Debug, Clone, PartialEq, Eq)]
enum Press {
    Focus(WindowId),

    // asks the app to close that window, as its own close button does
    Close(WindowId),

    Launch(Launch),

    // files dropped on the icon, which start the app with them
    Open { launch: Launch, files: Vec<PathBuf> },

    DesktopAction { launch: Launch, id: String },
}

#[derive(Clone)]
struct ContextTarget {
    monitor: String,
    at: Rect,
    edge: Edge,
}

impl ContextTarget {
    fn at(monitor: &str, origin: (f32, f32), edge: Edge, rect: Rect) -> Self {
        Self {
            monitor: monitor.to_owned(),
            at: Rect {
                x: origin.0 + rect.x,
                y: origin.1 + rect.y,
                ..rect
            },
            edge,
        }
    }
}

/*
 * the window after the focused one, round to the first, so clicks go through an app's windows;
 * the first while another app has the focus; a launch while none is open. None for an app without
 * a window or a command
 */
fn press(item: &Item) -> Option<Press> {
    let Some(first) = item.windows.first() else {
        return new_instance(item);
    };

    let next = item
        .windows
        .iter()
        .position(|window| window.focused)
        .and_then(|focused| item.windows.get(focused + 1))
        .unwrap_or(first);

    Some(Press::Focus(next.id))
}

// a new instance of the app, as for one not running, even while it runs. None for an app without
// an entry or a command
fn new_instance(item: &Item) -> Option<Press> {
    desktop(&item.app)?.launch.clone().map(Press::Launch)
}

// off the view thread, as niri's or the bus's answer may take its patience
fn carry_out(press: Press) {
    thread::spawn(move || {
        let done = match &press {
            Press::Focus(id) => window_action("FocusWindow", *id),
            Press::Close(id) => window_action("CloseWindow", *id),
            Press::Launch(launch) => launch.run(),
            Press::Open { launch, files } => launch.run_files(files),
            Press::DesktopAction { launch, id } => launch.run_action(id),
        };

        if let Err(error) = done {
            eprintln!("dock: {press:?}: {error}");
        }
    });
}

// the selected compositor's action on one window, by the id the Dock was given.
// Umbriel focuses through its hex id. Its IPC client has no close that names a window, so close
// does nothing there rather than handing that id to niri.
fn window_action(action: &str, id: WindowId) -> Result<(), String> {
    let umbriel = compositor::active() == Compositor::Umbriel;
    let hex = umbriel.then(|| umbriel::window_hex(id.0)).flatten();

    match window_request(umbriel, action, id, hex.as_deref()) {
        WindowRequest::Umbriel(request) => umbriel::request_action(&request),
        WindowRequest::Niri(request) => niri_window(&request),
        WindowRequest::None => Ok(()),
        WindowRequest::Missing => Err(format!("umbriel has no window {id:?}")),
    }
}

// which request one Dock action sends. Umbriel focuses by the hex its bridge holds for the id;
// close names no window there, so it sends nothing rather than the niri call the same id would build.
fn window_request(umbriel: bool, action: &str, id: WindowId, hex: Option<&str>) -> WindowRequest {
    if umbriel {
        return umbriel_request(action, hex);
    }

    WindowRequest::Niri(niri_window_action(action, id))
}

#[derive(Debug)]
enum WindowRequest {
    Umbriel(String),
    Niri(String),
    // a known Umbriel action that names no window, so nothing is sent
    None,
    // a focus whose bridged id Umbriel does not list
    Missing,
}

fn umbriel_request(action: &str, hex: Option<&str>) -> WindowRequest {
    match action {
        "FocusWindow" => hex.map_or(WindowRequest::Missing, |hex| {
            WindowRequest::Umbriel(umbriel::focus_window_action(hex))
        }),
        "CloseWindow" => WindowRequest::None,
        _ => WindowRequest::Missing,
    }
}

fn niri_window_action(action: &str, id: WindowId) -> String {
    format!(r#"{{"Action":{{"{action}":{{"id":{}}}}}}}"#, id.0)
}

fn niri_window(action: &str) -> Result<(), String> {
    match niri::act(action) {
        Ok(Acted::Done) => Ok(()),
        Ok(Acted::Unknown(why)) => Err(format!("niri gave no clear answer: {why}")),
        Err(error) => Err(error.to_string()),
    }
}

// pins the configured apps, at start and after a reload
pub fn pin() {
    feedback::watch();
    windows::pin(config::get().pinned.clone());
}

pub(crate) fn context_window(monitor: &Monitor) -> LayerWindow {
    context_menu::window(monitor)
}

// for `kanade status`
pub fn status() -> String {
    let windows = Windows::read();
    let items = items(&windows);

    let pinned = items
        .iter()
        .filter(|item| item.pinned() && !item.missing())
        .count();
    let mut line = format!(
        "dock: {pinned} pinned, {} running",
        items.iter().filter(|item| !item.windows.is_empty()).count()
    );

    let missing: Vec<&str> = windows
        .pinned()
        .iter()
        .filter(|pinned| pinned.entry.is_none())
        .map(|pinned| pinned.id.as_str())
        .collect();

    if !missing.is_empty() {
        line.push_str(&format!(", no .desktop file for {}", missing.join(" ")));
    }

    line
}

/*
 * the Dock laid out for a monitor, in the coordinates of its own window: that is a window of its
 * own beside the Island, or part of the Island's, once they are merged
 */
pub(crate) struct Laid {
    monitor: String,
    axes: Axes,
    place: Placement,

    // whether any app shows
    items: bool,

    // the window's size, which holds the row at its widest and its icons at their largest
    pub(crate) canvas: (f32, f32),
    margin: Margin,

    // the strip now, where the pane goes, behind the icons, and its corners' radius
    pub(crate) strip: Rect,
    pub(crate) radius: f32,

    // where the Dock extends beyond the strip as it slides and its icons rise

    // how far the pointer holds the Dock out of the Island it is folded into, 0 to 1; 1 otherwise
    pub(crate) held: f32,

    // how far the icons grown under the pointer pushed each side of a Dock around the Island out
    pub(crate) swelled: (f32, f32),

    // how far, 0 to 1, it is out, and aside for the Island
    shown: f32,
    aside: f32,

    // the icons and the dividers between, over the strip
    layers: Vec<Box<dyn Widget>>,

    // where the pointer reaches it, in its window; none while it takes none
    pub(crate) area: Option<Rect>,

    // how far the plate reaches past the Island's body toward the edge, for a Fold's dots at rest
    pub(crate) dots: f32,
}

/*
 * what the merged shell needs of the Dock before it draws: its window's size, how far its strip
 * stands off the edge at rest, and for the forms that put the Island among its icons, how much of
 * the row lies before the Island and after it; none while no app shows. Reading subscribes to the
 * apps
 */
#[derive(Clone, Copy)]
pub struct Extent {
    pub width: f32,
    pub height: f32,
    pub depth: f32,

    // the strip at rest, from its edge to the far side of its icons, and its gap around them
    pub strip: f32,
    pub inset: f32,

    // how far the icons reach out from the Island's body to either side, with the gap between
    pub before: f32,
    pub after: f32,

    // how much further out either side reaches, and the strip's far side, with the icons grown
    pub swell: f32,
    pub rise: f32,
}

// what `extent` was last worked out from, and the result: it runs every frame the Island morphs
type Worked = ((usize, usize), Size, u32, Along, Extent);

static WORKED: Mutex<Option<Worked>> = Mutex::new(None);

pub fn extent() -> Option<Extent> {
    let counts = {
        let windows = Windows::read();
        (
            windows.pinned().len(),
            unpinned(&windows).count() + feedback::leaving_count(),
        )
    };
    if counts == (0, 0) {
        return None;
    }

    let config = config::get();
    let size = Size::of(config.dock_size);
    let most = config.magnify.most();
    let along = config.dock_placement().anchor.along;

    if let Some((had, kept, magnified, placed, extent)) = WORKED.locked().as_ref()
        && *had == counts
        && *kept == size
        && *magnified == most.to_bits()
        && *placed == along
    {
        return Some(*extent);
    }

    let extent = worked(&row_pieces(counts.0, counts.1), size, most, along);

    *WORKED.locked() = Some((counts, size, most.to_bits(), along, extent));

    Some(extent)
}

fn worked(pieces: &[Piece], size: Size, most: f32, along: Along) -> Extent {
    let canvas = Canvas::of(&resting(pieces, size), size, most);
    let wings = wings(pieces, size, along);
    let swell = |rest: &Row| (widest(rest, size, most) - rest.width).max(0.0);

    Extent {
        width: canvas.width,
        height: canvas.height,
        depth: depth(size),
        strip: size.body(),
        inset: size.inset(),
        before: wings.before,
        after: wings.after,
        swell: swell(&wings.left).max(swell(&wings.right)),
        rise: size.icon * (most - 1.0),
    }
}

/*
 * where the Island stands in the row when it is its middle piece: `cut` pieces go before it, along
 * the Dock's side of its edge as the Dock sits there, all of them against an edge's end, half in
 * the middle. `before` and `after` are how far each side reaches from the body, with the gap
 */
struct Wings {
    cut: usize,
    left: Row,
    right: Row,
    before: f32,
    after: f32,
}

fn wings(pieces: &[Piece], size: Size, along: Along) -> Wings {
    let icons = pieces.iter().filter(|piece| **piece == Piece::Icon).count();
    let first = match along {
        Along::Left => 0,
        Along::Center => icons / 2,
        Along::Right => icons,
    };

    let mut cut = 0;
    let mut seen = 0;

    for (index, piece) in pieces.iter().enumerate() {
        if first > 0 && *piece == Piece::Icon {
            seen += 1;

            if seen == first {
                cut = index + 1;
                break;
            }
        }
    }

    let left = resting(&pieces[..cut], size);
    let right = resting(&pieces[cut..], size);
    let reach = |row: &Row, any: bool| {
        if any {
            row.width - 2.0 * size.inset() + size.gap
        } else {
            0.0
        }
    };
    let (before, after) = (reach(&left, cut > 0), reach(&right, cut < pieces.len()));

    Wings {
        cut,
        left,
        right,
        before,
        after,
    }
}

/*
 * lays the Dock out on `monitor`. Merged, it never steps aside for the Island or hides, and its
 * window has no margin of its own: the shell puts it where it goes
 */
pub(crate) fn lay(monitor: &Monitor, merged: bool) -> Laid {
    // reading subscribes this window to the running apps and the pointer over its own output
    let (items, appearances) = feedback::row();
    let design = design::current();
    let pointers = Pointers::read_part(&monitor.name);

    let config = config::get();
    let place = config.dock_placement();

    // merged, a Crown's icons grow over the Island's body just in from the plate, as they do over anything
    let most = config.magnify.most();
    let size = Size::of(config.dock_size);
    let now = clock::now();

    // dark, as the pane under them is dark, not the palette's background
    let roles = theme::island();
    let pieces = pieces(&items);

    let pointer = pointers.by.get(&monitor.name);
    let drag = pointers.drag(&monitor.name);
    let autohide = autohides(place);

    // our springs, pointer smoothing, and launch bounces, so the view asks for frames until settled
    if pointer.is_some_and(|pointer| {
        moving(&pointer.grow, config.island.motion, now)
            || autohide && moving(&pointer.shown, config.island.motion, now)
    }) || pointer_moving(&monitor.name, config.island.motion, now)
        || has_active_bounce(now, &config)
    {
        request_frame();
    }

    let grow = pointer.map_or(0.0, |pointer| pointer.grow(config.island.motion, now));
    let shown = if autohide {
        pointer.map_or(0.0, |pointer| pointer.shown(config.island.motion, now))
    } else {
        1.0
    };

    // laid out along its edge and across it, then turned to stand on a side edge
    let axes = Axes::of(place.anchor);
    let along = place.anchor.sits();
    let far = matches!(place.anchor.edge, Edge::Bottom | Edge::Right);

    let rest = resting(&pieces, size);
    let canvas = Canvas::of(&rest, size, most);
    let rest_left = canvas.left(along, rest.width, None);

    let (covered, crossing) = if merged {
        (0.0, false)
    } else {
        covered(
            monitor,
            place.anchor,
            canvas.width,
            (rest_left, rest_left + rest.width),
            depth(size),
            now,
        )
    };

    let drawn = {
        let mut drawn = DRAWN.locked();
        let last = drawn.get(&monitor.name).copied();
        let next = Drawn::next(
            last,
            autohide,
            config.island.motion,
            shown,
            covered,
            config.animation_speed,
            now,
        );

        drawn.insert(monitor.name.clone(), next);
        next
    };

    let (shown, aside) = (drawn.shown, drawn.aside);

    // the Island's spring growing past or back from its small forms, and the Dock easing after it
    if crossing || drawn.easing(covered, now, config.animation_speed) {
        request_frame();
    }

    let extra = grow * (most - 1.0);

    let cursor = pointer.and_then(|_| pointer_at(&monitor.name, config.island.motion, now, size));
    let grown = cursor
        .filter(|_| extra > 0.0)
        .map(|(_, x)| rest.grown(size, along, x - rest_left, extra));
    let row = grown.as_ref().unwrap_or(&rest);

    // the point under the pointer stays under it as the row grows around it
    let held = cursor.map(|(target, _)| hold_cursor(&rest, row, rest_left, target));
    let left = canvas.left(along, row.width, held);

    let strip_y = strip_y(far, size, canvas.height, shown);
    let lift = if merged { balance(far, size) } else { 0.0 };
    let strip = axes.rect(Rect {
        x: left,
        y: strip_y,
        width: row.width,
        height: size.body(),
    });
    let (window_width, window_height) = axes.size(canvas.width, canvas.height);

    let context_origin = if merged {
        merge::shell(monitor).map_or((0.0, 0.0), |shell| {
            let origin = surface_origin(
                monitor,
                config.island_placement().anchor,
                shell.size,
                Margin::default(),
            );
            (origin.0 + shell.dock.0, origin.1 + shell.dock.1)
        })
    } else {
        surface_origin(
            monitor,
            place.anchor,
            (window_width, window_height),
            margin(place.anchor),
        )
    };

    let mut layers: Vec<Box<dyn Widget>> = Vec::new();
    let mut slots = items.iter().zip(appearances);

    // the pins the row holds, a slot `pitch` apart at rest, and which of them is reached
    let pinned = items.iter().filter(|item| item.pinned()).count();
    let pitch = size.icon + size.gap;
    let mut pin_index = 0;

    // Probes need coverage, and a hidden strip needs its trigger, but neither
    // needs icon widgets, desktop actions, or image lookups.
    let icons = if kanade_runtime::visibility_only() || (!merged && (aside >= 1.0 || shown <= 0.0))
    {
        &[]
    } else {
        pieces.as_slice()
    };
    let takes_drops = shown >= 1.0 && aside <= 0.0;
    for (piece, span) in icons.iter().zip(&row.spans) {
        let x = left + span.x;

        match piece {
            Piece::Divider => {
                if let Some(line) = divider(
                    axes,
                    size,
                    Rect {
                        x,
                        y: strip_y + lift + if far { size.inset() } else { DOT_ROOM },
                        width: DIVIDER,
                        height: size.icon,
                    },
                    design.separator,
                    takes_drops.then_some(monitor.name.as_str()),
                    &roles,
                ) {
                    layers.push(Box::new(line));
                }
            }
            Piece::Icon => {
                let Some((item, appearance)) = slots.next() else {
                    break;
                };
                let pins = item.pinned().then(|| {
                    let from = pin_index;
                    pin_index += 1;

                    Pins {
                        from,
                        pinned,
                        pitch,
                        drag,
                        motion: config.island.motion,
                    }
                });
                let side = span.width;
                let item_lift = icon_lift(side / size.icon, most);

                let at = axes.rect(Rect {
                    x,
                    y: slot_y(far, size, strip_y + lift, side + item_lift),
                    width: side,
                    height: side + DOT_ROOM + item_lift,
                });

                layers.push(Box::new(
                    slot(
                        item,
                        side,
                        far,
                        axes,
                        Look {
                            roles: &roles,
                            appearance,
                            design,
                            live: true,
                            takes_drops,
                            lift: item_lift,
                            bounce: active_bounce(item, now, &config),
                        },
                        ContextTarget::at(&monitor.name, context_origin, place.anchor.edge, at),
                        pins,
                    )
                    .translate(at.x, at.y),
                ));
            }
        }
    }

    let area = if aside > 0.0 {
        // nothing, so a click meant for the Island growing over the Dock reaches it
        None
    } else if shown <= 0.0 {
        // only a strip on the screen's edge, which brings the Dock back
        Some(axes.rect(Rect {
            x: rest_left,
            y: if far { canvas.height - TRIGGER } else { 0.0 },
            width: rest.width,
            height: TRIGGER,
        }))
    } else {
        /*
         * the strip down to the edge where it stands, and while it is hovered, up to its tallest
         * icon: a click just past the icons still reaches the window there
         */
        let tallest = if pointer.is_some_and(|pointer| pointer.inside) {
            row.tallest(size)
        } else {
            1.0
        };
        let (y, height) = reached(
            far,
            size,
            canvas.height,
            strip_y + lift,
            size.icon * tallest + icon_lift(tallest, most),
        );

        Some(axes.rect(Rect {
            x: left.floor(),
            y,
            width: (left + row.width).ceil() - left.floor(),
            height,
        }))
    };

    Laid {
        monitor: monitor.name.clone(),
        axes,
        place,
        items: !items.is_empty(),
        canvas: (window_width, window_height),
        margin: margin(place.anchor),
        strip,
        radius: tray_radius(size),
        held: 1.0,
        swelled: (0.0, 0.0),
        shown,
        aside,
        layers,
        area: area.filter(|_| !items.is_empty()),
        dots: 0.0,
    }
}

/*
 * the merged row centers the Island's `body` with its `radius` between the Dock's icons. folded
 * icons unfold on pointer reach or a small form, then fold back when a Surface opens; `reach` also
 * extends the Dock's hover target
 */
pub(crate) fn between(
    monitor: &Monitor,
    shell: &merge::Shell,
    body: Rect,
    radius: f32,
    reach: Rect,
) -> Laid {
    let (items, appearances) = feedback::row();
    let design = design::current();
    let pointers = Pointers::read_part(&monitor.name);

    let config = config::get();
    let place = config.dock_placement();
    let size = Size::of(config.dock_size);
    let now = clock::now();
    let roles = theme::island();
    let pieces = pieces(&items);
    let far = place.anchor.edge == Edge::Bottom;
    let folds = shell.form == Merge::Fold;
    let lift = balance(far, size);

    let pointer = pointers.by.get(&monitor.name);
    let drag = pointers.drag(&monitor.name);

    if pointer.is_some_and(|pointer| {
        moving(&pointer.grow, config.island.motion, now)
            || folds && moving(&pointer.shown, config.island.motion, now)
    }) || pointer_moving(&monitor.name, config.island.motion, now)
        || has_active_bounce(now, &config)
    {
        request_frame();
    }

    // the pointer's hold on it, then how much the Island being a small form leaves it open
    let held = if folds {
        pointer.map_or(0.0, |pointer| pointer.shown(config.island.motion, now))
    } else {
        1.0
    };
    let unfold = shell.unfold(held, body.height);

    let wings = wings(&pieces, size, place.anchor.along);

    /*
     * the icons grow toward the pointer as they do alone, each side laid out from the body, which
     * stays where it is: what grows pushes the icons past it outward, and the plate with them
     */
    let extra = pointer.map_or(0.0, |pointer| pointer.grow(config.island.motion, now))
        * (config.magnify.most() - 1.0)
        * unfold.min(1.0);
    let grown = pointer
        .filter(|_| extra > 0.0)
        .and_then(|_| pointer_at(&monitor.name, config.island.motion, now, size))
        .map(|(_, x)| {
            (
                wings
                    .left
                    .grown(size, Along::Right, wings.left.width + (x - body.x), extra),
                wings
                    .right
                    .grown(size, Along::Left, x - body.right(), extra),
            )
        });
    let (left, right) = match &grown {
        Some((left, right)) => (left, right),
        None => (&wings.left, &wings.right),
    };
    let swelled = (
        left.width - wings.left.width,
        right.width - wings.right.width,
    );

    /*
     * folded and at rest the apps running show as dots between the body and the edge, which the
     * plate holds while the icons are in it; they take no more room than the strip has, and the
     * plate is the strip once they are out, so nothing jumps as the Fold unfolds
     */
    let dots = if folds { DOT_ROOM } else { 0.0 };
    let rest = shell.dotted(body, dots);
    let plate = shell.plate(rest, radius, unfold, swelled);

    // the icons nearest the Island come out first and go in last
    let icons_before = pieces[..wings.cut]
        .iter()
        .filter(|piece| **piece == Piece::Icon)
        .count();
    let icons_after = pieces[wings.cut..]
        .iter()
        .filter(|piece| **piece == Piece::Icon)
        .count();
    let stagger = icons_before.max(icons_after).saturating_sub(1).max(1) as f32;
    let alpha = |near: usize| {
        if folds {
            ((unfold - STAGGER * near as f32 / stagger) / (1.0 - STAGGER)).clamp(0.0, 1.0)
        } else {
            1.0
        }
    };

    let origin = surface_origin(
        monitor,
        config.island_placement().anchor,
        shell.size,
        Margin::default(),
    );
    let context_origin = (origin.0 + shell.dock.0, origin.1 + shell.dock.1);
    let mut layers: Vec<Box<dyn Widget>> = Vec::new();
    let mut slots = items.iter().zip(appearances.iter().copied());
    let axes = Axes::of(place.anchor);

    // the pins the row holds, a slot `pitch` apart at rest, and which of them is reached
    let pinned = items.iter().filter(|item| item.pinned()).count();
    let pitch = size.icon + size.gap;
    let mut pin_index = 0;

    /*
     * folded, the icons are inside the body at rest, so the apps running show as their dots alone,
     * along the body's side on the Dock's edge: what the icons bring with them as they come out, and
     * no row at all while a larger body, as a Surface, holds them in
     */
    if folds {
        let rest = shell.unfold(1.0, body.height) * (1.0 - unfold);
        let running: Vec<_> = items
            .iter()
            .zip(&appearances)
            .filter_map(|(item, appearance)| {
                (!appearance.leaving && !item.windows.is_empty())
                    .then_some((item, appearance.length))
            })
            .collect();

        if rest > 0.0 && !running.is_empty() {
            let room = body.width - 2.0 * size.inset();
            let pitch = room / running.len() as f32;

            for (index, (item, length)) in running.into_iter().enumerate() {
                let Some((width, height, color)) =
                    dot(item, axes, &roles, design.indicator, length)
                else {
                    continue;
                };
                let centre = body.x + size.inset() + pitch * (index as f32 + 0.5);

                layers.push(Box::new(
                    Rectangle::new()
                        .width(width)
                        .height(height)
                        .radius(DOT / 2.0)
                        .fill(color)
                        .opacity(rest)
                        .translate(
                            centre - width / 2.0,
                            // between the body and the edge, where the icon's own dot stands once out
                            if far {
                                plate.rect.bottom() - BELOW - DOT
                            } else {
                                plate.rect.y + BELOW
                            },
                        ),
                ));
            }
        }
    }

    for (index, piece) in pieces.iter().enumerate() {
        let before = index < wings.cut;
        let (span, near) = if before {
            let span = left.spans[index];
            let near = pieces[index + 1..wings.cut]
                .iter()
                .filter(|piece| **piece == Piece::Icon)
                .count();

            (span, near)
        } else {
            let span = right.spans[index - wings.cut];
            let near = pieces[wings.cut..index]
                .iter()
                .filter(|piece| **piece == Piece::Icon)
                .count();

            (span, near)
        };

        // where it stands with the icons all out, and how far out of the body it is
        let full = if before {
            body.x - left.width + span.x
        } else {
            body.right() + size.gap - size.inset() + span.x
        };
        let edge = if before { body.x } else { body.right() };
        let x = edge + unfold * (full - edge);
        let alpha = alpha(near);
        let takes_drops = unfold >= 1.0 && alpha >= 1.0;

        match piece {
            Piece::Divider => {
                if alpha <= 0.0 {
                    continue;
                }
                if let Some(line) = divider(
                    axes,
                    size,
                    Rect {
                        x,
                        y: shell.strip + lift + if far { size.inset() } else { DOT_ROOM },
                        width: DIVIDER,
                        height: size.icon,
                    },
                    design.separator,
                    takes_drops.then_some(monitor.name.as_str()),
                    &roles,
                ) {
                    layers.push(Box::new(line.opacity(alpha)));
                }
            }
            Piece::Icon => {
                let Some((item, appearance)) = slots.next() else {
                    break;
                };
                let pins = item.pinned().then(|| {
                    let from = pin_index;
                    pin_index += 1;

                    Pins {
                        from,
                        pinned,
                        pitch,
                        drag,
                        motion: config.island.motion,
                    }
                });

                if alpha <= 0.0 {
                    continue;
                }

                // growing out of the Island, from a little smaller
                let grown = span.width;
                let side = if folds {
                    grown * (0.7 + 0.3 * alpha)
                } else {
                    grown
                };
                let item_lift = icon_lift(grown / size.icon, config.magnify.most());
                let at = Rect {
                    x: x + (grown - side) / 2.0,
                    y: slot_y(far, size, shell.strip + lift, side + item_lift),
                    width: side,
                    height: side + DOT_ROOM + item_lift,
                };

                layers.push(Box::new(
                    slot(
                        item,
                        side,
                        far,
                        axes,
                        Look {
                            roles: &roles,
                            appearance,
                            design,
                            live: alpha >= 0.5,
                            takes_drops,
                            lift: item_lift,
                            bounce: active_bounce(item, now, &config),
                        },
                        ContextTarget::at(&monitor.name, context_origin, place.anchor.edge, at),
                        pins,
                    )
                    .opacity(alpha)
                    .translate(at.x, at.y),
                ));
            }
        }
    }

    // from the edge down to the plate's far side, or the tallest icon's, so a click just short of an icon reaches it
    let area = {
        let tallest = if pointer.is_some_and(|pointer| pointer.inside) {
            left.tallest(size).max(right.tallest(size))
        } else {
            1.0
        };
        let reach_side = size.icon * tallest + icon_lift(tallest, config.magnify.most());
        let top = slot_y(far, size, shell.strip + lift, reach_side);
        let (y, height) = if far {
            let y = plate.rect.y.min(top).floor().max(0.0);

            (y, shell.size.1 - y)
        } else {
            let bottom = plate.rect.bottom().max(top + DOT_ROOM + reach_side);

            (0.0, bottom.ceil().min(shell.size.1))
        };
        let area = Rect {
            x: plate.rect.x.floor(),
            y,
            width: plate.rect.right().ceil() - plate.rect.x.floor(),
            height,
        };

        if folds { area.around(reach) } else { area }
    };

    Laid {
        monitor: monitor.name.clone(),
        axes,
        place,
        items: !items.is_empty(),
        canvas: shell.size,
        margin: margin(place.anchor),
        strip: plate.rect,
        radius: plate.radius,
        held,
        swelled,
        shown: 1.0,
        aside: 0.0,
        layers,
        area: (!items.is_empty()).then_some(area),
        dots,
    }
}

impl Laid {
    // what the shell's scene needs of the layout, apart from what it draws
    pub(crate) fn fit(&self) -> scene::Dock {
        scene::Dock {
            strip: self.strip,
            radius: self.radius,
            held: self.held,
            swelled: self.swelled,
            area: self.area,
            dots: self.dots,
        }
    }

    /*
     * what the pointer tells the Dock: a target as big as `area`, and the icons and dividers over
     * the pane, each drawn in the window's coordinates. The target takes the pointer where the
     * Dock does and no more. In the Island's window, which it overlaps, it takes the Island's moves
     * too, which it passes on to `island` as they are over the Dock's window
     */
    pub(crate) fn drawn(self, island: Option<Rc<dyn Fn(f32, f32)>>) -> (Rectangle, Stack) {
        let moved = self.monitor.clone();
        let hovered = self.monitor;
        let axes = self.axes;
        let area = self.area.unwrap_or(Rect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        });

        let hover = Rectangle::new()
            .width(area.width)
            .height(area.height)
            .translate(area.x, area.y)
            .align_child(Start, Start)
            .on_hover(move |inside| hover(&hovered, inside));

        let hover = hover.on_move(move |point| {
            let (x, y) = (area.x + point.x, area.y + point.y);

            pointed(&moved, axes.along(x, y));

            if let Some(island) = &island {
                island(x, y);
            }
        });

        (hover, Stack::new(self.layers))
    }
}

/* the hidden Dock window when its plate is drawn with the Island */
fn merged(_monitor: &Monitor) -> LayerWindow {
    let place = config::get().dock_placement();

    LayerWindow::new()
        .width(1.0)
        .height(1.0)
        .anchor_vertical(place.anchor.vertical())
        .anchor_horizontal(place.anchor.horizontal())
        .layer(Layer::Top)
        .space(Zone::Ignore)
        .namespace("kanade-dock")
        .visible(false)
        .click_through()
        .child(Rectangle::new().width(1.0).height(1.0))
}

// one window per monitor, hidden while there are no items, or while the Island's window draws it
pub fn window(monitor: &Monitor) -> LayerWindow {
    let _output = crate::theme::Output::enter(&monitor.name);
    crate::umbriel_config::rules::with_surface("kanade-dock", || build_window(monitor))
}

fn build_window(monitor: &Monitor) -> LayerWindow {
    if merge::form().is_some() {
        return merged(monitor);
    }

    let laid = lay(monitor, false);

    let place = laid.place;
    let (window_width, window_height) = laid.canvas;
    let margin = laid.margin;
    let strip_at = laid.strip;
    let tray_r = laid.radius;
    let (shown, aside, items, area) = (laid.shown, laid.aside, laid.items, laid.area);
    let body = |at: Rect| pane::Body {
        x: at.x + margin.left as f32,
        y: at.y + margin.top as f32,
        width: at.width,
        height: at.height,
        radius: tray_r,
        join: None,
    };

    let visible = items && aside < 1.0;
    if kanade_runtime::visibility_only() {
        return LayerWindow::new()
            .width(window_width)
            .height(window_height)
            .visible(visible);
    }

    let hover = if !visible {
        Rectangle::new()
            .width(window_width)
            .height(window_height)
            .align_child(Start, Start)
    } else if shown <= 0.0 {
        let (target, _) = laid.drawn(None);
        Rectangle::new()
            .width(window_width)
            .height(window_height)
            .align_child(Start, Start)
            .child(target)
    } else {
        let strip = pane::tray_layer(pane::Pane {
            width: strip_at.width,
            height: strip_at.height,
            radius: tray_r,
            united: None,
        })
        .translate(strip_at.x, strip_at.y);

        let (target, icons) = laid.drawn(None);
        Rectangle::new()
            .width(window_width)
            .height(window_height)
            .align_child(Start, Start)
            .opacity(1.0 - aside)
            .child(Stack::new(vec![
                Box::new(target),
                Box::new(strip),
                Box::new(icons),
            ]))
    };

    LayerWindow::new()
        .width(window_width)
        .height(window_height)
        .anchor_vertical(place.anchor.vertical())
        .anchor_horizontal(place.anchor.horizontal())
        .margin(margin)
        .layer(Layer::Top)
        // the reserving window keeps windows off the strip, so this one may cover its own
        .space(Zone::Ignore)
        .namespace("kanade-dock")
        .visible(visible)
        // the strip's outline in the window, which the margins offset in the pane's canvas; aside
        // is how far it has faded for the Island, so the blur is asked for only while it shows
        // whole: the compositor's blur cannot fade, and switching it under an opaque strip is not
        // seen, while switching it mid-fade would pop under a strip still there to be read
        .blur(pane::blurred(
            (visible
                && pane::blurs(shown)
                && aside <= 0.0
                && !view::covered(monitor, || IslandService::read().overview()))
            .then(|| body(strip_at)),
            (margin.left as f32, margin.top as f32),
        ))
        .input_region(
            area.filter(|_| visible)
                .map(view::input_area)
                .into_iter()
                .collect(),
        )
        .child(hover)
}

/*
 * `dock.reserve` reserves the larger of the Dock's strip and the Island's same-edge reserve; when
 * the Island covers it, no Dock reserve remains. the reserve window leaves room for icon growth;
 * another bar's reserve stacks beneath it while the Dock stays at the edge and draws over the bar
 */
pub fn reserve(_monitor: &Monitor) -> LayerWindow {
    let items = {
        let windows = Windows::read();
        !windows.pinned().is_empty() || !windows.running().is_empty()
    };
    let config = config::get();
    let place = config.dock_placement();
    let body = Size::of(config.dock_size).body();
    let reserved = island_room(place.anchor) + body + EDGE_GAP - island_reserved(place.anchor);
    let (width, height) = Axes::of(place.anchor).size(1.0, reserved.max(1.0));

    // held to its edge alone, so the runtime reserves its thickness off that edge
    let (vertical, horizontal) = if place.anchor.sideways() {
        (Vertical::Middle, place.anchor.horizontal())
    } else {
        (place.anchor.vertical(), Horizontal::Middle)
    };

    LayerWindow::new()
        .width(width)
        .height(height)
        .anchor_vertical(vertical)
        .anchor_horizontal(horizontal)
        .layer(Layer::Bottom)
        .space(Zone::Reserve)
        .namespace("kanade-dock-reserve")
        .visible(
            place.reserve
                && !autohides(place)
                && items
                && reserved > 0.0
                && merge::form().is_none(),
        )
        .click_through()
        .child(Rectangle::new().width(Parent).height(Parent))
}

// off the screen's side the Dock sits against, as off its edge, and past the Island on its place
fn surface_origin(
    monitor: &Monitor,
    anchor: Anchor,
    size: (f32, f32),
    margin: Margin,
) -> (f32, f32) {
    let x = match anchor.horizontal() {
        Horizontal::Left => margin.left as f32,
        Horizontal::Middle => {
            (monitor.width as f32 - size.0 + margin.left as f32 - margin.right as f32) / 2.0
        }
        Horizontal::Right => monitor.width as f32 - size.0 - margin.right as f32,
    };
    let y = match anchor.vertical() {
        Vertical::Top => margin.top as f32,
        Vertical::Middle => {
            (monitor.height as f32 - size.1 + margin.top as f32 - margin.bottom as f32) / 2.0
        }
        Vertical::Bottom => monitor.height as f32 - size.1 - margin.bottom as f32,
    };

    (x, y)
}

fn margin(anchor: Anchor) -> Margin {
    let side = EDGE_GAP as i32;
    let edge = island_room(anchor) as i32;

    let mut margin = match anchor.sits() {
        Along::Left => Margin {
            left: side,
            ..Margin::default()
        },
        Along::Right => Margin {
            right: side,
            ..Margin::default()
        },
        Along::Center => Margin::default(),
    };

    match anchor.edge {
        Edge::Top => margin.top = edge,
        Edge::Bottom => margin.bottom = edge,
        Edge::Left => margin.left = edge,
        Edge::Right => margin.right = edge,
    }

    margin
}

/*
 * beside the Island, its room clears small forms and hover reach, with either side or edge allowed
 * to center. Reserved room stays fixed as the Dock grows; on the far side, the Dock sits at the
 * edge and yields if the Island reaches it
 */
fn island_room(anchor: Anchor) -> f32 {
    // merged, the Island's window holds it, and there is no beside
    if merge::form().is_some() {
        return 0.0;
    }

    room_for(config::get().island_placement().anchor, anchor)
}

/*
 * what the Island's own reserve keeps off the Dock's edge already, as layer-shell stacks the
 * reserves on one edge: the Dock's then keeps off only the rest of its own, whether beside the
 * Island or along the edge from it
 */
fn island_reserved(anchor: Anchor) -> f32 {
    if config::get().island_placement().anchor.edge == anchor.edge {
        view::reserved()
    } else {
        0.0
    }
}

/*
 * the Dock's strip on `monitor`, and the edge it sits on, which what hangs from the Island, as the
 * Banners, keeps clear of: as far out, along the edge and off it, as its icons grow under the
 * pointer, so nothing steps aside as they do; none while off, hiding under autohide, or with no app to show. Reading
 * subscribes to the apps
 */
pub fn strip(monitor: &Monitor) -> Option<(geometry::Edge, Rect)> {
    let items = items(&Windows::read());
    let place = config::get().dock_placement();

    if !modules::on("dock")
        || merge::form().is_some()
        || autohides(place)
        || items.is_empty()
        || monitor.width == 0
        || monitor.height == 0
    {
        return None;
    }

    band(monitor, place, &items, 0.0).map(|strip| (place.anchor.hang().edge, strip))
}

/*
 * the Dock's strip on `monitor` while it shows there, and the edge it sits on: what a menu opened
 * from one of its icons keeps clear of. `strip` answers for what must keep off the Dock even as it
 * hides (a Banner); none under autohide. It reaches off the edge as far as its icons grow, and
 * `BOUNCE` further. Merged, the shell lays the Dock out and the strip lands in the same place, so a
 * menu keeps clear of it there too
 */
pub fn standing(monitor: &Monitor) -> Option<(Edge, Rect)> {
    let items = items(&Windows::read());
    let config = config::get();
    let place = config.dock_placement();

    if !modules::on("dock") || items.is_empty() {
        return None;
    }

    if let Some(shell) = merge::shell(monitor) {
        let origin = surface_origin(
            monitor,
            config.island_placement().anchor,
            shell.size,
            Margin::default(),
        );
        let (extent, plate) = (&shell.extent, origin.1 + shell.strip);

        // the plate, and past it as far as its icons grow and its spring swings; along the edge the
        // whole window is the Dock's, and a menu clears the near side alone
        let (y, edge) = match place.anchor.edge {
            Edge::Top => (plate, Edge::Top),
            _ => (plate - extent.rise - BOUNCE, Edge::Bottom),
        };

        return Some((
            edge,
            Rect {
                x: 0.0,
                y,
                width: monitor.width as f32,
                height: extent.strip + extent.rise + BOUNCE,
            },
        ));
    }

    // `band` already reaches off the edge as far as the icons grow; BOUNCE further is the farthest
    // the slide's spring swings the strip past its place
    let beyond = BOUNCE;

    band(monitor, place, &items, beyond).map(|strip| (place.anchor.edge, strip))
}

/*
 * the Dock's strip on `monitor` where it stands at rest: as far out, along the edge and off it, as
 * its icons grow under the pointer, and `beyond` further than that; none with no app to show
 */
fn band(monitor: &Monitor, place: Placement, items: &[Item], beyond: f32) -> Option<Rect> {
    if items.is_empty() || monitor.width == 0 || monitor.height == 0 {
        return None;
    }

    let config = config::get();
    let most = config.magnify.most();
    let size = Size::of(config.dock_size);
    let pieces = pieces(items);
    let canvas = Canvas::of(&resting(&pieces, size), size, most);

    Some(dock_strip(
        (monitor.width as f32, monitor.height as f32),
        place.anchor,
        canvas.width,
        reach(place.anchor.sits(), canvas.width, canvas.widest),
        island_room(place.anchor),
        depth(size) + size.icon * (most - 1.0) + beyond,
    ))
}

/*
 * where in its window the row can be, grown to `widest`: against a side it only reaches as far
 * as it grows from there, centered it may stand anywhere the window allows
 */
fn reach(along: Along, window: f32, widest: f32) -> (f32, f32) {
    match along {
        Along::Left => (0.0, widest.min(window)),
        Along::Right => ((window - widest).max(0.0), window),
        Along::Center => (0.0, window),
    }
}

// how far off its edge, past the Island beside it, the Dock's strip reaches at rest
fn depth(size: Size) -> f32 {
    EDGE_GAP + size.body()
}

// the Dock's icons in order, pinned ones apart from the rest
fn pieces(items: &[Item]) -> Vec<Piece> {
    let pinned = items.iter().take_while(|item| item.pinned()).count();
    row_pieces(pinned, items.len() - pinned)
}

fn row_pieces(pinned: usize, unpinned: usize) -> Vec<Piece> {
    let divided = pinned > 0 && unpinned > 0;
    let mut pieces = vec![Piece::Icon; pinned + unpinned + usize::from(divided)];
    if divided {
        pieces[pinned] = Piece::Divider;
    }
    pieces
}

fn room_for(island: Anchor, dock: Anchor) -> f32 {
    if beside(island, dock) {
        let peek = geometry::TOP + island.thickness(geometry::PEEK);

        peek.max(geometry::rest_reach(island.hang(), SATELLITES)) + geometry::HOVER_PADDING
    } else {
        0.0
    }
}

fn beside(island: Anchor, dock: Anchor) -> bool {
    island.edge == dock.edge
        && (island.sits() == dock.sits()
            || island.sits() == Along::Center
            || dock.sits() == Along::Center)
}

// Coverage follows changing visibility too: a Reduced dot starts transparent at its final place.
fn coverage_pending(
    heading: Option<Shape>,
    drawn: bool,
    satellites: &Satellites,
    now: Instant,
) -> bool {
    heading.is_some() || drawn && (satellites.moving(now) || satellites.visibility_pending(now))
}

/*
 * how far (0..1) the Dock yields to an overlapping Island body or Satellite: the body reaching
 * across the row now, or where it heads, sends the fade toward 0; on another edge it goes back
 * to 1 at once. Pointer magnification never triggers fade-out.
 */
fn covered(
    monitor: &Monitor,
    anchor: Anchor,
    canvas_width: f32,
    row: (f32, f32),
    depth: f32,
    now: Instant,
) -> (f32, bool) {
    let island_anchor = config::get().island_placement().anchor;
    let room = room_for(island_anchor, anchor);
    let island = IslandService::read();
    let satellites = island.satellites(&monitor.name);

    // none under niri's overview, where the Island draws none
    let drawn = !island.overview();
    let shown = if drawn {
        satellites.shown(now)
    } else {
        Vec::new()
    };
    let island_canvas = view::canvas(monitor);
    let body = island.shape(&monitor.name, now);
    let heading = island.heading(&monitor.name, now);
    let pending = coverage_pending(heading, drawn, satellites, now);

    // On another edge, follow geometry and visibility changes in the output's coordinates.
    if island_anchor.edge != anchor.edge {
        let output = (monitor.width as f32, monitor.height as f32);
        let strip = dock_strip(output, anchor, canvas_width, row, room, depth);
        let hits = |shape: Shape| {
            let reach = island_reach(
                geometry::bounded(shape, island_canvas),
                island_anchor.hang(),
                island_canvas,
                &shown,
            );

            overlap(
                geometry::placed(reach, island_anchor.hang(), island_canvas, output),
                strip,
            )
        };

        let covered = if hits(body) || heading.is_some_and(hits) {
            1.0
        } else {
            0.0
        };

        return (covered, pending);
    }

    // the output and the Island's window along their edge
    let axes = Axes::of(anchor);
    let width = axes.along(monitor.width as f32, monitor.height as f32);
    let island_width = axes.along(island_canvas.width, island_canvas.height);

    // whether the Island at a shape, with its Satellites as they are now, reaches across the row
    let reach = |shape: Shape| {
        let span = island_span(
            geometry::bounded(shape, island_canvas),
            island_anchor.hang(),
            island_canvas,
            &shown,
        );

        reaches(
            width,
            island_anchor,
            island_width,
            span,
            anchor,
            canvas_width,
            row,
        )
    };

    let covered = coverage(
        room,
        reach(body) || heading.is_some_and(reach),
        island_anchor.thickness(body),
        island_anchor,
    );

    (
        covered,
        pending
            && near(
                width,
                island_anchor,
                island_width,
                anchor,
                canvas_width,
                row,
            ),
    )
}

/*
 * how far the Dock `room` off the edge is aside for an Island body `height` tall, which `reaches`
 * across the row now or where it heads: beside it, as far as the body has grown toward it; across
 * the edge, at once. None for an Island anywhere else along the edge
 */
fn coverage(room: f32, reaches: bool, thickness: f32, island: Anchor) -> f32 {
    if !reaches {
        0.0
    } else if room > 0.0 {
        fade(thickness, island, room)
    } else {
        1.0
    }
}

/*
 * whether anything the Island draws on the Dock's edge may reach the row: its window, which holds
 * its body, Satellites and their bounces, does. Its spring may swing past where it heads, and its
 * dots pass where they slide, so while it moves the Dock watches it frame by frame, not ahead
 */
fn near(
    width: f32,
    island: Anchor,
    island_width: f32,
    dock: Anchor,
    canvas_width: f32,
    row: (f32, f32),
) -> bool {
    island.edge == dock.edge
        && reaches(
            width,
            island,
            island_width,
            (0.0, island_width),
            dock,
            canvas_width,
            row,
        )
}

/*
 * where along its edge, across its window, the Island's body and its Satellites, at their slots
 * and how far out, reach at a shape
 */
fn island_span(
    shape: Shape,
    hang: Hang,
    canvas: geometry::Canvas,
    shown: &[Shown<'_>],
) -> (f32, f32) {
    let reach = island_reach(shape, hang, canvas, shown);

    if hang.sideways() {
        (reach.y, reach.y + reach.height)
    } else {
        (reach.x, reach.right())
    }
}

// what in its window the Island's body and its Satellites, at their slots and how far out, cover
fn island_reach(shape: Shape, hang: Hang, canvas: geometry::Canvas, shown: &[Shown<'_>]) -> Rect {
    let body = geometry::body(shape, hang, canvas);

    shown.iter().fold(body, |reach, dot| {
        reach.around(dot.placement(body, hang, canvas))
    })
}

/*
 * the Dock's strip at rest on the output: its `row` along its window `canvas_width` long, `room`
 * off its edge and `depth` deep
 */
fn dock_strip(
    (width, height): (f32, f32),
    dock: Anchor,
    canvas_width: f32,
    row: (f32, f32),
    room: f32,
    depth: f32,
) -> Rect {
    let axes = Axes::of(dock);
    let length = axes.along(width, height);
    let start = match dock.sits() {
        Along::Left => EDGE_GAP,
        Along::Center => (length - canvas_width) / 2.0,
        Along::Right => length - EDGE_GAP - canvas_width,
    };
    let from = match dock.edge {
        Edge::Top | Edge::Left => room,
        Edge::Bottom => height - room - depth,
        Edge::Right => width - room - depth,
    };

    axes.rect(Rect {
        x: start + row.0,
        y: from,
        width: row.1 - row.0,
        height: depth,
    })
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.y + b.height && b.y < a.y + a.height
}

/*
 * whether the Island, across `span` of its window `island_width` long on the same edge of an output
 * `width` long, reaches the Dock's `row` across its window `canvas_width` long. Along a side edge,
 * down it
 */
fn reaches(
    width: f32,
    island: Anchor,
    island_width: f32,
    span: (f32, f32),
    dock: Anchor,
    canvas_width: f32,
    row: (f32, f32),
) -> bool {
    // where a window `across` wide, `side` off the side it sits against, starts on the output
    let start = |across: f32, along: Along, side: f32| match along {
        Along::Left => side,
        Along::Center => (width - across) / 2.0,
        Along::Right => width - side - across,
    };

    let island_x = start(island_width, island.sits(), 0.0);
    let dock_x = start(canvas_width, dock.sits(), EDGE_GAP);

    island_x + span.0 < dock_x + row.1 && dock_x + row.0 < island_x + span.1
}

/*
 * what each monitor's Dock last drew, which its next frame eases from. The Dock's own memory of
 * its frames, not a Service, as nothing redraws for it: the view reads and writes it, and an
 * output leaving drops its own
 */
static DRAWN: LazyLock<Mutex<HashMap<String, Drawn>>> = LazyLock::new(Default::default);

#[derive(Clone, Copy, Debug)]
struct Drawn {
    // how far it had faded for the Island, 0 to 1
    aside: f32,

    // how far it was out, 0 to 1
    shown: f32,

    at: Instant,
    autohide: bool,

    // when `dock.autohide` last turned on or off, and how far out the Dock was then
    switched: Option<(Instant, f32)>,
}

impl Drawn {
    /*
     * an Island growing over the Dock puts it aside at once, never drawing over the Island; one
     * leaving it lets it fade back over FADE_IN, whatever the Island does meanwhile. An autohide
     * turned on or off slides the Dock over HIDE to where it now stands, out or away, from where
     * it stood, even mid slide; with reduced motion it moves there at once
     */
    fn next(
        last: Option<Self>,
        autohide: bool,
        motion: Mode,
        shown: f32,
        covered: f32,
        animation_speed: u32,
        now: Instant,
    ) -> Self {
        if motion == Mode::Reduced {
            return Self {
                aside: covered,
                shown,
                at: now,
                autohide,
                switched: None,
            };
        }
        let fade_in = config::scale_animation(FADE_IN, animation_speed);
        let hide = config::scale_animation(HIDE, animation_speed);
        let back = last.map_or(0.0, |last| {
            last.aside - now.duration_since(last.at).as_secs_f32() / fade_in.as_secs_f32()
        });

        let switched = match last {
            Some(last) if last.autohide != autohide => Some((now, last.shown)),
            Some(last) => last.switched,
            None => None,
        };

        let shown = switched.map_or(shown, |(since, from)| {
            let gone = (now.duration_since(since).as_secs_f32() / hide.as_secs_f32()).min(1.0);

            // eased as the springs are, slow off and slow in
            from + (shown - from) * crate::autohide::ease_in_out_sine(gone)
        });

        Self {
            aside: covered.max(back).clamp(0.0, 1.0),
            shown,
            at: now,
            autohide,
            switched,
        }
    }

    // whether the next frame differs: still fading back for the Island, or sliding for a switch
    fn easing(&self, covered: f32, now: Instant, animation_speed: u32) -> bool {
        self.aside > covered
            || self.switched.is_some_and(|(since, _)| {
                now.duration_since(since) < config::scale_animation(HIDE, animation_speed)
            })
    }
}

/*
 * whether a spring still moves what it draws: one under reduced motion is where it heads at once,
 * though it counts the short fade it gives content as unsettled
 */
fn moving<const N: usize>(spring: &Spring<N>, mode: Mode, now: Instant) -> bool {
    mode == Mode::Spring && !spring.settled_in(mode, now)
}

/*
 * how far the Dock `room` off the edge has faded for an Island body `thickness` off its edge: out by the time
 * the body reaches it. An Island opening crosses the few pixels between in a frame or so, so the
 * Dock steps aside at once; closing, it moves away from the Dock, which fades back in over FADE_IN
 */
fn fade(thickness: f32, island: Anchor, room: f32) -> f32 {
    let from = island.thickness(geometry::PEEK) + SWING;
    let to = room + EDGE_GAP - geometry::TOP;

    ((thickness - from) / (to - from)).clamp(0.0, 1.0)
}

/*
 * whether the Dock hides, `dock.autohide`: not beside the Island, where the screen's edge under it
 * is the Island's, so the pointer could never reach the Dock's
 */
fn autohides(place: Placement) -> bool {
    place.autohide && island_room(place.anchor) == 0.0
}

// where the strip starts off the window's side away from the edge, slid toward the edge and past
// it as it hides
fn strip_y(bottom: bool, size: Size, height: f32, shown: f32) -> f32 {
    // coming out, it swings past its place by at most the room the window keeps for it
    let slide = ((1.0 - shown) * (size.body() + EDGE_GAP + 2.0)).max(-BOUNCE);

    if bottom {
        height - EDGE_GAP - size.body() + slide
    } else {
        EDGE_GAP - slide
    }
}

/*
 * how far a merged Dock's icons and dots stand further from its edge than the strip puts them: the
 * strip has the dot's room against the edge and a whole gap past the icons, so what they make looks
 * low on the plate by half the difference; moved away from the edge it sits level
 */
fn balance(bottom: bool, size: Size) -> f32 {
    let away = (size.inset() - BELOW) / 2.0;

    if bottom { -away } else { away }
}

/*
 * where a slot `side` across starts down the window, the strip starting at `strip_y`: it grows away
 * from the edge, its dot staying between it and the edge
 */
fn slot_y(bottom: bool, size: Size, strip_y: f32, side: f32) -> f32 {
    if bottom {
        strip_y + size.body() - DOT_ROOM - side
    } else {
        strip_y
    }
}

/*
 * down a window `height` tall, from its edge on the screen's side to the far side of the strip at
 * `strip_y` and of icons `side` across in it, in whole rows. Never less than the TRIGGER rows on
 * the edge, so a Dock just coming out, its strip still past the window, keeps the pointer that
 * brought it
 */
fn reached(bottom: bool, size: Size, height: f32, strip_y: f32, side: f32) -> (f32, f32) {
    if bottom {
        let far = strip_y
            .min(slot_y(bottom, size, strip_y, side))
            .floor()
            .clamp(0.0, (height - TRIGGER).max(0.0));

        (far, (height - far).max(0.0))
    } else {
        let far = (strip_y + size.body())
            .max(strip_y + DOT_ROOM + side)
            .ceil()
            .clamp(TRIGGER.min(height), height.max(0.0));

        (0.0, far)
    }
}

// an output that left keeps no hover or last frame, so one replugged under its name starts as new
pub fn forget_gone() {
    let monitors = Monitors::read();
    let here = |monitor: &String| monitors.has(monitor);

    // read first, as a write redraws every Dock
    if !Pointers::read().by.keys().all(here) {
        Pointers::write().by.retain(|monitor, _| here(monitor));
    }

    if !POINTED.locked().keys().all(here) {
        POINTED.locked().retain(|monitor, _| here(monitor));
    }

    DRAWN.locked().retain(|monitor, _| here(monitor));
    context_menu::forget_gone(&monitors);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_coverage_follows_the_mark_across_animated_slots() {
        use crate::island::activity::{Id, Kind, Priority, fixture};
        use crate::island::satellites::Mark;
        let top = Anchor {
            edge: Edge::Top,
            along: Along::Center,
        };
        let hang = top.hang();
        let output = (500.0, 800.0);
        let canvas =
            geometry::Canvas::around(geometry::DEFAULT_LARGEST, hang).within(output.0, output.1);
        let activity = Mark::Activity(fixture::persistent(
            Id::new(Kind::Timer, "dot"),
            Priority::Ongoing,
        ));
        let overflow = Mark::Overflow(3);
        for (mark, left) in [(&overflow, true), (&activity, false)] {
            for slot in [1.0, 1.9, 2.0, 2.1] {
                let shown = [Shown {
                    mark,
                    slot,
                    presence: 1.0,
                    opacity: 1.0,
                    content_opacity: 1.0,
                    leaving: false,
                }];
                let span = island_span(geometry::PEEK, hang, canvas, &shown);
                let reach = island_reach(geometry::PEEK, hang, canvas, &shown);
                let placed = geometry::placed(reach, hang, canvas, output);
                for (edge, row, expected) in [
                    (Edge::Left, (60.0, 92.0), left),
                    (Edge::Right, (430.0, 500.0), !left),
                ] {
                    assert_eq!(reaches(500.0, top, 500.0, span, top, 500.0, row), expected);
                    let strip = dock_strip(
                        output,
                        Anchor { edge, ..top },
                        800.0,
                        (20.0, 40.0),
                        0.0,
                        70.0,
                    );
                    assert_eq!(overlap(placed, strip), expected);
                }
            }
        }
    }

    #[test]
    fn reduced_satellite_visibility_keeps_coverage_scheduled_until_settled() {
        use crate::island::activity::{Id, Kind, Priority, fixture};
        use crate::island::presentation::Presentation;
        use crate::island::service::Timings;

        let start = Instant::now();
        let timings = Timings {
            motion: Mode::Reduced,
            ..Timings::default()
        };
        let mut island = IslandService::for_inspection(timings, Hang::default(), start);
        let monitor = "inspection";
        island.post(
            fixture::persistent(Id::new(Kind::Timer, "primary"), Priority::Critical),
            start,
        );
        island.post(
            fixture::persistent(Id::new(Kind::Live, "segment"), Priority::Critical),
            start,
        );
        let now = start + Duration::from_millis(1000);
        assert_eq!(island.presentation(monitor), Presentation::Split);
        assert!(island.settled(monitor, now));

        let activity = fixture::persistent(Id::new(Kind::Battery, "dot"), Priority::Ongoing);
        let id = activity.id().clone();
        island.post(activity, now);
        let pending = |island: &IslandService, at| {
            coverage_pending(
                island.heading(monitor, at),
                true,
                island.satellites(monitor),
                at,
            )
        };
        assert!(island.heading(monitor, now).is_none());
        assert!(!island.satellites(monitor).moving(now));
        assert!(island.satellites(monitor).shown(now).is_empty());
        assert!(pending(&island, now));
        assert!(!coverage_pending(
            None,
            false,
            island.satellites(monitor),
            now
        ));
        assert_eq!(
            island
                .satellites(monitor)
                .shown(now + Duration::from_millis(1))
                .len(),
            1
        );

        let arrived = now + timings.reduced_fade;
        assert!(!pending(&island, arrived));
        assert_eq!(island.satellites(monitor).shown(arrived).len(), 1);
        island.withdraw(&id, arrived);
        assert!(pending(&island, arrived));
        let gone = arrived + timings.reduced_fade;
        assert!(!pending(&island, gone));
        assert!(island.satellites(monitor).shown(gone).is_empty());
    }

    #[test]
    fn dock_extent_counts_place_one_divider_only_between_groups() {
        use Piece::{Divider, Icon};
        assert!(row_pieces(0, 0).is_empty());
        assert_eq!(row_pieces(0, 2), [Icon, Icon]);
        assert_eq!(row_pieces(2, 0), [Icon, Icon]);
        assert_eq!(row_pieces(2, 1), [Icon, Icon, Divider, Icon]);
        assert_eq!(row_pieces(1, 2), [Icon, Divider, Icon, Icon]);
    }

    // the strip a Banner keeps clear of holds every place the grown row can be, and no more
    #[test]
    fn the_reach_is_where_the_row_can_stand() {
        let (rest, widest) = (300.0_f32, 380.0_f32);
        let canvas = Canvas {
            width: rest + 2.0 * (widest - rest),
            height: 0.0,
            widest,
        };

        for along in [Along::Left, Along::Right] {
            let start = canvas.left(along, widest, None);

            assert_eq!(
                reach(along, canvas.width, widest),
                (start, start + widest),
                "{along:?}"
            );
        }

        // centered, the row slides within the window as the pointer holds it
        assert_eq!(
            reach(Along::Center, canvas.width, widest),
            (0.0, canvas.width)
        );
    }

    // the pins a drag moves keep every id once, staying within their list
    #[test]
    fn a_dragged_pin_moves_where_it_was_dropped() {
        let pins = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        let order = pins(&["a", "b", "c", "d"]);

        assert_eq!(reordered(&order, 0, 2), pins(&["b", "c", "a", "d"]));
        assert_eq!(reordered(&order, 2, -2), pins(&["c", "a", "b", "d"]));

        // past either end it stays at that end, whole
        assert_eq!(reordered(&order, 0, -5), order);
        assert_eq!(reordered(&order, 3, 5), order);

        // a move of nothing leaves it as it was
        assert_eq!(reordered(&order, 1, 0), order);
    }

    fn drag(from: usize, axis: f32, pinned: usize) -> Drag {
        Drag {
            monitor: String::from("test"),
            pin: format!("{from}.desktop"),
            from,
            pinned,
            anchor: 0.0,
            axis,
            pitch: 10.0,
        }
    }

    // the icon dragged moves with the pointer, the ones it passes parting by one slot
    #[test]
    fn a_dragged_slot_parts_the_ones_it_passes() {
        let right = drag(1, 20.0, 4);

        assert_eq!(offset(0, &right, Mode::Spring), 0.0);
        assert_eq!(offset(1, &right, Mode::Spring), 20.0);
        assert_eq!(offset(2, &right, Mode::Spring), -10.0);
        assert_eq!(offset(3, &right, Mode::Spring), -10.0);

        // the same two it passed, going the other way
        let left = drag(3, -20.0, 4);

        assert_eq!(offset(0, &left, Mode::Spring), 0.0);
        assert_eq!(offset(1, &left, Mode::Spring), 10.0);
        assert_eq!(offset(2, &left, Mode::Spring), 10.0);
        assert_eq!(offset(3, &left, Mode::Spring), -20.0);

        // past either end the provisional place is the last one, so the rest stay put
        let past = drag(3, 90.0, 4);
        assert_eq!(offset(2, &past, Mode::Spring), 0.0);
        assert_eq!(offset(3, &past, Mode::Spring), 90.0);
    }

    // a press that has not moved far enough to be a drag shifts nothing
    #[test]
    fn no_pinned_slot_moves_before_the_drag_threshold() {
        let press = drag(1, 4.0, 4);

        for index in 0..4 {
            assert_eq!(offset(index, &press, Mode::Spring), 0.0, "slot {index}");
        }
    }

    #[test]
    fn drag_preview_and_release_share_the_half_slot_boundary() {
        let mut drag = drag(0, 20.0, 3);
        drag.pitch = 40.0;
        assert_eq!(offset(1, &drag, Mode::Spring), -20.0);
        assert_eq!(offset(1, &drag, Mode::Reduced), -40.0);
        let pins = [String::from("0.desktop"), String::from("1.desktop")];
        assert_eq!(
            drag.order(&pins),
            Some(vec![pins[1].clone(), pins[0].clone()])
        );
        assert_eq!(drag.order(&pins[1..]), None);
        assert_eq!(drag.order(&pins[..1]), None);
        drag.axis = 19.0;
        assert!(offset(1, &drag, Mode::Spring) > -20.0);
        assert_eq!(offset(1, &drag, Mode::Reduced), 0.0);
        assert_eq!(drag.order(&pins), None);
    }

    #[test]
    fn interrupted_launch_keeps_its_height_even_on_an_earlier_frame() {
        let started = Instant::now();
        let bounce = LaunchBounce {
            started,
            initial: 6.0,
        };
        assert_eq!(
            bounce.height(started - Duration::from_millis(1), 100),
            Some(6.0)
        );
        assert_eq!(bounce.height(started, 100), Some(6.0));
        assert_eq!(bounce.height(started + Duration::from_secs(2), 100), None);
    }

    fn running(focused: bool, urgent: bool) -> Item {
        Item {
            app: App::Unmatched(Some("kitty".to_owned())),
            windows: vec![Window {
                id: WindowId(1),
                app_id: Some("kitty".to_owned()),
                focused,
                urgent,
            }],
            pin: None,
        }
    }

    /*
     * the dot says what runs, so a Fold at rest shows it with the icon still in the body; an app
     * with no window has none, and a focused one is the wider dot, as the row alone draws it
     */
    #[test]
    fn a_running_app_has_a_dot_and_one_with_no_window_none() {
        let axes = Axes::of(Anchor::BOTTOM);
        let roles = theme::ISLAND_DARK;

        let dot = |item: &Item, axes: Axes, roles: &ThemeRoles| {
            super::dot(
                item,
                axes,
                roles,
                design::Indicator::Adaptive,
                super::running_length(item),
            )
        };
        let quiet = dot(&running(false, false), axes, &roles).expect("a running app has a dot");
        let focused = dot(&running(true, false), axes, &roles).expect("a running app has a dot");
        let urgent = dot(&running(false, true), axes, &roles).expect("a running app has a dot");

        assert_eq!(quiet.0, DOT);
        assert_eq!(focused.0, FOCUSED_DOT);
        assert_eq!(quiet.1, DOT);
        assert_eq!(focused.1, DOT);
        let mut group = running(false, false);
        group.windows.push(Window {
            id: WindowId(2),
            ..group.windows[0].clone()
        });
        let vertical = dot(&group, Axes { sideways: true }, &roles).unwrap();
        assert_eq!(vertical.0, DOT);
        assert!(quiet.0 < vertical.1 && vertical.1 < focused.0);
        group.windows[1].focused = true;
        assert!(dot(&group, axes, &roles).unwrap().0 > focused.0);
        assert_eq!(quiet.2, roles.on_surface_variant);
        assert_eq!(focused.2, roles.on_surface);
        assert_eq!(urgent.2, theme::signals().warning);

        let pinned = Item {
            windows: Vec::new(),
            ..running(false, false)
        };

        assert_eq!(dot(&pinned, axes, &roles), None);
    }

    // an Umbriel id is focused by its hex. That request is not the niri FocusWindow call the same
    // id would build, so the click never hands the bridged id to niri.
    #[test]
    fn an_umbriel_focus_is_not_a_niri_focus_window() {
        let id = WindowId(7);
        let hex = "58f26771340d94c9fd41b7841be9e3e0";
        let niri = match window_request(false, "FocusWindow", id, None) {
            WindowRequest::Niri(request) => request,
            other => panic!("a niri focus builds a niri request, not {other:?}"),
        };
        let umbriel = match window_request(true, "FocusWindow", id, Some(hex)) {
            WindowRequest::Umbriel(request) => request,
            WindowRequest::Niri(request) => {
                panic!("an umbriel focus built a niri request: {request}")
            }
            WindowRequest::None | WindowRequest::Missing => {
                panic!("an umbriel focus whose hex is known sent nothing")
            }
        };

        assert_eq!(niri, r#"{"Action":{"FocusWindow":{"id":7}}}"#);
        assert_eq!(umbriel, umbriel::focus_window_action(hex));
        assert!(!umbriel.contains("FocusWindow"));
        assert!(!umbriel.contains(&format!(r#""id":{}"#, id.0)));
        assert!(umbriel.contains(hex));
        assert_ne!(niri, umbriel);
    }

    #[test]
    fn tray_corners_keep_auto_radius_and_fit_explicit_radius_to_depth() {
        let size = Size::of(DockSize::Medium);
        for (radius, expected) in [
            (0, (size.body() * 0.28).clamp(radius::CARD, 22.0)),
            (7, 7.0),
            (48, size.body() / 2.0),
        ] {
            let mut config = config::Config::default();
            config.appearance.radius = radius;
            let _output = theme::Output::for_test(config);
            assert_eq!(tray_radius(size), expected);
        }
    }

    #[test]
    fn centered_icon_keeps_the_cursor_while_the_wave_catches_up() {
        let pieces = [Piece::Icon; 7];
        let size = Size::of(DockSize::Medium);
        let rest = resting(&pieces, size);
        let canvas = Canvas::of(&rest, size, Magnify::Large.most());
        let origin = canvas.left(Along::Center, rest.width, None);
        let target = origin + rest.spans[4].x + 2.0;
        for wave in [rest.spans[1].x, rest.spans[3].x, target - origin] {
            let row = rest.grown(size, Along::Center, wave, 1.0);
            let held = hold_cursor(&rest, &row, origin, target);
            let left = canvas.left(Along::Center, row.width, Some(held));
            let slot = row.spans[4];
            assert!((left + slot.x..left + slot.x + slot.width).contains(&target));
        }
    }

    #[test]
    fn reduced_motion_suppresses_growth_even_after_a_reload() {
        let mut pointer = Pointer::new();
        pointer.grow = Spring::new([100.0], Mode::Spring);
        let now = Instant::now();
        assert_eq!(pointer.grow(Mode::Spring, now), 1.0);
        assert_eq!(pointer.grow(Mode::Reduced, now), 0.0);
    }

    #[test]
    fn magnification_curve_is_symmetric_and_bounded() {
        let pieces = vec![Piece::Icon; 7];
        let size = Size::of(DockSize::Medium);
        let rest = resting(&pieces, size);
        let center_x = rest.width / 2.0;
        let extra = Magnify::Classic.most() - 1.0;

        let scales = |extra| {
            rest.grown(size, Along::Center, center_x, extra)
                .spans
                .iter()
                .map(|span| span.width / size.icon)
                .collect::<Vec<_>>()
        };
        let s = scales(extra);
        assert_eq!(s.len(), pieces.len());

        // strictly bounded in [1.0, 1.0 + extra]
        for &val in &s {
            assert!(val >= 1.0 - 1e-4, "scale below 1.0: {val}");
            assert!(val <= 1.0 + extra + 1e-4, "scale exceeded max: {val}");
        }

        // symmetric around the center icon
        for i in 0..3 {
            assert!(
                (s[i] - s[6 - i]).abs() < 1e-3,
                "asymmetric scales at {i} vs {}: {} vs {}",
                6 - i,
                s[i],
                s[6 - i]
            );
        }

        // peak at center and monotonic falloff outward
        assert!(s[3] > s[2] && s[2] >= s[1] && s[1] >= s[0]);

        // zero extra magnification leaves all icons at 1.0
        let flat = scales(0.0);
        for &val in &flat {
            assert!((val - 1.0).abs() < 1e-5, "expected flat 1.0, got {val}");
        }
    }

    #[test]
    fn icon_lift_is_bounded_and_monotonic() {
        let most = Magnify::Large.most();
        let rest = icon_lift(1.0, most);
        let mid = icon_lift(1.0 + (most - 1.0) * 0.5, most);
        let peak = icon_lift(most, most);

        assert_eq!(rest, 0.0);
        assert!(mid > rest && mid < peak);
        assert!((peak - MAX_ICON_LIFT).abs() < 1e-5);
        assert_eq!(icon_lift(1.5, 1.0), 0.0);
    }

    #[test]
    fn reduced_motion_cancels_an_active_switch_and_fade() {
        let now = Instant::now();
        let last = Drawn::next(None, false, Mode::Spring, 1.0, 1.0, 100, now);
        let switching = Drawn::next(Some(last), true, Mode::Spring, 0.0, 0.0, 100, now);
        assert!(switching.easing(0.0, now, 100));
        let snapped = Drawn::next(Some(switching), true, Mode::Reduced, 0.0, 0.0, 100, now);
        assert_eq!((snapped.shown, snapped.aside), (0.0, 0.0));
        assert!(!snapped.easing(0.0, now, 100));
    }

    #[test]
    fn launch_bounce_decays_parabolically_across_hops() {
        // start of hop 0 is grounded
        let start = launch_bounce_offset(Duration::ZERO, 100).expect("active at start");
        assert!(start.abs() < 1e-5);

        // peaks at midpoints of each hop strictly decay
        let mut peaks = Vec::new();
        for hop in 0..LAUNCH_BOUNCE_HOPS {
            let mid_secs = (hop as f32 + 0.5) * LAUNCH_BOUNCE_HOP;
            let height = launch_bounce_offset(Duration::from_secs_f32(mid_secs), 100)
                .expect("active at hop midpoint");
            let expected = LAUNCH_BOUNCE_HEIGHT * LAUNCH_BOUNCE_DECAY.powi(hop as i32);
            assert!(
                (height - expected).abs() < 1e-3,
                "hop {hop} peak {height} != {expected}"
            );
            peaks.push(height);
        }

        assert!(peaks[0] > peaks[1] && peaks[1] > peaks[2] && peaks[2] > 0.0);

        // settled after all hops complete
        let finished =
            Duration::from_secs_f32(LAUNCH_BOUNCE_HOPS as f32 * LAUNCH_BOUNCE_HOP + 0.01);
        assert_eq!(launch_bounce_offset(finished, 100), None);
        assert_eq!(launch_bounce_offset(finished / 2, 200), None);
        assert!(launch_bounce_offset(finished / 2, 100).is_some());
    }

    #[test]
    fn reached_clamps_safely_when_height_is_smaller_than_trigger() {
        let size = Size::of(crate::look::DockSize::Medium);
        for height in [0.0_f32, 1.0, TRIGGER * 0.5] {
            for bottom in [true, false] {
                let (top, span) = reached(bottom, size, height, 0.0, 48.0);
                assert!(top.is_finite() && span.is_finite());
                assert!(top >= 0.0 && span >= 0.0);
            }
        }
    }
}
