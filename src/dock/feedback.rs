//! Compare compositor snapshots once per update, across all Dock windows.
use super::*;
use std::sync::Once;

#[derive(Default)]
struct Minimized(HashMap<WindowId, bool>);
impl Service for Minimized {
    fn new() -> Self {
        Self::default()
    }
}

// Missing IDs have unknown state. Focus, workspace and preview availability cannot
// tell us whether a window is minimized.
pub(crate) fn report_minimized(snapshot: HashMap<WindowId, bool>) {
    let mut states = Minimized::write();
    if states.0 == snapshot {
        states.quiet()
    } else {
        states.0 = snapshot;
    }
}

#[cfg(test)]
pub(crate) fn reported_minimized(id: WindowId) -> Option<bool> {
    Minimized::read().0.get(&id).copied()
}

pub(super) fn watch() {
    static START: Once = Once::new();
    START.call_once(|| {
        kanade_runtime::service::watch::<Windows>(refresh);
        kanade_runtime::service::watch::<Minimized>(refresh);
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Open,
    Close,
    Minimize,
    Restore,
}

struct Pulse {
    event: Event,
    started: Instant,
    duration: Duration,
}

impl Pulse {
    fn progress(&self, now: Instant) -> Option<f32> {
        let elapsed = now.saturating_duration_since(self.started);
        (elapsed < self.duration).then(|| elapsed.as_secs_f32() / self.duration.as_secs_f32())
    }
}

#[derive(Default)]
struct Feedback {
    previous: Option<Vec<Item>>,
    states: HashMap<WindowId, bool>,
    pulses: HashMap<String, Pulse>,
    leaving: Vec<(usize, Item)>,
}
impl Service for Feedback {
    fn new() -> Self {
        Self::default()
    }
}

fn refresh() {
    let config = config::get();
    let duration = if config.island.motion == Mode::Reduced {
        Duration::ZERO
    } else {
        config::scale_animation(Duration::from_millis(260), config.animation_speed)
    };
    let row = items(&Windows::read());
    let states = Minimized::read();
    let mut feedback = Feedback::write();
    // Both services can change in one snapshot and schedule this watcher twice.
    if feedback.previous.as_ref() == Some(&row) && feedback.states == states.0 {
        feedback.quiet();
        return;
    }
    feedback.update_row(row, &states.0, Instant::now(), duration);
}

impl Feedback {
    fn update_row(
        &mut self,
        row: Vec<Item>,
        reported: &HashMap<WindowId, bool>,
        now: Instant,
        duration: Duration,
    ) {
        let old = self.previous.replace(row);
        let row = self.previous.as_ref().unwrap();
        let ids = |row: &[Item]| {
            row.iter()
                .flat_map(|item| item.windows.iter().map(|w| w.id))
                .collect::<std::collections::HashSet<_>>()
        };
        let current = ids(row);
        let states = current
            .iter()
            .filter_map(|id| Some((*id, *reported.get(id)?)))
            .collect();
        let previous = std::mem::replace(&mut self.states, states);
        if duration.is_zero() {
            self.pulses.clear();
            self.leaving.clear();
            return;
        }
        let Some(old) = old else { return };
        let before = ids(&old);
        self.pulses.retain(|_, pulse| pulse.progress(now).is_some());
        let keys = row
            .iter()
            .filter_map(bounce_key)
            .collect::<std::collections::HashSet<_>>();
        self.leaving.retain(|(_, item)| {
            bounce_key(item)
                .is_some_and(|key| self.pulses.contains_key(&key) && !keys.contains(&key))
        });
        let mut record = |key, event| {
            self.pulses.insert(
                key,
                Pulse {
                    event,
                    started: now,
                    duration,
                },
            );
        };
        for (index, item) in old.into_iter().enumerate() {
            if item.windows.iter().any(|w| !current.contains(&w.id))
                && let Some(key) = bounce_key(&item)
            {
                if !item.pinned()
                    && !keys.contains(&key)
                    && item.windows.iter().all(|w| !current.contains(&w.id))
                {
                    self.leaving.push((index, item));
                }
                record(key, Event::Close);
            }
        }
        for item in row {
            let event = item.windows.iter().find_map(|w| {
                if !before.contains(&w.id) {
                    return Some(Event::Open);
                }
                match (previous.get(&w.id), self.states.get(&w.id)) {
                    (Some(false), Some(true)) => Some(Event::Minimize),
                    (Some(true), Some(false)) => Some(Event::Restore),
                    _ => None,
                }
            });
            if let (Some(key), Some(event)) = (bounce_key(item), event) {
                record(key, event);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Appearance {
    pub(super) opacity: f32,
    pub(super) scale: f32,
    pub(super) leaving: bool,
}

impl Feedback {
    fn appearance(&self, item: &Item, now: Instant, reduced: bool) -> Appearance {
        let mut a = Appearance {
            opacity: 1.0,
            scale: 1.0,
            leaving: false,
        };
        if !item.windows.is_empty()
            && item
                .windows
                .iter()
                .all(|w| self.states.get(&w.id) == Some(&true))
        {
            a.opacity = 0.62;
        }
        if reduced {
            return a;
        }
        let Some(key) = bounce_key(item) else {
            return a;
        };
        let Some(pulse) = self.pulses.get(&key) else {
            return a;
        };
        let Some(t) = pulse.progress(now) else {
            return a;
        };
        let dip = (PI * t).sin();
        match pulse.event {
            Event::Open => {
                a.scale = 1.0 - 0.32 * (1.0 - t).powi(2);
                a.opacity *= 0.5 + 0.5 * t;
            }
            Event::Close if self.leaving.iter().any(|(_, old)| old == item) => {
                a.leaving = true;
                a.scale = 1.0 - 0.45 * t;
                a.opacity *= 1.0 - t;
            }
            Event::Close => {
                a.scale = 1.0 - 0.2 * dip;
                a.opacity *= 1.0 - 0.45 * dip;
            }
            Event::Minimize => {
                a.scale = 1.0 - 0.28 * dip;
                a.opacity *= 1.0 - 0.4 * dip;
            }
            Event::Restore => {
                a.scale = 1.0 - 0.25 * (1.0 - t);
                a.opacity *= 0.62 + 0.38 * t;
            }
        }
        a
    }
}

pub(super) fn leaving_count() -> usize {
    if config::get().island.motion == Mode::Reduced {
        return 0;
    }
    let feedback = Feedback::read();
    let now = clock::now();
    feedback
        .leaving
        .iter()
        .filter(|(_, item)| feedback.appearance(item, now, false).leaving)
        .count()
}

pub(super) fn row() -> (Vec<Item>, Vec<Appearance>) {
    let mut row = items(&Windows::read());
    let now = clock::now();
    let reduced = config::get().island.motion == Mode::Reduced;
    let feedback = Feedback::read();
    if !reduced
        && feedback
            .pulses
            .values()
            .any(|pulse| pulse.progress(now).is_some())
    {
        request_frame();
        let pins = row.iter().take_while(|item| item.pinned()).count();
        for (index, item) in &feedback.leaving {
            if feedback.appearance(item, now, false).leaving {
                row.insert((*index).clamp(pins, row.len()), item.clone());
            }
        }
    }
    let appearances = row
        .iter()
        .map(|item| feedback.appearance(item, now, reduced))
        .collect();
    (row, appearances)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> Item {
        Item {
            app: App::Unmatched(Some("editor".into())),
            pin: None,
            windows: vec![Window {
                id: WindowId(7),
                app_id: None,
                focused: false,
                urgent: false,
            }],
        }
    }

    #[test]
    fn focus_and_missing_reports_do_not_imply_minimize_or_restore() {
        let mut feedback = Feedback::default();
        let mut item = app();
        let now = Instant::now();
        let duration = Duration::from_millis(200);
        let report = |value| HashMap::from([(WindowId(7), value)]);
        feedback.update_row(vec![item.clone()], &report(false), now, duration);
        item.windows[0].focused = true;
        feedback.update_row(vec![item.clone()], &report(false), now, duration);
        assert!(feedback.pulses.is_empty());
        feedback.update_row(vec![item.clone()], &report(true), now, duration);
        let key = bounce_key(&item).unwrap();
        assert_eq!(feedback.pulses[&key].event, Event::Minimize);
        let reduced = feedback.appearance(&item, now + duration / 2, true);
        assert_eq!(reduced.scale, 1.0);
        assert!(reduced.opacity < 1.0);
        feedback.update_row(vec![item.clone()], &report(false), now, duration);
        assert_eq!(feedback.pulses[&key].event, Event::Restore);
        feedback.update_row(
            vec![item.clone()],
            &HashMap::new(),
            now + duration,
            duration,
        );
        feedback.update_row(vec![item], &report(true), now + duration, duration);
        assert!(feedback.pulses.is_empty());
    }

    #[test]
    fn open_and_last_close_expire_and_reopening_cancels_the_departing_slot() {
        let mut feedback = Feedback::default();
        let item = app();
        let now = Instant::now();
        let duration = Duration::from_millis(200);
        let unknown = HashMap::new();
        feedback.update_row(vec![], &unknown, now, duration);
        feedback.update_row(vec![item.clone()], &unknown, now, duration);
        assert!(feedback.appearance(&item, now, false).scale < 1.0);
        assert_eq!(feedback.appearance(&item, now + duration, false).scale, 1.0);
        feedback.update_row(vec![], &unknown, now + duration, duration);
        assert!(feedback.appearance(&item, now + duration, false).leaving);
        assert!(
            !feedback
                .appearance(&item, now + duration * 2, false)
                .leaving
        );
        feedback.update_row(vec![item], &unknown, now + duration, duration);
        assert!(feedback.leaving.is_empty());
        feedback.update_row(vec![], &unknown, now + duration, Duration::ZERO);
        assert!(feedback.leaving.is_empty() && feedback.pulses.is_empty());
    }
}
