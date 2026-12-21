//! The Controls Surface: tiles for Wi-Fi, Bluetooth, caffeine, Do Not Disturb, the night light,
//! Focus and, where the battery supports it, its charge limit, as `controls.tiles` orders and sizes
//! them, the speaker's volume and the screen's brightness as levels, and the power profile.
//! Each is one press or one drag, never a menu: it is not a settings app. What the machine does not
//! have, or whose daemon is not running, keeps its place, faded, says so, and does nothing. Its
//! header names the apps the privacy cluster stands for, and ends a PipeWire screen cast with Stop sharing.
//!
//! The Wi-Fi and Bluetooth switches' tiles each open a sub-surface in its place, their knobs still
//! switching them: the networks in range, to join or leave, and the password a secured one asks
//! for; or the Bluetooth devices, to pair, connect, disconnect or forget. The speaker's
//! level ends in a sliders button to the Audio sub-surface: the devices to play on and record from, the
//! microphone's level and mute, and each app's level. A sub-surface goes back a level by its chevron or Escape. Every target
//! is a key away, a ring on the one the arrows reach (`focus`). The pencil in the header arranges
//! the tiles (`arrange`): move, resize, hide or bring back, saved by Done.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::sources::brightness::Brightness;
use crate::sources::pulse::Audio;
use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Color, Column, Cursor, End, Key, Padding, Parent, Rectangle, Row, Scroll, Start, Text,
    Widget, children,
};

use self::focus::{Act, At, Focus, Subsurface};
use super::slider::Slider;
use super::{Outline, store};
use crate::cluster;
use crate::config::{self, NightMode};
use crate::icon::Icon;
use crate::island::activity::Uplink;
use crate::island::geometry;
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::later::Later;
use crate::modules;
use crate::sources::audio::{self as sound, Direction, Mixer, Switching};
use crate::sources::battery::{BatteryLevel, Remaining};
use crate::sources::bluetooth::{self as bluez, Adapter, Prompt, Request};
use crate::sources::caffeine;
use crate::sources::charge_limit::{self, ChargeLimit};
use crate::sources::focus as quiet;
use crate::sources::network::{Connectivity, set_wifi};
use crate::sources::night_light::{self, Shade};
use crate::sources::niri::Target;
use crate::sources::notifications::{self, timed};
use crate::sources::power::{self, Profile, Profiles};
use crate::sources::privacy::{self, Privacy};
use crate::sources::system::Radio;
use crate::sources::wifi::{self as wireless, Join, Networks};
use crate::theme::space::{INSET, TARGET};
use crate::theme::{self, radius};
use crate::tiles::{self, Placed, Size, Tile};
use crate::view::rise;

mod arrange;
mod audio;
mod bluetooth;
mod focus;
pub(super) mod list;
mod motion;
mod wifi;

use motion::Control;

// the content's width, which every row fills
const WIDTH: f32 = geometry::CONTROLS.width - 2.0 * INSET;

const DISABLED: f32 = 0.75;
const HEADER: f32 = 20.0;
const GAP: f32 = 8.0;

// the Stop sharing pill
const STOP: f32 = 96.0;

// a switch, round ends concentric with its knob
const SWITCH: f32 = 48.0;
const SWITCH_GAP: f32 = 8.0;
const KNOB: f32 = 32.0;
const KNOB_INSET: f32 = (SWITCH - KNOB) / 2.0;

const ICON_GAP: f32 = 10.0;
const VALUE_GAP: f32 = 6.0;
const MIXER: f32 = 32.0;

// Three section gaps and one between the sliders share the fixed panel height.
fn vertical_spacing() -> (f32, f32) {
    let gap = theme::space::scaled(GAP);
    (gap, INSET - 2.0 * (gap - GAP))
}

// compact room for "100", the dot matrix's readout
const DOT_PITCH: f32 = 2.5;
const DOT_RADIUS: f32 = 1.0;
const NUMBER: f32 = 17.0 * DOT_PITCH;

// the power profiles' track, their segments a target high inside it
const TRACK: f32 = 28.0;
const TRACK_INSET: f32 = (TRACK - TARGET) / 2.0;

/*
 * the top level, or the sub-surface entered from it. `visit`, `held` and `dnd` are the view's own
 * read of IslandService, so this never reads it again; `dnd` is none while the notifications Module
 * is off, since nothing heeds it then. `open` says the Surface is open rather than fading out, so
 * only then does the ring show
 */
pub fn surface(open: bool, visit: u64, held: bool, dnd: Option<bool>) -> Rectangle {
    motion::begin(open.then_some(visit));
    let shape = geometry::CONTROLS;
    let focus = Focus::read().of(visit, held);

    let grid = targets(&focus);
    let focus = settled(focus, &grid);
    let ring = open.then(|| focus.ring(&grid)).flatten();

    let (gap, inset) = if focus.sub.is_none() {
        vertical_spacing()
    } else {
        (GAP, INSET)
    };
    let content = match &focus.sub {
        None => Column::new(children![
            rise(0, header(ring.as_ref())),
            rise(1, switches(dnd, ring.as_ref())),
            rise(2, levels(ring.as_ref(), gap)),
            rise(3, profiles(ring.as_ref()))
        ])
        .width(WIDTH)
        .gap(gap),
        Some(Subsurface::Wifi) => wifi::networks(
            Connectivity::read().wifi,
            &Networks::read(),
            &Join::read(),
            focus.offset,
            ring.as_ref(),
        ),
        Some(Subsurface::Password { ssid, secret }) => {
            wifi::password(ssid, secret, Join::read().failed(ssid))
        }
        Some(Subsurface::Bluetooth) => {
            let prompt = Prompt::read();

            // a PIN is typed, so no ring shows on its row
            let ring = match *prompt {
                Prompt::Pin { .. } => None,
                _ => ring.as_ref(),
            };

            bluetooth::devices(
                &Adapter::read(),
                &Request::read(),
                &prompt,
                focus.offset,
                ring,
            )
        }
        Some(Subsurface::Audio(view)) => audio::sound(
            &mixer(),
            *Switching::read(),
            *view,
            focus.offset,
            ring.as_ref(),
        ),
        Some(Subsurface::Focus) => focus_drawer(dnd, focus.offset, ring.as_ref()),
        Some(Subsurface::Arrange {
            draft,
            chosen,
            mode,
            drag,
            ..
        }) => arrange::view(draft, *chosen, *mode, drag.as_ref(), ring.as_ref()),
    };

    Rectangle::new()
        .width(shape.width)
        .height(shape.height)
        .padding(Padding {
            top: inset,
            right: INSET,
            bottom: inset,
            left: INSET,
        })
        .align_child(Start, Start)
        .child(content)
}

// every target of `focus`'s level, read now
fn targets(focus: &Focus) -> Vec<Vec<(At, f32)>> {
    let mute = focus.sub.is_none()
        && modules::on("privacy")
        && cluster::on()
        && can_mute(&Privacy::read());
    focus.grid_with_capture(rows(focus.sub.as_ref()), sharing().is_some(), mute)
}

fn can_mute(privacy: &Privacy) -> bool {
    privacy.sensors.as_ref().is_some_and(|s| s.microphone)
        && modules::on("audio")
        && !Audio::read().microphone_muted()
}

/*
 * the sessions of the casts the header can stop, none while it does not name casts or no PipeWire
 * one runs; a wlr-screencopy cast, like a recording or Kanade's own capture, cannot be stopped
 */
fn sharing() -> Option<BTreeSet<u64>> {
    let named = modules::on("privacy") && cluster::on();

    named
        .then(|| Privacy::read().sessions.clone())
        .filter(|sessions| !sessions.is_empty())
}

/*
 * whether a tile has a place now: Focus needs its Module, the charge limit a battery that supports
 * it. The rest keep their place, faded, when they cannot act
 */
fn visible(tile: Tile) -> bool {
    match tile {
        Tile::Focus => modules::on("focus"),
        Tile::ChargeLimit => charge_limit().is_some(),
        Tile::PowerProfile => modules::on("power"),
        Tile::Media => modules::on("media"),
        Tile::Capture => modules::on("capture-surface"),
        _ => true,
    }
}

// the tiles that show, in the rows `controls.tiles` packs them into
fn layout() -> Vec<Vec<Placed>> {
    let list: Vec<Placed> = config::get()
        .tiles
        .iter()
        .copied()
        .filter(|placed| visible(placed.tile))
        .collect();

    tiles::rows(&list)
}

// the targets of the tiles' rows, at the middle of where `switches` draws each
fn tile_rows() -> Vec<Vec<(At, f32)>> {
    layout()
        .iter()
        .map(|row| {
            let widths = tiles::widths(row, WIDTH, SWITCH_GAP, SWITCH);
            let mut targets = Vec::new();
            let mut left = 0.0;

            for (placed, width) in row.iter().zip(widths) {
                let at = |across: f32| (left + across) / WIDTH;

                match placed.tile {
                    Tile::Focus if placed.size == Size::Icon => {
                        targets.push((At::Focus, at(width / 2.0)))
                    }
                    Tile::Wifi | Tile::Bluetooth | Tile::Focus => {
                        let (knob, tile) = match placed.tile {
                            Tile::Wifi => (At::WifiSwitch, At::Wifi),
                            Tile::Bluetooth => (At::BluetoothSwitch, At::Bluetooth),
                            _ => (At::FocusSwitch, At::Focus),
                        };

                        targets.push((knob, at(KNOB_INSET + KNOB / 2.0)));
                        targets.push((tile, at((KNOB_INSET + KNOB + width) / 2.0)));
                    }
                    tile => targets.push((target(tile), at(width / 2.0))),
                }

                left += width + SWITCH_GAP;
            }

            targets
        })
        .collect()
}

// what the ring is on for a tile that is one target
fn target(tile: Tile) -> At {
    match tile {
        Tile::Wifi => At::Wifi,
        Tile::Bluetooth => At::Bluetooth,
        Tile::Caffeine => At::Caffeine,
        Tile::Dnd => At::Dnd,
        Tile::NightLight => At::NightLight,
        Tile::Focus => At::Focus,
        Tile::ChargeLimit => At::ChargeLimit,
        Tile::PowerProfile => At::PowerProfile,
        Tile::Media => At::Media,
        Tile::Capture => At::Capture,
    }
}

// the icon a tile has, on the Surface and in its arrangement
fn icon(tile: Tile) -> Icon {
    match tile {
        Tile::Wifi => Icon::Wifi,
        Tile::Bluetooth => Icon::Bluetooth,
        Tile::Caffeine => Icon::Cup,
        Tile::Dnd => Icon::Moon,
        Tile::NightLight => Icon::Sunset,
        Tile::Focus => Icon::Focus,
        Tile::ChargeLimit => Icon::BatteryLimit,
        Tile::PowerProfile => Icon::Bolt,
        Tile::Media => Icon::Music,
        Tile::Capture => Icon::Camera,
    }
}

// the targets a listing sub-surface lists under its header, or the tiles', read now
fn rows(sub: Option<&Subsurface>) -> Vec<Vec<(At, f32)>> {
    match sub {
        None => tile_rows(),
        Some(Subsurface::Wifi) => wifi::rows(Connectivity::read().wifi, &Networks::read()),
        Some(Subsurface::Bluetooth) => bluetooth::rows(&Adapter::read(), &Prompt::read()),
        Some(Subsurface::Audio(view)) => audio::rows(&mixer(), *view),
        Some(Subsurface::Focus) => focus_rows(),
        Some(Subsurface::Arrange {
            draft,
            chosen,
            mode,
            ..
        }) => arrange::rows(draft, *chosen, *mode),
        _ => Vec::new(),
    }
}

// the devices and apps, none while `audio` is off, as nothing follows them then
fn mixer() -> Mixer {
    if modules::on("audio") {
        Mixer::read().clone()
    } else {
        Mixer::default()
    }
}

fn header_title() -> Text {
    Text::new("Quick Settings")
        .size(theme::text::TITLE)
        .weight(theme::text::SEMIBOLD)
}

// Only the empty spacer between the title and the edit button can host feedback.
pub(crate) fn hud_space() -> Option<(f32, f32)> {
    if Focus::read().sub.is_some()
        || (modules::on("privacy") && cluster::on() && Privacy::read().any())
        || battery().is_some()
    {
        return None;
    }
    let kanade_runtime::Size::Fixed(title) = header_title().width() else {
        return None;
    };
    Some((INSET + title + ICON_GAP, INSET + HEADER + ICON_GAP))
}

fn battery() -> Option<(Option<u8>, String)> {
    if !modules::on("battery") {
        return None;
    }
    let percent = BatteryLevel::read().percent;
    let status = Remaining::read().said();
    let label = match (percent, status) {
        (Some(p), Some(status)) => format!("{p}% · {status}"),
        (Some(p), None) => format!("{p}%"),
        (None, status) => status?,
    };
    Some((percent, label))
}

fn header(ring: Option<&At>) -> Row {
    let mut header = children![header_title().color(theme::island().on_surface)];

    // the dots only mark a capture, so the apps behind them are named here
    if modules::on("privacy") && cluster::on() {
        header.extend(capturing(&Privacy::read(), ring));
    }

    // Give capture names and Stop sharing the full header when privacy is active.
    if header.len() == 1
        && let Some((percent, label)) = battery()
    {
        header.push(Box::new(Rectangle::new().width(Parent).height(HEADER)));
        if let Some(percent) = percent {
            let roles = theme::island();
            header.push(Box::new(
                Rectangle::new()
                    .width(32.0)
                    .height(6.0)
                    .radius(3.0)
                    .fill(roles.surface_container_high)
                    .child(
                        Rectangle::new()
                            .width(32.0 * f32::from(percent) / 100.0)
                            .height(6.0)
                            .radius(3.0)
                            .fill(roles.primary),
                    ),
            ));
        }
        header.push(Box::new(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::MEDIUM),
        ));
    }

    // the pencil at the end, over the room the capture or the time leaves
    if header.len() == 1 {
        header.push(Box::new(Rectangle::new().width(Parent).height(HEADER)));
    }

    header.push(Box::new(pencil(ring == Some(&At::Edit))));

    Row::new(header)
        .width(WIDTH)
        .height(HEADER)
        .gap(ICON_GAP)
        .align(Center)
}

// arranges the tiles
fn pencil(ring: bool) -> Rectangle {
    Rectangle::new()
        .width(HEADER)
        .height(HEADER)
        .radius(theme::panel_radius(HEADER / 2.0))
        .align_child(Center, Center)
        .border_if(ring)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, "edit").label("Edit tiles"))
        .on_click(super::on_left(|| {
            click(Act::Press(At::Edit));
        }))
        .child(Icon::Grid.on(14.0, theme::island().on_surface_variant))
}

/*
 * the cluster's glyphs, then the apps using a microphone or camera and what the screen casts
 * capture; niri cannot say who casts, so a cast is a window's or a screen's and no app's. At the
 * end Stop sharing, only while a PipeWire cast runs, `ring` saying the ring is on it
 */
fn capturing(privacy: &Privacy, ring: Option<&At>) -> Option<Box<dyn Widget>> {
    if !privacy.any() {
        return None;
    }

    let mut row = cluster::glyphs(privacy);
    let apps = privacy
        .sensors
        .iter()
        .flat_map(|sensors| sensors.apps.clone());
    let paused = if privacy.paused { " (paused)" } else { "" };
    let casts = privacy.casts.iter().filter_map(|target| match target {
        Target::Screen => Some(format!("Screen cast{paused}")),
        Target::Window => Some(format!("Window cast{paused}")),
        Target::Unknown => None,
    });
    let named: Vec<String> = apps.chain(casts).collect();

    if !named.is_empty() {
        row.push(Box::new(
            Text::new(named.join(", "))
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::MEDIUM)
                .elide(),
        ));
    }

    let mute = can_mute(privacy);
    let stop_cast = !privacy.sessions.is_empty();
    if mute || stop_cast {
        row.push(Box::new(Rectangle::new().width(Parent).height(HEADER)));
    }
    if mute {
        let (hovered, held) = super::control::state("controls-mute-mic");
        let button = Rectangle::new()
            .width(HEADER)
            .height(HEADER)
            .align_child(Center, Center)
            .cursor(Cursor::Pointer)
            .semantics(|| Semantics::new(Role::Button, "mute-mic").label("Mute default microphone"))
            .on_click(super::on_left(|| click(Act::Press(At::MuteMic))))
            .child(Icon::MicrophoneMuted.draw(14.0));
        let button = super::control::interact(button, "controls-mute-mic");
        row.push(Box::new(super::control::chrome(
            button,
            HEADER,
            super::control::Tone::Secondary,
            hovered,
            held,
            ring == Some(&At::MuteMic),
        )));
    }
    if stop_cast {
        row.push(Box::new(stop(ring == Some(&At::Stop))));
    }

    Some(Box::new(Row::new(row).width(Parent).gap(6.0).align(Center)))
}

// the pill that stops the PipeWire casts
fn stop(ring: bool) -> Rectangle {
    let (hovered, held) = super::control::state("controls-stop");
    let button = Rectangle::new()
        .width(STOP)
        .height(HEADER)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, "stop"))
        .on_click(super::on_left(|| {
            click(Act::Press(At::Stop));
        }))
        .child(
            Text::new("Stop sharing")
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface)
                .weight(theme::text::SEMIBOLD),
        );
    let button = super::control::interact(button, "controls-stop");
    super::control::chrome(
        button,
        HEADER,
        super::control::Tone::Secondary,
        hovered,
        held,
        ring,
    )
}

/*
 * the tiles as `controls.tiles` arranges them: a half is a switch, a full one a switch across the
 * row, an icon a round button
 */
fn switches(dnd: Option<bool>, ring: Option<&At>) -> Column {
    let rows = layout()
        .into_iter()
        .map(|row| {
            let widths = tiles::widths(&row, WIDTH, SWITCH_GAP, SWITCH);
            let tiles = row
                .iter()
                .zip(widths)
                .filter_map(|(placed, width)| tile(placed, width, dnd, ring))
                .collect();

            Box::new(Row::new(tiles).gap(SWITCH_GAP)) as Box<dyn Widget>
        })
        .collect();

    Column::new(rows).gap(SWITCH_GAP)
}

#[derive(PartialEq)]
struct Hovered(Option<Tile>);

impl Service for Hovered {
    fn new() -> Self {
        Self(None)
    }
    fn listen() {}
}

// one tile, none for what has no place now
fn tile(
    placed: &Placed,
    width: f32,
    dnd: Option<bool>,
    ring: Option<&At>,
) -> Option<Box<dyn Widget>> {
    let on = |at: At| ring == Some(&at);

    // a radio's knob switches it, and the rest of its tile opens its sub-surface
    let (item, knob, opens) = match placed.tile {
        Tile::Wifi => (
            self::wifi(&Connectivity::read()),
            on(At::WifiSwitch),
            Some(At::Wifi),
        ),
        Tile::Bluetooth => (
            self::bluetooth(&Adapter::read()),
            on(At::BluetoothSwitch),
            Some(At::Bluetooth),
        ),
        Tile::Caffeine => (
            self::caffeine(modules::on("caffeine").then(|| caffeine::newest().is_some())),
            false,
            None,
        ),
        Tile::Dnd => (self::dnd(dnd), false, None),
        Tile::NightLight => (self::night_light(), false, None),
        Tile::Focus => (self::focus(), on(At::FocusSwitch), Some(At::Focus)),
        Tile::ChargeLimit => (self::charge_limit()?, false, None),
        Tile::PowerProfile => (self::power_profile(), false, None),
        tile @ (Tile::Media | Tile::Capture) => {
            let at = target(tile);
            let mut parts = children![icon(tile).draw(20.0)];
            if placed.size != Size::Icon {
                parts.push(Box::new(
                    Text::new(tile.label())
                        .size(theme::text::LABEL)
                        .weight(theme::text::SEMIBOLD)
                        .color(theme::island().on_surface),
                ));
                parts.push(Box::new(Icon::Forward.draw(14.0)));
            }
            return Some(Box::new(
                Rectangle::new()
                    .width(width)
                    .height(SWITCH)
                    .identity(("quick-tile", tile.name()))
                    .radius(theme::panel_radius(SWITCH / 2.0))
                    .fill(theme::island().surface_container)
                    .align_child(Center, Center)
                    .border_if(on(at.clone()))
                    .semantics(|| Semantics::new(Role::Button, tile.name()).label(tile.label()))
                    .cursor(Cursor::Pointer)
                    .on_click(super::on_left(move || click(Act::Press(at.clone()))))
                    .child(Row::new(parts).gap(GAP).align(Center)),
            ));
        }
    };

    let ring = on(target(placed.tile));

    let enabled = item.press.is_some();
    let tile = placed.tile;
    let target = f32::from(item.on);
    let phase = if enabled {
        motion::sample(Control::Tile(tile), target)
    } else {
        target
    };
    let mut face = if placed.size == Size::Icon {
        round(item, ring, opens, phase)
    } else {
        switch(item, width, knob, ring, opens, phase)
    }
    .identity(("quick-tile", tile.name()));
    if enabled {
        if !ring && !knob && Hovered::read().0 == Some(tile) {
            face = face.border(1.0, theme::faded(theme::island().outline, 0.75));
        }
        face = face.on_hover(move |inside| {
            if inside {
                store(Hovered(Some(tile)));
            } else if Hovered::read().0 == Some(tile) {
                store(Hovered(None));
            }
        });
    }
    Some(Box::new(face))
}

// one switch, as the Surface draws it
#[derive(Debug, Clone, PartialEq)]
struct Switch {
    icon: Icon,
    name: &'static str,

    // what it is on, or that it is off or unavailable
    status: String,

    on: bool,

    // none while unavailable
    press: Option<Press>,
}

// what pressing a switch asks for, decided when drawn so a press does what it showed
#[derive(Debug, Clone, PartialEq)]
enum Press {
    Wifi(bool),
    Bluetooth { adapter: String, on: bool },
    Caffeine(bool),
    Dnd(bool),
    NightLight(bool),
    ChargeLimit(bool),
    Profile(Profile),
    Focus,
}

fn wifi(connectivity: &Connectivity) -> Switch {
    let joined = match &connectivity.uplink {
        Some(Uplink::Wifi(ssid)) => ssid.clone(),
        Some(Uplink::Wired) => String::from("On · Wired active"),
        Some(Uplink::Other(_)) => String::from("On"),
        None => String::from("On · No network"),
    };

    radio(
        icon(Tile::Wifi),
        "Wi-Fi",
        connectivity.wifi,
        joined,
        Press::Wifi,
    )
}

// the connected device by name, or the first and how many more
fn bluetooth(adapter: &Adapter) -> Switch {
    let connected: Vec<&str> = adapter
        .devices
        .iter()
        .filter(|device| device.connected)
        .map(|device| device.name.as_str())
        .collect();

    let status = if connected.is_empty() {
        String::from(if adapter.discovering {
            "Scanning…"
        } else {
            "On · No devices"
        })
    } else if let [only] = connected[..] {
        only.to_owned()
    } else {
        format!("{} +{}", connected[0], connected.len() - 1)
    };

    let path = adapter.path.clone();

    radio(
        icon(Tile::Bluetooth),
        "Bluetooth",
        adapter.radio,
        status,
        |on| Press::Bluetooth { adapter: path, on },
    )
}

// `status` says what an On radio is on; `press` asks for it on or off
fn radio(
    icon: Icon,
    name: &'static str,
    radio: Radio,
    status: String,
    press: impl FnOnce(bool) -> Press,
) -> Switch {
    let (status, on) = match radio {
        Radio::Missing => (String::from("Unavailable"), false),
        Radio::Off => (String::from("Off"), false),
        Radio::On => (status, true),
    };

    Switch {
        icon,
        name,
        status,
        on,
        press: (radio != Radio::Missing).then(|| press(!on)),
    }
}

// `on` is none while `caffeine` is off, which leaves it unavailable
fn caffeine(on: Option<bool>) -> Switch {
    let status = match on {
        None => "Unavailable",
        Some(true) => "On",
        Some(false) => "Off",
    };

    Switch {
        icon: icon(Tile::Caffeine),
        name: "Caffeine",
        status: String::from(status),
        on: on == Some(true),
        press: on.map(|on| Press::Caffeine(!on)),
    }
}

fn dnd(on: Option<bool>) -> Switch {
    // a timed one says when it ends
    let status = match on {
        None => String::from("Unavailable"),
        Some(true) => timed::ends()
            .and_then(timed::label)
            .map_or_else(|| String::from("On"), |at| format!("Until {at}")),
        Some(false) => String::from("Off"),
    };

    Switch {
        icon: icon(Tile::Dnd),
        name: "Do Not Disturb",
        status,
        on: on == Some(true),
        press: on.map(|on| Press::Dnd(!on)),
    }
}

/*
 * on while `night-light.mode` is not off, saying when, or why wlsunset is not running; unavailable
 * while its Module is off or wlsunset is not installed
 */
fn night_light() -> Switch {
    let shade = modules::on("night-light").then(|| Shade::read().clone());
    let night = config::get().night_light;
    let on = night.mode != NightMode::Off;

    let status = match &shade {
        None => String::from("Unavailable"),
        Some(shade) if shade.missing => format!("Needs {}", night_light::WLSUNSET),
        Some(Shade {
            failed: Some(why), ..
        }) if on => why.clone(),
        Some(_) => match (night.mode, night.sunset, night.sunrise) {
            (NightMode::Off, ..) => String::from("Off"),
            (NightMode::On, ..) => String::from("On"),
            (NightMode::Schedule, Some(sunset), Some(sunrise)) => format!("{sunset} to {sunrise}"),
            (NightMode::Schedule, ..) => String::from("Sunset to sunrise"),
        },
    };

    Switch {
        icon: icon(Tile::NightLight),
        name: "Night Light",
        status,
        on: on && shade.is_some(),
        press: shade
            .filter(|shade| !shade.missing)
            .map(|_| Press::NightLight(!on)),
    }
}

// on while Focus holds what it turned on
fn focus() -> Switch {
    let on = quiet::Quiet::read().on;

    Switch {
        icon: icon(Tile::Focus),
        name: "Focus",
        status: String::from(if on { "On" } else { "Off" }),
        on,
        press: Some(Press::Focus),
    }
}

fn switch_fill(off: Color, on: Color, phase: f32) -> Color {
    // Mono containers are translucent. Mixing RGB alone turns them opaque even at rest.
    let alpha = f32::from(off.alpha()) * (1.0 - phase) + f32::from(on.alpha()) * phase;
    theme::faded(theme::mix(off, on, phase), alpha / 255.0)
}

fn paper_ring(fill: Color, p: theme::Palette) -> bool {
    let ground = theme::over(fill, p.paper);
    theme::contrast(ground, p.paper) > theme::contrast(ground, p.cobalt)
}

fn switch_face(icon: Icon, off: Color, phase: f32) -> (Color, Rectangle, Color) {
    let roles = theme::island();
    let fill = switch_fill(off, roles.primary, phase);
    let ground = theme::over(fill, roles.surface);
    // Switch inks at the contrast crossover so the glyph never dissolves into its fill.
    let ink = if phase == 1.0
        || (phase > 0.0
            && theme::contrast(ground, roles.on_primary)
                > theme::contrast(ground, roles.on_surface_variant))
    {
        roles.on_primary
    } else {
        roles.on_surface_variant
    };
    let emphasis = 4.0 * phase * (1.0 - phase);
    let glyph = match icon {
        Icon::Wifi | Icon::Bluetooth => icon.radio(18.0, ink, phase),
        _ => icon.on(18.0, ink),
    };
    (fill, glyph.scale(1.0 + 0.22 * emphasis), ink)
}

fn round(item: Switch, ring: bool, opens: Option<At>, phase: f32) -> Rectangle {
    let (fill, icon, ink) = switch_face(item.icon, theme::island().surface_container, phase);

    let round = Rectangle::new()
        .width(SWITCH)
        .height(SWITCH)
        .radius(SWITCH / 2.0)
        .fill(fill)
        .align_child(Center, Center)
        .focus_border(
            ring,
            ring && theme::paper().is_some_and(|p| paper_ring(fill, p)),
        );

    if let Some(at) = opens {
        return round
            .child(Row::new(children![icon, Icon::Forward.on(12.0, ink)]).align(Center))
            .semantics(|| toggle(Role::Button, item.name, &item.status, item.on, false))
            .cursor(Cursor::Pointer)
            .on_click(super::on_left(move || click(Act::Press(at.clone()))));
    }

    let round = round.child(icon).semantics(|| {
        toggle(
            Role::Toggle,
            item.name,
            &item.status,
            item.on,
            item.press.is_none(),
        )
    });

    match item.press {
        None => round.opacity(DISABLED),
        Some(press) => round
            .cursor(Cursor::Pointer)
            .on_click(super::on_left(move || click_switch(press.clone()))),
    }
}

// a switch's node: named for the switch, its status being what a network or a device is called
fn toggle(role: Role, name: &'static str, status: &str, on: bool, disabled: bool) -> Semantics {
    let id = match name {
        "Wi-Fi" => "wifi",
        "Bluetooth" => "bluetooth",
        "Caffeine" => "caffeine",
        "Do Not Disturb" => "dnd",
        "Night Light" => "night-light",
        "Focus" => "focus",
        "Power Profile" => "power-profile",
        "Limit Charge" => "limit-charge",
        _ => "switch",
    };

    let node = Semantics::new(role, id)
        .label(name)
        .content(status)
        .disabled(disabled);

    if role == Role::Toggle {
        node.checked(on)
    } else {
        node
    }
}

/*
 * the active power profile, on while it is not Balanced; pressing it asks for the next one the
 * machine has, as `kanade power-profile cycle` does. Not pressable without the daemon
 */
fn power_profile() -> Switch {
    let profiles = Profiles::read().clone();

    let next = profiles.active.and_then(|active| {
        let at = profiles.available.iter().position(|each| *each == active)?;

        Some(profiles.available[(at + 1) % profiles.available.len()])
    });

    Switch {
        icon: icon(Tile::PowerProfile),
        name: "Power Profile",
        status: profiles
            .active
            .map_or("Unavailable", Profile::label)
            .to_owned(),
        on: profiles
            .active
            .is_some_and(|active| active != Profile::Balanced),
        press: next
            .filter(|next| Some(*next) != profiles.active)
            .map(Press::Profile),
    }
}

/*
 * on while UPower stops charging short of full, saying where, or that UPower is being asked, or why
 * it refused; none, so not drawn, while the battery cannot limit its charge or its Module is off
 */
fn charge_limit() -> Option<Switch> {
    let limit = modules::on("battery")
        .then(|| ChargeLimit::read().clone())
        .filter(|limit| limit.supported)?;

    let status = match (&limit.asked, limit.enabled, limit.end) {
        (Some((_, None)), ..) => String::from("Asking"),
        (Some((_, Some(Err(why)))), ..) => why.clone(),
        (_, true, Some(end)) => format!("Stops at {end}%"),
        (_, true, None) => String::from("On"),
        (_, false, _) => String::from("Off"),
    };

    Some(Switch {
        icon: icon(Tile::ChargeLimit),
        name: "Limit Charge",
        status,
        on: limit.enabled,
        press: Some(Press::ChargeLimit(!limit.enabled)),
    })
}

/*
 * its knob filled while on, then its name and status. Pressing it switches it, or with `opens` only
 * its knob does, and the rest of it, a chevron at its end, presses `opens`, its sub-surface.
 * `knob_ring` and `ring` say the ring is on the knob or the whole of it
 */
fn switch(
    item: Switch,
    width: f32,
    knob_ring: bool,
    ring: bool,
    opens: Option<At>,
    phase: f32,
) -> Rectangle {
    let roles = theme::island();
    let (fill, icon, _) = switch_face(item.icon, roles.surface_container_high, phase);

    // single crisp focus ring directly on the knob; gently tone a near-white active fill so the ring reads
    let knob_fill =
        if knob_ring && theme::contrast(theme::over(fill, roles.surface), roles.on_surface) < 1.5 {
            switch_fill(fill, roles.surface, 0.22 * phase)
        } else {
            fill
        };

    let knob = Rectangle::new()
        .width(KNOB)
        .height(KNOB)
        .radius(KNOB / 2.0)
        .fill(knob_fill)
        .align_child(Center, Center)
        .focus_border(
            knob_ring,
            knob_ring && theme::paper().is_some_and(|p| paper_ring(knob_fill, p)),
        )
        .child(icon);

    let right = 10.0;
    // Start both labels at the same x, allowing for the split tile’s divider.
    let gap = if opens.is_some() { 5.0 } else { 11.0 };
    let chevron = if opens.is_some() {
        // Reserve a separator between the power button and drawer.
        1.0 + gap + 16.0 + gap
    } else {
        0.0
    };
    let words = Column::new(children![
        Text::new(item.name)
            .size(theme::text::LABEL)
            .color(roles.on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide(),
        Text::new(&item.status)
            .size(theme::text::LABEL_SMALL)
            .color(if item.on {
                roles.on_surface
            } else {
                roles.on_surface_variant
            })
            .weight(theme::text::MEDIUM)
            .elide(),
    ])
    .width(width - KNOB_INSET - KNOB - gap - right - chevron)
    .gap(2.0);

    let on = item.on;
    let press = item.press;

    // The full height beside the divider toggles, including the space around the knob.
    let knob = if opens.is_some() {
        Rectangle::new()
            .width(KNOB_INSET + KNOB)
            .height(SWITCH)
            .align_child(End, Center)
            .child(knob)
    } else {
        knob
    };
    let knob = match (&press, &opens) {
        (Some(press), Some(_)) => {
            let press = press.clone();

            knob.cursor(Cursor::Pointer)
                .semantics(|| {
                    Semantics::new(Role::Toggle, "toggle")
                        .label(item.name)
                        .content(&item.status)
                        .checked(on)
                })
                .on_click(super::on_left(move || {
                    click_switch(press.clone());
                }))
        }
        _ => knob,
    };

    let parts = if opens.is_some() {
        let divider = Rectangle::new()
            .width(1.0)
            .height(24.0)
            .fill(theme::faded(roles.outline, 0.45));
        children![
            knob,
            divider,
            words,
            Icon::Forward.on(16.0, roles.on_surface_variant)
        ]
    } else {
        children![knob, words]
    };

    let switch = Rectangle::new()
        .width(width)
        .height(SWITCH)
        .radius(theme::panel_radius(radius::CARD))
        .continuous()
        .fill(if phase > 0.0 && theme::paper().is_none() {
            theme::over(
                theme::faded(roles.primary, 0.16 * phase),
                roles.surface_container,
            )
        } else {
            roles.surface_container
        })
        .padding(Padding {
            top: 0.0,
            right,
            bottom: 0.0,
            left: if opens.is_some() { 0.0 } else { KNOB_INSET },
        })
        .align_child(Start, Center)
        .border_if(ring)
        .semantics(|| {
            // one that opens its list is a button, and its toggle is the knob inside it
            let role = if opens.is_some() {
                Role::Button
            } else {
                Role::Toggle
            };

            toggle(role, item.name, &item.status, on, press.is_none())
        })
        .child(Row::new(parts).gap(gap).align(Center));

    match (press, opens) {
        (None, _) => switch.opacity(DISABLED),
        (Some(_), Some(opens)) => {
            switch
                .cursor(Cursor::Pointer)
                .on_click(super::on_left(move || {
                    click(Act::Press(opens.clone()));
                }))
        }
        (Some(press), None) => switch
            .cursor(Cursor::Pointer)
            .on_click(super::on_left(move || {
                click_switch(press.clone());
            })),
    }
}

// a switch clicked: the ring hides, as for any click
fn click_switch(press: Press) {
    hide();
    run(press);
}

fn run(press: Press) {
    match press {
        Press::Wifi(on) => set_wifi(on),
        Press::Bluetooth { adapter, on } => bluez::power(adapter, on),
        Press::Caffeine(on) => caffeine::request(
            if on {
                caffeine::Request::On(None)
            } else {
                caffeine::Request::Off
            },
            Later::detached(),
        ),
        Press::Dnd(on) => notifications::set_dnd(on, Instant::now()),
        Press::NightLight(on) => night_light::switch(on),
        Press::Focus => quiet::toggle(),
        // refused at once only when it is no longer supported, which the switch then stops showing
        Press::ChargeLimit(on) => {
            let _ = charge_limit::ask(on, None);
        }
        Press::Profile(profile) => power::set(profile),
    }
}

/*
 * the speaker, its icon pressed to mute and its sliders button to open the Audio sub-surface, then the
 * screen. Disabled modules skip the service read and show N/A.
 */
fn levels(ring: Option<&At>, gap: f32) -> Column {
    let speaker = modules::on("audio").then(|| {
        let audio = Audio::read();

        (audio.volume(), audio.muted())
    });

    let screen = modules::on("brightness")
        .then(|| {
            let brightness = Brightness::read();

            brightness.present().then(|| brightness.percent())
        })
        .flatten();

    let roles = theme::island();

    let icon = Rectangle::new()
        .width(TARGET)
        .height(TARGET)
        .radius(TARGET / 2.0)
        .align_child(Center, Center);

    let volume = match speaker {
        Some((volume, muted)) => {
            let icon = icon
                .cursor(Cursor::Pointer)
                .semantics(|| Semantics::new(Role::Toggle, "mute").checked(muted))
                .on_click(super::on_left(|| {
                    Audio::toggle_mute();
                }))
                .child(if muted {
                    Icon::SpeakerMuted.changing(
                        crate::icon::Slot::ControlsVolume,
                        20.0,
                        roles.on_surface_variant,
                    )
                } else {
                    Icon::Speaker(volume).changing(
                        crate::icon::Slot::ControlsVolume,
                        20.0,
                        roles.on_surface,
                    )
                });

            let tone = if muted {
                roles.on_surface_variant
            } else {
                roles.primary
            };

            level(
                icon,
                Some(Slider::Speaker),
                Some(volume),
                tone,
                muted,
                ring == Some(&At::Speaker),
                Some(mixer_button(ring == Some(&At::Audio), true)),
            )
        }
        None => level(
            icon.child(Icon::Speaker(0).draw(20.0)),
            None,
            None,
            roles.primary,
            false,
            ring == Some(&At::Speaker),
            Some(mixer_button(ring == Some(&At::Audio), false)),
        ),
    };

    let sun = Rectangle::new()
        .width(TARGET)
        .height(TARGET)
        .align_child(Center, Center)
        .child(Icon::Sun.draw(20.0));

    // a desktop monitor has no backlight to set
    let brightness = level(
        sun,
        screen.map(|_| Slider::Brightness),
        screen,
        roles.primary,
        false,
        ring == Some(&At::Brightness),
        None,
    );

    Column::new(children![volume, brightness]).gap(gap)
}

fn mixer_button(ring: bool, on: bool) -> Rectangle {
    let (hovered, held) = if on {
        super::control::state("controls-mixer")
    } else {
        (false, false)
    };
    let button = Rectangle::new()
        .width(MIXER)
        .height(TARGET)
        .align_child(Center, Center)
        .semantics(|| {
            Semantics::new(Role::Button, "sound")
                .label("Mixer")
                .disabled(!on)
        })
        .child(Icon::Sliders.draw(20.0));
    let button = super::control::chrome(
        button,
        TARGET,
        super::control::Tone::Secondary,
        hovered,
        held,
        ring,
    );

    if !on {
        return button.opacity(DISABLED);
    }

    super::control::interact(button, "controls-mixer")
        .cursor(Cursor::Pointer)
        .on_click(super::on_left(|| {
            click(Act::Press(At::Audio));
        }))
}

// row width and slider track width for a level row with or without a trailing mixer button
fn level_widths(has_end: bool) -> (f32, f32) {
    let row_width = if has_end {
        WIDTH - VALUE_GAP - MIXER
    } else {
        WIDTH
    };
    let slider_width = row_width - TARGET - ICON_GAP - VALUE_GAP - NUMBER;

    (row_width, slider_width)
}

/*
 * a level's readout in the shell's dot matrix, right-aligned in `NUMBER`'s room so one, two and
 * three digits keep their edge lined up; a glyph it has not got keeps the text
 */
fn numerals(percent: Option<u8>, ink: Color) -> Rectangle {
    let shown = percent
        .map(|percent| percent.to_string())
        .unwrap_or_else(|| String::from("N/A"));
    let readout: Box<dyn Widget> = match theme::dots::text(&shown, DOT_PITCH, DOT_RADIUS, ink) {
        Some(dots) => Box::new(dots),
        None => Box::new(
            Text::new(shown)
                .tabular()
                .size(theme::text::LABEL_SMALL)
                .color(ink)
                .weight(theme::text::SEMIBOLD),
        ),
    };

    Rectangle::new()
        .width(NUMBER)
        .height(TARGET)
        .align_child(End, Center)
        .child(readout)
}

/*
 * its icon (pressable to mute on the speaker row), its glass capsule slider, its dot readout,
 * then an optional trailing control (the mixer button on volume; none on brightness so it aligns
 * flush with the right edge); the wheel on the row before `end` moves it, as Left and Right do
 * with the ring on it. None to set leaves that faded and empty
 */
fn level(
    icon: Rectangle,
    slider: Option<Slider>,
    percent: Option<u8>,
    tone: Color,
    muted: bool,
    ring: bool,
    end: Option<Rectangle>,
) -> Row {
    let (row_width, slider_width) = level_widths(end.is_some());
    let fraction = f32::from(percent.unwrap_or(0)) / 100.0;

    let capsule = match slider {
        Some(slider) => {
            let thumb = motion::thumb(slider, ring);
            slider.capsule(slider_width, fraction, tone, muted, thumb)
        }
        None => Slider::disabled_capsule(slider_width).semantics(|| {
            Semantics::new(
                Role::Slider,
                if end.is_some() {
                    "volume"
                } else {
                    "brightness"
                },
            )
            .disabled(true)
        }),
    };

    let number = numerals(percent, theme::island().on_surface);

    let control = Row::new(children![capsule, number])
        .gap(VALUE_GAP)
        .align(Center);

    let level = Rectangle::new()
        .width(row_width)
        .height(TARGET)
        .radius(theme::panel_radius(TARGET / 2.0))
        .align_child(Start, Center)
        .border_if(ring)
        .child(
            Row::new(children![icon, control])
                .gap(ICON_GAP)
                .align(Center),
        );

    let level = match slider {
        Some(slider) => level.on_scroll(move |Scroll { y, .. }| slider.wheel(y)),
        None => level.opacity(DISABLED),
    };

    match end {
        Some(end) => Row::new(children![level, end])
            .width(WIDTH)
            .gap(VALUE_GAP)
            .align(Center),
        None => Row::new(children![level]).width(WIDTH).align(Center),
    }
}

/*
 * the bolt, then every profile, the active one filled. One the machine lacks is faded in its place,
 * and with no daemon running so is the whole row
 */
fn profiles(ring: Option<&At>) -> Rectangle {
    let profiles = Profiles::read().clone();
    let roles = theme::island();

    let width = WIDTH - TARGET - ICON_GAP;
    let segment = (width - 2.0 * TRACK_INSET) / Profile::ALL.len() as f32;

    let segments = Profile::ALL
        .into_iter()
        .map(|profile| {
            Box::new(self::segment(
                profile,
                segment,
                profiles.active == Some(profile),
                profiles.available.contains(&profile),
                ring == Some(&At::Profile(profile)),
            )) as Box<dyn Widget>
        })
        .collect();

    let track = Rectangle::new()
        .width(width)
        .height(TRACK)
        .radius(theme::panel_radius(TRACK / 2.0))
        .continuous()
        .fill(roles.surface_container)
        .padding(TRACK_INSET)
        .align_child(Start, Center)
        .child(Row::new(segments));

    let bolt = Rectangle::new()
        .width(TARGET)
        .height(TARGET)
        .align_child(Center, Center)
        .child(Icon::Bolt.draw(20.0));

    let bolt = if profiles.available.is_empty() {
        bolt.opacity(DISABLED)
    } else {
        bolt
    };
    Rectangle::new()
        .width(WIDTH)
        .height(TRACK)
        .align_child(Start, Center)
        .child(Row::new(children![bolt, track]).gap(ICON_GAP).align(Center))
}

fn segment(profile: Profile, width: f32, active: bool, available: bool, ring: bool) -> Rectangle {
    let roles = theme::island();
    let segment = Rectangle::new()
        .width(width)
        .height(TARGET)
        .radius(theme::panel_radius(TARGET / 2.0))
        .continuous()
        .align_child(Center, Center)
        .focus_border(ring, active)
        .semantics(|| {
            Semantics::new(Role::Button, "profile")
                .label(profile.label())
                .selected(active)
                .disabled(!available)
        })
        .child(
            Text::new(profile.label())
                .size(theme::text::LABEL_SMALL)
                .color(if active {
                    roles.on_primary
                } else {
                    roles.on_surface_variant
                })
                .weight(theme::text::SEMIBOLD),
        );

    // filled like a switch that is on
    if active {
        segment.fill(roles.primary)
    } else if available {
        segment
            .cursor(Cursor::Pointer)
            .on_click(super::on_left(move || {
                click(Act::Press(At::Profile(profile)));
            }))
    } else {
        segment.opacity(DISABLED)
    }
}

// targets inside the Focus detail drawer
fn focus_rows() -> Vec<Vec<(At, f32)>> {
    vec![
        vec![(At::FocusDnd, 0.5)],
        vec![(At::FocusDndHour, 0.5)],
        vec![(At::FocusCaffeine, 0.5)],
        vec![(At::FocusNightLight, 0.5)],
    ]
}

// expandable Focus detail drawer: master Focus switch in header + DND, 1-hour DND, Caffeine, Night Light
fn focus_drawer(dnd: Option<bool>, offset: f32, ring: Option<&At>) -> Column {
    let quiet_on = quiet::Quiet::read().on;
    let radio = if modules::on("focus") {
        if quiet_on { Radio::On } else { Radio::Off }
    } else {
        Radio::Missing
    };

    let dnd_item = self::dnd(dnd);
    let timed_until = timed::ends().and_then(timed::label);
    let caffeine_item =
        self::caffeine(modules::on("caffeine").then(|| caffeine::newest().is_some()));
    let night_item = self::night_light();
    let check_ink = theme::island().primary;

    let rows_list = list::ROOMY.list(4, offset, move |index| match index {
        0 => {
            let mut trailing: Vec<Box<dyn Widget>> = Vec::new();
            if dnd_item.on {
                trailing.push(Box::new(Icon::Check.on(list::ICON, check_ink)));
            }
            Box::new(list::row(
                Box::new(list::badge(Icon::Moon, dnd_item.on)),
                "Do Not Disturb",
                Some((dnd_item.status.as_str(), false)),
                trailing,
                ring == Some(&At::FocusDnd),
                dnd_item.press.as_ref().map(|_| At::FocusDnd),
            ))
        }
        1 => {
            let active = timed_until.is_some();
            let status = timed_until.as_ref().map_or_else(
                || String::from("Silence notifications for 1 hour"),
                |at| format!("Until {at}"),
            );
            let mut trailing: Vec<Box<dyn Widget>> = Vec::new();
            if active {
                trailing.push(Box::new(Icon::Check.on(list::ICON, check_ink)));
            }
            Box::new(list::row(
                Box::new(list::badge(Icon::Moon, active)),
                "Do Not Disturb for 1 hour",
                Some((status.as_str(), false)),
                trailing,
                ring == Some(&At::FocusDndHour),
                dnd.map(|_| At::FocusDndHour),
            ))
        }
        2 => {
            let mut trailing: Vec<Box<dyn Widget>> = Vec::new();
            if caffeine_item.on {
                trailing.push(Box::new(Icon::Check.on(list::ICON, check_ink)));
            }
            Box::new(list::row(
                Box::new(list::badge(Icon::Cup, caffeine_item.on)),
                "Caffeine",
                Some((caffeine_item.status.as_str(), false)),
                trailing,
                ring == Some(&At::FocusCaffeine),
                caffeine_item.press.as_ref().map(|_| At::FocusCaffeine),
            ))
        }
        _ => {
            let mut trailing: Vec<Box<dyn Widget>> = Vec::new();
            if night_item.on {
                trailing.push(Box::new(Icon::Check.on(list::ICON, check_ink)));
            }
            Box::new(list::row(
                Box::new(list::badge(Icon::Sunset, night_item.on)),
                "Night Light",
                Some((night_item.status.as_str(), false)),
                trailing,
                ring == Some(&At::FocusNightLight),
                night_item.press.as_ref().map(|_| At::FocusNightLight),
            ))
        }
    });

    Column::new(vec![
        Box::new(list::header("Focus", Some(radio), ring)) as Box<dyn Widget>,
        Box::new(rows_list),
    ])
    .width(WIDTH)
    .gap(list::GAP)
}

/*
 * a key while this island shows the Surface; false for one it does not use, which the window's own
 * keys then get, like Escape at the top level, which closes the island. The first key only shows
 * the ring where it is. A key it uses keeps a held island open for another hold
 */
pub fn key(monitor: &str, key: Key) -> bool {
    let (visit, held) = {
        let island = IslandService::read();

        if island.presentation(monitor) != Presentation::Expanded(Surface::Controls) {
            return false;
        }

        (island.visit(), island.held(monitor))
    };

    let focus = Focus::read().of(visit, held);
    let grid = targets(&focus);

    // read apart, as typing writes it
    let pin = matches!(*Prompt::read(), Prompt::Pin { .. });

    /*
     * a PIN is typed, not ringed, as a password is: Enter pairs, so a PIN typed under a ring that
     * shows on the row's first target is never answered by cancelling the pairing. Cancel is the
     * prompt's own pill, under the pointer
     */
    if focus.sub == Some(Subsurface::Bluetooth) && pin && typed_pin(key) {
        IslandService::write().attend(monitor, Instant::now());

        return true;
    }

    let focus = settled(focus, &grid);
    let Some((focus, act)) = focus.step(key, &grid) else {
        return false;
    };

    let focus = match act {
        Some(act) => self::act(focus, act, visit),
        None => focus,
    };

    set(focus);

    IslandService::write().attend(monitor, Instant::now());

    true
}

/*
 * a key the Pin prompt takes: a letter typed, the last erased, or Enter to pair with what it holds.
 * Whether it did, so one it does not take falls through to the ring
 */
fn typed_pin(key: Key) -> bool {
    match key {
        Key::Character(letter) => bluez::type_pin(Some(letter)),
        Key::Backspace => bluez::type_pin(None),
        Key::Enter => bluez::confirm(),
        _ => return false,
    }

    true
}

/*
 * opens the Surface on the Wi-Fi networks, as pressing the tile does, for a radio the machine has.
 * The same for Bluetooth. Nothing opens when Controls is withheld
 */
// whether Controls opened on the Wi-Fi list; not with no Wi-Fi device
pub fn open_wifi(monitor: &str) -> bool {
    Connectivity::read().wifi != Radio::Missing
        && open_into(monitor, Subsurface::Wifi, wireless::watch)
}

// whether Controls opened on the Bluetooth list; not with no adapter
pub fn open_bluetooth(monitor: &str) -> bool {
    Adapter::read().radio != Radio::Missing
        && open_into(monitor, Subsurface::Bluetooth, bluez::watch)
}

fn open_into(monitor: &str, sub: Subsurface, watch: fn(u64)) -> bool {
    let Some(visit) = opened(&mut IslandService::write(), monitor, Instant::now()) else {
        return false;
    };

    watch(visit);

    // read apart from the write in `set`
    let focus = Focus::read().of(visit, true).enter(sub);

    set(focus);

    true
}

// opens Controls on `monitor`, the visit it starts; none when it is withheld, which opens nowhere
fn opened(island: &mut IslandService, monitor: &str, now: Instant) -> Option<u64> {
    let before = island.visit();

    island.open(monitor, Surface::Controls, now);

    (island.visit() != before).then(|| island.visit())
}

// a target clicked: the ring hides, since the pointer is what moves now
fn click(act: Act) {
    let visit = hide();
    let focus = Focus::read().of(visit, false);

    set(self::act(focus, act, visit));
}

// hides the ring, giving the visit it hid in
fn hide() -> u64 {
    let visit = IslandService::read().visit();

    let focus = Focus::read().of(visit, false).hidden();

    set(focus);

    visit
}

/*
 * a listing sub-surface's rows scrolled by `pixels`, down further down, from where they show. The
 * ring hides, since the pointer is what moves now and the ring would hold the list on its row
 */
fn scroll(pixels: f32) {
    let visit = IslandService::read().visit();
    let focus = Focus::read().of(visit, false);
    let grid = targets(&focus);
    let mut focus = settled(focus, &grid);

    let most = list::ROOMY.most(grid.len().saturating_sub(1));

    focus = focus.hidden();
    focus.offset = (focus.offset + pixels).clamp(0.0, most);

    set(focus);
}

/*
 * `focus` scrolled to where its rows show, the ringed one whole, so a key or the wheel moves on
 * from what is seen. The rows are `grid`'s after the header
 */
fn settled(mut focus: Focus, grid: &[Vec<(At, f32)>]) -> Focus {
    if !focus.listing() {
        return focus;
    }

    let count = grid.len().saturating_sub(1);
    let ringed = focus.row(grid).and_then(|row| row.checked_sub(1));

    focus.offset = list::ROOMY.scrolled(focus.offset, count, ringed);
    focus
}

// what a key or click asks for done, giving where that leaves the focus
fn act(focus: Focus, act: Act, visit: u64) -> Focus {
    match act {
        Act::Press(at) => press(focus, at, visit),
        Act::Adjust(at, lines) => {
            let slider = match at {
                At::Speaker => Some(Slider::Speaker),
                At::Brightness => Some(Slider::Brightness),
                At::MicrophoneLevel => Some(Slider::Microphone),
                At::Stream(node) => Some(Slider::Stream(node)),
                _ => None,
            };

            if let Some(slider) = slider {
                slider.wheel(lines);
            }

            focus
        }
        Act::Join => join(focus),
    }
}

/*
 * what pressing `at` does, read now, so the keyboard does what a click on the same target would.
 * What is unavailable does nothing
 */
fn press(focus: Focus, at: At, visit: u64) -> Focus {
    let switched = match at {
        At::MuteMic => {
            if modules::on("privacy") && cluster::on() && can_mute(&Privacy::read()) {
                Audio::set_microphone_muted(true);
            }
            None
        }
        At::Stop => {
            if let Some(sessions) = sharing() {
                privacy::stop_sharing(&sessions);
            }

            None
        }
        At::WifiSwitch => self::wifi(&Connectivity::read()).press,
        At::BluetoothSwitch => self::bluetooth(&Adapter::read()).press,
        At::Caffeine => {
            caffeine(modules::on("caffeine").then(|| caffeine::newest().is_some())).press
        }
        At::Dnd => {
            let on = modules::on("notifications").then(|| IslandService::read().dnd());

            dnd(on).press
        }
        At::NightLight => night_light().press,
        At::ChargeLimit => charge_limit().and_then(|limit| limit.press),
        At::PowerProfile => power_profile().press,
        At::Media | At::Capture => {
            let surface = if at == At::Media {
                Surface::Media
            } else {
                Surface::Capture
            };
            let mut island = IslandService::write();
            if island.visit() == visit
                && let Some(monitor) = island.expanded_on().map(str::to_owned)
            {
                island.open(&monitor, surface, Instant::now());
            }
            None
        }
        At::FocusSwitch => modules::on("focus").then_some(Press::Focus),
        At::Focus => {
            if !modules::on("focus") {
                return focus;
            }

            return focus.enter(Subsurface::Focus);
        }
        At::FocusDnd => {
            let on = modules::on("notifications").then(|| IslandService::read().dnd());

            dnd(on).press
        }
        At::FocusDndHour => {
            if modules::on("notifications") {
                let _ = timed::request(
                    timed::Request::On(timed::Span::For(Duration::from_secs(3600))),
                    Instant::now(),
                );
            }

            None
        }
        At::FocusCaffeine => {
            caffeine(modules::on("caffeine").then(|| caffeine::newest().is_some())).press
        }
        At::FocusNightLight => night_light().press,
        At::Edit => return focus.arrange(config::get().tiles.clone()),
        At::Pick(_)
        | At::Swap
        | At::Pair
        | At::Compact
        | At::Suggest
        | At::Earlier
        | At::Later
        | At::Resize(_)
        | At::Remove
        | At::Add(_)
        | At::Layout(_)
        | At::Restore
        | At::Done => return arrange::press(focus, at),
        At::Wifi => {
            if Connectivity::read().wifi == Radio::Missing {
                return focus;
            }

            wireless::watch(visit);

            return focus.enter(Subsurface::Wifi);
        }
        At::Bluetooth => {
            if Adapter::read().radio == Radio::Missing {
                return focus;
            }

            bluez::watch(visit);

            return focus.enter(Subsurface::Bluetooth);
        }
        At::Speaker => {
            if modules::on("audio") {
                Audio::toggle_mute();
            }

            None
        }
        At::Audio => {
            if !modules::on("audio") {
                return focus;
            }

            return focus.enter(Subsurface::Audio(audio::PLAYBACK));
        }
        At::AppsOnly | At::Tab(_) => return audio::press(focus, at, &Mixer::default()),
        At::Route(_) | At::Destination(_, _) => return audio::press(focus, at, &mixer()),
        At::MicrophoneLevel => {
            if modules::on("audio") {
                Audio::toggle_microphone_mute();
            }

            None
        }
        At::Output(node) => {
            default(&mixer().outputs, node, Direction::Output);
            None
        }
        At::Input(node) => {
            default(&mixer().inputs, node, Direction::Input);
            None
        }
        At::Stream(node) => {
            if let Some(stream) = mixer().streams.iter().find(|stream| stream.node == node) {
                sound::ask_muted(node, !stream.level.muted);
            }

            None
        }

        At::Brightness => None,
        At::Profile(profile) => {
            let profiles = Profiles::read().clone();

            if profiles.active != Some(profile) && profiles.available.contains(&profile) {
                power::set(profile);
            }

            None
        }
        At::Back => return focus.out(),
        At::Radio if focus.sub == Some(Subsurface::Bluetooth) => {
            self::bluetooth(&Adapter::read()).press
        }
        At::Radio if focus.sub == Some(Subsurface::Focus) => {
            modules::on("focus").then_some(Press::Focus)
        }
        At::Radio => {
            let radio = Connectivity::read().wifi;

            (radio != Radio::Missing).then_some(Press::Wifi(radio != Radio::On))
        }
        At::Network(ssid) => return network(focus, &ssid),
        At::Device(path) => {
            device(&path);
            None
        }
        At::Forget(path) => {
            forget(&path);
            None
        }
        At::Confirm => {
            bluez::confirm();
            None
        }
        At::Cancel => {
            bluez::cancel();
            None
        }
    };

    if let Some(press) = switched {
        run(press);
    }

    focus
}

/*
 * a network pressed: the joined one is left, a secured one not yet joined, or whose password was
 * wrong, asks for its password first, and any other is joined. One joining or that this cannot
 * join does nothing
 */
fn network(focus: Focus, ssid: &str) -> Focus {
    let networks = Networks::read().clone();
    let join = Join::read().clone();

    let Some(network) = networks.list.iter().find(|network| network.ssid == ssid) else {
        return focus;
    };

    match wifi::action(network, &join) {
        Some(wifi::Action::Disconnect) => wireless::disconnect(&networks),
        Some(wifi::Action::Password) => return focus.into_password(ssid),
        Some(wifi::Action::Connect) => wireless::join(&networks, network, None),
        None => {}
    }

    focus
}

// a device of `devices` made the default of `direction`, unless it is already or is gone
fn default(devices: &[sound::Device], node: sound::Node, direction: Direction) {
    if let Some(device) = devices
        .iter()
        .find(|device| device.node == node && !device.default)
    {
        sound::ask_default(device, direction);
    }
}

/*
 * a device pressed: a connected one is disconnected, a paired one connected, and one nearby paired,
 * then connected. One gone does nothing, as does any while something is being done to a device
 */
fn device(path: &str) {
    let Some(device) = Adapter::read()
        .devices
        .iter()
        .find(|device| device.path == path)
        .cloned()
    else {
        return;
    };

    if device.connected {
        bluez::disconnect(path);
    } else if device.paired {
        bluez::connect(path);
    } else {
        bluez::pair(path);
    }
}

// a paired device forgotten, unless something is being done to a device
fn forget(path: &str) {
    let adapter = Adapter::read().clone();

    if adapter
        .devices
        .iter()
        .any(|device| device.path == path && device.paired)
    {
        bluez::forget(&adapter.path, path);
    }
}

// joins with the password typed, back to the networks, where the join says how it goes
fn join(focus: Focus) -> Focus {
    let Some(Subsurface::Password { ssid, secret }) = &focus.sub else {
        return focus;
    };

    let networks = Networks::read().clone();

    if let Some(network) = networks.list.iter().find(|network| network.ssid == *ssid) {
        wireless::join(&networks, network, Some(secret.clone()));
    }

    focus.out()
}

// out of a sub-surface, its daemon stops being read for it
fn set(focus: Focus) {
    if !matches!(
        focus.sub,
        Some(Subsurface::Wifi | Subsurface::Password { .. })
    ) {
        wireless::unwatch();
    }

    if focus.sub != Some(Subsurface::Bluetooth) {
        bluez::unwatch();
    }

    store(focus);
}

// clears any Wi-Fi password draft once Controls closes or the session locks
pub fn follow() {
    let close_password =
        IslandService::read().surface() != Some(Surface::Controls) || crate::lock::holds();
    if !close_password {
        return;
    }

    let mut focus = Focus::write();
    if matches!(focus.sub, Some(Subsurface::Password { .. })) {
        *focus = Focus::default();
        drop(focus);
        wireless::unwatch();
    } else {
        focus.quiet();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::island::presentation::Input;

    #[test]
    fn microphone_shortcut_keeps_stop_and_edit_reachable() {
        let focus = Focus::default();
        let header = |mute| {
            focus
                .grid_with_capture(vec![], true, mute)
                .remove(0)
                .into_iter()
                .map(|(at, _)| at)
                .collect::<Vec<_>>()
        };
        assert_eq!(header(true), [At::MuteMic, At::Stop, At::Edit]);
        assert_eq!(header(false), [At::Stop, At::Edit]);
    }

    #[test]
    fn paper_focus_follows_the_drawn_switch_fill_in_both_directions() {
        use crate::look::Tone;
        for tone in [Tone::Light, Tone::Dark] {
            let p = theme::Palette::notebook(tone);
            assert!(!paper_ring(p.inset, p));
            assert!(paper_ring(p.cobalt, p));
            assert!(!paper_ring(theme::faded(p.cobalt, 0.1), p));
            for step in 0..=10 {
                let fill = switch_fill(p.inset, p.cobalt, step as f32 / 10.0);
                let (ring, other) = if paper_ring(fill, p) {
                    (p.paper, p.cobalt)
                } else {
                    (p.cobalt, p.paper)
                };
                assert!(theme::contrast(fill, ring) >= theme::contrast(fill, other));
            }
        }
    }

    #[test]
    fn switch_fill_preserves_translucent_endpoints() {
        for roles in [theme::ISLAND_DARK, theme::ISLAND_LIGHT] {
            for off in [roles.surface_container, roles.surface_container_high] {
                let on = roles.primary;
                assert_eq!(switch_fill(off, on, 0.0), off);
                assert_eq!(switch_fill(off, on, 1.0), on);
                let middle = switch_fill(off, on, 0.5);
                assert!(off.alpha() < middle.alpha() && middle.alpha() < on.alpha());
            }
        }
    }

    #[test]
    fn vertical_spacing_preserves_room_for_targets() {
        for (spacing, expected) in [(80, 6.4), (100, 8.0), (120, 9.6)] {
            let mut config = config::Config::default();
            config.appearance.spacing = spacing;
            let _output = theme::Output::for_test(config);
            let (gap, inset) = vertical_spacing();
            assert_eq!(gap, expected);
            assert!((2.0 * inset + 4.0 * gap - (2.0 * INSET + 4.0 * GAP)).abs() < 0.001);
        }
    }

    #[test]
    fn level_widths_align_volume_and_span_brightness_to_right_edge() {
        let (vol_row, vol_slider) = level_widths(true);
        let (bri_row, bri_slider) = level_widths(false);

        assert_eq!(vol_row + VALUE_GAP + MIXER, WIDTH);
        assert_eq!(bri_row, WIDTH);
        assert_eq!(TARGET + ICON_GAP + vol_slider + VALUE_GAP + NUMBER, vol_row);
        assert_eq!(TARGET + ICON_GAP + bri_slider + VALUE_GAP + NUMBER, bri_row);
        assert!(bri_slider > vol_slider);
        assert!(vol_slider >= 10.0 * TARGET);
        for width in [vol_slider, bri_slider] {
            for (fraction, expected) in [(0.0, 0), (0.5, 50), (1.0, 100)] {
                assert_eq!(
                    crate::surfaces::slider::drag_percent(width * fraction, width),
                    expected
                );
            }
        }
    }

    #[test]
    fn mixer_filter_resets_scroll_and_keeps_keyboard_access_when_empty() {
        let mut focus = Focus::default()
            .of(1, true)
            .enter(Subsurface::Audio(audio::PLAYBACK));
        focus.offset = 120.0;
        let filtered = press(focus, At::AppsOnly, 1);
        assert_eq!(filtered.offset, 0.0);
        assert_eq!(
            filtered.sub,
            Some(Subsurface::Audio(audio::View {
                playback_apps: true,
                ..audio::PLAYBACK
            }))
        );
        let grid = filtered.grid(vec![], false);
        let (focus, _) = filtered.step(Key::Home, &grid).unwrap();
        let (focus, _) = focus.step(Key::Tab, &grid).unwrap();
        assert_eq!(focus.ring(&grid), Some(At::Tab(Direction::Output)));
        let (focus, _) = focus.step(Key::Tab, &grid).unwrap();
        assert_eq!(focus.ring(&grid), Some(At::Tab(Direction::Input)));
        let (focus, _) = focus.step(Key::Tab, &grid).unwrap();
        assert_eq!(focus.ring(&grid), Some(At::AppsOnly));
        let (focus, action) = focus.step(Key::Enter, &grid).unwrap();
        assert_eq!(action, Some(Act::Press(At::AppsOnly)));
        assert_eq!(
            press(focus, At::AppsOnly, 1).sub,
            Some(Subsurface::Audio(audio::PLAYBACK))
        );
    }

    #[test]
    fn password_subsurface_clears_when_controls_closes_or_lock_holds() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "surfaces::controls::tests::password_subsurface_clears_child",
                "--nocapture",
            ])
            .env("KANADE_TEST_CONTROLS_PASSWORD", "1")
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn password_subsurface_clears_child() {
        if std::env::var_os("KANADE_TEST_CONTROLS_PASSWORD").is_none() {
            return;
        }

        let now = Instant::now();
        {
            let mut island = IslandService::write();
            island.set_niri(Some(String::from("eDP-1")), false, now);
            island.open("eDP-1", Surface::Controls, now);
        }

        let visit = IslandService::read().visit();
        let mut focus = Focus::read().of(visit, true).into_password("corp-wifi");
        if let Some(Subsurface::Password { secret, .. }) = &mut focus.sub {
            secret.push('s');
            secret.push('3');
        }
        *Focus::write() = focus;

        follow();
        assert!(matches!(
            Focus::read().sub,
            Some(Subsurface::Password { .. })
        ));

        // Closing Controls clears the Wi-Fi password subsurface immediately.
        IslandService::write().input("eDP-1", Input::Collapse, now);
        follow();
        assert_eq!(Focus::read().sub, None);

        // Locking the session clears the Wi-Fi password even while Controls is open.
        IslandService::write().open("eDP-1", Surface::Controls, now);
        let visit = IslandService::read().visit();
        let mut focus = Focus::read().of(visit, true).into_password("corp-wifi");
        if let Some(Subsurface::Password { secret, .. }) = &mut focus.sub {
            secret.push('p');
            secret.push('w');
        }
        *Focus::write() = focus;

        crate::lock::pending_fixture();
        assert!(crate::lock::holds());
        follow();
        assert_eq!(Focus::read().sub, None);
    }
}
