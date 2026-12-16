//! What the Island's window does with the pointer and keys: it only routes them to `IslandService`.

use std::time::Instant;

use kanade_runtime::service::Service;
use kanade_runtime::{InputArea, Key};

use crate::config;
use crate::island::activity::Kind;
use crate::island::geometry::{Canvas, Rect};
use crate::island::presentation::{Input, Presentation, Segment, Surface};
use crate::island::service::IslandService;
use crate::modules;
use crate::surfaces::{self, slider::Slider};

/*
 * the wheel over Media or the volume sets the speaker's level, as the Surface's own bar does: it
 * changes no Presentation. Over anything else, or with `island.wheel` off, it does nothing
 */
pub(super) fn wheel(monitor: &str, lines: f32) {
    let level = IslandService::read()
        .pointed(monitor)
        .is_some_and(|id| matches!(id.kind(), Kind::Media | Kind::Volume));

    if level && config::get().island_wheel {
        Slider::Speaker.wheel(lines);
    }
}

/*
 * a left press swells the island until it comes up or the pointer leaves, feeding the view's
 * press spring; a click on the island is left to its own target
 */
pub(super) fn press(monitor: &str, down: bool) {
    IslandService::write().set_pressed(monitor, down, Instant::now());
}

// a write wakes the window even when nothing changed, so only write a real change
pub(super) fn expand(monitor: &str) {
    let island = IslandService::read();
    let (expanded, segment) = (island.expanded(monitor), island.segment(monitor));
    drop(island);

    if !expanded {
        IslandService::write().input(monitor, Input::Click(segment), Instant::now());
    } else {
        claim();
    }
}

// a press on an AutoExpand's Surface makes it the user's, so it is not given back
pub(crate) fn claim() {
    if IslandService::read().auto() {
        IslandService::write().claim(Instant::now());
    }
}

// closes an open Surface or ends a pinned Peek
pub(crate) fn collapse(monitor: &str) {
    let island = IslandService::read();
    let detached = island
        .detached_on()
        .is_some_and(|(name, _)| name == monitor);
    let raised = detached || island.expanded(monitor) || island.pinned(monitor);
    drop(island);

    if raised {
        IslandService::write().input(monitor, Input::Collapse, Instant::now());
    }
}

/*
 * closes an open Surface or pinned Peek on outside click or focus loss; Auth stays until answered
 * and a detached Launcher owns its own window and focus-loss handler
 */
pub(super) fn dismiss(monitor: &str) {
    let island = IslandService::read();
    let open = (island.expanded(monitor) || island.pinned(monitor))
        && island.presentation(monitor) != Presentation::Expanded(Surface::Auth);
    drop(island);

    if open {
        IslandService::write().input(monitor, Input::Collapse, Instant::now());
    }
}

// in arms and starts the hover delay, out disarms and starts the grace; IslandService::listen times both
pub(super) fn hover(monitor: &str, inside: bool, peeks: bool) {
    if IslandService::read().inside(monitor) != inside {
        IslandService::write().hover(monitor, inside, peeks, Instant::now());
    }
}

// the wheel reaches no Presentation yet, so nothing is written for it
pub(super) fn route(monitor: &str, input: Input) {
    if input.decides() {
        IslandService::write().input(monitor, input, Instant::now());
    }
}

/*
 * opens `surface` from a target of the island's own, as a click on the island opens one, pinned
 * when it should stay with nobody on it
 */
pub(crate) fn open(monitor: &str, surface: Surface, pinned: bool) {
    route(monitor, Input::Open(surface));

    if pinned && !IslandService::read().pinned(monitor) {
        route(monitor, Input::RightClick(Segment::Primary));
    }
}

// a right click on the open Surface's own targets, which only the Expanded island shows
pub(crate) fn pin() {
    let monitor = IslandService::read().expanded_on().map(str::to_owned);

    if let Some(monitor) = monitor {
        route(&monitor, Input::RightClick(Segment::Primary));
    }
}

/*
 * a key on `monitor`'s island, as the runtime gives it, again while a Backspace or arrow is held: to
 * the open Surface that takes it, else Escape collapses the island
 */
pub fn key(monitor: &str, key: Key) {
    // a key held to confirm ends with the next key, which may start another
    surfaces::confirm::release();
    if key == Key::Escape && super::satellites::cancel_drag(monitor) {
        return;
    }
    if key == Key::Escape && IslandService::read().dismissing(monitor) {
        IslandService::write().end_dismiss(monitor, false, Instant::now());
        return;
    }
    if key == Key::Escape && IslandService::read().pulling(monitor) {
        IslandService::write().end_pull(monitor, false, Instant::now());
    }

    // a Surface whose Module is off never opens, so its keys read nothing. Controls, the
    // Tray and the Calendar go first, as Escape in a sub-surface or the agenda goes back a
    // level rather than closing
    if modules::on("controls") && surfaces::controls::key(monitor, key) {
        return;
    }

    // polkit's own authentication prompt on the Island: its keys answer nothing behind it, and
    // Escape cancels it
    if modules::on("polkit") && surfaces::auth::key(monitor, key) {
        return;
    }

    if modules::on("tray") && surfaces::tray::key(monitor, key) {
        return;
    }

    if modules::on("calendar-surface") && surfaces::calendar::key(monitor, key) {
        return;
    }

    if modules::on("session") && surfaces::session::key(monitor, key) {
        return;
    }

    if modules::on("media") && surfaces::media::key(monitor, key) {
        return;
    }

    if modules::on("weather-surface") && surfaces::weather::key(monitor, key) {
        return;
    }

    if modules::on("timer-surface") && surfaces::timer::key(monitor, key) {
        return;
    }

    if modules::on("capture-surface") && surfaces::capture::key(monitor, key) {
        return;
    }

    if modules::on("window-surface") && surfaces::window::key(monitor, key) {
        return;
    }

    if modules::on("strip-surface") && surfaces::strip::key(monitor, key) {
        return;
    }

    if modules::on("emoji-surface") && surfaces::emoji::key(monitor, key) {
        return;
    }

    // the Launcher's actions are a level of it, so Escape closes them for the list, as a
    // sub-surface's Escape goes back rather than collapsing the island
    if modules::on("launcher") && surfaces::launcher::key(monitor, key) {
        return;
    }

    if key == Key::Escape {
        if surfaces::welcome::key(monitor, key) {
            return;
        }
        collapse(monitor);

        // OnDemand would keep the focus the press gave while the pointer rests on the pill
        set_armed(monitor, false);
    } else if surfaces::welcome::key(monitor, key) {
    } else {
        let used = (modules::on("notification-surface")
            && surfaces::notifications::key(monitor, key))
            || (modules::on("clipboard-surface") && surfaces::clipboard::key(monitor, key))
            || (modules::on("wallpaper-surface") && surfaces::wallpapers::key(monitor, key))
            || (modules::on("keys-surface") && surfaces::keys::key(monitor, key))
            || (modules::on("screen-time") && surfaces::screen_time::key(monitor, key))
            || (modules::on("files-surface") && surfaces::files::key(monitor, key));

        if !used {
            stray(monitor, key);
        }
    }
}

/*
 * the Launcher, the Clipboard and the Files take typing, the Calendar a few letters, and they
 * consume their
 * keys first, so a character typed into any other held island the pointer never reached was meant
 * for the window beneath: the island lets go of the keyboard before a Space or Enter presses
 * anything
 */
fn stray(monitor: &str, key: Key) {
    let island = IslandService::read();
    let stray = island.expanded(monitor)
        && island.held(monitor)
        && !island.inside(monitor)
        && matches!(key, Key::Character(_));
    drop(island);

    if stray {
        collapse(monitor);
    }
}

pub(super) fn set_segment(monitor: &str, segment: Segment) {
    if IslandService::read().segment(monitor) != segment {
        IslandService::write().set_segment(monitor, segment);
    }
}

pub(super) fn moved_to(monitor: &str, x: f32, y: f32, canvas: Canvas) {
    if IslandService::read().under(monitor).is_some() {
        IslandService::write().moved(monitor, x, y, canvas);
    }
}

pub(super) fn set_armed(monitor: &str, armed: bool) {
    if IslandService::read().armed(monitor) != armed {
        IslandService::write().set_armed(monitor, armed);
    }
}

// geometry already rounded it to whole pixels
pub(crate) fn input_area(area: Rect) -> InputArea {
    InputArea {
        x: area.x as i32,
        y: area.y as i32,
        width: area.width as i32,
        height: area.height as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismiss_collapses_expanded_surface_and_ignores_auth() {
        let monitor = "dismiss-test-mon";
        let now = Instant::now();

        IslandService::write().open(monitor, Surface::Controls, now);
        assert_eq!(
            IslandService::read().presentation(monitor),
            Presentation::Expanded(Surface::Controls)
        );

        let visit = IslandService::read().visit();
        IslandService::write().begin_dismiss(monitor, visit, now);
        assert!(IslandService::read().dismissing(monitor));
        key(monitor, Key::Escape);
        assert!(!IslandService::read().dismissing(monitor));
        IslandService::write().end_dismiss(monitor, true, now);
        assert!(IslandService::read().expanded(monitor));

        dismiss(monitor);
        assert!(!IslandService::read().expanded(monitor));

        IslandService::write().open(monitor, Surface::Launcher, now);
        assert_eq!(
            IslandService::read().presentation(monitor),
            Presentation::Expanded(Surface::Launcher)
        );

        dismiss(monitor);
        assert!(!IslandService::read().expanded(monitor));

        IslandService::write().open(monitor, Surface::Auth, now);
        assert_eq!(
            IslandService::read().presentation(monitor),
            Presentation::Expanded(Surface::Auth)
        );

        dismiss(monitor);
        assert_eq!(
            IslandService::read().presentation(monitor),
            Presentation::Expanded(Surface::Auth)
        );

        IslandService::write().displace(Surface::Auth, now);
    }
}
