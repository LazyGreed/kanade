use super::*;

pub(super) struct Runtime {
    pub(super) machine: Machine,

    // the recording the machine is in, none while it is idle
    pub(super) take: Option<Take>,

    // what runs for the segment, reaped only once taken out, so while here its pids are its own
    pub(super) child: Option<Held>,

    // the `kanade` calls waiting on something of the recording
    pub(super) waiting: Vec<(Wait, Later)>,

    // the serial of a segment whose encoder a stop killed after it did not end of itself, so a
    // writer that only found the stream short is not reported as one that failed
    pub(super) escalated: Option<u64>,

    // the last recording that ended, until another starts
    pub(super) ended: Option<Ended>,

    /*
     * every path a recording was given since Kanade started, never given again, so a path names
     * one recording: a stale Stop or `kanade` waiting on an older one never mistakes a newer one
     */
    pub(super) issued: Vec<String>,
}

// what runs for one segment
pub(super) struct Held {
    pub(super) serial: u64,

    // the one that writes the file, whose end is the segment's
    pub(super) writer: Child,

    // a window's encoder, which feeds the writer and is interrupted in its place
    pub(super) encoder: Option<Child>,

    // a window's niri session, stopped by whoever takes this out, on every path
    pub(super) cast: Option<window::Cast>,

    // the encoder's reader, kept with the segment it read so its verdict outlives the join: a
    // descendant holding the pipe can keep the reader past `SAID_JOINED`
    pub(super) said: Option<Arc<Reading>>,
}

// what a waiting call waits for
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wait {
    // the pause
    Paused,

    // the end of the recording at the latest
    End,
}

// one recording, from its start to its end
pub(super) struct Take {
    // Keep the capture mode and first-frame wait consistent across retries and resumes.
    pub(super) compositor: Compositor,

    // the file it is saved to, which is also where the first segment is written
    pub(super) path: String,

    // the hidden folder beside it that holds the segments after the first, and all once joined
    pub(super) parts: PathBuf,

    // none until the area is chosen
    pub(super) source: Option<Source>,
    pub(super) audio: Audio,
    pub(super) _mix: Option<mix::MixSession>,

    // whether it can pause: the joiner is there
    pub(super) pausable: bool,

    // what ended it when it was not a stop: the window it records closed, or niri stopped sharing it
    pub(super) cut: Cut,

    // why it records with the software encoder when the one chosen did not start; none
    // while it has not had to
    pub(super) software: Option<String>,

    // a window's frames could not be downloaded through the VA-API post-processor, which failed
    // before a frame was written (a node that encodes a test frame may not import the GPU niri casts
    // from): the rest of the recording downloads through EGL, which the trial of a chain tells
    pub(super) no_va: bool,

    // accumulated elapsed duration across finished segments and start of current active segment
    pub(super) elapsed: Duration,
    pub(super) segment_started: Option<Instant>,
    // Segment number and recording time. A lost final segment takes its markers with it.
    pub(super) markers: Vec<markers::Marker>,
    pub(super) marker_count: usize,

    // the recording settings as it began: a reload of the config between a pause and the resume does
    // not change the encoder, quality or device of what is one file
    pub(super) recording: config::Recording,
}

impl Take {
    pub(super) fn elapsed_secs(&self) -> u64 {
        self.elapsed_at(Instant::now()).as_secs()
    }

    pub(super) fn elapsed_at(&self, now: Instant) -> Duration {
        self.elapsed
            + self
                .segment_started
                .map_or(Duration::ZERO, |start| now.saturating_duration_since(start))
    }

    pub(super) fn freeze_elapsed(&mut self) {
        if let Some(started) = self.segment_started.take() {
            self.elapsed += started.elapsed();
        }
    }

    // where segment `number` is written: the first to the file itself, the rest to the parts folder
    pub(super) fn segment(&self, number: u32) -> PathBuf {
        match number {
            1 => PathBuf::from(&self.path),
            _ => self.parts.join(plan::segment(number)),
        }
    }
}

pub(super) struct Ended {
    pub(super) path: String,

    // what ended it when it was not a stop
    pub(super) cut: Cut,

    // none once saved, else why nothing was
    pub(super) lost: Option<String>,
}

// what the worker thread is asked
pub(super) enum Job {
    Spawn { serial: u64, segment: u32 },
    Join { segments: u32 },
}

impl Runtime {
    pub(super) const fn new() -> Runtime {
        Runtime {
            machine: Machine::new(),
            take: None,
            child: None,
            waiting: Vec::new(),
            escalated: None,
            ended: None,
            issued: Vec::new(),
        }
    }

    // hands the machine `event` and does what it says; its refusal, if any
    pub(super) fn feed(&mut self, event: Event) -> Result<(), String> {
        let step = self.machine.step(event);

        ACTIVE.store(self.machine.busy(), Ordering::Release);

        if let Some(why) = step.refused {
            return Err(why);
        }

        for effect in step.effects {
            self.perform(effect);
        }

        Ok(())
    }

    pub(super) fn perform(&mut self, effect: Effect) {
        match effect {
            /*
             * a screenshot's picker is already up: the recording leaves its pick rather than wait
             * on it. Fed here, not through `recording::picked`, which would take `RUNTIME` while
             * this already holds it
             */
            Effect::Pick(serial) => {
                if !region::open(serial) {
                    let _ = self.feed(Event::Picked {
                        serial,
                        pick: Pick::Left,
                    });
                }
            }
            Effect::Cancel => region::close(),
            Effect::Spawn { serial, segment } => {
                if let Some(take) = &mut self.take {
                    take.segment_started = Some(Instant::now());
                    post(running(take, false));
                    spawn_ticker(serial);
                }

                // a new segment's encoder is not the one a stop escalated
                self.escalated = None;

                self.hand(Job::Spawn { serial, segment }, |why| Event::Spawned {
                    serial,
                    started: Err(why),
                });
            }
            Effect::Interrupt => {
                if let Some(take) = &mut self.take {
                    take.freeze_elapsed();
                }
                if let Some(held) = &self.child {
                    if let Err(error) =
                        clock::interrupt(held.encoder.as_ref().unwrap_or(&held.writer))
                    {
                        eprintln!("capture: cannot stop the recorder: {error}");
                    }

                    // a window's encoder that does not end is killed, whatever the writer waits on
                    if held.encoder.is_some() {
                        self.escalated = Some(held.serial);
                        escalate(held.serial);
                    }
                }
            }
            Effect::Join { segments } => {
                // one segment is the file already; joining more takes a while, which is shown
                if segments > 1
                    && let Some(path) = self.take.as_ref().map(|take| take.path.clone())
                {
                    if let Some(take) = &self.take {
                        post(saving(take));
                    }

                    /*
                     * the file is there already, so a call waiting for it is answered now rather
                     * than after a join that can outlast the CLI's patience. A failed join still
                     * refuses whoever waits after it (there is nobody left by then)
                     */
                    for later in self.answer(Wait::End) {
                        later.done(path.clone());
                    }
                }

                self.hand(Job::Join { segments }, |why| Event::Joined(Err(why)))
            }
            Effect::Paused => {
                if let Some(take) = &mut self.take {
                    take.freeze_elapsed();
                    post(running(take, true));
                }

                for later in self.answer(Wait::Paused) {
                    later.done(self.path());
                }
            }
            Effect::Declined(why) => {
                eprintln!("capture: cannot resume the recording: {why}");

                // the window closed while paused: what there is of it is saved, not left paused
                let closed = self
                    .take
                    .as_ref()
                    .is_some_and(|take| take.cut == Cut::WindowClosed);

                if let Some(take) = &mut self.take {
                    // The failed resume contributed no media, and its segment number may be reused.
                    take.segment_started = None;
                    if let Phase::Paused { segments } = self.machine.phase() {
                        take.markers.retain(|marker| marker.segment <= segments);
                    }
                    if !closed {
                        post(running(take, true));
                    }
                }

                for later in self
                    .answer(Wait::Paused)
                    .into_iter()
                    .chain(self.answer(Wait::End))
                {
                    later.refused(why.clone());
                }

                if closed {
                    drop(self.feed(Event::Stop));
                }
            }
            Effect::Left(why) => {
                self.take = None;

                for later in self
                    .answer(Wait::Paused)
                    .into_iter()
                    .chain(self.answer(Wait::End))
                {
                    later.refused(why.clone());
                }
            }
            Effect::Failed(why) => self.failed(why),
            Effect::Over(result) => self.over(result),
        }
    }

    // gives the worker `job`, or makes `failed` of why it cannot
    pub(super) fn hand(&mut self, job: Job, failed: impl FnOnce(String) -> Event) {
        if let Err(why) = ask(job) {
            drop(self.feed(failed(why)));
        }
    }

    pub(super) fn path(&self) -> String {
        self.take
            .as_ref()
            .map(|take| take.path.clone())
            .unwrap_or_default()
    }

    /*
     * the wait for a segment's first frame starts once the recorder runs, not when the call
     * arrived: the probe can take seconds before the recorder is even started, and a call answered
     * unknown while the frame is still coming says nothing of what happened
     */
    pub(super) fn postpone(&self) {
        for (waited, later) in &self.waiting {
            if *waited == Wait::End {
                later.rearm();
            }
        }
    }

    // the calls waiting for `wait`, no longer waiting
    pub(super) fn answer(&mut self, wait: Wait) -> Vec<Later> {
        let (answered, waiting) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|(waited, _)| *waited == wait);

        self.waiting = waiting;
        answered.into_iter().map(|(_, later)| later).collect()
    }

    // the recording never began, why: said to whoever asked and shown, as nothing else would
    pub(super) fn failed(&mut self, why: String) {
        eprintln!("capture: cannot record: {why}");
        self.take = None;

        for later in self
            .answer(Wait::Paused)
            .into_iter()
            .chain(self.answer(Wait::End))
        {
            later.refused(why.clone());
        }

        self.ended = Some(Ended {
            path: String::new(),
            cut: Cut::Stopped,
            lost: Some(why.clone()),
        });
        post(ended(
            Clip::Failed {
                path: String::new(),
                why,
            },
            true,
        ));
    }

    // the recording is over, saved or not: its calls are answered and its end shown
    pub(super) fn over(&mut self, result: Result<(), String>) {
        let Some(take) = self.take.take() else {
            return;
        };

        let lost = result
            .err()
            .map(|why| kept(Path::new(&take.path), &take.parts, why));

        if let Some(why) = &lost {
            eprintln!("capture: the recording ended: {why}");
        }

        for later in self
            .answer(Wait::Paused)
            .into_iter()
            .chain(self.answer(Wait::End))
        {
            match &lost {
                None => later.done(take.path.clone()),
                Some(why) => later.refused(why.clone()),
            }
        }

        let clip = match &lost {
            None => Clip::Saved {
                path: take.path.clone(),
                copied: false,
                cut: take.cut,
            },
            Some(why) => Clip::Failed {
                path: take.path.clone(),
                why: why.clone(),
            },
        };

        self.ended = Some(Ended {
            path: take.path,
            cut: take.cut,
            lost,
        });
        post(ended(clip, false));
    }

    // A press on the island has no caller waiting for the first frame.
    pub(super) fn watch(&self, later: &Later, segment: u32) {
        let Some(take) = &self.take else {
            return;
        };

        if !later.open() {
            return;
        }

        let compositor = take.compositor;
        let (watching, frame, path) = (later.clone(), take.segment(segment), take.path.clone());
        let watched = thread::Builder::new()
            .name(String::from("capture-record frame"))
            .spawn(move || {
                while watching.open() {
                    if let Some(reply) =
                        start_reply(compositor, &path, framed(&frame), watching.left())
                    {
                        watching.done(reply);
                        return;
                    }

                    thread::sleep(LOOK);
                }
            });

        if let Err(error) = watched {
            later.unknown(format!(
                "cannot watch for the first frame: {error}. It may still record to {}. {PENDING}",
                take.path
            ));
        }
    }
}

// Leave a second before Later expires. A still MP4 can buffer until stop even while
// wf-recorder receives frames, so only acknowledge the request in that case.
fn start_reply(
    compositor: Compositor,
    path: &str,
    written: bool,
    left: Duration,
) -> Option<String> {
    if written {
        return Some(path.to_owned());
    }
    (compositor == Compositor::Umbriel && left <= Duration::from_secs(1))
        .then(|| format!("Recording request accepted for {path}. {PENDING}"))
}

#[test]
fn buffered_umbriel_start_or_resume_acknowledges_dispatch_before_expiry() {
    let path = "/v/file.mp4";
    let left = Duration::from_secs(1);
    assert!(left < LATER);
    assert_eq!(
        start_reply(Compositor::Umbriel, path, false, left + LOOK),
        None
    );
    let reply = start_reply(Compositor::Umbriel, path, false, left).unwrap();
    assert!(reply.contains(path));
    assert!(reply.contains("First frame pending"));
    assert!(reply.contains("kanade capture record status"));
    assert!(reply.contains("kanade capture record stop"));
    for compositor in [Compositor::Niri, Compositor::None] {
        assert_eq!(start_reply(compositor, path, false, left), None);
    }
    assert_eq!(
        start_reply(Compositor::Umbriel, path, true, left).as_deref(),
        Some(path)
    );
}

// shown for the island, which `Island::write` takes after the runtime's lock, so its end posts after
pub(super) fn post(activity: Activity) {
    IslandService::write().post(activity, Instant::now());
    refit();
}

/*
 * a recording that starts, pauses or ends while the Launcher is open changes which rows it offers,
 * and the island asks for the body height only when a watcher does: the view draws the rows fresh
 * every frame but may not post a fit itself
 */
pub(super) fn refit() {
    let launcher = IslandService::read().surface() == Some(Surface::Launcher);

    if launcher {
        crate::surfaces::launcher::fit();
    }
}

/*
 * `why` a recording was lost, and where what was recorded of it is, if any: the file and segments
 * are kept, never deleted unless joined. A folder with no more than Kanade's empty files is let go,
 * saying nothing of what was recorded. A file at `path` is named only while Kanade's: with the
 * first segment still in the folder it was not put back, so a file there appeared meanwhile and is
 * someone else's — the name is taken, the footage is in the folder alone
 */
pub(super) fn kept(path: &Path, parts: &Path, why: String) -> String {
    let named =
        fs::metadata(path).is_ok_and(|file| file.is_file()) && media(path) != Media::Unframed;
    let taken = named && parts.join(plan::segment(1)).exists();
    let mut places = Vec::new();

    if named && !taken {
        places.push(path.display().to_string());
    }

    if holds_footage(parts) {
        places.push(parts.display().to_string());
    }

    match (places.is_empty(), taken) {
        (true, _) => why,
        (false, true) => format!(
            "{why}; the name {} was taken, and what was recorded is kept in {}",
            path.display(),
            places.join(" and ")
        ),
        (false, false) => format!(
            "{why}; what was recorded is kept in {}",
            places.join(" and ")
        ),
    }
}

/*
 * whether the parts folder holds anything but the empty files Kanade made: those it deletes, and
 * the folder with them once nothing is left. A file it cannot judge is kept, as a header alone is
 * no recording. A folder that cannot be read, or has a file of someone else's, is left alone
 */
pub(super) fn holds_footage(parts: &Path) -> bool {
    let Ok(entries) = fs::read_dir(parts) else {
        return false;
    };

    let mut footage = false;

    for entry in entries.filter_map(Result::ok) {
        let empty = entry.metadata().is_ok_and(|file| file.is_file())
            && media(&entry.path()) == Media::Unframed;
        let made = entry.file_name().to_str().is_some_and(plan::made);

        if empty && made {
            drop(fs::remove_file(entry.path()));
        } else {
            footage = true;
        }
    }

    if !footage {
        drop(fs::remove_dir(parts));
    }

    footage
}

// what `kanade capture record` asks
