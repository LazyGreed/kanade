use super::*;

pub(super) fn follow(said: Option<ChildStderr>, serial: u64, file: PathBuf, ran: Ran) {
    survive(
        || {
            let said = last_lines(said);
            let mut runtime = RUNTIME.locked();

            // under the lock, so a stop that interrupts it never signals a pid that is reaped
            let Some(Held {
                writer: mut child, ..
            }) = runtime.child.take_if(|held| held.serial == serial)
            else {
                return;
            };

            let status = child.wait();
            let written = fs::metadata(&file).is_ok_and(|file| file.len() > 0);

            // an empty file is one Kanade's recorder made, and is no recording
            if !written {
                discard_empty(&file);
            }

            let segment = classify(status, written, said);

            // a vanished output is not the encoder's doing: the first error stands
            let fault = match &segment {
                Segment::Lost(why) if vanished(why) => Fault::Vanished,
                _ => Fault::Encoder,
            };

            if let Some(number) = falls_back(&mut runtime, serial, &segment, ran, fault) {
                // the worker starts it, as any recorder: a program's life is tied to its spawning thread
                return runtime.hand(
                    Job::Spawn {
                        serial,
                        segment: number,
                    },
                    |why| Event::Spawned {
                        serial,
                        started: Err(why),
                    },
                );
            }

            drop(runtime.feed(Event::Ended { serial, segment }));
        },
        || {
            let mut runtime = RUNTIME.locked();

            if let Some(held) = runtime.child.take_if(|held| held.serial == serial) {
                drop(runtime);
                abandon(held);
                runtime = RUNTIME.locked();
            }

            drop(runtime.feed(Event::Ended {
                serial,
                segment: Segment::Lost(String::from("internal error")),
            }));
        },
    );
}

// how long an encoder told to stop has before it is killed, and then the writer after it
pub(super) const STOPPING: Duration = Duration::from_secs(5);

/*
 * kills the encoder of the segment `serial` after `STOPPING` if it is still held, then the writer after
 * as long again: a GStreamer pipeline stuck on a window that no longer draws never ends of itself,
 * and the recording, its cast and its indicator would stay up. What `follow_window` has taken out
 * is its own to end (`finish_encoder`)
 */
pub(super) fn escalate(serial: u64) {
    let watching = thread::Builder::new()
        .name(String::from("capture-record watchdog"))
        .spawn(move || {
            for writer in [false, true] {
                thread::sleep(STOPPING);

                let mut runtime = RUNTIME.locked();

                let Some(held) = runtime.child.as_mut().filter(|held| held.serial == serial) else {
                    return;
                };
                let child = match (writer, held.encoder.as_mut()) {
                    (false, Some(encoder)) => encoder,
                    _ => &mut held.writer,
                };

                eprintln!("capture: the recorder does not end; killing it");
                drop(child.kill());
            }
        });

    if let Err(error) = watching {
        eprintln!("capture: cannot watch the recorder end: {error}");
    }
}

// kills what runs for a segment that cannot go on, and ends its session
pub(super) fn abandon(mut held: Held) {
    for child in [Some(&mut held.writer), held.encoder.as_mut()]
        .into_iter()
        .flatten()
    {
        drop(child.kill());
        drop(child.wait());
    }

    if let Some(cast) = &held.cast {
        cast.stop();
    }
}

// deletes the file at `path` if it is there and empty
pub(super) fn discard_empty(path: &Path) {
    if fs::metadata(path).is_ok_and(|file| file.is_file() && file.len() == 0) {
        drop(fs::remove_file(path));
    }
}

// the last `SAID` lines `said` prints until it closes
pub(super) fn last_lines(said: Option<impl Read>) -> VecDeque<String> {
    let mut last = VecDeque::with_capacity(SAID);

    for line in said
        .into_iter()
        .flat_map(|said| BufReader::new(said).lines().map_while(Result::ok))
    {
        if last.len() == SAID {
            last.pop_front();
        }

        last.push_back(line);
    }

    last
}

/*
 * what the recorder left behind: a file with frames only when it succeeded and wrote one, as one
 * that failed may leave part of one. niri sends a frame only on damage, so a stop on a still screen
 * can come before any
 */
pub(super) fn classify(
    status: io::Result<ExitStatus>,
    written: bool,
    said: VecDeque<String>,
) -> Segment {
    match status {
        Ok(status) if status.success() && written => Segment::Written,
        Ok(status) if status.code() == Some(NOT_FOUND) => {
            Segment::Lost(format!("{RECORDER} not found"))
        }
        Ok(status) if status.success() => Segment::Empty,
        // interrupted before it had a handler (a resume stopped at once) and before any frame: it
        // wrote nothing, which is no failure
        Ok(status) if !written && status.signal() == Some(libc::SIGINT) => Segment::Empty,
        Ok(status) => {
            let said = Vec::from(said).join("; ");

            Segment::Lost(match said.is_empty() {
                true => format!("{RECORDER} ended ({status})"),
                false => format!("{RECORDER} ended ({status}): {said}"),
            })
        }
        Err(error) => Segment::Lost(format!("{RECORDER}: {error}")),
    }
}

/*
 * how long a window's encoder has to end of itself after the writer did, then to end when told to,
 * before it is killed
 */
pub(super) const ENDING: Duration = Duration::from_millis(500);
pub(super) const ENDING_TOLD: Duration = Duration::from_secs(3);

// how long the encoder's reader has to finish after it is gone; a descendant holding its stderr
// would otherwise hold the follow thread
pub(super) const SAID_JOINED: Duration = Duration::from_secs(1);

/*
 * a child's stderr, read on a thread of its own: the lines as they were printed, and whether the
 * `watchdog` element (`encode::guard`) ended the chain. The verdict is the reader's, not the lines'
 * after a join: a descendant that inherited the pipe can keep the reader past `SAID_JOINED`, and a
 * stall that a slow join lost would be read as the writer's own failure
 */
pub(super) struct Reading {
    pub(super) said: Mutex<VecDeque<String>>,
    pub(super) watchdog: AtomicBool,
    pub(super) done: AtomicBool,
}

impl Reading {
    // whether the guard ended the chain, as the reader read it: its own verdict, not a later
    // reading of lines a join may have lost
    pub(super) fn stalled(&self) -> bool {
        self.watchdog.load(Ordering::Acquire)
    }

    // whether the reader has finished with the pipe, waiting no more than `within` for it
    pub(super) fn ended_within(&self, within: Duration) -> bool {
        let deadline = Instant::now() + within;

        while !self.done.load(Ordering::Acquire) {
            if Instant::now() >= deadline {
                return false;
            }

            thread::sleep(Duration::from_millis(20));
        }

        true
    }

    // what it printed, as the last lines: once it has finished, or as far as it got by then
    pub(super) fn words(&self) -> VecDeque<String> {
        let _ = self.ended_within(SAID_JOINED);

        self.said.locked().clone()
    }
}

/*
 * reads `said` on a thread of its own, so a full pipe never holds the encoder, keeping the last
 * `SAID` lines as they are printed and whether the guard ended the chain
 */
pub(super) fn reading(said: ChildStderr) -> io::Result<Arc<Reading>> {
    let read = Arc::new(Reading {
        said: Mutex::new(VecDeque::with_capacity(SAID)),
        watchdog: AtomicBool::new(false),
        done: AtomicBool::new(false),
    });
    let held = Arc::clone(&read);

    thread::Builder::new()
        .name(String::from("capture-record said"))
        .spawn(move || {
            for line in BufReader::new(said).lines().map_while(Result::ok) {
                if stalled_of(&line) {
                    held.watchdog.store(true, Ordering::Release);
                }

                let mut last = held.said.locked();

                if last.len() == SAID {
                    last.pop_front();
                }

                last.push_back(line);
            }

            held.done.store(true, Ordering::Release);
        })?;

    Ok(read)
}

/*
 * starts what records `segment` of a window (ADR 0117), if the recording still waits for it: niri's
 * session for it, the encoder reading the session's PipeWire node, and the writer reading the
 * encoder. All of it is told to the machine as one recorder
 */
pub(super) fn spawn_window(
    serial: u64,
    segment: u32,
    (id, size): (u64, (u32, u32)),
    audio: Audio,
    file: PathBuf,
    encoding: encode::Encoding,
) {
    let failed = |why: String| {
        feed(Event::Spawned {
            serial,
            started: Err(why),
        })
    };

    let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();

    if let Err(error) = fs::create_dir_all(&folder) {
        return failed(format!("no folder {}: {error}", folder.display()));
    }

    let Some(name) = file.to_str() else {
        return failed(format!("{} is not UTF-8", file.display()));
    };

    let cast = match window::Cast::open(id) {
        Ok(cast) => cast,
        Err(why) => {
            // a resume to a window that closed while paused: what there is of it is saved
            if segment > 1
                && window::open(id) == Some(false)
                && let Some(take) = RUNTIME.locked().take.as_mut()
            {
                take.cut = Cut::WindowClosed;
            }

            return failed(why);
        }
    };

    // a stop or a lock came while niri was asked, and nothing is written yet: nothing is recorded
    let now = RUNTIME.locked().machine.phase();

    match now {
        Phase::Running {
            serial: now,
            stopping: true,
            ..
        } if now == serial => {
            cast.stop();

            return feed(Event::Ended {
                serial,
                segment: Segment::Empty,
            });
        }
        Phase::Running { serial: now, .. } if now == serial => {}
        _ => {
            cast.stop();
            return;
        }
    }

    let (mut encoder, mut writer) = match window_programs(cast.node, size, audio, name, &encoding) {
        Ok(programs) => programs,
        Err(why) => {
            cast.stop();
            return failed(why);
        }
    };

    // read as it is printed, so a full pipe never holds the encoder
    let encoder_said = encoder.stderr.take().map(reading).transpose();
    let writer_said = writer.stderr.take();
    let encoder_said = match encoder_said {
        Ok(said) => said,
        Err(error) => {
            abandon(Held {
                serial,
                writer,
                encoder: Some(encoder),
                cast: Some(cast),
                said: None,
            });
            return failed(format!("cannot read {ENCODER}: {error}"));
        }
    };
    let held = Held {
        serial,
        writer,
        encoder: Some(encoder),
        cast: Some(cast),
        said: encoder_said,
    };
    let ran = Ran::of(&encoding);
    let mut runtime = RUNTIME.locked();
    // ended while it started
    if !matches!(runtime.machine.phase(), Phase::Running { serial: now, .. } if now == serial) {
        drop(runtime);
        return abandon(held);
    }

    let followed = thread::Builder::new()
        .name(String::from("capture-record"))
        .spawn(move || follow_window(writer_said, serial, file, id, ran));
    if let Err(error) = followed {
        drop(runtime);
        abandon(held);

        return failed(format!("cannot follow {MUXER}: {error}"));
    }

    runtime.child = Some(held);
    drop(runtime.feed(Event::Spawned {
        serial,
        started: Ok(()),
    }));
}

// the encoder and the writer that reads it, started; neither is left running if the other cannot
pub(super) fn window_programs(
    node: u64,
    size: (u32, u32),
    audio: Audio,
    file: &str,
    encoding: &encode::Encoding,
) -> Result<(Child, Child), String> {
    let arguments = plan::encoder(node, size, encoding);
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let mut encoder = wake::hold_source(ENCODER, &arguments)
        .map_err(|error| format!("cannot run {ENCODER}: {error}"))?;

    let Some(output) = encoder.stdout.take() else {
        drop(encoder.kill());
        drop(encoder.wait());

        return Err(format!("{ENCODER} has no output"));
    };

    // the writer's copy is its own; this one is let go at the end, so the encoder alone writes to it
    let input = OwnedFd::from(output);
    let arguments = plan::muxer(audio, file);
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();

    match wake::hold_sink(MUXER, &arguments, &input) {
        Ok(writer) => Ok((encoder, writer)),
        Err(error) => {
            drop(encoder.kill());
            drop(encoder.wait());

            Err(format!("cannot run {MUXER}: {error}"))
        }
    }
}

/*
 * reads what the writer prints until it exits, then ends what is left of the segment: the encoder if
 * it still runs, the niri session always. Only then is the machine told, so a stop is never answered
 * with the session still cast, and a window that closed is a recording that ended, not one that failed
 */
pub(super) fn follow_window(
    writer_said: Option<ChildStderr>,
    serial: u64,
    file: PathBuf,
    id: u64,
    ran: Ran,
) {
    survive(
        || {
            let writer_said = last_lines(writer_said);

            // out of the runtime before the waits: a stop no longer signals what is taken
            let Some(mut held) = RUNTIME.locked().child.take_if(|held| held.serial == serial)
            else {
                return;
            };

            let writer = held.writer.wait();
            let (encoder, encoder_said) = match held.encoder.take() {
                Some(encoder) => finish_encoder(encoder, held.said.as_deref()),
                None => (Ok(ExitStatus::from_raw(0)), VecDeque::new()),
            };

            if let Some(cast) = &held.cast {
                cast.stop();
            }

            let written = fs::metadata(&file).is_ok_and(|file| file.len() > 0);

            if !written {
                discard_empty(&file);
            }

            /*
             * niri is asked unless both programs ended as they should: a window that closes ends
             * its cast, and whether the encoder then fails or ends of itself, the recording is a
             * saving the Clip is to say closed. Only a stop leaves both ending well with the window
             * there, which is no reason to ask niri at all
             */
            let ok = encoder_ok(&encoder) && writer.as_ref().is_ok_and(|status| status.success());
            let gone = !ok && window::open(id) == Some(false);
            let mut runtime = RUNTIME.locked();
            let segment_number = match runtime.machine.phase() {
                Phase::Running { segment, .. } => segment,
                _ => 1,
            };

            // a stop's own kill of an encoder that did not end is no failure of the encoder's
            let escalated = runtime.escalated.take_if(|escalated| *escalated == serial);
            let escalated = escalated.is_some();
            let blamed = encoder_blamed(&writer, &encoder);

            // what the guard saw, before `classify_window` takes the encoder's words. The reader's
            // own verdict, so a join that ran out of time cannot lose it. A window that closed ends
            // the cast and trips the guard too, which is a recording saved, not a stall
            let quiet = !gone && held.said.as_ref().is_some_and(|said| said.stalled());
            let stopped = !gone && written && unshared(&encoder, &encoder_said);
            let segment = classify_window(
                [writer, encoder],
                [writer_said, encoder_said],
                written,
                gone.then_some(segment_number),
                escalated,
                quiet,
            );

            // only a segment that ends the take says how it was cut: one that ends to pause is
            // followed by a resume, whose own end decides
            if segment == Segment::Written
                && let Some(cut) = cut_of(runtime.machine.phase(), gone, stopped)
                && let Some(take) = runtime.take.as_mut()
            {
                if cut == Cut::SharingStopped {
                    eprintln!(
                        "capture: niri stopped sharing the window; what was recorded is saved"
                    );
                }

                take.cut = cut;
            }

            let fault = fault_of(&segment, quiet, blamed);

            if !gone && let Some(number) = falls_back(&mut runtime, serial, &segment, ran, fault) {
                // the worker starts it, as any recorder: a program's life is tied to its spawning thread
                return runtime.hand(
                    Job::Spawn {
                        serial,
                        segment: number,
                    },
                    |why| Event::Spawned {
                        serial,
                        started: Err(why),
                    },
                );
            }

            drop(runtime.feed(Event::Ended { serial, segment }));
        },
        || {
            let held = RUNTIME.locked().child.take_if(|held| held.serial == serial);

            if let Some(held) = held {
                abandon(held);
            }

            feed(Event::Ended {
                serial,
                segment: Segment::Lost(String::from("internal error")),
            });
        },
    );
}

/*
 * waits for the encoder to end, which it does of itself once the writer has: told to after
 * `ENDING` if it does not (the writer failed, and the encoder waits on a still window), killed
 * after `ENDING_TOLD` more. What it printed, as the last lines
 */
pub(super) fn finish_encoder(
    mut encoder: Child,
    said: Option<&Reading>,
) -> (io::Result<ExitStatus>, VecDeque<String>) {
    let started = Instant::now();
    let mut told = false;

    let status = loop {
        match encoder.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(error) => break Err(error),
        }

        let waited = started.elapsed();

        if waited >= ENDING + ENDING_TOLD {
            drop(encoder.kill());
            break encoder.wait();
        }

        if waited >= ENDING && !told {
            drop(clock::interrupt(&encoder));
            told = true;
        }

        thread::sleep(Duration::from_millis(20));
    };

    // its pipe is closed now that it is gone; a reader still holding it is let go, not waited on.
    // What it said is kept, though, as far as it got: a stall is the reader's own verdict, which a
    // join that ran out of time cannot lose
    let said = said.map_or_else(VecDeque::new, Reading::words);

    (status, said)
}

// whether the encoder ended as it should: finished, or told to
pub(super) fn encoder_ok(status: &io::Result<ExitStatus>) -> bool {
    status
        .as_ref()
        .is_ok_and(|status| status.success() || status.signal() == Some(libc::SIGINT))
}

/*
 * whether the encoder is what ended the segment: it did not end as it should, and the writer did.
 * A writer that died first (a muxer of its own fault) leaves the encoder to fail on a broken pipe,
 * and blaming the encoder there would cost a restart that cannot mend it
 */
pub(super) fn encoder_blamed(
    writer: &io::Result<ExitStatus>,
    encoder: &io::Result<ExitStatus>,
) -> bool {
    !encoder_ok(encoder) && writer.as_ref().is_ok_and(|status| status.success())
}

/*
 * whether a writer that wrote nothing is only saying its stream was short: it succeeded, printed
 * nothing, or said the stream had nothing. Anything else it printed is a real failure, which `Empty`
 * must not hide
 */
pub(super) fn no_stream(writer: &io::Result<ExitStatus>, said: &VecDeque<String>) -> bool {
    writer.as_ref().is_ok_and(|status| status.success())
        || said.is_empty()
        || said.iter().any(|line| {
            [
                "no stream",
                "does not contain any stream",
                "nothing was encoded",
            ]
            .iter()
            .any(|said| line.contains(said))
        })
}

/*
 * whether one of the encoder's lines says the chain stopped receiving buffers, from the `watchdog`
 * element (`encode::guard`). Its element error is the only thing that names it, so a chain that
 * failed for another reason is left to the usual reading. Both spellings: the element's own name in
 * the error's first line, and the words it carries
 */
pub(super) fn stalled_of(line: &str) -> bool {
    line.contains("GstWatchdog") || line.contains("Watchdog triggered")
}

/*
 * what made a segment end without a frame, from what the guard saw and what is blamed: the window
 * path's own reading of `Segment`, kept here so a stall cannot be lost to a writer's words
 */
pub(super) fn fault_of(segment: &Segment, quiet: bool, blamed: bool) -> Fault {
    match segment {
        Segment::Lost(why) if vanished(why) => Fault::Vanished,
        _ if quiet => Fault::Stalled,
        _ if blamed => Fault::Encoder,
        _ => Fault::Muxer,
    }
}

/*
 * whether `why` names a target that is gone rather than an encoder that would not start: the same
 * output or window is gone whichever encoder reads it, so another start cannot mend it
 */
pub(super) fn vanished(why: &str) -> bool {
    let why = why.to_lowercase();
    let named = ["output", "window", "source", "monitor", "target", "display"]
        .iter()
        .any(|what| why.contains(what));
    let gone = [
        "not found",
        "no such",
        "gone",
        "not available",
        "does not exist",
        "failed to find",
        "could not find",
        "cannot find",
    ]
    .iter()
    .any(|gone| why.contains(gone));

    named && gone
}

/*
 * whether the encoder ended because its cast did: niri's "Stop sharing" removes the cast under
 * `pipewiresrc`, which then fails with `target not found`. Called only for a window that is still
 * open with a frame written; a window that closed is read before it, and no frame is a start that
 * failed
 */
pub(super) fn cut_of(phase: Phase, gone: bool, stopped: bool) -> Option<Cut> {
    // a segment asked to end so as to pause, and not the take, ends Paused: nothing is cut yet
    if matches!(
        phase,
        Phase::Running {
            pausing: true,
            stopping: false,
            ..
        }
    ) {
        return None;
    }

    if gone {
        Some(Cut::WindowClosed)
    } else if stopped {
        Some(Cut::SharingStopped)
    } else {
        None
    }
}

pub(super) fn unshared(encoder: &io::Result<ExitStatus>, said: &VecDeque<String>) -> bool {
    encoder
        .as_ref()
        .is_ok_and(|status| status.code() == Some(1))
        && said
            .iter()
            .any(|line| line.contains("pipewiresrc") && line.contains("target not found"))
}

/*
 * what the writer and the encoder (in that order) left behind. A window closing ends the encoder,
 * then the writer, with the file whole: that is a segment written, and if no frame was, nothing of
 * this segment (`closed` holds its number when the window closed). `escalated` is whether a stop
 * killed the encoder because it did not end of itself, which is no failure of the encoder's, and
 * `stalled` is the guard's verdict, which the reader holds whether or not its join ran out of time
 */
pub(super) fn classify_window(
    [writer, encoder]: [io::Result<ExitStatus>; 2],
    [writer_said, encoder_said]: [VecDeque<String>; 2],
    written: bool,
    closed: Option<u32>,
    escalated: bool,
    stalled: bool,
) -> Segment {
    let not_found = |status: &io::Result<ExitStatus>| {
        status
            .as_ref()
            .is_ok_and(|status| status.code() == Some(NOT_FOUND))
    };

    if not_found(&encoder) {
        return Segment::Lost(format!("{ENCODER} not found"));
    }

    if not_found(&writer) {
        return Segment::Lost(format!("{MUXER} not found"));
    }

    let writer_ok = writer.as_ref().is_ok_and(|status| status.success());
    let blamed = encoder_blamed(&writer, &encoder);

    match (writer_ok && written, closed) {
        (true, Some(_)) => return Segment::Written,
        // niri ended the cast of a window that is still open: what was written is the recording
        (true, None) if unshared(&encoder, &encoder_said) => return Segment::Written,
        // a stop that killed an encoder which did write frames is a stop, not a failure
        (true, None) if encoder_ok(&encoder) || (escalated && written) => return Segment::Written,
        _ => {}
    }

    match closed {
        // an earlier segment is whole, which `Empty` leaves be
        Some(segment) if !written && segment > 1 => return Segment::Empty,
        Some(_) if !written => {
            return Segment::Lost(String::from("the window closed before a frame was written"));
        }
        _ => {}
    }

    // told to stop before a frame: the encoder ended, and the writer found no stream, which it may
    // call a failure
    if !written && encoder_ok(&encoder) && no_stream(&writer, &writer_said) {
        return Segment::Empty;
    }

    /*
     * only call this a stall when the window remains open; a closing window also trips the guard.
     * The missing buffer could be from the cast, download, or encoder, so do not assign blame.
     */
    if closed.is_none() && stalled {
        return Segment::Lost(format!("no picture arrived for {}s", QUIET.as_secs()));
    }

    // the encoder first when it is what failed; a muxer that died first is what ended the segment
    let (program, status, said) = if blamed {
        (ENCODER, encoder, encoder_said)
    } else {
        (MUXER, writer, writer_said)
    };

    if !written
        && status
            .as_ref()
            .is_ok_and(|s| s.signal() == Some(libc::SIGINT))
    {
        return Segment::Empty;
    }

    let said = Vec::from(said).join("; ");

    Segment::Lost(match (status, said.is_empty()) {
        (Err(error), _) => format!("{program}: {error}"),
        (Ok(status), true) => format!("{program} ended ({status})"),
        (Ok(status), false) => format!("{program} ended ({status}): {said}"),
    })
}

/*
 * a window closed, as niri says: a recording of it that is paused, with no program running to find
 * out, is saved as it is. One that runs finds out itself. Called on the niri thread, so it only
 * looks at a flag unless a recording is on
 */
