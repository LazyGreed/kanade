use super::*;

pub(super) fn focused_output() -> Result<Option<String>, String> {
    match crate::sources::compositor::active() {
        crate::sources::compositor::Compositor::Umbriel => {
            if let Some(name) = crate::sources::umbriel::Umbriel::read()
                .seen
                .focused_output
                .clone()
            {
                return Ok(Some(name));
            }
            let reply =
                crate::sources::umbriel::outputs().map_err(|error| format!("umbriel: {error}"))?;
            Ok(crate::sources::umbriel::focused_output_from_outputs(&reply))
        }
        crate::sources::compositor::Compositor::Niri => {
            let reply = niri::ask("\"FocusedOutput\"").map_err(|error| format!("niri: {error}"))?;
            Ok(output_name(&reply))
        }
        crate::sources::compositor::Compositor::None => Ok(None),
    }
}

pub(super) fn output_name(reply: &Json) -> Option<String> {
    reply
        .get("FocusedOutput")?
        .get("name")?
        .as_str()
        .map(String::from)
}

/*
 * one worker lives as long as Kanade: `setpriv --pdeathsig` children die with their starting thread,
 * so a per-job thread would kill the recorder when it exits. Never hold this on `RUNTIME`.
 */
pub(super) static WORKER: Mutex<Option<Sender<Job>>> = Mutex::new(None);

pub(super) fn ask(job: Job) -> Result<(), String> {
    let mut worker = WORKER.locked();

    if let Some(sender) = worker.as_ref() {
        match sender.send(job) {
            Ok(()) => return Ok(()),
            // the thread is gone, which a panic it did not survive could do; start another
            Err(mpsc::SendError(back)) => {
                *worker = None;
                return start_worker(&mut worker, back);
            }
        }
    }

    start_worker(&mut worker, job)
}

pub(super) fn start_worker(worker: &mut Option<Sender<Job>>, job: Job) -> Result<(), String> {
    let (sender, receiver) = mpsc::channel::<Job>();

    thread::Builder::new()
        .name(String::from("capture-record worker"))
        .spawn(move || {
            for job in receiver {
                work(job);
            }
        })
        .map_err(|error| format!("cannot start a thread: {error}"))?;

    sender
        .send(job)
        .map_err(|_| String::from("the worker thread ended"))?;
    *worker = Some(sender);

    Ok(())
}

// runs `job`; a panic in it ends what it was for, so a failure of the thread ends the recording
pub(super) fn work(job: Job) {
    let internal = || String::from("internal error");

    match job {
        Job::Spawn { serial, segment } => survive(
            || spawn(serial, segment),
            || {
                feed(Event::Spawned {
                    serial,
                    started: Err(internal()),
                })
            },
        ),
        Job::Join { segments } => {
            survive(|| join(segments), || feed(Event::Joined(Err(internal()))))
        }
    }
}

pub(super) fn survive(work: impl FnOnce(), otherwise: impl FnOnce()) {
    if panic::catch_unwind(AssertUnwindSafe(work)).is_err() {
        otherwise();
    }
}

pub(super) fn feed(event: Event) {
    drop(RUNTIME.locked().feed(event));
}

// the picks fed in, by serial: how the region picker's tests see a recording drag arrive whole
