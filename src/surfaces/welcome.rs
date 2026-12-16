//! The one-time first-start tour of opening the Island and finding its keybinds.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::MutexExt;
use kanade_runtime::service::{self, Service};
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{Center, Column, Cursor, Key, Rectangle, Row, Start, Text, children};

use super::visit::Visited;
use super::{Outline, on_left_only};
use crate::atomic::{self, Mode};
use crate::config;
use crate::island::presentation::{Input, Presentation, Surface};
use crate::island::service::IslandService;
use crate::look::{Finish, Profile, ToneMode};
use crate::settings::{self, file};
use crate::theme;
use crate::theme::space::INSET;
use crate::view;

const PAGES: &[(&str, &str)] = &[
    (
        "Welcome to Kanade",
        "Controls and Launcher are one click away in the Island.",
    ),
    (
        "Open a Surface",
        "Media, timers, and alerts live in the Island. Click to open, right-click to pin.",
    ),
    (
        "Find your keybinds",
        "Open Keybinds from the Island to look up shortcuts.",
    ),
    (
        "Appearance and motion",
        "Click a choice to cycle it, or use Tab and Enter. Skip keeps your settings.",
    ),
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct State {
    visit: u64,
    step: usize,
    focus: usize,
    profile_controls_finish: bool,
    finish: Option<Finish>,
    reduced: Option<bool>,
    failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Next,
    Appearance,
    Motion,
    Save,
    Skip,
}

impl State {
    fn current(visit: u64) -> Self {
        Self::current_for(visit, &config::get().appearance)
    }

    fn current_for(visit: u64, appearance: &config::Appearance) -> Self {
        let stored = *Self::read();
        let current = stored.of(visit).with_profile(appearance);
        if stored.visit != visit || current == stored {
            return current;
        }

        // The read guard is gone. Recheck the visit before invalidating the stored draft.
        let mut draft = Self::write();
        if draft.visit != visit {
            draft.quiet();
            return Self::begin(visit).with_profile(appearance);
        }
        *draft = draft.with_profile(appearance);
        *draft
    }

    fn with_profile(mut self, appearance: &config::Appearance) -> Self {
        let controlled =
            appearance.profile != Profile::Custom || appearance.profile_mode != ToneMode::Manual;
        if controlled != self.profile_controls_finish {
            let focused = self.actions()[self.focus];
            self.profile_controls_finish = controlled;
            self.finish = None;
            self.focus = self
                .actions()
                .iter()
                .position(|&a| a == focused)
                .unwrap_or(0);
        }
        self
    }

    fn actions(self) -> &'static [Action] {
        if self.step + 1 < PAGES.len() {
            &[Action::Next, Action::Skip]
        } else if self.profile_controls_finish {
            &[Action::Motion, Action::Save, Action::Skip]
        } else {
            &[
                Action::Appearance,
                Action::Motion,
                Action::Save,
                Action::Skip,
            ]
        }
    }

    fn edits(self) -> Vec<file::Entry> {
        let mut edits = Vec::new();
        if let Some(finish) = self.finish {
            edits.push((
                settings::path("appearance.finish", None),
                Some(finish.name().into()),
            ));
        }
        if let Some(reduced) = self.reduced {
            edits.push((settings::path("reduced_motion", None), Some(reduced.into())));
        }
        edits
    }

    fn activate(&mut self, save: impl FnOnce(Vec<file::Entry>) -> Result<(), String>) -> bool {
        self.failed = false;
        match self.actions()[self.focus] {
            Action::Next => self.step += 1,
            Action::Appearance => {
                self.finish = match self.finish {
                    None => Some(Finish::Mono),
                    Some(Finish::Mono) => Some(Finish::Paper),
                    Some(Finish::Paper) => Some(Finish::Blur),
                    Some(Finish::Blur) => None,
                }
            }
            Action::Motion => {
                self.reduced = match self.reduced {
                    None => Some(true),
                    Some(true) => Some(false),
                    Some(false) => None,
                }
            }
            Action::Save => {
                let edits = self.edits();
                if !edits.is_empty()
                    && let Err(why) = save(edits)
                {
                    eprintln!("kanade: could not save welcome settings: {why}");
                    self.failed = true;
                } else {
                    return true;
                }
            }
            Action::Skip => return true,
        }
        false
    }
}

impl Service for State {
    fn new() -> Self {
        Self::default()
    }
    fn listen() {}
}
impl Visited for State {
    fn visit(&self) -> u64 {
        self.visit
    }
    fn begin(visit: u64) -> Self {
        Self {
            visit,
            ..Self::default()
        }
    }
}

fn marker() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok();
    config::base("XDG_STATE_HOME", ".local/state", home.as_deref())
        .map(|dir| dir.join("kanade").join("welcome-tour"))
}

/*
 * the tour's one run: offered at a start with no marker, and over once the island no longer shows
 * the Welcome Surface, whichever path closed it
 */
#[derive(Debug, Default)]
struct Tour {
    // it was offered and has not closed yet
    offered: bool,
}

impl Tour {
    fn offer(&mut self) {
        self.offered = true;
    }

    // true the one time the tour is over: it was offered and the island no longer shows it
    fn over(&mut self, open: bool) -> bool {
        if open || !self.offered {
            return false;
        }

        self.offered = false;

        true
    }
}

static TOUR: Mutex<Tour> = Mutex::new(Tour { offered: false });

// Called from the core Module after its windows and Surface withholding are registered.
pub fn start_after_focus() {
    if marker().is_some_and(|marker| marker.exists()) {
        return;
    }

    // completion is recorded as the Surface closes, not by the Surface closing itself
    service::watch::<IslandService>(follow);

    let _ = thread::Builder::new()
        .name(String::from("kanade-welcome"))
        .spawn(|| {
            for _ in 0..120 {
                if marker().is_some_and(|marker| marker.exists()) {
                    return;
                }
                if let Some(monitor) = crate::sources::compositor::focused_output() {
                    /*
                     * offered in the same write that opens it, so the watcher that records
                     * completion never sees the tour offered and gone in between
                     */
                    let mut island = IslandService::write();
                    island.open(&monitor, Surface::Welcome, Instant::now());

                    if island.presentation(&monitor) == Presentation::Expanded(Surface::Welcome) {
                        TOUR.locked().offer();
                    }

                    return;
                }
                thread::sleep(Duration::from_millis(250));
            }
        });
}

// the island shows the Welcome Surface now or does not, on every change of the islands
fn follow() {
    let Some(marker) = marker() else {
        return;
    };

    // the guard is dropped here: recording fsyncs, which must not hold up the island's writes
    let open = IslandService::read().surface() == Some(Surface::Welcome);

    closed(&marker, open);
}

fn closed(marker: &Path, open: bool) {
    if TOUR.locked().over(open) {
        record(marker);
    }
}

/*
 * Dismissal is completion, including when the state directory cannot be written. In that case the
 * tour still closes for this run and may be offered again after a later restart.
 */
fn record(marker: &Path) {
    if let Err(error) = atomic::write(marker, env!("CARGO_PKG_VERSION").as_bytes(), Mode::Private) {
        eprintln!("kanade: could not record welcome tour completion: {error}");
    }
}

pub fn surface(open: bool, visit: u64) -> Rectangle {
    let state = State::current(visit);
    let (title, hint) = PAGES[state.step];
    let body = if state.failed {
        "Couldn’t save settings. Try again or skip setup."
    } else if state.step + 1 == PAGES.len() && state.profile_controls_finish {
        "Your profile controls the finish. Use Tab and Enter to change motion or skip setup."
    } else {
        hint
    };
    let size = view::largest();
    let roles = theme::island();
    let width = ((size.width - INSET * 2.0 - 10.0) / 2.0).clamp(1.0, 190.0);
    let button = |index: usize| {
        let focused = index == state.focus;
        let (node, label) = match state.actions()[index] {
            Action::Next => ("continue", "Continue"),
            Action::Skip => ("close", "Skip"),
            Action::Save => (
                "save",
                if state.finish.is_some() || state.reduced.is_some() {
                    "Save and finish"
                } else {
                    "Finish"
                },
            ),
            Action::Appearance => (
                "finish",
                match state.finish {
                    None => "Finish · Keep current",
                    Some(Finish::Mono) => "Finish · Mono",
                    Some(Finish::Paper) => "Finish · Paper",
                    Some(Finish::Blur) => "Finish · Blur",
                },
            ),
            Action::Motion => (
                "motion",
                match state.reduced {
                    None => "Motion · Keep current",
                    Some(true) => "Motion · Reduced",
                    Some(false) => "Motion · Standard",
                },
            ),
        };
        Rectangle::new()
            .width(width)
            .height(34.0)
            .identity((visit, state.step, node))
            .radius(theme::panel_radius(17.0))
            .fill(roles.surface_container_high)
            .cursor(Cursor::Pointer)
            .align_child(Center, Center)
            .border_if(focused)
            .semantics(|| {
                Semantics::new(Role::Button, node)
                    .label(label)
                    .focused(focused)
            })
            .on_click(on_left_only(move || activate(state, index)))
            .child(
                Text::new(label)
                    .size(theme::text::BODY)
                    .color(roles.on_surface)
                    .weight(theme::text::SEMIBOLD),
            )
    };
    let mut content = children![
        Text::new(title)
            .size(theme::text::TITLE)
            .color(roles.on_surface)
            .weight(theme::text::SEMIBOLD),
        Text::new(body)
            .size(theme::text::BODY)
            .color(roles.on_surface_variant)
            .wrap(),
    ];
    let count = state.actions().len();
    if count % 2 == 1 {
        content.push(Box::new(button(0)));
    }
    for index in (count % 2..count).step_by(2) {
        content.push(Box::new(
            Row::new(children![button(index), button(index + 1)]).gap(10.0),
        ));
    }
    Rectangle::new()
        .width(size.width)
        .height(size.height)
        .padding(INSET)
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::Region, "welcome"))
        .on_click(on_left_only(move || press(visit)))
        .child(Column::new(content).gap(18.0).align(Center))
        .inert(!open)
}

/*
 * a press on the tour dismisses it. The press is the tour's own content's: the island's
 * own target beneath only claims the Surface it already shows, which would leave the keyboard on the
 * tour with no deadline. Collapsing and disarming as Escape does, since the press gave OnDemand the
 * focus while the pointer rests on the pill
 */
fn press(visit: u64) {
    let mut island = IslandService::write();
    if island.visit() != visit || island.surface() != Some(Surface::Welcome) {
        return;
    }
    let Some(monitor) = island.expanded_on().map(str::to_owned) else {
        return;
    };
    island.input(&monitor, Input::Collapse, Instant::now());
    island.set_armed(&monitor, false);
}

fn activate(mut state: State, index: usize) {
    {
        let island = IslandService::read();
        if island.surface() != Some(Surface::Welcome)
            || island.visit() != state.visit
            || State::current(state.visit) != state
        {
            return;
        }
    }
    state.focus = index;
    if state.activate(|edits| {
        file::set_all(edits, &[])
            .map(drop)
            .map_err(|error| error.why)
    }) {
        press(state.visit);
    } else {
        *State::write() = state;
    }
}

pub fn key(monitor: &str, key: Key) -> bool {
    let mut state = {
        let island = IslandService::read();
        if island.presentation(monitor) != Presentation::Expanded(Surface::Welcome) {
            return false;
        }
        State::current(island.visit())
    };
    let count = state.actions().len();
    match key {
        Key::Escape | Key::Character(_) => {
            press(state.visit);
            return true;
        }
        Key::Enter | Key::Space => {
            activate(state, state.focus);
            return true;
        }
        Key::Right if state.step + 1 < PAGES.len() => {
            state.step += 1;
            state.focus = 0;
        }
        Key::Left if state.step > 0 => {
            state.step -= 1;
            state.focus = 0;
            state.failed = false;
        }
        Key::Right | Key::Down | Key::Tab => state.focus = (state.focus + 1) % count,
        Key::Up | Key::BackTab => state.focus = (state.focus + count - 1) % count,
        _ => return false,
    }
    *State::write() = state;
    true
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn only_save_writes_and_a_refusal_keeps_the_choices_for_retry() {
        let mut state = State::begin(1);
        while state.step + 1 < PAGES.len() {
            assert!(!state.activate(|_| panic!()));
        }
        assert!(!state.activate(|_| panic!()));
        assert_eq!(state.edits().len(), 1);
        state.focus = 1;
        assert!(!state.activate(|_| panic!()));
        let draft = state;
        state.focus = 2;
        assert!(!state.activate(|_| Err("read-only".into())));
        assert!(state.failed);
        assert!(state.activate(|edits| {
            assert_eq!(
                edits,
                vec![
                    (
                        settings::path("appearance.finish", None),
                        Some("mono".into())
                    ),
                    (settings::path("reduced_motion", None), Some(true.into()))
                ]
            );
            Ok(())
        }));
        assert!(!state.failed);
        assert_eq!(state.edits(), draft.edits());
    }

    #[test]
    fn skip_interruption_and_unchanged_finish_leave_settings_alone() {
        let mut state = State {
            step: PAGES.len() - 1,
            ..State::begin(1)
        };
        state.focus = 2;
        assert!(state.activate(|_| panic!()));
        state.focus = 1;
        assert!(!state.activate(|_| panic!()));
        assert_eq!(state.of(2), State::begin(2));
        state.focus = 3;
        assert!(state.activate(|_| panic!()));
    }

    #[test]
    fn notebook_keeps_paper_and_only_saves_motion_after_a_profile_change() {
        let mut state = State {
            step: PAGES.len() - 1,
            ..State::begin(1)
        };
        assert!(!state.activate(|_| panic!()));
        assert_eq!(state.finish, Some(Finish::Mono));
        let mut cfg = config::Config::default();
        cfg.appearance.profile = Profile::Notebook;
        cfg.refresh_tone(43_200);
        assert_eq!(cfg.appearance.finish, Finish::Paper);
        state = state.with_profile(&cfg.appearance);
        assert_eq!(
            state.actions(),
            &[Action::Motion, Action::Save, Action::Skip]
        );
        assert!(!state.activate(|_| panic!()));
        state.focus = 1;
        let mut saved = Vec::new();
        assert!(state.activate(|edits| {
            saved = edits;
            Ok(())
        }));
        assert_eq!(
            saved,
            vec![(settings::path("reduced_motion", None), Some(true.into()))]
        );
        state.focus = 2;
        assert!(state.activate(|_| panic!()));
        cfg.appearance.profile = Profile::Custom;
        cfg.appearance.profile_mode = ToneMode::Schedule;
        assert_eq!(state.with_profile(&cfg.appearance), state);
        cfg.appearance.profile_mode = ToneMode::Manual;
        state = state.with_profile(&cfg.appearance);
        assert_eq!(state.focus, 3);
        assert!(state.activate(|_| panic!()));
    }

    #[test]
    fn rendering_notebook_then_custom_without_input_discards_the_pending_finish() {
        let mut draft = State {
            step: PAGES.len() - 1,
            ..State::begin(42)
        };
        assert!(!draft.activate(|_| panic!()));
        assert_eq!(draft.finish, Some(Finish::Mono));
        *State::write() = draft;

        let mut appearance = config::Appearance::default();
        appearance.profile = Profile::Notebook;
        State::current_for(41, &appearance);
        assert_eq!(*State::read(), draft);
        State::current_for(42, &appearance);
        appearance.profile = Profile::Custom;
        let current = State::current_for(42, &appearance);
        assert_eq!(current, *State::read());
        assert!(current.edits().is_empty());
        assert_eq!(current.actions()[current.focus], Action::Motion);
    }

    fn temporary(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kanade-welcome-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        dir.join("kanade/welcome-tour")
    }

    /*
     * the defect this fixed: the island closes the tour on its own, with no key and no Surface
     * code running, so completion has to follow the Surface leaving the island rather than a key
     */
    #[test]
    fn the_tour_is_recorded_however_its_surface_closes() {
        let marker = temporary("closes");

        // offered and still open: nothing recorded yet
        TOUR.locked().offer();
        closed(&marker, true);
        assert!(!marker.exists());

        // the island collapsed it, as a press elsewhere, a Surface opening over it or Escape does
        closed(&marker, false);
        assert_eq!(
            fs::read_to_string(&marker).unwrap(),
            env!("CARGO_PKG_VERSION")
        );

        // a later change of the islands records it no more, and it is readable by its owner only
        let bits = fs::metadata(&marker).unwrap().permissions().mode() & 0o777;
        assert_eq!(bits, 0o600);
        fs::remove_file(&marker).unwrap();
        closed(&marker, false);
        assert!(!marker.exists());

        let _ = fs::remove_dir_all(marker.parent().unwrap().parent().unwrap());
    }
}
