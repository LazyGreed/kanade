use super::*;
use crate::sources::compositor::{self, CaptureCapabilities, WindowCapture};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Start(Start),
    Pause,
    Resume,
    Stop,
    Status,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub target: Target,
    pub audio: Audio,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    // the focused output
    Screen,

    // the rectangle, or one the user chooses on screen
    Area(Option<Rect>),

    // the window of niri with this id, or the focused one at the start; the id, not the title,
    // which changes
    Window(Option<u64>),
}

impl Request {
    /*
     * `start [screen|area [<x,y WxH>]|window [<id>]] [none|system|mic]`, `pause`, `resume`,
     * `stop` or `status`, the words after `record`. The rectangle is one word or two
     */
    pub fn parse(words: &[&str]) -> Option<Request> {
        match words {
            ["start", rest @ ..] => Start::parse(rest).map(Request::Start),
            ["pause"] => Some(Request::Pause),
            ["resume"] => Some(Request::Resume),
            ["stop"] => Some(Request::Stop),
            ["status"] => Some(Request::Status),
            _ => None,
        }
    }
}

impl Start {
    pub(super) fn parse(words: &[&str]) -> Option<Start> {
        let (words, audio) = match words.split_last() {
            Some((last, rest)) => match Audio::parse(last) {
                Some(audio) => (rest, audio),
                None => (words, Audio::None),
            },
            None => (words, Audio::None),
        };

        let target = match words {
            [] | ["screen"] => Target::Screen,
            ["area"] => Target::Area(None),
            ["area", rectangle @ ..] => Target::Area(Some(Rect::parse(&rectangle.join(" "))?)),
            ["window"] => Target::Window(None),
            ["window", id] => Target::Window(Some(id.parse().ok()?)),
            _ => return None,
        };

        Some(Start { target, audio })
    }
}

// how the recording stands, as `status` says it
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    // none since Kanade started
    Idle,

    // the user is choosing an area
    Picking,

    // the recorder runs but wrote no frame yet; `what` says what it records and hears
    Starting { what: String, path: String },

    Recording { what: String, path: String },

    Paused { what: String, path: String },

    // asked to finish the file
    Finishing { path: String },

    Saved { path: String },

    Failed { path: String, why: String },
}

pub(super) const PENDING: &str = "First frame pending. Check with `kanade capture record status` or stop with `kanade capture record stop`.";

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Status::Idle => write!(f, "not recording"),
            Status::Picking => write!(f, "choosing an area to record"),
            Status::Starting { what, path } => {
                write!(f, "starting to record {what} to {path}\n{PENDING}")
            }
            Status::Recording { what, path } => write!(f, "recording {what} to {path}"),
            Status::Paused { what, path } => write!(f, "paused recording {what} to {path}"),
            Status::Finishing { path } => write!(f, "finishing {path}"),
            Status::Saved { path } => write!(f, "saved {path}"),
            Status::Failed { path, why } if path.is_empty() => write!(f, "failed to record\n{why}"),
            Status::Failed { path, why } => write!(f, "failed to record to {path}\n{why}"),
        }
    }
}

/*
 * does what `request` asks. A start returns a path after the first frame or a pending
 * acknowledgement on Umbriel. A stop answers once the file is saved.
 */
pub fn request(request: Request, later: Later) {
    if request == Request::Status {
        later.done(status().to_string());
        return;
    }

    if let Err(why) = ask_for(request, &later) {
        later.refused(why);
    }
}

/*
 * does what a press on the island asks, which has no one to answer: a start that fails is shown by
 * a Failed Activity, as nothing else would say so
 */
pub fn press(request: Request) {
    let start = matches!(request, Request::Start(_));

    if let Err(why) = ask_for(request, &Later::detached()) {
        eprintln!("capture: {why}");

        let runtime = RUNTIME.locked();

        if start && !runtime.machine.busy() {
            post(ended(
                Clip::Failed {
                    path: String::new(),
                    why,
                },
                true,
            ));
        }
    }
}

// refused while the session is locked, or locking: nothing is started or taken up again then
pub(super) fn allowed(request: &Request, locked: bool) -> Result<(), String> {
    match request {
        Request::Start(_) | Request::Resume if locked => Err(String::from("the session is locked")),
        _ => Ok(()),
    }
}

pub(super) fn ask_for(request: Request, later: &Later) -> Result<(), String> {
    // before the runtime is taken: the lock's mutex is never asked for under it
    allowed(&request, lock::holds())?;

    let begins = matches!(request, Request::Start(_) | Request::Resume);

    match request {
        Request::Start(start) => begin(start, later)?,
        Request::Pause => pause(later)?,
        Request::Resume => resume(later)?,
        Request::Stop => stop(later)?,
        Request::Status => {}
    }

    // the session locked since it was looked at, and the lock's hook found nothing recording
    if begins && lock::holds() {
        drop(RUNTIME.locked().feed(Event::Lock));
    }

    Ok(())
}

#[cfg(test)]
pub(crate) fn resolve_source(target: Target) -> Result<Option<Source>, String> {
    resolve_for(target, compositor::active().capture())
}

fn resolve_for(
    target: Target,
    capabilities: CaptureCapabilities,
) -> Result<Option<Source>, String> {
    match target {
        Target::Screen if !capabilities.focused_output => Err(String::from(
            "no compositor with a focused output to record",
        )),
        Target::Screen => Ok(Some(Source::Output(
            focused_output()?.ok_or("no output to record")?,
        ))),
        Target::Area(Some(area)) => Ok(Some(Source::Area(area.fitted()?))),
        Target::Window(id) => {
            if capabilities.window == WindowCapture::Unavailable {
                return Err(String::from("window recording requires Umbriel or niri"));
            }
            if capabilities.window == WindowCapture::FixedRegion {
                if id.is_some() {
                    return Err(String::from(
                        "recording a specific window by id is not supported under umbriel; focus it first",
                    ));
                }
                let (x, y, width, height) = capture::umbriel_focused_window_rect()?;
                let rect = Rect {
                    x,
                    y,
                    width,
                    height,
                }
                .fitted()?;
                return Ok(Some(Source::FixedWindow(rect)));
            }

            for program in [ENCODER, MUXER] {
                if !wake::found(program) {
                    return Err(format!("{program} is not installed; it records a window"));
                }
            }

            let found = window::find(id)?;

            Ok(Some(Source::window(
                found.id,
                found.width,
                found.height,
                found.app,
            )?))
        }
        Target::Area(None) => Ok(None),
    }
}

#[test]
fn capture_rejects_unavailable_targets_before_starting_helpers() {
    let unavailable = Compositor::None.capture();
    assert!(resolve_for(Target::Screen, unavailable).is_err());
    assert!(resolve_for(Target::Window(None), unavailable).is_err());
    assert_eq!(resolve_for(Target::Area(None), unavailable), Ok(None));
    let umbriel = Compositor::Umbriel.capture();
    let area = Rect::parse("10,20 300x200").unwrap();
    assert_eq!(resolve_for(Target::Area(None), umbriel), Ok(None));
    assert_eq!(
        resolve_for(Target::Area(Some(area)), umbriel),
        Ok(Some(Source::Area(area)))
    );
    let invalid = Rect { width: 1, ..area };
    assert!(
        resolve_for(Target::Area(Some(invalid)), umbriel)
            .unwrap_err()
            .contains("too small")
    );
    assert!(
        resolve_for(Target::Window(Some(7)), umbriel)
            .unwrap_err()
            .contains("focus it first")
    );
}

#[test]
fn only_a_pending_status_includes_first_frame_guidance() {
    let what = String::from("DP-1");
    let path = String::from("/v/file.mp4");
    let pending = Status::Starting {
        what: what.clone(),
        path: path.clone(),
    }
    .to_string();
    assert!(pending.starts_with("starting to record DP-1 to /v/file.mp4"));
    assert!(pending.contains("kanade capture record stop"));
    assert_eq!(
        Status::Recording { what, path }.to_string(),
        "recording DP-1 to /v/file.mp4"
    );
}

// starts recording what `start` says, to a path `later` is answered with
pub(super) fn begin(start: Start, later: &Later) -> Result<(), String> {
    let Start { target, audio } = start;
    let pick = target == Target::Area(None);

    let compositor = compositor::active();
    let source = resolve_for(target, compositor.capture())?;

    let dir = capture::home(FOLDER).ok_or("no recording folder: HOME is not set")?;

    fs::create_dir_all(&dir)
        .map_err(|error| format!("no recording folder {}: {error}", dir.display()))?;

    let pausable = wake::found(JOINER);
    let mut runtime = RUNTIME.locked();

    if runtime.machine.busy() {
        return Err(match &runtime.take {
            Some(_) if matches!(runtime.machine.phase(), Phase::Picking { .. }) => {
                String::from("already choosing an area to record")
            }
            Some(take) => format!("already recording to {}", take.path),
            None => String::from("already recording"),
        });
    }

    let mix = if audio == Audio::Both {
        Some(mix::MixSession::create()?)
    } else {
        None
    };

    let path = capture::free(
        &dir,
        &format!("Screencast from {}", clock::stamp()),
        "mp4",
        |path| {
            path.exists()
                || parts(path).exists()
                || path.with_extension("vtt").exists()
                || runtime
                    .issued
                    .iter()
                    .any(|issued| path == Path::new(issued))
        },
    );
    let parts = parts(&path);
    let path = path
        .to_str()
        .ok_or_else(|| format!("{} is not UTF-8", path.display()))?
        .to_owned();

    runtime.issued.push(path.clone());
    runtime.ended = None;
    runtime.take = Some(Take {
        compositor,
        path: path.clone(),
        parts,
        source,
        audio,
        _mix: mix,
        pausable,
        cut: Cut::Stopped,
        software: None,
        no_va: false,
        elapsed: Duration::ZERO,
        segment_started: None,
        markers: Vec::new(),
        marker_count: 0,
        recording: config::get().recording.clone(),
    });

    if pick {
        // the user takes their time, which `later` would not wait for
        runtime.feed(Event::Start { pick })?;

        // a screenshot's picker already up leaves this pick at once: no area can be chosen
        if !matches!(runtime.machine.phase(), Phase::Picking { .. }) {
            return Err(String::from("a screenshot picker is already open"));
        }

        later.done("choose the area on screen; recording starts when you have");
        return Ok(());
    }

    later.unsettled(format!(
        "no frame confirmed within {}s for {path}. {PENDING}",
        LATER.as_secs()
    ));
    runtime.waiting.push((Wait::End, later.clone()));
    runtime.feed(Event::Start { pick })?;
    runtime.watch(later, 1);

    Ok(())
}

// the folder beside the file at `path` that holds its segments, hidden
pub(super) fn parts(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();

    path.with_file_name(format!(".{stem}.parts"))
}

// ends the segment the recorder writes, so as to pause between it and the next
pub(super) fn pause(later: &Later) -> Result<(), String> {
    let mut runtime = RUNTIME.locked();
    let take = runtime.take.as_ref().ok_or("not recording")?;

    if !take.pausable {
        return Err(format!(
            "{JOINER} is not installed; it joins the segments of a paused recording"
        ));
    }

    // niri sends the first frame only once the screen changes, and a segment without one is empty
    let framed = match runtime.machine.phase() {
        Phase::Running { segment, .. } => framed(&take.segment(segment)),
        _ => false,
    };
    if !framed
        && take.compositor == Compositor::Umbriel
        && matches!(
            runtime.machine.phase(),
            Phase::Running {
                pausing: false,
                stopping: false,
                ..
            }
        )
    {
        return Err(format!("Cannot pause yet. {PENDING}"));
    }

    later.unsettled(format!(
        "the segment did not finish within {}s; the recording may still pause",
        LATER.as_secs()
    ));
    runtime.waiting.push((Wait::Paused, later.clone()));

    if let Err(why) = runtime.feed(Event::Pause { framed }) {
        runtime.waiting.pop();
        return Err(why);
    }

    Ok(())
}

// starts the next segment with the same first-frame wait as the first segment
pub(super) fn resume(later: &Later) -> Result<(), String> {
    let mut runtime = RUNTIME.locked();

    later.unsettled(format!(
        "no frame confirmed within {}s for {}. {PENDING}",
        LATER.as_secs(),
        runtime.path()
    ));
    runtime.waiting.push((Wait::End, later.clone()));

    if let Err(why) = runtime.feed(Event::Resume) {
        runtime.waiting.pop();
        return Err(why);
    }

    if let Phase::Running { segment, .. } = runtime.machine.phase() {
        runtime.watch(later, segment);
    }

    Ok(())
}

// ends the recording, whatever it does, which answers `later` once the file is saved
pub(super) fn stop(later: &Later) -> Result<(), String> {
    let mut runtime = RUNTIME.locked();

    // an area not yet chosen has no file to wait for
    if matches!(runtime.machine.phase(), Phase::Picking { .. }) {
        runtime.feed(Event::Stop)?;
        later.done(String::new());
        return Ok(());
    }

    later.unsettled(format!(
        "the recording did not finish within {}s; it may still be saved at {}",
        LATER.as_secs(),
        runtime.path()
    ));
    runtime.waiting.push((Wait::End, later.clone()));

    if let Err(why) = runtime.feed(Event::Stop) {
        runtime.waiting.pop();
        return Err(why);
    }

    Ok(())
}

pub fn status() -> Status {
    let runtime = RUNTIME.locked();
    let what = |take: &Take| {
        let what = take.source.as_ref().map(Source::said).unwrap_or_default();
        let what = match take.audio.heard() {
            Some(heard) => format!("{what}, {heard}"),
            None => what,
        };

        match &take.software {
            Some(_) => format!("{what}, software encoding"),
            None => what,
        }
    };

    match (runtime.machine.phase(), &runtime.take) {
        (Phase::Picking { .. }, _) => Status::Picking,
        (Phase::Joining, Some(take)) => Status::Finishing {
            path: take.path.clone(),
        },
        (Phase::Running { stopping: true, .. }, Some(take)) => Status::Finishing {
            path: take.path.clone(),
        },
        (Phase::Running { segment, .. }, Some(take)) if framed(&take.segment(segment)) => {
            Status::Recording {
                what: what(take),
                path: take.path.clone(),
            }
        }
        (Phase::Running { .. }, Some(take)) => Status::Starting {
            what: what(take),
            path: take.path.clone(),
        },
        (Phase::Paused { .. }, Some(take)) => Status::Paused {
            what: what(take),
            path: take.path.clone(),
        },
        _ => match &runtime.ended {
            Some(Ended {
                path, lost: None, ..
            }) => Status::Saved { path: path.clone() },
            Some(Ended {
                path,
                lost: Some(why),
                ..
            }) => Status::Failed {
                path: path.clone(),
                why: why.clone(),
            },
            None => Status::Idle,
        },
    }
}

/*
 * an action of the recording at `path`, as its Activity's Stop, Pause or Resume does; none if that
 * recording is over, so a stale one never reaches a newer recording
 */
pub fn stop_at(path: &str) {
    act_at(path, Request::Stop);
}

pub fn pause_at(path: &str) {
    act_at(path, Request::Pause);
}

pub fn resume_at(path: &str) {
    act_at(path, Request::Resume);
}

pub(super) fn act_at(path: &str, request: Request) {
    if RUNTIME.locked().path() != path {
        return;
    }

    if let Err(why) = ask_for(request, &Later::detached()) {
        eprintln!("capture: {why}");
    }
}

/*
 * the session is locking: whatever is recorded is saved and no more is. Called under the lock's own
 * mutex, so it only looks at a flag and starts a thread
 */
pub fn locked() {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }

    let spawned = thread::Builder::new()
        .name(String::from("capture-lock"))
        .spawn(|| drop(RUNTIME.locked().feed(Event::Lock)));

    if let Err(error) = spawned {
        eprintln!("capture: cannot save the recording as the session locks: {error}");
    }
}

// the recording at `path` copied, shown so unless a newer recording took its place
pub fn copied(path: &str) {
    let runtime = RUNTIME.locked();

    let last = match &runtime.ended {
        Some(Ended {
            path: saved,
            cut,
            lost: None,
        }) if saved == path => Some(*cut),
        _ => None,
    };

    if !runtime.machine.busy()
        && let Some(cut) = last
    {
        post(ended(
            Clip::Saved {
                path: path.to_owned(),
                copied: true,
                cut,
            },
            false,
        ));
    }
}

// the focused output's name, none while the active compositor focuses none
