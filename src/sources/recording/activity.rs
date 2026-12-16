use super::*;

pub fn recording(island: &IslandService) -> Option<String> {
    standing(island).path
}

// how the recording the island shows stands, for the Surface that offers to end or pause it
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    // none while none records
    pub path: Option<String>,
    pub paused: bool,
    pub pausable: bool,
    // A saving clip retains its path but no longer has a running clock or controls.
    pub elapsed_secs: Option<u64>,
}

pub fn standing(island: &IslandService) -> Standing {
    match island.activity(&id()).map(Activity::detail) {
        Some(Detail::Recording(Clip::Recording {
            path,
            paused,
            pausable,
            elapsed_secs,
            ..
        })) => Standing {
            path: Some(path.clone()),
            paused: *paused,
            pausable: *pausable,
            elapsed_secs: Some(*elapsed_secs),
        },
        // joining the segments: still the recording, with nothing left to pause
        Some(Detail::Recording(Clip::Saving { path })) => Standing {
            path: Some(path.clone()),
            ..Standing::default()
        },
        _ => Standing::default(),
    }
}

// one recording at a time, its end replacing it
pub(super) fn id() -> Id {
    Id::new(Kind::Recording, "recording")
}

// Ongoing like a timer: over Media, a Satellite beside a higher primary, on every island
pub(super) fn running(take: &Take, paused: bool) -> Activity {
    let mut actions = Vec::new();

    if take.pausable {
        actions.push(match paused {
            true => Action {
                key: String::from(RESUME),
                label: String::from("Resume"),
            },
            false => Action {
                key: String::from(PAUSE),
                label: String::from("Pause"),
            },
        });
    }

    actions.push(Action {
        key: String::from(STOP),
        label: String::from("Stop"),
    });

    Activity::new(
        id(),
        Priority::Ongoing,
        Lifetime::Persistent,
        Scope::Global,
        Interrupt::None,
    )
    .expect("a Persistent that does not auto-expand is valid")
    .with_actions(actions)
    .with_detail(Detail::Recording(Clip::Recording {
        path: take.path.clone(),
        output: take.source.as_ref().map(Source::said).unwrap_or_default(),
        audio: take.audio.heard().map(String::from),
        paused,
        pausable: take.pausable,
        elapsed_secs: take.elapsed_secs(),
    }))
}

pub(super) fn spawn_ticker(serial: u64) {
    let _ = thread::Builder::new()
        .name(String::from("recording-clock"))
        .spawn(move || {
            loop {
                thread::sleep(Duration::from_secs(1));
                // Serialize the tick with pause and stop so it cannot overwrite their activity.
                let runtime = RUNTIME.locked();
                match (runtime.machine.phase(), &runtime.take) {
                    (
                        Phase::Running {
                            serial: current,
                            pausing: false,
                            stopping: false,
                            ..
                        },
                        Some(take),
                    ) if current == serial && take.segment_started.is_some() => {
                        post(running(take, false));
                    }
                    _ => break,
                }
            }
        });
}

// the segments being joined, which can take a while: no action, as there is nothing left to do
pub(super) fn saving(take: &Take) -> Activity {
    Activity::new(
        id(),
        Priority::Ongoing,
        Lifetime::Persistent,
        Scope::Global,
        Interrupt::None,
    )
    .expect("a Persistent that does not auto-expand is valid")
    .with_detail(Detail::Recording(Clip::Saving {
        path: take.path.clone(),
    }))
}

// Show the result on the focused output. Preempt only an immediate start failure; a later failure
// must not collapse a Surface the user is typing in.
pub(super) fn ended(clip: Clip, preempt: bool) -> Activity {
    let actions = match clip {
        Clip::Saved { .. } => vec![
            Action {
                key: String::from(COPY),
                label: String::from("Copy path"),
            },
            Action {
                key: String::from(SHOW),
                label: String::from("Open"),
            },
        ],
        _ => Vec::new(),
    };

    let interrupt = match (&clip, preempt) {
        (Clip::Failed { .. }, true) => Interrupt::Preempt,
        _ => Interrupt::None,
    };

    Activity::new(
        id(),
        Priority::Actionable,
        Lifetime::Transient(SHOWN),
        Scope::FocusedOutput,
        interrupt,
    )
    .expect("a Transient that does not auto-expand is valid")
    .with_actions(actions)
    .with_detail(Detail::Recording(clip))
}
