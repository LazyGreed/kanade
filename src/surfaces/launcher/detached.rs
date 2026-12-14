//! The Launcher in a window of its own, `launcher.style = "detached"`: one Overlay
//! window per output, centred on the one it was opened on, holding the keyboard only while it is
//! open and closing on Escape or on the keyboard leaving it. Its rows, its search and its presses
//! are the Island's own (`super::typed`), so the two hosts never drift apart.

use std::time::Instant;

use kanade_runtime::service::Service;
use kanade_runtime::{
    Horizontal, InputArea, Key, Keyboard, Layer, LayerWindow, Margin, Monitor, Parent, Rectangle,
    Vertical, WindowSize, Zone,
};

use crate::island::geometry::Rect;

use crate::island::presentation::{Input, LauncherStyle};
use crate::island::service::IslandService;
use crate::theme::{self, radius};
use crate::view;

use super::{Search, recorded, typed};
use crate::surfaces::visit::Visited;

// how far the body's shadow reaches past it, on every side
const SHADOW: f32 = 32.0;

// macOS Spotlight optical vertical placement (slightly above dead center)
const OPTICAL_CENTER_RATIO: f32 = 0.34;

/*
 * whether the detached Launcher holds the keyboard: only while it is open, and never for its Module
 * being off, so a closed window is never focused and Escape anywhere else stays wherever it was
 */
pub fn hold(island: &IslandService) -> Keyboard {
    match island.detached_on() {
        Some(_) if island.launcher_style() == LauncherStyle::Detached => Keyboard::Exclusive,
        _ => Keyboard::None,
    }
}

// the output the detached Launcher shows on, and the visit its search and its keys belong to
fn open_on(island: &IslandService) -> Option<(String, u64)> {
    island
        .detached_on()
        .map(|(monitor, visit)| (monitor.to_owned(), visit))
}

fn top_margin(monitor_height: u32, panel_height: f32) -> i32 {
    ((monitor_height as f32 - panel_height) * OPTICAL_CENTER_RATIO - SHADOW).max(0.0) as i32
}

// screen-space rect of the detached Launcher panel on `screen`
fn panel_rect(screen: (u32, u32), width: f32, height: f32) -> Rect {
    let win_w = width + 2.0 * SHADOW;
    let win_x = ((screen.0 as f32 - win_w.round()) / 2.0).floor();
    let top = top_margin(screen.1, height) as f32;
    Rect {
        x: win_x + SHADOW,
        y: top + SHADOW,
        width,
        height,
    }
}

// complement of `hole` within `screen`: up to 4 non-overlapping strips so the Launcher is never occluded
fn outside_areas(screen: (u32, u32), hole: Rect) -> Vec<InputArea> {
    let sw = screen.0 as i32;
    let sh = screen.1 as i32;
    if sw <= 0 || sh <= 0 {
        return Vec::new();
    }
    let x0 = (hole.x.floor() as i32).clamp(0, sw);
    let y0 = (hole.y.floor() as i32).clamp(0, sh);
    let x1 = ((hole.x + hole.width).ceil() as i32).clamp(x0, sw);
    let y1 = ((hole.y + hole.height).ceil() as i32).clamp(y0, sh);

    let mut areas = Vec::with_capacity(4);
    if y0 > 0 {
        areas.push(InputArea {
            x: 0,
            y: 0,
            width: sw,
            height: y0,
        });
    }
    if y1 < sh {
        areas.push(InputArea {
            x: 0,
            y: y1,
            width: sw,
            height: sh - y1,
        });
    }
    if y1 > y0 {
        if x0 > 0 {
            areas.push(InputArea {
                x: 0,
                y: y0,
                width: x0,
                height: y1 - y0,
            });
        }
        if x1 < sw {
            areas.push(InputArea {
                x: x1,
                y: y0,
                width: sw - x1,
                height: y1 - y0,
            });
        }
    }
    areas
}

/*
 * full-output transparent backdrop mapped directly below the detached Launcher so clicking outside
 * it dismisses it, even under Exclusive keyboard grab or on empty desktop
 */
pub fn dismiss(monitor: &Monitor) -> LayerWindow {
    let island = IslandService::read();
    let active = open_on(&island).is_some_and(|(name, _)| name == monitor.name);
    drop(island);

    let areas = if active {
        let shape = view::largest();
        let hole = panel_rect((monitor.width, monitor.height), shape.width, shape.height);
        outside_areas((monitor.width, monitor.height), hole)
    } else {
        Vec::new()
    };

    LayerWindow::new()
        .width(WindowSize::Full)
        .height(WindowSize::Full)
        .anchor_vertical(Vertical::Top)
        .anchor_horizontal(Horizontal::Left)
        .layer(Layer::Overlay)
        .visible(active)
        .keyboard(Keyboard::None)
        .space(Zone::Ignore)
        .namespace("kanade-launcher-dismiss")
        .input_region(areas)
        .child(
            Rectangle::new()
                .width(Parent)
                .height(Parent)
                .on_click(|_| close()),
        )
}

/*
 * the window on this output, from the Launcher's own open state: closed, never seen and never
 * focused; open, a body the size of the largest the Island's Surfaces take, centred on the output
 * by a computed margin, taking the pointer and the keyboard until it closes
 */
pub fn window(monitor: &Monitor) -> LayerWindow {
    let _output = crate::theme::Output::enter(&monitor.name);
    crate::umbriel_config::rules::with_surface("kanade-launcher", || build_window(monitor))
}

fn build_window(monitor: &Monitor) -> LayerWindow {
    let island = IslandService::read();
    let open = open_on(&island).filter(|(name, _)| *name == monitor.name);
    let keyboard = hold(&island);

    let Some((_, visit)) = open else {
        return LayerWindow::new()
            .width(1.0)
            .height(1.0)
            .anchor_vertical(Vertical::Top)
            .anchor_horizontal(Horizontal::Left)
            .layer(Layer::Overlay)
            .space(Zone::Ignore)
            .namespace("kanade-launcher")
            .visible(false)
            .click_through()
            .child(Rectangle::new().width(1.0).height(1.0));
    };

    let rec = recorded(&island);
    drop(island);

    let shape = view::largest();
    let roles = theme::island();
    let body = Rectangle::new()
        .width(shape.width)
        .height(shape.height)
        .radius(theme::panel_radius(radius::CARD))
        .fill(roles.surface)
        .border(1.0, theme::pane_rim())
        .child(super::surface(&monitor.name, visit, rec));
    let body = if theme::paper().is_some() {
        body
    } else {
        body.shadow(
            kanade_runtime::Shadow::drop(theme::SHADOW_AMBIENT)
                .blur(16.0)
                .offset(0.0, 6.0),
        )
    };

    let name = monitor.name.clone();
    let ready_on = monitor.name.clone();

    LayerWindow::new()
        .width(shape.width + 2.0 * SHADOW)
        .height(shape.height + 2.0 * SHADOW)
        .anchor_vertical(Vertical::Top)
        .anchor_horizontal(Horizontal::Middle)
        .margin(Margin {
            top: top_margin(monitor.height, shape.height),
            ..Margin::default()
        })
        .layer(Layer::Overlay)
        .keyboard(keyboard)
        .space(Zone::Ignore)
        .namespace("kanade-launcher")
        .on_key(move |key| {
            key_press(&name, visit, key);
        })
        .on_keyboard_ready(move || super::ready::confirm(&ready_on, visit))
        .on_lost(close)
        .child(body)
}

/*
 * a key while the detached Launcher shows: Escape with its actions closed ends the visit, and any
 * other key is the Launcher's own, which closes the actions, presses an answer or closes the whole
 * Launcher through the press itself
 */
fn key_press(monitor: &str, visit: u64, key: Key) -> bool {
    let rec = recorded(&IslandService::read());

    if key == Key::Escape && Search::read().of(visit).panel.is_none() {
        close();

        return true;
    }

    typed(monitor, visit, rec, key)
}

// closes the detached Launcher, on the output it stands on; nothing while none is open
pub fn close() {
    let mut island = IslandService::write();
    let monitor = island.detached_on().map(|(monitor, _)| monitor.to_owned());

    match monitor {
        Some(monitor) => island.input(&monitor, Input::Collapse, Instant::now()),
        None => island.quiet(),
    }
}

#[cfg(test)]
mod tests {
    use kanade_runtime::service::Service;

    use crate::island::presentation::{Input, LauncherStyle};
    use crate::island::service::IslandService;

    use super::{hold, outside_areas, panel_rect};

    const MONITOR: &str = "eDP-1";

    /*
     * the detached window takes the keyboard only while the Launcher is open in it, so a
     * closed one is never focused and never eats a key meant for the window in front
     */
    #[test]
    fn a_closed_detached_launcher_holds_no_keyboard() {
        let mut island = IslandService::new();
        island.set_launcher_style(LauncherStyle::Detached);

        let now = std::time::Instant::now();

        assert_eq!(hold(&island), kanade_runtime::Keyboard::None);

        island.input(
            MONITOR,
            Input::Open(crate::island::presentation::Surface::Launcher),
            now,
        );
        assert_eq!(hold(&island), kanade_runtime::Keyboard::Exclusive);

        island.input(MONITOR, Input::Collapse, now);
        assert_eq!(hold(&island), kanade_runtime::Keyboard::None);
    }

    #[test]
    fn outside_areas_punches_exact_detached_launcher_hole_without_overlap() {
        let screen = (1920, 1080);
        let hole = panel_rect(screen, 680.0, 520.0);
        let areas = outside_areas(screen, hole);
        // detached launcher floats away from all 4 screen edges so all 4 strips exist
        assert_eq!(areas.len(), 4);

        let contains = |px: i32, py: i32| {
            areas
                .iter()
                .any(|a| px >= a.x && px < a.x + a.width && py >= a.y && py < a.y + a.height)
        };

        let x0 = hole.x.floor() as i32;
        let y0 = hole.y.floor() as i32;
        let x1 = (hole.x + hole.width).ceil() as i32;
        let y1 = (hole.y + hole.height).ceil() as i32;

        // inside detached launcher panel (center and inner corners) must be excluded
        assert!(!contains((x0 + x1) / 2, (y0 + y1) / 2));
        assert!(!contains(x0, y0));
        assert!(!contains(x1 - 1, y1 - 1));

        // outside all 4 edges (top, bottom, left, right) must be covered
        assert!(contains((x0 + x1) / 2, y0 - 1));
        assert!(contains((x0 + x1) / 2, y1));
        assert!(contains(x0 - 1, (y0 + y1) / 2));
        assert!(contains(x1, (y0 + y1) / 2));

        // corners of screen must be covered
        assert!(contains(0, 0));
        assert!(contains(1919, 0));
        assert!(contains(0, 1079));
        assert!(contains(1919, 1079));

        // non-overlapping strips: total area plus hole equals full screen area
        let covered_area: i64 = areas
            .iter()
            .map(|a| i64::from(a.width) * i64::from(a.height))
            .sum();
        let hole_area = i64::from(x1 - x0) * i64::from(y1 - y0);
        assert_eq!(covered_area + hole_area, 1920 * 1080);
    }
}
