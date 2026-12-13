/*
 * Brings forward the browser a web row opened (ADR 0130): `xdg-open` may open a tab in a window
 * that is behind, or start a browser whose window never takes the focus, so the window the address
 * went to is focused once it is there. The browser is the one the desktop names as its default,
 * and its windows are the compositor's own list, so nothing is asked of the browser itself and no
 * title is kept. The wait is bounded and ends early: a lock, another visit of the Launcher, or the
 * user focusing something else leaves the windows as they are.
 */

use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::service::Service;

use crate::appearance::child::{self, Interrupt, Ran};
use crate::island::service::IslandService;
use crate::lock;
use crate::sources::apps::Apps;
use crate::sources::compositor::{self, Compositor};
use crate::sources::{niri, umbriel};

// what names the default browser, as `xdg-open` is what opens it
const SETTINGS: &str = "xdg-settings";

// how long the browser may take to show the window the address went to
const WAIT: Duration = Duration::from_secs(3);

// how often the compositor's list is read meanwhile
const POLL: Duration = Duration::from_millis(50);

// how long a sole browser window waits for the opener to make another one
const GRACE: Duration = Duration::from_millis(250);

// how long the desktop may take to name its browser
const ASK: Duration = Duration::from_secs(1);

// one window as the compositor tracks it, by the id the two backends bridge to
#[derive(Debug, Clone, PartialEq, Eq)]
struct Window {
    id: u64,
    app_id: Option<String>,
}

// the windows and the focus before the address was opened, so one opened since is told apart
pub(super) struct Before {
    windows: Vec<Window>,
    focused: Option<u64>,
}

// what the next look asks for
#[derive(Debug, PartialEq, Eq)]
enum Step {
    // the address may still be on its way
    Wait,

    // the window is there but not in front
    Focus(u64),

    // the browser is in front already
    Done,
}

// the windows and the focus now, taken before the opener runs
pub(super) fn before() -> Before {
    Before {
        windows: windows(),
        focused: focused(),
    }
}

/*
 * follows `address`, opened by the browser, for a bounded while: the browser window it went to is
 * focused, unless it is in front already or something else says the moment passed. Called off the
 * view thread, after the island is told the row opened, so the Launcher is not held open while the
 * browser starts; the island's focus restore is dropped just before the focus it would undo.
 * Never keeps a title, and stops asking the moment it is done.
 */
pub(super) fn follow(visit: u64, address: &str, before: Before) {
    if !followable(address) {
        return;
    }

    let Some(browser) = browser_ids() else {
        return;
    };

    let started = Instant::now();
    let deadline = started + WAIT;

    loop {
        if lock::holds() || IslandService::read().visit() != visit {
            return;
        }

        let now = windows();
        let front = focused();

        if intervened(before.focused, front, &now, &browser) {
            return;
        }

        match decide(
            &before.windows,
            &now,
            front,
            &browser,
            started.elapsed() >= GRACE,
        ) {
            Step::Focus(id) => {
                // revalidated under the write: a newer visit's restore must not be dropped, and
                // the island's restore would give the keyboard back to the window the user left,
                // undoing the focus this is for
                let mut island = IslandService::write();

                if island.visit() != visit || lock::holds() {
                    return;
                }

                island.cancels_restore();
                drop(island);

                if let Err(why) = focus(id) {
                    eprintln!("launcher: focusing the browser: {why}");
                }

                return;
            }
            Step::Done => return,
            Step::Wait => {}
        }

        if Instant::now() >= deadline {
            return;
        }

        thread::sleep(POLL);
    }
}

// whether an address is one the browser opens: a file path opens in a viewer, not the browser
fn followable(address: &str) -> bool {
    matches!(
        address.split_once("://"),
        Some((scheme, rest))
            if !rest.is_empty()
                && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
    )
}

// every window the selected compositor tracks, by bridged id
fn windows() -> Vec<Window> {
    match compositor::active() {
        Compositor::Umbriel => umbriel::Umbriel::read()
            .seen
            .windows
            .iter()
            .map(|window| Window {
                id: window.id,
                app_id: window.app_id.clone(),
            })
            .collect(),
        _ => niri::Niri::read()
            .seen
            .windows
            .iter()
            .map(|window| Window {
                id: window.id,
                app_id: window.app_id.clone(),
            })
            .collect(),
    }
}

// the window the compositor has, or last had, in front: a layer surface's focus does not erase it
fn focused() -> Option<u64> {
    match compositor::active() {
        Compositor::Umbriel => umbriel::Umbriel::read()
            .seen
            .focused_window
            .as_ref()
            .map(|window| window.id),
        _ => niri::Niri::read()
            .seen
            .focused_window
            .as_ref()
            .map(|window| window.id),
    }
}

// focuses `id` through the selected compositor's own action
fn focus(id: u64) -> Result<(), String> {
    match compositor::active() {
        Compositor::Umbriel => {
            let hex = umbriel::window_hex(id).ok_or("the window is gone")?;
            umbriel::focus_window(&hex)
        }
        _ => match niri::focus_window(id) {
            Ok(niri::Acted::Done) => Ok(()),
            Ok(niri::Acted::Unknown(why)) => Err(why),
            Err(error) => Err(error.to_string()),
        },
    }
}

/*
 * whether the user has moved the focus since the address was opened: any window in front that is
 * neither the one they were on nor the browser is theirs, and the browser is left as it is. With
 * no window known to have been in front, any other window is unexplained, so it ends it too
 */
fn intervened(
    baseline: Option<u64>,
    focused: Option<u64>,
    now: &[Window],
    browser: &[String],
) -> bool {
    let Some(id) = focused.filter(|id| !is_browser_id(now, *id, browser)) else {
        return false;
    };

    baseline.is_none_or(|base| id != base)
}

// what to do with the windows now: the one this open made is the target, before an older window of
// the browser; two of either is not guessed between. A sole older window waits for `settled`: the
// opener may still be making another one
fn decide(
    before: &[Window],
    now: &[Window],
    focused: Option<u64>,
    browser: &[String],
    settled: bool,
) -> Step {
    let opened: Vec<u64> = now
        .iter()
        .filter(|window| is_browser(window, browser))
        .map(|window| window.id)
        .collect();

    let new: Vec<u64> = opened
        .iter()
        .copied()
        .filter(|id| !before.iter().any(|window| window.id == *id))
        .collect();

    // a browser already in front may still get the window the opener is making: nothing is
    // settled before the grace, even with an old window focused
    if !settled && new.is_empty() {
        return Step::Wait;
    }

    let target = match (new.as_slice(), opened.as_slice()) {
        ([one], _) => Some(*one),
        ([], [one]) => Some(*one),
        _ => None,
    };

    match target {
        Some(id) if focused == Some(id) => Step::Done,
        Some(id) => Step::Focus(id),
        None if focused.is_some_and(|id| opened.contains(&id)) => Step::Done,
        None => Step::Wait,
    }
}

fn is_browser(window: &Window, browser: &[String]) -> bool {
    window
        .app_id
        .as_deref()
        .is_some_and(|app| browser.iter().any(|id| id.eq_ignore_ascii_case(app)))
}

fn is_browser_id(now: &[Window], id: u64, browser: &[String]) -> bool {
    now.iter()
        .any(|window| window.id == id && is_browser(window, browser))
}

/*
 * the ids a browser's windows may have as their `app_id`, from the entry the desktop names as the
 * default: the file id, its stem, `StartupWMClass` and the stem's last part, as the Dock matches
 * a window to its entry (ADR 0014). The apps the Launcher already lists give the class; without
 * it, the ids of the file alone still name a browser like LibreWolf
 */
fn browser_ids() -> Option<Vec<String>> {
    let id = default_browser()?;
    let apps = Apps::read();
    let class = apps
        .list()
        .iter()
        .find(|app| app.id == id)
        .and_then(|app| app.wm_class.as_deref());

    Some(ids(&id, class))
}

// the ids one entry's windows may be, none dropped for case: matching ignores it
fn ids(id: &str, wm_class: Option<&str>) -> Vec<String> {
    let stem = id.strip_suffix(".desktop").unwrap_or(id);

    let mut ids = vec![id.to_owned(), stem.to_owned()];
    ids.extend(wm_class.map(str::to_owned));

    if let Some(last) = stem.rsplit('.').next() {
        ids.push(last.to_owned());
    }

    ids.retain(|id| !id.is_empty());
    ids.sort();
    ids.dedup();

    ids
}

// the desktop file id the default browser is, asked of the desktop's own settings; none when the
// helper is missing, slow or answers something that is no id
fn default_browser() -> Option<String> {
    let mut command = Command::new(SETTINGS);
    command.arg("get").arg("default-web-browser");

    match child::run(command, SETTINGS, ASK, || None::<Interrupt<()>>) {
        Ran::Done(Ok(output)) => desktop_id(&output),
        Ran::Done(Err(_)) | Ran::Superseded(()) => None,
    }
}

// one desktop file id, like `librewolf.desktop`; a line with spaces or none is no answer
fn desktop_id(output: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(output);
    let id = text.trim();

    (id.ends_with(".desktop")
        && !id
            .chars()
            .any(|character| character.is_whitespace() || character.is_control()))
    .then(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, app: &str) -> Window {
        Window {
            id,
            app_id: Some(String::from(app)),
        }
    }

    fn browser() -> Vec<String> {
        ids("librewolf.desktop", Some("librewolf"))
    }

    // the entry names several ids, and any of them, in any case, is the browser's window
    #[test]
    fn a_browser_window_is_known_by_any_id_of_its_entry() {
        let browser = browser();

        for app in ["librewolf", "LibreWolf", "librewolf.desktop"] {
            assert!(is_browser(&window(1, app), &browser), "{app}");
        }

        assert!(!is_browser(&window(1, "foot"), &browser));
        assert!(!is_browser(
            &Window {
                id: 1,
                app_id: None
            },
            &browser
        ));
    }

    // the file id alone names the browser when the app list has no `StartupWMClass`
    #[test]
    fn a_browser_without_a_class_still_matches_its_file_id() {
        let browser = ids("librewolf.desktop", None);

        assert!(is_browser(&window(1, "librewolf"), &browser));
        assert!(is_browser(&window(1, "LibreWolf"), &browser));
    }

    // the setting is one desktop file id, and anything else says nothing
    #[test]
    fn the_default_browser_is_one_desktop_id() {
        assert_eq!(
            desktop_id(b"librewolf.desktop\n"),
            Some(String::from("librewolf.desktop"))
        );
        assert_eq!(desktop_id(b""), None);
        assert_eq!(desktop_id(b"firefox\n"), None);
        assert_eq!(desktop_id(b"two words.desktop\n"), None);
    }

    // a window of the browser already open is brought forward, once the opener had its grace to
    // make another one
    #[test]
    fn an_open_browser_window_is_brought_forward() {
        let before = [window(1, "foot"), window(2, "librewolf")];
        let now = before.clone();

        assert_eq!(
            decide(&before, &now, Some(1), &browser(), false),
            Step::Wait
        );
        assert_eq!(
            decide(&before, &now, Some(1), &browser(), true),
            Step::Focus(2)
        );
    }

    // the window this address opened is the target, even with another browser window open
    #[test]
    fn the_window_the_address_opened_is_brought_forward() {
        let before = [window(1, "foot"), window(2, "librewolf")];
        let now = [
            window(1, "foot"),
            window(2, "librewolf"),
            window(3, "librewolf"),
        ];

        assert_eq!(
            decide(&before, &now, Some(1), &browser(), true),
            Step::Focus(3)
        );
    }

    // a browser already in front is left alone, once the grace passed: before it, a new window may
    // still come, and one that does is brought forward even though an old one was focused
    #[test]
    fn a_browser_in_front_is_done() {
        let now = [window(1, "foot"), window(2, "librewolf")];

        assert_eq!(decide(&now, &now, Some(2), &browser(), false), Step::Wait);
        assert_eq!(decide(&now, &now, Some(2), &browser(), true), Step::Done);

        let late = [
            window(1, "foot"),
            window(2, "librewolf"),
            window(3, "librewolf"),
        ];
        assert_eq!(
            decide(&now, &late, Some(2), &browser(), false),
            Step::Focus(3)
        );
    }

    // two windows of the browser, neither in front and neither new: nothing says which the address
    // went to, so neither is guessed
    #[test]
    fn two_browser_windows_are_not_guessed_between() {
        let now = [
            window(1, "librewolf"),
            window(2, "librewolf"),
            window(3, "foot"),
        ];

        assert_eq!(decide(&now, &now, Some(3), &browser(), true), Step::Wait);

        // the browser saying which by focusing one settles it
        let focused = [window(1, "librewolf"), window(2, "librewolf")];
        assert_eq!(
            decide(&now, &focused, Some(2), &browser(), true),
            Step::Done
        );
    }

    // a window that is not the browser is never focused
    #[test]
    fn an_unrelated_window_is_never_focused() {
        let now = [window(1, "foot"), window(2, "mpv")];

        assert_eq!(decide(&now, &now, Some(1), &browser(), true), Step::Wait);
    }

    // focus moved to another window while the browser was opening is the user's, and ends it
    #[test]
    fn focus_moved_elsewhere_ends_it() {
        let now = [window(1, "librewolf"), window(2, "foot")];

        assert!(intervened(Some(3), Some(2), &now, &browser()));
        assert!(!intervened(Some(2), Some(2), &now, &browser()));
        assert!(!intervened(Some(3), Some(1), &now, &browser()));

        // with no window known to have been in front, another one in front is unexplained
        assert!(intervened(None, Some(2), &now, &browser()));
        assert!(!intervened(None, Some(1), &now, &browser()));
        assert!(!intervened(None, None, &now, &browser()));
    }

    // only an address the browser opens is followed: a file path is not
    #[test]
    fn only_web_addresses_are_followed() {
        assert!(followable("https://example.com"));
        assert!(followable("http://example.com/a"));
        assert!(!followable("file:///etc/passwd"));
        assert!(!followable("/home/user/notes.md"));
        assert!(!followable("https://"));
    }
}
