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

use kanade_runtime::service::{self, Service};

use crate::config;
use crate::island::presentation::Surface;
use crate::island::service::IslandService;
use crate::modules;
use crate::sources::apps::Apps;
use crate::sources::bluetooth::Adapter;
use crate::sources::network::Connectivity;
use crate::sources::system::Radio;
use crate::sources::{self, clipboard, recording};
use crate::view as shell_view;

use super::visit::Visited;

mod actions;
mod apps;
mod browser;
mod calculator;
pub mod choose;
mod commands;
mod destinations;
pub mod detached;
mod execute;
mod input;
mod intent;
mod layout;
mod local;
mod provider;
pub mod quicklinks;
mod rank;
pub mod ready;
mod state;
mod units;
mod view;
pub mod web;
pub mod windows;

#[cfg(test)]
mod tests;

pub use input::key;
pub use state::Search;
pub use view::surface;

use choose::Choosing;
use commands::{Commands, Rec};
use destinations::Destinations;
use input::typed;
use layout::{Layout, Section, asks};
use rank::{forget, found_with_layout};

// the memo is dropped on a config or appearance change, from outside this module
pub(super) fn clear_cache() {
    rank::clear_cache();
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
    intent::model::start();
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
        shell_view::collapse(&monitor);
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
pub(super) fn destinations() -> Destinations {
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
pub(super) fn commands(offered: bool, recording: Rec) -> Commands {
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
