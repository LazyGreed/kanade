use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use vello::wgpu::{Device, PollError, PollType, SubmissionIndex};

use crate::timing::{self, Pacing};

use super::shared;

// how long the wait on a frame may take before the gpu is called stuck
const STUCK: Duration = Duration::from_secs(1);

// recycle commands within busy frames to reduce the device's retained pool high-water
const SUBMISSION_BUDGET: u32 = 32;

thread_local! {
    // most recent submission across any window, used only by full device `drain()` on teardown
    static LATEST: RefCell<Option<SubmissionIndex>> = const { RefCell::new(None) };
    static PENDING: Cell<u32> = const { Cell::new(0) };
}

// per-window double-buffered submission tracking: `prev` is awaited after presenting `last`,
// keeping at most 1 frame in flight per window without stalling Window 2 on Window 1's submission
pub(super) struct Submissions<T = SubmissionIndex> {
    prev: Option<T>,
    last: Option<T>,
}

impl<T> Default for Submissions<T> {
    fn default() -> Self {
        Self {
            prev: None,
            last: None,
        }
    }
}

impl<T> Submissions<T> {
    pub(super) fn note_submitted(&mut self, submission: T) {
        if let Some(prev) = self.last.replace(submission) {
            self.prev = Some(prev);
        }
    }

    pub(super) fn take_prev(&mut self) -> Option<T> {
        self.prev.take()
    }

    pub(super) fn take_last(&mut self) -> Option<T> {
        self.prev = None;
        self.last.take()
    }
}

// wait between intermediate submissions, before another encoder is acquired
pub(super) fn intermediate_submission(device: &Device, submission: Option<SubmissionIndex>) {
    let pending = PENDING.get().saturating_add(1);
    PENDING.set(pending);
    if pending < SUBMISSION_BUDGET {
        return;
    }

    match device.poll(PollType::Wait {
        submission_index: submission,
        timeout: Some(STUCK),
    }) {
        Ok(_) => PENDING.set(0),
        Err(PollError::Timeout) => eprintln!("kanade: the gpu is still on a frame {STUCK:?} later"),
        Err(_) => {}
    }
}

// non-blocking device poll for windows without a live `Gpu` instance
pub(crate) fn after_frame() {
    let Some(shared) = shared::current() else {
        return;
    };

    let _ = shared.device.poll(PollType::Poll);
}

// full GPU drain used when hiding/closing a window or dropping its GPU resources
pub(crate) fn drain() {
    if let Some(wait) = drain_latest() {
        eprintln!("{}", Pacing::Retire("drain", wait));
    }
}

// Clear submission tracking state after full device teardown so a future device starts clean.
pub(super) fn reset() {
    LATEST.with_borrow_mut(Option::take);
    PENDING.set(0);
}

impl super::Gpu {
    // a frame was sent, and presenting it committed it; this window's previous frame becomes eligible to retire
    pub(super) fn note_submitted(&mut self, submission: SubmissionIndex) {
        self.submissions.note_submitted(submission.clone());
        LATEST.with_borrow_mut(|latest| *latest = Some(submission));
    }

    /*
     * completion waits recycle command buffers, but the device retains its command-pool high-water.
     * limiting intermediate submissions reduces that high-water within busy frames; the final wait
     * stays after present, while the compositor displays the frame, and only awaits this window's
     * own prior submission so multi-window redraws never stall on another window's same-frame work.
     */
    pub(crate) fn after_frame(&mut self) {
        let Some(submission) = self.submissions.take_prev() else {
            let _ = self.device.poll(PollType::Poll);
            return;
        };

        if let Some(wait) = retire(&self.device, submission) {
            eprintln!("{}", Pacing::Retire("previous", wait));
        }
    }

    // Finish the wait before dropping the Vulkan surface. Redraw logs it after presentation.
    pub(crate) fn retire_for_hidden_buffer(mut self) -> Option<Duration> {
        self.release_images();
        let submission = self.submissions.take_last()?;
        retire(&self.device, submission)
    }
}

fn drain_latest() -> Option<Duration> {
    let shared = shared::current()?;
    let submission = LATEST.with_borrow_mut(Option::take)?;
    retire(&shared.device, submission)
}

fn retire(device: &Device, submission: SubmissionIndex) -> Option<Duration> {
    let wait = PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(STUCK),
    };
    let started = timing::enabled().then(Instant::now);
    let result = device.poll(wait);
    let elapsed = started.map(|start| start.elapsed());

    /*
     * a device lost is already handled: wgpu calls the lost callback the shell exits from, and a
     * fatal error in the poll itself panics. what is left is a gpu still on a frame, whose
     * resources the next drain frees
     */
    match result {
        Ok(_) => PENDING.set(0),
        Err(PollError::Timeout) => eprintln!("kanade: the gpu is still on a frame {STUCK:?} later"),
        Err(_) => {}
    }
    elapsed
}

#[cfg(test)]
mod tests {
    use super::Submissions;

    #[test]
    fn per_window_submissions_do_not_stall_sibling_window_same_frame() {
        let mut window_one = Submissions::default();
        let mut window_two = Submissions::default();

        // Frame 1: both windows submit; neither has a prior submission of its own to wait on.
        window_one.note_submitted(1u64);
        assert_eq!(window_one.take_prev(), None);

        window_two.note_submitted(2u64);
        assert_eq!(window_two.take_prev(), None);

        // Frame 2: each window retires only its own prior frame submission.
        window_one.note_submitted(3u64);
        assert_eq!(window_one.take_prev(), Some(1));
        assert_eq!(window_one.take_prev(), None);

        window_two.note_submitted(4u64);
        assert_eq!(window_two.take_prev(), Some(2));
        assert_eq!(window_two.take_prev(), None);
    }

    #[test]
    fn take_last_retires_latest_and_clears_prev() {
        let mut submissions = Submissions::default();
        submissions.note_submitted(10u64);
        submissions.note_submitted(20u64);
        assert_eq!(submissions.take_last(), Some(20));
        assert_eq!(submissions.take_prev(), None);
        assert_eq!(submissions.take_last(), None);
    }
}
