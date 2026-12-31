//! Static changes share the moving wallpaper's window. Setter and preview decode off the draw thread.
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, LazyLock, OnceLock, Weak, mpsc};
use std::time::{Duration, Instant};

use kanade_runtime::{
    Bitmap, Image, Monitors, clock, queue::Nudge, request_frame, service::Service,
};

use super::{From, Output, Unset};
use crate::config::{self, Transition};
use crate::island::motion::Mode;
use crate::sources::{compositor, niri, umbriel, wallpaper_moving};

const FILE_LIMIT: u64 = 64 << 20;
const PIXEL_BYTES: usize = 256 << 20;
const MAP_WAIT: Duration = Duration::from_millis(120);
static CHANGED: LazyLock<Nudge> = LazyLock::new(Nudge::new);

#[derive(Default)]
pub(super) struct Ticket(Arc<AtomicBool>);

#[derive(Default)]
struct Scenes {
    pending: Vec<(Output, Weak<AtomicBool>)>,
    layers: HashMap<String, Layer>,
}

struct Layer {
    ticket: Arc<AtomicBool>,
    old: Arc<Bitmap>,
    new: Arc<Bitmap>,
    source: PathBuf,
    path: PathBuf,
    position: Duration,
    backwards: bool,
    transition: Transition,
    origin: (f32, f32),
    ready: mpsc::SyncSender<()>,
    mapped: AtomicU8,
    start: Option<Instant>,
    expires: Instant,
}

impl Layer {
    fn position_at(&self, now: Instant) -> Duration {
        let Some(start) = self.start else {
            return self.position;
        };
        let elapsed = now.saturating_duration_since(start);
        if self.backwards {
            self.position.saturating_sub(elapsed)
        } else {
            (self.position + elapsed).min(self.transition.duration)
        }
    }

    // A third selection can reuse the backend's current image, including after a reversal.
    fn destination(&self, old: &Path) -> Option<Arc<Bitmap>> {
        (self.path == old && self.start.is_some()).then(|| {
            if self.backwards {
                self.old.clone()
            } else {
                self.new.clone()
            }
        })
    }

    fn cancel(&mut self, now: Instant) -> bool {
        // Before the backend swap, resume a held reversal toward the source.
        if !self.backwards && self.position.is_zero() {
            return false;
        }
        std::mem::swap(&mut self.source, &mut self.path);
        self.backwards = !self.backwards;
        self.start = Some(now);
        self.expires = now + self.remaining();
        true
    }

    fn remaining(&self) -> Duration {
        if self.backwards {
            self.position
        } else {
            self.transition.duration - self.position
        }
    }

    // Preserve shader inputs in their original order, including the click origin.
    fn retrace(
        &self,
        old: &Path,
        path: &Path,
        ticket: &Ticket,
        ready: &mpsc::SyncSender<()>,
    ) -> Option<Self> {
        if self.path != old || self.source != path || self.start.is_none() {
            return None;
        }
        Some(Self {
            ticket: ticket.0.clone(),
            old: self.old.clone(),
            new: self.new.clone(),
            source: self.path.clone(),
            path: self.source.clone(),
            position: self.position,
            backwards: self.backwards,
            transition: self.transition,
            origin: self.origin,
            ready: ready.clone(),
            mapped: AtomicU8::new(0),
            start: self.start,
            expires: self.expires,
        })
    }

    fn hold(&mut self, now: Instant) {
        // Other outputs may have needed decoding. Sample all retained pairs at publication.
        if self.start.is_some() {
            self.position = self.position_at(now);
            self.backwards = !self.backwards;
            self.start = None;
        }
        self.expires = now + super::LIMIT + MAP_WAIT;
    }
}

impl Service for Scenes {
    fn new() -> Self {
        Self::default()
    }
    const LISTENS: bool = true;

    // A covered or unplugged monitor may never receive another frame callback.
    fn listen() {
        loop {
            let until = {
                let mut scenes = Self::write();
                let before = scenes.layers.len();
                let now = Instant::now();
                scenes.layers.retain(|_, layer| layer.expires > now);
                if before == scenes.layers.len() {
                    scenes.quiet();
                }
                scenes.layers.values().map(|layer| layer.expires).min()
            };
            match until {
                Some(end) => {
                    let _ = CHANGED
                        .receiver()
                        .recv_timeout(end.saturating_duration_since(Instant::now()));
                }
                None => {
                    let _ = CHANGED.receiver().recv();
                }
            }
        }
    }
}

fn targets(output: &Output, name: &str) -> bool {
    match output {
        Output::All => true,
        Output::Named(one) => one == name,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Choice {
    #[default]
    Configured,
    Ripple,
    Dissolve,
    Radial,
}

impl Choice {
    pub fn next(self) -> Self {
        match self {
            Self::Configured => Self::Ripple,
            Self::Ripple => Self::Dissolve,
            Self::Dissolve => Self::Radial,
            Self::Radial => Self::Configured,
        }
    }

    fn apply(self, mut transition: Transition) -> Transition {
        if animate(transition, false) {
            transition.kind = match self {
                Self::Configured => transition.kind,
                Self::Ripple => "ripple",
                Self::Dissolve => "fade",
                Self::Radial => "grow",
            };
        }
        transition
    }
}

fn configured(name: &str) -> Transition {
    let cfg = config::on(name);
    let mut transition = cfg.transition;
    if cfg.island.motion == Mode::Reduced {
        transition.kind = "none";
    }
    transition
}

pub(super) fn plan(
    output: &Output,
    default: Transition,
    choice: Choice,
) -> (Transition, Vec<(String, Transition)>) {
    let monitors: Vec<_> = Monitors::read()
        .all()
        .iter()
        .filter(|m| targets(output, &m.name))
        .map(|m| (m.name.clone(), choice.apply(configured(&m.name))))
        .collect();
    // awww accepts only one effect, so never animate an output that opted out.
    let fallback = match output {
        Output::Named(name) => choice.apply(configured(name)),
        Output::All if monitors.iter().any(|(_, t)| !animate(*t, false)) => Transition {
            kind: "none",
            ..default
        },
        Output::All => choice.apply(default),
    };
    (resolve(fallback), monitors)
}

fn sources<'a>(
    monitors: Vec<(String, Transition)>,
    previous: &'a HashMap<String, PathBuf>,
    path: &'a Path,
) -> impl Iterator<Item = (String, Transition, &'a PathBuf)> {
    monitors.into_iter().filter_map(move |(name, transition)| {
        let old = previous.get(&name)?;
        (old != path && animate(transition, false)).then_some((name, transition, old))
    })
}

impl Scenes {
    fn finish(&mut self, ticket: &Ticket, success: bool, now: Instant) {
        self.layers.retain(|_, layer| {
            if !Arc::ptr_eq(&layer.ticket, &ticket.0) {
                return true;
            }
            if !success {
                return false;
            }
            layer.start = Some(now);
            layer.expires = now + layer.remaining();
            true
        });
    }

    fn replace(&mut self, output: &Output, ticket: &Ticket) {
        self.pending.retain(|(previous, weak)| {
            let Some(cancel) = weak.upgrade() else {
                return false;
            };
            if output == &Output::All || output == previous {
                cancel.store(true, Ordering::Release);
                return false;
            }
            true
        });
        self.pending
            .push((output.clone(), Arc::downgrade(&ticket.0)));
    }
}

pub(super) fn clear(output: &Output) {
    let mut scenes = Scenes::write();
    let before = scenes.layers.len();
    scenes.layers.retain(|name, _| !targets(output, name));
    if before == scenes.layers.len() {
        scenes.quiet();
    }
}

pub(super) fn superseded() -> Unset {
    Unset::Refused(String::from("superseded by a newer wallpaper request"))
}

fn picture(path: &Path, cover: Option<(u32, u32)>, remaining: &mut usize) -> Option<Arc<Bitmap>> {
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > FILE_LIMIT {
        return None;
    }
    let bitmap = kanade_runtime::load_image_cached(path, cover)?;
    *remaining = remaining.checked_sub(bitmap.pixels.len())?;
    Some(bitmap)
}

fn monitor_cover(name: &str) -> Option<(u32, u32)> {
    let (w, h) = wallpaper_moving::effects::cover_size(name);
    (w > 0 && h > 0).then_some((w, h))
}

impl Ticket {
    pub(super) fn new(output: &Output) -> Self {
        let ticket = Self::default();
        let mut scenes = Scenes::write();
        scenes.replace(output, &ticket);
        scenes.quiet();
        ticket
    }

    pub(super) fn current(&self) -> bool {
        !self.0.load(Ordering::Acquire)
    }

    pub(super) fn prepare(
        &self,
        output: &Output,
        previous: &HashMap<String, PathBuf>,
        path: &Path,
        monitors: Vec<(String, Transition)>,
        from: Option<From>,
    ) -> bool {
        let mut pictures = HashMap::new();
        let mut remaining = PIXEL_BYTES;
        let mut layers = HashMap::new();
        let (ready, mapped) = mpsc::sync_channel(monitors.len());
        'monitor: for (name, transition, old) in sources(monitors, previous, path) {
            if let Some(layer) = Scenes::read()
                .layers
                .get(&name)
                .and_then(|layer| layer.retrace(old, path, self, &ready))
            {
                layers.insert(name, layer);
                continue;
            }
            let live = Scenes::read()
                .layers
                .get(&name)
                .and_then(|layer| layer.destination(old))
                .or_else(|| wallpaper_moving::current_shot(&name));
            let cover = monitor_cover(&name);
            for file in [old.as_path(), path] {
                if file == old && live.is_some() {
                    continue;
                }
                let key = (file.to_path_buf(), cover);
                if pictures.contains_key(&key) {
                    continue;
                }
                if !self.current() {
                    return false;
                }
                let Some(image) = picture(file, cover, &mut remaining) else {
                    if file == path {
                        return false;
                    }
                    continue 'monitor;
                };
                pictures.insert(key, image);
            }
            layers.insert(
                name,
                Layer {
                    ticket: self.0.clone(),
                    old: live.unwrap_or_else(|| pictures[&(old.clone(), cover)].clone()),
                    new: pictures[&(path.to_path_buf(), cover)].clone(),
                    source: old.clone(),
                    path: path.to_owned(),
                    position: Duration::ZERO,
                    backwards: false,
                    transition: resolve(transition),
                    origin: origin(from),
                    ready: ready.clone(),
                    mapped: AtomicU8::new(0),
                    start: None,
                    expires: Instant::now(),
                },
            );
        }
        if layers.is_empty() {
            return false;
        }
        let count = layers.len();
        {
            let mut scenes = Scenes::write();
            if !self.current() {
                scenes.quiet();
                return false;
            }
            let now = Instant::now();
            for layer in layers.values_mut() {
                layer.hold(now);
            }
            scenes.layers.retain(|name, _| !targets(output, name));
            scenes.layers.extend(layers);
        }
        CHANGED.nudge();
        // Hold the old picture for a frame before awww swaps the backing image.
        let until = Instant::now() + MAP_WAIT;
        for _ in 0..count {
            if mapped
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .is_err()
            {
                break;
            }
        }
        true
    }

    pub(super) fn cancel(&self) {
        let mut scenes = Scenes::write();
        let now = Instant::now();
        scenes
            .layers
            .retain(|_, layer| !Arc::ptr_eq(&layer.ticket, &self.0) || layer.cancel(now));
        CHANGED.nudge();
    }

    pub(super) fn finish(&self, success: bool) {
        Scenes::write().finish(self, success, Instant::now());
        CHANGED.nudge();
    }
}

fn origin(from: Option<From>) -> (f32, f32) {
    from.map_or((0.5, 0.5), |p| {
        (p.x.clamp(0.0, 1.0), 1.0 - p.y.clamp(0.0, 1.0))
    })
}

pub(crate) enum View<'a> {
    Background,
    // Keep an interrupted change visible until the setter publishes its replacement.
    Pending,
    Preview(&'a Path),
}

pub(crate) fn frame(name: &str, view: View<'_>) -> Option<Image> {
    let scenes = Scenes::read();
    let layer = scenes.layers.get(name)?;
    if matches!(view, View::Preview(path) if path != layer.path)
        || config::on(name).island.motion == Mode::Reduced
    {
        return None;
    }
    let now = clock::now();
    if now >= layer.expires {
        return None;
    }
    if layer.start.is_some() {
        request_frame();
    } else if matches!(view, View::Background) {
        // Each output acknowledges its second draw exactly once.
        match layer.mapped.fetch_max(1, Ordering::Relaxed) {
            0 => request_frame(),
            1 => {
                layer.mapped.store(2, Ordering::Relaxed);
                let _ = layer.ready.try_send(());
            }
            _ => {}
        }
    }
    let progress = layer.position_at(now).as_secs_f32() / layer.transition.duration.as_secs_f32();
    Some(Image::transition(
        layer.old.clone(),
        layer.new.clone(),
        layer.transition.kind,
        progress.clamp(0.0, 1.0),
        layer.origin,
    ))
}

// One picker can be expanded at a time. A trial never touches the setter's
// tickets or layers, and superseded decodes cannot publish into another visit.
#[derive(Default)]
struct Trial {
    request: Option<Arc<TrialRequest>>,
    frame: Option<TrialFrame>,
    failed: bool,
}

struct TrialFrame {
    start: OnceLock<Instant>,
    target: PathBuf,
    old: Arc<Bitmap>,
    new: Arc<Bitmap>,
}

impl TrialFrame {
    fn elapsed(&self, now: Instant) -> Duration {
        let start = self.start.get_or_init(|| {
            TRIAL_CHANGED.nudge();
            now
        });
        now.saturating_duration_since(*start)
    }
}

struct TrialRequest {
    name: String,
    source: PathBuf,
    target: PathBuf,
    transition: Transition,
    origin: (f32, f32),
}

static TRIAL_CHANGED: LazyLock<Nudge> = LazyLock::new(Nudge::new);

fn trial_path(path: &Path) -> Option<PathBuf> {
    if !path.is_file() {
        return None;
    }
    Some(wallpaper_moving::cached_still(path).unwrap_or_else(|| path.to_owned()))
}

impl TrialRequest {
    fn decode(&self) -> Option<TrialFrame> {
        let source = trial_path(&self.source)?;
        let target = trial_path(&self.target)?;
        let cover = monitor_cover(&self.name);
        let mut remaining = PIXEL_BYTES;
        Some(TrialFrame {
            old: wallpaper_moving::current_shot(&self.name)
                .or_else(|| picture(&source, cover, &mut remaining))?,
            new: picture(&target, cover, &mut remaining)?,
            target,
            start: OnceLock::new(),
        })
    }
}

impl Service for Trial {
    fn new() -> Self {
        Self::default()
    }
    fn listen() {
        loop {
            let request = {
                let trial = Self::read();
                TRIAL_CHANGED.clear();
                trial.request.clone()
            };
            let Some(request) = request else {
                let _ = TRIAL_CHANGED.receiver().recv();
                continue;
            };
            let decoded = request.decode();
            let mut trial = Self::write();
            if !trial.current(&request) {
                trial.quiet();
                continue;
            }
            let Some(frame) = decoded else {
                trial.failed = true;
                drop(trial);
                let _ = TRIAL_CHANGED.receiver().recv();
                continue;
            };
            trial.frame = Some(frame);
            drop(trial);
            // A covered picker may never draw. Bound that wait separately from playback.
            let unseen_deadline = Instant::now() + Duration::from_secs(2);
            loop {
                let mut trial = Self::write();
                if !trial.current(&request) {
                    trial.quiet();
                    break;
                }
                let until = trial
                    .frame
                    .as_ref()
                    .and_then(|frame| frame.start.get())
                    .map_or(unseen_deadline, |start| {
                        *start + request.transition.duration
                    });
                let wait = until.saturating_duration_since(Instant::now());
                if wait.is_zero() {
                    trial.clear();
                    break;
                }
                trial.quiet();
                drop(trial);
                let _ = TRIAL_CHANGED.receiver().recv_timeout(wait);
            }
        }
    }
}

impl Trial {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn current(&self, request: &Arc<TrialRequest>) -> bool {
        self.request
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, request))
    }
}

pub(crate) fn can_preview(name: &str) -> bool {
    effect(configured(name))
}

pub(crate) fn preview(name: &str, source: PathBuf, target: PathBuf, picked: super::Picked) {
    let transition = picked.choice.apply(configured(name));
    if source == target || !effect(transition) {
        return;
    }
    static STARTED: std::sync::Once = std::sync::Once::new();
    let mut trial = Trial::write();
    *trial = Trial {
        request: Some(Arc::new(TrialRequest {
            name: name.to_owned(),
            source,
            target,
            transition: resolve(transition),
            origin: origin(picked.from),
        })),
        ..Trial::default()
    };
    TRIAL_CHANGED.nudge();
    drop(trial);
    STARTED.call_once(|| crate::supervise::spawn("wallpaper-preview", Trial::listen));
}

pub(crate) fn cancel_preview() {
    if Trial::read().request.is_some() {
        let mut trial = Trial::write();
        trial.clear();
        TRIAL_CHANGED.nudge();
    }
}

pub(crate) fn preview_status() -> Option<&'static str> {
    let trial = Trial::read();
    trial.request.as_ref()?;
    if trial.failed {
        Some("Preview unavailable")
    } else if trial.frame.is_none() {
        Some("Loading preview")
    } else {
        None
    }
}

pub(crate) fn preview_frame(name: &str, path: &Path) -> Option<Image> {
    let trial = Trial::read();
    let request = trial.request.as_ref()?;
    let frame = trial.frame.as_ref()?;
    if request.name != name
        || frame.target != path
        || config::on(name).island.motion == Mode::Reduced
    {
        return None;
    }
    let elapsed = frame.elapsed(clock::now());
    if elapsed >= request.transition.duration {
        return None;
    }
    request_frame();
    Some(Image::transition(
        frame.old.clone(),
        frame.new.clone(),
        request.transition.kind,
        elapsed.as_secs_f32() / request.transition.duration.as_secs_f32(),
        request.origin,
    ))
}

fn reduced() -> bool {
    config::get().island.motion == Mode::Reduced
}

const EFFECTS: &[&str] = &[
    "contagion",
    "outline",
    "ripple",
    "liquid",
    "ink",
    "pixelate",
    "burn",
    "depth",
];

// Resolve once per output. Reversals retain the original shader.
pub(super) fn resolve(mut transition: Transition) -> Transition {
    if transition.kind == "random" {
        transition.kind = EFFECTS[RandomState::new().hash_one(()) as usize % EFFECTS.len()];
    }
    transition
}

pub(super) fn effect(transition: Transition) -> bool {
    animate(transition, reduced())
}

fn animate(transition: Transition, reduced: bool) -> bool {
    transition.kind != "none" && !transition.duration.is_zero() && !reduced
}

pub(super) fn backend(transition: Transition, prepared: bool) -> Transition {
    select_backend(transition, prepared, reduced())
}

fn select_backend(mut transition: Transition, prepared: bool, reduced: bool) -> Transition {
    if prepared || !animate(transition, reduced) {
        transition.kind = "none";
    } else if EFFECTS.contains(&transition.kind) {
        transition.kind = "fade";
    }
    transition
}

pub(super) fn fps(output: &Output) -> u32 {
    let monitors = match compositor::active() {
        compositor::Compositor::Niri => niri::ask("\"Outputs\"")
            .ok()
            .map(|reply| crate::settings::outputs::parse_outputs(&reply)),
        compositor::Compositor::Umbriel => umbriel::outputs()
            .ok()
            .map(|reply| umbriel::parse_outputs(&reply)),
        compositor::Compositor::None => None,
    };
    refresh(
        monitors
            .iter()
            .flatten()
            .filter_map(|m| Some((m.name.as_str(), m.current_mode()?.refresh))),
        output,
    )
}

fn refresh<'a>(modes: impl Iterator<Item = (&'a str, u32)>, output: &Output) -> u32 {
    modes
        .filter(|(name, hz)| targets(output, name) && *hz > 0)
        .map(|(_, hz)| hz.saturating_add(500) / 1000)
        .max()
        .unwrap_or(60)
        .clamp(1, 255)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trial_path_rejects_special_files_and_keeps_regular_stills() {
        assert_eq!(trial_path(Path::new("/dev/null")), None);
        let still = Path::new(file!());
        assert_eq!(trial_path(still).as_deref(), Some(still));
    }

    #[test]
    fn preview_starts_on_first_draw_and_releases_both_images_on_cancel() {
        let frame = TrialFrame {
            start: OnceLock::new(),
            target: "a".into(),
            old: Arc::new(Bitmap::empty()),
            new: Arc::new(Bitmap::empty()),
        };
        let old = Arc::downgrade(&frame.old);
        let new = Arc::downgrade(&frame.new);
        let first = Instant::now() + Duration::from_secs(1);
        assert_eq!(frame.elapsed(first), Duration::ZERO);
        assert_eq!(frame.elapsed(first + MAP_WAIT), MAP_WAIT);
        let mut trial = Trial {
            frame: Some(frame),
            ..Trial::default()
        };
        trial.clear();
        assert!(old.upgrade().is_none() && new.upgrade().is_none());
    }

    #[test]
    fn stale_trial_cannot_replace_a_replay_of_the_same_selection() {
        let request = || {
            Arc::new(TrialRequest {
                name: "a".into(),
                source: "ocean".into(),
                target: "sunset".into(),
                transition: Transition::default(),
                origin: origin(None),
            })
        };
        let first = request();
        let second = request();
        let mut trial = Trial {
            request: Some(second.clone()),
            ..Trial::default()
        };
        assert!(!trial.current(&first));
        assert!(trial.current(&second));
        trial.request = None;
        assert!(!trial.current(&second));
    }

    #[test]
    fn thumbnail_coordinates_count_from_the_top_and_cli_is_centered() {
        assert_eq!(origin(None), (0.5, 0.5));
        assert_eq!(origin(Some(From { x: 0.25, y: 0.75 })), (0.25, 0.25));
        assert_eq!(origin(Some(From { x: 1.1, y: -0.1 })), (1.0, 1.0));
    }

    #[test]
    fn only_overlapping_requests_cancel_pending_work() {
        let mut scenes = Scenes::default();
        let a = Output::Named("a".into());
        let b = Output::Named("b".into());
        let first = Ticket::default();
        let second = Ticket::default();
        let third = Ticket::default();
        scenes.replace(&a, &first);
        scenes.replace(&b, &second);
        assert!(first.current());
        scenes.replace(&a, &third);
        assert!(!first.current());
        assert!(second.current());
        scenes.replace(&Output::All, &Ticket::default());
        assert!(!second.current() && !third.current());
    }

    fn ocean_to_sunset(ticket: &Ticket, now: Instant) -> Layer {
        Layer {
            ticket: ticket.0.clone(),
            old: Arc::new(Bitmap::empty()),
            new: Arc::new(Bitmap::empty()),
            source: "ocean".into(),
            path: "sunset".into(),
            position: Duration::ZERO,
            backwards: false,
            transition: Transition {
                kind: "ripple",
                duration: Duration::from_secs(1),
            },
            origin: (0.2, 0.8),
            ready: mpsc::sync_channel(1).0,
            mapped: AtomicU8::new(0),
            start: None,
            expires: now,
        }
    }

    #[test]
    fn rapid_reversals_retrace_the_same_pixels_and_cancel_back_to_the_backend() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut scenes = Scenes::default();
        let first = Ticket::default();
        let second = Ticket::default();
        let third = Ticket::default();
        let ready = mpsc::sync_channel(1).0;
        scenes.replace(&Output::All, &first);
        scenes
            .layers
            .insert("a".into(), ocean_to_sunset(&first, now));
        scenes.finish(&first, true, now);
        scenes.replace(&Output::All, &second);
        assert!(!first.current());
        let active = &scenes.layers["a"];
        assert!(
            active
                .retrace(Path::new("sunset"), Path::new("forest"), &second, &ready)
                .is_none()
        );
        let mut reverse = active
            .retrace(Path::new("sunset"), Path::new("ocean"), &second, &ready)
            .unwrap();
        reverse.hold(now + ms(400));
        assert!(Arc::ptr_eq(&active.old, &reverse.old));
        assert!(Arc::ptr_eq(&active.new, &reverse.new));
        assert_eq!(active.origin, reverse.origin);
        assert_eq!(reverse.position_at(now + ms(500)), ms(400));
        scenes.layers.insert("a".into(), reverse);
        scenes.finish(&second, true, now + ms(500));
        assert_eq!(scenes.layers["a"].expires, now + ms(900));
        let active = &scenes.layers["a"];
        assert!(Arc::ptr_eq(
            &active.destination(Path::new("ocean")).unwrap(),
            &active.old
        ));
        assert!(active.destination(Path::new("sunset")).is_none());
        let mut forward = scenes.layers["a"]
            .retrace(Path::new("ocean"), Path::new("sunset"), &third, &ready)
            .unwrap();
        forward.hold(now + ms(600));
        assert_eq!(forward.position, ms(300));
        assert_eq!(forward.remaining(), ms(700));
        assert!(forward.cancel(now + ms(650)));
        assert_eq!(forward.path, Path::new("ocean"));
        assert_eq!(forward.position_at(now + ms(750)), ms(200));
        assert_eq!(forward.expires, now + ms(950));
        assert!(!ocean_to_sunset(&third, now).cancel(now));
    }

    #[test]
    fn one_epoch_for_all_layers_and_no_overlay_after_failure() {
        let now = Instant::now();
        let mut scenes = Scenes::default();
        let ticket = Ticket::default();
        for name in ["a", "b"] {
            scenes
                .layers
                .insert(name.to_owned(), ocean_to_sunset(&ticket, now));
        }
        scenes.finish(&ticket, true, now);
        assert_eq!(scenes.layers["a"].start, Some(now));
        assert_eq!(scenes.layers["b"].expires, now + Duration::from_secs(1));
        scenes.replace(&Output::Named("a".into()), &Ticket::default());
        assert_eq!(scenes.layers.len(), 2);
        assert!(scenes.layers.contains_key("b"));
        scenes.finish(&ticket, false, now);
        assert!(scenes.layers.is_empty());
    }

    #[test]
    fn missing_sources_and_disabled_effects_do_not_suppress_other_outputs() {
        let previous = HashMap::from([
            ("a".to_owned(), PathBuf::from("old.png")),
            ("b".to_owned(), PathBuf::from("still.png")),
        ]);
        let effect = Transition {
            kind: "outline",
            ..Transition::default()
        };
        let monitors = vec![
            ("a".into(), effect),
            (
                "b".into(),
                Transition {
                    kind: "none",
                    ..effect
                },
            ),
            ("c".into(), effect),
        ];
        let layers: Vec<_> = sources(monitors, &previous, Path::new("new.png")).collect();
        assert_eq!(layers, vec![(String::from("a"), effect, &previous["a"])]);
        assert_eq!(select_backend(effect, false, false).kind, "fade");
    }

    #[test]
    fn picker_cycles_native_effects_without_enabling_disabled_outputs() {
        let configured = Transition {
            kind: "ink",
            ..Transition::default()
        };
        let mut choice = Choice::default();
        for kind in ["ripple", "fade", "grow", "ink"] {
            choice = choice.next();
            let selected = choice.apply(configured);
            assert_eq!(selected, Transition { kind, ..configured });
            assert_eq!(select_backend(selected, false, true).kind, "none");
            for disabled in [
                Transition {
                    kind: "none",
                    ..configured
                },
                Transition {
                    duration: Duration::ZERO,
                    ..configured
                },
            ] {
                assert_eq!(choice.apply(disabled), disabled);
            }
        }
        assert_eq!(choice, Choice::Configured);
    }

    #[test]
    fn random_resolves_to_one_native_effect() {
        let random = Transition {
            kind: "random",
            ..Transition::default()
        };
        let selected = resolve(random);
        assert!(EFFECTS.contains(&selected.kind));
        assert!(animate(selected, false));
        assert_eq!(resolve(selected), selected);
        assert_eq!(selected.duration, random.duration);
    }

    #[test]
    fn classic_effects_keep_their_kind_on_native_reversal_and_backend_fallback() {
        let now = Instant::now();
        let mut layer = ocean_to_sunset(&Ticket::default(), now);
        layer.start = Some(now);
        for kind in ["simple", "fade", "wipe", "grow", "outer"] {
            assert!(Transition::KINDS.contains(&kind));
            let classic = Transition {
                kind,
                ..Transition::default()
            };
            assert_eq!(resolve(classic), classic);
            assert!(animate(classic, false));
            layer.transition = resolve(classic);
            let mut reverse = layer
                .retrace(&layer.path, &layer.source, &Ticket::default(), &layer.ready)
                .unwrap();
            reverse.hold(now + classic.duration / 2);
            assert!(reverse.backwards);
            assert_eq!(reverse.transition, classic);
            assert_eq!(reverse.origin, layer.origin);

            assert_eq!(select_backend(classic, false, false), classic);
            assert_eq!(select_backend(classic, true, false).kind, "none");
            assert_eq!(select_backend(classic, false, true).kind, "none");
            assert_eq!(
                select_backend(
                    Transition {
                        duration: Duration::ZERO,
                        ..classic
                    },
                    false,
                    false
                )
                .kind,
                "none"
            );
        }
    }

    #[test]
    fn awww_never_receives_shader_names_or_plays_a_second_effect() {
        for &kind in EFFECTS {
            let effect = Transition {
                kind,
                ..Transition::default()
            };
            assert_eq!(select_backend(effect, true, false).kind, "none");
            assert_eq!(select_backend(effect, false, false).kind, "fade");
            assert_eq!(select_backend(effect, false, true).kind, "none");
        }
        let plain = Transition::default();
        assert_eq!(select_backend(plain, false, true).kind, "none");
        assert_eq!(select_backend(plain, false, false), plain);
    }

    #[test]
    fn awww_gets_the_selected_refresh_rounded_from_millihertz() {
        let modes = [("slow", 59940), ("fast", 143998), ("off", 0)];
        let fps = |name: &str| refresh(modes.into_iter(), &Output::Named(name.into()));
        assert_eq!(fps("slow"), 60);
        assert_eq!(fps("fast"), 144);
        assert_eq!(fps("unknown"), 60);
        assert_eq!(refresh(modes.into_iter(), &Output::All), 144);
        let args = super::super::img("a", &Output::All, Transition::default(), None, Some(144));
        assert!(
            args.windows(2)
                .any(|args| args == ["--transition-fps", "144"])
        );
    }
}
