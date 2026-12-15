use super::super::*;
use crate::island::activity::fixture;

pub(super) const MONITOR: &str = "eDP-1";
pub(super) fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}
// the pointer is on the open island
pub(super) fn expanded(now: Instant) -> IslandService {
    let mut island = IslandService::new();

    island.hover(MONITOR, true, true, now);
    island.input(MONITOR, Input::Click(Segment::Primary), now);

    island
}

pub(super) fn media() -> Activity {
    fixture::persistent(Id::new(Kind::Media, "spotify"), Priority::Media)
}

// the pointer is on a Compact island
pub(super) fn compact(now: Instant) -> IslandService {
    let mut island = IslandService::new();

    island.post(media(), now);
    island.hover(MONITOR, true, true, now);

    island
}

// the Presentations showing at `at` and how strongly
pub(super) fn presentations(island: &IslandService, at: Instant) -> Vec<(Presentation, f32)> {
    island
        .content(MONITOR, at)
        .into_iter()
        .flatten()
        .map(|(content, opacity)| (content.presentation, opacity))
        .collect()
}
pub(super) const OTHER: &str = "HDMI-A-1";

// the island after `command`, applied as the IPC handler does
pub(super) fn run(island: &mut IslandService, command: Command, now: Instant) -> Option<Effect> {
    let effect = island.resolve(command).expect("a focused output");

    if let Some(effect) = effect.clone() {
        island.apply(effect, now);
    }

    effect
}

pub(super) fn focused_on(monitor: &str, now: Instant) -> IslandService {
    let mut island = IslandService::new();

    island.set_niri(Some(monitor.to_owned()), false, now);
    island
}
pub(super) fn workspace() -> Activity {
    fixture::shown(Id::new(Kind::Workspace, MONITOR), Priority::Glance, OSD)
}

pub(super) fn battery() -> Activity {
    Activity::new(
        Id::new(Kind::Battery, "BAT0"),
        Priority::Critical,
        Lifetime::Persistent,
        Scope::Global,
        Interrupt::Preempt,
    )
    .unwrap()
}

// brief, on the focused island, preempting
pub(super) fn call() -> Activity {
    Activity::new(
        Id::new(Kind::Notification, "call"),
        Priority::Critical,
        Lifetime::Transient(OSD),
        Scope::FocusedOutput,
        Interrupt::Preempt,
    )
    .unwrap()
}

pub(super) const OSD: Duration = Duration::from_millis(1200);

pub(super) fn shown(island: &IslandService, monitor: &str, now: Instant) -> Option<Activity> {
    island.frame(monitor, now).primary
}
pub(super) fn timer(key: &str) -> Activity {
    fixture::persistent(Id::new(Kind::Timer, key), Priority::Ongoing)
}

// the ids a Split shows, primary then Satellite
pub(super) fn segments(island: &IslandService) -> (Option<Id>, Option<Id>) {
    let content = island.get(MONITOR).content.target();
    let id = |activity: &Option<Activity>| activity.as_ref().map(|a| a.id().clone());

    (id(&content.activity), id(&content.satellite))
}
pub(super) const AUTO: Duration = Duration::from_secs(3);

// a Notification that opens its own Surface for AUTO
pub(super) fn arriving(key: &str, priority: Priority, lifetime: Lifetime) -> Activity {
    Activity::new(
        Id::new(Kind::Notification, key),
        priority,
        lifetime,
        Scope::Global,
        Interrupt::AutoExpand(AUTO),
    )
    .unwrap()
}

pub(super) fn auto(key: &str) -> Activity {
    arriving(key, Priority::Passive, Lifetime::Persistent)
}
// a toast DND silences, though it preempts
pub(super) fn silenced() -> Activity {
    Activity::new(
        Id::new(Kind::Notification, "silenced"),
        Priority::Passive,
        Lifetime::Transient(Duration::from_secs(5)),
        Scope::FocusedOutput,
        Interrupt::Preempt,
    )
    .unwrap()
}
