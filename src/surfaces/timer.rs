//! The Timer Surface: a preset, a custom countdown or a pomodoro, and while
//! one runs its time left with Pause or Resume, Skip for a pomodoro, and Cancel. It asks the
//! timer (`sources::timer`) as `kanade timer` does, so the island shows it at once. The arrows
//! move a ring between the targets, Enter or Space presses it.

use std::time::{Duration, Instant};

use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{Center, Column, End, Key, Rectangle, Row, Start, Text, children};

use super::pad::{self, Focus};
use crate::icon::Icon;
use crate::island::activity::{Countdown, Round};
use crate::island::presentation::Surface;
use crate::island::service::IslandService;
use crate::sources::timer::{self, Lengths, Request};
use crate::theme;

const MINUTE: u64 = 60;

// Start ends above both Custom and the running controls. Back sits below the tiles,
// opposite Custom, so a second click after either navigation misses the other button.
const DURATION_HEIGHT: f32 = theme::space::TARGET;
const START_BOTTOM: f32 = DURATION_HEIGHT + 2.0 * (pad::PILL + pad::PILL_GAP);
const _: () = assert!(START_BOTTOM + 2.0 * pad::PILL_GAP < pad::BODY - pad::PILL);

// the countdowns a tile starts, by seconds; the CLI takes any length
const PRESETS: [(&str, u64); 4] = [
    ("5 min", 5 * MINUTE),
    ("10 min", 10 * MINUTE),
    ("25 min", 25 * MINUTE),
    ("1 hour", 60 * MINUTE),
];

// what the ring can be on
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    // the countdown of `PRESETS` at this place
    Preset(usize),
    Pomodoro,
    Custom,
    Less,
    More,
    Start,
    Back,
    Pause,
    Resume,
    Skip,
    Cancel,
}

impl Service for Focus<At> {
    fn new() -> Self {
        Focus::default()
    }

    fn listen() {}
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Draft {
    visit: u64,
    minutes: Option<u64>,
    starting: bool,
}

impl Service for Draft {
    fn new() -> Self {
        Self::default()
    }

    fn listen() {}
}

impl Draft {
    fn current(self, visit: u64, running: bool) -> Self {
        if self.visit == visit && !running {
            self
        } else {
            Self {
                visit,
                ..Self::default()
            }
        }
    }

    fn for_visit(visit: u64, running: bool) -> Self {
        let draft = *Self::read();
        let current = draft.current(visit, running);
        if running && draft.visit == visit && draft.minutes.is_some() {
            super::store(current);
        }
        current
    }

    fn press(&mut self, at: At) -> Option<Request> {
        match at {
            At::Custom => self.minutes = Some(5),
            At::Less => self.minutes = self.minutes.map(|m| (m - 1).max(1)),
            At::More => self.minutes = self.minutes.map(|m| (m + 1).min(120)),
            At::Back => self.minutes = None,
            At::Start if self.starting => return None,
            At::Start => {
                let minutes = self.minutes?;
                self.starting = true;
                return Some(Request::Start(Duration::from_secs(minutes * MINUTE)));
            }
            At::Preset(place) => {
                return Some(Request::Start(Duration::from_secs(PRESETS[place].1)));
            }
            At::Pomodoro => return Some(Request::Pomodoro(Lengths::default())),
            At::Pause => return Some(Request::Pause),
            At::Resume => return Some(Request::Resume),
            At::Skip => return Some(Request::Skip(None)),
            At::Cancel => return Some(Request::Cancel),
        }
        // Editing or leaving the draft allows a retry if the timer never published.
        self.starting = false;
        None
    }
}

fn grid(running: Option<&(Countdown, Option<Round>)>, editing: bool) -> Vec<Vec<(At, f32)>> {
    let row: Vec<At> = match running {
        None if editing => {
            return vec![
                vec![(At::Less, 0.25), (At::More, 0.75)],
                vec![(At::Start, 0.5)],
                vec![(At::Back, 0.75)],
            ];
        }
        None => (0..PRESETS.len())
            .map(At::Preset)
            .chain([At::Pomodoro])
            .collect(),
        Some((countdown, round)) => {
            let mut row = vec![if countdown.paused.is_some() {
                At::Resume
            } else {
                At::Pause
            }];

            if round.is_some() {
                row.push(At::Skip);
            }

            row.push(At::Cancel);
            row
        }
    };
    let count = row.len() as f32;

    let mut rows = vec![
        row.into_iter()
            .enumerate()
            .map(|(index, at)| (at, (index as f32 + 0.5) / count))
            .collect(),
    ];
    if running.is_none() {
        rows.push(vec![(At::Custom, 0.25)]);
    }
    rows
}

/*
 * the tiles to start one, or the one running. `open` says the Surface is open rather than fading
 * out, so only then does the ring show
 */
pub fn surface(open: bool, visit: u64, held: bool) -> Rectangle {
    let running = timer::standing();
    let draft = Draft::for_visit(visit, running.is_some());
    let minutes = draft.minutes;
    let grid = grid(running.as_ref(), minutes.is_some());
    let ring = open
        .then(|| Focus::<At>::read().of(visit, held).ring(&grid))
        .flatten();

    match (running, minutes) {
        (Some((countdown, round)), _) => pad::frame("Timer", reading(&countdown, round, ring)),
        (None, Some(minutes)) => {
            let line = if draft.starting {
                format!("Starting {minutes} min…")
            } else {
                format!("{minutes} min")
            };
            let duration = Rectangle::new()
                .width(pad::WIDTH)
                .height(DURATION_HEIGHT)
                .align_child(Center, Center)
                .semantics(|| Semantics::new(Role::Region, "duration").label(line.clone()))
                .child(
                    Text::new(line)
                        .size(theme::text::TITLE_LARGE)
                        .color(theme::island().on_surface),
                );
            let back = Rectangle::new()
                .width(pad::WIDTH)
                .height(pad::BODY - START_BOTTOM - pad::PILL_GAP)
                .align_child(End, End)
                .child(pills(&grid[2], ring));
            let body = Column::new(children![
                duration,
                pills(&grid[0], ring),
                pills(&grid[1], ring),
                back
            ])
            .align(Center)
            .gap(pad::PILL_GAP);
            pad::frame("Custom timer", body)
        }
        (None, None) => pad::frame("Timer", tiles(ring, pills(&grid[1], ring))),
    }
}

fn tiles(ring: Option<At>, custom: Row) -> Rectangle {
    let width = pad::tile_width(PRESETS.len() + 1);

    let mut row: Vec<Box<dyn kanade_runtime::Widget>> = PRESETS
        .iter()
        .enumerate()
        .map(|(place, (name, _))| {
            let at = At::Preset(place);

            Box::new(pad::tile(
                "preset",
                Icon::Stopwatch,
                name,
                width,
                ring == Some(at),
                move || click(at),
            )) as _
        })
        .collect();

    row.push(Box::new(pad::tile(
        "pomodoro",
        Icon::Pulse,
        "Pomodoro",
        width,
        ring == Some(At::Pomodoro),
        || click(At::Pomodoro),
    )));

    let custom = Rectangle::new()
        .width(pad::WIDTH)
        .height(pad::PILL)
        .align_child(Start, Center)
        .child(custom);
    pad::tiled(row, Row::new(children![custom]))
}

// the time left, then what the timer takes along the bottom
fn reading(
    countdown: &Countdown,
    round: Option<Round>,
    ring: Option<At>,
) -> impl kanade_runtime::Widget + use<> {
    let clock = timer::clock(countdown, Instant::now());

    let line = match (countdown.paused, round) {
        (Some(_), Some(round)) => format!("{} paused  {clock}", timer::phase(round.phase)),
        (Some(_), None) => format!("Paused  {clock}"),
        (None, Some(round)) => format!("{}  {clock}", timer::phase(round.phase)),
        (None, None) => clock,
    };

    let said = pad::reading(Icon::Stopwatch, line);

    let pills = pills(&grid(Some(&(*countdown, round)), false)[0], ring);

    let pills = if round.is_some() {
        Row::new(vec![Box::new(
            Rectangle::new()
                .width(pad::WIDTH)
                .height(pad::PILL)
                .align_child(Center, Center)
                .child(pills),
        )])
    } else {
        pills
    };

    pad::stacked(said, pills)
}

fn pills(row: &[(At, f32)], ring: Option<At>) -> Row {
    pad::pills(
        row.iter()
            .map(|&(at, _)| {
                Box::new(pad::pill(
                    node(at),
                    label(at),
                    ring == Some(at),
                    move || click(at),
                )) as _
            })
            .collect(),
    )
}

// what `kanade ui` names its pill
fn node(at: At) -> &'static str {
    match at {
        At::Preset(_) => "preset",
        At::Pomodoro => "pomodoro",
        At::Custom => "custom",
        At::Less => "decrease",
        At::More => "increase",
        At::Start => "start",
        At::Back => "back",
        At::Pause => "pause",
        At::Resume => "resume",
        At::Skip => "skip",
        At::Cancel => "cancel",
    }
}

fn label(at: At) -> &'static str {
    match at {
        At::Preset(place) => PRESETS[place].0,
        At::Pomodoro => "Pomodoro",
        At::Custom => "Custom timer",
        At::Less => "−1 min",
        At::More => "+1 min",
        At::Start => "Start",
        At::Back => "Back",
        At::Pause => "Pause",
        At::Resume => "Resume",
        At::Skip => "Skip",
        At::Cancel => "Cancel",
    }
}

// a key while this island shows the Timer Surface; false for one it does not use, as Escape
pub fn key(monitor: &str, key: Key) -> bool {
    pad::key(
        monitor,
        Surface::Timer,
        key,
        || {
            let running = timer::standing();
            let draft = Draft::for_visit(IslandService::read().visit(), running.is_some());
            grid(running.as_ref(), draft.minutes.is_some())
        },
        press,
    )
}

fn click(at: At) {
    pad::click(Surface::Timer, at, press);
}

/*
 * `at` pressed. The timer starts or changes on its own thread and the Surface follows it, so the
 * ring goes to the first target of whatever it then shows, as Pause becomes Resume
 */
fn press(focus: Focus<At>, at: At) -> Focus<At> {
    let running = timer::standing();
    let mut draft = Draft::for_visit(IslandService::read().visit(), running.is_some());
    // A queued click can belong to the frame before the timer published.
    if super::grid::find(&grid(running.as_ref(), draft.minutes.is_some()), &at).is_none() {
        return focus;
    }
    let (focus, request) = activate(focus, &mut draft, at);
    super::store(draft);
    if let Some(request) = request {
        timer::request(request);
    }
    focus
}

fn activate(mut focus: Focus<At>, draft: &mut Draft, at: At) -> (Focus<At>, Option<Request>) {
    if !matches!(at, At::Less | At::More | At::Start | At::Skip) {
        focus.ring = focus.ring.top();
    }
    (focus, draft.press(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_countdown_from_the_keyboard() {
        let mut focus = Focus::<At>::default().of(1, true);
        let mut draft = Draft::default();
        let mut requests = Vec::new();
        for key in [
            Key::Down,
            Key::Enter,
            Key::Right,
            Key::Space,
            Key::Space,
            Key::Down,
            Key::Enter,
            Key::Enter,
            Key::Space,
        ] {
            let (next, at) = focus
                .step(key, &grid(None, draft.minutes.is_some()))
                .unwrap();
            focus = next;
            if let Some(at) = at {
                let (next, request) = activate(focus, &mut draft, at);
                focus = next;
                requests.extend(request);
            }
        }
        assert_eq!(requests, [Request::Start(Duration::from_secs(420))]);
        assert_eq!(draft.minutes, Some(7));
        assert_eq!(focus.ring(&grid(None, true)), Some(At::Start));
    }

    #[test]
    fn queued_start_is_ignored_before_and_after_publication() {
        let mut draft = Draft {
            visit: 1,
            minutes: Some(7),
            starting: false,
        };
        let focus = Focus::<At>::default();
        let (focus, request) = activate(focus, &mut draft, At::Start);
        assert_eq!(request, Some(Request::Start(Duration::from_secs(420))));
        assert_eq!(activate(focus, &mut draft, At::Start).1, None);
        assert!(draft.starting);
        assert_eq!(draft.current(2, false).minutes, None);
        draft = draft.current(1, true);
        assert_eq!(draft.press(At::Start), None);
        assert_eq!(draft.press(At::Cancel), Some(Request::Cancel));
        assert_eq!(draft.current(1, false).minutes, None);
    }

    #[test]
    fn editing_or_back_recovers_from_an_unpublished_start() {
        let mut draft = Draft::default();
        draft.press(At::Custom);
        draft.press(At::Start);
        draft.press(At::More);
        assert_eq!(
            draft.press(At::Start),
            Some(Request::Start(Duration::from_secs(360)))
        );
        draft.press(At::Back);
        assert!(!draft.starting);
        assert_eq!(draft.minutes, None);
    }

    #[test]
    fn back_from_the_editor_returns_to_presets_without_starting() {
        let mut draft = Draft::default();
        draft.press(At::Custom);
        let editor = grid(None, true);
        let focus = Focus::<At>::default().of(1, true);
        let (focus, _) = focus.step(Key::End, &editor).unwrap();
        let (focus, at) = focus.step(Key::Enter, &editor).unwrap();
        assert_eq!(at, Some(At::Back));
        let (focus, request) = activate(focus, &mut draft, At::Back);
        assert_eq!(request, None);
        assert_eq!(draft.minutes, None);
        assert_eq!(focus.ring(&grid(None, false)), Some(At::Preset(0)));
    }

    #[test]
    fn custom_minutes_are_bounded_and_back_discards_them() {
        let mut draft = Draft::default();
        assert_eq!(draft.press(At::Custom), None);
        for _ in 0..130 {
            assert_eq!(draft.press(At::Less), None);
        }
        assert_eq!(draft.minutes, Some(1));
        for _ in 0..130 {
            assert_eq!(draft.press(At::More), None);
        }
        assert_eq!(draft.minutes, Some(120));
        assert_eq!(draft.press(At::Back), None);
        assert_eq!(draft.press(At::Start), None);
    }
}
