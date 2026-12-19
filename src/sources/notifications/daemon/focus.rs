//! Compositor window-focus fallback when clicking a notification for an already-open app.
//!
//! Native Wayland apps that listen to `ActivationToken` raise themselves through
//! `xdg-activation-v1` immediately. Apps that ignore `ActivationToken` (such as XWayland apps
//! or senders without a default action) still get focused via the active compositor if none of
//! their windows gained focus.

#[cfg(not(test))]
use std::thread;
#[cfg(not(test))]
use std::time::Duration;

#[cfg(not(test))]
use kanade_runtime::service::Service;

use super::Notification;
#[cfg(not(test))]
use crate::sources::compositor;
use crate::sources::niri::StripWindow;
use crate::sources::windows::{self, App, Running};

// Give native `xdg-activation-v1` handlers first crack to raise the exact tab/window they want.
#[cfg(not(test))]
const ACTIVATION_GRACE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct FocusTarget {
    pub(super) app_name: String,
    pub(super) desktop_entry: String,
    pub(super) icon: String,
}

impl FocusTarget {
    pub(super) fn from_notification(notification: &Notification) -> Self {
        Self {
            app_name: notification.app_name.clone(),
            desktop_entry: notification.desktop_entry.clone(),
            icon: notification.icon.clone(),
        }
    }

    fn is_actionable(&self) -> bool {
        let has_hint = !self.desktop_entry.trim().is_empty()
            || !self.app_name.trim().is_empty()
            || is_icon_name(&self.icon);
        has_hint && !self.app_name.trim().eq_ignore_ascii_case("kanade")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FocusMatch {
    AlreadyFocused,
    Window(u64),
    None,
}

#[cfg(not(test))]
pub(super) fn focus_now(target: FocusTarget) {
    if !target.is_actionable() {
        return;
    }
    let _ = thread::Builder::new()
        .name(String::from("notify-focus"))
        .spawn(move || focus_if_unfocused(&target));
}

#[cfg(not(test))]
pub(super) fn focus_after_action(target: FocusTarget) {
    if !target.is_actionable() {
        return;
    }
    let _ = thread::Builder::new()
        .name(String::from("notify-focus"))
        .spawn(move || {
            thread::sleep(ACTIVATION_GRACE);
            focus_if_unfocused(&target);
        });
}

#[cfg(test)]
pub(super) fn focus_now(_target: FocusTarget) {}

#[cfg(test)]
pub(super) fn focus_after_action(_target: FocusTarget) {}

#[cfg(not(test))]
fn focus_if_unfocused(target: &FocusTarget) {
    let windows = compositor::windows();
    let running = windows::Windows::read().running().to_vec();
    if let FocusMatch::Window(id) = match_window(&windows, &running, target)
        && let Err(error) = compositor::focus_window(id)
    {
        eprintln!("kanade: notification focus window {id}: {error}");
    }
}

pub(super) fn match_window(
    windows: &[StripWindow],
    running: &[Running],
    target: &FocusTarget,
) -> FocusMatch {
    if !target.is_actionable() {
        return FocusMatch::None;
    }

    let desktop = normalize(&target.desktop_entry);
    let app = normalize(&target.app_name);
    let icon = if is_icon_name(&target.icon) {
        normalize(&target.icon)
    } else {
        String::new()
    };

    // Tier 1: exact desktop-entry match against compositor app_id or matched DesktopEntry.id.
    if !desktop.is_empty()
        && let Some(found) = pick_matching(windows, running, |w, entry| {
            matches_exact(w.app_id.as_deref(), &desktop)
                || entry.is_some_and(|e| matches_exact(Some(&e.id), &desktop))
        })
    {
        return found;
    }

    // Tier 2: exact app_name match against app_id, DesktopEntry.name, or DesktopEntry.id.
    if !app.is_empty()
        && let Some(found) = pick_matching(windows, running, |w, entry| {
            matches_exact(w.app_id.as_deref(), &app)
                || entry.is_some_and(|e| {
                    matches_exact(Some(&e.name), &app) || matches_exact(Some(&e.id), &app)
                })
        })
    {
        return found;
    }

    // Tier 3: reverse-DNS tail segment or slug match (e.g. `org.telegram.desktop` <-> `telegram`,
    // `Google Chrome` <-> `google-chrome`).
    let desktop_tail = tail_segment(&desktop);
    let app_tail = tail_segment(&app);
    let desktop_slug = slug(&desktop);
    let app_slug = slug(&app);
    if (!desktop_tail.is_empty() || !app_tail.is_empty())
        && let Some(found) = pick_matching(windows, running, |w, entry| {
            let wid_norm = w.app_id.as_deref().map(normalize).unwrap_or_default();
            let entry_norm = entry.map(|e| normalize(&e.id)).unwrap_or_default();
            let wid_tail = tail_segment(&wid_norm);
            let entry_tail = tail_segment(&entry_norm);
            let wid_slug = slug(&wid_norm);
            let entry_slug = slug(&entry_norm);
            (!desktop_tail.is_empty() && (wid_tail == desktop_tail || entry_tail == desktop_tail))
                || (!app_tail.is_empty() && (wid_tail == app_tail || entry_tail == app_tail))
                || (!desktop_slug.is_empty()
                    && (wid_slug == desktop_slug || entry_slug == desktop_slug))
                || (!app_slug.is_empty() && (wid_slug == app_slug || entry_slug == app_slug))
        })
    {
        return found;
    }

    // Tier 4: theme icon name match against DesktopEntry.icon or app_id.
    if !icon.is_empty()
        && let Some(found) = pick_matching(windows, running, |w, entry| {
            matches_exact(w.app_id.as_deref(), &icon)
                || entry.is_some_and(|e| matches_exact(e.icon.as_deref(), &icon))
        })
    {
        return found;
    }

    FocusMatch::None
}

fn pick_matching(
    windows: &[StripWindow],
    running: &[Running],
    predicate: impl Fn(&StripWindow, Option<&windows::DesktopEntry>) -> bool,
) -> Option<FocusMatch> {
    let mut urgent_id = None;
    let mut first_id = None;

    for window in windows {
        let entry = desktop_for(running, window.id);
        if !predicate(window, entry) {
            continue;
        }
        if window.is_focused {
            return Some(FocusMatch::AlreadyFocused);
        }
        if window.is_urgent && urgent_id.is_none() {
            urgent_id = Some(window.id);
        }
        if first_id.is_none() {
            first_id = Some(window.id);
        }
    }

    urgent_id.or(first_id).map(FocusMatch::Window)
}

fn desktop_for(running: &[Running], window_id: u64) -> Option<&windows::DesktopEntry> {
    running.iter().find_map(|group| {
        let App::Desktop(entry) = &group.app else {
            return None;
        };
        group
            .windows
            .iter()
            .any(|w| w.id.0 == window_id)
            .then_some(entry)
    })
}

fn is_icon_name(icon: &str) -> bool {
    let trimmed = icon.trim();
    !trimmed.is_empty() && !trimmed.starts_with('/') && !trimmed.starts_with("file://")
}

fn normalize(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    lower.strip_suffix(".desktop").unwrap_or(&lower).to_owned()
}

fn matches_exact(candidate: Option<&str>, needle: &str) -> bool {
    candidate.is_some_and(|value| normalize(value) == needle)
}

fn tail_segment(normalized: &str) -> &str {
    normalized
        .rsplit('.')
        .next()
        .filter(|segment| !segment.is_empty())
        .unwrap_or("")
}

fn slug(normalized: &str) -> String {
    normalized
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::niri::{Window, WindowId};

    fn strip_window(id: u64, app_id: Option<&str>, focused: bool, urgent: bool) -> StripWindow {
        StripWindow {
            id,
            title: String::new(),
            app_id: app_id.map(str::to_owned),
            workspace_id: Some(1),
            is_floating: false,
            is_focused: focused,
            is_urgent: urgent,
            col: None,
            row: None,
            tile_width: None,
            tile_height: None,
        }
    }

    fn running_desktop(id: u64, desktop_id: &str, name: &str, icon: Option<&str>) -> Running {
        Running {
            app: App::Desktop(windows::DesktopEntry {
                id: desktop_id.to_owned(),
                name: name.to_owned(),
                icon: icon.map(str::to_owned),
                icon_file: None,
                launch: None,
                actions: Vec::new(),
            }),
            windows: vec![Window {
                id: WindowId(id),
                app_id: Some(desktop_id.to_owned()),
                focused: false,
                urgent: false,
            }],
        }
    }

    #[test]
    fn matches_desktop_entry_with_or_without_suffix() {
        let windows = [strip_window(10, Some("firefox"), false, false)];
        let target = FocusTarget {
            app_name: "Firefox".into(),
            desktop_entry: "firefox.desktop".into(),
            icon: String::new(),
        };
        assert_eq!(match_window(&windows, &[], &target), FocusMatch::Window(10));
    }

    #[test]
    fn matches_reverse_dns_tail_segment() {
        let windows = [strip_window(22, Some("org.telegram.desktop"), false, false)];
        let target = FocusTarget {
            app_name: "Telegram".into(),
            desktop_entry: String::new(),
            icon: String::new(),
        };
        assert_eq!(match_window(&windows, &[], &target), FocusMatch::Window(22));
    }

    #[test]
    fn returns_already_focused_when_any_matching_window_is_focused() {
        let windows = [
            strip_window(1, Some("discord"), false, false),
            strip_window(2, Some("discord"), true, false),
        ];
        let target = FocusTarget {
            app_name: "Discord".into(),
            desktop_entry: "discord".into(),
            icon: String::new(),
        };
        assert_eq!(
            match_window(&windows, &[], &target),
            FocusMatch::AlreadyFocused
        );
    }

    #[test]
    fn prefers_urgent_window_among_multiple_unfocused_windows() {
        let windows = [
            strip_window(5, Some("code"), false, false),
            strip_window(9, Some("code"), false, true),
        ];
        let target = FocusTarget {
            app_name: "Visual Studio Code".into(),
            desktop_entry: "code".into(),
            icon: String::new(),
        };
        assert_eq!(match_window(&windows, &[], &target), FocusMatch::Window(9));
    }

    #[test]
    fn matches_via_running_desktop_entry_name_and_icon() {
        let windows = [strip_window(42, Some("zen-alpha"), false, false)];
        let running = [running_desktop(
            42,
            "app.zen_browser.zen.desktop",
            "Zen Browser",
            Some("zen-browser"),
        )];
        let target = FocusTarget {
            app_name: "Zen Browser".into(),
            desktop_entry: String::new(),
            icon: String::new(),
        };
        assert_eq!(
            match_window(&windows, &running, &target),
            FocusMatch::Window(42)
        );
    }

    #[test]
    fn matches_slug_across_spaces_and_hyphens() {
        let windows = [strip_window(77, Some("google-chrome"), false, false)];
        let target = FocusTarget {
            app_name: "Google Chrome".into(),
            desktop_entry: String::new(),
            icon: String::new(),
        };
        assert_eq!(match_window(&windows, &[], &target), FocusMatch::Window(77));
    }

    #[test]
    fn ignores_closed_apps_and_kanade_self_notifications() {
        let windows = [strip_window(1, Some("firefox"), false, false)];
        let closed = FocusTarget {
            app_name: "Slack".into(),
            desktop_entry: "slack".into(),
            icon: String::new(),
        };
        assert_eq!(match_window(&windows, &[], &closed), FocusMatch::None);

        let own = FocusTarget {
            app_name: "Kanade".into(),
            desktop_entry: String::new(),
            icon: String::new(),
        };
        assert_eq!(match_window(&windows, &[], &own), FocusMatch::None);
    }
}
