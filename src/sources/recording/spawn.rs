use super::*;

pub(super) fn spawn(serial: u64, segment: u32) {
    let chosen = {
        let runtime = RUNTIME.locked();

        match (runtime.machine.phase(), &runtime.take) {
            (Phase::Running { serial: now, .. }, Some(take)) if now == serial => {
                let Some(source) = take.source.clone() else {
                    return;
                };

                (
                    source,
                    take.audio,
                    take.compositor,
                    runtime.machine.phase(),
                    take.segment(segment),
                    (take.software.is_some(), take.no_va),
                    take.recording.clone(),
                )
            }
            _ => return,
        }
    };

    let (source, audio, compositor, phase, file, (software, no_va), recording) = chosen;

    // a stop or a lock came while it was handed over: nothing is recorded, not even a microphone
    if matches!(phase, Phase::Running { stopping: true, .. }) {
        return feed(Event::Ended {
            serial,
            segment: Segment::Empty,
        });
    }

    // what encodes, from the settings the recording began with, and a window's by the pipeline it
    // runs
    let windowed = matches!(source, Source::Window { .. });
    let deadline = Instant::now() + encode::PROBE_BUDGET;
    let found =
        probe::encoding_within(&recording, software, deadline).and_then(
            |encoding| match windowed {
                true => probe::window_within(encoding, &recording, no_va, deadline),
                false => Ok((encoding, None)),
            },
        );
    let (encoding, gave_way) = match found {
        Ok(found) => found,
        Err(why) => {
            return feed(Event::Spawned {
                serial,
                started: Err(why),
            });
        }
    };

    if let Some(why) = gave_way {
        gives_way(serial, &why);
    }

    // Keep Umbriel's pending reply inside the original IPC deadline, including any fallback.
    if compositor != Compositor::Umbriel {
        RUNTIME.locked().postpone();
    }

    eprintln!("capture: encoding with {}", encoding.encoder);

    if let Source::Window { id, size, .. } = source {
        return spawn_window(serial, segment, (id, size), audio, file, encoding);
    }

    let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let ran = Ran::of(&encoding);
    let started = fs::create_dir_all(&folder)
        .map_err(|error| format!("no folder {}: {error}", folder.display()))
        .and_then(|()| {
            let file = file
                .to_str()
                .ok_or_else(|| format!("{} is not UTF-8", file.display()))?;
            let arguments = plan::recorder(compositor, &source, audio, file, &encoding);
            let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();

            wake::hold_file(RECORDER, &arguments)
                .map_err(|error| format!("cannot run {RECORDER}: {error}"))
        });

    let mut child = match started {
        Ok(child) => child,
        Err(why) => {
            return feed(Event::Spawned {
                serial,
                started: Err(why),
            });
        }
    };

    let said = child.stderr.take();
    let mut runtime = RUNTIME.locked();

    // ended while it started
    if !matches!(runtime.machine.phase(), Phase::Running { serial: now, .. } if now == serial) {
        drop(child.kill());
        drop(child.wait());
        return;
    }

    let followed = thread::Builder::new()
        .name(String::from("capture-record"))
        .spawn(move || follow(said, serial, file, ran));

    if let Err(error) = followed {
        drop(child.kill());
        drop(child.wait());

        return drop(runtime.feed(Event::Spawned {
            serial,
            started: Err(format!("cannot follow {RECORDER}: {error}")),
        }));
    }

    runtime.child = Some(Held {
        serial,
        writer: child,
        encoder: None,
        cast: None,
        said: None,
    });
    drop(runtime.feed(Event::Spawned {
        serial,
        started: Ok(()),
    }));
}

// how a segment's encoder ran, which says what to start again with if it fails before a frame
#[derive(Clone, Copy)]
pub(super) struct Ran {
    // the software encoder
    pub(super) software: bool,

    // a window's frames downloaded through the VA-API post-processor
    pub(super) va: bool,
}

impl Ran {
    pub(super) fn of(encoding: &encode::Encoding) -> Self {
        Self {
            software: encoding.encoder.kind == encode::Kind::Software,
            va: matches!(encoding.download, encode::Download::Va { .. }),
        }
    }
}

// what a segment that failed before it wrote a frame is started again with
#[derive(Debug, PartialEq)]
pub(super) enum Again {
    // EGL for the window's frames, the same encoder
    Egl,

    // the software encoder, with the VA-API download tried again
    Software,
}

/*
 * retry an encoder failure or stall at most once per fallback: failed VA-API download tries EGL;
 * a non-software encoder tries software, which retries VA-API. Vanished outputs are never retried.
 */
pub(super) fn again(ran: Ran, given: Given, fault: Fault) -> Option<Again> {
    if fault == Fault::Vanished {
        return None;
    }

    // a stall says nothing about which stage stopped, so the download that may have stalled is
    // changed first, as for an encoder that failed
    let encoder = matches!(fault, Fault::Encoder | Fault::Stalled);

    if ran.va && !given.no_va && encoder {
        Some(Again::Egl)
    } else if !ran.software && !given.software {
        Some(Again::Software)
    } else {
        None
    }
}

// what the recording has already given up on, as `Take` keeps it
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Given {
    // the VA-API download failed, so EGL is used
    pub(super) no_va: bool,

    // the software encoder was asked for
    pub(super) software: bool,
}

// what made a segment end without a frame, as far as another start could mend it
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fault {
    // the encoder, which another download or the software encoder may start
    Encoder,

    // the chain stopped receiving buffers, so nothing was written: the cast, the download or the
    // encoder is what stalled, and only another chain can tell. Walked as the encoder is, since a
    // stalled take has nothing to lose and a cast that truly delivers nothing ends the walk
    Stalled,

    // the muxer, which no other encoder start mends
    Muxer,

    // the output or window recorded is gone, which nothing mends
    Vanished,
}

/*
 * one step of `falls_back`, pure so the walk is testable: what to start again with and what the
 * recording has given up afterwards, none when there is nowhere left to go
 */
pub(super) fn step(given: Given, ran: Ran, fault: Fault) -> Option<(Again, Given)> {
    let again = again(ran, given, fault)?;

    let given = match again {
        Again::Egl => Given {
            no_va: true,
            ..given
        },
        Again::Software => Given {
            no_va: false,
            software: true,
        },
    };

    Some((again, given))
}

/*
 * a segment whose program failed, when the recording has a way left to try (`again`):
 * says so, notes it on the recording and gives the number of the segment to start again, which is
 * the one it was. None when it is not to be tried. `fault` says what failed: an encoder failure or
 * a stall may change the download, while a muxer failure only walks on to the software encoder. A
 * segment that wrote frames keeps them: the one started again writes to its own file, so nothing
 * recorded is written over or lost
 */
pub(super) fn falls_back(
    runtime: &mut Runtime,
    serial: u64,
    segment: &Segment,
    ran: Ran,
    fault: Fault,
) -> Option<u32> {
    let Segment::Lost(why) = segment else {
        return None;
    };

    let Phase::Running {
        serial: now,
        segment: number,
        ..
    } = runtime.machine.phase()
    else {
        return None;
    };

    // a program that is not there is said as it is; the software encoder needs the same ones
    if now != serial || why.ends_with("not found") {
        return None;
    }

    let take = runtime.take.as_mut()?;
    let given = Given {
        no_va: take.no_va,
        software: take.software.is_some(),
    };
    let (again, given) = step(given, ran, fault)?;

    take.no_va = given.no_va;

    match again {
        // a stall is not the download's doing only: the chain says nothing about what stopped
        Again::Egl => match fault {
            Fault::Stalled => {
                eprintln!("capture: {why}; downloading through EGL instead and recording on")
            }
            _ => eprintln!(
                "capture: the encoder failed to start with the VA-API download ({why}); downloading through EGL instead"
            ),
        },
        Again::Software => {
            take.software = Some(why.clone());

            // the muxer's own failure is not the encoder's, and says so
            let failed = match fault {
                Fault::Muxer => MUXER,
                Fault::Stalled => "the picture",
                _ => "the encoder",
            };

            match fault {
                Fault::Stalled => eprintln!("capture: {failed} stopped ({why}); recording on"),
                _ => eprintln!(
                    "capture: {failed} failed to start ({why}); recording with software x264 instead"
                ),
            }
        }
    }

    Some(number)
}

// the recording goes on with the software encoder after `why`, said once
pub(super) fn gives_way(serial: u64, why: &str) {
    let mut runtime = RUNTIME.locked();

    if runtime.machine.serial() == Some(serial)
        && let Some(take) = runtime.take.as_mut().filter(|take| take.software.is_none())
    {
        take.software = Some(why.to_owned());
        take.no_va = false;
        eprintln!("capture: {why}; recording with software x264 instead");
    }
}

/*
 * reads what the recorder prints until it exits, then tells the machine how its segment ended, or
 * starts that segment again (`falls_back`) if the recording has a way left to try
 */
