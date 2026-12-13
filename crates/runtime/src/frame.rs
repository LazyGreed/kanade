use std::cell::Cell;

use crate::Widget;
use crate::animation::moving;
use crate::changes::{self, Reads};
use crate::graphics::{Area, Renderer};
use crate::input::Target;
use crate::service;

thread_local! {
    // smoothed hint for pointer target count so frames avoid repeated Vec growth reallocations
    static TARGET_HINT: Cell<usize> = const { Cell::new(16) };
    static VISIBILITY_ONLY: Cell<bool> = const { Cell::new(false) };
}

/// True when the runtime will only inspect the layer window's visibility.
pub fn visibility_only() -> bool {
    VISIBILITY_ONLY.get()
}

pub(crate) fn probe_visibility<T>(view: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            VISIBILITY_ONLY.set(self.0);
        }
    }

    let _restore = Restore(VISIBILITY_ONLY.replace(true));
    view()
}

// one window's frame: what the gpu draws, and where the widgets take the pointer
pub struct Frame {
    pub renderer: Renderer,
    pub targets: Vec<Target>,

    // services read while drawing, on top of the ones the view read
    pub reads: Reads,

    // something the view or a widget drew has not arrived yet, so another frame is needed
    pub moving: bool,
}

/*
 * runs a window's view at the window's size; the services it read come
 * back with it, so a later change to one of them draws the window again
 */
pub fn run_view<T>(view: impl FnOnce() -> T, width: f32, height: f32) -> (T, Reads) {
    // what follows from a change is worked out before the view reads it
    service::derive();

    // anything read or set moving before belongs to another window; clear in place to retain capacity
    changes::clear_read();

    moving::take();

    crate::window::set_size(width, height);

    // the view runs again on every redraw, so it shows the services as they are now
    let content = view();

    let reads = changes::take_read();

    (content, reads)
}

// lays the root out in the window, draws it, and collects where it reacts to the pointer
pub fn build(root: &dyn Widget, width: f32, height: f32, scale: f32) -> Frame {
    let area = root_area(root, width, height);

    let mut renderer = Renderer::new(scale);

    root.draw(&mut renderer, area);

    let reads = changes::take_read();

    // read after drawing, since a shader that runs on time sets it while drawing
    let moving = moving::take();

    let hint = TARGET_HINT.with(Cell::get);
    let mut targets = Vec::with_capacity(hint);

    root.collect_targets(area, &mut targets);

    TARGET_HINT.with(|cell| cell.set(targets.len().clamp(8, 256)));

    Frame {
        renderer,
        targets,
        reads,
        moving,
    }
}

// the root at its own size, from the window's top left corner
fn root_area(root: &dyn Widget, width: f32, height: f32) -> Area {
    let root_width = root.width().resolve(width);
    let root_height = root.height().resolve(height);

    Area::new(0.0, 0.0, root_width, root_height)
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use super::*;
    use crate::Rectangle;

    #[test]
    fn visibility_probe_restores_the_previous_scope_even_on_unwind() {
        assert!(!visibility_only());
        probe_visibility(|| {
            assert!(visibility_only());
            let failed = std::panic::catch_unwind(|| probe_visibility(|| panic!("view failed")));
            assert!(failed.is_err());
            assert!(visibility_only());
        });
        assert!(!visibility_only());
        assert!(std::panic::catch_unwind(|| probe_visibility(|| panic!("view failed"))).is_err());
        assert!(!visibility_only());
    }

    struct StaleService;
    struct ActiveService;

    // Animation and Wayland tests also consume the process-wide moving flag.
    fn in_private_process() -> bool {
        const CHILD: &str = "KANADE_FRAME_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            return true;
        }

        let thread = std::thread::current();
        let test = thread.name().unwrap();
        assert!(test.starts_with("frame::tests::"));
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        false
    }

    #[test]
    fn run_view_discards_stale_reads_and_captures_only_current_view() {
        if !in_private_process() {
            return;
        }

        changes::note_read(TypeId::of::<StaleService>());
        moving::set();

        let (result, reads) = run_view(
            || {
                changes::note_read(TypeId::of::<ActiveService>());
                42
            },
            320.0,
            240.0,
        );

        assert_eq!(result, 42);
        assert!(!reads.contains_service::<StaleService>());
        assert!(reads.contains_service::<ActiveService>());
        assert!(!moving::take());
    }

    #[test]
    fn build_captures_moving_flag_and_targets() {
        if !in_private_process() {
            return;
        }

        moving::take();
        let root = Rectangle::new().width(120.0).height(40.0).on_click(|_| {});

        moving::set();
        let frame = build(&root, 200.0, 100.0, 1.0);

        assert!(frame.moving);
        assert_eq!(frame.targets.len(), 1);
        assert!(!moving::take());
    }
}
