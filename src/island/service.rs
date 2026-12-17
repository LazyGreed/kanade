use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use kanade_runtime::queue::Nudge;
use kanade_runtime::service::Service;
use kanade_runtime::{Keyboard, Monitors};

use crate::sources::sound::interaction::{self, Event as Cue};

use super::activity::{
    Activity, Detail, Frame, Id, Interrupt, Kind, Lifetime, Priority, Scope, Track,
};
use super::arbiter::{self, Arbiter};
use super::command::Command;
use super::fade::{Crossfade, Dissolve};
use super::geometry::{self, Canvas, Hang, Holds, Shape, Sizes, TimePeek};
use super::motion::{Body, CRITICAL, Mode, Spring};
use super::presentation::{
    Content, Input, LauncherStyle, Presentation, Presentations, Prior, Segment, Surface,
};
use super::satellites::{Mark, Satellites};

pub use super::timings::Timings;
#[cfg(test)]
use super::timings::{EXPAND, GRACE, HOVER_DELAY};

mod effect;
mod focus;
mod follow;
mod state;
mod view;

pub use effect::Effect;
pub use focus::NoFocus;
#[cfg(test)]
use focus::focus_to_restore;
use focus::nudge;
use follow::{follow, reaim};

// a left press swells the body this much over its resting size, on a short critical spring
const PRESS_SCALE: f32 = 1.04;
const PRESS: Duration = Duration::from_millis(90);

/*
 * an island opened without a press holds the keyboard until it collapses, so it collapses on
 * its own after this unless the pointer comes onto it. Only keys the open Surface consumes
 * restart it (`attend`): someone typing into a window who missed the island would hold it forever
 */
const HOLD: Duration = Duration::from_secs(5);

/*
 * niri drops toplevel focus when the layer takes the keyboard, and does not put it back when the
 * layer lets go. The restore waits past the next frame, so the keyboard commit has landed, and
 * tries once more in case the first request raced that commit
 */
const RESTORE_AFTER: Duration = Duration::from_millis(80);
const RESTORE_TRIES: u8 = 2;

/*
 * a deadline change nudges listen(), which otherwise sleeps until the next deadline;
 * one pending nudge is enough, since listen() reads every deadline again when it wakes
 */
static NUDGE: LazyLock<Nudge> = LazyLock::new(Nudge::new);

// the one runtime-facing piece of island/: owns the Arbiter and per-monitor Presentation
pub struct IslandService {
    // by monitor name, from the first input or focus on it
    islands: HashMap<String, Island>,

    /*
     * every island not in `islands`: unfocused while niri names the focused output, which it
     * touches, and never raised, so they all show one Frame and morph as one
     */
    untouched: Island,

    arbiter: Arbiter,

    presentations: Presentations,

    // from niri; none while unknown or without niri, which counts every monitor as focused
    focused_output: Option<String>,

    // Confirmed compositor focus, without the remembered output used for navigation.
    confirmed_output: Option<String>,

    // from `retime`, else the defaults
    timings: Timings,
    output_timings: HashMap<String, Timings>,
    layout: &'static str,
    output_layouts: HashMap<String, &'static str>,
    wheel: bool,

    /*
     * a left press's swell, from rest at 1.0; one press at a time, scoped to the monitor holding
     * or settling the swell
     */
    press: Spring<1>,
    pressed_on: Option<String>,

    // from `resize` and `fit`, else the defaults: how large each body grows
    sizes: Sizes,

    // an AutoExpand's Surface open, until it gives the islands back or the user takes them
    auto: Option<Auto>,

    // Offline inspection uses the same policy and motion without starting runtime Services.
    isolated: bool,
    progress: HashMap<Id, Vec<Progress>>,
}

struct Progress {
    serial: u32,
    amount: Spring<1>,
    mode: Mode,
}

fn progress_target(activity: &Activity) -> Option<(u32, u16)> {
    match activity.detail() {
        Detail::Live(job) => job.progress.map(|amount| (job.serial, amount.min(1000))),
        Detail::Volume(volume) => Some((0, u16::from(volume.percent.min(100)) * 10)),
        Detail::Brightness(percent) | Detail::Keyboard(percent) => {
            Some((0, u16::from((*percent).min(100)) * 10))
        }
        _ => None,
    }
}

// what an `Interrupt::AutoExpand` opened, and what it puts back at `until`
#[derive(Debug)]
struct Auto {
    // the island it opened on
    monitor: String,

    until: Instant,

    prior: Prior,

    // the islands that held the keyboard before, so hold it again once restored
    held: Vec<String>,
}

#[derive(Clone)]
struct Pull {
    segment: Segment,
    dragged: bool,
    commit: bool,
}

#[derive(Clone)]
struct DismissDrag {
    visit: u64,
    edge: geometry::Edge,
    distance: f32,
    aligned: bool,
    sampled: Instant,
    velocity: f32,
}

#[derive(Clone, Default)]
struct Island {
    // A selection belongs to one output and survives short interruptions.
    selected: Option<Id>,
    scroll: f32,
    can_browse: bool,

    // the pointer is in the input region and has not pressed Escape, so a press can take focus
    armed: bool,

    // opened without a press (IPC, keybind), so OnDemand never got focus; held until collapse,
    // since niri drops the focus on any switch to OnDemand, even right after a press
    held: bool,

    // Files visits that have seen ordinary pointer or keyboard focus can safely take the keyboard.
    files_focus: Option<u64>,

    // the toplevel focused when the pointer entered, before OnDemand dropped it; none if nothing was
    hover_focus: Option<Option<u64>>,

    // the toplevel focused when this Surface took the keyboard; the outer Option is whether it took one
    stolen: Option<Option<u64>>,

    // focus this once the layer has let the keyboard go, if the user has not focused another toplevel
    restore: Option<Restore>,

    // the pointer is in the input region
    inside: bool,

    /*
     * the visit the island waits on, as `kanade dmenu` does and the first-start tour:
     * neither the hold nor the grace collapses it
     */
    waits: Option<u64>,

    /*
     * the small form a morph took from under the pointer, its area held in the input region until
     * the pointer is over the body it heads for or leaves, so a body growing elsewhere along a side
     * edge (Peek, Tray) never leaves a still pointer out
     */
    under: Option<Shape>,

    // when a collapse to Rest has faded the Surface out, so its freed heap can be trimmed
    release_at: Option<Instant>,
    departure_at: Option<Instant>,
    compact_from: Option<f32>,

    pull: Option<Pull>,
    dismiss: Option<DismissDrag>,
    stretch: Option<Spring<2>>,

    // none until the first morph; each body axis keeps its own position and velocity
    shape: Option<Body>,

    // content follows the body's monotonic phase while geometry may overshoot
    content: Crossfade<Content>,

    // the track the content shows, while it is a Media Activity's, dissolving to each new one
    track: Option<Dissolve<Track>>,

    // The Peek survives the empty part of the crossfade to or from its player.
    media_peek: Option<(Id, Track)>,

    // beside the body, coming out from under it and tucking back
    satellites: Satellites,

    // a Split's segments trading places, from 1 where they stood to 0 where they are now
    swap: Option<Spring<1>>,

    // the segment of the body under the pointer, the one a hover, click or right click acts on
    segment: Segment,

    // what the pointer started: a Peek after the hover delay, or a collapse after the grace
    due: Option<Due>,
}

// a toplevel to focus again after a Surface that took the keyboard collapses
#[derive(Debug, Clone, Copy)]
struct Restore {
    at: Instant,
    id: u64,
    left: u8,
}

// an input the island gives itself at `at`, unless something else happens first
#[derive(Debug, Clone, Copy, PartialEq)]
struct Due {
    at: Instant,
    input: Input,
}

impl Due {
    // still meaningful for the island in this Presentation
    fn applies(self, presentation: Presentation) -> bool {
        matches!(
            (self.input, presentation),
            (
                Input::Hover(_),
                Presentation::Rest | Presentation::Compact | Presentation::Split
            ) | (Input::Unhover, Presentation::Peek | Presentation::Tray(_))
                | (Input::Collapse, Presentation::Expanded(_))
        )
    }
}

impl Service for IslandService {
    fn new() -> Self {
        let timings = Timings::default();

        Self {
            islands: HashMap::new(),
            untouched: Island::default(),
            arbiter: Arbiter::default(),
            presentations: Presentations::default(),
            focused_output: None,
            confirmed_output: None,
            timings,
            output_timings: HashMap::new(),
            layout: "auto",
            output_layouts: HashMap::new(),
            wheel: true,
            press: Spring::new([1.0], timings.motion),
            pressed_on: None,
            sizes: Sizes::default(),
            auto: None,
            isolated: false,
            progress: HashMap::new(),
        }
    }

    const LISTENS: bool = true;

    /*
     * sleeps until the next deadline or a nudge, so an idle island never wakes;
     * a nudge sent between the read and the wait is still queued, so the wait never misses it.
     * A panic here listens again after 5 s: the runtime restarts every Service's listen
     */
    fn listen() {
        let receiver = NUDGE.receiver();

        loop {
            // no deadline waits forever, recv_timeout falls back to recv on overflow
            let wait = Self::read().next_wake().map_or(Duration::MAX, |deadline| {
                deadline.saturating_duration_since(Instant::now())
            });

            if receiver.recv_timeout(wait) != Err(RecvTimeoutError::Timeout) {
                continue;
            }

            let now = Instant::now();

            // Write cannot be made quiet from here, so only write when something falls due
            if Self::read()
                .next_wake()
                .is_some_and(|deadline| deadline <= now)
            {
                Self::write().expire(now);
            }
        }
    }
}

/*
 * the island is the process's: a test that opens a Surface on it, or reads which one is open, shares
 * it with every other, so those take this turn
 */
#[cfg(test)]
pub(crate) static ISLAND_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

// an output to fall back to when niri has reported no focused output
fn fallback_output() -> Option<String> {
    #[cfg(test)]
    {
        None
    }

    #[cfg(not(test))]
    {
        let monitors = Monitors::read();
        if let Some(output) = crate::sources::umbriel::Umbriel::read()
            .seen
            .focused_output
            .clone()
            .filter(|name| monitors.has(name))
        {
            return Some(output);
        }

        monitors.all().first().map(|m| m.name.clone())
    }
}

// the toplevel niri says is focused now, not the last one held across a layer-surface focus
fn focused_toplevel() -> Option<u64> {
    #[cfg(test)]
    {
        None
    }

    #[cfg(not(test))]
    {
        crate::sources::niri::Niri::read()
            .seen
            .windows
            .iter()
            .find(|window| window.is_focused)
            .map(|window| window.id)
    }
}

fn focus_toplevel(id: u64) {
    #[cfg(not(test))]
    {
        let _ = crate::sources::niri::focus_window(id);
    }

    #[cfg(test)]
    {
        let _ = id;
    }
}

// the runtime seam: submodules under service/ stay pure, so anything naming the runtime or the
// rest of Kanade lives here and they call these
impl IslandService {
    fn cue(&self, event: Cue) {
        let volume = crate::config::get().shell.interaction_volume;
        interaction::play(event, volume, self.dnd());
    }

    fn preferences(&mut self, now: Instant) -> bool {
        let config = crate::config::get();
        self.wheel = config.island_wheel;
        let layouts = config
            .outputs
            .keys()
            .filter_map(|name| {
                let layout = config.on(name).island_layout;
                (layout != config.island_layout).then(|| (name.clone(), layout))
            })
            .collect();
        let order = config
            .island_priorities
            .iter()
            .filter_map(|name| Kind::parse(name))
            .collect();
        let changed = self.layout != config.island_layout || self.output_layouts != layouts;
        self.layout = config.island_layout;
        self.output_layouts = layouts;
        let mut reordered = false;
        self.change(|arbiter| reordered = arbiter.set_priorities(order, now));
        changed || reordered
    }
}

pub(super) fn release_visit() {
    kanade_runtime::release_visit();
}

pub(super) fn monitor_covered(monitor: &kanade_runtime::Monitor) -> bool {
    crate::sources::fullscreen::covers(monitor)
}

pub(super) fn banner_active(monitor: &str) -> bool {
    crate::banners::active(monitor)
}

impl IslandService {
    // A directly owned replay, with synthetic focus and no runtime Service reads or focus effects.
    pub(crate) fn for_inspection(timings: Timings, hang: Hang, now: Instant) -> Self {
        let mut island = Self::new();
        island.isolated = true;
        island.timings = timings;
        island.sizes.hang = hang;
        island.set_niri(Some("inspection".into()), false, now);
        island
    }

    /*
     * something outside the island brings a window forward on purpose, as the Launcher's browser
     * does: the focus the island meant to give back would undo it, so it is dropped
     */
    pub fn cancels_restore(&mut self) {
        self.clear_restores();
    }

    // Deadlines run at their own instant, so sampling frequency cannot change a replay.
    pub(crate) fn advance_inspection(&mut self, now: Instant) {
        debug_assert!(self.isolated);
        while let Some(due) = self.next_wake().filter(|due| *due <= now) {
            self.expire(due);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::island::activity::fixture;
    use crate::island::activity::{Detail, Lifetime, Priority, Track, Workspace};
    use crate::island::geometry::{DEFAULT_LARGEST, REST};
    use crate::island::satellites::Mark;

    mod activities;
    mod auto_expand;
    mod commands;
    mod focus_hold;
    mod helpers;
    mod hover_pin;
    mod motion;
    mod preempt;

    use helpers::*;

    #[test]
    fn sync_banners_and_fullscreen_cover_control_feedback_floating() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "island::service::tests::sync_banners_and_fullscreen_cover_child",
                "--nocapture",
            ])
            .env("KANADE_TEST_SYNC_BANNERS", "1")
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn sync_banners_and_fullscreen_cover_child() {
        use crate::banners::{Banner, Banners};
        use crate::sources::fullscreen::Fullscreen;
        use crate::sources::notifications::Urgency;
        use kanade_runtime::{Monitor, service};

        if std::env::var_os("KANADE_TEST_SYNC_BANNERS").is_none() {
            return;
        }

        let cfg = crate::config::Config::default();
        crate::modules::resolve_fixture(&cfg);
        crate::config::install(cfg);

        Monitors::publish(vec![Monitor {
            name: MONITOR.to_owned(),
            width: 1920,
            height: 1080,
        }]);
        service::watch::<Banners>(|| {
            let mut island = IslandService::write();
            if !island.sync_banners(Instant::now()) {
                island.quiet();
            }
        });

        let now = Instant::now();
        let feedback = fixture::shown(
            Id::new(Kind::Volume, "default"),
            Priority::Feedback,
            Duration::from_secs(30),
        );
        let frame = Frame {
            primary: Some(feedback.clone()),
            satellites: Vec::new(),
            overflow: 0,
        };

        IslandService::write().set_niri(Some(MONITOR.to_owned()), false, now);
        IslandService::write().post(feedback, now);
        assert!(!IslandService::read().floats(MONITOR, &frame));
        assert_eq!(
            IslandService::read().presentation(MONITOR),
            Presentation::Compact
        );

        let banner = Banner {
            id: 42,
            version: 1,
            toast: Default::default(),
            urgency: Urgency::Critical,
            default: false,
            actions: Vec::new(),
            reply: None,
            history: true,
            bypass_dnd: true,
            timeout: None,
        };

        Banners::write().arrive(banner, false, now);
        service::derive();
        assert!(crate::banners::active(MONITOR));
        assert!(IslandService::read().floats(MONITOR, &frame));
        assert_eq!(
            IslandService::read().presentation(MONITOR),
            Presentation::Rest
        );

        // Fullscreen covering MONITOR keeps the Layer::Top banner beneath it, so OSD must not float.
        Fullscreen::write().shown.insert(
            MONITOR.to_owned(),
            crate::sources::niri::Showing {
                app_id: Some(String::from("game")),
                tile: (1920.0, 1080.0),
                fullscreen: true,
            },
        );
        assert!(IslandService::write().sync_banners(Instant::now()));
        assert!(!IslandService::read().floats(MONITOR, &frame));
        assert_eq!(
            IslandService::read().presentation(MONITOR),
            Presentation::Compact
        );

        // Clear fullscreen, then close the banner: banner arrival/clearance restores via derive().
        Fullscreen::write().shown.clear();
        assert!(IslandService::write().sync_banners(Instant::now()));
        assert!(IslandService::read().floats(MONITOR, &frame));
        assert_eq!(
            IslandService::read().presentation(MONITOR),
            Presentation::Rest
        );

        Banners::write().close(42, Instant::now());
        service::derive();
        assert!(!crate::banners::active(MONITOR));
        assert!(!IslandService::read().floats(MONITOR, &frame));
        assert_eq!(
            IslandService::read().presentation(MONITOR),
            Presentation::Compact
        );
    }
}
