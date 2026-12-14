//! Static changes share the moving wallpaper's window. Only the setter decodes images.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, LazyLock, Weak, mpsc};
use std::time::{Duration, Instant};

use kanade_runtime::{
    Bitmap, Image, Monitors, clock, queue::Nudge, request_frame, service::Service,
};

use super::{From, Output, Unset, decoded};
use crate::config::{self, Transition};
use crate::island::motion::Mode;
use crate::sources::{compositor, niri, umbriel};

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
    path: PathBuf,
    transition: Transition,
    origin: (f32, f32),
    ready: mpsc::SyncSender<()>,
    mapped: AtomicU8,
    start: Option<Instant>,
    expires: Instant,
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

// The backend applies one transition to every targeted monitor.
fn previous_images<'a>(
    names: impl Iterator<Item = String>,
    output: &Output,
    previous: &'a HashMap<String, PathBuf>,
) -> Option<Vec<(String, &'a PathBuf)>> {
    names
        .filter(|name| targets(output, name))
        .map(|name| previous.get(&name).map(|old| (name, old)))
        .collect()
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
            layer.expires = now + layer.transition.duration;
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
        self.layers.retain(|name, _| !targets(output, name));
    }
}

pub(super) fn superseded() -> Unset {
    Unset::Refused(String::from("superseded by a newer wallpaper request"))
}

impl Ticket {
    pub(super) fn new(output: &Output) -> Self {
        let ticket = Self::default();
        let mut scenes = Scenes::write();
        let before = scenes.layers.len();
        scenes.replace(output, &ticket);
        if before == scenes.layers.len() {
            scenes.quiet();
        }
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
        transition: Transition,
        from: Option<From>,
    ) -> bool {
        let Some(monitors) = previous_images(
            Monitors::read().all().iter().map(|m| m.name.clone()),
            output,
            previous,
        ) else {
            return false;
        };
        let mut pictures = HashMap::new();
        let mut remaining = PIXEL_BYTES;
        let mut layers = HashMap::new();
        let (ready, mapped) = mpsc::sync_channel(monitors.len());
        for (name, old) in monitors {
            if old == path {
                continue;
            }
            let live = super::wallpaper_moving::current_shot(&name);
            for file in [old.as_path(), path] {
                if file == old && live.is_some() {
                    continue;
                }
                if pictures.contains_key(file) {
                    continue;
                }
                if !self.current()
                    || !file
                        .metadata()
                        .is_ok_and(|m| m.is_file() && m.len() <= FILE_LIMIT)
                {
                    return false;
                }
                let Some((w, h, pixels)) = decoded(file, 3840.0) else {
                    return false;
                };
                let Some(left) = remaining.checked_sub(pixels.len()) else {
                    return false;
                };
                remaining = left;
                pictures.insert(file, Arc::new(Bitmap::from_rgba(w, h, pixels)));
            }
            layers.insert(
                name,
                Layer {
                    ticket: self.0.clone(),
                    old: live.unwrap_or_else(|| pictures[old.as_path()].clone()),
                    new: pictures[path].clone(),
                    path: path.to_owned(),
                    transition,
                    origin: origin(from),
                    ready: ready.clone(),
                    mapped: AtomicU8::new(0),
                    start: None,
                    expires: Instant::now() + super::LIMIT + MAP_WAIT,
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

pub(crate) fn frame(name: &str, preview: Option<&Path>) -> Option<Image> {
    let scenes = Scenes::read();
    let layer = scenes.layers.get(name)?;
    if preview.is_some_and(|path| path != layer.path) || reduced() {
        return None;
    }
    let now = clock::now();
    if now >= layer.expires {
        return None;
    }
    let progress = if let Some(start) = layer.start {
        request_frame();
        now.saturating_duration_since(start).as_secs_f32() / layer.transition.duration.as_secs_f32()
    } else {
        if preview.is_none() {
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
        0.0
    };
    Some(Image::transition(
        layer.old.clone(),
        layer.new.clone(),
        layer.transition.kind,
        progress.clamp(0.0, 1.0),
        layer.origin,
    ))
}

fn reduced() -> bool {
    config::get().island.motion == Mode::Reduced
}

fn custom(kind: &str) -> bool {
    matches!(kind, "contagion" | "outline" | "ripple")
}

pub(super) fn effect(transition: Transition) -> bool {
    custom(transition.kind) && !transition.duration.is_zero() && !reduced()
}

pub(super) fn backend(transition: Transition, prepared: bool) -> Transition {
    select_backend(transition, prepared, reduced())
}

fn select_backend(mut transition: Transition, prepared: bool, reduced: bool) -> Transition {
    if reduced || prepared || transition.duration.is_zero() {
        transition.kind = "none";
    } else if custom(transition.kind) {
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

    #[test]
    fn one_epoch_for_all_layers_and_no_overlay_after_failure() {
        let now = Instant::now();
        let mut scenes = Scenes::default();
        let ticket = Ticket::default();
        let bitmap = Arc::new(Bitmap::empty());
        for name in ["a", "b"] {
            scenes.layers.insert(
                name.to_owned(),
                Layer {
                    ticket: ticket.0.clone(),
                    old: bitmap.clone(),
                    new: bitmap.clone(),
                    path: PathBuf::new(),
                    transition: Transition::default(),
                    origin: origin(None),
                    ready: mpsc::sync_channel(1).0,
                    mapped: AtomicU8::new(0),
                    start: None,
                    expires: now,
                },
            );
        }
        scenes.finish(&ticket, true, now);
        assert_eq!(scenes.layers["a"].start, Some(now));
        assert_eq!(
            scenes.layers["b"].expires,
            now + Transition::default().duration
        );
        scenes.replace(&Output::Named("a".into()), &Ticket::default());
        assert_eq!(scenes.layers.len(), 1);
        assert!(scenes.layers.contains_key("b"));
        scenes.finish(&ticket, false, now);
        assert!(scenes.layers.is_empty());
    }

    #[test]
    fn mixed_image_and_solid_targets_fall_back_to_one_backend_fade() {
        let previous = HashMap::from([("a".to_owned(), PathBuf::from("old.png"))]);
        let images = |output: &Output| {
            previous_images(["a", "b"].into_iter().map(str::to_owned), output, &previous)
        };
        let effect = Transition {
            kind: "ripple",
            ..Transition::default()
        };
        let all = images(&Output::All);
        assert!(all.is_none());
        assert_eq!(select_backend(effect, all.is_some(), false).kind, "fade");
        assert!(images(&Output::Named("a".into())).is_some());
    }

    #[test]
    fn awww_never_receives_shader_names_or_plays_a_second_effect() {
        for kind in ["ripple", "outline", "contagion"] {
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
