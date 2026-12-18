//! The lock's own Wayland client, on its own thread: it holds `ext-session-lock`, makes a lock
//! surface for every output as soon as a lock is asked, and commits a frame to each the moment
//! niri sizes it, so niri never waits on one nor shows red. Backdrops and faces are worked out
//! by a worker as scenes arrive, unlocked too, so the first frame shows them.

use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, FrameCallbackData};
use smithay_client_toolkit::output::{OutputHandler, OutputInfo, OutputState};
use smithay_client_toolkit::reexports::calloop::channel::{self, Channel, Event};
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, LoopHandle, RegistrationToken};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers,
};
use smithay_client_toolkit::seat::pointer::cursor_shape::CursorShapeManager;
use smithay_client_toolkit::seat::pointer::{
    AxisScroll, PointerEvent, PointerEventKind, PointerHandler,
};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
    SessionLockSurfaceConfigure,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_registry, registry_handlers};
use tiny_skia::{BlendMode, IntRect, Pixmap, PixmapPaint, Transform as TinyTransform};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_keyboard::WlKeyboard;
use wayland_client::protocol::wl_output::{Transform, WlOutput};
use wayland_client::protocol::wl_pointer::WlPointer;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_shm::Format;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{
    Shape, WpCursorShapeDeviceV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::{self, WpViewport};
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use zeroize::{Zeroize, Zeroizing};

use crate::paint::{self, Faces, Field, Look};
use crate::picture;
use crate::stage::{Stage, Step};
use crate::text::Font;
use crate::wake::{Pointer, Wake};
use crate::{
    Ask, Backdrop, Decode, Fonts, Image, Input, MediaControl, News, Report, Scene, Submit, Touch,
};

// how long the caret shows, then hides
const BLINK: Duration = Duration::from_millis(530);

// the most bytes a password typed holds, so its buffer never grows and leaves a copy behind
const LONGEST: usize = 1024;

// how large a face is kept, decoded, before it is cut round at each output's size
const FACE: u32 = 256;

// the longest side an svg wallpaper is drawn at: sharp enough to cover a 4K output
const VECTOR: u32 = 3840;

// a lock surface, on one output
struct Screen {
    output: WlOutput,
    surface: SessionLockSurface,
    viewport: Option<WpViewport>,

    // its size, in logical pixels, once niri said it
    size: Option<(u32, u32)>,

    // a frame was committed that niri has not shown yet, and another is wanted after it
    shown: bool,
    owed: bool,
    moving: bool,

    // the last frame without its caret, which a blink draws again with the caret toggled
    base: Option<Base>,
}

struct Base {
    pixmap: Pixmap,
    second: Option<u64>,
    effects: paint::Frame,

    // nothing but the caret changed since it was painted
    fresh: bool,

    // the caret bounds drawn on the last committed frame, if any
    caret: Option<IntRect>,
}

// what a backdrop is worked out for: the backdrop, at a size in physical pixels and a scale
#[derive(Debug, Clone, PartialEq)]
struct Key {
    backdrop: Backdrop,
    mask: Option<Image>,
    placement: crate::Placement,
    size: (u32, u32),
    scale: f32,
}

struct Prepared {
    background: Pixmap,
    subject: Option<tiny_skia::Mask>,
}

fn cache_backdrop(
    asked: &mut HashMap<String, Key>,
    cache: &mut HashMap<String, (Key, Prepared)>,
    output: String,
    key: Key,
    prepared: Prepared,
) {
    let Some(request) = asked.get(&output) else {
        return;
    };
    if request == &key {
        asked.remove(&output);
    }
    cache.insert(output, (key, prepared));
}

fn prepared_for<'a>(
    cached: Option<&'a (Key, Prepared)>,
    mask: Option<&Image>,
    backdrop: &Backdrop,
    placement: crate::Placement,
    size: (u32, u32),
    scale: f32,
) -> Option<&'a Prepared> {
    let (key, prepared) = cached?;
    (key.mask.as_ref() == mask
        && key.backdrop == *backdrop
        && key.placement == placement
        && key.size == size
        && key.scale == scale)
        .then_some(prepared)
}

// the worker's tasks and what came of them
enum Job {
    Backdrop { output: String, key: Key },
    Face(Image),
}

enum Done {
    Backdrop {
        output: String,
        key: Key,
        prepared: Option<Prepared>,
    },
    Face(Image, Option<Pixmap>),
}

// how a frame's bytes are laid out in shared memory
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    // red, green, blue, alpha in memory, as tiny-skia draws
    Rgba,
    Bgra,
}

struct Presentation {
    scene: Scene,
    mask: Option<Image>,
    effects: crate::Effects,
    sample: crate::Sample,
}

impl Presentation {
    fn frame(
        &self,
        size: (f32, f32),
        now: Instant,
        elapsed: Duration,
        dark: bool,
    ) -> (paint::Frame, bool) {
        let spectrum =
            !dark && self.effects.spectrum && paint::player::spectrum_visible(size, &self.scene);
        let animated = !dark && self.effects.animated;
        let frame = paint::Frame {
            depth: self.effects.depth,
            phase: animated.then(|| {
                const PERIOD_MS: u128 = 18_000;
                (elapsed.as_millis() % PERIOD_MS) as f32 * std::f32::consts::TAU / PERIOD_MS as f32
            }),
            bars: if spectrum {
                guarded(|| (self.sample)(now))
            } else {
                None
            },
        };
        // Blinks renew demand while the sink starts or is unavailable.
        (frame, animated || frame.bars.is_some())
    }
}

struct SeatOwned<S, T> {
    seat: S,
    device: T,
}

impl<S: PartialEq, T> SeatOwned<S, T> {
    fn take_if_seat(slot: &mut Option<Self>, seat: &S) -> Option<T> {
        if slot.as_ref().is_some_and(|owned| owned.seat == *seat) {
            slot.take().map(|owned| owned.device)
        } else {
            None
        }
    }
}

fn password_for_submit(bytes: &[u8]) -> Option<Zeroizing<String>> {
    match String::from_utf8(bytes.to_vec()) {
        Ok(password) => Some(Zeroizing::new(password)),
        Err(error) => {
            error.into_bytes().zeroize();
            None
        }
    }
}

struct State {
    connection: Connection,
    queue: QueueHandle<State>,
    events: LoopHandle<'static, State>,

    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    compositor: CompositorState,
    shm: Shm,
    locks: SessionLockState,
    viewporter: Option<WpViewporter>,
    cursors: Option<CursorShapeManager>,
    pool: Option<SlotPool>,
    order: Order,

    // the lock asked for or held, there while `stage` is not unlocked
    stage: Stage,
    lock: Option<SessionLock>,
    screens: Vec<Screen>,

    keyboard: Option<SeatOwned<WlSeat, WlKeyboard>>,
    pointer: Option<SeatOwned<WlSeat, (WlPointer, Option<WpCursorShapeDeviceV1>)>>,
    control: bool,
    caps_lock: bool,

    // the password typed, as UTF-8, zeroed whenever it empties or drops
    password: Zeroizing<Vec<u8>>,

    // the caret shows, and the timer blinking it while locked
    caret: bool,
    blink: Option<RegistrationToken>,

    // the last password refused shakes the field from then
    refused: Option<u64>,
    shake: Option<Instant>,

    scenes: HashMap<String, Presentation>,
    animation: Option<RegistrationToken>,
    start: Instant,
    dark: bool,
    // the fonts of the last scene, and their faces unless they did not read
    fonts: Option<(Fonts, Option<Faces>)>,
    font_files: HashMap<PathBuf, Arc<[u8]>>,

    // each output's backdrop worked out, and the one the worker was last asked for or failed on
    prepared: HashMap<String, (Key, Prepared)>,
    asked: HashMap<String, Key>,
    faces: HashMap<Image, Option<Pixmap>>,

    // each face cut round, at the size each output's scale draws it
    rounds: HashMap<(Image, u32), Option<Pixmap>>,

    work: mpsc::Sender<Job>,
    submit: Submit,
    report: Report,
    touch: Touch,

    // the key that wakes the monitors, which is not typed, and where the pointer was last counted
    wake: Wake,
    hand: Pointer,

    // the lock cannot go on, so its thread ends, saying it is gone
    dead: bool,
}

/*
 * the lock's thread: connects, says whether it could, then runs until the connection is gone. A
 * lock held then stays held by niri, and is asked again by the shell's next start
 */
pub(crate) fn run(
    asked: Channel<Ask>,
    decode: Decode,
    submit: Submit,
    report: Report,
    touch: Touch,
    started: &mpsc::Sender<Result<(), String>>,
    up: &AtomicBool,
) {
    let (mut events, mut state) = match connect(asked, decode, submit, report, touch) {
        Ok(connected) => connected,
        Err(error) => {
            let _ = started.send(Err(error));
            return;
        }
    };
    let _ = started.send(Ok(()));
    up.store(true, Ordering::Relaxed);

    while !state.dead && events.dispatch(None, &mut state).is_ok() {}

    eprintln!("kanade: the lock lost its connection to the compositor, or its worker");
    (state.report)(News::Gone);
}

fn connect(
    asked: Channel<Ask>,
    decode: Decode,
    submit: Submit,
    report: Report,
    touch: Touch,
) -> Result<(EventLoop<'static, State>, State), String> {
    let connection = Connection::connect_to_env()
        .map_err(|error| format!("cannot connect to the compositor: {error}"))?;
    let (globals, queue) = registry_queue_init::<State>(&connection)
        .map_err(|error| format!("cannot list the compositor's globals: {error}"))?;
    let handle = queue.handle();

    let events: EventLoop<'static, State> = EventLoop::try_new()
        .map_err(|error| format!("cannot start the lock's event loop: {error}"))?;

    let has = |interface: &str| {
        globals
            .contents()
            .with_list(|list| list.iter().any(|global| global.interface == interface))
    };
    if !has("ext_session_lock_manager_v1") {
        return Err(String::from("the compositor has no ext-session-lock"));
    }

    let compositor = CompositorState::bind(&globals, &handle)
        .map_err(|error| format!("no wl_compositor: {error}"))?;
    let shm = Shm::bind(&globals, &handle).map_err(|error| format!("no wl_shm: {error}"))?;
    let viewporter = globals.bind::<WpViewporter, _, _>(&handle, 1..=1, ()).ok();
    let cursors = CursorShapeManager::bind(&globals, &handle).ok();

    WaylandSource::new(connection.clone(), queue)
        .insert(events.handle())
        .map_err(|error| format!("cannot listen to the compositor: {error}"))?;

    events
        .handle()
        .insert_source(asked, |event, _, state: &mut State| {
            if let Event::Msg(ask) = event {
                state.ask(ask);
            }
        })
        .map_err(|error| format!("cannot listen to the shell: {error}"))?;

    // the worker, which hands back what it worked out to this thread
    let (work, jobs) = mpsc::channel();
    let (done, finished) = channel::channel();
    thread::Builder::new()
        .name(String::from("kanade-lock-backdrops"))
        .spawn(move || prepare(&jobs, &done, decode))
        .map_err(|error| format!("cannot start the lock's worker: {error}"))?;
    events
        .handle()
        .insert_source(finished, |event, _, state: &mut State| match event {
            Event::Msg(done) => state.done(done),

            // the worker ended, as by a panic: no backdrop would be worked out again
            Event::Closed => state.dead = true,
        })
        .map_err(|error| format!("cannot listen to the lock's worker: {error}"))?;

    let state = State {
        connection,
        queue: handle.clone(),
        events: events.handle(),
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &handle),
        seats: SeatState::new(&globals, &handle),
        compositor,
        shm,
        locks: SessionLockState::new(&globals, &handle),
        viewporter,
        cursors,
        pool: None,
        order: Order::Bgra,
        stage: Stage::Unlocked,
        lock: None,
        screens: Vec::new(),
        keyboard: None,
        pointer: None,
        control: false,
        caps_lock: false,
        password: Zeroizing::new(Vec::with_capacity(LONGEST)),
        caret: true,
        blink: None,
        refused: None,
        shake: None,
        scenes: HashMap::new(),
        animation: None,
        start: Instant::now(),
        dark: false,
        fonts: None,
        font_files: HashMap::new(),
        prepared: HashMap::new(),
        asked: HashMap::new(),
        faces: HashMap::new(),
        rounds: HashMap::new(),
        work,
        submit,
        report,
        touch,
        wake: Wake::default(),
        hand: Pointer::default(),
        dead: false,
    };

    Ok((events, state))
}

/*
 * the worker: decodes wallpapers and faces and works out each output's backdrop, only the newest
 * asked of each output when several wait. A wallpaper stays decoded for the outputs of one batch of
 * jobs, then goes: a lock draws from the backdrops, so keeping it would only hold a full size picture
 */
fn prepare(jobs: &mpsc::Receiver<Job>, done: &channel::Sender<Done>, decode: Decode) {
    // the wallpaper decoded for this batch, from the file as it was then written
    let mut decoded: Option<(Image, Option<Pixmap>)> = None;

    while let Ok(first) = jobs.recv() {
        let mut waiting = vec![first];
        waiting.extend(jobs.try_iter());

        // only the newest backdrop of each output
        let mut newest: HashMap<String, usize> = HashMap::new();
        for (index, job) in waiting.iter().enumerate() {
            if let Job::Backdrop { output, .. } = job {
                newest.insert(output.clone(), index);
            }
        }

        for (index, job) in waiting.into_iter().enumerate() {
            let finished = match job {
                Job::Backdrop { output, key } => {
                    if newest.get(&output) != Some(&index) {
                        continue;
                    }

                    let wallpaper = match &key.backdrop {
                        Backdrop::Wallpaper { image, .. } => {
                            if decoded.as_ref().is_none_or(|(kept, _)| kept != image) {
                                // the last one let go of first, so two are never held at once
                                drop(decoded.take());
                                let pixmap = guarded(|| {
                                    decode(&image.path, VECTOR).and_then(|picture| picture.pixmap())
                                });
                                decoded = Some((image.clone(), pixmap));
                            }
                            decoded.as_ref().and_then(|(_, pixmap)| pixmap.as_ref())
                        }
                        Backdrop::Solid(_) => None,
                    };

                    let prepared = guarded(|| {
                        picture::prepare(
                            &key.backdrop,
                            wallpaper,
                            key.size,
                            key.scale,
                            key.placement,
                        )
                    });
                    let prepared = prepared.map(|background| {
                        let subject = guarded(|| {
                            let image = key.mask.as_ref()?;
                            picture::subject(wallpaper?, &decode(&image.path, VECTOR)?, key.size)
                        });
                        Prepared {
                            background,
                            subject,
                        }
                    });
                    Done::Backdrop {
                        output,
                        key,
                        prepared,
                    }
                }
                Job::Face(image) => {
                    let face = guarded(|| {
                        decode(&image.path, FACE)
                            .and_then(|picture| picture.pixmap())
                            .and_then(|pixmap| picture::cover(&pixmap, FACE, FACE))
                    });
                    Done::Face(image, face)
                }
            };

            if done.send(finished).is_err() {
                return;
            }
        }

        decoded = None;
    }
}

// a black frame `width` by `height`
fn black((width, height): (u32, u32)) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(width.max(1), height.max(1))?;
    pixmap.fill(tiny_skia::Color::BLACK);
    Some(pixmap)
}

/*
 * `data`, a frame's pixels, into `buffer`, which the pool rounds up to 64 bytes: it is longer than
 * the image, and the padding past it is not drawn from, so only the front is written. `false` if
 * the buffer is shorter than the image, which no surface is drawn from at all
 */
fn filled(buffer: &mut [u8], data: &[u8]) -> bool {
    match buffer.get_mut(..data.len()) {
        Some(to) => {
            to.copy_from_slice(data);
            true
        }
        None => false,
    }
}

fn filled_bgra(buffer: &mut [u8], data: &[u8]) -> bool {
    let Some(dst) = buffer.get_mut(..data.len()) else {
        return false;
    };
    let (to, _) = dst.as_chunks_mut::<4>();
    let (from, _) = data.as_chunks::<4>();
    for (to, from) in to.iter_mut().zip(from) {
        *to = [from[2], from[1], from[0], from[3]];
    }
    true
}

fn buffer_dimensions(width: u32, height: u32) -> Option<(i32, i32, i32, usize)> {
    let stride = width.checked_mul(4)?;
    let bytes = stride
        .checked_mul(height)
        .and_then(|total| usize::try_from(total).ok())?;
    let w = i32::try_from(width).ok()?;
    let h = i32::try_from(height).ok()?;
    let s = i32::try_from(stride).ok()?;
    Some((w, h, s, bytes))
}

fn is_clear_shortcut(keysym: Keysym, control: bool) -> bool {
    control && matches!(keysym, Keysym::u | Keysym::U)
}

/*
 * `work`, or none if it panicked: a picture that crashes its decoder or the drawing only goes
 * undrawn, never ends the lock, which would crash again on the same picture as the shell restarts
 */
fn guarded<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    panic::catch_unwind(AssertUnwindSafe(work)).ok().flatten()
}

// whether an output turned a quarter, so its mode is the other way round from its logical size
fn turned(transform: Transform) -> bool {
    matches!(
        transform,
        Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
    )
}

/*
 * physical pixels per logical one on an output: its mode over its logical size, which a
 * fractional scale needs; else its whole scale
 */
fn scale(info: &OutputInfo) -> f32 {
    let mode = info.modes.iter().find(|mode| mode.current);

    match (mode, info.logical_size) {
        (Some(mode), Some((width, _))) if width > 0 => {
            let across = if turned(info.transform) {
                mode.dimensions.1
            } else {
                mode.dimensions.0
            };
            across as f32 / width as f32
        }
        _ => info.scale_factor.max(1) as f32,
    }
}

impl State {
    fn ask(&mut self, ask: Ask) {
        match ask {
            Ask::Lock(request) => self.lock(request),
            Ask::Unlock => {
                let step = self.stage.unlock();
                self.step(step);
            }
            Ask::Scene(output, scene, effects, sample, mask) => {
                self.scene(output, *scene, effects, sample, mask)
            }
            Ask::Dark(true) => {
                // with no lock there is no field to type in, and no key here to wake them by
                if self.lock.is_some() {
                    self.dark = true;
                    self.wake.dark();
                }
            }
            Ask::Dark(false) => {
                self.wake.lit(Instant::now());
                if std::mem::take(&mut self.dark) {
                    self.repaint();
                }
            }
        }
    }

    fn lock(&mut self, request: u64) {
        let step = self.stage.lock(request);
        self.step(step);
    }

    // does what the stage said
    fn step(&mut self, step: Step) {
        match step {
            Step::Nothing => {}
            Step::Tell(news) => (self.report)(news),
            Step::Ask => self.ask_lock(),
            Step::End(news) => {
                // `unlock` ends a lock niri holds; `destroy` after `locked` is a protocol error
                if let Some(lock) = self.lock.take() {
                    lock.unlock();
                }
                self.forget();
                if matches!(news, News::Unlocked(_)) {
                    // A queued/flushed unlock is not confirmation. Only report it after the
                    // compositor processed all preceding requests on this same connection.
                    self.connection.display().sync(&self.queue, news);
                } else {
                    (self.report)(news);
                }
                let _ = self.connection.flush();
            }
        }
    }

    // asks niri for a lock, with a surface on every output
    fn ask_lock(&mut self) {
        let lock = match self.locks.lock(&self.queue) {
            Ok(lock) => lock,
            Err(error) => {
                eprintln!("kanade: niri offers no session lock, so the lock is refused: {error}");
                let step = self.stage.refused();
                self.step(step);
                return;
            }
        };

        let outputs: Vec<WlOutput> = self.outputs.outputs().collect();
        for output in outputs {
            self.cover(&lock, output);
        }

        self.lock = Some(lock);
        self.clear();
        self.wake.reset();
        self.caret = true;
        self.shake = None;
        self.start_blinking();
        let _ = self.connection.flush();
    }

    // a lock surface on `output`, unless it has one: a second is a protocol error
    fn cover(&mut self, lock: &SessionLock, output: WlOutput) {
        if self.screens.iter().any(|screen| screen.output == output) {
            return;
        }

        let surface = self.compositor.create_surface(&self.queue);
        let viewport = self
            .viewporter
            .as_ref()
            .map(|viewporter| viewporter.get_viewport(&surface, &self.queue, ()));
        let surface = lock.create_lock_surface(surface, &output, &self.queue);

        self.screens.push(Screen {
            output,
            surface,
            viewport,
            size: None,
            shown: false,
            owed: false,
            moving: false,
            base: None,
        });
    }

    // drops the lock surfaces and what was typed in them
    fn forget(&mut self) {
        for screen in self.screens.drain(..) {
            if let Some(viewport) = screen.viewport {
                viewport.destroy();
            }
        }

        // the frames' memory too, until the next lock
        self.pool = None;

        self.clear();
        self.wake.reset();
        self.hand.left();
        self.dark = false;
        if let Some(timer) = self.animation.take() {
            self.events.remove(timer);
        }
        if let Some(blink) = self.blink.take() {
            self.events.remove(blink);
        }
    }

    fn start_blinking(&mut self) {
        if self.blink.is_some() {
            return;
        }

        let blinking =
            self.events
                .insert_source(Timer::from_duration(BLINK), |_, _, state: &mut State| {
                    state.caret = !state.caret;
                    state.repaint();
                    TimeoutAction::ToDuration(BLINK)
                });
        self.blink = blinking.ok();
    }

    fn animate(&mut self) {
        if self.animation.is_some() {
            return;
        }
        // CPU surfaces share a bounded timer. A pending compositor callback applies backpressure.
        const FRAME: Duration = Duration::from_millis(80);
        self.animation = self
            .events
            .insert_source(Timer::from_duration(FRAME), |_, _, state: &mut State| {
                if state.dark
                    || !state
                        .screens
                        .iter()
                        .any(|screen| screen.moving && !screen.shown)
                {
                    state.animation = None;
                    return TimeoutAction::Drop;
                }
                for index in 0..state.screens.len() {
                    let screen = &state.screens[index];
                    if screen.moving && !screen.shown {
                        state.draw_frame(index, true);
                    }
                }
                TimeoutAction::ToDuration(FRAME)
            })
            .ok();
    }

    fn scene(
        &mut self,
        output: String,
        scene: Scene,
        effects: crate::Effects,
        sample: crate::Sample,
        mask: Option<Image>,
    ) {
        if let Some(old) = self.scenes.get_mut(&output)
            && old.mask == mask
            && old.scene == scene
            && old.effects == effects
        {
            old.sample = sample;
            return;
        }

        // a password refused since the last scene shakes the field
        if scene.refused == 0 {
            self.shake = None;
        } else if self.refused.is_some_and(|refused| scene.refused > refused) {
            self.shake = Some(Instant::now());
        }
        self.refused = Some(scene.refused);

        if self
            .fonts
            .as_ref()
            .is_none_or(|(fonts, _)| *fonts != scene.fonts)
        {
            self.read_fonts(&scene.fonts);
        }

        if let Some(face) = &scene.face
            && !self.faces.contains_key(face)
        {
            // none until it decodes, so it is asked once
            self.faces.insert(face.clone(), None);
            let _ = self.work.send(Job::Face(face.clone()));
        }

        self.scenes.insert(
            output.clone(),
            Presentation {
                scene,
                mask,
                effects,
                sample,
            },
        );

        // only the faces a scene shows stay decoded
        let shown: Vec<&Image> = self
            .scenes
            .values()
            .filter_map(|p| p.scene.face.as_ref())
            .collect();
        self.faces.retain(|image, _| shown.contains(&image));
        self.rounds.retain(|(image, _), _| shown.contains(&image));

        self.ahead(&output);
        self.redraw();
    }

    fn read_fonts(&mut self, fonts: &Fonts) {
        let mut read = |file: &crate::FontFile| {
            let data = if let Some(bytes) = file.bytes {
                Arc::<[u8]>::from(bytes)
            } else {
                match self.font_files.get(&file.path) {
                    Some(data) => data.clone(),
                    None => {
                        let data: Arc<[u8]> = std::fs::read(&file.path).ok()?.into();
                        self.font_files.insert(file.path.clone(), data.clone());
                        data
                    }
                }
            };
            Font::new(file, data)
        };

        let faces = (|| {
            Some(Faces {
                regular: read(&fonts.regular)?,
                medium: read(&fonts.medium)?,
                semibold: read(&fonts.semibold)?,
                display: read(&fonts.display)?,
                fallbacks: fonts.fallbacks.iter().filter_map(&mut read).collect(),
            })
        })();

        if faces.is_none() {
            eprintln!("kanade: the lock screen's fonts do not read, so it shows no text");
        }
        self.fonts = Some((fonts.clone(), faces));

        // only the files the faces use stay read
        let used: Vec<&Path> = [
            &fonts.regular,
            &fonts.medium,
            &fonts.semibold,
            &fonts.display,
        ]
        .into_iter()
        .chain(&fonts.fallbacks)
        .map(|file| file.path.as_path())
        .collect();
        self.font_files
            .retain(|path, _| used.contains(&path.as_path()));
    }

    // the output named `output` and how its lock surface is drawn: physical size and scale
    fn measure(&self, output: &str) -> Option<((u32, u32), f32)> {
        self.outputs.outputs().find_map(|wl_output| {
            let info = self.outputs.info(&wl_output)?;
            if info.name.as_deref() != Some(output) {
                return None;
            }

            // the size niri gave its lock surface, which it draws at, else the output's
            let configured = self
                .screens
                .iter()
                .find(|screen| screen.output == wl_output)
                .and_then(|screen| screen.size);
            let (width, height) = match configured {
                Some(size) => size,
                None => {
                    let (width, height) = info.logical_size?;
                    (u32::try_from(width).ok()?, u32::try_from(height).ok()?)
                }
            };
            let scale = self.drawn_scale(&info);

            Some((physical((width, height), scale), scale))
        })
    }

    // the scale a lock surface is drawn at: any with the viewporter, else a whole one
    fn drawn_scale(&self, info: &OutputInfo) -> f32 {
        if self.viewporter.is_some() {
            scale(info)
        } else {
            info.scale_factor.max(1) as f32
        }
    }

    // asks the worker for `output`'s backdrop at its size now, unless it has it or was asked
    fn ahead(&mut self, output: &str) {
        if let Some((size, scale)) = self.measure(output) {
            self.ensure(output, size, scale);
        }
    }

    fn ensure(&mut self, output: &str, size: (u32, u32), scale: f32) {
        let Some(presentation) = self.scenes.get(output) else {
            return;
        };

        let key = Key {
            backdrop: presentation.scene.backdrop.clone(),
            mask: presentation.mask.clone(),
            placement: presentation.scene.preferences.placement,
            size,
            scale,
        };
        let have = self
            .prepared
            .get(output)
            .is_some_and(|(have, _)| *have == key);
        let asked = self.asked.get(output) == Some(&key);

        if !have && !asked {
            self.asked.insert(output.to_owned(), key.clone());
            let _ = self.work.send(Job::Backdrop {
                output: output.to_owned(),
                key,
            });
        }
    }

    fn done(&mut self, done: Done) {
        match done {
            Done::Backdrop {
                output,
                key,
                prepared,
            } => {
                match prepared {
                    Some(prepared) => {
                        cache_backdrop(&mut self.asked, &mut self.prepared, output, key, prepared);
                    }
                    // stays asked, so it is not asked again until the backdrop or size changes
                    None => {
                        eprintln!(
                            "kanade: the lock screen's backdrop for {output} cannot be worked \
                             out, too large or failed, so it shows its color"
                        )
                    }
                }
            }
            Done::Face(image, face) => {
                if face.is_none() {
                    eprintln!(
                        "kanade: the lock screen cannot draw the face {}",
                        image.path.display()
                    );
                }
                self.rounds.retain(|(round, _), _| *round != image);
                self.faces.insert(image, face);
            }
        }

        self.redraw();
    }

    // every lock surface drawn again, each as soon as niri showed its last frame
    fn redraw(&mut self) {
        for base in self
            .screens
            .iter_mut()
            .filter_map(|screen| screen.base.as_mut())
        {
            base.fresh = false;
            base.caret = None;
        }

        self.repaint();
    }

    // the same, for a change of the caret alone, which keeps the last frame
    fn repaint(&mut self) {
        for index in 0..self.screens.len() {
            if self.screens[index].shown {
                self.screens[index].owed = true;
            } else {
                self.draw(index);
            }
        }
    }

    fn draw(&mut self, index: usize) {
        self.draw_frame(index, false);
    }

    fn draw_frame(&mut self, index: usize, animation_only: bool) {
        let screen = &self.screens[index];
        let Some((width, height)) = screen.size else {
            return;
        };
        let Some(info) = self.outputs.info(&screen.output) else {
            return;
        };

        let scale = self.drawn_scale(&info);
        let size = physical((width, height), scale);
        let name = info.name.clone().unwrap_or_default();
        self.ensure(&name, size, scale);

        let now = Instant::now();
        let shaken = self
            .shake
            .and_then(|since| paint::shaken(now.duration_since(since).as_secs_f32()));
        if shaken.is_none() {
            self.shake = None;
        }

        // the face cut round once for this size
        let face = self.scenes.get(&name).and_then(|p| p.scene.face.clone());
        let side = paint::avatar(scale);
        if let Some(face) = face.filter(|face| !self.rounds.contains_key(&(face.clone(), side)))
            && let Some(decoded) = self.faces.get(&face)
            && let Some(decoded) = decoded
        {
            let round = picture::round(decoded, side);
            self.rounds.insert((face, side), round);
        }

        let mut under = None;
        let mut prev_caret = None;
        let mut is_kept = false;
        let mut second = None;
        let logical = (width as f32, height as f32);
        let (effects, moving) = self
            .scenes
            .get(&name)
            .map(|p| p.frame(logical, now, now.duration_since(self.start), self.dark))
            .unwrap_or_default();
        self.screens[index].moving = moving;
        if moving {
            self.animate();
        }
        let pixmap = match self.scenes.get(&name) {
            Some(Presentation { scene, mask, .. }) => {
                // Blinks already wake this surface. Keep the frame until the displayed second changes.
                let position = scene
                    .media
                    .as_ref()
                    .and_then(|media| paint::player::progress(logical, media))
                    .map(|progress| progress.position(now));
                second = position.map(|p| p.as_secs());
                if animation_only
                    && self.screens[index].base.as_ref().is_some_and(|base| {
                        base.fresh && base.effects == effects && base.second == second
                    })
                {
                    return;
                }
                let prepared = prepared_for(
                    self.prepared.get(&name),
                    mask.as_ref(),
                    &scene.backdrop,
                    scene.preferences.placement,
                    size,
                    scale,
                );
                let look = Look {
                    scene,
                    effects,
                    position,
                    faces: self.fonts.as_ref().and_then(|(_, faces)| faces.as_ref()),
                    prepared: prepared.map(|p| &p.background),
                    subject: prepared.and_then(|p| p.subject.as_ref()),
                    face: scene
                        .face
                        .clone()
                        .and_then(|face| self.rounds.get(&(face, side))?.as_ref()),
                    field: Field {
                        typed: std::str::from_utf8(&self.password)
                            .map_or(0, |typed| typed.chars().count()),
                        caps_lock: self.caps_lock,
                    },
                    shaken: shaken.unwrap_or(0.0),
                    size: logical,
                    scale,
                };

                // a blink keeps the last frame, which a shake or a change since has outdated
                let previous = self.screens[index].base.take().filter(|base| {
                    base.fresh
                        && base.effects == effects
                        && base.second == second
                        && shaken.is_none()
                        && (base.pixmap.width(), base.pixmap.height()) == size
                });
                prev_caret = previous.as_ref().and_then(|base| base.caret);
                is_kept = previous.is_some();
                let kept = previous.map(|base| base.pixmap);
                let painted = kept.or_else(|| guarded(|| paint::paint(&look, size)));

                painted.map(|mut pixmap| {
                    // the caret over it, the pixels it covers kept to put back
                    if self.caret
                        && let Some(rect) = paint::caret(&look)
                        && let Some(bounds) = rect.round_out()
                        && let Some(behind) = pixmap.clone_rect(bounds)
                    {
                        under = Some((bounds, behind));
                        paint::draw_caret(&mut pixmap, &look, rect);
                    }

                    (pixmap, shaken.is_none())
                })
            }

            // no scene yet: black, as niri's own lock screen
            None => black(size).map(|pixmap| (pixmap, false)),
        };
        let Some((mut pixmap, keep)) = pixmap.or_else(|| black(size).map(|black| (black, false)))
        else {
            eprintln!("kanade: the lock screen of {name} is too large to draw");
            return;
        };

        let next_caret = under.as_ref().map(|(bounds, _)| *bounds);
        let damage = is_kept
            .then(|| caret_damage(prev_caret, next_caret, pixmap.width(), pixmap.height()))
            .flatten();

        let committed = self.commit(index, &pixmap, (width, height), scale, damage);

        // the frame back without its caret, kept for the next blink
        if keep && committed {
            if let Some((bounds, behind)) = under {
                let source = PixmapPaint {
                    blend_mode: BlendMode::Source,
                    ..PixmapPaint::default()
                };
                pixmap.draw_pixmap(
                    bounds.x(),
                    bounds.y(),
                    behind.as_ref(),
                    &source,
                    TinyTransform::identity(),
                    None,
                );
            }
            self.screens[index].base = Some(Base {
                pixmap,
                second,
                effects,
                fresh: true,
                caret: next_caret,
            });
        }
    }

    // `pixmap` shown on the lock surface `index`, `size` logical pixels big
    fn commit(
        &mut self,
        index: usize,
        pixmap: &Pixmap,
        size: (u32, u32),
        scale: f32,
        damage: Option<IntRect>,
    ) -> bool {
        let (width, height) = (pixmap.width(), pixmap.height());
        let Some((w, h, s, bytes)) = buffer_dimensions(width, height) else {
            eprintln!("kanade: the lock screen frame dimensions overflow");
            return false;
        };

        if self.pool.is_none() {
            self.order = if self.shm.formats().contains(&Format::Abgr8888) {
                Order::Rgba
            } else {
                Order::Bgra
            };
            self.pool = SlotPool::new(bytes, &self.shm).ok();
        }
        let Some(pool) = &mut self.pool else {
            eprintln!("kanade: the lock screen has no shared memory to draw in");
            return false;
        };

        let format = match self.order {
            Order::Rgba => Format::Abgr8888,
            Order::Bgra => Format::Argb8888,
        };
        let (buffer, canvas) = match pool.create_buffer(w, h, s, format) {
            Ok(created) => created,
            Err(error) => {
                eprintln!("kanade: the lock screen cannot draw a frame: {error}");
                return false;
            }
        };

        let ok = match self.order {
            Order::Rgba => filled(canvas, pixmap.data()),
            Order::Bgra => filled_bgra(canvas, pixmap.data()),
        };
        if !ok {
            eprintln!("kanade: the lock screen's buffer is smaller than its frame");
            return false;
        }

        let screen = &mut self.screens[index];
        let surface = screen.surface.wl_surface();

        match &screen.viewport {
            Some(viewport) => {
                surface.set_buffer_scale(1);
                viewport.set_destination(size.0 as i32, size.1 as i32);
            }
            None => surface.set_buffer_scale(scale as i32),
        }

        if buffer.attach_to(surface).is_err() {
            return false;
        }
        // `damage_buffer` came in version 4
        if surface.version() >= 4 {
            if let Some(damage) = damage {
                surface.damage_buffer(
                    damage.x(),
                    damage.y(),
                    damage.width() as i32,
                    damage.height() as i32,
                );
            } else {
                surface.damage_buffer(0, 0, width as i32, height as i32);
            }
        } else {
            surface.damage(0, 0, i32::MAX, i32::MAX);
        }
        surface.frame(&self.queue, FrameCallbackData(surface.clone()));
        surface.commit();

        screen.shown = true;
        screen.owed = false;
        let _ = self.connection.flush();
        true
    }

    // the password emptied, every byte it held zeroed first
    fn clear(&mut self) {
        self.password.zeroize();
    }

    /*
     * a key pressed (`press`) or repeating on a lock surface: it is input, which the shell may
     * answer, and unless it is the one that woke the monitors it is typed
     */
    fn pressed(&mut self, event: &KeyEvent, press: bool) {
        if self.lock.is_none() {
            return;
        }

        if press {
            (self.touch)(Input::Touch);
        }

        if !self.wake.key(event.raw_code, Instant::now()) {
            self.key(event);
        }
    }

    // the pointer did something a hand does on a lock surface
    fn handled(&mut self, input: Input) {
        if self.lock.is_none() {
            return;
        }

        self.wake.pointer();
        (self.touch)(input);
    }

    // the lock surface `surface` is, by index
    fn screen_of(&self, surface: &WlSurface) -> Option<usize> {
        self.screens
            .iter()
            .position(|screen| screen.surface.wl_surface() == surface)
    }

    // the media control at `position` on the lock surface `index`, if one is drawn there
    fn media_targets(&self, index: usize, position: (f64, f64)) -> Option<MediaControl> {
        let screen = self.screens.get(index)?;
        let (width, height) = screen.size?;
        let info = self.outputs.info(&screen.output)?;
        let name = info.name.clone().unwrap_or_default();
        let scene = &self.scenes.get(&name)?.scene;

        paint::player::hit(
            (width as f32, height as f32),
            scene.media.as_ref()?,
            scene.preferences.placement,
            position,
        )
    }

    fn key(&mut self, event: &KeyEvent) {
        if self.lock.is_none() {
            return;
        }

        match event.keysym {
            Keysym::Return | Keysym::KP_Enter => self.enter(),
            Keysym::Escape => self.clear(),
            Keysym::BackSpace if self.control => self.clear(),
            Keysym::BackSpace => {
                let end = self.password.len();
                let start = (0..end)
                    .rev()
                    .find(|&at| self.password[at] & 0xC0 != 0x80)
                    .unwrap_or(0);
                self.password[start..].zeroize();
                self.password.truncate(start);
            }
            keysym if is_clear_shortcut(keysym, self.control) => self.clear(),
            // sctk's key event keeps its own copy of the text, freed unzeroed; nothing here can
            // reach it
            _ => {
                let Some(text) = &event.utf8 else {
                    return;
                };
                if self.control || text.chars().any(char::is_control) {
                    return;
                }
                if self.password.len() + text.len() <= LONGEST {
                    self.password.extend_from_slice(text.as_bytes());
                }
            }
        }

        // the caret shows as a key is typed, and blinks again from then
        self.caret = true;
        if let Some(blink) = self.blink.take() {
            self.events.remove(blink);
        }
        self.start_blinking();
        self.redraw();
    }

    // the password goes to the shell, which empties the field if it took it
    fn enter(&mut self) {
        if self.password.is_empty() {
            return;
        }

        // typed from keysyms, so it is UTF-8; otherwise its copy is zeroed and nothing sent
        let Some(password) = password_for_submit(&self.password) else {
            return;
        };
        if (self.submit)(password) {
            self.clear();
        }
    }

    fn acquire_keyboard(&mut self, queue: &QueueHandle<Self>, seat: &WlSeat) {
        if self.keyboard.is_some() {
            return;
        }
        // held keys repeat at the compositor's rate, as Backspace held empties the field
        let keyboard = self.seats.get_keyboard_with_repeat(
            queue,
            seat,
            None,
            self.events.clone(),
            Box::new(|state, _, event| state.pressed(&event, false)),
        );
        match keyboard {
            Ok(keyboard) => {
                self.keyboard = Some(SeatOwned {
                    seat: seat.clone(),
                    device: keyboard,
                });
            }
            Err(error) => eprintln!("kanade: the lock screen has no keyboard: {error}"),
        }
    }

    fn release_keyboard(&mut self, queue: &QueueHandle<Self>, seat: &WlSeat) {
        if let Some(keyboard) = SeatOwned::take_if_seat(&mut self.keyboard, seat) {
            self.control = false;
            if self.caps_lock {
                self.caps_lock = false;
                self.redraw();
            }
            self.wake.left();
            // `release` came in version 3; before it, the keyboard stays until the connection ends
            if keyboard.version() >= 3 {
                keyboard.release();
            }
            let replacement = self.seats.seats().find(|candidate| {
                candidate != seat
                    && self
                        .seats
                        .info(candidate)
                        .is_some_and(|info| info.has_keyboard)
            });
            if let Some(other) = replacement {
                self.acquire_keyboard(queue, &other);
            }
        }
    }

    fn release_pointer(&mut self, seat: &WlSeat) {
        if let Some((pointer, shape)) = SeatOwned::take_if_seat(&mut self.pointer, seat) {
            self.hand.left();
            if let Some(shape) = shape {
                shape.destroy();
            }
            if pointer.version() >= 3 {
                pointer.release();
            }
        }
    }
}

// a logical size in physical pixels
fn physical((width, height): (u32, u32), scale: f32) -> (u32, u32) {
    (
        (width as f32 * scale).round().max(1.0) as u32,
        (height as f32 * scale).round().max(1.0) as u32,
    )
}

fn caret_damage(
    prev: Option<IntRect>,
    next: Option<IntRect>,
    width: u32,
    height: u32,
) -> Option<IntRect> {
    let union = match (prev, next) {
        (Some(a), Some(b)) => IntRect::from_ltrb(
            a.left().min(b.left()),
            a.top().min(b.top()),
            a.right().max(b.right()),
            a.bottom().max(b.bottom()),
        )?,
        (Some(rect), None) | (None, Some(rect)) => rect,
        (None, None) => return None,
    };

    IntRect::from_xywh(0, 0, width, height)?.intersect(&union)
}

impl SessionLockHandler for State {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, lock: SessionLock) {
        // sctk upgrades Weak<SessionLockInner> before dispatching, so a dropped lock cannot fire;
        // guarding on `self.lock` ensures we only step `stage` while holding the active lock.
        if self.lock.is_none() || !lock.is_locked() {
            return;
        }
        let step = self.stage.locked();
        self.step(step);
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        if self.lock.is_none() {
            return;
        }
        let step = self.stage.finished();
        self.step(step);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        let Some(index) = self
            .screens
            .iter()
            .position(|screen| screen.surface.wl_surface() == surface.wl_surface())
        else {
            return;
        };

        self.screens[index].size = Some(configure.new_size);

        // drawn at once, whatever frame is pending: niri waits on it
        self.draw(index);
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        let Some(index) = self
            .screens
            .iter()
            .position(|screen| screen.surface.wl_surface() == surface)
        else {
            return;
        };

        let screen = &mut self.screens[index];
        screen.shown = false;

        if screen.owed || self.shake.is_some() {
            self.draw(index);
        } else if screen.moving && !self.dark {
            self.animate();
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    // an output plugged in while locked gets a lock surface too; any gets its backdrop ahead
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        if let Some(lock) = self.lock.clone() {
            self.cover(&lock, output.clone());
            let _ = self.connection.flush();
        }

        if let Some(name) = self.outputs.info(&output).and_then(|info| info.name) {
            self.ahead(&name);
        }

        // a lock surface sized before its output's info came draws now, not at the next blink
        self.redraw();
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        if let Some(name) = self.outputs.info(&output).and_then(|info| info.name) {
            self.ahead(&name);
        }

        // a lock surface sized before its output's info came draws now, not at the next blink
        self.redraw();
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        self.screens.retain(|screen| {
            let kept = screen.output != output;
            if !kept && let Some(viewport) = &screen.viewport {
                viewport.destroy();
            }
            kept
        });

        if let Some(name) = self.outputs.info(&output).and_then(|info| info.name) {
            // its scene stays, as one for a monitor plugged in again may come first
            self.prepared.remove(&name);
            self.asked.remove(&name);
        }
    }
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        queue: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            self.acquire_keyboard(queue, &seat);
        }

        if capability == Capability::Pointer
            && self.pointer.is_none()
            && let Ok(pointer) = self.seats.get_pointer(queue, &seat)
        {
            let shape = self
                .cursors
                .as_ref()
                .map(|cursors| cursors.get_shape_device(&pointer, queue));
            self.pointer = Some(SeatOwned {
                seat,
                device: (pointer, shape),
            });
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        queue: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            self.release_keyboard(queue, &seat);
        }

        if capability == Capability::Pointer {
            self.release_pointer(&seat);
        }
    }

    fn remove_seat(&mut self, _: &Connection, queue: &QueueHandle<Self>, seat: WlSeat) {
        self.release_keyboard(queue, &seat);
        self.release_pointer(&seat);
    }
}

impl KeyboardHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
        self.control = false;
        if self.caps_lock {
            self.caps_lock = false;
            self.redraw();
        }
        self.wake.left();
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.pressed(&event, true);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.pressed(&event, false);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.wake.released(event.raw_code);
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.control = modifiers.ctrl;

        if self.caps_lock != modifiers.caps_lock {
            self.caps_lock = modifiers.caps_lock;
            self.redraw();
        }
    }
}

impl PointerHandler for State {
    // the arrow over a lock surface, as niri draws none of its own there; and what a hand does
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            match event.kind {
                PointerEventKind::Enter { serial } => {
                    // arriving is no movement, as when a lock surface appears under a still pointer
                    self.hand.entered(event.position);

                    if let Some(owned) = &self.pointer
                        && let Some(shape) = &owned.device.1
                    {
                        shape.set_shape(serial, Shape::Default);
                    }
                }
                PointerEventKind::Leave { .. } => self.hand.left(),
                PointerEventKind::Motion { .. } => {
                    if self.hand.moved(event.position) {
                        self.handled(Input::Touch);
                    }
                }
                PointerEventKind::Press { .. } => {
                    let pressed = self.screen_of(&event.surface).and_then(|control| {
                        self.media_targets(control, event.position)
                            .map(Input::Media)
                    });

                    self.handled(pressed.unwrap_or(Input::Touch));
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    ..
                } => {
                    let turned = |axis: AxisScroll| {
                        axis.absolute != 0.0 || axis.value120 != 0 || axis.discrete != 0
                    };

                    if turned(horizontal) || turned(vertical) {
                        self.handled(Input::Touch);
                    }
                }
                PointerEventKind::Release { .. } => {}
            }
        }
    }
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

impl Dispatch<WlCallback, News> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        news: &News,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            (state.report)(*news);
        }
    }
}

delegate_noop!(State: WpViewporter);

impl Dispatch<WpViewport, ()> for State {
    fn event(
        _: &mut Self,
        _: &WpViewport,
        _: wp_viewport::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_registry!(State);
smithay_client_toolkit::delegate_dispatch2!(State);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_backdrops_leave_detached_outputs_and_newer_requests_alone() {
        let key = Key {
            backdrop: Backdrop::Solid(crate::Color::rgba(0, 0, 0, 255)),
            mask: None,
            placement: crate::Placement::Auto,
            size: (1, 1),
            scale: 1.0,
        };
        let prepared = || Prepared {
            background: Pixmap::new(1, 1).unwrap(),
            subject: None,
        };
        let mut asked = HashMap::from([
            ("gone".to_owned(), key.clone()),
            ("live".to_owned(), key.clone()),
        ]);
        let mut cache = HashMap::new();
        asked.remove("gone");
        cache_backdrop(
            &mut asked,
            &mut cache,
            "gone".into(),
            key.clone(),
            prepared(),
        );
        assert!(!asked.contains_key("gone"));
        assert!(!cache.contains_key("gone"));

        let newer = Key {
            scale: 2.0,
            ..key.clone()
        };
        asked.insert("live".into(), newer.clone());
        cache_backdrop(&mut asked, &mut cache, "live".into(), key, prepared());
        assert_eq!(asked.get("live"), Some(&newer));
        cache_backdrop(
            &mut asked,
            &mut cache,
            "live".into(),
            newer.clone(),
            prepared(),
        );
        assert!(asked.is_empty());
        assert_eq!(cache["live"].0, newer);
    }

    #[test]
    fn pending_or_failed_tone_change_never_reuses_the_previous_backdrop() {
        use crate::Color;
        let wallpaper = |tone| Backdrop::Wallpaper {
            image: Image {
                path: PathBuf::new(),
                modified: None,
            },
            blurred: false,
            shade: Color::rgba(0, 0, 0, 30),
            scrim: Color::rgba(tone, tone, tone, 160),
            otherwise: Color::rgba(tone, tone, tone, 255),
        };
        let size = (8, 8);
        let key = Key {
            backdrop: wallpaper(0),
            mask: None,
            placement: crate::Placement::Auto,
            size,
            scale: 1.0,
        };
        let cached = (
            key,
            Prepared {
                background: Pixmap::new(8, 8).unwrap(),
                subject: None,
            },
        );
        let mask = Image {
            path: "sky.jpg.depth.png".into(),
            modified: None,
        };
        assert!(
            prepared_for(
                Some(&cached),
                Some(&mask),
                &wallpaper(0),
                crate::Placement::Auto,
                size,
                1.0
            )
            .is_none()
        );
        let select = |backdrop: &Backdrop, size, scale| {
            prepared_for(
                Some(&cached),
                None,
                backdrop,
                crate::Placement::Auto,
                size,
                scale,
            )
        };
        assert!(
            prepared_for(
                Some(&cached),
                None,
                &wallpaper(0),
                crate::Placement::Left,
                size,
                1.0
            )
            .is_none()
        );

        // Both pending and failed jobs leave the old entry in the cache.
        assert!(select(&wallpaper(255), size, 1.0).is_none());
        assert!(select(&wallpaper(0), (4, 4), 1.0).is_none());
        assert!(select(&wallpaper(0), size, 2.0).is_none());
        assert!(std::ptr::eq(
            select(&wallpaper(0), size, 1.0).unwrap(),
            &cached.1
        ));
    }

    // the pool rounds a slot up to 64 bytes, so this frame's buffer is 16 bytes longer than it
    #[test]
    fn a_frame_fills_the_front_of_a_rounded_up_buffer() {
        let (width, height) = (1433_u32, 972_u32);
        let mut data = vec![0_u8; (width * height * 4) as usize];
        for (at, byte) in data.iter_mut().enumerate() {
            *byte = at as u8;
        }
        let rounded = data.len().next_multiple_of(64);
        assert!(rounded > data.len());

        let mut buffer = vec![0xAA_u8; rounded];
        assert!(filled(&mut buffer, &data));
        assert_eq!(buffer[..data.len()], data[..]);
        assert!(buffer[data.len()..].iter().all(|byte| *byte == 0xAA));

        assert!(!filled(&mut buffer[..data.len() - 1], &data));
    }

    #[test]
    fn caret_damage_unions_and_clamps_bounds() {
        let a = IntRect::from_xywh(10, 20, 3, 18).unwrap();
        let b = IntRect::from_xywh(14, 18, 4, 22).unwrap();

        assert_eq!(caret_damage(None, None, 100, 100), None);
        assert_eq!(caret_damage(Some(a), None, 100, 100), Some(a));
        assert_eq!(caret_damage(None, Some(b), 100, 100), Some(b));
        assert_eq!(
            caret_damage(Some(a), Some(b), 100, 100),
            IntRect::from_ltrb(10, 18, 18, 40)
        );
        // clamped to the buffer bounds
        assert_eq!(
            caret_damage(Some(a), Some(b), 16, 35),
            IntRect::from_ltrb(10, 18, 16, 35)
        );
        assert_eq!(
            caret_damage(
                Some(IntRect::from_xywh(120, 20, 2, 10).unwrap()),
                None,
                100,
                100
            ),
            None
        );
    }

    #[test]
    fn seat_owned_ignores_other_seat_and_releases_matching_seat() {
        let mut keyboard = Some(SeatOwned {
            seat: 1u32,
            device: "kbd-1",
        });
        let mut pointer = Some(SeatOwned {
            seat: 1u32,
            device: "ptr-1",
        });

        assert_eq!(SeatOwned::take_if_seat(&mut keyboard, &2), None);
        assert_eq!(SeatOwned::take_if_seat(&mut pointer, &2), None);
        assert!(keyboard.is_some());
        assert!(pointer.is_some());

        assert_eq!(SeatOwned::take_if_seat(&mut keyboard, &1), Some("kbd-1"));
        assert!(keyboard.is_none());
        assert_eq!(SeatOwned::take_if_seat(&mut pointer, &1), Some("ptr-1"));
        assert!(pointer.is_none());
    }

    #[test]
    fn password_for_submit_wraps_valid_utf8_and_rejects_invalid() {
        let valid = password_for_submit(b"hunter2").expect("valid utf8");
        assert_eq!(valid.as_str(), "hunter2");

        assert!(password_for_submit(&[0xFF, 0xFE]).is_none());
    }

    #[test]
    fn filled_bgra_swaps_channels_and_rejects_short_buffer() {
        let data = [10u8, 20, 30, 40, 50, 60, 70, 80];
        let mut buf = [0u8; 8];
        assert!(filled_bgra(&mut buf, &data));
        assert_eq!(buf, [30, 20, 10, 40, 70, 60, 50, 80]);

        let mut short = [0u8; 4];
        assert!(!filled_bgra(&mut short, &data));
        assert_eq!(short, [0; 4]);
    }

    #[test]
    fn buffer_dimensions_rejects_overflow() {
        assert_eq!(
            buffer_dimensions(1920, 1080),
            Some((1920, 1080, 7680, 1920 * 1080 * 4))
        );
        assert_eq!(buffer_dimensions(u32::MAX, 1), None);
        assert_eq!(buffer_dimensions(1 << 29, 1), None);
        assert_eq!(buffer_dimensions(100_000, 100_000), None);
    }

    #[test]
    fn ctrl_u_matches_lowercase_and_uppercase() {
        assert!(is_clear_shortcut(Keysym::u, true));
        assert!(is_clear_shortcut(Keysym::U, true));
        assert!(!is_clear_shortcut(Keysym::u, false));
        assert!(!is_clear_shortcut(Keysym::U, false));
        assert!(!is_clear_shortcut(Keysym::a, true));
    }
}
