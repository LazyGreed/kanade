//! The background and picker share the same crop, light and animation phase.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use kanade_runtime::{
    Gradient, Image, ImageState, Monitor, Monitors, MutexExt, Rectangle, Size, Stack, Widget,
    clock, request_frame, service::Service,
};

use super::{
    Mode, Resting, advancing_now, compositor, display_paused, lock, motion::Phase, niri,
    pause_reason, umbriel,
};
use crate::{config, island::motion::Spring, sources::wallpaper::Shown, theme};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(crate) struct Effects {
    parallax: bool,
    gradient: bool,
    glow: bool,
}

// Wayland sends no motion to click-through layers. Map the picker's input area
// to the output, then follow workspace changes when the picker closes.
#[derive(Default)]
struct Pointer(Option<(String, (f32, f32))>);

impl Service for Pointer {
    fn new() -> Self {
        Self::default()
    }
}

pub(crate) fn point(at: Option<(String, (f32, f32))>) {
    let mut pointer = Pointer::write();
    if pointer.0 == at {
        pointer.quiet();
        return;
    }
    if let Some((name, _)) = pointer.0.take()
        && !at.as_ref().is_some_and(|(next, _)| next == &name)
    {
        pointer.part(&name);
    }
    if let Some((name, _)) = &at {
        pointer.part(name);
    }
    pointer.0 = at;
}

fn workspace(name: &str, spaces: &[niri::WorkspaceInfo]) -> f32 {
    let mut count = 0;
    let mut active = None;
    for space in spaces.iter().filter(|w| w.output.as_deref() == Some(name)) {
        if space.is_active {
            active = Some(count);
        }
        count += 1;
    }
    match active {
        Some(index) if count > 1 => (index as f32 + 0.5) / count as f32,
        _ => 0.5,
    }
}

fn target(name: &str) -> (f32, f32) {
    if let Some((output, at)) = &Pointer::read_part(&name).0
        && output == name
    {
        return *at;
    }
    let x = match compositor::active() {
        compositor::Compositor::Niri => workspace(name, &niri::Niri::read().seen.workspaces),
        compositor::Compositor::Umbriel => {
            workspace(name, &umbriel::Umbriel::read().seen.workspaces)
        }
        compositor::Compositor::None => 0.5,
    };
    (x, 0.5)
}

fn focus(name: &str) -> (f32, f32) {
    static MOTION: LazyLock<Mutex<HashMap<String, Spring<2>>>> = LazyLock::new(Mutex::default);
    let (x, y) = target(name);
    let at = [x, y];
    let now = clock::now();
    let mut motion = MOTION.locked();
    if !motion.contains_key(name) {
        let monitors = Monitors::read();
        motion.retain(|key, _| monitors.has(key));
    }
    let spring = motion
        .entry(name.to_owned())
        .or_insert_with(|| Spring::new(at, Mode::Spring));
    if spring.target() != at {
        spring.to(at, Duration::from_millis(260), now);
    }
    if spring.settled(now) {
        return (x, y);
    }
    request_frame();
    let [x, y] = spring.at(now);
    (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0))
}

fn crop(size: f32, at: f32) -> (f32, f32) {
    let extra = (size * 0.06).ceil();
    (size + extra, -extra * at.clamp(0.0, 1.0))
}

/// Cover dimensions in physical pixels for `name`, adding parallax headroom when enabled.
pub(crate) fn cover_size(name: &str) -> (u32, u32) {
    let (w, h) = Monitors::read().physical_size(name);
    if w == 0 || h == 0 {
        return (0, 0);
    }
    if Effects::configured(name).parallax {
        (
            (w as f32 * 1.06).ceil() as u32,
            (h as f32 * 1.06).ceil() as u32,
        )
    } else {
        (w, h)
    }
}

impl Effects {
    pub(crate) fn configured(name: &str) -> Self {
        let cfg = config::on(name);
        if cfg.island.motion == Mode::Reduced {
            return Self::default();
        }
        Self {
            parallax: cfg.wallpaper_parallax,
            gradient: cfg.wallpaper_gradient,
            glow: cfg.wallpaper_glow,
        }
    }

    pub(crate) fn interactive(self) -> bool {
        self.parallax || self.glow
    }

    pub(crate) fn active(monitor: &Monitor) -> Self {
        let effects = Self::configured(&monitor.name);
        if effects == Self::default() {
            return effects;
        }
        drop(lock::Said::read());
        let resting = Resting::read();
        if advancing_now(
            lock::holds(),
            resting.overview,
            resting.covered.contains(&monitor.name),
        ) {
            if pause_reason().is_some() || display_paused(&monitor.name) {
                Self {
                    gradient: effects.gradient,
                    ..Self::default()
                }
            } else {
                effects
            }
        } else {
            Self::default()
        }
    }

    pub(super) fn still(self, name: &str) -> Option<Image> {
        if self == Self::default() {
            return None;
        }
        let image = Image::cover(&Shown::read().on(name)?.path);
        let (w, h) = cover_size(name);
        let image = if w > 0 && h > 0 {
            image.thumbnail(w, h)
        } else {
            image
        };
        (image.state() == ImageState::Ready).then_some(image)
    }

    pub(crate) fn render(self, monitor: &Monitor, image: Image) -> Box<dyn Widget> {
        let full = || Rectangle::new().width(Size::Parent).height(Size::Parent);
        if self == Self::default() {
            return Box::new(full().fill(image));
        }
        let (w, h) = (monitor.width as f32, monitor.height as f32);
        let (x, y) = if self.interactive() {
            focus(&monitor.name)
        } else {
            (0.5, 0.5)
        };
        let base = if self.parallax {
            let (width, left) = crop(w, x);
            let (height, top) = crop(h, y);
            Rectangle::new()
                .width(width)
                .height(height)
                .translate(left, top)
        } else {
            full()
        };
        let mut layers: Vec<Box<dyn Widget>> = vec![Box::new(base.fill(image))];
        if self.gradient {
            static PHASES: LazyLock<Mutex<HashMap<String, Phase>>> = LazyLock::new(Mutex::default);
            let paused = pause_reason().is_some() || display_paused(&monitor.name);
            let (angle, midpoint) = {
                let mut phases = PHASES.locked();
                if !phases.contains_key(&monitor.name) {
                    let monitors = Monitors::read();
                    phases.retain(|name, _| monitors.has(name));
                }
                phases
                    .entry(monitor.name.clone())
                    .or_default()
                    .sample(clock::now(), paused)
            };
            let palette = theme::roles();
            layers.push(Box::new(full().fill(Gradient::linear(
                angle,
                [
                    (0.0, theme::faded(palette.primary, 0.26)),
                    (midpoint, theme::faded(palette.primary, 0.0)),
                    (1.0, theme::faded(palette.surface, 0.24)),
                ],
            ))));
            if !paused {
                request_frame();
            }
        }
        if self.glow {
            let radius = w.min(h) * 0.4;
            let glow = theme::WALLPAPER_GLOW;
            layers.push(Box::new(
                Rectangle::new()
                    .width(radius * 2.0)
                    .height(radius * 2.0)
                    .translate(w * x - radius, h * y - radius)
                    .fill(Gradient::radial([
                        (0.0, theme::faded(glow, 60.0 / 255.0)),
                        (0.32, theme::faded(glow, 22.0 / 255.0)),
                        (0.7, theme::faded(glow, 0.0)),
                    ])),
            ));
        }
        Box::new(Stack::new(layers).width(Size::Parent).height(Size::Parent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallax_never_reveals_a_seam() {
        for size in [1.0, 767.0, 3840.0] {
            for at in [-1.0, 0.0, 0.5, 1.0, 2.0] {
                let (extent, start) = crop(size, at);
                assert!(start <= 0.0 && extent + start >= size);
            }
            assert_ne!(crop(size, 0.0), crop(size, 1.0));
        }
    }

    #[test]
    fn workspace_focus_is_local_to_each_monitor() {
        let space = |id, output: &str, is_active| niri::WorkspaceInfo {
            id,
            index: id as u32,
            name: None,
            output: Some(output.into()),
            is_active,
            is_focused: false,
        };
        let spaces = [
            space(1, "a", false),
            space(2, "b", true),
            space(3, "a", true),
        ];
        assert_eq!(workspace("a", &spaces), 0.75);
        assert_eq!(workspace("b", &spaces), 0.5);
        assert_eq!(workspace("c", &spaces), 0.5);
    }
}
