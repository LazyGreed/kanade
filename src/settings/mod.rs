//! The Settings window: a normal window over the schema
//! registry, its pages by task (`layout`), each setting drawn by its Kind. A change
//! writes the settings file (`file`), the top layer, which the reload watch then applies like any
//! other edit: a live-safe key at once, one that takes a restart as pending. It never writes the
//! Kanade config directory, so the user's own files and a Nix-managed config stay as they are; niri's
//! `config.kdl` is the one user file Kanade edits, on request only (`niri_config`).
//!
//! The window reads only the `Settings` Service, a snapshot of the files taken when it opens,
//! after each write and after each reload, so a view never reads a file while drawing. The niri
//! page is the exception that proves it: niri's config is read and changed by a worker thread
//! (`niri`), whose results land in the same Service.

pub(crate) mod file;
pub(crate) mod fonts;
pub(crate) mod health;
pub(crate) mod layout;
pub(crate) mod login;
pub(crate) mod niri;
pub(crate) mod outputs;
pub(crate) mod place;
pub(crate) mod ring;
pub(crate) mod rules;
pub(crate) mod theme_pack;
pub(crate) mod umbriel;
mod view;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::sync::OnceLock;

use kanade_runtime::TextInput;
use kanade_runtime::service::Service;
use toml::Value;

use crate::config::{self, Config, Kind, Setting};
use crate::doctor::Check;
use crate::icon::Icon;
use crate::modules;
use crate::reload;
use crate::sddm::Status;

// the window's name, which tells it apart from any other the runtime opens
const WINDOW: &str = "settings";

// what the window shows, read from the files
#[derive(Default)]
pub struct Settings {
    // the page that shows
    page: &'static str,
    page_visit: u64,

    // what the search field holds; any shows what matches it in place of the page
    query: String,

    // whether each setting shows its key in the config, as a file sets it
    inspect: bool,

    // each change written since the window opened, which Undo writes back if the file still holds it
    history: Vec<Vec<file::Replaced>>,

    theme_pack: Option<theme_pack::Draft>,
    theme_error: Option<String>,

    // Font and health workers may outlive the window that started them.
    visit_generation: u64,
    visit_active: bool,

    // installed font families, listed off the draw thread
    fonts: Vec<String>,
    fonts_loaded: bool,
    fonts_loading: bool,
    fonts_error: Option<String>,
    font_page: Option<usize>,

    // the Health page's checks, run off the draw thread when it shows (`health`)
    health: Vec<Check>,
    health_loaded: bool,
    health_loading: bool,

    // the Login screen page's status, read off the draw thread when it shows (`login`)
    login: Option<Result<Status, String>>,
    login_loading: bool,

    // the Weather place finder: what it is doing and found (`place`)
    place: place::Finder,

    // what the Modules page's filter holds
    module_query: String,

    // niri's config.kdl as the niri page shows it, read and changed off the draw thread (`niri`)
    niri: niri::State,

    // Umbriel's config.toml as the umbriel page shows it, read and changed off the draw thread (`umbriel`)
    umbriel: umbriel::State,

    // the niri page's monitors, tried live in niri and then kept or reverted (`outputs`)
    outputs: outputs::State,

    // Source and drop position while dragging an Island activity.
    activity_drag: Option<(usize, usize)>,
    placement_drag: Option<view::placement::Drag>,

    // the config the files give now, the settings file included, which a reload applies
    read: Config,

    // the same without the settings file: what a key there overrides
    below: Config,

    // the settings file as it stands
    file: toml::Table,

    // user configuration files (*.toml in config directory) merged
    config: toml::Table,

    // why the settings file cannot be read whole, which also refuses every write
    unreadable: Option<String>,

    // why the last change was not written, as the footer says it
    refused: Option<String>,

    // the last reload's problems, so a change that did not apply says why
    error: Option<String>,

    // the keys whose value in the files waits for a restart
    pending: Vec<String>,

    // what in the files does not apply, which a change must fix before it is written
    skipped: Vec<String>,

    // interactive elements currently hovered, by identifier
    hovered: HashSet<String>,

    // the notification rule whose sound the Notifications page edits
    pub(crate) rule: Option<usize>,
}

impl Service for Settings {
    fn new() -> Self {
        Settings {
            page: layout::PAGES[0].name,
            ..Settings::default()
        }
    }

    fn listen() {}
}

impl Settings {
    pub(crate) fn is_hovered(&self, id: &str) -> bool {
        self.hovered.contains(id)
    }

    // whether the search shows its results in place of a page
    pub(crate) fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    // whether the settings file sets the key at `path`
    fn set_here(&self, path: &[String]) -> bool {
        file::at(&self.file, path).is_some()
    }

    fn set_in_config(&self, path: &[String]) -> bool {
        file::at(&self.config, path).is_some()
    }

    pub(crate) fn origin(&self, key: &str) -> Origin {
        let path = path(key, None);
        if self.set_here(&path) {
            Origin::SettingsOverride
        } else if self.set_in_config(&path) {
            Origin::ConfigFile
        } else {
            Origin::Default
        }
    }

    pub(crate) fn pending(&self, key: &str) -> bool {
        self.pending.iter().any(|pending| pending == key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    SettingsOverride,
    ConfigFile,
    Default,
}

// what of the files the window shows, read off the draw thread's Service lock
struct Snapshot {
    read: Config,
    below: Config,
    file: toml::Table,
    config: toml::Table,
    unreadable: Option<String>,
    error: Option<String>,
    pending: Vec<String>,
    skipped: Vec<String>,
}

impl Snapshot {
    fn take() -> Self {
        let (read, skipped) = config::layers(true);
        let (below, _) = config::layers(false);

        let (file, unreadable) =
            match config::settings_file().map(|path| match fs::read_to_string(&path) {
                Ok(text) => config::settings_table(&text)
                    .map_err(|problem| format!("{}:{problem}", path.display())),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(toml::Table::new()),
                Err(error) => Err(format!("{} unreadable: {error}", path.display())),
            }) {
                Some(Ok(file)) => (file, None),
                Some(Err(problem)) => (toml::Table::new(), Some(problem)),
                None => (toml::Table::new(), None),
            };

        Snapshot {
            pending: config::pending(&config::get(), &read),
            read,
            below,
            file,
            config: config::user_config_table(),
            unreadable,
            error: reload::error(),
            skipped,
        }
    }
}

// the files read again into the Service, keeping the page and why the last change was refused
pub fn refresh() {
    let snapshot = Snapshot::take();
    let mut settings = Settings::write();

    settings.read = snapshot.read;
    settings.below = snapshot.below;
    settings.file = snapshot.file;
    settings.config = snapshot.config;
    settings.unreadable = snapshot.unreadable;
    settings.error = snapshot.error;
    settings.pending = snapshot.pending;
    settings.skipped = snapshot.skipped;
}

pub use health::spawn_notice;

// a trial of the monitors a Kanade that died left, put back at start; one running is put back at exit
pub use outputs::{recover_at_start as recover_outputs, revert_on_exit as revert_outputs};

// restarts Kanade cleanly when pending changes require a restart
pub fn restart() {
    std::thread::spawn(|| {
        crate::sources::clipboard::pins::flush();
        crate::settings::revert_outputs();

        let is_systemd = std::process::Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", "kanade.service"])
            .status()
            .is_ok_and(|status| status.success());

        if is_systemd {
            let _ = std::process::Command::new("systemctl")
                .args(["--user", "--no-block", "restart", "kanade.service"])
                .spawn();
        } else if crate::recovery::status().is_some() {
            std::process::exit(0);
        } else {
            if let Ok(exe) = std::env::current_exe() {
                use std::os::unix::process::CommandExt;
                let _ = std::process::Command::new(exe)
                    .args(std::env::args_os().skip(1))
                    .exec();
            }
            std::process::exit(0);
        }
    });
}

// the pages, as `kanade settings open` names them
pub fn pages() -> impl Iterator<Item = &'static str> {
    layout::PAGES.iter().map(|page| page.name)
}

// the page of this name, or the one showing a Module's settings, as pages were named before
pub fn page(name: &str) -> Option<&'static str> {
    if name == "doctor" {
        return Some(health::PAGE);
    }
    if matches!(name, "compositor" | "keyboard" | "shortcuts") {
        return Some(layout::route_page(
            "compositor",
            crate::sources::compositor::active(),
        ));
    }
    if matches!(name, "displays" | "outputs") {
        return Some(layout::route_page(
            "displays",
            crate::sources::compositor::active(),
        ));
    }
    pages()
        .find(|&page| page == name)
        .map(|page| layout::route_page(page, crate::sources::compositor::active()))
        .or_else(|| {
            let module = modules::ALL.iter().find(|module| module.name == name)?;

            layout::page_of(module.settings.first()?.key).map(|page| page.name)
        })
        .or_else(|| {
            if modules::ALL.iter().any(|m| m.name == name) {
                Some(layout::MODULES)
            } else {
                None
            }
        })
}

// a page, as the Launcher lists it
pub struct Listed {
    pub name: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub icon: Icon,
}

pub fn listed() -> impl Iterator<Item = Listed> {
    layout::visible_pages(crate::sources::compositor::active())
        .into_iter()
        .map(|page| Listed {
            name: page.name,
            title: page.title,
            summary: page.summary,
            icon: page.icon,
        })
}

// a setting and the page showing it
pub struct Placed {
    pub setting: &'static Setting,
    pub page: &'static str,
    pub title: &'static str,
    pub icon: Icon,
}

// every setting a page shows, in the Modules' order
pub fn placed() -> &'static [Placed] {
    static PLACED: OnceLock<Vec<Placed>> = OnceLock::new();

    PLACED.get_or_init(|| {
        modules::ALL
            .iter()
            .flat_map(|module| module.settings)
            .filter(|setting| {
                !layout::EXTERNAL_KEYS.contains(&setting.key)
                    && !layout::LEGACY_KEYS.contains(&setting.key)
            })
            .filter_map(|setting| {
                let page = layout::page_of(setting.key)?;

                Some(Placed {
                    setting,
                    page: page.name,
                    title: page.title,
                    icon: page.icon,
                })
            })
            .collect()
    })
}

/*
 * opens the window on a page, or the one it last showed; one already open only turns to the page.
 * On the draw thread, which the text inputs live on
 */
pub fn open(page: Option<&'static str>) {
    refresh();
    load_fonts();

    {
        let mut settings = Settings::write();
        // A pending trim runs before the event loop creates the requested window.
        settings.visit_active = true;
        settings.refused = None;
        settings.page_visit = settings.page_visit.wrapping_add(1);
        settings.page = layout::route_page(
            page.unwrap_or(settings.page),
            crate::sources::compositor::active(),
        );
        if page.is_some() {
            settings.query.clear();
        }
    }

    // a window already open keeps its Undo, and its search unless it turns to a page
    if !kanade_runtime::window_open(WINDOW) {
        Settings::write().history.clear();
        Settings::write().query.clear();
        Settings::write().module_query.clear();
        Settings::write().hovered.clear();
        Settings::write().niri.reopen();
        Settings::write().umbriel.reopen();
        Settings::write().outputs.reopen();
        TextInput::set_text(SEARCH, "");
        TextInput::set_text(MODULE_FILTER, "");
        ring::reset();
    } else if page.is_some() {
        TextInput::set_text(SEARCH, "");
    }

    reset_inputs(None);
    let page = Settings::read().page;
    if page == health::PAGE {
        health::load();
    } else if page == login::PAGE {
        login::load();
    }

    // read again for the rows a search finds as well as the page
    niri::load();
    umbriel::load();
    // Global search also matches connector names and monitor models.
    outputs::refresh();
    kanade_runtime::open_window(WINDOW, || track_visit(view::window()));
}

// The runtime retains the initial handler until teardown, even before configure.
// Later frames need no guard. Focus loss itself does nothing.
fn track_visit(window: kanade_runtime::Window) -> kanade_runtime::Window {
    if kanade_runtime::window_open(WINDOW) {
        return window;
    }

    struct Visit;

    impl Drop for Visit {
        fn drop(&mut self) {
            let mut settings = Settings::write();
            settings.quiet();
            settings.visit_active = false;
            settings.release_fonts_and_health();
        }
    }

    let visit = Visit;
    window.on_lost(move || {
        let _ = &visit;
    })
}

pub fn close() {
    kanade_runtime::close_window(WINDOW);
}

pub(crate) fn release_closed() {
    if kanade_runtime::window_open(WINDOW) || Settings::read().visit_active {
        return;
    }

    view::release_previews();
    view::release_drawings();
    niri::clear_inputs_cache();
    umbriel::clear_inputs_cache();
    outputs::State::clear_inputs_cache();

    let mut settings = Settings::write();
    settings.quiet();
    settings.query = String::new();
    settings.history = Vec::new();
    settings.activity_drag = None;
    settings.placement_drag = None;
    settings.theme_pack = None;
    settings.theme_error = None;
    TextInput::set_text(theme_pack::PATH, "");
    settings.login = None;
    settings.login_loading = false;
    settings.place.busy = None;
    settings.place.results = Vec::new();
    settings.place.said = None;
    settings.module_query = String::new();
    settings.niri = Default::default();
    settings.umbriel = Default::default();
    if settings.outputs.trial.is_none() {
        settings.outputs = Default::default();
    }
    settings.read = Config::default();
    settings.below = Config::default();
    settings.file = toml::Table::new();
    settings.config = toml::Table::new();
    settings.unreadable = None;
    settings.refused = None;
    settings.error = None;
    settings.pending = Vec::new();
    settings.skipped = Vec::new();
    settings.hovered = HashSet::new();
}

/*
 * writes the key at `path`, none removing it, and shows the files as they then are; the reload
 * watch applies the write. From a press, on the draw thread
 */
pub(crate) fn change(path: Vec<String>, value: Option<Value>) {
    change_all(vec![(path, value)]);
}

// writes every key in one write or none, as one change Undo takes back whole
pub(crate) fn change_all(changes: Vec<file::Entry>) {
    save(changes, &[]);
}

fn reset_override(path: Vec<String>, displayed: Value) {
    save(vec![(path.clone(), None)], &[(path, Some(displayed))]);
}

fn save(changes: Vec<file::Entry>, expected: &[file::Entry]) {
    match file::set_all(changes, expected) {
        Ok(mut replaced) => {
            replaced.retain(|each| each.was != each.now);
            refresh();
            Settings::write().refused = None;
            if !replaced.is_empty() {
                sync_changed(&replaced);
                Settings::write().history.push(replaced);
            }
        }
        Err(refusal) => {
            refresh();
            Settings::write().refused = Some(format!("Not saved: {}", refusal.why));
        }
    }
}

fn inverse(last: &[file::Replaced]) -> (Vec<file::Entry>, Vec<file::Entry>) {
    last.iter()
        .rev()
        .filter(|each| each.was != each.now)
        .map(|each| {
            (
                (each.path.clone(), each.was.clone()),
                (each.path.clone(), each.now.clone()),
            )
        })
        .unzip()
}

pub(crate) fn undo() {
    // A place lookup can append another change while the file is being written.
    let (index, last) = {
        let mut settings = Settings::write();
        let Some(last) = settings.history.pop() else {
            return;
        };
        (settings.history.len(), last)
    };
    let (back, expected) = inverse(&last);
    let result = file::set_all(back, &expected);
    refresh();
    match result {
        Ok(replaced) => {
            Settings::write().refused = None;
            sync_changed(&replaced);
            if replaced
                .iter()
                .any(|each| each.path.first().is_some_and(|key| key == "sddm"))
            {
                login::load();
            }
        }
        Err(refusal) => {
            let mut settings = Settings::write();
            settings.refused = Some(format!("Not undone: {}", refusal.why));
            if !refusal.stale {
                settings.history.insert(index, last);
            }
        }
    }
}

fn sync_changed(changes: &[file::Replaced]) {
    let paths: Vec<_> = changes.iter().map(|each| each.path.clone()).collect();
    if paths
        .iter()
        .any(|p| p.first().is_some_and(|key| key == "weather"))
    {
        Settings::write().place.said = None;
    }
    if paths
        .iter()
        .any(|p| matches!(p.as_slice(), [group, key] if group == "notifications" && key == "rules"))
    {
        Settings::write().rule = None;
    }
    reset_inputs(Some(&paths));
}

// writes the key at `path` to the settings file, as a change in the window does, for `kanade module`
pub fn set(path: &[&str], value: Option<Value>) -> Result<(), String> {
    // a command runs as the user: only a file the user writes holds one, whoever asks here
    if let Ok(setting) = config::setting(&path.join("."))
        && matches!(setting.kind, Kind::Argv(_))
    {
        return Err(format!(
            "{} runs a command, so it is not set here",
            setting.key
        ));
    }

    let path: Vec<String> = path.iter().map(|&key| key.to_owned()).collect();

    file::set(&path, value)
}

pub fn set_pinned(id: &str, pinned: bool) -> Result<(), String> {
    file::set_pinned(id, pinned)
}

// the pinned apps in the order the Dock was dragged into, one write of `dock.pinned`
pub fn set_pinned_order(ids: Vec<String>) -> Result<(), String> {
    file::set_pinned_order(ids)
}

// turns to a page, leaving any search
pub(crate) fn turn_to(page: &'static str) {
    close_font_picker();
    let page = layout::route_page(page, crate::sources::compositor::active());
    {
        let mut settings = Settings::write();
        settings.page_visit = settings.page_visit.wrapping_add(1);
        settings.page = page;
        settings.query.clear();
        settings.hovered.clear();
    }

    TextInput::set_text(SEARCH, "");
    // every time the page opens: the checks run again, so a failure mended since is gone. The
    // guard against two workers at once is `health::load`'s own
    if page == health::PAGE {
        health::load();
    }
    if page == login::PAGE {
        login::load();
    }
    if page == "displays" {
        outputs::refresh();
    }
    if page == niri::PAGE {
        niri::load();
        outputs::refresh();
    }
    if page == umbriel::PAGE {
        outputs::refresh();
        umbriel::load();
    }
}

pub fn turn_to_setting(page: &'static str, stop_id: &str) {
    if page == "modules" && stop_id.starts_with("switch modules.") {
        module_filter(String::new());
        TextInput::set_text(MODULE_FILTER, "");
    }
    turn_to(page);
    ring::focus_stop(if stop_id.is_empty() { "pages" } else { stop_id });
}

pub(crate) fn search(query: String) {
    close_font_picker();
    ring::set_at("search");
    Settings::write().query = query;
}

pub(crate) fn module_filter(query: String) {
    Settings::write().module_query = query;
}

fn close_font_picker() {
    if Settings::read().font_page.is_some() {
        Settings::write().font_page = None;
        TextInput::blur_if_focused(FONT_SEARCH);
        if ring::is_at(FONT_SEARCH) {
            ring::set_at("font");
        }
    }
    TextInput::set_text(FONT_SEARCH, "");
}

fn cancel_font_picker() {
    close_font_picker();
    ring::focus_stop("font");
}

impl Settings {
    fn release_fonts_and_health(&mut self) {
        self.visit_generation = self.visit_generation.wrapping_add(1);
        self.fonts = Vec::new();
        self.fonts_loaded = false;
        self.fonts_loading = false;
        self.fonts_error = None;
        self.font_page = None;
        self.health = Vec::new();
        self.health_loaded = false;
        self.health_loading = false;
    }

    fn start_fonts(&mut self) -> Option<u64> {
        if self.fonts_loading || (self.fonts_loaded && self.fonts_error.is_none()) {
            return None;
        }
        self.fonts_loading = true;
        self.fonts_error = None;
        Some(self.visit_generation)
    }

    fn finish_fonts(&mut self, generation: u64, listed: Result<Vec<String>, String>) -> bool {
        if generation != self.visit_generation {
            return false;
        }
        self.fonts_loading = false;
        self.fonts_loaded = true;
        match listed {
            Ok(families) => self.fonts = families,
            Err(error) => self.fonts_error = Some(error),
        }
        true
    }
}

fn load_fonts() {
    let Some(generation) = Settings::write().start_fonts() else {
        return;
    };
    let finish = move |listed| {
        let mut settings = Settings::write();
        if !settings.finish_fonts(generation, listed) {
            settings.quiet();
        }
    };
    let worker = std::thread::Builder::new()
        .name(String::from("kanade-font-list"))
        .spawn(move || finish(fonts::installed()));

    if let Err(error) = worker {
        finish(Err(format!("Could not list fonts: {error}")));
    }
}

pub(crate) fn hover(id: impl Into<String>, inside: bool) {
    let id = id.into();
    let mut settings = Settings::write();
    if inside {
        if !settings.hovered.insert(id) {
            settings.quiet();
        }
    } else if !settings.hovered.remove(&id) {
        settings.quiet();
    }
}

pub(crate) fn inspect() {
    let mut settings = Settings::write();
    settings.inspect = !settings.inspect;
}

// the key as the path of tables to it, with an entry of a table kind after it
pub(crate) fn path(key: &str, entry: Option<&str>) -> Vec<String> {
    key.split('.').chain(entry).map(str::to_owned).collect()
}

/*
 * Reset only inputs for keys changed by a write, preserving other half-typed values. `None` resets
 * all inputs on opening; `Some` names replaced keys, and an unchanged write resets none.
 */
fn reset_inputs(changed: Option<&[Vec<String>]>) {
    let read = {
        let settings = Settings::read();
        settings.read.clone()
    };
    let touched = |key: &str| match changed {
        None => true,
        Some(paths) => paths
            .iter()
            .any(|path| path.iter().map(String::as_str).eq(key.split('.'))),
    };

    for setting in modules::ALL.iter().flat_map(|module| module.settings) {
        if !touched(setting.key) {
            continue;
        }

        let number = |value: u64| {
            STEPPER_VALUES.with_borrow_mut(|values| values.insert(input(setting), value));
            value.to_string()
        };
        let text = match &setting.kind {
            Kind::Millis(field) => {
                number(u64::try_from((field.get)(&read).as_millis()).unwrap_or(config::LONGEST))
            }
            Kind::Pixels(_, field)
            | Kind::Percent(_, field)
            | Kind::Seconds(_, field)
            | Kind::Kelvin(_, field)
            | Kind::Count(_, field) => number(u64::from((field.get)(&read))),
            Kind::Minutes(_, field) => number((field.get)(&read).as_secs() / 60),
            Kind::DayTime(field) => (field.get)(&read)
                .map(|time| time.to_string())
                .unwrap_or_default(),
            Kind::Path(field) => (field.get)(&read).unwrap_or_default(),
            Kind::Text(field) if setting.key != "appearance.font" => {
                (field.get)(&read).unwrap_or_default()
            }
            Kind::Text(_) => continue,
            Kind::Node(field) | Kind::PamService(field) => (field.get)(&read).unwrap_or_default(),
            Kind::Location(field) => (field.get)(&read)
                .map(|at| format!("{}, {}", at.latitude, at.longitude))
                .unwrap_or_default(),
            Kind::DesktopIds(_)
            | Kind::Words(_)
            | Kind::Paths(_)
            | Kind::Urls(_)
            | Kind::AppIds(_)
            | Kind::Rules(_)
            | Kind::Gestures(_)
            | Kind::Tiles(_) => String::new(),
            _ => continue,
        };

        TextInput::set_text(input(setting), &text);
    }

    if touched("appearance.font") {
        close_font_picker();
    }
}

// the search fields' text input ids
pub(crate) const SEARCH: &str = "settings search";
pub(crate) const FONT_SEARCH: &str = "settings font search";
pub(crate) const MODULE_FILTER: &str = "settings module filter";

thread_local! {
    static STEPPER_VALUES: RefCell<HashMap<&'static str, u64>> = RefCell::new(HashMap::new());

    // each setting's text input id, made once, as an id lives as long as the input's text
    static INPUTS: RefCell<HashMap<&'static str, &'static str>> =
        RefCell::new(HashMap::new());
}

// A reload can change the backing value while a draft is still in the input.
fn sync_stepper(id: &'static str, value: u64) {
    STEPPER_VALUES.with_borrow_mut(|values| {
        let previous = values.get(id).copied();
        if previous == Some(value) || TextInput::is_focused(id) {
            return;
        }
        let text = TextInput::text(id);
        if previous.map_or_else(|| text.is_empty(), |old| text == old.to_string()) {
            TextInput::set_text(id, &value.to_string());
            values.insert(id, value);
        }
    });
}

// the id of a setting's one text input
pub(crate) fn input(setting: &'static Setting) -> &'static str {
    INPUTS.with_borrow_mut(|inputs| {
        *inputs
            .entry(setting.key)
            .or_insert_with(|| Box::leak(format!("settings {}", setting.key).into_boxed_str()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_font_worker_cannot_fill_or_interrupt_a_new_visit() {
        let mut settings = Settings::default();
        let old = settings.start_fonts().unwrap();
        assert!(settings.start_fonts().is_none());
        settings.release_fonts_and_health();
        assert!(!settings.finish_fonts(old, Ok(vec!["old".into()])));
        assert!(settings.fonts.is_empty());
        assert!(!settings.fonts_loaded);

        let current = settings.start_fonts().unwrap();
        assert!(!settings.finish_fonts(old, Err("stale".into())));
        assert!(settings.fonts_loading);
        assert!(settings.fonts_error.is_none());
        assert!(settings.finish_fonts(current, Ok(vec!["current".into()])));
        assert_eq!(settings.fonts, ["current"]);
        assert!(settings.start_fonts().is_none());
    }

    #[test]
    fn undo_sync_preserves_unrelated_text_drafts() {
        let draft = input(config::setting("weather.place").unwrap());
        let before = TextInput::text(draft);
        TextInput::set_text(draft, "unfinished location");
        sync_changed(&[file::Replaced {
            path: path("lock.clock_size", None),
            was: Some(Value::Integer(80)),
            now: None,
        }]);
        assert_eq!(TextInput::text(draft), "unfinished location");
        TextInput::set_text(draft, &before);
    }

    #[test]
    fn origin_distinguishes_settings_override_config_file_and_default() {
        let mut settings = Settings::default();

        // 1. Unset in both -> Default
        assert_eq!(settings.origin("island.autohide"), Origin::Default);

        // 2. Set in user config table -> ConfigFile
        settings.config = r#"
            [island]
            autohide = false
        "#
        .parse()
        .unwrap();
        assert_eq!(settings.origin("island.autohide"), Origin::ConfigFile);
        assert_eq!(settings.origin("appearance.theme"), Origin::Default);

        // 3. Set in settings override (file) -> SettingsOverride
        settings.file = r#"
            [island]
            autohide = true
        "#
        .parse()
        .unwrap();
        assert_eq!(settings.origin("island.autohide"), Origin::SettingsOverride);

        // 4. Another key in settings override only
        settings.file = r#"
            [appearance]
            theme = "dark"
        "#
        .parse()
        .unwrap();
        assert_eq!(settings.origin("island.autohide"), Origin::ConfigFile);
        assert_eq!(
            settings.origin("appearance.theme"),
            Origin::SettingsOverride
        );
        assert_eq!(settings.origin("appearance.font"), Origin::Default);
    }
}
