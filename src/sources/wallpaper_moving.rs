//! A moving wallpaper: an animated GIF or APNG, or a video, the shell draws itself, on a
//! window of its own on each output. awww stays the renderer of every still: it is asked for the same
//! file as before, Kanade paints over it, and a file that is not drawn leaves awww's picture where it
//! was. So the palette, the hooks and the lock screen's backdrop all read the one file
//! awww was given, whichever draws it.
//!
//! What a file is comes from its bytes, never its name, and only with `wallpaper.moving` on. A file
//! past the caps, one that is not moving, or one that fails to decode shows as awww drew it; the
//! last says so once, and never names the path. A video is decoded by the local ffmpeg from the file
//! alone into raw RGBA frames on a pipe: one argument per word, never a shell, and no picture
//! encoded.
//!
//! The file is read once, bounded, to tell its size and how many shots it has. Its shots are then
//! decoded one at a time by a thread of its own, into a ring of at most `RING`, and paced by the
//! thread that hands each to the runtime's image path as plain RGBA: the decode is never on a draw
//! thread, nothing is encoded, and a long animation costs no more memory than a short one.
//! Each active file has its own deadline. The first frames fade in over the poster.
//!
//! Pacing pauses, without losing the shot on screen, on manual pause, Power Saver,
//! low discharging battery, while the session is locked, while the
//! compositor's overview is open, and over an output a fullscreen or maximized window covers. Each
//! of those is a Service the shell already follows, so nothing here polls, and a paused wallpaper
//! draws no frame at all.

use std::collections::{HashMap, HashSet, VecDeque};
use std::f64;
use std::ffi::OsString;
use std::fs;
use std::io::{Cursor, Read};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::service::Service;
use kanade_runtime::{
    Bitmap, Image, Keyboard, Layer, LayerWindow, Monitor, Monitors, Rectangle, Size, WindowSize,
    Zone, clock, request_frame,
};
use kanade_runtime::{MOST_PIXELS, MutexExt};
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use super::battery::BatteryLevel;
use super::niri::Showing;
use super::power::{Profile, Profiles};
use super::wallpaper::Output;
use super::{compositor, fullscreen, niri, umbriel};
use crate::island::motion::Mode;
use crate::lock;

pub(crate) mod effects;
mod motion;
mod poster;

pub(crate) use motion::Pause;

#[derive(Default)]
struct Manual {
    all: bool,
    displays: HashSet<String>,
}

impl Manual {
    fn toggle_display(&mut self, name: &str) {
        if !self.displays.remove(name) {
            self.displays.insert(name.to_owned());
        }
    }
}

pub(crate) fn display_paused(name: &str) -> bool {
    Manual::read().displays.contains(name)
}

pub(crate) fn toggle_display(name: &str) {
    Manual::write().toggle_display(name);
}

impl Service for Manual {
    fn new() -> Self {
        Self::default()
    }
}

pub(crate) fn pause_reason() -> Option<Pause> {
    let manual = Manual::read().all;
    let saver = Profiles::read().active == Some(Profile::PowerSaver);
    // With the battery module off the initial sysfs sample is never refreshed.
    let draining = if crate::modules::on("battery") {
        BatteryLevel::read().draining_percent()
    } else {
        None
    };
    motion::reason(manual, saver, draining, crate::config::get().battery.low)
}

pub(crate) fn toggle_pause() {
    let mut manual = Manual::write();
    manual.all = !manual.all;
}

// the most a moving wallpaper's file may be
const MOST_BYTES: u64 = 64 << 20;

// the most shots a file may hold; a longer animation is left to awww
const MOST_SHOTS: usize = 3000;

// the most shots decoded ahead of the one drawn, so a slow one holds nothing up and a long
// animation costs no more memory than a short one
const RING: usize = 3;

// the shortest a shot is shown; one whose own delay is 0 or under this shows for UNSET, as a
// browser shows such a GIF
const LEAST: Duration = Duration::from_millis(20);
const UNSET: Duration = Duration::from_millis(100);

const FADE: Duration = Duration::from_millis(180);

// the fastest a video's shots are shown, whatever its own rate says, and the rate a video with
// none is given
const MOST_FPS: f64 = 60.0;
const SOME_FPS: f64 = 30.0;

// how long a video's probe may take, or its decoder to fill one whole frame, before it is stopped
const ANSWER: Duration = Duration::from_secs(10);

// the programs that read a video, one argument per word, never a shell
const FFPROBE: &str = "ffprobe";
const FFMPEG: &str = "ffmpeg";

// the extensions a video usually has, so a listing offers it; what draws it is still its bytes
const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "webm", "mkv", "avi", "ogv", "mpg", "mpeg", "flv",
];

/*
 * the still awww should show for `path`: the file itself, or a video's poster frame, made once and
 * cached; a failure says why in a few words, and the wallpaper that was there stays
 */
pub fn still(path: &Path) -> Result<PathBuf, String> {
    if !moving(path) {
        return Ok(path.to_owned());
    }

    poster::make(path)
}

pub(crate) fn preview_still(path: &Path) -> Result<PathBuf, String> {
    if !moving(path) {
        return Ok(path.to_owned());
    }
    poster::preview(path)
}

// the poster of `path` if one is already cached, none for a still or before one is made: for a
// preview, which must not wait on a decode. The bytes decide, as they do for what draws it, so a
// video is not missed for an unusual name
pub fn cached_still(path: &Path) -> Option<PathBuf> {
    if !moving(path) {
        return None;
    }

    poster::cached(path)
}

// the file a poster stands for, so awww's showing of it can be read as the video that was chosen
pub fn original(poster: &Path) -> Option<PathBuf> {
    poster::original(poster)
}

// whether a file's first bytes are a video's, by the container it starts with
pub(crate) fn moving(path: &Path) -> bool {
    let mut head = Vec::with_capacity(16);

    fs::File::open(path)
        .and_then(|file| file.take(16).read_to_end(&mut head))
        .is_ok_and(|_| container(&head))
}

// `still` in `directory`, for a test that keeps its posters out of the user's cache
#[cfg(test)]
pub(crate) fn still_in(path: &Path, directory: &Path) -> Result<PathBuf, String> {
    if !moving(path) {
        return Ok(path.to_owned());
    }

    poster::make_in(path, directory, &poster::decode)
}

// whether a file's name says it is a video, for a listing to offer it
pub fn is_video_name(path: &Path) -> bool {
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| VIDEO_EXTENSIONS.contains(&extension.to_lowercase().as_str()))
}

/*
 * what each output's window draws now, by the output's name, none while only awww's still shows:
 * one part per output, so a shot advances that output's window alone.
 */
#[derive(Default)]
pub struct Moving {
    layers: HashMap<String, Part>,
}

#[derive(Clone)]
struct Part {
    shot: Arc<Bitmap>,
    arrived: Instant,
}

pub(super) fn current_shot(name: &str) -> Option<Arc<Bitmap>> {
    Moving::read().part(name).map(|part| part.shot)
}

impl Service for Moving {
    fn new() -> Self {
        Self::default()
    }

    fn listen() {}
}

impl Moving {
    // the part `output` draws now, none while awww's still is all there is
    fn part(&self, output: &str) -> Option<Part> {
        self.layers.get(output).cloned()
    }
}

/*
 * whether a moving wallpaper advances, as the Services the shell already follows say: paused while
 * the selected compositor's overview is open, and over each output a fullscreen window covers. A watcher keeps it, so a
 * change reaches the pacing at once and a still one wakes nothing; the session's lock is read where
 * it is decided, as no Service carries it
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resting {
    pub overview: bool,

    // the outputs a fullscreen window covers, by name
    pub covered: Vec<String>,
}

impl Service for Resting {
    fn new() -> Self {
        Self::default()
    }

    fn listen() {}
}

// reads what holds a moving wallpaper back; the same again changes nothing, so wakes nothing
pub fn follow() {
    let overview = compositor::overview();
    let covered: Vec<String> = Monitors::read()
        .all()
        .iter()
        .filter(|monitor| fullscreen::covers(monitor) || fills(monitor))
        .map(|monitor| monitor.name.clone())
        .collect();

    let next = Resting { overview, covered };

    let mut resting = Resting::write();

    if *resting == next {
        resting.quiet();
    } else {
        *resting = next;
    }
}

// whether the window an output shows fills it, so the wallpaper is hidden behind it: a window
// maximized to the edges covers it as a fullscreen one does, and niri's own tile says so
fn fills(monitor: &Monitor) -> bool {
    let Some(shown) = showing(&monitor.name) else {
        return false;
    };

    fills_tile(
        shown.tile,
        monitor.width,
        monitor.height,
        f64::from(kanade_runtime::ui_scale()),
    )
}

// whether `tile`, in the compositor's logical pixels, covers an output of `width` by `height` in
// the UI scale's space
fn fills_tile(tile: (f64, f64), width: u32, height: u32, ui: f64) -> bool {
    tile.0 >= f64::from(width) * ui - 1.0 && tile.1 >= f64::from(height) * ui - 1.0
}

// the window an output shows, as the selected compositor last said
fn showing(name: &str) -> Option<Showing> {
    match compositor::active() {
        compositor::Compositor::Umbriel => umbriel::Umbriel::read().seen.shown.get(name).cloned(),
        compositor::Compositor::Niri => niri::Niri::read().seen.shown.get(name).cloned(),
        compositor::Compositor::None => None,
    }
}

/*
 * the window of one output: the shot its part holds, filling the output, on the Background layer over
 * the still awww drew, which stays there for a pause, a failure or an output with nothing to draw;
 * hidden while no shot is set there, so the wallpaper is awww's alone again
 */
pub fn window(monitor: &Monitor) -> LayerWindow {
    use super::wallpaper::transition::{self, View};
    let effects = effects::Effects::active(monitor);
    if let Some(image) = transition::frame(&monitor.name, View::Background) {
        return shell().visible(true).child(effects.render(monitor, image));
    }
    let part = Moving::read_part(&monitor.name).part(&monitor.name);

    let Some(part) = part else {
        if let Some(image) = effects.still(&monitor.name) {
            return shell().visible(true).child(effects.render(monitor, image));
        }
        // Sway stacks peers in creation order. Park only the transparent 1x1 surface on
        // Bottom so showing it enters Background after awww, even when we launched it.
        return shell()
            .layer(Layer::Bottom)
            .visible(false)
            .child(Rectangle::new().width(0.0).height(0.0));
    };

    let image = effects.render(monitor, Image::bitmap(part.shot));
    let elapsed = clock::now().saturating_duration_since(part.arrived);
    if pause_reason().is_none()
        && !display_paused(&monitor.name)
        && let Some(opacity) = fade_opacity(elapsed, &crate::config::on(&monitor.name))
    {
        request_frame();
        return shell().visible(true).child(
            Rectangle::new()
                .width(Size::Parent)
                .height(Size::Parent)
                .opacity(opacity)
                .child(image),
        );
    }
    shell().visible(true).child(image)
}

fn shell() -> LayerWindow {
    LayerWindow::new()
        .width(WindowSize::Full)
        .height(WindowSize::Full)
        .layer(Layer::Background)
        .keyboard(Keyboard::None)
        .space(Zone::Ignore)
        .namespace("kanade-wallpaper")
        .click_through()
}

/*
 * The newest request wins on its target outputs. Stills leave those outputs to awww.
 */
#[derive(Default)]
struct Asked {
    changed: bool,
    pending: VecDeque<(PathBuf, Output)>,
}

static ASKED: Mutex<Asked> = Mutex::new(Asked {
    changed: false,
    pending: VecDeque::new(),
});

// every waker takes the lock first, so a wake is never lost between a look and a wait
static WAKE: Condvar = Condvar::new();

// the file last told it cannot be drawn, so a file says so once and never twice
static SAID: Mutex<Option<PathBuf>> = Mutex::new(None);

static STARTED: Once = Once::new();

// asks for `path` to be drawn on `output` in place of what was drawn before
pub fn play(path: PathBuf, output: Output) {
    {
        let mut asked = ASKED.locked();
        asked
            .pending
            .retain(|(_, prior)| output != Output::All && prior != &output);
        asked.pending.push_back((path, output));
    }

    STARTED.call_once(|| {
        use kanade_runtime::service::watch;
        watch::<Monitors>(paused);
        watch::<Manual>(paused);
        watch::<Profiles>(paused);
        watch::<BatteryLevel>(paused);
        watch::<crate::config::Reloads>(paused);
        crate::supervise::spawn("wallpaper-moving", run);
    });

    WAKE.notify_all();
}

// what holds a moving wallpaper back changed: the lock, the overview, a fullscreen window
pub fn paused() {
    ASKED.locked().changed = true;

    WAKE.notify_all();
}

// Stills and failed decodes also keep their assignment, so an override never
// falls back to the all-output animation when a monitor returns.
#[derive(Default)]
struct Assignments {
    all: Option<Assignment>,
    named: HashMap<String, Assignment>,
}

#[derive(Default)]
struct Assignment {
    path: PathBuf,
    outputs: Vec<String>,
    playing: Option<Playing>,
    attempted: bool,
}

impl Assignments {
    fn set(&mut self, path: PathBuf, output: Output) {
        let assignment = Assignment {
            path,
            ..Default::default()
        };
        match output {
            Output::All => {
                self.named.clear();
                self.all = Some(assignment);
            }
            Output::Named(name) => {
                self.named.insert(name, assignment);
            }
        }
    }

    fn reconcile(&mut self, enabled: &[String]) {
        if let Some(all) = &mut self.all {
            let targets = enabled
                .iter()
                .filter(|name| !self.named.contains_key(*name))
                .cloned()
                .collect();
            all.attach(targets);
        }
        for (name, assignment) in &mut self.named {
            let targets = enabled
                .iter()
                .filter(|output| *output == name)
                .cloned()
                .collect();
            assignment.attach(targets);
        }
    }
}

impl Assignment {
    fn attach(&mut self, outputs: Vec<String>) {
        if outputs.is_empty() {
            self.playing = None;
            self.attempted = false;
        }
        self.outputs = outputs;
    }

    fn start_if_visible(
        &mut self,
        live: &[String],
        start: impl FnOnce(PathBuf) -> Option<Playing>,
    ) {
        if !self.attempted && !live.is_empty() {
            self.attempted = true;
            self.playing = start(self.path.clone());
        }
    }
}

pub fn run() {
    let mut assignments = Assignments::default();
    let mut enabled = Vec::new();
    loop {
        let request = {
            let mut asked = ASKED.locked();
            asked.changed = false;
            asked.pending.pop_front()
        };
        let mut next = named(&Output::All);
        next.retain(|name| crate::config::on(name).wallpaper_moving);
        if request.is_some() || next != enabled {
            enabled = next;
            let stale: Vec<_> = Moving::read()
                .layers
                .keys()
                .filter(|name| !enabled.contains(name))
                .cloned()
                .collect();
            if !stale.is_empty() {
                hide(&stale);
            }
            if let Some((path, output)) = request {
                hide(&named(&output));
                assignments.set(path, output);
            }
            assignments.reconcile(&enabled);
            continue;
        }
        let mut until = None;
        for assignment in assignments
            .all
            .iter_mut()
            .chain(assignments.named.values_mut())
        {
            let live = advancing(&assignment.outputs);
            assignment.start_if_visible(&live, Playing::start);
            if let Some(stream) = &mut assignment.playing
                && !stream.advance(&assignment.outputs, &live, &mut until)
            {
                assignment.playing = None;
            }
        }
        wait(until);
    }
}

// waits on the wake until `until`, or for any waker when there is none; every waker takes the lock first
fn wait(until: Option<Instant>) {
    let asked = ASKED.locked();
    if asked.changed || !asked.pending.is_empty() {
        return;
    }

    // the guard each wait hands back is dropped by the map, with the lock it holds, at once
    let _woken: Result<(), ()> = match until {
        Some(at) => {
            let left = at.saturating_duration_since(Instant::now());

            WAKE.wait_timeout(asked, left).map(drop).map_err(drop)
        }
        None => WAKE.wait(asked).map(drop).map_err(drop),
    };
}

struct Playing {
    ring: Arc<Ring>,
    due: Option<Instant>,
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.ring.stop();
    }
}

impl Playing {
    fn advance(
        &mut self,
        outputs: &[String],
        live: &[String],
        until: &mut Option<Instant>,
    ) -> bool {
        if live.is_empty() {
            // Discard the stale deadline so resume cannot consume two shots at once.
            self.due = None;
            return true;
        }
        let now = Instant::now();
        let mut due = self.due.unwrap_or(now);
        if now >= due {
            match self.ring.next() {
                Next::Waiting => return true,
                Next::Ended => {
                    hide(outputs);
                    return false;
                }
                Next::Frame(shot) => {
                    due = due_after(due, shot.delay, now);
                    self.due = Some(due);
                    show(live, shot);
                }
            }
        }
        *until = Some(until.map_or(due, |other| other.min(due)));
        true
    }

    fn start(path: PathBuf) -> Option<Playing> {
        // A slow probe must not stall playback or replacement on another output.
        let ring = Arc::new(Ring::default());
        let decoding = ring.clone();
        if let Err(error) = spawn(move || decode_file(decoding, path)) {
            eprintln!("kanade: cannot start decoding the moving wallpaper: {error}");
            return None;
        }
        Some(Playing { ring, due: None })
    }
}

fn decode_file(ring: Arc<Ring>, path: PathBuf) {
    if ring.stopped() {
        return;
    }
    let inspection = inspect(&path, &ring);
    if ring.stopped() {
        return;
    }
    match inspection {
        Inspection::Still => ring.end(),
        Inspection::Refused(why) => {
            failed_because(&path, why);
            ring.end();
        }
        Inspection::Moving {
            kind,
            width,
            height,
            source,
        } => {
            match source {
                Source::Bytes(bytes) => {
                    let Some(canvas) = Canvas::new(width, height) else {
                        failed(&path);
                        ring.end();
                        return;
                    };
                    read(ring.clone(), bytes, kind, canvas);
                }
                Source::Video {
                    path,
                    delay,
                    capped,
                } => watch(ring.clone(), path, width, height, delay, capped),
            }
            if !ring.stopped() {
                failed(&path);
            }
        }
    }
}

// the thread that decodes a file's shots, named so a look at the threads says what it is
fn spawn(work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    thread::Builder::new()
        .name(String::from("wallpaper-frames"))
        .spawn(work)
        .map(drop)
}

// the outputs `output` names, whether or not they advance now
fn named(output: &Output) -> Vec<String> {
    match output {
        Output::All => Monitors::read()
            .all()
            .iter()
            .map(|monitor| monitor.name.clone())
            .collect(),
        Output::Named(name) => vec![name.clone()],
    }
}

fn advancing(outputs: &[String]) -> Vec<String> {
    if pause_reason().is_some() {
        return Vec::new();
    }
    let resting = Resting::read();
    let locked = lock::holds();
    outputs
        .iter()
        .filter(|name| {
            !display_paused(name)
                && advancing_now(locked, resting.overview, resting.covered.contains(name))
        })
        .cloned()
        .collect()
}

/*
 * whether a moving wallpaper advances on an output: not while the session is locked, niri's
 * overview is open, or a fullscreen window covers that output, which leaves the shot on screen
 */
fn advancing_now(locked: bool, overview: bool, covered: bool) -> bool {
    !(locked || overview || covered)
}

// when the shot after `delay` is due, counted from the last due time so a late one does not push
// every shot after it later; one already past is due now. `delay` is already the time the shot
// shows: a GIF's is paced where its shots are read, a video's is its own rate
fn due_after(due: Instant, delay: Duration, now: Instant) -> Instant {
    (due + delay).max(now)
}

// how long a shot with `delay` shows: one of 0, or one under LEAST, shows for UNSET
fn pace(delay: Duration) -> Duration {
    if delay < LEAST { UNSET } else { delay }
}

// hands `shot` to the window of each output, one part each, so only those windows draw again
fn show(outputs: &[String], shot: Shot) {
    let bitmap = Arc::new(Bitmap::from_rgba(shot.width, shot.height, shot.pixels));
    let mut moving = Moving::write();
    let now = Instant::now();
    for output in outputs {
        let arrived = moving.layers.get(output).map_or(now, |part| part.arrived);
        moving.layers.insert(
            output.clone(),
            Part {
                shot: bitmap.clone(),
                arrived,
            },
        );
        moving.part(output);
    }
}

// `outputs` draw no shot of their own any more, so awww's still shows there again
fn hide(outputs: &[String]) {
    let mut moving = Moving::write();
    let mut changed = false;

    for output in outputs {
        if moving.layers.remove(output).is_some() {
            moving.part(output);
            changed = true;
        }
    }

    if !changed {
        moving.quiet();
    }
}

fn fade_opacity(elapsed: Duration, config: &crate::config::Config) -> Option<f32> {
    let duration = config.animation_duration(FADE);
    (config.island.motion != Mode::Reduced && elapsed < duration)
        .then(|| ease(elapsed.as_secs_f32() / duration.as_secs_f32()))
}

// how far a fade has gone at `t`, eased so it leaves and lands softly
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);

    t * t * (3.0 - 2.0 * t)
}

// one notice per file, and never the path: it stays as awww showed it
fn failed(path: &Path) {
    failed_because(path, "it cannot be decoded");
}

fn failed_because(path: &Path, why: &str) {
    let mut said = SAID.locked();

    if said.as_deref() == Some(path) {
        return;
    }

    *said = Some(path.to_owned());

    eprintln!("kanade: the moving wallpaper stays as awww drew it: {why}");
}

/*
 * what a file turns out to be: a moving picture to draw, a still awww shows, or why it is not drawn.
 * Its bytes say which, never its name
 */
enum Inspection {
    Still,
    Refused(&'static str),
    Moving {
        kind: Kind,
        width: u32,
        height: u32,
        source: Source,
    },
}

// where a moving file's shots come from: its own bytes, or a video decoded from the file
enum Source {
    Bytes(Arc<Vec<u8>>),
    Video {
        path: PathBuf,
        delay: Duration,

        // the file asks for more than MOST_FPS, so the decoder is asked for that many
        capped: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Gif,
    Apng,
    Video,
}

fn inspect(path: &Path, ring: &Ring) -> Inspection {
    let Ok(meta) = fs::metadata(path) else {
        return Inspection::Refused("it cannot be read");
    };

    if !meta.is_file() {
        return Inspection::Refused("it cannot be read");
    }

    // enough of the file to tell a video's container from a GIF, a PNG or a still
    let mut head = Vec::with_capacity(16);
    let read = fs::File::open(path).and_then(|file| file.take(16).read_to_end(&mut head));

    if read.is_err() {
        return Inspection::Refused("it cannot be read");
    }

    if container(&head) {
        return watched(path, ring);
    }

    if let Some(why) = size_refused(meta.len()) {
        return Inspection::Refused(why);
    }

    let mut bytes = Vec::new();

    // a byte past the cap, so a file grown since the stat is refused too
    let read =
        fs::File::open(path).and_then(|file| file.take(MOST_BYTES + 1).read_to_end(&mut bytes));

    if read.is_err() {
        return Inspection::Refused("it cannot be read");
    }

    if let Some(why) = size_refused(bytes.len() as u64) {
        return Inspection::Refused(why);
    }

    looked(Arc::new(bytes))
}

// why a file of `len` bytes is too large to draw, none while it fits
fn size_refused(len: u64) -> Option<&'static str> {
    (len > MOST_BYTES).then_some("it is larger than 64 MiB")
}

// whether a picture of `width` by `height` fits what the runtime draws, without allocating it
fn fits(width: u32, height: u32) -> bool {
    usize::try_from(width)
        .ok()
        .and_then(|width| {
            usize::try_from(height)
                .ok()
                .and_then(|height| width.checked_mul(height))
        })
        .and_then(|pixels| pixels.checked_mul(4))
        .is_some_and(|bytes| bytes > 0 && bytes <= MOST_PIXELS * 4)
}

// what a file's own bytes say: a GIF or APNG of two shots or more, else a still
fn looked(bytes: Arc<Vec<u8>>) -> Inspection {
    let (kind, width, height, shots) = if bytes.starts_with(b"GIF8") {
        let Some((width, height)) = gif_size(&bytes) else {
            return Inspection::Refused("it is a GIF that cannot be read");
        };

        let shots = gif_shots(&bytes);

        (Kind::Gif, width, height, shots)
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        let Some((width, height, shots)) = png_size(&bytes) else {
            return Inspection::Refused("it is a PNG that cannot be read");
        };

        (Kind::Apng, width, height, shots)
    } else {
        return Inspection::Still;
    };

    let Some(shots) = shots else {
        return Inspection::Still;
    };

    if shots < 2 {
        return Inspection::Still;
    }

    if shots > MOST_SHOTS {
        return Inspection::Refused("it has more than 3000 shots");
    }

    Inspection::Moving {
        kind,
        width,
        height,
        source: Source::Bytes(bytes),
    }
}

// whether a file's first bytes are a video's container: an MP4 or MOV, a Matroska or WebM, an
// AVI, an Ogg, a Flash video or an MPEG program stream
fn container(bytes: &[u8]) -> bool {
    bytes.get(4..8) == Some(b"ftyp")
        || bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
        || bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"AVI ")
        || bytes.starts_with(b"OggS")
        || bytes.starts_with(b"FLV")
        || bytes.starts_with(&[0x00, 0x00, 0x01, 0xba])
}

/*
 * a video: its size and rate from ffprobe, decoded later by ffmpeg; the path is the local file it
 * names, resolved once, and nothing else may be read
 */
fn watched(path: &Path, ring: &Ring) -> Inspection {
    let Ok(path) = fs::canonicalize(path) else {
        return Inspection::Refused("it cannot be read");
    };

    let Some((width, height, fps)) = probe(&path, ring) else {
        return Inspection::Refused("it cannot be read as a video");
    };

    if !fits(width, height) {
        return Inspection::Refused("it is larger than the screen");
    }

    let (delay, capped) = frame_delay(fps);

    Inspection::Moving {
        kind: Kind::Video,
        width,
        height,
        source: Source::Video {
            path,
            delay,
            capped,
        },
    }
}

// a video's size and frame rate, as ffprobe says; none when it cannot be read, or says nothing in
// time (the text it writes is a few lines, so waiting before reading it cannot fill the pipe)
fn probe(path: &Path, ring: &Ring) -> Option<(u32, u32, f64)> {
    let mut child = Command::new(FFPROBE)
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(local(path))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let status = within(&mut child, ANSWER, || ring.stopped())?;

    if !status.success() {
        return None;
    }

    let mut output = Vec::new();

    child.stdout.take()?.read_to_end(&mut output).ok()?;

    let text = String::from_utf8_lossy(&output);

    let (mut width, mut height, mut fps) = (None, None, 0.0);

    for line in text.lines() {
        if let Some(value) = line.strip_prefix("width=") {
            width = value.parse().ok();
        } else if let Some(value) = line.strip_prefix("height=") {
            height = value.parse().ok();
        } else if let Some(value) = line.strip_prefix("avg_frame_rate=") {
            fps = rate(value).unwrap_or(0.0);
        }
    }

    Some((width?, height?, fps))
}

// the status of `child` if it ends within `limit`, none after stopping it: a probe that never
// answers leaves no process behind
fn within(
    child: &mut Child,
    limit: Duration,
    cancelled: impl Fn() -> bool,
) -> Option<std::process::ExitStatus> {
    let until = Instant::now() + limit;

    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < until && !cancelled() => {
                thread::sleep(Duration::from_millis(10))
            }
            _ => {
                stop(child);

                return None;
            }
        }
    }
}

// a frame rate as ffprobe writes it, a numerator over a denominator; none when either says nothing
fn rate(text: &str) -> Option<f64> {
    let (numerator, denominator) = text.split_once('/')?;

    let numerator: f64 = numerator.parse().ok()?;
    let denominator: f64 = denominator.parse().ok()?;

    (numerator > 0.0 && denominator > 0.0).then(|| numerator / denominator)
}

// how long a video's shot stays: its own rate, bounded so a file cannot ask for endless frames
// or for a picture every minute; and whether the file asks for more than MOST_FPS
fn frame_delay(fps: f64) -> (Duration, bool) {
    let fps = if fps > 0.0 { fps } else { SOME_FPS };

    let capped = fps > MOST_FPS;
    let fps = fps.clamp(1.0, MOST_FPS);

    (Duration::from_secs_f64(1.0 / fps), capped)
}

// the local file `path` names, as the one URL ffmpeg and ffprobe may read: no other protocol
fn local(path: &Path) -> OsString {
    let mut url = OsString::from("file:");

    url.push(path);

    url
}

// a GIF's picture size, from its screen descriptor
fn gif_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let screen = bytes.get(6..13)?;
    let width = u32::from(u16::from_le_bytes([screen[0], screen[1]]));
    let height = u32::from(u16::from_le_bytes([screen[2], screen[3]]));

    (width > 0 && height > 0).then_some((width, height))
}

// how many shots a GIF holds, counted from its blocks without decoding any of them
fn gif_shots(bytes: &[u8]) -> Option<usize> {
    let screen = bytes.get(6..13)?;
    let packed = screen[4];

    let mut at = 13;

    if packed & 0x80 != 0 {
        at += 3 * (1 << ((packed & 0x07) + 1));
    }

    let mut shots = 0;

    loop {
        match *bytes.get(at)? {
            // the trailer
            0x3b => return Some(shots),

            // an extension: its label, then its blocks
            0x21 => at = skip_blocks(bytes, at + 2)?,

            // a shot: its descriptor, its own color table if it has one, then its pixels
            0x2c => {
                let descriptor = bytes.get(at + 1..at + 10)?;
                let packed = descriptor[8];

                let mut next = at + 10;

                if packed & 0x80 != 0 {
                    next += 3 * (1 << ((packed & 0x07) + 1));
                }

                // past the LZW minimum code size, then the pixel blocks
                at = skip_blocks(bytes, next + 1)?;
                shots += 1;
            }
            _ => return None,
        }
    }
}

// the byte after a run of blocks, each a length byte and its data, ended by a block of none
fn skip_blocks(bytes: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let length = usize::from(*bytes.get(at)?);

        at += 1 + length;

        if length == 0 {
            return Some(at);
        }
    }
}

// a PNG's picture size, and how many shots its animation holds, none for a still or unreadable one
fn png_size(bytes: &[u8]) -> Option<(u32, u32, Option<usize>)> {
    let header = bytes.get(16..24)?;

    let width = u32::from_be_bytes(header[0..4].try_into().ok()?);
    let height = u32::from_be_bytes(header[4..8].try_into().ok()?);

    if width == 0 || height == 0 {
        return None;
    }

    let mut at = 8;

    while let Some(chunk) = bytes.get(at..at + 8) {
        let length = u32::from_be_bytes(chunk[0..4].try_into().ok()?) as usize;

        let shots = match &chunk[4..8] {
            // the animation's control, which the spec puts before the picture
            b"acTL" => {
                let data = bytes.get(at + 8..at + 12)?;
                let shots = u32::from_be_bytes(data.try_into().ok()?);

                Some(shots as usize)
            }

            // a picture that ends before any animation control is a still one
            b"IDAT" | b"IEND" => None,
            _ => {
                at = at.checked_add(12 + length)?;

                continue;
            }
        };

        return Some((width, height, shots));
    }

    Some((width, height, None))
}

/*
 * a video's shots, decoded by ffmpeg from the local file into raw RGBA on a pipe: one argument per
 * word and never a shell, the file the only protocol it may read, and no picture encoded or
 * written anywhere. The file's end starts it again, as a wallpaper loops, and a pass that drew
 * nothing ends it
 */
fn watch(ring: Arc<Ring>, path: PathBuf, width: u32, height: u32, delay: Duration, capped: bool) {
    // `watched` checked the picture fits, so this product does
    let bytes = width as usize * height as usize * 4;

    loop {
        let Some(mut child) = decoder(&path, capped) else {
            break;
        };

        let Some(mut frames) = child.stdout.take() else {
            stop(&mut child);

            break;
        };

        let mut shots = 0;

        let ended = loop {
            let mut pixels = vec![0; bytes];

            match fed(&mut frames, &mut pixels, ANSWER, &ring) {
                Fed::Shot => {}
                Fed::End => break true,
                Fed::Failed => break false,
                Fed::Stalled => {
                    stop(&mut child);
                    ring.end();

                    return;
                }
            }

            shots += 1;

            if !ring.push(Shot {
                width,
                height,
                pixels,
                delay,
            }) {
                stop(&mut child);

                return;
            }
        };

        if ring.stopped() {
            stop(&mut child);

            return;
        }

        // the file ended whole: the next pass draws it again; a pass that drew nothing or stopped
        // short cannot be decoded further, so no reason to ask it again. A decoder that holds the
        // pipe open past its end is stopped as a stalled one is
        let whole = ended
            && within(&mut child, ANSWER, || ring.stopped()).is_some_and(|status| status.success());

        if !whole {
            stop(&mut child);
        }

        if shots == 0 || !whole {
            break;
        }
    }

    ring.end();
}

// what reading one frame came to
enum Fed {
    // a whole frame
    Shot,

    // the decoder's output ended
    End,

    // it could not be read
    Failed,

    // it stopped coming, so it is not worth waiting on
    Stalled,
}

// one raw frame of `pixels` from `frames`, the whole of it within `limit`: a decoder that never
// fills it is let go rather than holding the thread for ever, however slowly its bytes trickle
fn fed<F: Read + AsFd>(frames: &mut F, pixels: &mut [u8], limit: Duration, ring: &Ring) -> Fed {
    let mut filled = 0;
    let started = Instant::now();

    while filled < pixels.len() {
        let left = limit.saturating_sub(started.elapsed());

        if left.is_zero() {
            return Fed::Stalled;
        }

        if ring.stopped() {
            return Fed::Failed;
        }
        let left = left.min(Duration::from_millis(100));
        let timeout = Timespec {
            tv_sec: left.as_secs().try_into().unwrap_or(i64::MAX),
            tv_nsec: left.subsec_nanos().into(),
        };

        let ready = {
            let mut fds = [PollFd::new(&*frames, PollFlags::IN)];

            poll(&mut fds, Some(&timeout))
        };

        match ready {
            Ok(0) => continue,
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return Fed::Failed,
        }

        match frames.read(&mut pixels[filled..]) {
            Ok(0) if filled == 0 => return Fed::End,
            Ok(0) => return Fed::Failed,
            Ok(read) => filled += read,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
                ) => {}
            Err(_) => return Fed::Failed,
        }
    }

    Fed::Shot
}

// ffmpeg reading `path` as raw RGBA frames on its standard output, or none when it cannot start
fn decoder(path: &Path, capped: bool) -> Option<Child> {
    let mut command = Command::new(FFMPEG);

    command.args(ffmpeg_args(path, capped));

    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

// ffmpeg's arguments to decode `path`, in order: no shell, no other protocol than the file, one
// video stream, raw frames, and the rate capped when the file asks for more than MOST_FPS
fn ffmpeg_args(path: &Path, capped: bool) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-protocol_whitelist",
        "file",
        "-noautorotate",
        "-i",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();

    args.push(local(path));

    for word in ["-map", "0:v:0", "-an", "-sn", "-dn", "-threads", "1"] {
        args.push(OsString::from(word));
    }

    if capped {
        args.push(OsString::from("-r"));
        args.push(OsString::from("60"));
    }

    for word in ["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"] {
        args.push(OsString::from(word));
    }

    args
}

// ends a decoder and waits for it, so no process outlives the file it read
fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}
fn read(ring: Arc<Ring>, bytes: Arc<Vec<u8>>, kind: Kind, mut canvas: Canvas) {
    loop {
        let ended = match kind {
            Kind::Gif => gif_pass(&bytes, &mut canvas, &mut |shot| ring.push(shot)),
            Kind::Apng => apng_pass(&bytes, &mut canvas, &mut |shot| ring.push(shot)),
            Kind::Video => false,
        };

        if !ended {
            break;
        }
    }

    ring.end();
}

/*
 * the shots of a GIF, drawn one after the other on `canvas` as its disposal says, each handed to
 * `push`; false once the ring took no more, and true when the file ended and draws again
 */
fn gif_pass(bytes: &[u8], canvas: &mut Canvas, push: &mut dyn FnMut(Shot) -> bool) -> bool {
    let mut options = gif::DecodeOptions::new();

    options.set_color_output(gif::ColorOutput::RGBA);

    if let Some(limit) = std::num::NonZeroU64::new(canvas.pixels.len() as u64) {
        options.set_memory_limit(gif::MemoryLimit::Bytes(limit));
    }

    let Ok(mut decoder) = options.read_info(Cursor::new(bytes)) else {
        return false;
    };

    loop {
        let frame = match decoder.read_next_frame() {
            Ok(Some(frame)) => frame,
            Ok(None) => return true,
            Err(_) => return false,
        };

        let (left, top) = (usize::from(frame.left), usize::from(frame.top));
        let (width, height) = (usize::from(frame.width), usize::from(frame.height));

        let dispose = frame.dispose;
        let delay = pace(Duration::from_millis(10 * u64::from(frame.delay)));

        // what showed before this shot, for a disposal that puts it back
        let kept = (dispose == gif::DisposalMethod::Previous).then(|| canvas.pixels.clone());

        canvas.draw((left, top), (width, height), &frame.buffer, true);

        if !push(canvas.shot(delay)) {
            return false;
        }

        match dispose {
            gif::DisposalMethod::Background => canvas.clear((left, top), (width, height)),
            gif::DisposalMethod::Previous => {
                if let Some(kept) = kept {
                    canvas.pixels = kept;
                }
            }
            gif::DisposalMethod::Any | gif::DisposalMethod::Keep => {}
        }
    }
}

/*
 * the shots of an APNG, composed as its frame controls say (blend and dispose), each handed to
 * `push`; false once the ring took no more, and true when the file ended and draws again
 */
fn apng_pass(bytes: &[u8], canvas: &mut Canvas, push: &mut dyn FnMut(Shot) -> bool) -> bool {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));

    decoder.set_transformations(png::Transformations::normalize_to_color8());

    let Ok(mut reader) = decoder.read_info() else {
        return false;
    };

    // as large as the whole picture, which no shot of it is larger than
    let mut buffer = vec![0; canvas.pixels.len()];

    let mut shots = 0;

    loop {
        let Ok(read) = reader.next_frame(&mut buffer) else {
            return shots > 0;
        };

        let Some(&control) = reader.info().frame_control() else {
            // the default picture of one whose animation leaves it out: not a shot of it
            continue;
        };

        let (left, top) = (control.x_offset as usize, control.y_offset as usize);
        let (width, height) = (read.width as usize, read.height as usize);

        let pixels = rgba(&read, &buffer[..read.buffer_size()]);

        let delay = pace(apng_delay(control.delay_num, control.delay_den));

        let kept = (control.dispose_op == png::DisposeOp::Previous).then(|| canvas.pixels.clone());

        canvas.draw(
            (left, top),
            (width, height),
            &pixels,
            control.blend_op == png::BlendOp::Over,
        );

        if !push(canvas.shot(delay)) {
            return false;
        }

        shots += 1;

        match control.dispose_op {
            png::DisposeOp::Background => canvas.clear((left, top), (width, height)),
            png::DisposeOp::Previous => {
                if let Some(kept) = kept {
                    canvas.pixels = kept;
                }
            }
            png::DisposeOp::None => {}
        }
    }
}

// how long an APNG's shot stays: a fraction of a second, a hundredth when the denominator says none
fn apng_delay(numerator: u16, denominator: u16) -> Duration {
    let denominator = if denominator == 0 { 100 } else { denominator };

    Duration::from_secs_f64(f64::from(numerator) / f64::from(denominator))
}

// a shot's pixels as plain RGBA, whatever color type the decoder settled on
fn rgba(info: &png::OutputInfo, pixels: &[u8]) -> Vec<u8> {
    let samples = info.color_type.samples();

    if samples == 4 {
        return pixels.to_vec();
    }

    let mut rgba = Vec::with_capacity(info.width as usize * info.height as usize * 4);

    for pixel in pixels.chunks_exact(samples.max(1)) {
        match samples {
            3 => rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]),
            2 => rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]),
            _ => rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], 255]),
        }
    }

    rgba
}

// one shot as the runtime draws it: plain RGBA of the picture's own size, and how long it stays
struct Shot {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    delay: Duration,
}

// the picture a file's shots are drawn on, plain RGBA and clear at first
struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Canvas {
    fn new(width: u32, height: u32) -> Option<Canvas> {
        if !fits(width, height) {
            return None;
        }

        let width = usize::try_from(width).ok()?;
        let height = usize::try_from(height).ok()?;

        Some(Canvas {
            width,
            height,
            pixels: vec![0; width * height * 4],
        })
    }

    // the picture as it stands, for the delay this shot stays
    fn shot(&self, delay: Duration) -> Shot {
        Shot {
            width: self.width as u32,
            height: self.height as u32,
            pixels: self.pixels.clone(),
            delay,
        }
    }

    // draws a shot's own pixels at `at`, `over` blending them by their alpha or replacing what is there
    fn draw(&mut self, at: (usize, usize), size: (usize, usize), pixels: &[u8], over: bool) {
        let (left, top) = at;
        let (width, height) = size;

        let across = width.min(self.width.saturating_sub(left));

        if across == 0 || pixels.len() < width * height * 4 {
            return;
        }

        let rows = height.min(self.height.saturating_sub(top));

        for row in 0..rows {
            let from = &pixels[row * width * 4..][..across * 4];

            let to = (top + row) * self.width * 4 + left * 4;
            let into = &mut self.pixels[to..to + across * 4];

            if over {
                blend(into, from);
            } else {
                into.copy_from_slice(from);
            }
        }
    }

    // clears a shot's place, as a disposal to the background does
    fn clear(&mut self, at: (usize, usize), size: (usize, usize)) {
        let (left, top) = at;

        let across = size.0.min(self.width.saturating_sub(left));
        let rows = size.1.min(self.height.saturating_sub(top));

        for row in 0..rows {
            let to = (top + row) * self.width * 4 + left * 4;

            self.pixels[to..to + across * 4].fill(0);
        }
    }
}

// draws `over` onto `under`, both plain RGBA, by each pixel's alpha
fn blend(under: &mut [u8], over: &[u8]) {
    let under = under.as_chunks_mut::<4>().0;
    let over = over.as_chunks::<4>().0;

    for (to, from) in under.iter_mut().zip(over) {
        let source = u32::from(from[3]);

        if source == 0 {
            continue;
        }

        if source == 255 {
            to.copy_from_slice(from);

            continue;
        }

        let target = u32::from(to[3]);
        let out = source + target * (255 - source) / 255;

        if out == 0 {
            continue;
        }

        for channel in 0..3 {
            let above = u32::from(from[channel]) * source;
            let below = u32::from(to[channel]) * target * (255 - source) / 255;

            to[channel] = u8::try_from((above + below) / out).unwrap_or(u8::MAX);
        }

        to[3] = u8::try_from(out).unwrap_or(u8::MAX);
    }
}

/*
 * the shots decoded ahead of the one drawn: at most RING of them wait, and the decode waits while
 * they do, so a long animation costs no more memory than a short one
 */
#[derive(Default)]
struct Ring {
    state: Mutex<Ringed>,
    space: Condvar,
}

#[derive(Default)]
struct Ringed {
    shots: VecDeque<Shot>,

    // no shot comes after the ones waiting: the file cannot be decoded further
    over: bool,

    // the pacing moved on to another file
    stop: bool,
}

enum Next {
    Waiting,
    Frame(Shot),
    Ended,
}

impl Ring {
    // Never block the other outputs or a replacement request on this decoder.
    fn next(&self) -> Next {
        let mut state = self.state.locked();
        if let Some(shot) = state.shots.pop_front() {
            self.space.notify_one();
            Next::Frame(shot)
        } else if state.over || state.stop {
            Next::Ended
        } else {
            Next::Waiting
        }
    }

    // waits while the ring is full; false once the pacing moved on
    fn push(&self, shot: Shot) -> bool {
        let mut state = self.state.locked();

        while state.shots.len() >= RING && !state.stop {
            state = self
                .space
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }

        if state.stop {
            return false;
        }

        let wake = state.shots.is_empty();
        state.shots.push_back(shot);
        drop(state);
        if wake {
            paused();
        }

        true
    }

    fn end(&self) {
        let mut state = self.state.locked();

        state.over = true;
        drop(state);
        paused();
    }

    fn stop(&self) {
        let mut state = self.state.locked();

        state.stop = true;
        state.shots.clear();
        drop(state);
        self.space.notify_all();
    }

    // whether the pacing moved on to another file
    fn stopped(&self) -> bool {
        self.state.locked().stop
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicU64, Ordering};

    // the key is off unless the config says otherwise: awww keeps every file, moving or not
    #[test]
    fn a_moving_wallpaper_is_off_by_default() {
        assert!(!crate::config::Config::default().wallpaper_moving);
    }

    fn connect(
        assignments: &mut Assignments,
        outputs: &[String],
        start: impl Fn(PathBuf) -> Option<Playing>,
    ) {
        assignments.reconcile(outputs);
        for assignment in assignments
            .all
            .iter_mut()
            .chain(assignments.named.values_mut())
        {
            let live = assignment.outputs.clone();
            assignment.start_if_visible(&live, &start);
        }
    }

    #[test]
    fn pause_one_display_without_changing_the_other_or_global_pause() {
        let mut manual = Manual::default();
        manual.toggle_display("a");
        assert!(manual.displays.contains("a"));
        assert!(!manual.displays.contains("b"));
        assert!(!manual.all);
        manual.toggle_display("a");
        assert!(manual.displays.is_empty());
    }

    #[test]
    fn defer_while_paused_and_do_not_retry_failed_starts_until_reconnected() {
        let mut assignment = Assignment::default();
        let outputs = vec![String::from("a")];
        assignment.attach(outputs.clone());
        assignment.start_if_visible(&[], |_| panic!("paused"));
        assert!(!assignment.attempted);
        assignment.start_if_visible(&outputs, |_| None);
        assignment.start_if_visible(&outputs, |_| panic!("retry"));
        assignment.attach(vec![]);
        assert!(!assignment.attempted);
    }

    #[test]
    fn replacing_one_output_keeps_its_peer_and_releases_the_last_decoder() {
        let ring = Arc::new(Ring::default());
        let mut assignments = Assignments::default();
        assignments.set("movie".into(), Output::All);
        let start = |path: PathBuf| {
            (path == Path::new("movie")).then(|| Playing {
                ring: ring.clone(),
                due: None,
            })
        };
        let connected = ["a".into(), "b".into()];
        connect(&mut assignments, &connected, start);
        assert!(matches!(ring.next(), Next::Waiting));
        assignments.set("still".into(), Output::Named("b".into()));
        connect(&mut assignments, &connected, start);
        assert_eq!(assignments.all.as_ref().unwrap().outputs, ["a"]);
        assert!(!ring.stopped());
        let frame = || Shot {
            width: 1,
            height: 1,
            pixels: vec![0; 4],
            delay: UNSET,
        };
        assert!(ring.push(frame()));
        assignments.set("still".into(), Output::Named("a".into()));
        connect(&mut assignments, &connected, start);
        assert!(ring.stopped());
        assert!(matches!(ring.next(), Next::Ended));
        assert!(!ring.push(frame()));
        assert!(ring.state.locked().shots.is_empty());
    }

    #[test]
    fn reconnect_restores_playback_and_respects_named_overrides() {
        let mut assignments = Assignments::default();
        assignments.set("movie".into(), Output::All);
        assignments.set("still".into(), Output::Named("b".into()));
        let start = |path: PathBuf| {
            (path == Path::new("movie")).then(|| Playing {
                ring: Arc::default(),
                due: None,
            })
        };
        let connected = ["a".into(), "b".into(), "c".into()];
        connect(&mut assignments, &connected[..2], start);
        let original = assignments
            .all
            .as_ref()
            .unwrap()
            .playing
            .as_ref()
            .unwrap()
            .ring
            .clone();
        connect(&mut assignments, &connected, start);
        let all = assignments.all.as_ref().unwrap();
        assert_eq!(all.outputs, ["a", "c"]);
        assert!(Arc::ptr_eq(&original, &all.playing.as_ref().unwrap().ring));
        connect(&mut assignments, &[], start);
        assert!(original.stopped());
        connect(&mut assignments, &connected, start);
        let all = assignments.all.as_ref().unwrap();
        assert_eq!(all.outputs, ["a", "c"]);
        assert!(!all.playing.as_ref().unwrap().ring.stopped());
        assert_eq!(assignments.named["b"].outputs, ["b"]);
        assert!(assignments.named["b"].playing.is_none());
    }

    #[test]
    fn paused_playback_keeps_queued_video_without_scheduling_a_frame() {
        let mut stream = Playing {
            ring: Arc::default(),
            due: Some(Instant::now()),
        };
        assert!(stream.ring.push(Shot {
            width: 1,
            height: 1,
            pixels: vec![0; 4],
            delay: UNSET
        }));
        let mut until = None;
        let outputs = [String::from("screen")];
        assert!(stream.advance(&outputs, &[], &mut until));
        assert!(until.is_none());
        assert!(stream.due.is_none());
        assert_eq!(stream.ring.state.locked().shots.len(), 1);
    }

    // a file past the caps is refused rather than read
    #[test]
    fn a_file_past_the_caps_is_refused() {
        assert_eq!(size_refused(MOST_BYTES), None);
        assert!(size_refused(MOST_BYTES + 1).is_some());
    }

    // a GIF is told by its bytes, however its file is named, and a single shot of one is a still
    #[test]
    fn a_gif_is_told_by_its_bytes() {
        assert!(matches!(
            looked(Arc::new(gif(2))),
            Inspection::Moving {
                kind: Kind::Gif,
                width: 4,
                height: 4,
                ..
            }
        ));

        assert!(matches!(looked(Arc::new(gif(1))), Inspection::Still));
        assert!(matches!(
            looked(Arc::new(b"not a picture".to_vec())),
            Inspection::Still
        ));
    }

    // a png is a moving one only with an animation, which its own control chunk says
    #[test]
    fn a_png_is_moving_only_with_an_animation() {
        assert!(matches!(
            looked(Arc::new(apng(2))),
            Inspection::Moving {
                kind: Kind::Apng,
                ..
            }
        ));

        assert!(matches!(looked(Arc::new(apng(1))), Inspection::Still));
    }

    // a file of more shots than the cap allows is refused, so a long animation costs nothing
    #[test]
    fn too_many_shots_are_refused() {
        assert!(matches!(
            looked(Arc::new(gif(MOST_SHOTS + 1))),
            Inspection::Refused(why) if why.contains("3000")
        ));
    }

    // a shot shows for its own delay, and one too short for the eye for UNSET
    #[test]
    fn a_shot_shows_for_its_delay() {
        assert_eq!(pace(Duration::from_millis(80)), Duration::from_millis(80));
        assert_eq!(pace(Duration::ZERO), UNSET);
        assert_eq!(pace(Duration::from_millis(10)), UNSET);
        assert_eq!(pace(LEAST), LEAST);
    }

    // a video's shot is paced at its own rate, however fast it is: 60 fps, and a 240 fps file the
    // decoder caps, are not taken for a GIF's zero delay and slowed to UNSET
    #[test]
    fn a_fast_video_is_not_paced_as_a_gif() {
        let now = Instant::now();

        for fps in [60.0, 240.0] {
            let (delay, _) = frame_delay(fps);

            assert_eq!(due_after(now, delay, now), now + delay);
            assert!(delay < UNSET);
        }
    }

    #[test]
    fn truncated_and_cancelled_video_frames_never_loop_as_clean_eof() {
        use std::io::Write;
        use std::os::unix::net::UnixStream;
        let (mut writer, mut reader) = UnixStream::pair().unwrap();
        let ring = Ring::default();
        writer.write_all(&[1, 2]).unwrap();
        drop(writer);
        assert!(matches!(
            fed(&mut reader, &mut [0; 4], ANSWER, &ring),
            Fed::Failed
        ));
        ring.stop();
        assert!(matches!(
            fed(&mut reader, &mut [0; 4], ANSWER, &ring),
            Fed::Failed
        ));
    }

    // a frame that stops coming is let go of, and the bytes already read are kept
    #[test]
    fn a_stalled_decoder_is_let_go() {
        use std::io::Write;
        use std::os::unix::net::UnixStream;

        let (mut writer, mut reader) = UnixStream::pair().expect("a pipe");
        let mut pixels = [0u8; 8];

        writer.write_all(&[1, 2, 3]).expect("three bytes");

        assert!(matches!(
            fed(
                &mut reader,
                &mut pixels,
                Duration::from_millis(50),
                &Ring::default()
            ),
            Fed::Stalled
        ));
        assert_eq!(&pixels[..3], &[1, 2, 3]);

        writer.write_all(&[4, 5, 6, 7, 8]).expect("the rest");

        assert!(matches!(
            fed(
                &mut reader,
                &mut pixels[3..],
                Duration::from_millis(50),
                &Ring::default()
            ),
            Fed::Shot
        ));

        drop(writer);

        assert!(matches!(
            fed(
                &mut reader,
                &mut [0u8; 4],
                Duration::from_millis(50),
                &Ring::default()
            ),
            Fed::End
        ));
    }

    // the delays count from the last due time, so a slow shot does not push every one after it
    #[test]
    fn delays_count_from_the_last_due_time() {
        let start = Instant::now();
        let mut due = start;

        for _ in 0..3 {
            due = due_after(due, Duration::from_millis(100), start);
        }

        assert_eq!(due, start + Duration::from_millis(300));

        // one already past is due now, and the ones after count from there
        let late = start + Duration::from_secs(5);
        let now = due_after(due, Duration::from_millis(100), late);

        assert_eq!(now, late);
        assert_eq!(
            due_after(now, Duration::from_millis(100), late),
            late + Duration::from_millis(100)
        );
    }

    // a moving wallpaper pauses while the session is locked, in the overview or under a fullscreen
    // window, any of them alone, and the shot on screen stays
    #[test]
    fn a_moving_wallpaper_pauses_while_it_is_not_looked_at() {
        assert!(advancing_now(false, false, false));
        assert!(!advancing_now(true, false, false));
        assert!(!advancing_now(false, true, false));
        assert!(!advancing_now(false, false, true));
        assert!(!advancing_now(true, true, true));
    }

    // a GIF's shots follow each other on the one picture, and each hands its own delay
    #[test]
    fn a_gifs_shots_follow_each_other() {
        let bytes = gif(2);

        let (width, height) = gif_size(&bytes).expect("a picture size");
        let mut canvas = Canvas::new(width, height).expect("a canvas");

        let mut shots = Vec::new();

        assert!(gif_pass(&bytes, &mut canvas, &mut |shot| {
            shots.push(shot);

            true
        }));

        assert_eq!(shots.len(), 2);
        assert_eq!(shots[0].pixels.len(), 4 * 4 * 4);
        assert_eq!(shots[0].delay, Duration::from_millis(100));

        // white, as the file's own table says
        assert_eq!(&shots[1].pixels[..4], &[255, 255, 255, 255]);
    }

    // an APNG's shots are composed as its frame controls say, and hand their own delays
    #[test]
    fn an_apngs_shots_follow_each_other() {
        let bytes = apng(2);

        let mut canvas = Canvas::new(4, 4).expect("a canvas");
        let mut shots = Vec::new();

        assert!(apng_pass(&bytes, &mut canvas, &mut |shot| {
            shots.push(shot);

            true
        }));

        assert_eq!(shots.len(), 2);

        // the first shot's own control is the encoder's, 1/30 of a second; the second is the delay
        // the test asked for
        assert_eq!(shots[0].delay, Duration::from_secs(1) / 30);
        assert_eq!(shots[1].delay, Duration::from_millis(150));

        // white, then black drawn over it
        assert_eq!(&shots[0].pixels[..4], &[255, 255, 255, 255]);
        assert_eq!(&shots[1].pixels[..4], &[0, 0, 0, 255]);
    }

    // a shot that is clear leaves what is under it, and one that is solid replaces it
    #[test]
    fn a_clear_shot_leaves_what_is_under_it() {
        let mut under = vec![10, 20, 30, 255, 40, 50, 60, 255];
        let over = vec![200, 100, 0, 0, 0, 0, 0, 255];

        blend(&mut under, &over);

        assert_eq!(under, [10, 20, 30, 255, 0, 0, 0, 255]);
    }

    // a shot cleared by its disposal shows the picture behind it, not what it drew before
    #[test]
    fn a_disposal_to_the_background_clears_a_shots_place() {
        let mut canvas = Canvas::new(2, 2).expect("a canvas");

        canvas.draw((0, 0), (2, 2), &[255; 16], false);
        canvas.clear((0, 0), (1, 1));

        assert_eq!(
            canvas.pixels,
            [
                0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
            ]
        );
    }

    // the file is told from its own bytes on disk, and a name that says nothing of what it holds
    #[test]
    fn a_file_is_told_from_what_it_holds() {
        let file = temp(".txt", &gif(2));

        assert!(matches!(
            inspect(&file.path, &Ring::default()),
            Inspection::Moving {
                kind: Kind::Gif,
                ..
            }
        ));
    }

    // a video is told by its container, whichever name the file has
    #[test]
    fn a_video_is_told_by_its_container() {
        assert!(container(b"\0\0\0\x18ftypmp42"));
        assert!(container(&[0x1a, 0x45, 0xdf, 0xa3, 0x01, 0x02]));
        assert!(container(b"RIFF\0\0\0\0AVI "));
        assert!(container(b"OggS\0\x02"));
        assert!(container(b"FLV\x01\x05"));
        assert!(container(&[0x00, 0x00, 0x01, 0xba, 0x44]));

        // a GIF, a PNG and a still are not videos
        assert!(!container(&gif(2)));
        assert!(!container(&apng(2)));
        assert!(!container(b"not a picture"));
    }

    // a video's shot stays for its own rate, bounded at both ends so no file asks for endless
    // frames or for one picture a minute
    #[test]
    fn a_videos_delay_is_its_rate_bounded() {
        assert_eq!(
            frame_delay(30.0),
            (Duration::from_secs_f64(1.0 / 30.0), false)
        );
        assert_eq!(
            frame_delay(240.0),
            (Duration::from_secs_f64(1.0 / MOST_FPS), true)
        );
        assert_eq!(frame_delay(0.5), (Duration::from_secs(1), false));

        // a rate that says nothing is SOME_FPS
        assert_eq!(
            frame_delay(0.0),
            (Duration::from_secs_f64(1.0 / SOME_FPS), false)
        );
        assert_eq!(rate("0/0"), None);
        assert_eq!(rate("30000/1001"), Some(30000.0 / 1001.0));
    }

    // ffmpeg reads only the local file: no shell, one argument per word, and the file's protocol
    #[test]
    fn a_videos_arguments_read_only_its_local_file() {
        let args = ffmpeg_args(Path::new("/tmp/clip.mp4"), false);

        let input = args.iter().position(|arg| arg == "-i").expect("an input");

        assert_eq!(
            args.get(input + 1),
            Some(&OsString::from("file:/tmp/clip.mp4"))
        );

        let protocol = args
            .iter()
            .position(|arg| arg == "-protocol_whitelist")
            .expect("a protocol list");

        assert_eq!(args.get(protocol + 1), Some(&OsString::from("file")));
        assert!(!args.iter().any(|arg| arg == "-r"));

        // a file asking for more than MOST_FPS is capped rather than decoded faster
        let fast = ffmpeg_args(Path::new("/tmp/clip.mp4"), true);

        assert!(fast.iter().any(|arg| arg == "-r"));
    }

    #[test]
    fn fade_tracks_animation_speed_and_skips_reduced_motion() {
        let mut config = crate::config::Config {
            animation_speed: 50,
            ..Default::default()
        };
        assert_eq!(fade_opacity(FADE, &config), Some(0.5));
        assert_eq!(fade_opacity(FADE * 2, &config), None);

        config.animation_speed = 200;
        assert_eq!(fade_opacity(FADE / 2, &config), None);
        config.island.motion = Mode::Reduced;
        assert_eq!(fade_opacity(Duration::ZERO, &config), None);
    }

    // a fade leaves and lands softly, from none to all of the new shot
    #[test]
    fn a_fade_eases_to_its_end() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(0.5), 0.5);
        assert_eq!(ease(1.0), 1.0);

        let mut last = 0.0;

        for step in 0..=10 {
            let now = ease(step as f32 / 10.0);

            assert!(now >= last);

            last = now;
        }
    }

    // a window pauses the wallpaper only when its tile covers the whole output
    #[test]
    fn a_window_fills_an_output_only_when_its_tile_does() {
        assert!(fills_tile((1920.0, 1080.0), 1920, 1080, 1.0));
        assert!(fills_tile((1920.0, 1080.0), 1920, 1080, 0.5));
        assert!(!fills_tile((1280.0, 1080.0), 1920, 1080, 1.0));
        assert!(!fills_tile((1920.0, 720.0), 1920, 1080, 1.0));
    }

    // a picture fits only when it is under the runtime's cap, and an empty one never does
    #[test]
    fn a_picture_fits_only_under_the_cap() {
        assert!(fits(4, 4));
        assert!(!fits(0, 4));
        assert!(!fits(u32::MAX, u32::MAX));
    }

    // a file written for a test, removed when it is dropped
    struct Temp {
        path: PathBuf,
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }

    fn temp(extension: &str, bytes: &[u8]) -> Temp {
        static NEXT: AtomicU64 = AtomicU64::new(0);

        let path = std::env::temp_dir().join(format!(
            "kanade-moving-test-{}-{}{extension}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));

        fs::write(&path, bytes).expect("a file to write");

        Temp { path }
    }

    // a GIF of one white 4 by 4 shot per `shots`, each showing for 100 ms
    fn gif(shots: usize) -> Vec<u8> {
        let mut bytes = Vec::new();

        {
            let mut encoder =
                gif::Encoder::new(&mut bytes, 4, 4, &[0, 0, 0, 255, 255, 255]).expect("an encoder");

            for _ in 0..shots {
                let mut frame = gif::Frame::from_indexed_pixels(4, 4, vec![1; 16], None);

                frame.delay = 10;

                encoder.write_frame(&frame).expect("a shot");
            }
        }

        bytes
    }

    // a PNG of `shots` white 4 by 4 pictures, the second black over the first, 150 ms after it
    fn apng(shots: u32) -> Vec<u8> {
        let mut bytes = Vec::new();

        {
            let mut encoder = png::Encoder::new(&mut bytes, 4, 4);

            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);

            if shots > 1 {
                encoder.set_animated(shots, 0).expect("an animation");
            }

            let mut writer = encoder.write_header().expect("a header");

            writer.write_image_data(&[255; 64]).expect("a picture");

            if shots > 1 {
                writer.set_frame_delay(15, 100).expect("a delay");
                writer
                    .write_image_data(&[0, 0, 0, 255].repeat(16))
                    .expect("a shot");
            }

            writer.finish().expect("the end");
        }

        bytes
    }
}
