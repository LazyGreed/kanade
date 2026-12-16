//! The Capture Surface: a screenshot of an area, the focused window or the focused output, a color
//! picked from the screen, and the screen recording, each a tile; while one records, the last tile
//! is Stop. Pills below record an area or the focused window and choose the recording's audio (none, the speakers' or the
//! microphone's, which is only ever chosen here, and stays chosen only while Kanade runs); while one
//! records, the pill pauses or resumes it. It asks what `kanade capture` asks, so a recording and a picked color show on the island
//! and a screenshot by niri's notification. A screenshot or a pick waits for the island to leave
//! the screen first, or it would be in it.
//! The arrows move a ring between the tiles, Enter or Space presses it.

use std::thread;
use std::time::Duration;

use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{Center, Key, Rectangle, Text, Widget};

use super::pad::{self, Focus};
use super::store;
use crate::icon::Icon;
use crate::island::presentation::Surface;
use crate::island::service::IslandService;
use crate::sources::capture::{self, Mode};
use crate::sources::compositor::{self, CaptureCapabilities, WindowCapture};
use crate::sources::live;
use crate::sources::recording::{self, Audio, Request, Standing, Start, Target};
use crate::theme;

// the island's collapse and the compositor's frame after it, so a screenshot does not catch it
pub const CLEAR: Duration = Duration::from_millis(400);

// what the ring can be on
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Shot(Mode),
    Color,
    Record,
    Stop,

    // the pills: an area or the focused window recorded, the audio chosen, the recording paused or
    // taken up again
    Area,
    Window,
    Warn,
    Cancel,
    Confirm,
    Sound,
    Pause,
    Resume,
    Mark,
}

// the audio the next recording hears, as it was last chosen; never saved, so the microphone is
// never on from an earlier session
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Chosen(Audio);

impl Service for Chosen {
    fn new() -> Self {
        Chosen::default()
    }

    fn listen() {}
}

impl Service for Focus<At> {
    fn new() -> Self {
        Focus::default()
    }

    fn listen() {}
}

// the targets: the tiles, the last one ending the recording while it runs, then the pills
fn grid(standing: &Standing, caps: CaptureCapabilities, focus: &Focus<At>) -> Vec<Vec<(At, f32)>> {
    if standing.path.is_none()
        && caps.window == WindowCapture::FixedRegion
        && matches!(focus.ring.at, Some(At::Cancel | At::Confirm))
    {
        return vec![vec![(At::Cancel, 0.25), (At::Confirm, 0.75)]];
    }
    let recording = standing.path.is_some();
    let mut tiles = vec![
        At::Shot(Mode::Area),
        At::Shot(Mode::Window),
        At::Shot(Mode::Output),
        At::Color,
        if recording { At::Stop } else { At::Record },
    ];
    if caps.window == WindowCapture::Unavailable {
        tiles.retain(|at| *at != At::Shot(Mode::Window));
    }
    if standing.elapsed_secs.is_none() {
        tiles.retain(|at| *at != At::Stop);
    }
    if !caps.focused_output {
        tiles.retain(|at| *at != At::Record);
    }
    let pills = match (recording, standing.pausable, standing.paused) {
        (false, ..) if caps.window == WindowCapture::Unavailable => vec![At::Area, At::Sound],
        (false, ..) if caps.window == WindowCapture::FixedRegion => {
            vec![At::Area, At::Warn, At::Sound]
        }
        (false, ..) => vec![At::Area, At::Window, At::Sound],
        (true, ..) if standing.elapsed_secs.is_none() => Vec::new(),
        (true, true, true) => vec![At::Resume],
        (true, true, false) => vec![At::Pause, At::Mark],
        (true, false, false) => vec![At::Mark],
        (true, false, true) => Vec::new(),
    };

    let spread = |row: &[At]| -> Vec<(At, f32)> {
        let count = row.len() as f32;

        row.iter()
            .enumerate()
            .map(|(index, &at)| (at, (index as f32 + 0.5) / count))
            .collect()
    };

    let mut grid = vec![spread(&tiles)];

    if !pills.is_empty() {
        grid.push(spread(&pills));
    }

    grid
}

/*
 * the tiles. `standing` says how a recording stands, from the island (`recording::standing`). `open`
 * says the Surface is open rather than fading out, so only then does the ring show
 */
pub fn surface(open: bool, visit: u64, held: bool, standing: Standing) -> Rectangle {
    if open {
        recording::prewarm();
    }

    let caps = compositor::active().capture();
    let focus = Focus::<At>::read().of(visit, held);
    let mut grid = grid(&standing, caps, &focus);
    let ring = open.then(|| focus.ring(&grid)).flatten();

    if grid[0][0].0 == At::Cancel {
        let line = "The region won’t follow the window";
        let note = "Anything covering it will also be recorded.";
        let warning = pad::noted(Icon::Camera, line.into(), vec![note.into()]).semantics(|| {
            Semantics::new(Role::Region, "fixed-region-warning").label(format!("{line}. {note}"))
        });
        return pad::frame(
            "Record a fixed region?",
            pad::stacked(warning, pad::pills(pills(&grid[0], ring, None))),
        );
    }

    let width = pad::tile_width(grid[0].len());

    let tiles = grid
        .remove(0)
        .into_iter()
        .map(|(at, _)| {
            let (icon, name) = look(at);

            Box::new(pad::tile(
                node(at),
                icon,
                name,
                width,
                ring == Some(at),
                move || click(at),
            )) as _
        })
        .collect();

    if standing.path.is_some() && standing.elapsed_secs.is_none() {
        return pad::frame("Saving recording…", pad::tiles(tiles));
    }
    let mut row = grid
        .pop()
        .map(|targets| pills(&targets, ring, standing.path.as_deref()))
        .unwrap_or_default();
    if let Some(seconds) = standing.elapsed_secs {
        let line = status(seconds, standing.paused);
        row.insert(
            0,
            Box::new(
                Rectangle::new()
                    .width(pad::tile_width(row.len() + 1))
                    .height(pad::PILL)
                    .align_child(Center, Center)
                    .semantics(|| {
                        Semantics::new(Role::Region, "recording-status").label(line.clone())
                    })
                    .child(
                        Text::new(line)
                            .size(theme::text::LABEL)
                            .color(theme::island().on_surface)
                            .weight(theme::text::SEMIBOLD),
                    ),
            ),
        );
    }
    pad::frame("Capture", pad::tiled(tiles, pad::pills(row)))
}

fn status(seconds: u64, paused: bool) -> String {
    let state = if paused { "Paused" } else { "Recording" };
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    if minutes >= 60 {
        format!("{state}  {}:{:02}:{seconds:02}", minutes / 60, minutes % 60)
    } else {
        format!("{state}  {minutes:02}:{seconds:02}")
    }
}

fn pills(row: &[(At, f32)], ring: Option<At>, path: Option<&str>) -> Vec<Box<dyn Widget>> {
    row.iter()
        .map(|&(at, _)| {
            let marked = path.filter(|_| at == At::Mark).map(str::to_owned);
            Box::new(pad::pill(
                node(at),
                label(at),
                ring == Some(at),
                move || {
                    if let Some(path) = &marked {
                        pad::click(Surface::Capture, at, |focus, _| {
                            mark(path);
                            focus
                        });
                    } else {
                        click(at);
                    }
                },
            )) as _
        })
        .collect()
}

// what `kanade ui` names its tile
fn node(at: At) -> &'static str {
    match at {
        At::Shot(Mode::Area) => "area",
        At::Shot(Mode::Window) => "window",
        At::Shot(Mode::Output) => "screen",
        At::Color => "color",
        At::Record => "record",
        At::Stop => "stop",
        At::Area => "record-area",
        At::Window | At::Warn => "record-window",
        At::Cancel => "cancel",
        At::Confirm => "confirm-record-window",
        At::Sound => "audio",
        At::Pause => "pause",
        At::Resume => "resume",
        At::Mark => "add-marker",
    }
}

fn look(at: At) -> (Icon, &'static str) {
    match at {
        At::Shot(Mode::Area) => (Icon::Grid, "Area"),
        At::Shot(Mode::Window) => (Icon::Picture, "Window"),
        At::Shot(Mode::Output) => (Icon::Capture, "Screen"),
        At::Color => (Icon::Palette, "Color"),
        At::Record => (Icon::Camera, "Record"),
        At::Stop => (Icon::Dismiss, "Stop"),
        _ => {
            unreachable!("a pill is not a tile")
        }
    }
}

// the words of a pill; the audio's is the one chosen
fn label(at: At) -> &'static str {
    match at {
        At::Area => "Rec Area",
        At::Window | At::Warn => "Rec Window",
        At::Cancel => "Cancel",
        At::Confirm => "Record region",
        At::Sound => Chosen::read().0.choice(),
        At::Pause => "Pause",
        At::Resume => "Resume",
        At::Mark => "Add marker",
        _ => unreachable!("a tile is not a pill"),
    }
}

// a key while this island shows the Capture Surface; false for one it does not use, as Escape
pub fn key(monitor: &str, key: Key) -> bool {
    pad::key(
        monitor,
        Surface::Capture,
        key,
        || {
            let island = IslandService::read();
            let focus = Focus::<At>::read().of(island.visit(), island.held(monitor));
            grid(
                &recording::standing(&island),
                compositor::active().capture(),
                &focus,
            )
        },
        press,
    )
}

fn mark(path: &str) {
    if recording::mark_at(path) {
        pad::close();
    }
}

fn click(at: At) {
    pad::click(Surface::Capture, at, press);
}

fn press(mut focus: Focus<At>, at: At) -> Focus<At> {
    match at {
        At::Shot(mode) => {
            pad::close();

            spawn("capture-surface", move || match capture::screenshot(mode) {
                // a picker the user left is no failure, as the colour picker's `Ok(None)` is not
                Ok(_) => {}
                Err(why) => {
                    eprintln!("capture: {why}");
                    live::screenshot_failed(&why);
                }
            });
        }
        At::Color => {
            pad::close();
            spawn("capture-color", || match capture::color() {
                // the picker left, which is no failure
                Ok(_) => {}
                Err(why) => eprintln!("capture: {why}"),
            });
        }
        At::Record => {
            pad::close();
            recording::press(Request::Start(Start {
                target: Target::Screen,
                audio: Chosen::read().0,
            }));
        }
        At::Area => {
            pad::close();
            recording::press(Request::Start(Start {
                target: Target::Area(None),
                audio: Chosen::read().0,
            }));
        }
        // Keep confirmation in the visit’s ring so closing the surface discards it.
        At::Warn => focus.ring = focus.ring.onto(At::Cancel),
        At::Cancel => focus.ring = focus.ring.onto(At::Warn),
        At::Window | At::Confirm => {
            pad::close();
            recording::press(Request::Start(Start {
                target: Target::Window(None),
                audio: Chosen::read().0,
            }));
        }
        // the Surface stays, to show what was chosen
        At::Sound => {
            // the read is let go before `store` writes the same service
            let next = Chosen::read().0.next();

            store(Chosen(next));
        }
        At::Mark => mark(&stopping()),
        At::Stop => {
            pad::close();
            capture::act(recording::STOP, &stopping());
        }
        At::Pause => {
            pad::close();
            capture::act(recording::PAUSE, &stopping());
        }
        At::Resume => {
            pad::close();
            capture::act(recording::RESUME, &stopping());
        }
    }

    focus
}

// runs `take` on a thread of its own once the island is gone, so what it takes does not hold it
fn spawn(name: &str, take: impl FnOnce() + Send + 'static) {
    let spawned = thread::Builder::new()
        .name(String::from(name))
        .spawn(move || {
            thread::sleep(CLEAR);
            take();
        });

    if let Err(error) = spawned {
        eprintln!("capture: {error}");
    }
}

// the path of the recording to stop, pause or resume, none if it ended since the tile was drawn
fn stopping() -> String {
    recording::recording(&IslandService::read()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn capture_targets_follow_compositor_capabilities() {
        use compositor::Compositor;
        for backend in [Compositor::Niri, Compositor::Umbriel, Compositor::None] {
            let caps = backend.capture();
            assert_eq!(caps.niri_actions, backend == Compositor::Niri);
            assert_eq!(
                caps.window == WindowCapture::FixedRegion,
                backend == Compositor::Umbriel
            );
            let grid = grid(&Standing::default(), caps, &Focus::default());
            let has = |target| grid.iter().flatten().any(|(at, _)| *at == target);
            assert_eq!(has(At::Window), backend == Compositor::Niri);
            assert_eq!(has(At::Warn), backend == Compositor::Umbriel);
            for target in [At::Shot(Mode::Window), At::Record] {
                assert_eq!(has(target), backend != Compositor::None);
            }
            assert!(has(At::Color) && has(At::Area));
        }
    }

    #[test]
    fn fixed_window_requires_confirmation_and_cancel_returns_to_capture() {
        let caps = compositor::Compositor::Umbriel.capture();
        let targets = |focus: &Focus<At>| grid(&Standing::default(), caps, focus);
        let focus = Focus::<At>::default().of(1, true);
        let initial = targets(&focus);
        let warning = press(focus, At::Warn);
        let choices = targets(&warning);
        assert_eq!(warning.ring(&choices), Some(At::Cancel));
        assert_eq!(targets(&warning.of(2, true)), initial);
        let (confirm, _) = warning.clone().step(Key::Right, &choices).unwrap();
        assert_eq!(
            confirm.step(Key::Enter, &choices).unwrap().1,
            Some(At::Confirm)
        );
        let (focus, action) = warning.step(Key::Enter, &choices).unwrap();
        let cancelled = press(focus, action.unwrap());
        assert_eq!(targets(&cancelled), initial);
        assert_eq!(cancelled.ring(&initial), Some(At::Warn));
    }

    #[test]
    fn recording_controls_follow_the_clock_and_joiner() {
        let caps = compositor::Compositor::Umbriel.capture();
        let controls = |standing: &Standing| {
            grid(standing, caps, &Focus::default())
                .into_iter()
                .flatten()
                .map(|(at, _)| at)
                .filter(|at| !matches!(at, At::Shot(_) | At::Color))
                .collect::<Vec<_>>()
        };
        let mut standing = Standing {
            path: Some("take.mp4".into()),
            elapsed_secs: Some(0),
            ..Standing::default()
        };
        assert_eq!(controls(&standing), [At::Stop, At::Mark]);
        assert_eq!(status(0, false), "Recording  00:00");
        standing.pausable = true;
        assert_eq!(controls(&standing), [At::Stop, At::Pause, At::Mark]);
        standing.paused = true;
        assert_eq!(controls(&standing), [At::Stop, At::Resume]);
        assert_eq!(status(3723, true), "Paused  1:02:03");
        let saving = Standing {
            path: standing.path,
            ..Standing::default()
        };
        assert!(controls(&saving).is_empty());
    }

    // a press on the audio pill once read and wrote its service in one statement, which waits forever
    #[test]
    fn the_audio_pill_cycles_without_deadlocking() {
        let (done, pressed) = mpsc::channel();

        thread::spawn(move || {
            let before = Chosen::read().0;

            press(Focus::default(), At::Sound);

            done.send((before, Chosen::read().0)).ok();
        });

        let (before, after) = pressed
            .recv_timeout(Duration::from_secs(10))
            .expect("the press deadlocked");

        assert_eq!(after, before.next());
    }
}
