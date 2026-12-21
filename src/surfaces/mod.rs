// view code for the full interactive Surfaces; read-only, never write() a Service (only a watcher posts a size ask)

use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use kanade_runtime::{Button, Rectangle};
use kanade_runtime::{MutexExt, service::Service};

use crate::island::presentation::Surface;
use crate::island::service::IslandService;
use crate::theme;

pub mod auth;
pub mod calendar;
pub mod capture;
pub mod clipboard;
pub mod confirm;
mod control;
pub mod controls;
pub mod emoji;
pub mod files;
mod grid;
pub mod keys;
pub mod launcher;
pub mod live;
pub mod media;
pub mod notifications;
mod pad;
pub mod password;
mod ring;
pub mod screen_time;
mod search;
pub mod session;
pub(crate) mod slider;
pub(crate) mod smooth_scroll;
pub mod strip;
pub mod timer;
pub mod tray;
mod visit;
pub mod wallpapers;
pub mod weather;
pub mod welcome;
pub mod window;

pub fn release_visit() {
    control::clear();
    crate::icon::clear_cache();
    emoji::data::clear_cache();
    emoji::picture::clear_cache();
    calendar::clear_cache();
    clipboard::clear_cache();
    launcher::clear_cache();
    keys::clear_cache();
    wallpapers::clear_cache();
    crate::settings::release_closed();
}

/*
 * the face every pill-shaped control shares, the Notifications footer's, the Calendar's Add and
 * an empty state's Open Settings: one lifted fill and one outline, so no pill reads as another's
 * kind
 */
fn pill_face(pill: Rectangle) -> Rectangle {
    if let Some(p) = theme::paper() {
        pill.border(1.0, p.graphite)
    } else {
        pill.fill(theme::island().surface_container)
            .border(1.0, theme::island().outline)
    }
}

/*
 * how much of a list's row shows, as the opacity it is drawn at: whole while it is inside the
 * `room` the list scrolls in, fading as an edge cuts it, so a row never ends half drawn at full
 * strength. `top` is the row's place in the list, `offset` how far the list scrolled
 */
fn edge_fade(top: f32, height: f32, offset: f32, room: f32) -> f32 {
    let shown = (top + height).min(offset + room) - top.max(offset);
    let part = (shown / height.max(1.0)).clamp(0.0, 1.0);

    if part >= 1.0 { 1.0 } else { part * part * 0.8 }
}

/*
 * held through a Surface's `fit`, which reads what it asks for and then posts it. Besides the
 * runtime's derive, `fit` is called by a handler or a start, so two at once would post out of
 * order, leaving the body at the older ask until the next change
 */
fn fitting() -> MutexGuard<'static, ()> {
    static FIT: Mutex<()> = Mutex::new(());

    FIT.locked()
}

// posts what a Surface asks for, drawing nothing again if it asks what it did
fn ask(surface: Surface, fresh: f32, visit: Option<(u64, f32)>) {
    let mut island = IslandService::write();

    if !island.fit(surface, fresh, visit, Instant::now()) {
        island.quiet();
    }
}

/*
 * a Surface target pressed with the left button. Only the topmost target gets a click, so a right
 * click on it would otherwise never reach the island beneath: it pins the island there too
 */
fn on_left(press: impl Fn() + 'static) -> impl Fn(Button) + 'static {
    move |button| match button {
        Button::Left => {
            crate::view::claim();
            press();
        }
        Button::Right => crate::view::pin(),
        _ => {}
    }
}

fn on_left_only(press: impl Fn() + 'static) -> impl Fn(Button) + 'static {
    move |button| {
        if button == Button::Left {
            crate::view::claim();
            press();
        }
    }
}

// a write wakes the window even when nothing changed, so only write a real change
fn store<S: Service + PartialEq>(next: S) {
    if *S::read() != next {
        *S::write() = next;
    }
}

// the keyboard focus, thick enough to see on any part
const RING: f32 = 2.0;

// the one focus mark every Surface draws, so the keyboard reads the same everywhere
trait Outline: Sized {
    fn border_if(self, ring: bool) -> Self {
        self.focus_border(ring, false)
    }

    fn focus_border(self, ring: bool, on_primary: bool) -> Self;
}

impl Outline for Rectangle {
    fn focus_border(self, ring: bool, on_primary: bool) -> Self {
        if ring {
            self.border(
                RING,
                theme::paper().map_or_else(
                    || theme::island().on_surface,
                    |p| if on_primary { p.paper } else { p.cobalt },
                ),
            )
        } else {
            self
        }
    }
}

#[cfg(test)]
mod snapshot_tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use kanade_runtime::{Color, Rectangle};

    use crate::config::Config;
    use crate::island::geometry;
    use crate::look::Finish;
    use crate::theme;

    fn render_surface_png(
        name: &str,
        finish: Finish,
        surface: Rectangle,
        width: f32,
        height: f32,
        radius: f32,
    ) {
        let mut config = Config::default();
        config.appearance.finish = finish;
        let _guard = theme::Output::for_test(config);

        let roles = theme::island();
        let pane = Rectangle::new()
            .width(width)
            .height(height)
            .radius(theme::panel_radius(radius))
            .fill(roles.surface)
            .child(surface);

        let backdrop = match finish {
            Finish::Blur => Some(Color::rgb(28, 32, 42)),
            _ => None,
        };
        let (pw, ph, rgba) = kanade_runtime::snapshot_widget(&pane, width, height, 1.0, backdrop)
            .expect("surface should render headlessly via tiny-skia");
        assert_eq!(pw, width.ceil() as u32);
        assert_eq!(ph, height.ceil() as u32);
        assert!(
            rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
            "{name} rendered empty pixels"
        );

        let png = kanade_runtime::encode_png(pw, ph, &rgba).expect("PNG encoding should succeed");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

        if let Ok(dir) = std::env::var("KANADE_SNAPSHOT_DIR") {
            let path = PathBuf::from(dir).join(format!("{name}.png"));
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&path, &png).expect("snapshot write should succeed");
        }
    }

    #[test]
    fn headless_snapshots_render_media_and_controls_in_paper_and_blur() {
        crate::face::install();
        for (tag, finish) in [("paper", Finish::Paper), ("blur", Finish::Blur)] {
            let media = super::media::surface("test", false, 0, false, Instant::now(), false);
            render_surface_png(
                &format!("media_{tag}"),
                finish,
                media,
                geometry::MEDIA.width,
                geometry::MEDIA.height,
                geometry::MEDIA.radius,
            );

            let controls = super::controls::surface(false, 0, false, Some(false));
            render_surface_png(
                &format!("controls_{tag}"),
                finish,
                controls,
                geometry::CONTROLS.width,
                geometry::CONTROLS.height,
                geometry::CONTROLS.radius,
            );
        }
    }
}
