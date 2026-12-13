/*
 * asks for one more frame after this one; call it from the view while
 * something you move yourself has not arrived, and stop calling it once
 * it has, so the window can rest
 */
pub fn request_frame() {
    moving::set();
}

pub mod moving {
    use std::sync::atomic::{AtomicBool, Ordering};

    // set by any animation the view read that has not arrived yet
    static MOVING: AtomicBool = AtomicBool::new(false);

    #[inline]
    pub fn set() {
        // avoid dirtying the cache line when already marked moving this frame
        if !MOVING.load(Ordering::Relaxed) {
            MOVING.store(true, Ordering::Relaxed);
        }
    }

    // asked once after each view, so the flag only ever describes that view
    #[inline]
    pub fn take() -> bool {
        // fast-path read avoids an atomic RMW on settled frames
        if !MOVING.load(Ordering::Relaxed) {
            return false;
        }
        MOVING.swap(false, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_flag_sets_and_resets_cleanly() {
        moving::take();
        assert!(!moving::take());

        request_frame();
        assert!(moving::take());
        assert!(!moving::take());
    }
}
