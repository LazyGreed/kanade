/*
 * asks for one more frame after this one; call it from the view while
 * something you move yourself has not arrived, and stop calling it once
 * it has, so the window can rest
 */
pub fn request_frame() {
    moving::set();
}

pub mod moving {
    use std::cell::Cell;

    thread_local! {
        // Each UI thread samples its own view and consumes its own frame request.
        static MOVING: Cell<bool> = const { Cell::new(false) };
    }

    #[inline]
    pub fn set() {
        MOVING.set(true);
    }

    #[inline]
    pub fn take() -> bool {
        MOVING.replace(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_ui_thread_cannot_consume_a_frame_request() {
        request_frame();
        assert!(!std::thread::spawn(moving::take).join().unwrap());
        assert!(moving::take());
    }

    #[test]
    fn moving_flag_sets_and_resets_cleanly() {
        moving::take();
        assert!(!moving::take());

        request_frame();
        assert!(moving::take());
        assert!(!moving::take());
    }
}
