//! Background worker thread and config file watcher for the niri settings page.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SendError, Sender};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::service::Service;

use super::super::{Settings, WINDOW};
use super::catalog::{Control, ITEMS};
use super::{PAGE, POLL};
use crate::niri_config::{self, Editor, Reading};
use crate::sources::niri as ipc;

// ---- the worker ----

pub(super) enum Job {
    Read,
    Save {
        changes: Vec<(&'static str, Option<String>)>,
        rebinds: Vec<(String, String)>,
    },
    ApplyRule {
        id: &'static str,
    },
    RemoveRule {
        id: &'static str,
    },
    Undo {
        // the hash the page's own change left, so a later change by hand is not undone
        after: Option<String>,
    },
}

// what the config gave
#[derive(Default)]
pub(super) struct Read {
    pub(super) values: HashMap<&'static str, Reading>,
    pub(super) rules: Vec<niri_config::RuleInfo>,
    pub(super) not_editable: Option<String>,
    pub(super) unreadable: Option<String>,

    // the included files, every one of them, which are watched along with the config
    pub(super) includes: Vec<PathBuf>,

    // those files as they were before the options were read from them: an include that changes
    // while it is being read keeps its stamp and would never be read again otherwise
    pub(super) include_stamps: Vec<Stamp>,

    // whether niri reads part of the config only when it starts
    pub(super) restart: bool,

    // the options a bare block in the config itself turns on
    pub(super) bare: HashSet<&'static str>,

    // the key bindings the config itself writes, which the page can rename
    pub(super) bindings: Vec<niri_config::Binding>,
}

// a job's result
pub(super) struct Done {
    pub(super) row: Option<&'static str>,
    pub(super) undo: bool,

    // whether the job was a Save of every staged change, which a success clears
    pub(super) save: bool,
    pub(super) outcome: Option<Result<String, String>>,

    // whether the file differs after the job
    pub(super) written: bool,
    pub(super) after: Option<String>,
    pub(super) stamp: Stamp,
    pub(super) read: Read,
}

// the config's modification time and length, to see that it changed
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Stamp(pub(super) Option<(i64, i64, u64)>);

impl Stamp {
    pub(super) fn of(file: &Path) -> Stamp {
        Stamp(
            fs::metadata(file)
                .ok()
                .map(|meta| (meta.mtime(), meta.mtime_nsec(), meta.len())),
        )
    }
}

pub(super) static WORKER: Mutex<Option<Sender<Job>>> = Mutex::new(None);

pub(super) fn post(job: Job) {
    let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
    let mut job = Some(job);

    // a worker that died is started again once
    for _ in 0..2 {
        if worker.is_none() {
            *worker = spawn();
        }
        let (Some(sender), Some(posted)) = (worker.as_ref(), job.take()) else {
            break;
        };

        match sender.send(posted) {
            Ok(()) => return,
            Err(SendError(back)) => {
                job = Some(back);
                *worker = None;
            }
        }
    }
    drop(worker);

    if let Some(job) = job {
        let why = String::from("could not start the thread that edits niri's config");
        let (row, undo, save) = row_of(&job);

        Settings::write().niri.done(Done {
            row,
            undo,
            save,
            outcome: (!matches!(job, Job::Read)).then_some(Err(why.clone())),
            written: false,
            after: None,
            stamp: Stamp(None),
            read: Read {
                unreadable: Some(why),
                ..Read::default()
            },
        });
    }
}

pub(super) fn spawn() -> Option<Sender<Job>> {
    let (sender, receiver) = mpsc::channel();

    thread::Builder::new()
        .name(String::from("kanade-niri-config"))
        .spawn(move || {
            if let Err(payload) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&receiver)))
            {
                crate::supervise::panicked("kanade-niri-config", &*payload);
                *WORKER.lock().unwrap_or_else(PoisonError::into_inner) = None;
                Settings::write().niri.panicked();
            }
        })
        .ok()
        .map(|_| sender)
}

pub(super) fn row_of(job: &Job) -> (Option<&'static str>, bool, bool) {
    match job {
        Job::Save { .. } => (None, false, true),
        Job::ApplyRule { id } | Job::RemoveRule { id } => (Some(id), false, false),
        Job::Undo { .. } => (None, true, false),
        Job::Read => (None, false, false),
    }
}

// the files whose change shows in the page, and their state when the page last read them
pub(super) struct Watch {
    pub(super) files: Vec<PathBuf>,
    pub(super) seen: Vec<Stamp>,

    // the read could not reach the config at all: no stamp can tell that it can now, so every poll
    // reads again until it can
    pub(super) unreadable: bool,

    // whether the window was seen open; a window asked for opens a moment later, so one not yet
    // open is given a few ticks
    pub(super) opened: bool,
    pub(super) ticks: u32,
}

pub(super) const GRACE: u32 = 5;

pub(super) fn stamps(files: &[PathBuf]) -> Vec<Stamp> {
    files.iter().map(|file| Stamp::of(file)).collect()
}

// watch both the config directory and file when unreadable; poll reads too, since a new file may
// appear without a directory stamp change and a missing file has no stamp to compare.
pub(super) fn unwatched() -> Vec<PathBuf> {
    match niri_config::target(None) {
        Ok(file) => file
            .parent()
            .map(|dir| vec![dir.to_owned(), file.clone()])
            .unwrap_or_else(|| vec![file]),
        Err(_) => vec![PathBuf::new()],
    }
}

pub(super) fn run(receiver: &Receiver<Job>) {
    // while the page shows: the files as the last job left them
    let mut watching: Option<Watch> = None;

    loop {
        let job = if watching.is_some() {
            match receiver.recv_timeout(POLL) {
                Ok(job) => job,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    watching = watching.take().and_then(tick);
                    continue;
                }
            }
        } else {
            match receiver.recv() {
                Ok(job) => job,
                Err(_) => return,
            }
        };

        let watch = run_job(job);
        watching = (Settings::read().page == PAGE).then_some(watch);
    }
}

// a second of watching: stops when the page or the window is gone, reads again when a file changed
pub(super) fn tick(mut watch: Watch) -> Option<Watch> {
    if Settings::read().page != PAGE {
        return None;
    }

    if kanade_runtime::window_open(WINDOW) {
        watch.opened = true;
    } else if watch.opened || watch.ticks >= GRACE {
        // the window is gone: changes staged and not saved go with it, and the next window reads
        // the file again
        Settings::write().niri.discard();

        return None;
    } else {
        watch.ticks += 1;
    }

    if !needs_read(&watch) {
        return Some(watch);
    }

    let mut fresh = run_job(Job::Read);
    fresh.opened = watch.opened;
    fresh.ticks = watch.ticks;

    Some(fresh)
}

// whether the files the page watches say it must read the config again. A read that could not reach
// the config at all leaves no stamp to differ, so it reads at every poll until one can: a page
// opened before the config existed must notice it appearing, not wait for the window to be reopened
pub(super) fn needs_read(watch: &Watch) -> bool {
    watch.unreadable || stamps(&watch.files) != watch.seen
}

// runs a job and posts what came of it; the files to watch after it
pub(super) fn run_job(job: Job) -> Watch {
    // before the write, so a reload niri makes of it is seen as new
    let loads = ipc::config_load_state();
    let (done, files, config) = work(job);
    let wrote = done.written;
    let unreadable = done.read.unreadable.is_some();
    // the config as the job left it and the includes as they were before they were read; a
    // count that does not match the files leaves a short list, and the next tick reads again
    let mut seen = vec![config];
    seen.extend(done.read.include_stamps.iter().copied());

    Settings::write().niri.done(done);

    // the monitors' blocks are in the same file: a change to it, here or by hand, shows on the cards
    if Settings::read().page == PAGE {
        super::super::outputs::refresh();
    }

    // niri applies the file itself; the row says Saving... no longer, so the reload is reported after
    if wrote {
        confirm(loads);
    }

    Watch {
        files,
        seen,
        opened: kanade_runtime::window_open(WINDOW),
        ticks: 0,
        unreadable,
    }
}

// how long niri is given to report that it loaded the config
pub(super) const CONFIRM: Duration = Duration::from_secs(2);
pub(super) const TICK: Duration = Duration::from_millis(25);

// waits for niri's own word on the change, when niri has said anything before
pub(super) fn confirm(before: ipc::ConfigLoadState) {
    // no niri listening: nothing will report a load, so nothing is claimed about it
    if before.count == 0 {
        return;
    }

    let deadline = Instant::now() + CONFIRM;
    let mut applied = None;

    while Instant::now() < deadline {
        thread::sleep(TICK);

        let now = ipc::config_load_state();
        if now.count != before.count {
            applied = Some(!now.last_failed);
            break;
        }
    }

    Settings::write().niri.reloaded(applied);
}

// the result, the files it read (the config first) and the config's stamp before it was read
pub(super) fn work(job: Job) -> (Done, Vec<PathBuf>, Stamp) {
    let (row, undo, save) = row_of(&job);
    let setup = niri_config::target(None).and_then(|file| Ok((file, niri_config::state()?)));
    let (file, state) = match setup {
        Ok(setup) => setup,
        Err(why) => {
            return (
                Done {
                    row,
                    undo,
                    save,
                    outcome: (!matches!(job, Job::Read)).then(|| Err(why.clone())),
                    written: false,
                    after: None,
                    stamp: Stamp(None),
                    read: Read {
                        unreadable: Some(why),
                        ..Read::default()
                    },
                },
                unwatched(),
                Stamp(None),
            );
        }
    };
    let editor = Editor {
        file: file.clone(),
        state,
        validate: &niri_config::niri_validate,
        now_ms: niri_config::now_ms,
    };

    let before = Stamp::of(&file);
    let outcome = match &job {
        Job::Read => None,
        Job::Save { changes, rebinds } => {
            let wanted: Vec<(&str, Option<&str>)> = changes
                .iter()
                .map(|(path, value)| (*path, value.as_deref()))
                .collect();
            let mut said = Vec::new();
            let mut failed = None;

            if !wanted.is_empty() {
                match editor.apply(&wanted) {
                    Ok(say) => said.push(say),
                    Err(why) => failed = Some(why),
                }
            }

            if failed.is_none() {
                for (old, new) in rebinds {
                    match editor.rebind(old, new) {
                        Ok(say) => said.push(say),
                        Err(why) => {
                            failed = Some(why);
                            break;
                        }
                    }
                }
            }

            Some(match failed {
                // a failure after an earlier change of the same Save was written says both
                Some(why) if said.is_empty() => Err(why),
                Some(why) => Err(format!("{}; {why}", said.join("; "))),
                None => Ok(said.join("; ")),
            })
        }
        Job::ApplyRule { id } => Some(editor.apply_rule(id)),
        Job::RemoveRule { id } => Some(editor.remove_rule(id)),
        Job::Undo { after } => Some(editor.undo_only(after.as_deref())),
    };
    let after = Stamp::of(&file);
    let read = read_all(&editor);
    let files = std::iter::once(file).chain(read.includes.clone()).collect();

    (
        Done {
            row,
            undo,
            save,
            outcome,
            written: before != after,
            after: if before != after {
                editor.last_change_hash().ok()
            } else {
                None
            },
            stamp: after,
            read,
        },
        files,
        after,
    )
}

/// What the engine reads for every option, and whether it may change the config.
pub(super) fn read_all(editor: &Editor) -> Read {
    let mut read = Read {
        not_editable: editor.editable().err(),
        ..Read::default()
    };

    // every include is watched, not only the ones that set an option now: one that gains one
    // later must be read again. Stamped before the options are read, not after
    match editor.includes() {
        Ok(files) => {
            read.include_stamps = stamps(&files);
            read.includes = files;
        }
        Err(why) => {
            read.values.clear();
            read.unreadable = Some(why);

            return read;
        }
    }

    read.restart = niri_config::AT_RESTART
        .iter()
        .any(|node| editor.sets_in_config(node).unwrap_or(false));

    for item in ITEMS {
        if matches!(item.control, Control::Drawn { bare_on: true, .. }) {
            match editor.sets_in_config(item.path) {
                Ok(true) => {
                    read.bare.insert(item.path);
                }
                Ok(false) => {}
                Err(why) => {
                    read.values.clear();
                    read.unreadable = Some(why);

                    return read;
                }
            }
        }

        for path in item.paths() {
            match editor.read(path) {
                Ok(reading) => {
                    read.values.insert(path, reading);
                }
                // the file itself is the trouble, the same for every path
                Err(why) => {
                    read.values.clear();
                    read.unreadable = Some(why);

                    return read;
                }
            }
        }
    }

    read.rules = editor.rules().unwrap_or_default();
    read.bindings = editor.bindings().unwrap_or_default();

    read
}
