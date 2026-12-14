use super::*;

pub fn sync(config: &Config) {
    request(snapshot(&config.appearance));
}

fn snapshot(a: &Appearance) -> Request {
    if a.sync {
        Request::Set(Box::new(a.clone()))
    } else {
        Request::Disable
    }
}

pub(in crate::appearance) fn colors(scheme: Generation) {
    request(Request::Colors(Box::new(scheme)));
}

pub(super) fn request(request: Request) {
    let worker = WORKER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel();
        match Builder::new()
            .name(String::from("kanade-appearance"))
            .spawn(move || follow(receiver))
        {
            Ok(_) => Some(sender),
            Err(error) => {
                eprintln!("kanade: could not start appearance sync worker: {error}");
                None
            }
        }
    });

    if let Some(sender) = worker
        && let Err(error) = sender.send(request)
    {
        eprintln!("kanade: could not queue appearance sync: {error}");
    }
}

pub(super) fn follow(receiver: Receiver<Request>) {
    let mut wanted = None;
    let mut scheme = None;
    let mut pending = None;
    let mut rerun = false;
    let mut retry_zen_restore = false;
    let mut portal = portal::Restart::default();
    let mut look = None;
    let mut gnome_pending = false;

    loop {
        let wait = [
            retry_zen_restore.then_some(HELPER_RETRY),
            portal.wait(Instant::now()),
            gnome_pending.then_some(HELPER_RETRY),
        ]
        .into_iter()
        .flatten()
        .min();
        let next = match pending.take() {
            Some(request) => Some(request),
            None => match wait {
                Some(wait) => match receiver.recv_timeout(wait) {
                    Ok(request) => Some(request),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                },
                None => match receiver.recv() {
                    Ok(request) => Some(request),
                    Err(_) => return,
                },
            },
        };
        let Some(request) = next else {
            let now = Instant::now();
            if portal.take_due(now) {
                portal::restart_gtk();
                if gnome_pending {
                    if portal::has_active_casts() {
                        // deferral holds
                    } else {
                        portal::restart_gnome();
                        gnome_pending = false;
                    }
                }
            }
            if retry_zen_restore {
                retry_zen_restore = try_restore_zen_preferences();
            }
            if gnome_pending && !portal::has_active_casts() {
                portal::restart_gnome();
                gnome_pending = false;
                portal.record_restart(now);
            }
            continue;
        };

        let mut run = std::mem::take(&mut rerun) | fold(request, &mut wanted, &mut scheme);
        while let Ok(newer) = receiver.try_recv() {
            run |= fold(newer, &mut wanted, &mut scheme);
        }

        if !run || !matches!(wanted, Some(Request::Set(_) | Request::Disable)) {
            continue;
        }
        let before = look.take().unwrap_or_else(portal::look);
        let result = match wanted {
            Some(Request::Set(ref a)) => apply(a, scheme.as_deref(), &receiver),
            _ => disable(&receiver),
        };

        // the GTK portal backends read settings.ini and gtk.css once: restart them when the GTK
        // files of either dir changed
        let after = portal::look();
        let now = Instant::now();
        let gtk3_changed = after[0] != before[0];
        let gtk4_changed = after[1] != before[1];
        if gtk3_changed || gtk4_changed {
            portal.changed(now);
        }
        look = Some(after);
        if portal.take_due(now) {
            portal::restart_gtk();
            if gtk4_changed || gnome_pending {
                if portal::has_active_casts() {
                    gnome_pending = true;
                } else {
                    portal::restart_gnome();
                    gnome_pending = false;
                }
            }
        } else if gtk4_changed {
            gnome_pending = true;
        }

        match result {
            Helper::Done(Ok(())) => retry_zen_restore = zen_restore_retry_state(),
            Helper::Done(Err(error)) => {
                eprintln!("kanade: appearance sync failed: {error}");
                retry_zen_restore = zen_restore_retry_state();
            }
            Helper::Superseded(newer) => {
                pending = Some(newer);
                rerun = true;
            }
        }
    }
}

#[test]
fn interruption_preserves_disable_and_latest_snapshot_across_color_updates() {
    let (sender, receiver) = mpsc::channel();
    let mut a = Appearance::default();
    a.sync = true;
    let mut wanted = Some(snapshot(&a));
    let mut latest = None;
    let colors = |path: &str| Request::Colors(Box::new(Generation::fallback(path.into())));

    sender.send(Request::Disable).unwrap();
    sender.send(colors("fallback")).unwrap();
    let first = take_pending(&receiver).unwrap();
    assert_eq!(first, Request::Disable);
    assert!(fold(first, &mut wanted, &mut latest));
    assert!(!fold(
        receiver.try_recv().unwrap(),
        &mut wanted,
        &mut latest
    ));
    assert_eq!(wanted, Some(Request::Disable));
    assert_eq!(
        latest.as_ref().unwrap().scheme.wallpaper,
        Path::new("fallback")
    );

    sender.send(snapshot(&a)).unwrap();
    sender.send(colors("old")).unwrap();
    a.finish = crate::look::Finish::Paper;
    sender.send(snapshot(&a)).unwrap();
    sender.send(colors("new")).unwrap();
    let first = take_pending(&receiver).unwrap();
    for request in std::iter::once(first).chain(receiver.try_iter()) {
        fold(request, &mut wanted, &mut latest);
    }
    assert_eq!(wanted, Some(snapshot(&a)));
    assert_eq!(latest.unwrap().scheme.wallpaper, Path::new("new"));
}

#[test]
fn appearance_snapshot_coalesces_independently_of_wallpaper_and_disable() {
    use crate::look::{Corners, Finish, Profile};
    let mut a = Appearance::default();
    let (mut wanted, mut latest) = (None, None);
    let colors = |path: &str| Request::Colors(Box::new(Generation::fallback(path.into())));
    assert!(!fold(colors("old"), &mut wanted, &mut latest));
    assert!(fold(snapshot(&a), &mut wanted, &mut latest));
    assert_eq!(wanted, Some(Request::Disable));
    assert!(!fold(colors("new"), &mut wanted, &mut latest));
    a.sync = true;
    assert!(fold(snapshot(&a), &mut wanted, &mut latest));
    a.profile = Profile::Notebook;
    a.finish = Finish::Paper;
    a.shape = Corners::Square;
    assert!(fold(snapshot(&a), &mut wanted, &mut latest));
    let copied = a.clone();
    a.finish = Finish::Mono;
    assert_eq!(latest.unwrap().scheme.wallpaper, PathBuf::from("new"));
    let mut latest = None;
    assert!(fold(colors("last"), &mut wanted, &mut latest));
    assert_eq!(wanted, Some(snapshot(&copied)));
    assert_ne!(wanted, Some(snapshot(&a)));
}

// keeps the latest sync request and scheme; whether the targets need applying again
pub(super) fn fold(
    request: Request,
    wanted: &mut Option<Request>,
    scheme: &mut Option<Box<Generation>>,
) -> bool {
    match request {
        Request::Colors(colors) => {
            *scheme = Some(colors);
            matches!(wanted, Some(Request::Set(_)))
        }
        request => {
            *wanted = Some(request);
            true
        }
    }
}

pub(super) fn try_restore_zen_preferences() -> bool {
    try_restore_zen_preferences_with(load_state)
}

pub(super) fn try_restore_zen_preferences_with(
    load: impl FnOnce() -> Result<SyncState, StateLoadError>,
) -> bool {
    match load() {
        Ok(mut state) if state.zen_restore_pending || !state.zen_retired.is_empty() => {
            let result = restore_zen_preferences(&mut state);
            if let Err(error) = &result {
                eprintln!("kanade: could not restore Zen Browser preferences: {error}");
            }
            should_retry_zen_restore(
                &result,
                state.zen_restore_pending || !state.zen_retired.is_empty(),
            )
        }
        Ok(_) => false,
        Err(error) => {
            eprintln!(
                "kanade: could not read appearance sync state: {}",
                error.message
            );
            error.is_retryable()
        }
    }
}

pub(super) fn should_retry_zen_restore(result: &io::Result<()>, pending: bool) -> bool {
    result.is_err() || pending
}

pub(super) fn zen_restore_retry_state() -> bool {
    zen_restore_retry_state_with(load_state)
}

pub(super) fn zen_restore_retry_state_with(
    load: impl FnOnce() -> Result<SyncState, StateLoadError>,
) -> bool {
    match load() {
        Ok(state) => state.zen_restore_pending || !state.zen_retired.is_empty(),
        Err(error) => error.is_retryable(),
    }
}
