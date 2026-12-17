//! The Desk: faces of Services drawn as plain text on the desktop, in a window of its
//! own on each output, under every other window. The Desk is the shell's whatever core is chosen,
//! so it lives outside `island/`. In edit mode the noninteractive faces also take drags. The
//! media buttons, notes card, grips and edit toolbar take pointer input. Other clicks
//! go to what lies below. A face whose switch is off reads no Service. Event titles and the
//! track's title and artist need their own switches. The notes card is the one face typed into in
//! place: it asks for the keyboard only while the pointer is on it or it is being typed
//! into, never Exclusive. A face stands where `desk.place` puts it, else in the corner stack, and a
//! vertical bar moves it while the diagonal grip resizes it. The pointer on a media button that can act asks for that same
//! keyboard, and Left and Right then draw a ring over those buttons; Enter or Space runs the one it
//! shows. A note being typed and a face held by its handle take their keys first, and
//! the ring takes none of them.

mod backgrounds;
mod canvas;
pub mod notes;
pub mod place;
mod resources;
mod ring;

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Bitmap, Button, Center, Color, Column, Cursor, End, Horizontal, Image, InputArea, Key,
    Keyboard, Layer, LayerWindow, Monitor, Rectangle, Row, Size, Stack, Start, Text, Vertical,
    Widget, WindowSize, Zone, children,
};

use self::notes::Notes;
use self::place::Places;
use crate::config::{self, Corner};
use crate::icon::Icon;
use crate::island::geometry::{self, Rect};
use crate::island::service::IslandService;
use crate::later::Later;
use crate::sources::calendar;
use crate::sources::compositor;
use crate::sources::live;
use crate::sources::media::{self, Transport};
use crate::sources::playback::{Caption, Keys, Remote};
use crate::sources::reminders;
use crate::sources::weather::Weather;
use crate::theme::DISABLED;
use crate::{clock, modules, theme, view};

// whether the selected compositor's overview is open; the Desk is hidden while it is
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Overview(bool);

impl Service for Overview {
    fn new() -> Self {
        Overview::default()
    }

    fn listen() {}
}

// The Desk redraws only when the selected compositor's overview opens or closes.
pub fn follow_overview() {
    let open = compositor::overview();
    let mut overview = Overview::write();

    if overview.0 == open {
        overview.quiet();
    } else {
        overview.0 = open;
    }
}

const WIDTH: f32 = 420.0;
const WIDGET_HEIGHT: f32 = 84.0;
// The live snapshot supplies three slots in client ID order.
const PLUGINS: [&str; 3] = ["plugin-1", "plugin-2", "plugin-3"];

// the clock's room, a plain line under it, and the media buttons' row under those
const CLOCK_HEIGHT: f32 = 150.0;
const LINE: f32 = 28.0;
const ROW: f32 = 56.0;

// the notes card's room under the track line, a line for each note it shows
const CARD: f32 = notes::SHOWN as f32 * LINE;

// a note drawn on the card stops here, an ellipsis saying so; the file keeps the whole note, which
// the card cannot measure, since it draws its text in one line of its own width
const CARD_CHARS: usize = 38;

// the plate under a face is `theme::DESK_BACKING`; inset from the face's box, so the faces still
// look drawn on the desktop rather than boxed
const BACKING_INSET: f32 = 6.0;
const BACKING_RADIUS: f32 = 14.0;

// the caret after the last note while the card is typed into
const CARET: f32 = 1.5;

// a button, its glyph, and the room between two
const BUTTON: f32 = 44.0;
const GLYPH: f32 = 22.0;
const GAP: f32 = 16.0;
const BUTTONS: f32 = 3.0 * BUTTON + 2.0 * GAP;

const TIME: f32 = 72.0;
const DATE: f32 = 20.0;

// the clock's dot matrix: seven rows of round dots, as Nothing draws a digit, as tall as the
// clock's ink and with a dot's air between
const DOT_HEIGHT: f32 = 63.0;
const DOT_ROWS: f32 = 7.0;
const DOT_PITCH: f32 = DOT_HEIGHT / DOT_ROWS;
const DOT_RADIUS: f32 = 3.4;

pub fn window(monitor: &Monitor) -> LayerWindow {
    // reading subscribes this window to the config
    let config = config::on(&monitor.name);
    let corner = config.desk_clock_corner;
    let output = (monitor.width.max(1) as f32, monitor.height.max(1) as f32);
    let widgets = if modules::on("live") {
        live::desk_widgets()
    } else {
        Vec::new()
    };
    if widgets.is_empty() && !faces_on(&config) {
        return hidden(corner, &monitor.name);
    }

    // niri's overview is its own picture of the desktop: no Desk in it, and no Service read
    // for a window nobody sees
    if Overview::read().0 {
        return hidden(corner, &monitor.name);
    }

    // the card off, nothing is typed into it: what was typed is kept, and the file is not read
    if !config.desk_notes {
        notes::close_on(&monitor.name);
    }

    // each face reads its Service only while its switch is on. Weather and the agenda add no
    // poll: the forecast arrives on Weather's write, and the agenda uses the clock's minute tick
    let weather = weather_line(&config);
    let agenda = agenda_line(&config);
    let titles = title_line(&config);
    let titled = titles.is_some();
    // the media Module off follows no player, so the buttons are not read and take no room
    let media = config.desk_media && modules::on("media");
    let keys = if media { Remote::read().keys } else { None };

    // the notes as the file holds them, read once the card first draws; off, neither the Service
    // nor the file is read, and nothing shows
    let card = config.desk_notes;
    let held = if card {
        let (loaded, lines) = {
            let notes = Notes::read();

            (notes.loaded, notes.lines.clone())
        };

        if !loaded {
            notes::ask();
        }

        lines
    } else {
        Vec::new()
    };
    let typed = card && notes::editing(&monitor.name);
    let written = if card {
        notes::shown(&monitor.name, &held)
    } else {
        Vec::new()
    };

    let drawn = !widgets.is_empty()
        || config.desk_clock
        || config.desk_resources
        || weather.is_some()
        || agenda.is_some()
        || titles.is_some()
        || keys.is_some()
        || card;

    if !drawn {
        return hidden(corner, &monitor.name);
    }

    /*
     * a player change redraws this window, and a button it can no longer do is not a place for the
     * ring: the visit is dropped here, before the row is drawn, rather than left on a dead control.
     * The key that showed the ring already woke the window, so this adds no timer of its own
     */
    let marked = ring::shown(&monitor.name, keys.filter(|_| media));

    // every face that shows, its box's height, and what draws it: the stack lays them out for the
    // faces the config gives no place, and each is drawn in its own box of the output
    let mut faces: Vec<(&'static str, f32, Box<dyn Widget>)> = Vec::new();

    if config.desk_clock {
        faces.push(("clock", CLOCK_HEIGHT, Box::new(clock_face(corner, &config))));
    }
    if config.desk_resources {
        faces.push((
            "resources",
            LINE,
            Box::new(plain(resources::line(), corner)),
        ));
    }
    if let Some(line) = weather {
        faces.push(("weather", LINE, Box::new(plain(line, corner))));
    }
    if let Some(line) = agenda {
        faces.push(("agenda", LINE, Box::new(plain(line, corner))));
    }
    if card {
        faces.push((
            "notes",
            CARD,
            Box::new(notes_card(corner, &monitor.name, &held, &written, typed)),
        ));
    }
    // the buttons' row stays while a player may open, so that does not move the lines above
    if titles.is_some() || media {
        let height = match (titles.is_some(), media) {
            (true, true) => LINE + ROW,
            (true, false) => LINE,
            (false, _) => ROW,
        };

        faces.push((
            "media",
            height,
            Box::new(media_face(
                corner,
                &monitor.name,
                titles,
                keys,
                media,
                marked,
            )),
        ));
    }

    let heights: Vec<f32> = faces.iter().map(|(_, height, _)| *height).collect();
    let stacked = place::stack(corner, &heights, output, WIDTH);
    let (rects, preview, plugin_count) = {
        let places = Places::read();
        let mut rects: Vec<_> = faces
            .iter()
            .zip(stacked)
            .map(|((name, _, _), default)| {
                let stored = config.desk_place.get(*name).copied();
                place::at(&places, &monitor.name, name, stored, default, output)
            })
            .collect();
        let builtins = faces.len();
        let plugins = plugin_layout(
            &config,
            &places,
            &monitor.name,
            output,
            &rects,
            widgets.len(),
        );
        for (index, rect) in plugins {
            rects.push(rect);
            faces.push((
                PLUGINS[index],
                WIDGET_HEIGHT,
                Box::new(widget_face(&widgets[index])),
            ));
        }
        // Keep plugins behind built-ins, including when an explicit placement overlaps.
        faces.rotate_left(builtins);
        rects.rotate_left(builtins);
        let preview = faces.iter().zip(&rects).find_map(|((name, _, _), &rect)| {
            let stored = config.desk_place.get(*name).copied();
            places
                .guides(&monitor.name, name, stored)
                .map(|guides| (rect, guides))
        });
        (rects, preview, faces.len() - builtins)
    };
    let members: Vec<_> = faces
        .iter()
        .zip(&rects)
        .map(|(&(face, _, _), &from)| place::Member {
            face,
            from,
            stored: config.desk_place.get(face).copied(),
        })
        .collect();
    let edit = config.desk_edit;
    let editor = canvas::Editor::new(
        &monitor.name,
        edit,
        members.iter().map(|m| m.face).collect(),
    );
    let moving = place::keyboard(&monitor.name);
    let mut areas: Vec<InputArea> = Vec::new();
    let mut layers: Vec<Box<dyn Widget>> = Vec::new();

    let mut selected = None;
    let backgrounds = backgrounds::Backgrounds::read();
    let mut ordered: Vec<_> = faces.into_iter().enumerate().collect();
    ordered.sort_by_key(|(_, (name, _, _))| editor.layer(name));
    for (index, (name, height, face)) in ordered {
        let rect = rects[index];
        if editor.single() == Some(name) {
            selected = Some((members[index], height));
        }
        let plugin = PLUGINS.contains(&name);
        let editable = editable_face(name, config.desk_edit);
        let content = if editable {
            content_box(rect, corner)
        } else {
            rect
        };
        if content.width <= 0.0 {
            continue;
        }
        let scale = (if plugin { content.width } else { rect.width } / WIDTH)
            .min(rect.height / height)
            .min(content.width / BUTTONS);
        let width = content.width / scale;
        let height_unscaled = rect.height / scale;
        // Rectangle scales its drawing and hit targets around the center.
        let body = Rectangle::new()
            .width(width)
            .height(height_unscaled)
            .translate(
                content.x - rect.x + (content.width - width) / 2.0,
                (rect.height - height_unscaled) / 2.0,
            )
            .scale(scale)
            .clip()
            .child(face);
        let mut parts: Vec<Box<dyn Widget>> = Vec::new();
        if !plugin && backgrounds.visible(&monitor.name, name) {
            parts.push(backing(rect));
        }
        parts.push(Box::new(body));
        if editable {
            let body = draggable_body(name, edit).then_some((content, Grip::Body));
            for (handle, kind) in [
                (place::handle(rect, corner), Grip::Move),
                (
                    place::resize_handle(rect, corner),
                    Grip::Resize(corner, height),
                ),
            ]
            .into_iter()
            .chain(body)
            {
                areas.push(view::input_area(handle));
                let grouped = !matches!(kind, Grip::Resize(..)) && editor.contains(name);
                let followers = members
                    .iter()
                    .copied()
                    .filter(|m| grouped && m.face != name && editor.contains(m.face))
                    .collect();
                parts.push(Box::new(grip(
                    members[index],
                    handle,
                    monitor,
                    kind,
                    followers,
                    editor.grid,
                    rects
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &r)| {
                            (i != index
                                && (edit || i >= plugin_count)
                                && !(grouped && editor.contains(members[i].face)))
                            .then_some(r)
                        })
                        .collect(),
                )));
            }
        }
        if name == "notes" {
            areas.push(view::input_area(content));
        }
        if name == "media"
            && let Some(keys) = keys
        {
            areas.extend(media_areas(corner, content, titled, keys, scale));
        }
        layers.push(Box::new(
            Rectangle::new()
                .width(rect.width)
                .height(rect.height)
                .translate(rect.x, rect.y)
                .child(Stack::new(parts).width(Size::Parent).height(Size::Parent)),
        ));
    }

    for member in &members {
        if editor.contains(member.face) {
            draw_guides(&mut layers, member.from, place::Guides::default(), output);
        }
    }
    if let Some((rect, guides)) = preview {
        draw_guides(&mut layers, rect, guides, output);
    }
    let mut peers = Vec::new();
    if let Some((member, height)) = selected {
        peers.extend(
            members
                .iter()
                .filter(|m| m.face != member.face)
                .map(|m| m.from),
        );
        for fixed in [
            Corner::TopLeft,
            Corner::TopRight,
            Corner::BottomLeft,
            Corner::BottomRight,
        ] {
            let handle = corner_handle(member.from, fixed);
            let face = member.face;
            let pulled = match fixed {
                Corner::TopLeft => "bottom right",
                Corner::TopRight => "bottom left",
                Corner::BottomLeft => "top right",
                Corner::BottomRight => "top left",
            };
            areas.push(view::input_area(handle));
            layers.push(Box::new(
                grip(
                    member,
                    handle,
                    monitor,
                    Grip::Resize(fixed, height),
                    Vec::new(),
                    editor.grid,
                    peers.clone(),
                )
                .translate(handle.x, handle.y)
                .identity((face, "corner", fixed.name()))
                .semantics(move || {
                    Semantics::new(Role::Button, format!("Resize {face} from {pulled}"))
                })
                .fill(theme::DESK_BACKING)
                .border(1.0, theme::ON_SCENE)
                .radius(5.0),
            ));
        }
    }
    if edit {
        editor.controls(&monitor.name, output, &mut layers, &mut areas);
    }
    let mut window = shell(corner);

    window = window.input_region(areas);

    /*
     * the card asks for the keyboard before the press that focuses it, since niri focuses an
     * OnDemand surface only on one, and keeps it while it is typed into; an island opened without
     * a press holds Exclusive for that, which a Bottom layer does not need. A face being moved asks
     * for it too, as does the edit toolbar. A media button that can act asks the same way the card does:
     * only while the pointer is on it, never for the whole time media is on. The window is the
     * output, so holding the keyboard whenever the row merely exists would take every key on it.
     * The ring itself does not keep the ask once the pointer has left
     */
    if notes::keyboard(&monitor.name) || moving || ring::keyboard(&monitor.name) {
        window = window.keyboard(Keyboard::OnDemand);
    }

    /*
     * registered with the keyboard, as a surface's is, since the press that starts a note and the
     * keys after it arrive as the same window is rebuilt. A card that is not being typed into
     * leaves them alone. The media ring takes a key only after a held drag and a note being typed
     * have had it: Escape during a drag restores the place, and a note keeps its own keys
     */
    if card || moving || media {
        let name = monitor.name.clone();
        let ring = media;
        let screen = monitor.clone();

        window = window.on_key(move |key| {
            // Escape puts a face being moved back where it stood, and keeps a note being typed
            if key == Key::Escape && place::dragging(&name) {
                place::back(&name);

                return;
            }

            // a note being typed takes every key, arrows included. A card that is not being typed
            // into leaves a key it has no use for, which is how the ring still sees Left and Right
            if note_keeps(&name, key) {
                return;
            }

            if edit && place::keyboard(&name) {
                if editor.key(&name, key) {
                    return;
                }
                if let Some((member, height)) = selected
                    && matches!(
                        key,
                        Key::Left | Key::Right | Key::Up | Key::Down | Key::Enter
                    )
                    && place::resize_key(
                        &name,
                        member,
                        place::Room {
                            island: island_area(&screen),
                            output,
                            members: &[],
                            grid: editor.grid,
                            peers: &peers,
                            resize: Some((corner, height)),
                        },
                        key,
                    )
                {
                    return;
                }
            }

            // the ring is the pointer's focus, not a keybind: no player, no button to visit
            if !ring {
                return;
            }

            let keys = Remote::read().keys;

            if let Some(transport) = ring::key(&name, key, keys) {
                media::request(transport, Later::detached());
            }
        });
    }

    // the keyboard went elsewhere, as a click outside the card does: what was typed is kept, a
    // face whose Escape can no longer arrive is let go where it stood, and the ring clears so the
    // window below has its keys
    if card || moving || media {
        let name = monitor.name.clone();

        window = window.on_lost(move || {
            if place::dragging(&name) {
                place::back(&name);
            }

            notes::blur(&name);
            ring::clear(&name);
        });
    }

    window.child(Stack::new(layers).width(Size::Parent).height(Size::Parent))
}

/*
 * where the Island's body stands on `monitor`, while it shows there, which a face being moved is
 * kept out of. Autohide past its edge, or nothing to show, is no Island on the output
 */
fn island_area(monitor: &Monitor) -> Option<Rect> {
    if view::hides() {
        return None;
    }

    let island = IslandService::read();

    if island.overview() {
        return None;
    }

    let canvas = view::canvas(monitor);
    let hang = config::get().island_placement().anchor.hang();
    let body = geometry::body(island.shape(&monitor.name, Instant::now()), hang, canvas);
    let output = (monitor.width as f32, monitor.height as f32);

    Some(geometry::placed(body, hang, canvas, output))
}

// These layers have no pointer targets or input regions. The dark stroke keeps the
// white hairline visible even against a light wallpaper.
fn draw_guides(
    layers: &mut Vec<Box<dyn Widget>>,
    rect: Rect,
    guides: place::Guides,
    output: (f32, f32),
) {
    for (weight, ink) in [(3.0, theme::DESK_BACKING), (1.0, theme::ON_SCENE)] {
        layers.push(Box::new(
            Rectangle::new()
                .width(rect.width)
                .height(rect.height)
                .translate(rect.x, rect.y)
                .border(weight, ink),
        ));
        if let Some(x) = guides.x {
            layers.push(Box::new(
                Rectangle::new()
                    .width(weight)
                    .height(output.1)
                    .translate(x - weight / 2.0, 0.0)
                    .fill(ink),
            ));
        }
        if let Some(y) = guides.y {
            layers.push(Box::new(
                Rectangle::new()
                    .width(output.0)
                    .height(weight)
                    .translate(0.0, y - weight / 2.0)
                    .fill(ink),
            ));
        }
    }
}

// Keep corner targets outside the face so short rows retain their move grip.
fn corner_handle(rect: Rect, fixed: Corner) -> Rect {
    let side = place::HANDLE;
    Rect {
        x: if fixed.left() {
            rect.right()
        } else {
            rect.x - side
        },
        y: if fixed.top() {
            rect.bottom() - side / 2.0
        } else {
            rect.y - side / 2.0
        },
        width: side,
        height: side,
    }
}

// Reserve the grip strip on the side opposite the text and transport controls.
fn content_box(rect: Rect, corner: Corner) -> Rect {
    let strip = if rect.height < 3.0 * place::HANDLE {
        2.0 * place::HANDLE
    } else {
        place::HANDLE
    };
    let strip = strip.min(rect.width);
    Rect {
        x: if corner.left() {
            rect.x
        } else {
            rect.x + strip
        },
        width: rect.width - strip,
        ..rect
    }
}

// Bake the tilt into the pixels so the renderer can use an axis-aligned image quad.
fn resize_mark(corner: Corner, length: f32) -> Arc<Bitmap> {
    static RISING: OnceLock<Arc<Bitmap>> = OnceLock::new();
    static FALLING: OnceLock<Arc<Bitmap>> = OnceLock::new();
    let rising = matches!(corner, Corner::TopLeft | Corner::BottomRight);
    let draw = || {
        let scale = 2.0;
        let side = (place::HANDLE * scale) as u32;
        let radius = place::BAR * scale / 2.0;
        let end = length * scale / 2.0 - radius;
        let ink = theme::faded(theme::ON_SCENE, DISABLED);
        let mut pixels = Vec::with_capacity((side * side * 4) as usize);
        for y in 0..side {
            for x in 0..side {
                let x = x as f32 + 0.5 - side as f32 / 2.0;
                let y = y as f32 + 0.5 - side as f32 / 2.0;
                let y = if rising { -y } else { y };
                let along = (x + y).abs() * std::f32::consts::FRAC_1_SQRT_2;
                let across = (x - y) * std::f32::consts::FRAC_1_SQRT_2;
                let distance = across.hypot((along - end).max(0.0));
                let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
                let alpha = (coverage * f32::from(ink.alpha())).round() as u8;
                pixels.extend_from_slice(&[ink.red(), ink.green(), ink.blue(), alpha]);
            }
        }
        Arc::new(Bitmap::from_rgba(side, side, pixels))
    };
    if length != place::HANDLE * 0.6 {
        return draw();
    }
    let cache = if rising { &RISING } else { &FALLING };
    Arc::clone(cache.get_or_init(draw))
}

// Leave text editing and playback controls reachable while arranging faces.
fn draggable_body(face: &str, edit: bool) -> bool {
    edit && !matches!(face, "notes" | "media")
}

#[derive(Clone, Copy)]
enum Grip {
    Move,
    Body,
    Resize(Corner, f32),
}

fn grip(
    member: place::Member,
    handle: Rect,
    monitor: &Monitor,
    kind: Grip,
    members: Vec<place::Member>,
    grid: bool,
    peers: Vec<Rect>,
) -> Rectangle {
    let place::Member {
        face,
        from: rect,
        stored,
    } = member;
    let name = monitor.name.clone();
    let under = name.clone();
    let let_go = name.clone();
    let screen = monitor.clone();
    let toggle = name.clone();
    let length = (handle.height * 0.6).max(place::BAR);
    let resize = match kind {
        Grip::Resize(corner, height) => Some((corner, height)),
        _ => None,
    };
    let (cursor, action, bar) = if let Some((corner, _)) = resize {
        let cursor = match corner {
            Corner::TopLeft => Cursor::ResizeBottomRight,
            Corner::TopRight => Cursor::ResizeBottomLeft,
            Corner::BottomLeft => Cursor::ResizeTopRight,
            Corner::BottomRight => Cursor::ResizeTopLeft,
        };
        let mark = Rectangle::new()
            .width(place::HANDLE)
            .height(place::HANDLE)
            .fill(Image::bitmap(resize_mark(corner, length)));
        (cursor, "resize", Some(mark))
    } else if matches!(kind, Grip::Body) {
        (Cursor::Grab, "move body", None)
    } else {
        let bar = Rectangle::new()
            .width(place::BAR)
            .height(length)
            .radius(place::BAR / 2.0)
            .fill(theme::faded(theme::ON_SCENE, DISABLED));
        (Cursor::Grab, "move", Some(bar))
    };

    let target = Rectangle::new()
        .width(handle.width)
        .height(handle.height)
        .translate(handle.x - rect.x, handle.y - rect.y)
        .identity((face, action))
        .cursor(cursor)
        .semantics(move || Semantics::new(Role::Button, format!("{action} {face}")))
        .align_child(Center, Center)
        // a press on the handle is the handle's, not the card's: it starts nothing being typed
        .on_click(move |button| {
            if button == Button::Right && !matches!(kind, Grip::Body) && !PLUGINS.contains(&face) {
                backgrounds::toggle(toggle.clone(), face);
            }
        })
        .on_hover(move |inside| place::hover(&under, inside))
        .on_drag(move |mut point| {
            // where the Island stands now, read only while a drag is on: the window itself reads
            // no Island, so an Island morph does not draw the Desk again
            let room = place::Room {
                island: island_area(&screen),
                output: (screen.width.max(1) as f32, screen.height.max(1) as f32),
                members: &members,
                grid,
                peers: &peers,
                resize,
            };
            point.x += handle.x;
            point.y += handle.y;
            place::drag(&name, face, rect, stored, room, point)
        })
        .on_drag_end(move |released| place::release(&let_go, released));
    match bar {
        Some(bar) => target.child(bar),
        None => target,
    }
}

/*
 * whether a note being typed on this output keeps the key from the ring. It does, arrows included:
 * they insert nothing, and the ring is not called. A card that is not being typed into keeps only a
 * key it actually uses
 */
fn note_keeps(monitor: &str, key: Key) -> bool {
    if notes::editing(monitor) {
        notes::press(monitor, key);

        return true;
    }

    notes::press(monitor, key)
}

// the media face: the track's line over the buttons' row, in the one box that moves them together
fn media_face(
    corner: Corner,
    monitor: &str,
    titles: Option<String>,
    keys: Option<Keys>,
    reserve: bool,
    ring: Option<Transport>,
) -> impl Widget + use<> {
    let mut parts: Vec<Box<dyn Widget>> = Vec::new();

    if let Some(line) = titles {
        parts.push(Box::new(plain(line, corner)));
    }

    if let Some(keys) = keys {
        parts.push(Box::new(media_row(monitor, keys, ring)));
    } else if reserve {
        // the row's room, so the lines above do not move when a player opens
        parts.push(Box::new(Rectangle::new().width(1.0).height(ROW)));
    }

    let column = Column::new(parts).width(Size::Parent).height(Size::Parent);

    if corner.left() {
        column.align(Start)
    } else {
        column.align(End)
    }
}

fn faces_on(config: &config::Config) -> bool {
    config.desk_clock
        || config.desk_resources
        || config.desk_media
        || config.desk_weather
        || config.desk_agenda
        || config.desk_media_titles
        || config.desk_notes
}

// no Desk on this output for now: a face being moved goes with it, and its place stays as it was
fn hidden(corner: Corner, monitor: &str) -> LayerWindow {
    notes::close_on(monitor);
    ring::clear(monitor);

    // a face being moved goes with the window, and a hovered handle is let go: written on a worker,
    // since a view writes no Service, and only when there is something to clear
    place::hide(monitor);

    shell(corner).visible(false)
}

fn shell(corner: Corner) -> LayerWindow {
    LayerWindow::new()
        .width(WindowSize::Full)
        .height(WindowSize::Full)
        .anchor_vertical(if corner.top() {
            Vertical::Top
        } else {
            Vertical::Bottom
        })
        .anchor_horizontal(if corner.left() {
            Horizontal::Left
        } else {
            Horizontal::Right
        })
        .layer(Layer::Bottom)
        .space(Zone::Ignore)
        .keyboard(Keyboard::None)
        .namespace("kanade-desk")
        .click_through()
}

// temperature and condition; nothing, and Weather unread, while the Module or the switch is off
fn weather_line(config: &config::Config) -> Option<String> {
    if !config.desk_weather || !modules::on("weather") {
        return None;
    }

    let weather = Weather::read();
    let current = &weather.forecast.as_ref()?.current;

    Some(format!(
        "{} {}",
        config.units.temperature(current.temperature),
        current.condition.name()
    ))
}

// the next event, without its title unless that switch is on. Arms the clock's minute tick, the
// same one the clock face uses, so the line can change as the event draws near; no poll of its own
fn agenda_line(config: &config::Config) -> Option<String> {
    if !config.desk_agenda || !modules::on("calendar") {
        return None;
    }

    let now = clock::unix_seconds();
    let _ = clock::now(config.clock);
    let events = calendar::upcoming(clock::today());
    let next = events
        .iter()
        .find(|event| !event.all_day && event.span.1.max(event.span.0 + 1) > now)?;
    let at = clock::time(next.start.time(), config.clock);

    if !config.desk_agenda_titles {
        let (left, _) = reminders::countdown(next.span.0, now);
        return Some(format!("{at}, {left}"));
    }

    let title = next.title.trim();

    if title.is_empty() {
        Some(at)
    } else {
        Some(format!("{at} {title}"))
    }
}

// title and artist; the player is unread while the switch or the media Module is off
fn title_line(config: &config::Config) -> Option<String> {
    if !config.desk_media_titles || !modules::on("media") {
        return None;
    }

    let playing = Caption::read();
    let title = playing.title.trim();
    let artist = playing.artist.trim();

    match (title.is_empty(), artist.is_empty()) {
        (true, true) => None,
        (false, true) => Some(title.to_owned()),
        (true, false) => Some(artist.to_owned()),
        (false, false) => Some(format!("{title} — {artist}")),
    }
}

// the contrast plate behind a face, in the face's own box
fn backing(rect: Rect) -> Box<dyn Widget> {
    Box::new(
        Rectangle::new()
            .width((rect.width - 2.0 * BACKING_INSET).max(0.0))
            .height((rect.height - 2.0 * BACKING_INSET).max(0.0))
            .translate(BACKING_INSET, BACKING_INSET)
            .radius(BACKING_RADIUS)
            .fill(theme::DESK_BACKING),
    )
}

fn editable_face(name: &str, edit: bool) -> bool {
    edit || !PLUGINS.contains(&name)
}

// Reserve saved and dragged boxes before filling holes, even if the corner stack is full.
fn plugin_layout(
    config: &config::Config,
    places: &Places,
    monitor: &str,
    output: (f32, f32),
    builtins: &[Rect],
    count: usize,
) -> Vec<(usize, Rect)> {
    if count == 0 {
        return Vec::new();
    }
    let mut occupied = builtins.to_vec();
    let mut fixed = [None; PLUGINS.len()];
    for (index, &name) in PLUGINS.iter().take(count).enumerate() {
        let stored = config.desk_place.get(name).copied();
        if stored.is_some() || places.positioned(monitor, name, stored) {
            let natural = Rect {
                x: 0.0,
                y: 0.0,
                width: WIDTH,
                height: WIDGET_HEIGHT,
            };
            let rect = place::at(places, monitor, name, stored, natural, output);
            fixed[index] = Some(rect);
            occupied.push(rect);
        }
    }
    let mut slots = widget_slots(config.desk_clock_corner, output, &occupied);
    fixed
        .into_iter()
        .take(count)
        .enumerate()
        .filter_map(|(index, rect)| Some((index, rect.or_else(|| slots.next())?)))
        .collect()
}

fn widget_slots(
    corner: Corner,
    output: (f32, f32),
    occupied: &[Rect],
) -> impl Iterator<Item = Rect> + '_ {
    const HEIGHT: f32 = WIDGET_HEIGHT;
    let width = WIDTH.min(output.0 - 2.0 * place::MARGIN);
    let count = ((output.1 - 2.0 * place::MARGIN) / HEIGHT) as usize;
    (0..count).filter_map(move |index| {
        let offset = place::MARGIN + index as f32 * HEIGHT;
        let rect = Rect {
            x: if corner.left() {
                place::MARGIN
            } else {
                output.0 - place::MARGIN - width
            },
            y: if corner.top() {
                offset
            } else {
                output.1 - offset - HEIGHT
            },
            width,
            height: HEIGHT,
        };
        (width >= 120.0 && !occupied.iter().any(|other| place::over(rect, *other))).then_some(rect)
    })
}

fn widget_face(widget: &live::DeskWidget) -> Rectangle {
    let width = WIDTH - 36.0;
    let mut rows: Vec<Box<dyn Widget>> = vec![Box::new(
        Text::new(widget.text.clone())
            .size(theme::text::LABEL)
            .color(theme::ON_SCENE)
            .elide(),
    )];
    if !widget.value.is_empty() {
        rows.push(Box::new(
            Text::new(widget.value.clone())
                .size(DATE)
                .weight(theme::text::SEMIBOLD)
                .color(theme::ON_SCENE)
                .elide(),
        ));
    }
    if let Some(amount) = widget.progress {
        let track = Rectangle::new()
            .width(width)
            .height(4.0)
            .radius(2.0)
            .fill(theme::faded(theme::ON_SCENE, 0.25));
        rows.push(Box::new(
            track.align_child(Start, Center).child(
                Rectangle::new()
                    .width(width * f32::from(amount) / 1000.0)
                    .height(4.0)
                    .radius(2.0)
                    .fill(theme::ON_SCENE),
            ),
        ));
    }
    Rectangle::new()
        .width(Size::Parent)
        .height(Size::Parent)
        .clip()
        .align_child(Center, Center)
        .child(Column::new(rows).width(width).gap(3.0))
}

fn plain(line: String, corner: Corner) -> impl Widget + use<> {
    let text = Text::new(line)
        .size(DATE)
        .color(theme::ON_SCENE)
        .weight(theme::text::MEDIUM);
    let column = Column::new(vec![Box::new(text)])
        .width(Size::Parent)
        .height(LINE);

    if corner.left() {
        column.align(Start)
    } else {
        column.align(End)
    }
}

/*
 * the notes card: the Desk's own notes, the newest last, and the caret after the last
 * one while a click is typing into it. It is the Desk's only text that takes the pointer: a press
 * on it starts typing from the notes the file holds, and the pointer on it asks for the keyboard,
 * which the press then focuses. A note too long for the card is drawn with an ellipsis; the file
 * keeps it whole
 */
fn notes_card(
    corner: Corner,
    monitor: &str,
    held: &[String],
    written: &[String],
    typed: bool,
) -> impl Widget + use<> {
    let hint = theme::faded(theme::ON_SCENE, DISABLED);
    let mut lines: Vec<Box<dyn Widget>> = Vec::new();

    if written.is_empty() {
        // an empty card still says what a click does, and where to type
        let (text, ink, caret) = match typed {
            true => (String::new(), theme::ON_SCENE, true),
            false => (String::from("Add a note"), hint, false),
        };

        lines.push(Box::new(note_line(text, corner, ink, caret)));
    }

    for (at, note) in written.iter().enumerate() {
        let caret = typed && at + 1 == written.len();

        lines.push(Box::new(note_line(
            clipped(note),
            corner,
            theme::ON_SCENE,
            caret,
        )));
    }

    // the newest note sits at the card's bottom, next to the buttons' row, so the card fills up
    let column = Column::new(lines)
        .width(Size::Parent)
        .height(Size::Parent)
        .justify(End);

    let over = monitor.to_owned();
    let start = monitor.to_owned();
    let held = held.to_vec();

    Rectangle::new()
        .width(Size::Parent)
        .height(Size::Parent)
        .cursor(Cursor::Text)
        .semantics(|| Semantics::new(Role::TextInput, "notes"))
        .on_hover(move |inside| notes::hover(&over, inside))
        .on_click(move |pressed| {
            if pressed == Button::Left {
                notes::begin(&start, &held);
            }
        })
        .child(column)
}

// one note on the card: the Desk's text, the caret after it while it is the one being typed
fn note_line(text: String, corner: Corner, ink: Color, caret: bool) -> impl Widget + use<> {
    let mut parts: Vec<Box<dyn Widget>> = vec![Box::new(
        Text::new(text)
            .size(DATE)
            .color(ink)
            .weight(theme::text::MEDIUM),
    )];

    if caret {
        parts.push(Box::new(
            Rectangle::new().width(CARET).height(DATE * 1.15).fill(ink),
        ));
    }

    let row = Row::new(parts).height(LINE).align(End).gap(2.0);
    let column = Column::new(vec![Box::new(row)])
        .width(Size::Parent)
        .height(LINE);

    if corner.left() {
        column.align(Start)
    } else {
        column.align(End)
    }
}

// a note as the card draws it, cut to the room one line has
fn clipped(note: &str) -> String {
    if note.chars().count() <= CARD_CHARS {
        return note.to_owned();
    }

    let mut short: String = note.chars().take(CARD_CHARS).collect();

    short.push('\u{2026}');

    short
}

// previous, play or pause, next; each faded and dead when the player cannot. A press here is a
// click elsewhere than the notes card, so it ends the typing the card took. `ring` is the button
// the keyboard shows, drawn as a border and nothing else
fn media_row(monitor: &str, keys: Keys, ring: Option<Transport>) -> Row {
    let glyph = if keys.playing {
        Icon::Pause
    } else {
        Icon::Play
    };
    let monitor = monitor.to_owned();
    let play = monitor.clone();
    let next = monitor.clone();

    Row::new(children![
        button(
            Icon::Previous,
            "media/previous",
            &monitor,
            Transport::Previous,
            keys.can_previous,
            ring == Some(Transport::Previous)
        ),
        button(
            glyph,
            "media/play-pause",
            &play,
            Transport::PlayPause,
            keys.can_play_pause,
            ring == Some(Transport::PlayPause)
        ),
        button(
            Icon::Next,
            "media/next",
            &next,
            Transport::Next,
            keys.can_next,
            ring == Some(Transport::Next)
        ),
    ])
    .width(BUTTONS)
    .height(ROW)
    .gap(GAP)
    .align(Center)
}

// the ring, thick enough to read on the button, in the Desk's own ink rather than a Surface's
const RING: f32 = 2.0;

fn button(
    icon: Icon,
    name: &'static str,
    monitor: &str,
    transport: Transport,
    able: bool,
    ring: bool,
) -> Rectangle {
    let ink = if able {
        theme::ON_SCENE
    } else {
        theme::faded(theme::ON_SCENE, DISABLED)
    };

    let button = Rectangle::new()
        .width(BUTTON)
        .height(BUTTON)
        .radius(BUTTON / 2.0)
        .fill(if able {
            theme::SCENE_PLATE
        } else {
            theme::faded(theme::SCENE_PLATE, DISABLED)
        })
        .align_child(Center, Center)
        .semantics(move || Semantics::new(Role::Button, name).disabled(!able))
        .child(icon.on(GLYPH, ink));

    // a ring only on a button that can act: one the player can no longer do is not drawn
    let button = if ring && able {
        button.border(RING, theme::ON_SCENE)
    } else {
        button
    };

    if !able {
        return button;
    }

    // the pointer on a button that can act is what asks for the keyboard, the same way a notes card
    // does; leaving it drops the ask. A button that cannot act never gets here, so it never asks
    let over = monitor.to_owned();

    // the press is a Kanade verb on the media follower, never a bus call or a write here, and
    // nobody waits on its answer
    button
        .cursor(Cursor::Pointer)
        .on_hover(move |inside| ring::hover(&over, inside))
        .on_click(move |pressed| {
            if pressed == Button::Left {
                // a press elsewhere than the card ends the typing it took
                notes::close();

                media::request(transport, Later::detached());
            }
        })
}

// where the buttons that can act take the pointer, in the window's own space: those that cannot are
// left to what lies below
fn media_areas(corner: Corner, rect: Rect, titled: bool, keys: Keys, scale: f32) -> Vec<InputArea> {
    let x = if corner.left() {
        rect.x
    } else {
        rect.right() - BUTTONS * scale
    };
    let y = rect.y + (if titled { LINE } else { 0.0 } + (ROW - BUTTON) / 2.0) * scale;

    [keys.can_previous, keys.can_play_pause, keys.can_next]
        .into_iter()
        .enumerate()
        .filter(|(_, able)| *able)
        .map(|(at, _)| {
            view::input_area(Rect {
                x: (x + at as f32 * (BUTTON + GAP) * scale).round(),
                y: y.round(),
                width: (BUTTON * scale).round(),
                height: (BUTTON * scale).round(),
            })
        })
        .collect()
}

fn clock_face(corner: Corner, config: &config::Config) -> impl Widget + use<> {
    let ink = theme::ON_SCENE;
    let shown = clock::now(config.clock);

    // a dot matrix for the time it draws; any glyph it has not got keeps the text, so the format
    // is whatever `clock::now` says
    let time: Box<dyn Widget> = match dot_time(&shown) {
        Some(dots) => Box::new(dots),
        None => Box::new(
            Text::new(shown)
                .tabular()
                .size(TIME)
                .color(ink)
                .weight(theme::text::MEDIUM),
        ),
    };
    let date = Text::new(clock::today().format("%A, %-d %B").to_string())
        .size(DATE)
        .color(ink)
        .weight(theme::text::MEDIUM);

    let column = Column::new(vec![time, Box::new(date)])
        .width(Size::Parent)
        .height(CLOCK_HEIGHT)
        .gap(2.0);

    if corner.left() {
        column.align(Start)
    } else {
        column.align(End)
    }
}

// the time as dots, none when a glyph is not in the matrix
fn dot_time(text: &str) -> Option<impl Widget + use<>> {
    theme::dots::fixed(text, glyph, DOT_PITCH, DOT_RADIUS, theme::ON_SCENE)
}

fn glyph(letter: char) -> Option<([u8; theme::dots::ROWS], usize)> {
    let (rows, columns) = match letter {
        '0'..='9' | ':' | ' ' => return theme::dots::glyph(letter),
        'A' => (
            [
                0b00100, 0b01010, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001,
            ],
            5,
        ),
        'P' => (
            [
                0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
            ],
            5,
        ),
        'M' => (
            [
                0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
            ],
            5,
        ),
        _ => return None,
    };

    Some((rows, columns))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_handles_leave_short_faces_and_each_other_accessible() {
        let rect = Rect {
            x: 48.0,
            y: 48.0,
            width: WIDTH,
            height: LINE,
        };
        let corners = [
            Corner::TopLeft,
            Corner::TopRight,
            Corner::BottomLeft,
            Corner::BottomRight,
        ];
        for (i, fixed) in corners.into_iter().enumerate() {
            let target = corner_handle(rect, fixed);
            assert!(!place::over(target, rect));
            assert_eq!(
                if fixed.left() {
                    target.x
                } else {
                    target.right()
                },
                if fixed.left() { rect.right() } else { rect.x }
            );
            assert_eq!(
                target.y + target.height / 2.0,
                if fixed.top() { rect.bottom() } else { rect.y }
            );
            for &other in &corners[..i] {
                assert!(!place::over(target, corner_handle(rect, other)));
            }
        }
    }

    #[test]
    fn resize_marks_share_each_diagonal_and_keep_the_handle_center() {
        let length = place::HANDLE * 0.6;
        let rising = resize_mark(Corner::TopLeft, length);
        let falling = resize_mark(Corner::TopRight, length);
        for (mark, opposite, direction) in [
            (&rising, Corner::BottomRight, -1),
            (&falling, Corner::BottomLeft, 1),
        ] {
            assert!(Arc::ptr_eq(mark, &resize_mark(opposite, length)));
            assert_eq!((mark.width(), mark.height()), (48, 48));
            let alpha = |x: i32, y: i32| mark.pixels[((y * 48 + x) * 4 + 3) as usize];
            assert_eq!(
                alpha(24, 24),
                theme::faded(theme::ON_SCENE, DISABLED).alpha()
            );
            assert_eq!(alpha(31, 24 - direction * 7), 0);
            assert!(alpha(31, 24 + direction * 7) > 0);
            assert_eq!(alpha(31, 24 + direction * 7), alpha(16, 23 - direction * 7));
            assert_eq!(alpha(35, 24 + direction * 11), 0);
        }
    }

    #[test]
    fn body_drag_only_captures_noninteractive_faces_in_edit_mode() {
        for face in ["clock", "weather", "agenda", "resources", "plugin-1"] {
            assert!(draggable_body(face, true));
            assert!(!draggable_body(face, false));
        }
        for face in ["notes", "media"] {
            assert!(!draggable_body(face, true));
        }
    }

    #[test]
    fn grip_strip_and_scaled_media_controls_leave_the_rest_click_through() {
        let rect = Rect {
            x: 80.0,
            y: 100.0,
            width: 630.0,
            height: 126.0,
        };
        let keys = Keys {
            playing: false,
            can_previous: true,
            can_play_pause: false,
            can_next: true,
        };
        for corner in [Corner::BottomRight, Corner::TopLeft] {
            for height in [LINE, ROW, rect.height, CARD] {
                let face = Rect { height, ..rect };
                let content = content_box(face, corner);
                let bar = place::handle(face, corner);
                let grip = place::resize_handle(face, corner);
                assert!(!place::over(bar, grip));
                assert!(!place::over(content, bar));
                assert!(!place::over(content, grip));
            }
            let content = content_box(rect, corner);
            let areas = media_areas(corner, content, true, keys, 1.5);
            assert_eq!(areas.len(), 2);
            let left = if corner.left() { 80 } else { 464 };
            assert_eq!(
                areas[0],
                InputArea {
                    x: left,
                    y: 151,
                    width: 66,
                    height: 66
                }
            );
            assert_eq!(areas[1].x, left + 180);
        }
    }

    #[test]
    fn plugin_handles_require_edit_mode_and_saved_boxes_reserve_their_slot() {
        assert!(editable_face("clock", false));
        for name in PLUGINS {
            assert!(!editable_face(name, false));
            assert!(editable_face(name, true));
        }
        let mut config = config::Config::default();
        config.desk_place.insert(
            PLUGINS[1],
            config::Spot {
                x: 48,
                y: 48,
                size: Some((350, 100)),
            },
        );
        let layout = plugin_layout(&config, &Places::default(), "DP-1", (640.0, 210.0), &[], 2);
        assert_eq!(
            layout,
            vec![(
                1,
                Rect {
                    x: 48.0,
                    y: 48.0,
                    width: 350.0,
                    height: 100.0
                }
            )]
        );
    }

    #[test]
    fn plugin_faces_fit_the_output_and_skip_occupied_space() {
        for corner in [Corner::TopLeft, Corner::BottomRight] {
            let output = (640.0, 300.0);
            let first = widget_slots(corner, output, &[]).next().unwrap();
            let slots: Vec<_> = widget_slots(corner, output, &[first]).collect();
            assert_eq!(slots.len(), 1);
            assert!(!place::over(slots[0], first));
            assert!(slots[0].y >= place::MARGIN && slots[0].bottom() <= output.1 - place::MARGIN);
            assert!(widget_slots(corner, (160.0, 300.0), &[]).next().is_none());
        }
    }

    // every glyph the clock's two formats can draw is in the matrix; one it has not got keeps the
    // text, so the time format is never silently cut
    #[test]
    fn the_clock_formats_are_all_in_the_matrix() {
        for time in ["14:05", "00:00", "23:59", "1:05 AM", "12:59 PM"] {
            assert!(dot_time(time).is_some(), "{time}");
        }

        assert!(dot_time("10:05 Z").is_none());
        assert!(dot_time("10.05").is_none());
        assert!(dot_time(" ").is_none());
    }

    #[test]
    fn clock_keeps_fixed_cells_and_one_column_between_glyphs() {
        for (time, columns) in [("1:05 AM", 34), ("12:59 PM", 40)] {
            let dots = dot_time(time).unwrap();
            assert!(matches!(dots.width(), Size::Fixed(w) if w == columns as f32 * DOT_PITCH));
            assert!(matches!(dots.height(), Size::Fixed(DOT_HEIGHT)));
        }
    }

    // the track's title while the media Module is off: the line stands without the buttons' row,
    // rather than a debug build dying on a row it never reserved
    #[test]
    fn a_title_with_no_buttons_draws_no_row() {
        let _ = media_face(
            Corner::TopLeft,
            "eDP-1",
            Some(String::from("a track")),
            None,
            false,
            None,
        );
        let _ = media_face(Corner::TopLeft, "eDP-1", None, None, true, None);
    }

    // while a note is being typed the ring is not offered the key, arrows included; what the note
    // inserts is unchanged, and a card that is not being typed into still leaves an arrow. The
    // session's cards are put back as they were, and nothing is saved, so the notes file is untouched
    #[test]
    fn a_note_being_typed_keeps_the_ring_from_the_key() {
        let monitor = format!("desk-note-keeps-{}", std::process::id());
        let held = notes::take();

        assert!(!note_keeps(&monitor, Key::Right));
        assert!(!note_keeps(&monitor, Key::Left));

        notes::put().start(&monitor, &[String::from("one")]);

        assert!(notes::editing(&monitor));
        assert!(note_keeps(&monitor, Key::Left));
        assert!(note_keeps(&monitor, Key::Right));
        assert!(note_keeps(&monitor, Key::Enter));
        assert!(note_keeps(&monitor, Key::Character('x')));

        // an arrow inserted nothing; Enter started a note and the character went into it. Escape
        // is not pressed here: it would save, and restoring the session's cards drops this unsaved
        assert_eq!(
            notes::shown(&monitor, &[]),
            vec![String::from("one"), String::from(""), String::from("x")]
        );
        assert!(notes::editing(&monitor));

        notes::restore(held);

        assert!(!notes::editing(&monitor));
        assert!(!note_keeps(&monitor, Key::Right));
    }
}
