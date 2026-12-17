//! The Island's window and the reserve strip: one window per output draws the body, its forms
//! (in the modules below), the Satellites, the cluster and the Dock merged into it.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use kanade_runtime::MutexExt;
use kanade_runtime::service::{Service, Write};
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Button, Center, Horizontal, InputArea, Keyboard, Layer, LayerWindow, Monitor, Parent,
    Rectangle, Scroll, Stack, Start, Vertical, Widget, WindowSize, Zone, clock, request_frame,
};

use crate::autohide;
use crate::banners;
use crate::cluster::{self, Cluster};
use crate::config;
use crate::dock;
use crate::island::activity::{Lifetime, Priority};
use crate::island::arbiter::SATELLITES;
use crate::island::geometry::{self, Rect};
use crate::island::presentation::{Content, Input, Presentation, Surface};
use crate::island::service::IslandService;
use crate::look::{Anchor, Merge};
use crate::merge;
use crate::pane;
use crate::scene::{self, Scene, Stand};
use crate::shadow;
use crate::surfaces;
use crate::theme;

mod artwork;
mod bar;
mod covered;
mod dismiss;
mod entrance;
mod forms;
mod hud;
mod input;
mod live;
mod media;
mod rest;
mod satellites;
mod shape;
mod standing;
mod status;
mod toast;

pub(crate) use self::covered::covered;
use self::covered::raise;
use self::entrance::Entrance;
pub(crate) use self::entrance::rise;
use self::forms::{small_form, split, surface};
use self::hud::hud;
pub(crate) use self::input::{claim, collapse, input_area, key, open, pin};
use self::input::{expand, hover, moved_to, press, route, set_armed, set_segment, wheel};
pub(crate) use self::media::{Change, tile};
pub(crate) use self::rest::time_peek;
use self::rest::{bare, has_battery, placeholder, rest};
use self::satellites::satellites;
use self::shape::Room;
pub(crate) use self::shape::{canvas, hang, largest, shape, tray_slots, upright};
pub(crate) use self::standing::time_peek as time_peek_upright;
pub(crate) use self::status::bar;
pub(crate) use self::toast::toast_tile;

// The expanded player reserves its top-right corner while the shared mark travels.
pub(crate) fn state(change: Change, ink: kanade_runtime::Color) -> kanade_runtime::Row {
    if Entrance::shared_state() {
        kanade_runtime::Row::new(Vec::new())
    } else {
        media::state(change, ink)
    }
}

/*
 * sizes the Island to the outputs, the settings and today's next event, redrawing
 * nothing when they ask for what it already has. An output that left keeps nothing here either:
 * the Island itself drops its own, and where it was last drawn goes with it
 */
pub(crate) fn resize(island: &mut Write<IslandService>) {
    let (wanted, holds) = shape::holds();
    covered::retain(|name| holds.contains_key(name));

    // an output that left keeps no place here either
    {
        let mut placed = PLACED.locked();

        if !placed.keys().all(|monitor| holds.contains_key(monitor)) {
            placed.retain(|monitor, _| holds.contains_key(monitor));
        }
    }

    let now = Instant::now();
    let config = config::get();
    let shared = config.animation_timings();
    let timings = config
        .outputs
        .keys()
        .filter(|name| holds.contains_key(*name))
        .filter_map(|name| {
            let scoped = config::on(name).animation_timings();
            (scoped != shared).then(|| (name.clone(), scoped))
        })
        .collect();
    let retimed = island.set_output_timings(timings, now);
    let widths = shape::measure_compact(island);
    let measured = island.measure_compact(widths, now);
    if !island.resize(wanted, holds, hang(), now) && !measured && !retimed {
        island.quiet();
    }
}

// the Island's body and output size as last drawn, for positioning wallpaper actions
struct Placed {
    compact: Option<artwork::Compact>,
    body: (f32, f32),
    screen: (f32, f32),
}

static PLACED: LazyLock<Mutex<HashMap<String, Placed>>> = LazyLock::new(Mutex::default);

fn window_origin(screen: (u32, u32), anchor: Anchor, window: (f32, f32)) -> (f32, f32) {
    let (horizontal, vertical) = (anchor.horizontal(), anchor.vertical());
    (
        match horizontal {
            Horizontal::Left => 0.0,
            Horizontal::Middle => ((screen.0 as f32 - window.0.round()) / 2.0).floor(),
            Horizontal::Right => screen.0 as f32 - window.0.round(),
        },
        match vertical {
            Vertical::Top => 0.0,
            Vertical::Middle => ((screen.1 as f32 - window.1.round()) / 2.0).floor(),
            Vertical::Bottom => screen.1 as f32 - window.1.round(),
        },
    )
}

fn placed(
    monitor: &Monitor,
    anchor: Anchor,
    window: (f32, f32),
    body: Rect,
    compact: Option<artwork::Compact>,
) {
    let screen = (monitor.width, monitor.height);
    let origin = window_origin(screen, anchor, window);
    let placed = Placed {
        compact,
        body: (origin.0 + body.x, origin.1 + body.y),
        screen: (screen.0 as f32, screen.1 as f32),
    };
    PLACED.locked().insert(monitor.name.clone(), placed);
}

// complement of `hole` within `screen`: up to 4 non-overlapping strips so the panel is never occluded
pub(crate) fn outside_areas(screen: (u32, u32), hole: Rect) -> Vec<InputArea> {
    let sw = screen.0 as i32;
    let sh = screen.1 as i32;
    if sw <= 0 || sh <= 0 {
        return Vec::new();
    }
    let x0 = (hole.x.floor() as i32).clamp(0, sw);
    let y0 = (hole.y.floor() as i32).clamp(0, sh);
    let x1 = ((hole.x + hole.width).ceil() as i32).clamp(x0, sw);
    let y1 = ((hole.y + hole.height).ceil() as i32).clamp(y0, sh);

    let mut areas = Vec::with_capacity(4);
    if y0 > 0 {
        areas.push(InputArea {
            x: 0,
            y: 0,
            width: sw,
            height: y0,
        });
    }
    if y1 < sh {
        areas.push(InputArea {
            x: 0,
            y: y1,
            width: sw,
            height: sh - y1,
        });
    }
    if y1 > y0 {
        if x0 > 0 {
            areas.push(InputArea {
                x: 0,
                y: y0,
                width: x0,
                height: y1 - y0,
            });
        }
        if x1 < sw {
            areas.push(InputArea {
                x: x1,
                y: y0,
                width: sw - x1,
                height: y1 - y0,
            });
        }
    }
    areas
}

/*
 * a point of the body as last drawn, as a fraction of its output: 0 to 1 across from the left and
 * down from the top; none before it is drawn there
 */
pub(crate) fn on_screen(monitor: &str, (x, y): (f32, f32)) -> Option<(f32, f32)> {
    let all = PLACED.locked();
    let placed = all.get(monitor)?;

    (placed.screen.0 > 0.0 && placed.screen.1 > 0.0).then(|| {
        (
            (placed.body.0 + x) / placed.screen.0,
            (placed.body.1 + y) / placed.screen.1,
        )
    })
}

// the opacity the incoming content reaches before it takes input; the outgoing never does
const LIVE: f32 = 0.5;

/*
 * whether the Island hides when idle on every output, as `island.autohide` has it, or as a Rest with
 * nothing to show does: it then leaves its edge to the windows and stands in no merge with the Dock
 */
pub fn hides() -> bool {
    let config = config::get();

    config.island_placement().autohide || shape::rests().iter().all(|rest| rest.bare(has_battery()))
}

/*
 * `island.reserve` keeps windows clear of small forms, Satellites and side gaps (or the Island's
 * width on a side edge); Peeks and Surfaces grow over windows. Autohide clears the reserve, and
 * privacy capture does not affect `hides`, keeping the reserve and Dock merge stable
 */
pub fn reserved() -> f32 {
    let config = config::get();
    let place = config.island_placement();
    let dock_place = config.dock_placement();
    let island_visible = !hides();
    let merged = merge::form().is_some();
    let dock_can_reserve = dock_place.reserve && !dock_place.autohide && merged;
    let dock_reach = (!island_visible && dock_can_reserve)
        .then(dock::extent)
        .flatten()
        .map_or(0.0, |extent| extent.depth);

    reservation_depth(
        island_visible,
        place.reserve,
        dock_can_reserve,
        geometry::rest_reach(place.anchor.hang(), SATELLITES) + geometry::TOP,
        dock_reach,
        merge::apart(),
    )
}

fn reservation_depth(
    island_visible: bool,
    island_reserve: bool,
    dock_can_reserve: bool,
    island_reach: f32,
    dock_reach: f32,
    apart: f32,
) -> f32 {
    if island_visible && (island_reserve || dock_can_reserve) {
        island_reach + apart
    } else if dock_can_reserve {
        dock_reach
    } else {
        0.0
    }
}

fn visibility_probe(visible: bool) -> LayerWindow {
    LayerWindow::new()
        .width(WindowSize::Full)
        .height(WindowSize::Full)
        .visible(visible)
}

/*
 * keeps windows off the Island's strip of the output: an empty window a pixel wide on its edge, as
 * layer-shell reserves the thickness of a window held to one edge
 */
pub fn reserve(_monitor: &Monitor) -> LayerWindow {
    let reserved = reserved();
    if kanade_runtime::visibility_only() {
        return visibility_probe(reserved > 0.0);
    }
    let place = config::get().island_placement();

    // held to its edge alone, so the runtime reserves its thickness off that edge
    let (width, height, vertical, horizontal) = if place.anchor.sideways() {
        let horizontal = place.anchor.horizontal();
        (reserved.max(1.0), 1.0, Vertical::Middle, horizontal)
    } else {
        let vertical = place.anchor.vertical();
        (1.0, reserved.max(1.0), vertical, Horizontal::Middle)
    };

    LayerWindow::new()
        .width(width)
        .height(height)
        .anchor_vertical(vertical)
        .anchor_horizontal(horizontal)
        .layer(Layer::Bottom)
        .space(Zone::Reserve)
        .namespace("kanade-reserve")
        .visible(reserved > 0.0)
        .click_through()
        .child(Rectangle::new().width(Parent).height(Parent))
}

/*
 * full-output transparent backdrop mapped directly below the Island so clicking outside an
 * expanded or pinned Island dismisses it, even under Exclusive keyboard grab or on empty desktop
 */
pub fn dismiss(monitor: &Monitor) -> LayerWindow {
    let island = IslandService::read();
    let active = !island.overview()
        && !matches!(
            island.presentation(&monitor.name),
            Presentation::Expanded(Surface::Auth | Surface::Session)
        )
        && (island.expanded(&monitor.name) || island.pinned(&monitor.name));
    if kanade_runtime::visibility_only() {
        return visibility_probe(active);
    }
    let covered = covered(monitor, || island.overview());
    let name = monitor.name.clone();
    let hovered = name.clone();
    let visit = island.visit();
    let files = island.presentation(&name) == Presentation::Expanded(Surface::Files);

    let areas = if active {
        let _on = shape::On::take(monitor);
        let place = config::get().island_placement();
        let canvas = canvas(monitor);
        let hang = place.anchor.hang();
        let shell = merge::shell(monitor);
        let edge_offset = shell
            .as_ref()
            .map_or(0.0, |shell| shell.edge_offset(canvas, hang.edge));
        let stand = Stand {
            canvas,
            hang,
            edge_offset,
        };
        // settled target shape so the hole is exact from frame 0 even before the spring finishes
        let settled_at = clock::now() + Duration::from_secs(10);
        let pose = stand.pose(
            bar::form(
                island.shape(&monitor.name, settled_at),
                island.presentation(&monitor.name),
                1.0,
            ),
            1.0,
        );
        let body = stand.body(pose);
        let scene = Scene::new(stand, shell);
        let origin = window_origin(
            (monitor.width, monitor.height),
            place.anchor,
            scene.window(),
        );
        let r = scene.in_window(body);
        let hole = Rect {
            x: origin.0 + r.x,
            y: origin.1 + r.y,
            width: r.width,
            height: r.height,
        };
        outside_areas((monitor.width, monitor.height), hole)
    } else {
        Vec::new()
    };

    LayerWindow::new()
        .width(WindowSize::Full)
        .height(WindowSize::Full)
        .anchor_vertical(Vertical::Top)
        .anchor_horizontal(Horizontal::Left)
        .layer(if covered { Layer::Overlay } else { Layer::Top })
        .visible(active)
        .keyboard(Keyboard::None)
        .space(Zone::Ignore)
        .namespace("kanade-dismiss")
        .input_region(areas)
        .child(
            Rectangle::new()
                .width(Parent)
                .height(Parent)
                .on_hover(move |inside| {
                    if files && inside {
                        IslandService::write().focus_files(&hovered, visit);
                    }
                })
                .on_click(move |_| input::dismiss(&name)),
        )
}

// Own the output from the first frame, including the crossfade's blank interval.
// A new Surface (especially Auth) takes the window back immediately.
fn session_opacity(
    presentation: Presentation,
    content: &[Option<(Content, f32)>; 2],
) -> Option<f32> {
    let session = Presentation::Expanded(Surface::Session);
    let fade = content
        .iter()
        .flatten()
        .find(|(shown, _)| shown.presentation == session)
        .map(|(_, opacity)| *opacity);
    match presentation {
        Presentation::Expanded(Surface::Session) => Some(fade.unwrap_or(0.0)),
        Presentation::Expanded(_) => None,
        _ => fade,
    }
}

// One island window per monitor.
pub fn island(monitor: &Monitor) -> LayerWindow {
    crate::umbriel_config::rules::with_surface("kanade", || build_island(monitor))
}

// Even a probe must remember a raised Surface until its closing morph settles.
fn probe_without_frame(monitor: &str, covered: bool, expanded: bool, settled: bool) -> bool {
    if covered && !expanded {
        return false;
    }
    raise(monitor, covered && expanded, settled);
    true
}

fn build_island(monitor: &Monitor) -> LayerWindow {
    // reading subscribes this window to island changes
    let island = IslandService::read();

    let now = clock::now();
    /*
     * a fullscreen window covers the Island, which there waits on the Overlay layer, hidden, as niri
     * would send it frames only about once a second under the window: the OSD, or a Surface opened
     * from a keybind, then shows over the window at once. The overview draws the Top
     * layer over every window
     */
    let covered = covered(monitor, || island.overview());
    let settled = island.settled(&monitor.name, now);
    let presentation = island.presentation(&monitor.name);
    let expanded = matches!(presentation, Presentation::Expanded(_));
    let probing = kanade_runtime::visibility_only();
    if probing && probe_without_frame(&monitor.name, covered, expanded, settled) {
        return visibility_probe(true);
    }

    let _on = shape::On::take(monitor);
    let content = island.content(&monitor.name, now);
    let session = session_opacity(presentation, &content);
    let frame = island.frame(&monitor.name, now);
    // the OSD's own: Transient, so a debug post of any Feedback cannot hold it over the window;
    // suppressed when floats() suppresses the OSD over a Peek, Surface, or uncovered Banner
    let feedback = frame.primary.as_ref().is_some_and(|primary| {
        primary.priority() == Priority::Feedback
            && matches!(primary.lifetime(), Lifetime::Transient(_))
    }) && !island.floats(&monitor.name, &frame);
    let raised = raise(&monitor.name, covered && (feedback || expanded), settled);

    // Probes only decide whether hiding needs an immediate commit. The session
    // layer owns the whole output even during the outgoing fade.
    if probing {
        return visibility_probe(session.is_some() || raised);
    }

    let keyboard = island.keyboard(&monitor.name);
    let visible = !covered || raised || session.is_some();
    let visibility = if !visible {
        covered::Visibility::Hidden
    } else if raised
        || expanded
        || feedback
        || session.is_some()
        || island.overview()
        || island.pinned(&monitor.name)
        || keyboard != Keyboard::None
    {
        covered::Visibility::Overlay
    } else {
        covered::Visibility::Ordinary
    };
    let opacity = covered::opacity(&monitor.name, visibility, now);
    let passive = opacity < 1.0;
    let keyboard = if passive { Keyboard::None } else { keyboard };
    let files_open = presentation == Presentation::Expanded(Surface::Files);
    let canvas = canvas(monitor);
    let place = config::get().island_placement();
    let hang = place.anchor.hang();

    /*
     * merged with the Dock, this window draws both: the Island's canvas lies at
     * `shell.island` in it and the Dock's at `shell.dock`, under one pane
     */
    let shell = merge::shell(monitor);

    // a left press swells only the unmerged Island's drawing and hit targets on the pressed monitor
    let swell = if shell.is_none() {
        if !island.press_settled(&monitor.name, now) {
            request_frame();
        }
        island.press_scale(&monitor.name, now)
    } else {
        1.0
    };

    let origin = shell.as_ref().map_or((0.0, 0.0), |shell| shell.island);
    let edge_offset = shell
        .as_ref()
        .map_or(0.0, |shell| shell.edge_offset(canvas, hang.edge));
    let stand = Stand {
        canvas,
        hang,
        edge_offset,
    };

    /*
     * the bar, if `bar.on` draws one here, stretches the pose as its content arrives; the spring
     * stays the Island's own, so the bar grows out of the pill with the morph
     */
    let arrived = content
        .iter()
        .flatten()
        .find(|(shown, _)| {
            matches!(
                shown.presentation,
                Presentation::Rest | Presentation::Tray(_)
            )
        })
        .map_or(0.0, |(_, opacity)| *opacity);

    // A hidden window waits for a visibility change, never for the return fade.
    if !settled || (visible && passive) {
        request_frame();
    }

    if let Some(opacity) = session {
        let open = presentation == Presentation::Expanded(Surface::Session);
        let _entrance = Entrance::take(island.arrival(&monitor.name, now), opacity, false);
        let menu = surfaces::session::surface(
            monitor.width as f32,
            open,
            island.visit(),
            island.held(&monitor.name),
        );
        let hovered = monitor.name.clone();
        let clicked = monitor.name.clone();
        let lost = monitor.name.clone();
        let pressed = monitor.name.clone();
        let live = open && opacity >= LIVE;
        let window = LayerWindow::new()
            .width(WindowSize::Full)
            .height(WindowSize::Full)
            .anchor_vertical(Vertical::Top)
            .anchor_horizontal(Horizontal::Left)
            .layer(Layer::Overlay)
            .space(Zone::Ignore)
            .namespace("kanade")
            .keyboard(keyboard)
            .on_key(move |key| {
                if live || key == kanade_runtime::Key::Escape {
                    self::key(&pressed, key);
                }
            })
            .on_lost(move || input::dismiss(&lost))
            .child(
                Rectangle::new()
                    .width(Parent)
                    .height(Parent)
                    .align_child(Center, Center)
                    .fill(theme::island().surface)
                    .opacity(opacity)
                    .on_hover(move |inside| hover(&hovered, inside, false))
                    .on_click(move |_| input::dismiss(&clicked))
                    .child(
                        menu.translate(island.surface_offset(&monitor.name, now), 0.0)
                            .inert(!live),
                    ),
            );
        return if open { window } else { window.click_through() };
    }

    // what captures stays shown, wherever the Island goes, but not over a fullscreen window
    let cluster = cluster::read(&monitor.name, covered, now);
    let capturing = cluster.is_some();

    if cluster.as_ref().is_some_and(|cluster| cluster.moving) {
        request_frame();
    }

    // `island.autohide`: idle, it slides past its edge, leaving a strip there that brings it back
    let idle = presentation == Presentation::Rest
        && frame.satellites.is_empty()
        && !island.inside(&monitor.name)
        && !island.pulling(&monitor.name)
        && !island.pinned(&monitor.name)
        && !island.overview()
        && !banners::showing(&monitor.name)
        && !capturing;
    let (out, sliding) = autohide::out(&monitor.name, idle, bare(&monitor.name) && !capturing, now);

    if sliding {
        request_frame();
    }

    let pose = stand.pose(
        bar::form(island.shape(&monitor.name, now), presentation, arrived),
        out,
    );
    let shape = pose.shape;
    let still = island.under(&monitor.name);
    let scene = Scene::new(stand, shell.clone());
    let body_rect = stand.body(pose);
    let area = stand.area(pose, still);

    // folded, the pointer on the Island brings the Dock out rather than peeking or showing the tray
    let peeks = !shell
        .as_ref()
        .is_some_and(|shell| shell.form == Merge::Fold);
    let pressed = monitor.name.clone();
    let ready_on = monitor.name.clone();
    let lost_on = monitor.name.clone();
    let ready_visit = island.visit();
    let launcher_open =
        island.presentation(&monitor.name) == Presentation::Expanded(Surface::Launcher);

    let compact = if !settled && !hang.sideways() && cluster.is_none() {
        artwork::compact(
            &monitor.name,
            presentation,
            &content,
            frame.primary.as_ref(),
        )
    } else {
        None
    };
    let cover = artwork::shared(&island, &monitor.name, body_rect, compact.as_ref(), now);
    let grip = content[1]
        .as_ref()
        .is_some_and(|(shown, opacity)| shown.presentation == presentation && *opacity >= LIVE)
        && island.can_dismiss(&monitor.name);
    let (holder, room) = form_holder(
        &island,
        monitor,
        content,
        (body_rect, hang),
        cover.as_ref().map(|(_, slot)| *slot),
        cluster.as_ref(),
        now,
    );

    let (laid, scene) = dock_in(
        monitor,
        shell.as_ref(),
        scene,
        (body_rect, shape.radius),
        area,
    );
    let plate = scene.plate();
    let pane_body = scene.pane(pose);

    // hidden past its edge, it has no pane fill
    let merged_dock_visible = shell
        .as_ref()
        .zip(laid.as_ref())
        .is_some_and(|(shell, laid)| shell.form != Merge::Fold || laid.held > 0.0);
    let blur_shown = (pane::blurs(out) || sliding || merged_dock_visible) && !passive;
    let mut layers: Vec<Box<dyn Widget>> = Vec::new();

    // a layer that is not there takes its place all the same, so the targets after keep theirs
    let nothing = || Box::new(Rectangle::new().width(0.0).height(0.0)) as Box<dyn Widget>;
    let canvas_at = |layers| in_canvas(shell.as_ref().map(|_| origin), canvas, layers);

    let pane = match body_pane(pane_body, body_rect, shape.radius, plate.is_some()) {
        Pane::United(united) => united,
        Pane::Under(under) => canvas_at(vec![Box::new(
            Rectangle::new()
                .width(body_rect.width)
                .height(body_rect.height)
                .align_child(Start, Start)
                .translate(body_rect.x, body_rect.y)
                .child(under),
        )]),
    };
    layers.push(cover.map_or_else(nothing, |(art, _)| Box::new(art)));
    layers.push(Box::new(holder));

    let sideways = hang.sideways() && cluster::at_end(presentation);

    layers.push(marks(cluster, body_rect, sideways).unwrap_or_else(nothing));
    layers.push(
        hud(&island, monitor, body_rect, hang, now).map_or_else(nothing, |hud| Box::new(hud) as _),
    );

    if grip {
        layers.push(Box::new(dismiss::grip(
            &monitor.name,
            body_rect,
            hang.edge,
            ready_visit,
            island.dismissing(&monitor.name),
        )));
    }

    let mut body = Rectangle::new()
        .width(body_rect.width)
        .height(body_rect.height)
        .radius(shape.radius)
        .continuous()
        .clip()
        .align_child(Start, Start)
        .translate(body_rect.x, body_rect.y)
        .child(Stack::new(layers));

    // a pinned island says why it stays open with nobody on it
    if island.pinned(&monitor.name) {
        body = body.border(
            1.0,
            theme::paper().map_or_else(|| theme::island().outline, |p| p.cobalt),
        );
    }

    let compact_width = island.compact_width(&monitor.name, None);
    let (hover, track) = hover_target(
        &monitor.name,
        area,
        (room, compact_width),
        hang,
        canvas,
        peeks,
        island.expanded(&monitor.name),
    );

    let shadow = shadows(body_rect, shape.radius, plate, origin, out);

    // fading as the body slides out of the way, so it never pops at the edge
    let mut under: Vec<Box<dyn Widget>> = vec![Box::new(
        Rectangle::new()
            .width(canvas.width)
            .height(canvas.height)
            .align_child(Start, Start)
            .opacity(out.min(1.0))
            .child(Stack::new(shadow)),
    )];

    let mut badges = Vec::new();
    if !island.overview() {
        let (dots, overflow) = satellites(
            (island.satellites(&monitor.name), &frame),
            &monitor.name,
            body_rect,
            hang,
            canvas,
            shape,
            now,
        );
        under.extend(dots);
        badges.extend(overflow.into_iter().map(|at| scene.in_window(at)));
    }

    let mut layers = vec![canvas_at(vec![
        Box::new(hover),
        Box::new(Stack::new(under)),
    ])];

    layers.push(pane);
    layers.push(canvas_at(vec![Box::new(body)]));

    /*
     * the Dock's icons come last, as how many there are changes the targets after them and no
     * Island button should lose its place for it
     */
    layers.extend(
        laid.zip(shell.as_ref())
            .map(|(laid, shell)| dock_icons(laid, shell, origin, area, track)),
    );

    let window = scene.window();

    let mut content = Rectangle::new()
        .width(Parent)
        .height(Parent)
        .align_child(Start, Start)
        .opacity(opacity)
        .inert(passive)
        .child(Stack::new(layers));

    /*
     * a held press scales the window's drawing and hit targets about the Island's own centre, not
     * the window's, so a body hugging an edge never slides off it, and only when unmerged so a
     * merged Dock plate and icons never scale. The content stays one rectangle in the tree either
     * way, so the pressed target keeps its key and its hold lasts the press
     */
    if swell != 1.0 && shell.is_none() {
        let (shift_x, shift_y) = press_shift(swell, body_rect, origin, window);
        content = content.scale(swell).translate(shift_x, shift_y);
    }

    placed(
        monitor,
        place.anchor,
        window,
        scene.in_window(body_rect),
        compact,
    );

    // where the pointer reaches in this window: the Island's area, and the Dock's if merged
    let reach: Vec<_> = scene
        .reach(pose, still)
        .into_iter()
        .chain(badges)
        .map(input_area)
        .collect();

    LayerWindow::new()
        .width(window.0)
        .height(window.1)
        .anchor_vertical(place.anchor.vertical())
        .anchor_horizontal(place.anchor.horizontal())
        .layer(if covered { Layer::Overlay } else { Layer::Top })
        .visible(visible)
        .space(Zone::Ignore)
        .namespace("kanade")
        // the panes' outlines, the body drawn alone or united with the Dock's plate
        .blur(pane::blurred(blur_shown.then_some(pane_body), (0.0, 0.0)))
        .keyboard(keyboard)
        .on_key(move |key| self::key(&pressed, key))
        .on_keyboard_ready(move || {
            if launcher_open {
                surfaces::launcher::ready::confirm(&ready_on, ready_visit);
            } else if files_open && keyboard == Keyboard::OnDemand {
                IslandService::write().focus_files(&ready_on, ready_visit);
            }
        })
        .on_lost(move || input::dismiss(&lost_on))
        // empty under niri's overview unless Auth is open, so the pointer reaches the overview beneath
        .input_region(
            if passive
                || (island.overview() && presentation != Presentation::Expanded(Surface::Auth))
            {
                vec![]
            } else {
                reach
            },
        )
        .child(content)
}

/*
 * the Dock, now the body's place is known: its plate in the window, and for the pane the plate a
 * body of any shape would have, as the icons go out to meet it; none unless merged
 */
fn dock_in(
    monitor: &Monitor,
    shell: Option<&merge::Shell>,
    scene: Scene,
    (body, radius): (Rect, f32),
    area: Rect,
) -> (Option<dock::Laid>, Scene) {
    let laid = shell.map(|shell| {
        if shell.among() {
            dock::between(
                monitor,
                shell,
                scene.in_window(body),
                radius,
                scene.in_window(area),
            )
        } else {
            dock::lay(monitor, true)
        }
    });

    let scene = match &laid {
        Some(laid) => scene.with_dock(laid.fit()),
        None => scene,
    };

    (laid, scene)
}

// the Island's canvas where it lies in a merged window, at `origin`; as it is, alone
fn in_canvas(
    origin: Option<(f32, f32)>,
    canvas: geometry::Canvas,
    layers: Vec<Box<dyn Widget>>,
) -> Box<dyn Widget> {
    let Some(origin) = origin else {
        return Box::new(Stack::new(layers));
    };

    Box::new(
        Rectangle::new()
            .width(canvas.width)
            .height(canvas.height)
            .align_child(Start, Start)
            .translate(origin.0, origin.1)
            .child(Stack::new(layers)),
    )
}

/*
 * the merged Dock's icons and their target, where the shell puts the Dock. The target over the
 * Island's own passes its moves on, those over the Island's `area`, to the Island's `track`
 */
fn dock_icons(
    laid: dock::Laid,
    shell: &merge::Shell,
    origin: (f32, f32),
    area: Rect,
    track: Rc<dyn Fn(f32, f32)>,
) -> Box<dyn Widget> {
    let (width, height) = laid.canvas;
    let dock = shell.dock;

    let island = Rc::new(move |x: f32, y: f32| {
        let (x, y) = (x + dock.0 - origin.0, y + dock.1 - origin.1);

        if x >= area.x && x < area.right() && y >= area.y && y < area.bottom() {
            track(x, y);
        }
    });
    let (target, icons) = laid.drawn(Some(island));

    Box::new(
        Rectangle::new()
            .width(width)
            .height(height)
            .align_child(Start, Start)
            .translate(dock.0, dock.1)
            .child(Stack::new(vec![Box::new(target), Box::new(icons)])),
    )
}

/*
 * the form the Island shows, laid out in a holder as big as the body, and the room the cluster takes
 * of it. The morph reveals content already laid out at its final size, clipped to the body's
 * corners. A small form lays out in what the cluster leaves of the body, from its start, so what
 * was centered stands to the leading side of the dots
 */
fn form_holder(
    island: &IslandService,
    monitor: &Monitor,
    content: [Option<(Content, f32)>; 2],
    (body, hang): (Rect, geometry::Hang),
    slot: Option<artwork::Slot>,
    cluster: Option<&Cluster>,
    now: Instant,
) -> (Rectangle, f32) {
    let room = cluster
        .filter(|_| cluster::beside(island.presentation(&monitor.name)))
        .map_or(0.0, Cluster::room);
    let holder = Rectangle::new()
        .width(body.width)
        .height(body.height)
        .translate(island.surface_offset(&monitor.name, now), 0.0);
    let mut holder = if slot.is_some() || room > 0.0 && !hang.sideways() {
        holder.align_child(Start, Start)
    } else {
        holder.align_child(Center, Start)
    };

    // The outgoing and incoming forms meet at a single crossover.
    {
        let _room = Room::take(room);
        // `Crossfade::shown` never shows both, so the first is the one leaving
        let leaving = content[0].is_some();
        let shown = content.into_iter().flatten().next();
        let _compact = shape::Compact::take(
            island.compact_width(&monitor.name, shown.as_ref().map(|(content, _)| content)),
        );

        // Outgoing sections keep the arrival and lift they displayed at the interruption.
        let _entrance = Entrance::take(
            island.arrival(&monitor.name, now),
            shown.as_ref().map_or(0.0, |(_, opacity)| *opacity),
            matches!(slot, Some(artwork::Slot::Compact { .. })),
        );

        if let Some((content, opacity)) = shown
            && let Some(form) = slot
                .and_then(|slot| slot.title(&content))
                .or_else(|| {
                    split(
                        island,
                        &content,
                        island.track(&monitor.name),
                        &monitor.name,
                        island.swap(&monitor.name, now),
                        now,
                    )
                })
                .or_else(|| {
                    small_form(
                        island,
                        &content,
                        island.track(&monitor.name),
                        now,
                        slot.is_some(),
                    )
                })
                .or_else(|| surface(&monitor.name, &content, island, now, slot.is_some()))
                .or_else(|| surfaces::tray::strip(&monitor.name, content.presentation))
                .or_else(|| rest(&monitor.name, &content))
                .or_else(|| placeholder(&content))
        {
            let form = if let Some(artwork::Slot::Peek(shift)) = slot
                && content.presentation == Presentation::Peek
            {
                form.translate(shift, 0.0)
            } else if slot.is_none()
                && !matches!(content.presentation, Presentation::Expanded(_))
                && island.timings_on(&monitor.name).motion == crate::island::motion::Mode::Spring
            {
                let mut target = shape::shape(content.presentation);
                if cluster::beside(content.presentation) {
                    if hang.sideways() {
                        target.height += room;
                    } else {
                        target.width += room;
                    }
                }
                let scale = (body.width / target.width)
                    .min(body.height / target.height)
                    .clamp(0.94, 1.02);
                let follow = if hang.sideways() {
                    ((body.width - target.width) * 0.08).clamp(-3.0, 3.0)
                } else {
                    ((body.height - target.height) * 0.08).clamp(-3.0, 3.0)
                };
                let (x, y) = if hang.sideways() {
                    (follow, 0.0)
                } else {
                    (0.0, follow)
                };
                form.scale(scale).translate(x, y)
            } else {
                form
            };
            holder = holder.child(form.opacity(opacity).inert(leaving || opacity < LIVE));
        }
    }

    (holder, room)
}

// the cluster over the form, at the body's trailing end, or its top corner once a Surface is open
fn marks(cluster: Option<Cluster>, body: Rect, sideways: bool) -> Option<Box<dyn Widget>> {
    Some(Box::new(cluster?.draw(body, sideways)))
}

/* A body hidden past its edge has no shadow; the merged Dock's plate uses window coordinates. */
fn shadows(
    body: Rect,
    radius: f32,
    plate: Option<merge::Plate>,
    origin: (f32, f32),
    out: f32,
) -> Vec<Box<dyn Widget>> {
    let mut shadow = Vec::new();

    if !pane::island_shadows() {
        shadow::none(&mut shadow);
        if plate.is_some() {
            shadow::none(&mut shadow);
        }
        return shadow;
    }

    if out > 0.0 {
        shadow::draw(&mut shadow, body, radius);
    } else {
        shadow::none(&mut shadow);
    }

    if let Some(plate) = plate {
        let rect = Rect {
            x: plate.rect.x - origin.0,
            y: plate.rect.y - origin.1,
            ..plate.rect
        };

        shadow::draw(&mut shadow, rect, plate.radius);
    }

    shadow
}

// the pane under the Island's body
enum Pane {
    // its own layer under the body's content
    Under(Box<dyn Widget>),

    // merged, one pane in the window's coordinates under both the body and the Dock's plate
    United(Box<dyn Widget>),
}

/*
 * merged, one pane under both the Island's body and the Dock's plate, in the window's
 * coordinates, which cuts its fill to the two united; the body then has none of its own
 */
fn body_pane(pane_body: pane::Body, body: Rect, radius: f32, merged: bool) -> Pane {
    if !merged {
        return Pane::Under(Box::new(pane::layer(pane::Pane {
            width: body.width,
            height: body.height,
            radius,
            united: None,
        })));
    }

    let (x, y, width, height) = pane_body.bounds();

    Pane::United(Box::new(
        Rectangle::new()
            .width(width)
            .height(height)
            .align_child(Start, Start)
            .translate(x, y)
            .child(pane::layer(pane::Pane {
                width,
                height,
                radius,
                united: Some(scene::within(pane_body, (x, y))),
            })),
    ))
}

/*
 * how far the window-sized content moves so that scaling it about the window's centre, then by
 * this, is scaling it about the Island's body instead: the body is not at the window's centre,
 * hanging off one edge, and scaling there alone would slide it off that edge
 */
fn press_shift(scale: f32, body: Rect, origin: (f32, f32), window: (f32, f32)) -> (f32, f32) {
    let centre = (window.0 / 2.0, window.1 / 2.0);
    let body = (
        origin.0 + body.x + body.width / 2.0,
        origin.1 + body.y + body.height / 2.0,
    );

    (
        (1.0 - scale) * (body.0 - centre.0),
        (1.0 - scale) * (body.1 - centre.1),
    )
}

/*
 * exactly the input region, so leaving it is leaving the island; niri sends leave when it shrinks
 * away from a still pointer. Hover, click and arming share this target: runtime hit-tests only on
 * pointer events, so a body growing under a still pointer (Peek) would not report it. It draws
 * nothing and comes first, so shadows and Satellites cannot shift it and misroute leave.
 */
fn hover_target(
    monitor: &str,
    area: Rect,
    (room, compact): (f32, f32),
    hang: geometry::Hang,
    canvas: geometry::Canvas,
    peeks: bool,
    expanded: bool,
) -> (Rectangle, Rc<dyn Fn(f32, f32)>) {
    let (clicked, held, moved, hovered, scrolled) = (
        monitor.to_owned(),
        monitor.to_owned(),
        monitor.to_owned(),
        monitor.to_owned(),
        monitor.to_owned(),
    );

    // Escape disarms without the pointer leaving, the next move arms again
    let track: Rc<dyn Fn(f32, f32)> = Rc::new(move |x, y| {
        set_armed(&moved, true);

        set_segment(&moved, geometry::segment(x, y, room, hang, canvas, compact));
        moved_to(&moved, x, y, canvas);
    });
    let tracked = track.clone();

    let target = Rectangle::new()
        .width(area.width)
        .height(area.height)
        .translate(area.x, area.y)
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::Button, "island"))
        .on_hover(move |inside| hover(&hovered, inside, peeks))
        .on_hold(move |down| press(&held, down))
        .on_click(move |button| match button {
            Button::Left => expand(&clicked),
            Button::Right => {
                let segment = IslandService::read().segment(&clicked);

                route(&clicked, Input::RightClick(segment));
            }
            _ => {}
        })
        .on_scroll(move |Scroll { y, .. }| {
            wheel(&scrolled, y);
            route(&scrolled, Input::Wheel(y));
        });

    // expanded surfaces do not use segment/arm tracking; omitting on_move avoids 144Hz redraws on cursor motion
    let target = if expanded {
        target
    } else {
        let start = monitor.to_owned();
        let motion = start.clone();
        let end = start.clone();
        target
            .on_move(move |point| tracked(area.x + point.x, area.y + point.y))
            .on_click_drag(
                move || IslandService::write().begin_pull(&start),
                move |dx, dy| IslandService::write().pull(&motion, dx, dy),
                move |released| IslandService::write().end_pull(&end, released, Instant::now()),
            )
    };

    (target, track)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_keep_raised_state_until_settled_and_check_covered_fades() {
        let monitor = "probe-transition";
        assert!(probe_without_frame(monitor, true, true, true));
        assert!(!probe_without_frame(monitor, true, false, false));
        assert!(raise(monitor, false, false));
        assert!(probe_without_frame(monitor, false, false, true));
        assert!(!raise(monitor, false, false));
        assert!(!probe_without_frame(monitor, true, false, true));
    }

    #[test]
    fn session_owns_the_output_through_the_fade_but_yields_to_auth() {
        let session = Presentation::Expanded(Surface::Session);
        let content = Content {
            presentation: session,
            ..Content::default()
        };
        let entering = [None, Some((content.clone(), 0.75))];
        let leaving = [Some((content, 0.25)), None];
        assert_eq!(session_opacity(session, &[None, None]), Some(0.0));
        assert_eq!(session_opacity(session, &entering), Some(0.75));
        assert_eq!(session_opacity(Presentation::Rest, &leaving), Some(0.25));
        assert_eq!(
            session_opacity(Presentation::Expanded(Surface::Auth), &leaving),
            None
        );
        assert_eq!(session_opacity(Presentation::Rest, &[None, None]), None);
    }

    #[test]
    fn outside_areas_punches_exact_island_hole_without_overlap() {
        let hole = Rect {
            x: 732.0,
            y: 0.0,
            width: 456.0,
            height: 346.0,
        };
        let areas = outside_areas((1920, 1080), hole);
        // top edge is 0 so only bottom, left, right strips exist
        assert_eq!(areas.len(), 3);
        let contains = |px: i32, py: i32| {
            areas
                .iter()
                .any(|a| px >= a.x && px < a.x + a.width && py >= a.y && py < a.y + a.height)
        };
        // inside island (including wifi button & scroll list) must be excluded
        assert!(!contains(854, 80));
        assert!(!contains(960, 220));
        // outside island must be covered
        assert!(contains(300, 600));
        assert!(contains(100, 100));
        assert!(contains(1500, 100));
        assert!(contains(960, 500));
    }

    #[test]
    fn hidden_island_keeps_only_a_requested_merged_dock_reservation() {
        assert_eq!(
            reservation_depth(false, false, true, 90.0, 50.0, 12.0),
            50.0
        );
        assert_eq!(reservation_depth(false, true, false, 90.0, 0.0, 12.0), 0.0);
        assert_eq!(reservation_depth(false, false, false, 90.0, 0.0, 12.0), 0.0);
    }

    #[test]
    fn the_press_swell_keeps_the_body_centre_still() {
        let body = Rect {
            x: 150.0,
            y: 8.0,
            width: 220.0,
            height: 36.0,
        };
        let window = (692.0, 572.0);

        // at rest the wrapper moves nothing
        assert_eq!(press_shift(1.0, body, (0.0, 0.0), window), (0.0, 0.0));

        // scaled about the window's centre and moved back, the body's centre does not move
        let scale = 1.04;
        let (shift_x, shift_y) = press_shift(scale, body, (0.0, 0.0), window);
        let (centre_x, centre_y) = (window.0 / 2.0, window.1 / 2.0);
        let (x, y) = (body.x + body.width / 2.0, body.y + body.height / 2.0);
        let moved = (
            centre_x + scale * (x - centre_x) + shift_x,
            centre_y + scale * (y - centre_y) + shift_y,
        );

        assert!((moved.0 - x).abs() < 1e-3);
        assert!((moved.1 - y).abs() < 1e-3);

        // a merged shell offsets the body, and the shift follows it
        assert_ne!(
            press_shift(scale, body, (40.0, 12.0), window),
            (shift_x, shift_y)
        );
    }
}
