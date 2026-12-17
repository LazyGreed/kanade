//! Screen recording: `kanade capture record
//! start` records the focused output or an area with wf-recorder, or a window with niri's screen
//! cast (`window`), encoded on the GPU through VA-API or NVENC, else on the CPU, with no sound, the speakers' or the
//! microphone's, to `~/Videos/Screencasts`; `pause` and `resume` end
//! the recorder's file and start another, `stop` saves the lot as one file, and `status` says how
//! the recording stands. wf-recorder captures through niri's wlr-screencopy, which niri counts as a
//! cast, so the privacy cluster shows it, and the microphone, without asking this Module. While it
//! records, a Persistent Ongoing Recording Activity offers Pause and Stop; once saved, a Transient
//! one copies its path or opens it.
//!
//! niri hands a recorder a frame only once the screen changes, and on a still screen that is often
//! the island the draw thread, which answers IPC, would draw, so neither `start` nor `stop` waits on
//! the recorder. A start normally returns its path once a frame is written. Umbriel can
//! acknowledge dispatch earlier if the MP4 is still buffering. Stop waits for the save.
//!
//! wf-recorder is a holder: one recording runs while it does. The first segment is written
//! to the recording's own file, so one that is never paused is there from its first frame; segments
//! after a pause live in a hidden folder beside it, joined with the first at the end. `machine` moves
//! the recording between states; the programs it runs (the recorder, the area picker, the joiner)
//! all start from one worker thread, as a child started through `setpriv --pdeathsig` dies with the
//! thread that started it. A window is recorded by two programs and a niri session (`window`), but
//! is one segment to the machine, whose end is the file's writer ending.

mod activity;
mod api;
mod encode;
mod machine;
mod markers;
mod mix;
mod plan;
mod probe;
mod runtime;
mod save;
mod segment;
mod spawn;
mod window;
mod worker;

pub use activity::*;
pub use api::*;
pub use markers::mark_at;
pub(crate) use markers::{Edit, LABEL_LIMIT, Marker, review};
pub use save::*;

use runtime::*;

use segment::*;

use spawn::*;

use worker::*;

use self::runtime::Runtime;
pub(crate) use self::window::Cast;

use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::os::fd::OwnedFd;
use std::os::unix::process::ExitStatusExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ExitStatus};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::{MutexExt, service::Service};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;

use self::encode::QUIET;
use self::machine::{Effect, Event, Machine, Phase, Pick, Segment};
use self::plan::MUXER;
pub(crate) use self::plan::Source;
pub use self::plan::{Audio, ENCODER, JOINER, RECORDER, Rect};
use super::capture::{self, COPY, SHOW, SHOWN, region};
use super::compositor::Compositor;
use super::json::Json;
use super::niri::{self, Heard};
use super::wake::{self, Failed, NOT_FOUND};
use crate::clock;
use crate::config;
use crate::island::activity::{
    Action, Activity, Clip, Cut, Detail, Id, Interrupt, Kind, Lifetime, Priority, Scope,
};
use crate::island::presentation::Surface;
use crate::island::service::IslandService;
use crate::later::{LATER, Later};
use crate::lock;

// the recording's actions
pub const STOP: &str = "stop";
pub const PAUSE: &str = "pause";
pub const RESUME: &str = "resume";

// the last lines the recorder printed, which say why it ended
const SAID: usize = 4;

// how often a `start` looks for the first frame, which niri sends only when the screen changes
const LOOK: Duration = Duration::from_millis(50);

// how long the joiner has to put the segments together, which only copies them
const JOINING: Duration = Duration::from_secs(600);

// where recordings are saved, under the home
const FOLDER: &str = "Videos/Screencasts";

static RUNTIME: Mutex<Runtime> = Mutex::new(Runtime::new());

/*
 * whether a recording is in any state but none, which the lock reads without taking `RUNTIME`:
 * the lock's hook runs under the lock's own mutex, which `lock::holds` (asked before `RUNTIME`
 * is taken, never under it) takes too
 */
static ACTIVE: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
static PICKED: Mutex<Vec<(u64, Option<Rect>)>> = Mutex::new(Vec::new());

/// Receives the chosen region from Kanade's own region picker (or None if cancelled).
pub fn picked(serial: u64, rect: Option<Rect>) {
    #[cfg(test)]
    PICKED.locked().push((serial, rect));

    let mut runtime = RUNTIME.locked();

    if runtime.machine.serial() != Some(serial) {
        return;
    }

    let pick = match (rect, runtime.take.as_mut()) {
        (Some(rect), Some(take)) => {
            take.source = Some(Source::Area(rect));
            Pick::Chosen
        }
        _ => Pick::Left,
    };

    drop(runtime.feed(Event::Picked { serial, pick }));
}

// what the picker fed for a serial, for the region picker's routing tests; the entry is taken out,
// so a later test cannot be answered by a pick an earlier one heard
#[cfg(test)]
pub(crate) fn picked_for(serial: u64) -> Option<Option<Rect>> {
    let mut picked = PICKED.locked();
    let index = picked.iter().rposition(|(heard, _)| *heard == serial)?;

    Some(picked.remove(index).1)
}

// forgets every pick heard so far, so a test proves the drag it makes is what arrives
#[cfg(test)]
pub(crate) fn clear_picked() {
    PICKED.locked().clear();
}

// starts the recorder of `segment`, if the recording still waits for it
#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::process::Command;

    use super::*;

    #[test]
    fn a_failed_start_gives_way_once_per_step_and_never_loops() {
        let ran = |software, va| Ran { software, va };
        let given = |no_va, software| Given { no_va, software };

        // a VA-API download goes to EGL first, whatever the encoder, when the encoder failed
        assert_eq!(
            again(ran(false, true), given(false, false), Fault::Encoder),
            Some(Again::Egl)
        );
        assert_eq!(
            again(ran(true, true), given(false, false), Fault::Encoder),
            Some(Again::Egl)
        );

        // not when the muxer did: the download is not to blame, so a hardware encoder goes on
        assert_eq!(
            again(ran(false, true), given(false, false), Fault::Muxer),
            Some(Again::Software)
        );
        assert_eq!(
            again(ran(true, true), given(false, false), Fault::Muxer),
            None
        );

        // software on EGL has nowhere to go
        assert_eq!(
            again(ran(true, false), given(true, true), Fault::Encoder),
            None
        );
        assert_eq!(
            again(ran(true, false), given(false, false), Fault::Encoder),
            None
        );

        // the walk of a window whose encoder fails every time, as the recording keeps it: the most
        // steps, then none. NVENC on VA-API, then on EGL, then software on VA-API (its own failure
        // is not the download's), then on EGL. It walks `step`, which is what `falls_back` walks
        let mut state = given(false, false);
        let mut steps = 0;
        let mut walked = Vec::new();

        loop {
            let ran = ran(state.software, !state.no_va);

            let Some((again, next)) = step(state, ran, Fault::Encoder) else {
                break;
            };

            walked.push(again);
            state = next;
            steps += 1;
            assert!(steps <= 3);
        }

        assert_eq!(steps, 3);
        assert_eq!(
            walked,
            [Again::Egl, Again::Software, Again::Egl],
            "a step that stops clearing no_va loops"
        );
    }

    #[test]
    fn the_verb_reads_its_target_and_audio() {
        let start = |target, audio| Some(Request::Start(Start { target, audio }));
        let area = Rect {
            x: 10,
            y: 20,
            width: 300,
            height: 200,
        };

        assert_eq!(
            Request::parse(&["start"]),
            start(Target::Screen, Audio::None)
        );
        assert_eq!(
            Request::parse(&["start", "mic"]),
            start(Target::Screen, Audio::Mic)
        );
        assert_eq!(
            Request::parse(&["start", "screen", "system"]),
            start(Target::Screen, Audio::System)
        );
        assert_eq!(
            Request::parse(&["start", "area"]),
            start(Target::Area(None), Audio::None)
        );
        // the rectangle in one word or two
        assert_eq!(
            Request::parse(&["start", "area", "10,20 300x200", "none"]),
            start(Target::Area(Some(area)), Audio::None)
        );
        assert_eq!(
            Request::parse(&["start", "area", "10,20", "300x200", "system"]),
            start(Target::Area(Some(area)), Audio::System)
        );

        // the focused window at the start, or one by its id; mic as ever only when asked for
        assert_eq!(
            Request::parse(&["start", "window"]),
            start(Target::Window(None), Audio::None)
        );
        assert_eq!(
            Request::parse(&["start", "window", "149"]),
            start(Target::Window(Some(149)), Audio::None)
        );
        assert_eq!(
            Request::parse(&["start", "window", "149", "system"]),
            start(Target::Window(Some(149)), Audio::System)
        );
        assert_eq!(
            Request::parse(&["start", "window", "mic"]),
            start(Target::Window(None), Audio::Mic)
        );
        assert_eq!(
            Request::parse(&["start", "screen", "both"]),
            start(Target::Screen, Audio::Both)
        );
        assert_eq!(
            Request::parse(&["start", "screen", "mix"]),
            start(Target::Screen, Audio::Both)
        );
        assert_eq!(
            Request::parse(&["start", "area", "both"]),
            start(Target::Area(None), Audio::Both)
        );
        assert_eq!(
            Request::parse(&["start", "window", "mix"]),
            start(Target::Window(None), Audio::Both)
        );

        for bad in [
            &["start", "window", "kitty"][..],
            &["start", "window", "-3"],
            &["start", "window", "1", "2"],
            &["start", "screen", "window"],
            &["start", "area", "nowhere"],
            &["start", "screen", "area"],
            &["start", "loud"],
            &["pause", "now"],
            &["record"],
        ] {
            assert_eq!(Request::parse(bad), None, "{bad:?}");
        }

        assert_eq!(Request::parse(&["pause"]), Some(Request::Pause));
        assert_eq!(Request::parse(&["resume"]), Some(Request::Resume));
        assert_eq!(Request::parse(&["stop"]), Some(Request::Stop));
        assert_eq!(Request::parse(&["status"]), Some(Request::Status));
    }

    // a recording is started or taken up again only with the session unlocked; ending is always allowed
    #[test]
    fn a_locked_session_starts_and_resumes_nothing() {
        let start = Request::Start(Start {
            target: Target::Screen,
            audio: Audio::None,
        });

        for request in [&start, &Request::Resume] {
            assert!(allowed(request, true).is_err());
            assert!(allowed(request, false).is_ok());
        }

        for request in [Request::Pause, Request::Stop, Request::Status] {
            assert!(allowed(&request, true).is_ok());
        }
    }

    #[test]
    fn the_segments_are_beside_the_file_and_hidden() {
        assert_eq!(
            parts(Path::new(
                "/h/Videos/Screencasts/Screencast from 2026-10-07 15-36-38 (2).mp4"
            )),
            Path::new("/h/Videos/Screencasts/.Screencast from 2026-10-07 15-36-38 (2).parts")
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kanade-recording-{name}-{}", std::process::id()));

        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).expect("a scratch folder");
        dir
    }

    fn exited(code: i32) -> io::Result<ExitStatus> {
        Ok(ExitStatus::from_raw(code << 8))
    }

    fn killed(signal: i32) -> io::Result<ExitStatus> {
        Ok(ExitStatus::from_raw(signal))
    }

    // a resume stopped at once ends by SIGINT before the recorder has a handler: that wrote nothing
    #[test]
    fn a_segment_interrupted_before_any_frame_is_empty_not_lost() {
        let none = VecDeque::new();

        assert_eq!(
            classify(killed(libc::SIGINT), false, none.clone()),
            Segment::Empty
        );
        assert_eq!(classify(exited(0), false, none.clone()), Segment::Empty);
        assert_eq!(classify(exited(0), true, none.clone()), Segment::Written);
        // one with frames that died unfinished is no whole file
        assert!(matches!(
            classify(killed(libc::SIGINT), true, none.clone()),
            Segment::Lost(_)
        ));
        assert!(matches!(
            classify(killed(libc::SIGKILL), false, none.clone()),
            Segment::Lost(_)
        ));
        assert!(matches!(classify(exited(1), false, none), Segment::Lost(_)));
    }

    // the recorder's empty file is deleted, a file with frames never
    #[test]
    fn only_an_empty_file_is_discarded() {
        let dir = scratch("discard");
        let (empty, full) = (dir.join("a.mp4"), dir.join("b.mp4"));

        fs::write(&empty, b"").unwrap();
        fs::write(&full, b"frames").unwrap();
        discard_unframed(&empty);
        discard_unframed(&full);
        discard_unframed(&dir.join("missing.mp4"));

        assert!(!empty.exists());
        assert!(full.exists());
        drop(fs::remove_dir_all(&dir));
    }

    // a folder of nothing but empty files of Kanade's is let go and says nothing was kept; one with
    // frames, or a file of someone else's, stays and is named
    #[test]
    fn a_lost_recording_names_only_what_there_is_of_it() {
        let dir = scratch("kept");
        let (path, parts) = (dir.join("a.mp4"), dir.join(".a.parts"));

        fs::create_dir(&parts).unwrap();
        fs::write(parts.join("002.mp4"), b"").unwrap();
        assert_eq!(kept(&path, &parts, String::from("gone")), "gone");
        assert!(!parts.exists());

        fs::create_dir(&parts).unwrap();
        fs::write(parts.join("002.mp4"), b"frames").unwrap();
        assert!(kept(&path, &parts, String::from("gone")).contains(&*parts.to_string_lossy()));

        // the file at the name is Kanade's (the first segment was put back): both are named
        fs::write(&path, b"frames").unwrap();
        assert!(kept(&path, &parts, String::from("gone")).contains(" and "));

        // the first segment still in the folder: the file at the name is someone else's, so the
        // name is said to be taken and only the folder is named as holding the recording
        fs::write(&path, b"theirs").unwrap();
        fs::write(parts.join(plan::segment(1)), b"frames").unwrap();
        let said = kept(&path, &parts, String::from("gone"));
        assert!(said.contains("was taken") && said.ends_with(&*parts.to_string_lossy()));
        assert!(
            !said
                .split("kept in")
                .nth(1)
                .unwrap()
                .contains(&*path.to_string_lossy())
        );

        fs::remove_file(&path).unwrap();
        fs::remove_file(parts.join(plan::segment(1))).unwrap();
        fs::remove_file(parts.join("002.mp4")).unwrap();
        fs::write(parts.join("notes.txt"), b"").unwrap();
        assert!(kept(&path, &parts, String::from("gone")).contains("kept in"));
        assert!(parts.join("notes.txt").exists());
        drop(fs::remove_dir_all(&dir));
    }

    // data integrity: the file a recording is saved to is never replaced by a move
    #[test]
    fn a_move_never_replaces_a_name_taken() {
        let dir = scratch("move");
        let (from, to) = (dir.join("from.mp4"), dir.join("to.mp4"));

        fs::write(&from, b"new").unwrap();
        fs::write(&to, b"taken").unwrap();

        assert_eq!(
            move_new(&from, &to).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&to).unwrap(), b"taken");
        assert_eq!(fs::read(&from).unwrap(), b"new");

        fs::remove_file(&to).unwrap();
        move_new(&from, &to).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"new");
        drop(fs::remove_dir_all(&dir));
    }

    // a recording never paused is its file already: nothing is moved or joined, and an empty folder goes
    #[test]
    fn a_recording_of_one_segment_is_saved_where_it_was_written() {
        let dir = scratch("one");
        let (path, parts) = (dir.join("a.mp4"), dir.join(".a.parts"));

        assert!(saved(&parts, &path, 1).is_err());

        fs::write(&path, b"frames").unwrap();
        fs::create_dir(&parts).unwrap();
        assert_eq!(saved(&parts, &path, 1), Ok(()));
        assert_eq!(fs::read(&path).unwrap(), b"frames");
        assert!(!parts.exists());
        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn picked_with_mismatched_serial_does_nothing() {
        picked(
            999_999,
            Some(Rect {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
            }),
        );
    }

    fn said(lines: &[&str]) -> VecDeque<String> {
        lines.iter().map(|line| String::from(*line)).collect()
    }

    fn segment(
        writer: io::Result<ExitStatus>,
        encoder: io::Result<ExitStatus>,
        written: bool,
        closed: Option<u32>,
    ) -> Segment {
        segment_said(writer, encoder, &["writer"], &["encoder"], written, closed)
    }

    fn segment_said(
        writer: io::Result<ExitStatus>,
        encoder: io::Result<ExitStatus>,
        writer_said: &[&str],
        encoder_said: &[&str],
        written: bool,
        closed: Option<u32>,
    ) -> Segment {
        classify_window(
            [writer, encoder],
            [said(writer_said), said(encoder_said)],
            written,
            closed,
            false,
            encoder_said.iter().any(|line| stalled_of(line)),
        )
    }

    /*
     * niri's Stop sharing ends the cast of a window that stays open: `pipewiresrc` says `target not
     * found` and the encoder exits 1 with the file whole. That is a recording saved, as a closed
     * window is, not the raw GStreamer error as a failure (live, `stop-cast`)
     */
    #[test]
    fn stop_sharing_saves_what_was_written() {
        let target = &[
            "ERROR: from element /GstPipeline:pipeline0/GstPipeWireSrc:pipewiresrc0: stream error: target not found",
        ];
        let ended =
            |written| segment_said(exited(0), exited(1), &["writer"], target, written, None);

        assert_eq!(ended(true), Segment::Written);
        // before a frame it is a start that failed, and says what
        assert!(matches!(ended(false), Segment::Lost(why) if why.contains("target not found")));
        // any other encoder failure with the window open is still a failure
        assert!(matches!(
            segment(exited(0), exited(1), true, None),
            Segment::Lost(_)
        ));
    }

    /*
     * niri's Stop sharing racing a Pause: the segment ends Written and the machine pauses, so the
     * cut must not stick, or the take's normal stop after a resume says "sharing stopped" (found
     * in review)
     */
    #[test]
    fn a_cut_that_only_pauses_is_not_the_takes_cut() {
        let running = |pausing, stopping| Phase::Running {
            serial: 1,
            segment: 1,
            pausing,
            stopping,
        };

        assert_eq!(cut_of(running(true, false), false, true), None);
        assert_eq!(cut_of(running(true, false), true, false), None);
        assert_eq!(
            cut_of(running(false, false), false, true),
            Some(Cut::SharingStopped)
        );
        assert_eq!(
            cut_of(running(true, true), true, false),
            Some(Cut::WindowClosed)
        );
        assert_eq!(cut_of(running(false, true), false, false), None);
    }

    /*
     * a window that closes ends the encoder, then the writer with its file whole: the recording is
     * saved, as a stop would; one that ends with nothing written has nothing to save
     */
    #[test]
    fn a_window_that_closes_ends_the_segment_not_the_recording() {
        // told to stop: the encoder was interrupted and finished the stream
        assert_eq!(segment(exited(0), exited(0), true, None), Segment::Written);
        assert_eq!(
            segment(exited(0), killed(libc::SIGINT), true, None),
            Segment::Written
        );
        // closed: the encoder failed, the file is whole
        assert_eq!(
            segment(exited(0), exited(1), true, Some(1)),
            Segment::Written
        );
        // the same without the window closing is a failure of the encoder, named
        let Segment::Lost(why) = segment(exited(0), exited(1), true, None) else {
            panic!("saved");
        };
        assert!(why.contains(ENCODER) && why.contains("encoder"), "{why}");

        // closed before a frame: the first segment is nothing, a later one leaves the earlier whole
        assert!(matches!(
            segment(exited(1), exited(1), false, Some(1)),
            Segment::Lost(_)
        ));
        assert_eq!(
            segment(exited(1), exited(1), false, Some(2)),
            Segment::Empty
        );
    }

    #[test]
    fn a_window_stopped_before_a_frame_is_empty_and_a_missing_program_is_said() {
        assert_eq!(segment(exited(0), exited(0), false, None), Segment::Empty);
        // the writer fails on a stream with nothing in it, which is no failure
        assert_eq!(
            segment_said(
                exited(1),
                exited(0),
                &["nothing was encoded"],
                &[],
                false,
                None
            ),
            Segment::Empty
        );
        assert_eq!(
            segment_said(
                exited(1),
                killed(libc::SIGINT),
                &["Output file does not contain any stream"],
                &[],
                false,
                None
            ),
            Segment::Empty
        );
        // a writer that failed for its own reason is named, not hidden as an empty segment
        let Segment::Lost(why) = segment(exited(1), exited(0), false, None) else {
            panic!("empty");
        };
        assert!(why.contains(MUXER) && why.contains("writer"), "{why}");
        // the writer failed: its words, the encoder having only found its pipe closed
        let Segment::Lost(why) = segment(exited(1), exited(0), true, None) else {
            panic!("saved");
        };
        assert!(why.contains(MUXER) && why.contains("writer"), "{why}");
        assert!(matches!(
            segment(exited(127), exited(0), false, None),
            Segment::Lost(why) if why.contains("not found")
        ));
        assert!(matches!(
            segment(exited(0), exited(127), false, None),
            Segment::Lost(why) if why.contains(ENCODER)
        ));
    }

    /*
     * a confirmed defect, once, at the seam it crossed: a window's chain that stopped receiving
     * buffers hung until the user stopped the take, because nothing failed and `falls_back` only
     * walks a `Segment::Lost`. The guard (`encode::guard`) now ends it, and what it says must be
     * read as the stall it is, not as an encoder that would not start
     */
    #[test]
    fn a_chain_the_guard_stopped_is_a_stall_and_walks_the_fallback() {
        let stopped = [
            "ERROR: from element /GstPipeline:pipeline0/GstWatchdog:watchdog0: Watchdog triggered",
        ];

        // nothing written, the window still there: a stall, named as one and not as the encoder
        let Segment::Lost(why) = segment_said(
            exited(234),
            exited(1),
            &["Output file does not contain any stream"],
            &stopped,
            false,
            None,
        ) else {
            panic!("not a stall");
        };

        assert!(why.contains("no picture arrived"), "{why}");
        assert!(why.contains(&QUIET.as_secs().to_string()), "{why}");
        assert!(!why.contains("failed to start"), "{why}");

        // a window that closed ends the cast and trips the guard too, and that is a saving, not a
        // stall: the closed cases are read before it
        assert_eq!(
            segment_said(exited(0), exited(1), &["writer"], &stopped, true, Some(1)),
            Segment::Written
        );

        // a stall walks to EGL and then to software, as a failed encoder does, and stops there
        let ran = Ran {
            software: false,
            va: true,
        };
        let given = Given {
            no_va: false,
            software: false,
        };
        let (again, after) = step(given, ran, Fault::Stalled).expect("nowhere to go");

        assert_eq!(
            (again, after),
            (
                Again::Egl,
                Given {
                    no_va: true,
                    ..given
                }
            )
        );

        let (again, after) = step(after, ran, Fault::Stalled).expect("nowhere to go");

        assert_eq!(
            (again, after),
            (
                Again::Software,
                Given {
                    no_va: false,
                    software: true
                }
            )
        );

        // software tries the VA-API download once more (the stall may have been the encoder's own),
        // then there is nowhere left: three restarts at most, as for a failed encoder
        let (again, after) = step(after, ran, Fault::Stalled).expect("nowhere to go");

        assert_eq!(
            (again, after),
            (
                Again::Egl,
                Given {
                    no_va: true,
                    software: true
                }
            )
        );
        assert_eq!(step(after, ran, Fault::Stalled), None);
    }

    fn window_take() -> Take {
        Take {
            compositor: Compositor::Niri,
            path: String::from("/h/a.mp4"),
            parts: PathBuf::from("/h/.a.parts"),
            source: Some(Source::Window {
                id: 7,
                size: (800, 600),
                app: None,
            }),
            audio: Audio::None,
            _mix: None,
            pausable: true,
            cut: Cut::Stopped,
            software: None,
            no_va: false,
            elapsed: Duration::ZERO,
            segment_started: None,
            markers: Vec::new(),
            marker_count: 0,
            recording: config::get().recording.clone(),
        }
    }

    #[test]
    fn markers_follow_the_active_clock_and_reject_stale_or_paused_presses() {
        let (mut runtime, serial) = windowed();
        let now = Instant::now();
        let take = runtime.take.as_mut().unwrap();
        take.segment_started = Some(now);
        let path = take.path.clone();
        assert!(!runtime.mark("old.mp4", now));
        assert!(runtime.mark(&path, now + Duration::from_secs(1)));
        runtime.machine.step(Event::Pause { framed: true });
        assert!(!runtime.mark(&path, now));
        runtime.machine.step(Event::Ended {
            serial,
            segment: Segment::Written,
        });
        assert!(!runtime.mark(&path, now));
        runtime.machine.step(Event::Resume);
        let take = runtime.take.as_mut().unwrap();
        take.elapsed = Duration::from_secs(2);
        take.segment_started = Some(now + Duration::from_secs(60));
        assert!(runtime.mark(&path, now + Duration::from_secs(61)));
        assert_eq!(
            runtime
                .take
                .unwrap()
                .markers
                .into_iter()
                .map(|m| (m.segment, m.time))
                .collect::<Vec<_>>(),
            [(1, Duration::from_secs(1)), (2, Duration::from_secs(3))]
        );
    }

    #[test]
    fn marker_edits_are_bound_to_the_take_and_cue() {
        let (mut runtime, serial) = windowed();
        let now = Instant::now();
        let take = runtime.take.as_mut().unwrap();
        take.segment_started = Some(now);
        let path = take.path.clone();
        let at = now + Duration::from_millis(125);
        assert!(runtime.mark(&path, at));
        assert!(runtime.mark(&path, at));
        let first = runtime.review(&path, 0, Edit::View).unwrap().0.unwrap();
        assert!(
            runtime
                .review("other.mp4", 0, Edit::Remove(&first))
                .is_none()
        );
        for invalid in ["  ", "two\nlines", &"x".repeat(LABEL_LIMIT + 1)] {
            assert!(
                runtime
                    .review(&path, 0, Edit::Rename(&first, invalid))
                    .is_none()
            );
        }
        runtime.machine.step(Event::Pause { framed: true });
        runtime.machine.step(Event::Ended {
            serial,
            segment: Segment::Written,
        });
        let (second, count) = runtime.review(&path, 0, Edit::Remove(&first)).unwrap();
        assert_eq!(count, 1);
        let second = second.unwrap();
        let renamed = runtime
            .review(&path, 0, Edit::Rename(&second, "  A & <B> --> C  "))
            .unwrap()
            .0
            .unwrap();
        assert!(runtime.review(&path, 0, Edit::Remove(&second)).is_none());
        assert!(runtime.review(&path, 1, Edit::Remove(&renamed)).is_none());
        let dir = scratch("edited-markers");
        let video = dir.join("clip.mp4");
        markers::export(&video, 1, &runtime.take.as_ref().unwrap().markers).unwrap();
        assert_eq!(
            fs::read_to_string(video.with_extension("vtt")).unwrap(),
            "WEBVTT\n\n00:00:00.125 --> 00:00:02.125\nA &amp; &lt;B&gt; --&gt; C\n\n"
        );
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            runtime.review(&path, 0, Edit::Remove(&renamed)),
            Some((None, 0))
        );
        runtime.machine.step(Event::Stop);
        assert!(runtime.review(&path, 0, Edit::View).is_none());
    }

    #[test]
    fn marker_track_is_optional_private_and_never_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("markers");
        let video = dir.join("clip.mp4");
        let track = video.with_extension("vtt");
        let marks = [
            Marker::new(1, Duration::from_millis(3_659_125), 1),
            Marker::new(2, Duration::from_secs(4000), 2),
        ];
        markers::export(&video, 1, &[]).unwrap();
        assert!(!track.exists());
        markers::export(&video, 1, &marks).unwrap();
        assert_eq!(
            fs::metadata(&track).unwrap().permissions().mode() & 0o077,
            0
        );
        assert!(markers::export(&video, 2, &marks).is_err());
        assert_eq!(
            fs::read_to_string(track).unwrap(),
            "WEBVTT\n\n01:00:59.125 --> 01:01:01.125\nMarker 1\n\n"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    // a recording running its first segment, with a window's take
    fn windowed() -> (Runtime, u64) {
        let mut runtime = Runtime::new();

        runtime.machine.step(Event::Start { pick: false });

        let serial = runtime.machine.serial().expect("a recording");

        runtime.take = Some(window_take());

        (runtime, serial)
    }

    /*
     * a confirmed defect: the guard's verdict was read from the encoder's lines once its reader was
     * joined, and a reader a descendant held past `SAID_JOINED` gave none of them back, so a chain
     * that had stopped receiving buffers was read as the writer's own failure: no fallback was
     * walked, and the user got the muxer's "Output file does not contain any stream" for a stall
     */
    #[test]
    fn a_stall_whose_reader_missed_the_deadline_is_still_a_stall() {
        let (mut printed, pipe) = UnixStream::pair().expect("a pipe");
        let reader = reading(ChildStderr::from(OwnedFd::from(pipe))).expect("a reader");

        // the guard's own error, as `encode::guard` prints it, then the pipe held open by a
        // descendant: the reader has its line and never finishes
        printed
            .write_all(
                b"ERROR: from element /GstPipeline:pipeline0/GstWatchdog:watchdog0: Watchdog triggered\n",
            )
            .expect("a line");
        printed.flush().expect("a line");

        let deadline = Instant::now() + Duration::from_secs(5);

        while !reader.stalled() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }

        assert!(reader.stalled());
        assert!(!reader.ended_within(SAID_JOINED));

        // the encoder ended as a guarded one does and the writer is left to say it wrote no
        // stream, so nothing is blamed on the encoder (`encoder_blamed` is false)
        let (_, words) = finish_encoder(ended_child(), Some(&reader));

        // the derivation `follow_window` makes: the segment is classified with the guard's verdict,
        // which the reader holds whether or not a join ran out of time
        let quiet = reader.stalled();
        let segment = classify_window(
            [exited(234), exited(1)],
            [
                said(&["Output file does not contain any stream"]),
                words.clone(),
            ],
            true,
            None,
            false,
            quiet,
        );
        let fault = fault_of(&segment, quiet, false);

        assert_eq!(fault, Fault::Stalled, "{words:?}");

        // and it is said as the stall it is, not as the muxer's missing stream
        let Segment::Lost(why) = &segment else {
            panic!("a stall is lost, not written: {segment:?}");
        };
        assert!(why.contains("no picture arrived"), "{why}");

        // and it is walked as a stall: the download is changed first, the encoder not given up
        let ran = Ran {
            software: false,
            va: true,
        };
        let (mut runtime, serial) = windowed();

        assert_eq!(
            falls_back(&mut runtime, serial, &segment, ran, fault),
            Some(1)
        );

        let take = runtime.take.as_ref().expect("a take");

        assert!(take.no_va);
        assert!(take.software.is_none());
    }

    // an encoder that has ended as it should
    fn ended_child() -> Child {
        Command::new("true").spawn().expect("a child")
    }
    /*
     * a confirmed defect: a stall after the segment had written frames ended the recording as
     * failed instead of walking the encoder fallback, because `falls_back` gave up on any segment
     * that wrote. A stall now walks it, on the segment it is, so its frames stay where they are
     */
    #[test]
    fn a_stall_after_frames_walks_the_fallback_on_the_same_segment() {
        let ran = Ran {
            software: false,
            va: true,
        };
        let (mut runtime, serial) = windowed();
        let stalled = Segment::Lost(format!("no picture arrived for {}s", QUIET.as_secs()));

        // the download is changed first, on the segment the stall happened in
        assert_eq!(
            falls_back(&mut runtime, serial, &stalled, ran, Fault::Stalled),
            Some(1)
        );
        assert!(runtime.take.as_ref().expect("a take").no_va);

        // then the software encoder, as for a failed one
        assert_eq!(
            falls_back(&mut runtime, serial, &stalled, ran, Fault::Stalled),
            Some(1)
        );
        assert!(runtime.take.as_ref().expect("a take").software.is_some());

        // a muxer that failed says nothing of the encoder: the walk is not the muxer's
        let (mut muxer, serial) = windowed();
        let muxed = Segment::Lost(String::from("ffmpeg ended (exit status: 1): Output file"));

        assert_eq!(
            falls_back(&mut muxer, serial, &muxed, ran, Fault::Muxer),
            Some(1)
        );

        // a program that is not there mends nothing, and neither does a segment that is not lost
        let (mut missing, serial) = windowed();

        assert_eq!(
            falls_back(
                &mut missing,
                serial,
                &Segment::Lost(format!("{ENCODER} not found")),
                ran,
                Fault::Encoder
            ),
            None
        );
        assert_eq!(
            falls_back(&mut missing, serial, &Segment::Written, ran, Fault::Encoder),
            None
        );

        // an output that is gone is no encoder's failure
        let (mut gone, serial) = windowed();

        assert_eq!(
            falls_back(
                &mut gone,
                serial,
                &Segment::Lost(String::from("the output Virtual-1 is gone")),
                ran,
                Fault::Vanished
            ),
            None
        );
    }

    /*
     * a confirmed defect: a segment lost on a resume ended the recording as failed and left the
     * earlier segments in the hidden folder, so the user got a split recording and a Failed clip
     * for damage to the last segment only. They are joined into the one file instead
     */
    #[test]
    fn a_lost_segment_on_a_resume_still_joins_what_was_recorded() {
        let dir = scratch("resume-lost");
        let (path, parts) = (dir.join("a.mp4"), dir.join(".a.parts"));

        // a resume writes its segment beside the file, which holds the first
        fs::create_dir(&parts).unwrap();
        fs::write(&path, b"first").unwrap();
        fs::write(parts.join(plan::segment(2)), b"damaged").unwrap();

        // what the machine asks for after a stall on segment 2: one segment, and it is the file.
        // The take is a recording saved, not a failed one, so nothing is joined and the file stays
        assert_eq!(saved(&parts, &path, 1), Ok(()));
        assert_eq!(fs::read(&path).unwrap(), b"first");
        // what the stalled segment wrote is kept, not deleted: Kanade deletes only a join's own
        assert_eq!(fs::read(parts.join(plan::segment(2))).unwrap(), b"damaged");
        drop(fs::remove_dir_all(&dir));
    }

    /*
     * a stop that had to kill an encoder which did write frames saved a recording: the kill is the
     * stop's, not a failure of the encoder's
     */
    #[test]
    fn an_encoder_a_stop_killed_after_writing_is_a_recording() {
        let escalated = |writer, encoder, written, closed| {
            classify_window(
                [writer, encoder],
                [said(&["writer"]), said(&["encoder"])],
                written,
                closed,
                true,
                false,
            )
        };

        assert_eq!(
            escalated(exited(0), killed(libc::SIGKILL), true, None),
            Segment::Written
        );
        // nothing written is still nothing, the kill or not
        assert_ne!(
            escalated(exited(0), killed(libc::SIGKILL), false, None),
            Segment::Written
        );
    }

    /*
     * a muxer that dies first leaves the encoder to fail on a broken pipe, and a vanished output
     * cannot be mended by another encoder: neither is the encoder's fault
     */
    #[test]
    fn only_the_encoders_own_failure_is_another_start() {
        let given = Given {
            no_va: false,
            software: false,
        };
        let va = Ran {
            software: false,
            va: true,
        };

        assert!(encoder_blamed(&exited(0), &exited(1)));
        assert!(!encoder_blamed(&exited(1), &exited(1)));
        assert!(!encoder_blamed(&exited(0), &exited(0)));

        assert_eq!(
            step(given, va, Fault::Encoder),
            Some((
                Again::Egl,
                Given {
                    no_va: true,
                    software: false
                }
            ))
        );
        // the muxer's own failure is no reason to move the download
        assert_eq!(
            step(given, va, Fault::Muxer),
            Some((
                Again::Software,
                Given {
                    no_va: false,
                    software: true
                }
            ))
        );
        // nothing is tried for an output that is gone
        assert_eq!(step(given, va, Fault::Vanished), None);

        assert!(vanished("the output DP-1 is gone"));
        assert!(vanished("wf-recorder: no such window"));
        assert!(!vanished("h264_vaapi: cannot open the device"));
    }
}
