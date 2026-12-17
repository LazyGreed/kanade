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

struct Transition {
    from: f32,
    started: Instant,
    duration: Duration,
}

impl Transition {
    fn active(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < self.duration
    }

    fn sample(&self, target: f32, now: Instant) -> f32 {
        if !self.active(now) {
            return target;
        }
        let t =
            now.saturating_duration_since(self.started).as_secs_f32() / self.duration.as_secs_f32();
        self.from + (target - self.from) * t * t * (3.0 - 2.0 * t)
    }

    fn retarget(previous: Option<&Self>, old: f32, now: Instant, duration: Duration) -> Self {
        Self {
            from: previous.map_or(old, |transition| transition.sample(old, now)),
            started: now,
            duration,
        }
    }
}

#[derive(Default)]
struct Feedback {
    indicators: HashMap<String, Transition>,
    previews: HashMap<WindowId, Transition>,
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
            self.indicators.clear();
            self.previews.clear();
            self.pulses.clear();
            self.leaving.clear();
            return;
        }
        let Some(old) = old else { return };
        self.previews
            .retain(|id, fade| self.states.contains_key(id) && fade.active(now));
        for (&id, &minimized) in &self.states {
            if let Some(&was) = previous.get(&id)
                && was != minimized
            {
                let fade =
                    Transition::retarget(self.previews.get(&id), fold_target(was), now, duration);
                self.previews.insert(id, fade);
            }
        }
        let before = ids(&old);
        self.pulses.retain(|_, pulse| pulse.progress(now).is_some());
        let keys = row
            .iter()
            .filter_map(bounce_key)
            .collect::<std::collections::HashSet<_>>();
        let lengths: HashMap<_, _> = old
            .iter()
            .filter_map(|item| Some((bounce_key(item)?, running_length(item))))
            .collect();
        self.indicators
            .retain(|key, change| keys.contains(key) && change.active(now));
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
            let opening = item.windows.iter().any(|w| !before.contains(&w.id));
            let Some(key) = bounce_key(item) else {
                continue;
            };
            if let Some(&old) = lengths.get(&key)
                && old != running_length(item)
            {
                let change = Transition::retarget(self.indicators.get(&key), old, now, duration);
                self.indicators.insert(key.clone(), change);
            }
            if opening {
                record(key, Event::Open);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Appearance {
    pub(super) length: f32,
    pub(super) opacity: f32,
    pub(super) scale: f32,
    pub(super) leaving: bool,
}

impl Feedback {
    fn appearance(&self, item: &Item, now: Instant, reduced: bool) -> Appearance {
        let mut a = Appearance {
            length: running_length(item),
            opacity: 1.0,
            scale: 1.0,
            leaving: false,
        };
        // Only dim the group as its last visible window folds into the Dock.
        let mut folded = if item.windows.is_empty() {
            0.0_f32
        } else {
            1.0
        };
        let mut pinch = 0.0_f32;
        for window in &item.windows {
            let amount = self.fold(window.id, now, reduced);
            folded = folded.min(amount);
            pinch = pinch.max(4.0 * amount * (1.0 - amount));
        }
        a.opacity = brightness(folded);
        if reduced {
            return a;
        }
        a.scale = 1.0 - 0.12 * folded - 0.18 * pinch;
        let Some(key) = bounce_key(item) else {
            return a;
        };
        if let Some(change) = self.indicators.get(&key) {
            a.length = change.sample(a.length, now);
        }
        let Some(pulse) = self.pulses.get(&key) else {
            return a;
        };
        let Some(t) = pulse.progress(now) else {
            return a;
        };
        let dip = (PI * t).sin();
        match pulse.event {
            Event::Open => {
                let expand = 1.0 - (1.0 - t).powi(3);
                a.scale *= 0.58 + 0.42 * expand;
                a.opacity *= 0.5 + 0.5 * expand;
                if item.windows.len() == 1 {
                    a.length = 1.0 + (a.length - 1.0) * expand;
                }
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
        }
        a
    }

    fn fold(&self, id: WindowId, now: Instant, reduced: bool) -> f32 {
        let target = fold_target(self.states.get(&id) == Some(&true));
        if !reduced && let Some(change) = self.previews.get(&id) {
            return change.sample(target, now);
        }
        target
    }
}

fn fold_target(minimized: bool) -> f32 {
    if minimized { 1.0 } else { 0.0 }
}

fn brightness(fold: f32) -> f32 {
    1.0 - 0.38 * fold
}

pub(super) struct Preview {
    pub(super) opacity: f32,
    pub(super) fold: f32,
}

pub(super) fn preview(id: WindowId, opened: Instant) -> Preview {
    let feedback = Feedback::read();
    let config = config::get();
    let now = clock::now();
    let reduced = config.island.motion == Mode::Reduced;
    let fold = feedback.fold(id, now, reduced);
    if reduced {
        return Preview {
            opacity: brightness(fold),
            fold: 0.0,
        };
    }
    let reveal = Transition {
        from: 0.0,
        started: opened,
        duration: config::scale_animation(Duration::from_millis(150), config.animation_speed),
    };
    let fade = feedback.previews.get(&id);
    if reveal.active(now) || fade.is_some_and(|fade| fade.active(now)) {
        request_frame();
    }
    let shown = reveal.sample(1.0, now);
    Preview {
        opacity: shown * brightness(fold),
        fold: 1.0 - shown * (1.0 - fold),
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
        && (feedback
            .indicators
            .values()
            .any(|change| change.active(now))
            || feedback.previews.values().any(|change| change.active(now))
            || feedback
                .pulses
                .values()
                .any(|pulse| pulse.progress(now).is_some()))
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
        assert!(feedback.pulses.is_empty() && feedback.previews.is_empty());
        feedback.update_row(vec![item.clone()], &report(true), now, duration);
        let middle = now + duration / 2;
        let shrinking = feedback.appearance(&item, middle, false);
        assert!(shrinking.scale < 1.0 && shrinking.opacity < 1.0);
        let reduced = feedback.appearance(&item, now + duration / 2, true);
        assert_eq!(reduced.scale, 1.0);
        assert!(reduced.opacity < 1.0);
        feedback.update_row(vec![item.clone()], &report(false), middle, duration);
        let reversing = feedback.appearance(&item, middle, false);
        assert_eq!(reversing.scale, shrinking.scale);
        assert_eq!(reversing.opacity, shrinking.opacity);
        feedback.update_row(
            vec![item.clone()],
            &HashMap::new(),
            now + duration,
            duration,
        );
        feedback.update_row(vec![item], &report(true), now + duration, duration);
        assert!(feedback.pulses.is_empty() && feedback.previews.is_empty());
    }

    #[test]
    fn focus_reversal_keeps_the_current_length_and_reduced_motion_snaps() {
        let mut feedback = Feedback::default();
        let mut item = app();
        let now = Instant::now();
        let duration = Duration::from_millis(200);
        let middle = now + duration / 2;
        let unknown = HashMap::new();
        feedback.update_row(vec![item.clone()], &unknown, now, duration);
        item.windows[0].focused = true;
        feedback.update_row(vec![item.clone()], &unknown, now, duration);
        let length = feedback.appearance(&item, middle, false).length;
        assert!(length > DOT && length < FOCUSED_DOT);
        assert_eq!(feedback.appearance(&item, middle, true).length, FOCUSED_DOT);
        item.windows[0].focused = false;
        feedback.update_row(vec![item.clone()], &unknown, middle, duration);
        assert_eq!(feedback.appearance(&item, middle, false).length, length);
        assert_eq!(
            feedback.appearance(&item, middle + duration, false).length,
            DOT
        );
        assert!(feedback.pulses.is_empty());
    }

    #[test]
    fn thumbnail_fades_are_per_window_and_unknown_cancels_them() {
        let mut feedback = Feedback::default();
        let mut item = app();
        let id = WindowId(8);
        item.windows.push(Window {
            id,
            ..item.windows[0].clone()
        });
        let now = Instant::now();
        let duration = Duration::from_millis(200);
        let reports = |value| HashMap::from([(WindowId(7), false), (id, value)]);
        feedback.update_row(vec![item.clone()], &reports(false), now, duration);
        feedback.update_row(vec![item.clone()], &reports(true), now, duration);
        assert_eq!(feedback.previews.len(), 1);
        let middle = now + duration / 2;
        let fold = feedback.fold(id, middle, false);
        assert_eq!(fold, 0.5);
        assert_eq!(feedback.appearance(&item, middle, false).opacity, 1.0);
        feedback.update_row(vec![item.clone()], &reports(false), middle, duration);
        assert_eq!(feedback.fold(id, middle, false), fold);
        feedback.update_row(vec![item], &HashMap::new(), middle, duration);
        assert!(feedback.previews.is_empty());
        assert_eq!(feedback.fold(id, middle, false), 0.0);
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
        let start = feedback.appearance(&item, now, false);
        let rising = feedback.appearance(&item, now + duration / 2, false);
        assert!(start.scale < rising.scale && rising.scale < 1.0);
        assert!(start.length < rising.length && rising.length < DOT);
        assert_eq!(feedback.appearance(&item, now, true).length, DOT);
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
