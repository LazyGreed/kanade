use super::*;

pub fn upcoming(today: NaiveDate) -> Arc<[Occurrence]> {
    let upcoming = Calendars::read().upcoming.clone();

    if upcoming.day != Some(today) && !TURNING.swap(true, Ordering::AcqRel) {
        let spawned = thread::Builder::new()
            .name("calendar-day".into())
            .spawn(move || {
                let calendars = Calendars::read().clone();
                let turned = Upcoming::of(&calendars, today);

                // a read since expanded its own day
                let mut service = Calendars::write();
                if service.generation == calendars.generation {
                    service.upcoming = turned;
                }
                drop(service);

                TURNING.store(false, Ordering::Release);
            });

        if let Err(error) = spawned {
            eprintln!("kanade: cannot expand today's events ({error})");
            TURNING.store(false, Ordering::Release);
        }
    }

    upcoming.events
}

// the watch over the places, shared so a config reload re-arms it from its own thread
pub(super) struct Watch {
    pub(super) watches: Watches,
    pub(super) wants: HashMap<WatchDescriptor, Vec<Want>>,
}

// held for a whole read, so the watch and a reload never interleave
pub(super) static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

// resolved places last read, so unrelated config reloads skip re-parsing unchanged `.ics` files
pub(super) static LAST_PLACES: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);

// true once the inotify watch fails; manual config reloads then re-read even if `places` did not
pub(super) static WATCH_FAILED: AtomicBool = AtomicBool::new(false);

// what makes an event under one watch a change to the calendars
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Want {
    // an `.ics` file or a subdirectory appearing, changing or going in a calendar directory
    Calendars,

    // this entry: a file named on its own, or the next directory on the way to a missing place
    Named(OsString),

    // anything to the watched file itself
    Any,
}

pub(super) const WATCHED_DIRECTORY: WatchMask = WatchMask::CREATE
    .union(WatchMask::CLOSE_WRITE)
    .union(WatchMask::MOVED_TO)
    .union(WatchMask::MOVED_FROM)
    .union(WatchMask::DELETE)
    .union(WatchMask::DELETE_SELF)
    .union(WatchMask::MOVE_SELF)
    .union(WatchMask::ONLYDIR);

pub(super) const WATCHED_FILE: WatchMask = WatchMask::CLOSE_WRITE
    .union(WatchMask::DELETE_SELF)
    .union(WatchMask::MOVE_SELF);

/*
 * reads the calendars and follows them, on its own thread; one that cannot watch reads them once,
 * and again only on a config reload
 */
pub fn follow() {
    if let Err(error) = watch() {
        *WATCH.locked() = None;
        WATCH_FAILED.store(true, Ordering::Relaxed);

        let why = format!("calendar changes are not followed, reload by hand: {error}");

        eprintln!("kanade: {why}");
        supervise::stopped("calendar", why);
        reread();
    }
}

pub(super) fn resolved_places() -> Vec<PathBuf> {
    let mut places = places(&config::get().calendars, data_home().as_deref());

    // Google's, once the sync thread vouched for it and a sync made it, either then telling this
    // to read again
    if modules::on("google-calendar") {
        places.extend(google::vouched().filter(|dir| dir.is_dir()));
    }

    // the feeds `calendar.subscriptions` names, mirrored by their thread
    if modules::on("calendar-subscriptions") {
        places.extend(subscriptions::directory().filter(|dir| dir.is_dir()));
    }

    // the events added in the Calendar Surface, whatever `calendar.paths` names
    places.extend(add::directory());

    places
}

/*
 * reads the calendars again from the places the config names and watches those places as they
 * are now; on the watch's thread after a change, or from google/subscriptions updates
 */
pub fn reread() {
    let mut watch = WATCH.locked();
    reread_with(&mut watch, resolved_places());
}

/*
 * config reload hook: skips synchronous `.ics` parsing when a prior read already loaded the exact
 * same resolved `places` list, and reads again when `calendar.paths` or source directories changed
 */
pub fn reread_config() {
    let mut watch = WATCH.locked();
    let places = resolved_places();

    if !WATCH_FAILED.load(Ordering::Relaxed) && LAST_PLACES.locked().as_ref() == Some(&places) {
        return;
    }

    reread_with(&mut watch, places);
}

pub(super) fn reread_with(watch: &mut Option<Watch>, places: Vec<PathBuf>) {
    let found = find(&places);

    if let Some(watch) = watch.as_mut() {
        arm(watch, &found.targets);
    }

    let today = clock::today();
    let events_dir = add::directory();
    let (window, sources) = project_window(
        &found.files,
        today,
        events_dir.as_deref(),
        clock::local_time,
    );

    store(found.files.len(), window, sources, today);
    *LAST_PLACES.locked() = Some(places);
}

pub(super) fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

pub(super) fn sources_unchanged(sources: &[SourceFile]) -> bool {
    sources
        .iter()
        .all(|source| file_stamp(&source.path) == source.stamp)
}

pub(super) fn project_window(
    files: &[PathBuf],
    anchor: NaiveDate,
    events_dir: Option<&Path>,
    local: impl Fn(i64) -> Option<NaiveDateTime>,
) -> (Window, Vec<SourceFile>) {
    let from = anchor - Days::new(HORIZON_BEFORE_DAYS);
    let to = anchor + Days::new(HORIZON_AFTER_DAYS);
    let (start_dt, end_dt) = bounds(from, to);
    let span = (
        instant(start_dt, &local).unwrap_or(i64::MIN),
        instant(end_dt, &local).unwrap_or(i64::MAX),
    );

    let mut all_occurrences = Vec::new();
    let mut all_reminded = Vec::new();
    let mut partial = false;
    let mut sources = Vec::with_capacity(files.len());

    for file in files {
        let stamp = file_stamp(file);
        match read(file) {
            Ok(parsed) => {
                let own = kept_here(file, &parsed, events_dir);
                let mut events = occurrences(&parsed, from, to, &local);
                if !own {
                    for occurrence in &mut events.occurrences {
                        occurrence.added = None;
                    }
                }
                partial |= events.partial;
                all_occurrences.append(&mut events.occurrences);
                all_reminded.extend(reminded(&parsed, span, &local));
                sources.push(SourceFile {
                    path: file.clone(),
                    stamp,
                    own,
                });
            }
            // only where and why: a calendar's contents are the user's own
            Err(why) => eprintln!("kanade: calendar {}: {why}", file.display()),
        }
    }

    sort(&mut all_occurrences);

    (
        Window {
            from,
            to,
            span,
            occurrences: all_occurrences.into(),
            partial,
            reminded: all_reminded.into(),
        },
        sources,
    )
}

pub(super) fn read_occurrences_from_sources(
    sources: &[SourceFile],
    from: NaiveDate,
    to: NaiveDate,
    local: impl Fn(i64) -> Option<NaiveDateTime>,
) -> Events {
    let mut found = Events::default();
    for source in sources {
        let Ok(parsed) = read(&source.path) else {
            continue;
        };
        let mut events = occurrences(&parsed, from, to, &local);
        if !source.own {
            for occurrence in &mut events.occurrences {
                occurrence.added = None;
            }
        }
        found.partial |= events.partial;
        found.occurrences.append(&mut events.occurrences);
    }
    sort(&mut found.occurrences);
    found
}

pub(super) fn read_reminded_from_sources(
    sources: &[SourceFile],
    range: (i64, i64),
    local: impl Fn(i64) -> Option<NaiveDateTime>,
) -> Vec<Reminded> {
    let mut found = Vec::new();
    for source in sources {
        let Ok(parsed) = read(&source.path) else {
            continue;
        };
        found.extend(reminded(&parsed, range, &local));
    }
    found
}

/*
 * whether `file` is one Kanade wrote: in the events directory, named for the UID of the events it
 * holds, which are only that one
 */
pub(super) fn kept_here(file: &Path, calendars: &[ICalendar], events: Option<&Path>) -> bool {
    let Some(stem) = add::named(file, events) else {
        return false;
    };
    let uid = add::uid(stem);
    let mut uids = calendars
        .iter()
        .flat_map(|calendar| &calendar.components)
        .filter_map(|component| text(component, &ICalendarProperty::Uid))
        .peekable();

    uids.peek().is_some() && uids.all(|found| found == uid)
}

// the compact projected calendars read from `files` files, as a new generation
pub(super) fn store(files: usize, window: Window, sources: Vec<SourceFile>, today: NaiveDate) {
    let sources: Arc<[SourceFile]> = sources.into();
    let preview = Calendars {
        window: Some(window.clone()),
        sources: Arc::clone(&sources),
        ..Calendars::default()
    };
    let upcoming = Upcoming::of(&preview, today);
    let mut service = Calendars::write();

    service.upcoming = upcoming;
    service.generation += 1;
    if (service.files == 0) != (files == 0) {
        service.found += 1;
    }
    service.files = files;
    service.window = Some(window);
    service.sources = sources;
}

pub(super) fn watch() -> io::Result<()> {
    let mut inotify = Inotify::init()?;
    let mut buffer = [0; 4096];

    *WATCH.locked() = Some(Watch {
        watches: inotify.watches(),
        wants: HashMap::new(),
    });
    reread();

    loop {
        loop {
            let events = inotify.read_events_blocking(&mut buffer)?;

            if events.into_iter().any(|event| relevant(&event)) {
                break;
            }
        }

        // until a quiet DEBOUNCE, whatever came in it
        let mut quiet = Instant::now() + DEBOUNCE;

        while let Some(wait) = quiet.checked_duration_since(Instant::now()) {
            thread::sleep(wait);

            match inotify.read_events(&mut buffer) {
                Ok(mut events) => {
                    if events.any(|event| relevant(&event)) {
                        quiet = Instant::now() + DEBOUNCE;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
        }

        reread();
    }
}

// the places to read: the config's, else the default directory
pub(super) fn places(configured: &[String], data_home: Option<&Path>) -> Vec<PathBuf> {
    if configured.is_empty() {
        return data_home
            .map(|home| vec![home.join(DIRECTORY)])
            .unwrap_or_default();
    }

    configured.iter().map(PathBuf::from).collect()
}

// $XDG_DATA_HOME, else ~/.local/share, as the XDG spec has it
pub(super) fn data_home() -> Option<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")))
}

// the `.ics` files under the places, and what to watch so a change to any shows
#[derive(Debug, Default, PartialEq)]
pub(super) struct Found {
    pub(super) files: Vec<PathBuf>,
    pub(super) targets: Vec<(PathBuf, WatchMask, Want)>,
}

pub(super) fn find(places: &[PathBuf]) -> Found {
    let mut found = Found::default();
    let mut seen = HashSet::new();

    for place in places {
        match fs::metadata(place) {
            Ok(metadata) if metadata.is_dir() => walk(place, 0, &mut seen, &mut found),
            Ok(_) => {
                if let (Some(dir), Some(name)) = (place.parent(), place.file_name()) {
                    found.targets.push((
                        dir.to_owned(),
                        WATCHED_DIRECTORY,
                        Want::Named(name.to_owned()),
                    ));
                }

                found.targets.push((place.clone(), WATCHED_FILE, Want::Any));

                if !found.files.contains(place) {
                    found.files.push(place.clone());
                }
            }
            Err(_) => {
                if let Some((dir, name)) = nearest(place) {
                    found
                        .targets
                        .push((dir.to_owned(), WATCHED_DIRECTORY, Want::Named(name)));
                }
            }
        }
    }

    found
}

// a directory's `.ics` files and its subdirectories', each directory once however it is reached
pub(super) fn walk(dir: &Path, depth: usize, seen: &mut HashSet<PathBuf>, found: &mut Found) {
    let Ok(real) = dir.canonicalize() else {
        return;
    };
    if !seen.insert(real) {
        return;
    }

    found
        .targets
        .push((dir.to_owned(), WATCHED_DIRECTORY, Want::Calendars));

    let Ok(entries) = dir.read_dir() else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();

    for path in entries {
        // followed through a symlink, as a sync tool may link a calendar in
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };

        if metadata.is_dir() {
            if depth < DEPTH {
                walk(&path, depth + 1, seen, found);
            }
        } else if metadata.is_file() && ics(path.as_os_str()) && !found.files.contains(&path) {
            found.files.push(path);
        }
    }
}

pub(super) fn ics(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ics"))
}

// the nearest parent of a missing place that exists, and the entry in it on the way to the place
pub(super) fn nearest(place: &Path) -> Option<(&Path, OsString)> {
    let mut path = place;

    loop {
        let name = path.file_name()?.to_owned();
        let dir = path.parent()?;
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };

        if dir.is_dir() {
            return Some((dir, name));
        }

        path = dir;
    }
}

// the watches for the places as they are now, the old ones removed
pub(super) fn arm(watch: &mut Watch, targets: &[(PathBuf, WatchMask, Want)]) {
    for (old, _) in watch.wants.drain() {
        // fails for a watch the kernel already ended
        let _ = watch.watches.remove(old);
    }

    for (path, mask, want) in targets {
        match watch.watches.add(path, *mask) {
            Ok(descriptor) => watch
                .wants
                .entry(descriptor)
                .or_default()
                .push(want.clone()),
            Err(error) => eprintln!("kanade: cannot watch {}: {error}", path.display()),
        }
    }
}

/*
 * an event a current watch wants; an overflow, which comes from no watch, may have dropped a
 * change, so everything is read again
 */
pub(super) fn relevant(event: &inotify::Event<&OsStr>) -> bool {
    if event.mask.contains(EventMask::Q_OVERFLOW) {
        return true;
    }

    let watch = WATCH.locked();
    let Some(wants) = watch.as_ref().and_then(|watch| watch.wants.get(&event.wd)) else {
        return false;
    };

    wanted(wants, event.mask, event.name)
}

pub(super) fn wanted(wants: &[Want], mask: EventMask, name: Option<&OsStr>) -> bool {
    let ended = EventMask::DELETE_SELF | EventMask::MOVE_SELF | EventMask::IGNORED;

    mask.intersects(ended)
        || wants.iter().any(|want| match (want, name) {
            (Want::Any, _) => true,
            (Want::Calendars, Some(name)) => mask.contains(EventMask::ISDIR) || ics(name),
            (Want::Named(wanted), Some(name)) => name == wanted,
            (_, None) => false,
        })
}

// the calendars in one file, or why it has none
pub(super) fn read(file: &Path) -> Result<Vec<ICalendar>, String> {
    let size = fs::metadata(file).map_err(|error| error.to_string())?.len();
    if size > LARGEST {
        return Err(format!("over {} MiB, not read", LARGEST / 1024 / 1024));
    }

    let text = fs::read_to_string(file).map_err(|error| error.to_string())?;

    let mut calendars: Vec<ICalendar> = parse(&text)?.into_iter().flat_map(series).collect();
    for calendar in &mut calendars {
        if !counted(calendar) {
            eprintln!(
                "kanade: calendar {}: a rule with over {COUNTED} occurrences runs from its start",
                file.display()
            );
        }
    }

    Ok(calendars)
}

pub(crate) fn parse(text: &str) -> Result<Vec<ICalendar>, String> {
    let mut parser = Parser::new(text);
    let mut calendars = Vec::new();
    let mut problem = None;

    loop {
        match parser.entry() {
            Entry::ICalendar(calendar) => calendars.push(calendar),
            Entry::Eof => break,
            // what the line said stays unsaid, as it is the user's
            Entry::InvalidLine(_) => {
                problem.get_or_insert("a line that is not iCalendar");
            }
            Entry::UnexpectedComponentEnd { .. } | Entry::UnterminatedComponent(_) => {
                problem.get_or_insert("a component left open");
            }
            Entry::TooManyComponents => {
                problem.get_or_insert("too many components");
                break;
            }
            // a vCard, or what a later calcard adds, is no event
            _ => {}
        }
    }

    match (calendars.is_empty(), problem) {
        (false, _) => Ok(calendars),
        (true, Some(problem)) => Err(format!("not read: {problem}")),
        (true, None) => Err(String::from("no VCALENDAR in it")),
    }
}

/*
 * the events of `calendars` on the days from `from` until `to`, sorted by start with all-day ones
 * first; `local` gives the local time of seconds since the epoch, so a test picks the zone
 */
pub(crate) fn occurrences(
    calendars: &[ICalendar],
    from: NaiveDate,
    to: NaiveDate,
    local: impl Fn(i64) -> Option<NaiveDateTime>,
) -> Events {
    let (start, end) = bounds(from, to);
    let (Some(start), Some(end)) = (instant(start, &local), instant(end, &local)) else {
        return Events::default();
    };
    let mut found = Events::default();

    for calendar in calendars {
        found.partial |= !expand(
            &bounded(calendar, (start, end), &local),
            LIMIT,
            (start, end),
            &local,
            &mut |occurrence, _, _| found.occurrences.push(occurrence),
        );
    }

    sort(&mut found.occurrences);
    found
}

/*
 * the occurrences that overlap `range`, in seconds since the epoch, each with its event's UID and
 * the alarms of it that show; a rule that runs to the limit gives the ones it reached
 */
pub(super) fn reminded(
    calendars: &[ICalendar],
    range: (i64, i64),
    local: impl Fn(i64) -> Option<NaiveDateTime>,
) -> Vec<Reminded> {
    let mut found = Vec::new();

    for calendar in calendars {
        expand(
            &bounded(calendar, range, &local),
            LIMIT,
            range,
            &local,
            &mut |occurrence, calendar, event| {
                found.push(Reminded {
                    uid: text(event, &ICalendarProperty::Uid)
                        .unwrap_or_else(|| occurrence.title.clone()),
                    triggers: triggers(calendar, event, &local),
                    link: meeting::link(&[
                        text(event, &ICalendarProperty::Url)
                            .as_deref()
                            .unwrap_or(""),
                        occurrence.location.as_deref().unwrap_or(""),
                        text(event, &ICalendarProperty::Description)
                            .as_deref()
                            .unwrap_or(""),
                    ]),
                    occurrence,
                });
            },
        );
    }

    found
}

// an occurrence and what reminds of it
