use super::*;

pub fn heard(heard: Heard) {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }

    let mut runtime = RUNTIME.locked();

    if !matches!(runtime.machine.phase(), Phase::Paused { .. }) {
        return;
    }

    let Some(Source::Window { id, .. }) =
        runtime.take.as_ref().and_then(|take| take.source.clone())
    else {
        return;
    };

    let gone = match &heard {
        Heard::Closed(closed) => closed.0 == id,
        // the stream began again: every window niri has, which this one is not among
        Heard::All(windows) => !windows.iter().any(|window| window.id.0 == id),
        _ => false,
    };

    if gone {
        if let Some(take) = runtime.take.as_mut() {
            take.cut = Cut::WindowClosed;
        }

        drop(runtime.feed(Event::Stop));
    }
}

// what `kanade doctor` says of the encoder a recording would use
pub struct Report {
    // the encoder and its node, none when nothing encodes
    pub encoder: Option<String>,

    // whether it is a GPU's; false for software
    pub gpu: bool,

    // the quantizer the quality is for it, none with no encoder
    pub quantizer: Option<u32>,

    // each way tried or skipped, and what it said
    pub notes: Vec<String>,

    // packages for a GPU encoder that is not in use
    pub hints: Vec<String>,

    // what a trial of the window's GStreamer chain with it said: Err when it fails, none when
    // there is no encoder or `gst-launch-1.0` to ask
    pub window: Option<Result<String, String>>,
}

// tries the encoders as a recording would, one frame each; takes a second or two
pub fn report(recording: &config::Recording) -> Report {
    let nodes = probe::nodes();
    let choice = probe::choice(recording, false, true);
    let kind = choice.encoder.as_ref().map(|encoder| encoder.kind);
    let window = choice.encoder.clone().and_then(|encoder| {
        probe::window_line(
            &encode::Encoding {
                encoder,
                quality: recording.quality,
                threads: probe::threads(),
                download: encode::Download::Gl,
            },
            recording.device.as_deref(),
        )
    });

    Report {
        window,
        encoder: choice.encoder.as_ref().map(ToString::to_string),
        gpu: kind.is_some_and(|kind| kind != encode::Kind::Software),
        quantizer: kind.map(|kind| encode::quantizer(recording.quality, kind)),
        hints: encode::hints(&nodes, &choice),
        notes: choice.notes,
    }
}

// stops the window casts an earlier Kanade left, at start
pub fn reclaim() {
    window::reclaim();
    mix::reclaim();

    // a crash after a resume leaves the segments in a hidden folder, which nothing else joins
    let spawned = thread::Builder::new()
        .name(String::from("capture-sweep"))
        .spawn(sweep);

    if let Err(error) = spawned {
        eprintln!("capture: cannot look for recordings an earlier run left: {error}");
    }
}

/*
 * joins the segments an earlier run left in a parts folder, as the end of that recording would
 * have: a crash after a resume leaves the first segment in the file and the rest beside it, and
 * nothing else would ever put them together
 */
pub(super) fn sweep() {
    let Some(dir) = capture::home(FOLDER) else {
        return;
    };

    for (path, parts, segments) in parts_left(&dir) {
        if segments == 0 {
            continue;
        }

        // a folder that holds only the first segment is that recording's file, put back
        if segments == 1 && !path.exists() {
            let first = parts.join(plan::segment(1));

            if move_new(&first, &path).is_ok() {
                drop(fs::remove_file(parts.join(plan::LIST)));
                drop(fs::remove_file(parts.join(plan::JOINED)));
                drop(fs::remove_dir(&parts));
                eprintln!(
                    "capture: put back the recording {} an earlier run left",
                    path.display()
                );
            }

            continue;
        }

        match saved(&parts, &path, segments) {
            Ok(()) => eprintln!(
                "capture: joined the {segments} segments of {} an earlier run left",
                path.display()
            ),
            Err(why) => eprintln!(
                "capture: cannot join what an earlier run left in {}: {why}",
                parts.display()
            ),
        }
    }
}

/*
 * the parts folders in `dir` that hold footage, with the recording file beside each and the number
 * of its last segment: `.<stem>.parts` beside `<stem>.mp4`, as `parts` names them
 */
pub(super) fn parts_left(dir: &Path) -> Vec<(PathBuf, PathBuf, u32)> {
    let Ok(listing) = fs::read_dir(dir) else {
        return Vec::new();
    };

    listing
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name();
            let stem = name
                .to_str()?
                .strip_prefix('.')?
                .strip_suffix(".parts")?
                .to_owned();
            let parts = entry.path();
            let path = dir.join(format!("{stem}.mp4"));
            let segments = last_segment(&parts)?;

            Some((path, parts, segments))
        })
        .collect()
}

// the highest numbered segment in `parts`, none when it holds no footage at all
pub(super) fn last_segment(parts: &Path) -> Option<u32> {
    if !holds_footage(parts) {
        return None;
    }

    let entries = fs::read_dir(parts).ok()?;
    let mut last = 0;

    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(number) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".mp4"))
            .filter(|stem| stem.len() >= 3 && stem.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|stem| stem.parse::<u32>().ok())
        else {
            continue;
        };

        last = last.max(number);
    }

    Some(last)
}

// whether `session` is a window cast this Kanade made, which the privacy dots do not show as another's
pub(crate) fn cast_is_ours(session: u64) -> bool {
    window::ours(session)
}

// pre-warms encoder probing and window pipelines once in a background thread so starting a recording does not wait
pub fn prewarm() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new()
            .name(String::from("kanade-record-prewarm"))
            .spawn(|| {
                let recording = config::get().recording.clone();
                if let Ok(encoding) = probe::encoding(&recording, false) {
                    let _ = probe::window(encoding, &recording, false);
                } else {
                    let _ = probe::choice(&recording, false, false);
                }
            });
    });
}

/*
 * the shell ends: what is held is let go here, as nothing else would stop the cast a window recording
 * has and the next start's reclaim would be the only one to
 */
pub fn shutdown() {
    let held = RUNTIME.locked().child.take();

    if let Some(held) = held {
        abandon(held);
    }
}

// saves the first `segments` segments as the recording's file
pub(super) fn join(segments: u32) {
    let (parts, path, markers) = {
        let mut runtime = RUNTIME.locked();

        match &mut runtime.take {
            Some(take) => (
                take.parts.clone(),
                take.path.clone(),
                std::mem::take(&mut take.markers),
            ),
            None => return,
        }
    };

    let path = Path::new(&path);
    let result = saved(&parts, path, segments);
    if result.is_ok()
        && let Err(error) = markers::export(path, segments, &markers)
    {
        eprintln!("capture: video saved but could not save markers: {error}");
    }
    feed(Event::Joined(result));
}

/*
 * segments are joined by stream copy. Moves never overwrite; delete Kanade's segments only after
 * the joined file is in place, and restore the first segment on failure.
 */
pub(super) fn saved(parts: &Path, path: &Path, segments: u32) -> Result<(), String> {
    if segments == 1 {
        if !fs::metadata(path).is_ok_and(|file| file.is_file()) {
            return Err(format!("the recording's file {} is gone", path.display()));
        }

        // the header alone is no recording; a file this cannot judge still is
        if media(path) == Media::Unframed {
            return Err(format!(
                "the recording's file {} holds no frame",
                path.display()
            ));
        }

        // nothing is in the folder, but for a segment that was begun and had no frame
        drop(fs::remove_dir(parts));

        return Ok(());
    }

    let first = parts.join(plan::segment(1));

    fs::create_dir_all(parts)
        .map_err(|error| format!("cannot keep the segments in {}: {error}", parts.display()))?;

    /*
     * the file holds the first segment unless it is already in the folder, as an interrupted join
     * leaves it; a recording an earlier run left has both halves where they are
     */
    if path.exists() && !first.exists() {
        move_new(path, &first).map_err(|error| {
            format!("cannot gather the segments in {}: {error}", parts.display())
        })?;
    } else if !first.exists() {
        return Err(format!(
            "neither {} nor {} is there",
            path.display(),
            first.display()
        ));
    }

    join_segments(parts, path, segments).inspect_err(|_| {
        // the first segment is the recording as far as it goes, so it is where it was
        if !path.exists() {
            drop(move_new(&first, path));
        }
    })?;

    for name in (1..=segments)
        .map(plan::segment)
        .chain([String::from(plan::LIST), String::from(plan::JOINED)])
    {
        drop(fs::remove_file(parts.join(name)));
    }

    // only if nothing else is in it
    drop(fs::remove_dir(parts));

    Ok(())
}

// joins the first `segments` segments in the parts folder, then moves the result to `path`
pub(super) fn join_segments(parts: &Path, path: &Path, segments: u32) -> Result<(), String> {
    let names: Vec<String> = (1..=segments).map(plan::segment).collect();
    let list = parts.join(plan::LIST);
    let joined = parts.join(plan::JOINED);

    fs::write(&list, plan::list(&names))
        .map_err(|error| format!("cannot write {}: {error}", list.display()))?;

    let (Some(list_path), Some(joined_path)) = (list.to_str(), joined.to_str()) else {
        return Err(format!("{} is not UTF-8", parts.display()));
    };

    wake::act_within(JOINER, &plan::joiner(list_path, joined_path), JOINING).map_err(|failed| {
        match failed {
            Failed::Overran(limit) => {
                format!(
                    "{JOINER} did not join the segments within {}s",
                    limit.as_secs()
                )
            }
            Failed::Said(why) => format!("{JOINER} could not join the segments: {why}"),
        }
    })?;

    move_new(&joined, path).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => {
            String::from("a file appeared at the recording's name and is left as it is")
        }
        _ => format!("cannot save the recording to {}: {error}", path.display()),
    })
}

/*
 * moves `from` to `to`, which must not exist: the kernel refuses a name taken (RENAME_NOREPLACE),
 * checked in its stead where the filesystem has no such rename
 */
pub(super) fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) if to.symlink_metadata().is_err() => {
            fs::rename(from, to)
        }
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {
            Err(io::ErrorKind::AlreadyExists.into())
        }
        Err(error) => Err(error.into()),
    }
}

/*
 * the path being recorded to, none while none records. Read from the Activity the island holds, not
 * the recorder, so a view under the island's lock never waits on a recorder that waits on it
 */
