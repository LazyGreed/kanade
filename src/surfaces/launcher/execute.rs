//! Action execution, surface handoff, clipboard/command/browser/quicklink dispatch, and pinning.

use std::thread;
use std::time::Instant;

use kanade_runtime::service::Service;

use crate::island::presentation::{Input, Surface};
use crate::island::service::IslandService;
use crate::sources::niri::{self, Acted};
use crate::sources::{self, clipboard, live};
use crate::{settings, view};

use super::super::visit::Visited;
use super::super::{capture, controls, store};
use super::actions::Act;
use super::browser;
use super::choose;
use super::commands;
use super::destinations::Destination;
use super::input::showing;
use super::provider::Action;
use super::quicklinks;
use super::state::{Pressing, Search};
use super::web;
use super::windows;

// what a row of the actions asked for
pub(super) fn acted(monitor: &str, visit: u64, act: Act, query: &str) {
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
pub(super) fn press(monitor: &str, visit: u64, action: Action, query: &str) {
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
        Action::Chain(chain) => {
            let chain = chain.clone();
            thread::Builder::new()
                .name("launcher-chain".into())
                .spawn(move || done(chain.run()))
                .map(drop)
                .map_err(|error| commands::not_run(&error.to_string()))
        }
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
pub(super) fn open(monitor: &str, destination: &Destination) -> Result<(), &'static str> {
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
pub(super) fn copy(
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
