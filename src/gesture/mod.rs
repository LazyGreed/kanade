//! The gesture launcher: `kanade gesture` covers the focused output with a
//! layer that takes the pointer, the user draws one stroke with the left button held, and on
//! release the stroke is matched against the recorded gestures (`recognizer`, `store`); a match
//! runs the Kanade verb the config maps it to (`gestures.<name>`), nothing else.
//!
//! The overlay is a grab, so it always lets go: Escape, a right click, the end of the stroke, the
//! timeout of `TIMEOUT` and the session locking each close it, and closing hands the pointer and
//! the keyboard back before the trail has faded.

use std::mem;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::service::{self, Service};
use kanade_runtime::{
    Button, Canvas, Cap, Center, Cursor, Full, IpcReply, Key, Keyboard, Layer, LayerWindow,
    Monitor, Monitors, MutexExt, Parent, Path, Point as Pointer, Rectangle, Shape, Stack, Start,
    Text, Widget, Zone, request_frame,
};

use crate::cli::{self, Call, Reply};
use crate::config;
use crate::island::command::Command;
use crate::island::motion::Mode as Motion;
use crate::lock;
use crate::sources::live;
use crate::sources::niri::Niri;
use crate::theme;

mod recognizer;
mod store;
mod workspace;

use recognizer::{Outcome, Point, Template};

pub use store::{NAME_RULE, valid_name};

// how long the overlay waits for a stroke to end, from its opening or, recording, from the last one
const TIMEOUT: Duration = Duration::from_secs(8);

// how long the trail takes to fade once the stroke is over
const FADE: Duration = Duration::from_millis(350);

// a point nearer than this to the last one is not kept; a stroke keeps at most `MOST_POINTS`
const STEP: f32 = 2.0;
const MOST_POINTS: usize = 4096;

// a verb in the config is no longer than this
const LONGEST_VERB: usize = 200;

// the trail's widths, its colors in the theme
const GLOW_WIDTH: f32 = 16.0;
const CORE_WIDTH: f32 = 4.0;

// Full emphasis at the slow-swipe threshold. A flick can finish sooner.
const SWIPE_COMMIT: f32 = 60.0;
// how far the preview label follows the finger, as a share of the swipe delta
const PREVIEW_FOLLOW: f64 = 0.5;

// what a verb asks of the gesture launcher
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    // open the overlay to draw, or close it when it is open
    Draw,
    Trigger(String),
    Record(String),
    Forget(String),
    List,
}

impl Request {
    pub fn parse(arguments: &[&str]) -> Option<Request> {
        match arguments {
            [] => Some(Request::Draw),
            ["trigger", name] if valid_name(name) => Some(Request::Trigger((*name).to_owned())),
            ["record", name] if valid_name(name) => Some(Request::Record((*name).to_owned())),
            ["forget", name] if valid_name(name) => Some(Request::Forget((*name).to_owned())),
            ["list"] => Some(Request::List),
            _ => None,
        }
    }
}

/*
 * the words of a config's verb, if a gesture may run it: the verbs that act on the
 * shell or the session's state, from an allow-list, so a verb added to the CLI later is refused
 * until named here. Not those that run a program, type or press into a window, sign in, wait on
 * the user or end the session. The two workspace actions are gesture-only.
 */
pub fn check(verb: &str) -> Result<Vec<String>, String> {
    if verb.chars().count() > LONGEST_VERB {
        return Err(format!("at most {LONGEST_VERB} characters"));
    }

    let words: Vec<&str> = verb.split_whitespace().collect();

    if words.is_empty() {
        return Err(String::from(
            "expected a Kanade verb, like \"island collapse\"",
        ));
    }

    if matches!(words.as_slice(), ["workspace", "next" | "previous"]) {
        return Ok(words.into_iter().map(str::to_owned).collect());
    }

    let (_, call) = cli::parse(&words)
        .map_err(|_| String::from("not a Kanade verb; `kanade help` lists them"))?;

    match call {
        Call::Dmenu(_) | Call::PickColor | Call::Gesture(_) => {
            Err(String::from("waits on you, which a gesture cannot"))
        }
        Call::Session(req) if req.is_ending() => {
            Err(String::from("ends the session, which a gesture does not"))
        }
        Call::Island(Command::PeekDown | Command::PeekUp) => {
            Err(String::from("a hold, which a gesture cannot keep"))
        }
        Call::Island(_)
        | Call::Timer(_)
        | Call::ClearNotifications
        | Call::ClearClipboard
        | Call::Screenshot(_)
        | Call::Cast(_)
        | Call::Caffeine(_)
        | Call::NightLight(_)
        | Call::Focus(_)
        | Call::Dnd(_)
        | Call::Battery(_)
        | Call::Media(_)
        | Call::Wifi(_)
        | Call::Bluetooth(_)
        | Call::PowerProfile(_)
        | Call::Brightness(_)
        | Call::Volume(_)
        | Call::Wallpaper(_)
        | Call::Weather(_)
        | Call::Osd(_)
        | Call::Lock
        | Call::Session(_)
        | Call::Settings(_)
        | Call::CloseSettings => Ok(words.into_iter().map(str::to_owned).collect()),
        _ => Err(String::from(
            "not a verb a gesture may run; `kanade help` lists the rest",
        )),
    }
}

#[derive(Default)]
pub struct Gesture {
    phase: Phase,
    ticket: u64,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Drawing(Drawing),
    Fading(Fading),
    Workspace {
        monitor: String,
        index: u32,
        since: Instant,
        origin: Option<Preview>,
        committed: bool,
    },
    Preview(Preview),
}

struct Drawing {
    monitor: String,

    // the timeout that closes this opening, or this stroke of a recording
    ticket: u64,
    mode: Mode,
    templates: Vec<Template>,
    stroke: Vec<Point>,
    pressed: bool,
}

enum Mode {
    Run,

    // the gesture's normalized strokes so far
    Record {
        name: String,
        taken: Vec<Vec<Point>>,
    },
}

struct Fading {
    monitor: String,
    stroke: Vec<Point>,
    from: Instant,
    until: Instant,
}

// a workspace swipe still under the fingers, before it settles or reverts
#[derive(Default)]
struct Preview {
    contents: String,
    monitor: String,
    index: u32,
    dx: f64,
    dy: f64,
}

impl Preview {
    // the delta along the dominant axis, which the label follows
    fn travel(&self) -> f64 {
        if self.dx.abs() >= self.dy.abs() {
            self.dx
        } else {
            self.dy
        }
    }

    fn offset(&self) -> (f32, f32) {
        let follow = (self.travel() * PREVIEW_FOLLOW / 44.).tanh() as f32 * 44.;
        if self.dx.abs() >= self.dy.abs() {
            (follow, 0.)
        } else {
            (0., follow)
        }
    }

    fn progress(&self) -> f32 {
        (self.travel().abs() as f32 / SWIPE_COMMIT).clamp(0.0, 1.0)
    }
}

fn swipe_direction(dx: f64, dy: f64) -> &'static str {
    if dx.abs() >= dy.abs() {
        if dx < 0.0 {
            "swipe-left"
        } else {
            "swipe-right"
        }
    } else if dy < 0.0 {
        "swipe-up"
    } else {
        "swipe-down"
    }
}

// the direction a configured swipe maps to, when that action is a workspace switch
fn workspace_direction(name: &str) -> Option<bool> {
    match check(config::get().gestures.get(name)?).ok()?.as_slice() {
        [verb, direction] if verb == "workspace" => Some(direction == "next"),
        _ => None,
    }
}

impl Service for Gesture {
    fn new() -> Self {
        Self::default()
    }

    // written only by input and the timeout
    fn listen() {}
}

// the client of `gesture record`, which waits for the recording to end
static REPLY: Mutex<Option<IpcReply>> = Mutex::new(None);

fn answer(reply: &Reply) {
    if let Some(waiting) = REPLY.locked().take() {
        waiting.send(&reply.encode());
    }
}

pub fn spawn() {
    kanade_runtime::on_pointer_gesture(|name, dx, dy| match name {
        "swipe" => swipe(dx, dy),
        "swipe-cancel" => clear_preview(),
        name => {
            // a workspace switch settles the preview itself, or clears it on failure
            let settles = workspace_direction(name).is_some();
            if !settles {
                clear_preview();
            }
            if config::get().gestures.contains_key(name)
                && let Err(why) = trigger(name)
            {
                if settles {
                    clear_preview();
                }
                if !lock::holds() && !drawing() {
                    live::gesture(name, &why);
                }
            }
        }
    });

    // a lock closes the overlay, whatever it was doing
    service::watch::<lock::Said>(on_lock);
}

fn on_lock() {
    if lock::holds() {
        cancel(None, "the session is locked");
    }
}

// All requests except recording answer at once.
pub fn run(request: Request) -> Reply {
    match request {
        Request::Draw => {
            if drawing() {
                cancel(None, "cancelled");
                return Reply::Done(String::new());
            }

            match start(Mode::Run) {
                Ok(()) => Reply::Done(String::new()),
                Err(why) => Reply::Refused(why),
            }
        }
        Request::Trigger(name) => match trigger(&name) {
            Ok(()) => Reply::Done(String::new()),
            Err(why) => Reply::Refused(why),
        },
        Request::Forget(name) => match store::load() {
            Ok(mut recorded) => {
                if !recorded.forget(&name) {
                    return Reply::Refused(format!("no gesture named {name}"));
                }

                match store::save(&recorded) {
                    Ok(()) => Reply::Done(String::new()),
                    Err(why) => Reply::Refused(why),
                }
            }
            Err(why) => Reply::Refused(why),
        },
        Request::List => match store::load() {
            Ok(recorded) => {
                let config = config::get();
                let lines: Vec<String> = recorded
                    .names()
                    .map(|name| match config.gestures.get(name) {
                        Some(verb) => format!("{name}  {verb}"),
                        None => format!("{name}  (no action; set gestures.{name} in the config)"),
                    })
                    .collect();

                Reply::Done(lines.join("\n"))
            }
            Err(why) => Reply::Refused(why),
        },
        // `answer` keeps this waiting
        Request::Record(_) => Reply::Refused(String::from("answered later, not by `run`")),
    }
}

// `kanade gesture record <name>`: answers when the third stroke is stored, or the overlay closes
pub fn record(name: String, reply: IpcReply) {
    let mut waiting = REPLY.locked();

    // the first recording keeps its client
    if waiting.is_some() {
        reply.send(&Reply::Refused(String::from("a gesture is being recorded")).encode());
        return;
    }

    *waiting = Some(reply);
    drop(waiting);

    let mode = Mode::Record {
        name,
        taken: Vec::new(),
    };

    if let Err(why) = start(mode) {
        answer(&Reply::Refused(why));
    }
}

fn drawing() -> bool {
    matches!(Gesture::read().phase, Phase::Drawing(_))
}

// the destination follows the finger while a mapped workspace swipe is under way
fn swipe(dx: f64, dy: f64) {
    let target = (!lock::holds()
        && !drawing()
        && dx.is_finite()
        && dy.is_finite()
        && dx.abs().max(dy.abs()) > 0.
        && dx.abs().max(dy.abs()) >= 1.5 * dx.abs().min(dy.abs()))
    .then(|| workspace_direction(swipe_direction(dx, dy)))
    .flatten()
    .and_then(workspace::preview)
    .map(|(monitor, index, contents)| Preview {
        contents,
        monitor,
        index,
        dx,
        dy,
    });
    set_preview(target);
}

fn clear_preview() {
    set_preview(None);
}

fn set_preview(preview: Option<Preview>) {
    let mut gesture = Gesture::write();
    if gesture.phase.update_preview(preview) {
        gesture.ticket += 1;
    } else {
        gesture.quiet();
    }
}

impl Phase {
    fn update_preview(&mut self, preview: Option<Preview>) -> bool {
        match (self, preview) {
            (Phase::Drawing(_), _) => return false,
            (phase, Some(preview)) => *phase = Phase::Preview(preview),
            (phase, None) if matches!(phase, Phase::Preview(_)) => {
                if let Phase::Preview(preview) = mem::take(phase) {
                    *phase = Phase::Workspace {
                        monitor: preview.monitor.clone(),
                        index: preview.index,
                        since: Instant::now(),
                        origin: Some(preview),
                        committed: false,
                    };
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        true
    }
}

// New input invalidates older workers, even for the same workspace.
fn switch_ticket() -> Result<u64, String> {
    let mut gesture = Gesture::write();
    gesture.quiet();
    if matches!(gesture.phase, Phase::Drawing(_)) {
        return Err("a gesture is being drawn".into());
    }
    gesture.ticket += 1;
    Ok(gesture.ticket)
}

fn preview_clear(ticket: u64) {
    let mut gesture = Gesture::write();
    if gesture.ticket != ticket || !gesture.phase.update_preview(None) {
        gesture.quiet();
    }
}

// the output the user is on, else the first one
fn target() -> Option<String> {
    let monitors = Monitors::read();

    Niri::read()
        .seen
        .focused_output
        .clone()
        .filter(|name| monitors.has(name))
        .or_else(|| monitors.all().first().map(|monitor| monitor.name.clone()))
}

fn start(mode: Mode) -> Result<(), String> {
    if lock::holds() {
        return Err(String::from("the session is locked"));
    }

    let recorded = store::load()?;

    if matches!(mode, Mode::Run) && recorded.templates().is_empty() {
        return Err(String::from(
            "no gesture is recorded; run `kanade gesture record <name>`",
        ));
    }

    let monitor = target().ok_or("no output to draw on")?;
    let mut gesture = Gesture::write();

    if matches!(gesture.phase, Phase::Drawing(_)) {
        gesture.quiet();

        return Err(String::from("a gesture is being drawn"));
    }

    gesture.ticket += 1;

    let ticket = gesture.ticket;

    gesture.phase = Phase::Drawing(Drawing {
        monitor,
        ticket,
        mode,
        templates: recorded.templates().to_vec(),
        stroke: Vec::new(),
        pressed: false,
    });

    drop(gesture);
    expire(ticket);

    Ok(())
}

// closes the opening or stroke of `ticket` after `TIMEOUT`; closes it now when no timer can run
fn expire(ticket: u64) {
    let spawned = thread::Builder::new()
        .name(String::from("gesture-timeout"))
        .spawn(move || {
            thread::sleep(TIMEOUT);
            cancel(Some(ticket), "timed out");
        });

    if let Err(error) = spawned {
        eprintln!("gesture: no timeout: {error}");
        cancel(Some(ticket), "no timeout");
    }
}

fn fade_length(config: &config::Config) -> Duration {
    config
        .animation_timings()
        .for_motion(config.animation_duration(FADE))
}

impl Fading {
    fn level(&self, now: Instant) -> Option<f32> {
        if now >= self.until {
            return None;
        }
        let length = self.until.duration_since(self.from);
        let left = self.until.duration_since(now);
        Some(left.as_secs_f32() / length.as_secs_f32().max(f32::EPSILON))
    }
}

const WORKSPACE_HOLD: Duration = Duration::from_millis(450);

// The switch worker wakes the view once the stationary label can fade.
fn settle(ticket: u64, monitor: String, index: u32) {
    let mut gesture = Gesture::write();
    if gesture.ticket != ticket || lock::holds() || matches!(gesture.phase, Phase::Drawing(_)) {
        gesture.quiet();
        return;
    }
    let origin = match mem::take(&mut gesture.phase) {
        Phase::Preview(p) if p.monitor == monitor && p.index == index => Some(p),
        _ => None,
    };
    let since = Instant::now();
    gesture.phase = Phase::Workspace {
        monitor,
        index,
        since,
        origin,
        committed: true,
    };
    drop(gesture);
    thread::sleep(WORKSPACE_HOLD);
    let mut gesture = Gesture::write();
    if !matches!(gesture.phase, Phase::Workspace { since: start, .. } if start == since) {
        gesture.quiet();
    }
}

fn remaining(elapsed: Duration, duration: Duration) -> f32 {
    if elapsed >= duration {
        return 0.;
    }
    (1. - elapsed.as_secs_f32() / duration.as_secs_f32()).powi(3)
}

fn workspace_badge(index: u32, contents: &str, level: f32, x: f32, y: f32) -> Rectangle {
    let label = if contents.is_empty() {
        format!("Workspace {index}")
    } else {
        format!("Workspace {index} · {contents}")
    };
    let roles = theme::island();
    Rectangle::new()
        .width(Parent)
        .height(Parent)
        .padding(56.0)
        .align_child(Center, Start)
        .child(
            Rectangle::new()
                .width(if contents.is_empty() { 200.0 } else { 320.0 })
                .height(40.0)
                .clip()
                .radius(theme::radius::ROW)
                .fill(roles.surface)
                .opacity(level)
                .translate(x, y)
                .align_child(Center, Center)
                .child(
                    Text::new(label)
                        .size(theme::text::BODY)
                        .weight(theme::text::MEDIUM)
                        .color(roles.on_surface),
                ),
        )
}

// the overlay stops taking input at once and shows the stroke fading out
fn fade(phase: &mut Phase, stroke: Vec<Point>) {
    if let Phase::Drawing(drawing) = mem::take(phase) {
        let now = Instant::now();

        *phase = Phase::Fading(Fading {
            monitor: drawing.monitor,
            stroke,
            from: now,
            until: now + fade_length(&config::get()),
        });
    }
}

// closes the overlay if it is open (and, with `only`, still on that timeout); a recording then fails
fn cancel(only: Option<u64>, why: &str) {
    let mut gesture = Gesture::write();

    if only.is_none() && !matches!(gesture.phase, Phase::Drawing(_)) {
        gesture.ticket += 1;
        gesture.phase = Phase::Idle;
        return;
    }

    let drawn = match &mut gesture.phase {
        Phase::Drawing(drawing) if only.is_none_or(|ticket| ticket == drawing.ticket) => {
            mem::take(&mut drawing.stroke)
        }
        _ => {
            gesture.quiet();
            return;
        }
    };

    fade(&mut gesture.phase, drawn);
    drop(gesture);
    answer(&Reply::Refused(why.to_owned()));
}

fn key_press(key: Key) {
    if key == Key::Escape {
        cancel(None, "cancelled");
    }
}

fn click(button: Button) {
    if button == Button::Right {
        cancel(None, "cancelled");
    }
}

fn hold(down: bool) {
    if down {
        press();
    } else {
        release();
    }
}

// a new stroke; one still going on is dropped
fn press() {
    let mut gesture = Gesture::write();

    match &mut gesture.phase {
        Phase::Drawing(drawing) => {
            drawing.pressed = true;
            drawing.stroke.clear();
        }
        _ => gesture.quiet(),
    }
}

fn drag(at: Pointer) {
    let mut gesture = Gesture::write();

    let kept = match &mut gesture.phase {
        Phase::Drawing(drawing) if drawing.pressed && drawing.stroke.len() < MOST_POINTS => {
            let point = Point::new(at.x, at.y);

            if drawing
                .stroke
                .last()
                .is_none_or(|last| (last.x - point.x).hypot(last.y - point.y) >= STEP)
            {
                drawing.stroke.push(point);
                true
            } else {
                false
            }
        }
        _ => false,
    };

    if !kept {
        gesture.quiet();
    }
}

// what became of a stroke drawn to run a gesture
enum Verdict {
    Match(String),
    Unknown,
    Ambiguous,
}

// what a stroke that ended leads to
enum Next {
    Act(Verdict),

    // a recording wants more strokes, or this one again
    Again,
    Store(String, Vec<Vec<Point>>),
}

// the stroke is over: recognized and closed, or stored and closed after the third of a recording
fn release() {
    let mut gesture = Gesture::write();

    let Phase::Drawing(drawing) = &mut gesture.phase else {
        gesture.quiet();
        return;
    };

    if !drawing.pressed {
        gesture.quiet();
        return;
    }

    drawing.pressed = false;

    let drawn = mem::take(&mut drawing.stroke);
    let normalized = recognizer::normalize(&drawn);

    let next = match &mut drawing.mode {
        Mode::Run => Next::Act(match normalized {
            Some(stroke) => match recognizer::recognize(&stroke, &drawing.templates) {
                Outcome::Match { name, .. } => Verdict::Match(name.to_owned()),
                Outcome::Ambiguous => Verdict::Ambiguous,
                Outcome::Unknown => Verdict::Unknown,
            },
            // too short to mean anything
            None => Verdict::Unknown,
        }),
        Mode::Record { name, taken } => match normalized {
            // drawn again
            None => Next::Again,
            Some(stroke) => {
                taken.push(stroke);

                if taken.len() < store::STROKES {
                    Next::Again
                } else {
                    Next::Store(mem::take(name), mem::take(taken))
                }
            }
        },
    };

    match next {
        Next::Again => {
            let ticket = renew(&mut gesture);

            drop(gesture);
            expire(ticket);
        }
        Next::Act(verdict) => {
            fade(&mut gesture.phase, drawn);
            drop(gesture);
            act(verdict);
        }
        Next::Store(name, strokes) => {
            fade(&mut gesture.phase, drawn);
            drop(gesture);
            recorded(&name, strokes);
        }
    }
}

// a new timeout for the recording going on, which the old one no longer closes
fn renew(gesture: &mut Gesture) -> u64 {
    gesture.ticket += 1;

    let ticket = gesture.ticket;

    if let Phase::Drawing(drawing) = &mut gesture.phase {
        drawing.ticket = ticket;
    }

    ticket
}

// the third stroke is in: kept in the state file, and the client told
fn recorded(name: &str, strokes: Vec<Vec<Point>>) {
    let saved = store::load().and_then(|mut recorded| {
        recorded.record(name, strokes)?;
        store::save(&recorded)
    });

    answer(&match saved {
        Ok(()) if config::get().gestures.contains_key(name) => {
            Reply::Done(format!("recorded {name}"))
        }
        Ok(()) => Reply::Done(format!(
            "recorded {name}; give it an action with gestures.{name} in your config"
        )),
        Err(why) => Reply::Refused(why),
    });
}

fn trigger(name: &str) -> Result<(), String> {
    if drawing() {
        return Err(String::from("a gesture is being drawn"));
    }
    dispatch(name)
}

fn action(verb: Option<&str>, locked: bool) -> Result<Vec<String>, String> {
    if locked {
        return Err(String::from("the session is locked"));
    }
    check(verb.ok_or("no action in the config")?)
}

fn act(verdict: Verdict) {
    let name = match verdict {
        Verdict::Unknown => return live::gesture("No gesture", "not recognized"),
        Verdict::Ambiguous => return live::gesture("No gesture", "too close to another"),
        Verdict::Match(name) => name,
    };

    if let Err(why) = dispatch(&name)
        && !lock::holds()
    {
        live::gesture(&name, &why);
    }
}

fn dispatch(name: &str) -> Result<(), String> {
    let config = config::get();
    let words = action(config.gestures.get(name).map(String::as_str), lock::holds())?;
    if words[0] == "workspace" {
        return workspace::switch(name, words[1] == "next");
    }

    /*
     * through the shell's own socket, the same path as the CLI: the verb is parsed and
     * its Module checked again there. On a thread, as the draw thread answers it
     */
    let spawned = thread::Builder::new()
        .name(String::from("gesture-verb"))
        .spawn({
            let name = name.to_owned();

            move || match cli::call(&words) {
                Ok(Reply::Done(_)) => {}
                Ok(Reply::Refused(why) | Reply::Unknown(why)) | Err(why) => {
                    live::gesture(&name, &why)
                }
            }
        });

    spawned.map(|_| ()).map_err(|error| error.to_string())
}

/*
 * one window on every output, drawn only on the one the stroke is for. Hidden it attaches no
 * buffer; closing it hands back the keyboard and stops its input at once, while the trail fades
 */
pub fn window(monitor: &Monitor) -> LayerWindow {
    let now = Instant::now();
    let reduced = config::get().island.motion == Motion::Reduced;

    let base = LayerWindow::new()
        .width(Full)
        .height(Full)
        .layer(Layer::Overlay)
        .space(Zone::Ignore)
        .namespace("kanade-gesture");

    let shown = {
        let gesture = Gesture::read();

        match &gesture.phase {
            Phase::Workspace {
                monitor: output,
                index,
                since,
                origin,
                committed,
            } if *output == monitor.name && !lock::holds() => {
                let elapsed = now.saturating_duration_since(*since);
                let response = config::get()
                    .animation_timings()
                    .surface_change
                    .min(WORKSPACE_HOLD);
                let left = if reduced || origin.is_none() {
                    0.
                } else {
                    remaining(elapsed, response)
                };
                let level = if !committed {
                    0.
                } else if elapsed < WORKSPACE_HOLD {
                    1.
                } else if reduced {
                    0.
                } else {
                    remaining(elapsed - WORKSPACE_HOLD, fade_length(&config::get()))
                };
                if left > 0. || level > 0. {
                    if left > 0. || elapsed >= WORKSPACE_HOLD {
                        request_frame();
                    }
                    let (x, y) = origin.as_ref().map(Preview::offset).unwrap_or_default();
                    let start = origin.as_ref().map_or(1., |p| 0.35 + 0.65 * p.progress());
                    let contents = origin.as_ref().map_or("", |p| p.contents.as_str());
                    return base.click_through().child(workspace_badge(
                        *index,
                        contents,
                        level + (start - level) * left,
                        x * left,
                        y * left,
                    ));
                }
                None
            }
            Phase::Preview(preview) if preview.monitor == monitor.name && !lock::holds() => {
                let level = if reduced {
                    1.
                } else {
                    0.35 + 0.65 * preview.progress()
                };
                let (x, y) = if reduced { (0., 0.) } else { preview.offset() };
                return base.click_through().child(workspace_badge(
                    preview.index,
                    &preview.contents,
                    level,
                    x,
                    y,
                ));
            }
            Phase::Drawing(drawing) if drawing.monitor == monitor.name => {
                Some((drawing.stroke.clone(), 1.0, Some(hint(drawing))))
            }
            Phase::Fading(fading) if fading.monitor == monitor.name => {
                fading.level(now).map(|level| {
                    request_frame();
                    (fading.stroke.clone(), level, None)
                })
            }
            _ => None,
        }
    };

    let Some((stroke, level, hint)) = shown else {
        return base
            .visible(false)
            .click_through()
            .child(Rectangle::new().width(Parent).height(Parent));
    };

    let open = hint.is_some();
    let root = Rectangle::new()
        .width(Parent)
        .height(Parent)
        .cursor(Cursor::Crosshair)
        .on_hold(hold)
        .on_drag(drag)
        .on_click(click)
        .child(scene(&stroke, level, reduced, hint));

    if open {
        base.keyboard(Keyboard::Exclusive)
            .on_key(key_press)
            .child(root)
    } else {
        base.click_through().child(root)
    }
}

fn hint(drawing: &Drawing) -> String {
    match &drawing.mode {
        Mode::Run => String::from("Draw a gesture. Esc or right click cancels"),
        Mode::Record { name, taken } => format!(
            "Draw {name}, stroke {} of {}. Esc cancels",
            taken.len() + 1,
            store::STROKES
        ),
    }
}

// the scrim, the trail and the hint, in the order they stack
fn scene(stroke: &[Point], level: f32, reduced: bool, hint: Option<String>) -> Stack {
    let trace = || {
        let mut points = stroke.iter();
        let first = points.next().copied().unwrap_or_default();

        points.fold(Path::new().move_to(first.x, first.y), |path, point| {
            path.line_to(point.x, point.y)
        })
    };

    let mut shapes: Vec<Box<dyn Shape>> = Vec::new();

    if stroke.len() >= 2 {
        // reduced motion keeps the plain line
        if !reduced {
            shapes.push(Box::new(
                trace()
                    .stroke(GLOW_WIDTH, theme::GESTURE_GLOW)
                    .cap(Cap::Round)
                    .opacity(level),
            ));
        }

        shapes.push(Box::new(
            trace()
                .stroke(CORE_WIDTH, theme::GESTURE_CORE)
                .cap(Cap::Round)
                .opacity(level),
        ));
    }

    let mut layers: Vec<Box<dyn Widget>> = vec![
        Box::new(
            Rectangle::new()
                .width(Parent)
                .height(Parent)
                .fill(theme::GESTURE_SCRIM)
                .opacity(level),
        ),
        Box::new(Canvas::new().width(Parent).height(Parent).shapes(shapes)),
    ];

    if let Some(hint) = hint {
        layers.push(Box::new(
            Rectangle::new()
                .width(Parent)
                .height(Parent)
                .padding(56.0)
                .align_child(Center, Start)
                .child(
                    Text::new(hint)
                        .size(theme::text::TITLE)
                        .color(theme::GESTURE_TEXT)
                        .weight(theme::text::MEDIUM),
                ),
        ));
    }

    Stack::new(layers)
}

#[cfg(test)]
mod tests {
    use super::{
        Drawing, Duration, Fading, Instant, Mode, Motion, Phase, Preview, Request, action, check,
        config, fade_length, swipe_direction,
    };

    #[test]
    fn trail_fade_scales_with_speed_and_settles_at_the_deadline() {
        let from = Instant::now();
        let mut config = config::Config::default();
        for (speed, normal, reduced) in [(50, 700, 160), (100, 350, 80), (200, 175, 40)] {
            config.animation_speed = speed;
            for (motion, millis) in [(Motion::Spring, normal), (Motion::Reduced, reduced)] {
                config.island.motion = motion;
                let length = Duration::from_millis(millis);
                let fading = Fading {
                    monitor: String::new(),
                    stroke: Vec::new(),
                    from,
                    until: from + fade_length(&config),
                };
                assert_eq!(fading.level(from), Some(1.0));
                assert_eq!(fading.level(from + length / 2), Some(0.5));
                assert_eq!(fading.level(from + length), None);
            }
        }
    }

    #[test]
    fn workspace_swipe_and_cancel_preserve_an_active_recording() {
        let mut phase = Phase::Drawing(Drawing {
            monitor: "DP-1".into(),
            ticket: 7,
            mode: Mode::Record {
                name: "circle".into(),
                taken: Vec::new(),
            },
            templates: Vec::new(),
            stroke: Vec::new(),
            pressed: false,
        });
        assert!(!phase.update_preview(Some(Preview {
            monitor: "DP-1".into(),
            index: 2,
            dx: 70.,
            dy: 0.,
            ..Default::default()
        })));
        assert!(!phase.update_preview(None));
        assert!(matches!(
            phase,
            Phase::Drawing(Drawing {
                ticket: 7,
                mode: Mode::Record { .. },
                ..
            })
        ));
    }

    #[test]
    fn a_swipe_preview_follows_its_dominant_axis_and_fills_at_the_commit() {
        let preview = |dx, dy| Preview {
            monitor: String::new(),
            index: 2,
            dx,
            dy,
            ..Default::default()
        };
        assert_eq!(swipe_direction(10., 20.), "swipe-down");
        assert_eq!(swipe_direction(-30., 20.), "swipe-left");
        assert_eq!(preview(30., 0.).progress(), 0.5);
        assert_eq!(preview(0., -90.).progress(), 1.0);
        assert_eq!(preview(15., 0.).travel(), 15.0);
        assert_eq!(preview(0., 15.).travel(), 15.0);
    }

    #[test]
    fn cancelling_retains_the_pose_and_new_input_interrupts_the_return() {
        let mut phase = Phase::Preview(Preview {
            dx: 10000.,
            ..Default::default()
        });
        assert!(phase.update_preview(None));
        let Phase::Workspace {
            origin: Some(ref p),
            committed: false,
            ..
        } = phase
        else {
            panic!()
        };
        assert_eq!(p.offset(), (44., 0.));
        let duration = Duration::from_millis(180);
        assert_eq!(super::remaining(Duration::ZERO, duration), 1.);
        assert_eq!(super::remaining(duration / 2, duration), 0.125);
        assert_eq!(super::remaining(duration, duration), 0.);
        assert_eq!(super::remaining(Duration::ZERO, Duration::ZERO), 0.);
        assert!(phase.update_preview(Some(Preview {
            dy: -30.,
            ..Default::default()
        })));
        assert!(matches!(phase, Phase::Preview(p) if p.offset().1 < 0.));
    }

    #[test]
    fn trigger_requires_one_valid_name_and_an_unlocked_mapping() {
        assert_eq!(
            Request::parse(&["trigger", "swipe-left"]),
            Some(Request::Trigger("swipe-left".into()))
        );
        assert_eq!(Request::parse(&["trigger"]), None);
        assert_eq!(Request::parse(&["trigger", "bad name"]), None);
        assert_eq!(Request::parse(&["trigger", "one", "two"]), None);
        assert_eq!(Request::parse(&[]), Some(Request::Draw));
        assert_eq!(
            action(Some("island collapse"), false).unwrap(),
            ["island", "collapse"]
        );
        for direction in ["next", "previous"] {
            let verb = format!("workspace  {direction}");
            assert_eq!(
                action(Some(&verb), false).unwrap(),
                ["workspace", direction]
            );
            assert!(action(Some(&verb), true).is_err());
        }
        for verb in ["workspace", "workspace move", "workspace next 2"] {
            assert!(check(verb).is_err());
        }
        assert!(action(None, false).is_err());
        assert!(action(Some("island collapse"), true).is_err());
        assert!(action(Some("gesture trigger swipe-left"), false).is_err());
    }

    // the verbs a gesture may run are named, so none that types, runs a program, waits or ends
    // the session gets through, nor one the CLI gains later
    #[test]
    fn a_gesture_runs_only_the_verbs_it_names() {
        for verb in [
            "island collapse",
            "launcher open",
            "lock",
            "notifications dnd toggle",
        ] {
            assert!(check(verb).is_ok(), "{verb}");
        }

        for verb in [
            "",
            "   ",
            "dmenu",
            "capture color",
            "gesture",
            "gesture record x",
            "activity run x",
            "activity hook x",
            "ui type hello",
            "ui key Return",
            "ui press result#1",
            "session logout",
            "session poweroff",
            "peek down",
            "peek up",
            "no-such-verb",
        ] {
            assert!(check(verb).is_err(), "{verb}");
        }

        assert!(check(&"island collapse ".repeat(40)).is_err());
    }
}
