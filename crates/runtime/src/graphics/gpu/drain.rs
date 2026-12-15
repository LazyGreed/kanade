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
    // double-buffered submission tracking: `PREV` is awaited after presenting `LAST`, keeping at
    // most 1 frame in flight without stalling the CPU on the frame just submitted
    static PREV: RefCell<Option<SubmissionIndex>> = const { RefCell::new(None) };
    static LAST: RefCell<Option<SubmissionIndex>> = const { RefCell::new(None) };
    static PENDING: Cell<u32> = const { Cell::new(0) };
}

// a frame was sent, and presenting it committed it; the previous frame becomes eligible to retire
pub(crate) fn note_submitted(submission: SubmissionIndex) {
    let prev = LAST.with_borrow_mut(|last| last.replace(submission));
    if prev.is_some() {
        PREV.with_borrow_mut(|slot| *slot = prev);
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

/*
 * completion waits recycle command buffers, but the device retains its command-pool high-water.
 * limiting intermediate submissions reduces that high-water within busy frames; the final wait
 * stays after present, while the compositor displays the frame.
 */
pub(crate) fn after_frame() {
    let Some(shared) = shared::current() else {
        return;
    };

    let Some(submission) = PREV.with_borrow_mut(Option::take) else {
        let _ = shared.device.poll(PollType::Poll);
        return;
    };

    if let Some(wait) = retire(&shared.device, submission) {
        eprintln!("{}", Pacing::Retire("previous", wait));
    }
}

// full GPU drain used when hiding/closing a window or dropping its GPU resources
pub(crate) fn drain() {
    if let Some(wait) = drain_last() {
        eprintln!("{}", Pacing::Retire("drain", wait));
    }
}

impl super::Gpu {
    // Finish the wait before dropping the Vulkan surface. Redraw logs it after presentation.
    pub(crate) fn retire_for_hidden_buffer(mut self) -> Option<Duration> {
        self.release_images();
        drain_last()
    }
}

fn drain_last() -> Option<Duration> {
    let shared = shared::current()?;

    PREV.with_borrow_mut(|slot| *slot = None);
    let submission = LAST.with_borrow_mut(Option::take)?;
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
