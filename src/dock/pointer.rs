//! The Dock's pointer: where it is over each output's Dock, the smoothing that keeps the icons
//! from popping as they grow to it, and the drag that reorders the pinned apps.

use std::sync::{Arc, Condvar, OnceLock};

use super::*;

/*
 * how far the pinned slot at `index` stands from its place while `drag` pulls one along the row:
 * the dragged one with the pointer, the ones between it and its provisional place parting by one
 * slot. Nothing moves before the drag passes its threshold, so a click never shifts the row
 */
pub(super) fn offset(index: usize, drag: &Drag, mode: Mode) -> f32 {
    if drag.axis.abs() < DRAG_THRESHOLD {
        return 0.0;
    }

    if index == drag.from {
        return drag.axis;
    }

    let direction = drag.axis.signum();
    if index >= drag.pinned || (index > drag.from) != (direction > 0.0) {
        return 0.0;
    }

    // Part each neighbor over the middle half of a slot. Reversing retraces the
    // same path, with the halfway point matching the persisted drop boundary.
    let travel = drag.axis.abs() / drag.pitch - (index.abs_diff(drag.from) - 1) as f32;
    let fraction = if mode == Mode::Reduced {
        if travel >= 0.5 { 1.0 } else { 0.0 }
    } else {
        let t = ((travel - 0.25) * 2.0).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    -direction * drag.pitch * fraction
}

// `pins` with the one at `from` moved `shift` slots along it, kept within the list
pub(super) fn reordered(pins: &[String], from: usize, shift: isize) -> Vec<String> {
    let mut order = pins.to_vec();

    if order.is_empty() {
        return order;
    }

    let from = from.min(order.len() - 1);
    let to = (from as isize + shift).clamp(0, order.len() as isize - 1) as usize;
    let pin = order.remove(from);

    order.insert(to, pin);

    order
}

// the pinned icon `pin`, the `from`th of `pinned` a slot `pitch` apart, was dragged to `local`
// along its row
pub(super) fn dragged(
    monitor: &str,
    pin: &str,
    from: usize,
    pinned: usize,
    pitch: f32,
    local: f32,
) {
    let mut pointers = Pointers::write();

    pointers.part(&monitor);
    pointers.start_or_update(monitor, pin, from, pinned, pitch, local);
}

// whether the click now released ended a drag that moved, which launches and focuses nothing; the
// next press starts afresh
pub(super) fn took_drag() -> bool {
    let mut pointers = Pointers::write();
    let moved = pointers.moved;

    pointers.moved = false;
    pointers.quiet();

    moved
}

/*
 * ends the drag of `pin`: released past the threshold, the pin moves along `dock.pinned` by whole
 * slots and is written there in one settings write; let go any other way, nothing moves
 */
pub(super) fn drag_end(monitor: &str, pin: &str, released: bool) {
    let dragging = Pointers::read()
        .drag(monitor)
        .is_some_and(|drag| drag.pin == pin);

    if !dragging {
        return;
    }

    let drag = {
        let mut pointers = Pointers::write();

        pointers.part(&monitor);

        pointers.end()
    };

    let Some(drag) = drag else {
        return;
    };

    if !released {
        return;
    }
    let Some(order) = drag.order(&config::get().pinned) else {
        return;
    };

    thread::spawn(move || {
        if let Err(problem) = crate::settings::set_pinned_order(order) {
            eprintln!("dock: could not write the pinned order: {problem}");
        }
    });
}

/*
 * a pinned icon dragged along the Dock's row: which pin it is, where it stood among the pinned
 * ones and how many there were, where the pointer first was along the row in the slot's own
 * coordinates, how far it has moved since, and the row's measures
 */
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Drag {
    pub(super) monitor: String,
    pub(super) pin: String,
    pub(super) from: usize,
    pub(super) pinned: usize,
    pub(super) anchor: f32,
    pub(super) axis: f32,
    pub(super) pitch: f32,
}

impl Drag {
    pub(super) fn order(&self, pins: &[String]) -> Option<Vec<String>> {
        let shift = (self.axis / self.pitch).round() as isize;
        if self.axis.abs() < DRAG_THRESHOLD || shift == 0 {
            return None;
        }
        // A reload can move or remove the source while the pointer is down.
        let from = pins.iter().position(|pin| pin == &self.pin)?;
        let order = reordered(pins, from, shift);
        (order != pins).then_some(order)
    }
}

// the pointer over each output's Dock, by output name
#[derive(Default)]
pub struct Pointers {
    pub(super) by: HashMap<String, Pointer>,

    // the pinned icon being dragged along its Dock's row, while one is
    drag: Option<Drag>,

    // a drag moved its icon, so the click that ends it launches and focuses nothing
    moved: bool,
}

impl Pointers {
    // the pinned icon being dragged, and how far along the row
    pub(super) fn drag(&self, monitor: &str) -> Option<&Drag> {
        self.drag.as_ref().filter(|drag| drag.monitor == monitor)
    }

    /*
     * starts dragging `pin`, the `from`th of `pinned` a slot `pitch` apart, at `local` along its
     * row, or moves the drag already on it there; says how far it has come
     */
    pub(super) fn start_or_update(
        &mut self,
        monitor: &str,
        pin: &str,
        from: usize,
        pinned: usize,
        pitch: f32,
        local: f32,
    ) -> f32 {
        if self.drag(monitor).is_some_and(|drag| drag.pin == pin) {
            if let Some(drag) = &mut self.drag {
                drag.axis = local - drag.anchor;
            }
        } else {
            // a new press: what the last drag's release does is not this one's
            self.moved = false;
            self.drag = Some(Drag {
                monitor: monitor.to_owned(),
                pin: pin.to_owned(),
                from,
                pinned,
                anchor: local,
                axis: 0.0,
                pitch,
            });
        }

        let axis = self.drag.as_ref().map_or(0.0, |drag| drag.axis);

        if axis.abs() >= DRAG_THRESHOLD {
            self.moved = true;
        }

        axis
    }

    // the drag is over, unless none was
    pub(super) fn end(&mut self) -> Option<Drag> {
        self.drag.take()
    }
}

impl Service for Pointers {
    fn new() -> Self {
        Self::default()
    }

    // only the Dock's pointer events change it
    fn listen() {}
}

pub(super) struct Pointer {
    pub(super) inside: bool,

    /*
     * whether the icons grow toward their magnification: from the first move after the pointer
     * comes in, as its x is only known then, until it leaves
     */
    growing: bool,

    // 0 to 100, how far the icons have grown toward their magnification
    pub(super) grow: Spring<1>,

    // 0 to 100, how far an autohidden Dock is out
    pub(super) shown: Spring<1>,

    // when it last left, so only the latest leave hides it
    left: Option<Instant>,

    // when it entered the hidden edge trigger, for accidental-brush dwell hysteresis
    entered: Option<Instant>,
}

impl Pointer {
    pub(super) fn new() -> Self {
        let timings = config::get().island;
        let mut grow = Spring::new([0.0], timings.motion);
        let shown = Spring::new([0.0], timings.motion);

        // the icons growing never pass their size; how the Dock comes and goes is set per move
        grow.damp(CRITICAL);

        Self {
            inside: false,
            growing: false,
            grow,
            shown,
            left: None,
            entered: None,
        }
    }

    pub(super) fn grow(&self, mode: Mode, now: Instant) -> f32 {
        if mode == Mode::Reduced {
            return 0.0;
        }
        (self.grow.at_in(mode, now)[0] / 100.0).clamp(0.0, 1.0)
    }

    pub(super) fn shown(&self, mode: Mode, now: Instant) -> f32 {
        (self.shown.at_in(mode, now)[0] / 100.0).max(0.0)
    }

    /*
     * a reload may have changed the motion since: the springs take it from where they stand, still,
     * so one switched mid move sets off again from there
     */
    pub(super) fn retime(&mut self, now: Instant) {
        let config = config::get();
        let timings = config.island;

        if self.grow.mode() != timings.motion {
            let grow = self.grow.target();
            let shown = self.shown.target();
            let damping = self.shown.damping();

            self.grow = Spring::new(self.grow.at(now), timings.motion);
            self.shown = Spring::new(self.shown.at(now), timings.motion);
            self.grow.damp(CRITICAL);
            self.shown.damp(damping);

            // still on their way where they were going; a spring at rest stays so
            if self.grow.at(now) != grow {
                self.grow.to(
                    grow,
                    config::scale_animation(
                        if grow[0] > 0.0 { GROW } else { SHRINK },
                        config.animation_speed,
                    ),
                    now,
                );
            }

            if self.shown.at(now) != shown {
                self.shown.to(
                    shown,
                    config::scale_animation(
                        if shown[0] > 0.0 { SHOW } else { HIDE },
                        config.animation_speed,
                    ),
                    now,
                );
            }
        }
    }
}

// read first, as a write redraws the Dock of its output
pub(super) fn hover(monitor: &str, inside: bool) {
    let unchanged = |pointers: &Pointers| {
        pointers
            .by
            .get(monitor)
            .is_some_and(|pointer| pointer.inside == inside)
    };

    if unchanged(&Pointers::read()) {
        return;
    }

    let now = Instant::now();
    let mut pointers = Pointers::write();

    pointers.part(&monitor);

    let pointer = pointers
        .by
        .entry(monitor.to_owned())
        .or_insert_with(Pointer::new);

    pointer.inside = inside;
    pointer.retime(now);

    // folded, the Dock comes out of the Island with the pointer as an autohidden one does
    let config = config::get();
    let autohide = autohides(config.dock_placement()) || merge::folds();

    /*
     * one always out stands shown while the pointer is in and hidden once it left, at once, so
     * an autohide turned on later keeps it out for a pointer still on it
     */
    if !autohide {
        let shown = if inside { 100.0 } else { 0.0 };
        pointer.shown = Spring::new([shown], pointer.shown.mode());
    }

    let mut action = HoverTimer::Cancel;

    if inside {
        pointer.left = None;

        // back in before it hid, it is out or coming out already
        if autohide && pointer.shown.target() != [100.0] {
            if pointer.shown(config.island.motion, now) <= 0.02 {
                // hidden at rest: require brief edge-dwell hysteresis to suppress accidental brushes
                pointer.entered = Some(now);
                action =
                    HoverTimer::Schedule(now + REVEAL_DWELL, TimerKind::Reveal { entered: now });
            } else {
                // returning during hide delay or mid-hide: cancel hide immediately with zero dwell
                pointer.entered = None;
                pointer.shown.damp(config.island.damping.max(0.78));
                pointer.shown.to(
                    [100.0],
                    config::scale_animation(SHOW, config.animation_speed),
                    now,
                );
            }
        }
    } else {
        pointer.left = Some(now);
        pointer.entered = None;
        pointer.growing = false;
        context_menu::hide_tooltip(monitor);

        // a Dock that never grew, as with magnification off, has nothing to draw shrinking
        if pointer.grow.target() != [0.0] {
            pointer.grow.to(
                [0.0],
                config::scale_animation(SHRINK, config.animation_speed),
                now,
            );
        }

        if autohide {
            // an autohidden Dock waits a moment, so a pointer passing out and back keeps it
            action = HoverTimer::Schedule(now + DELAY, TimerKind::Hide { left: now });
        }
    }

    drop(pointers);

    match action {
        HoverTimer::Cancel => cancel_timer(monitor),
        HoverTimer::Schedule(deadline, kind) => {
            schedule_timer(monitor.to_owned(), deadline, kind);
        }
    }
}

#[derive(Clone, Copy)]
enum TimerKind {
    Reveal { entered: Instant },
    Hide { left: Instant },
}

enum HoverTimer {
    Cancel,
    Schedule(Instant, TimerKind),
}

struct Scheduled {
    deadline: Instant,
    kind: TimerKind,
}

struct TimerQueue {
    pending: Mutex<HashMap<String, Scheduled>>,
    wake: Condvar,
}

static HOVER_TIMERS: OnceLock<Arc<TimerQueue>> = OnceLock::new();

fn timer_queue() -> &'static Arc<TimerQueue> {
    HOVER_TIMERS.get_or_init(|| {
        let queue = Arc::new(TimerQueue {
            pending: Mutex::new(HashMap::new()),
            wake: Condvar::new(),
        });
        let worker = Arc::clone(&queue);
        if let Err(error) = thread::Builder::new()
            .name(String::from("dock-pointer-timer"))
            .spawn(move || run_hover_timers(worker))
        {
            eprintln!("dock: could not start pointer timer thread: {error}");
        }
        queue
    })
}

fn schedule_timer(monitor: String, deadline: Instant, kind: TimerKind) {
    let queue = timer_queue();
    queue
        .pending
        .locked()
        .insert(monitor, Scheduled { deadline, kind });
    queue.wake.notify_one();
}

fn cancel_timer(monitor: &str) {
    if let Some(queue) = HOVER_TIMERS.get()
        && queue.pending.locked().remove(monitor).is_some()
    {
        queue.wake.notify_one();
    }
}

fn run_hover_timers(queue: Arc<TimerQueue>) {
    loop {
        let due: Vec<(String, TimerKind)> = {
            let mut pending = queue.pending.locked();
            loop {
                let Some(next_deadline) = pending.values().map(|s| s.deadline).min() else {
                    pending = queue
                        .wake
                        .wait(pending)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    continue;
                };
                let now = Instant::now();
                if next_deadline > now {
                    let (guard, _) = queue
                        .wake
                        .wait_timeout(pending, next_deadline.saturating_duration_since(now))
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    pending = guard;
                    continue;
                }
                let mut ready = Vec::new();
                pending.retain(|monitor, scheduled| {
                    if scheduled.deadline <= now {
                        ready.push((monitor.clone(), scheduled.kind));
                        false
                    } else {
                        true
                    }
                });
                break ready;
            }
        };

        for (monitor, kind) in due {
            fire_hover_timer(&monitor, kind);
        }
    }
}

fn fire_hover_timer(monitor: &str, kind: TimerKind) {
    match kind {
        TimerKind::Reveal { entered } => {
            let still_dwelling = |pointers: &Pointers| {
                pointers
                    .by
                    .get(monitor)
                    .is_some_and(|pointer| pointer.inside && pointer.entered == Some(entered))
            };

            if still_dwelling(&Pointers::read()) {
                let mut pointers = Pointers::write();

                if still_dwelling(&pointers) {
                    pointers.part(&monitor);

                    let now = Instant::now();
                    let config = config::get();
                    if let Some(pointer) = pointers.by.get_mut(monitor) {
                        pointer.entered = None;
                        pointer.retime(now);
                        pointer.shown.damp(config.island.damping.max(0.78));
                        pointer.shown.to(
                            [100.0],
                            config::scale_animation(SHOW, config.animation_speed),
                            now,
                        );
                    } else {
                        pointers.quiet();
                    }
                } else {
                    pointers.quiet();
                }
            }
        }
        TimerKind::Hide { left } => {
            let latest = |pointers: &Pointers| {
                pointers
                    .by
                    .get(monitor)
                    .is_some_and(|pointer| pointer.left == Some(left))
            };

            if latest(&Pointers::read()) {
                let mut pointers = Pointers::write();

                if latest(&pointers) {
                    pointers.part(&monitor);

                    let now = Instant::now();
                    let animation_speed = config::get().animation_speed;
                    if let Some(pointer) = pointers.by.get_mut(monitor) {
                        // going, it never passes the edge and swings back into view
                        pointer.retime(now);
                        pointer.shown.damp(CRITICAL);
                        pointer.shown.to(
                            [0.0],
                            config::scale_animation(HIDE, animation_speed),
                            now,
                        );
                    } else {
                        pointers.quiet();
                    }
                } else {
                    pointers.quiet();
                }
            }
        }
    }
}

// critically-damped smoothed pointer position along this output's Dock
pub(super) struct SmoothedPointer {
    target: f32,
    spring: Spring<1>,
}

// where the pointer is on this output's Dock, kept without a write while the icons still grow to it
pub(super) static POINTED: LazyLock<Mutex<HashMap<String, SmoothedPointer>>> =
    LazyLock::new(Default::default);

/*
 * the pointer moved to `x` on this output's Dock. The place is kept here, out of `Pointers`, so a
 * move writes nothing a view reads: a critically-damped spring smooths the pointer position so
 * icons glide without popping, and `Pointers` is written only when they start growing
 */
pub(super) fn pointed(monitor: &str, x: f32) {
    // without magnification nothing follows the pointer along the Dock
    let config = config::get();
    if config.magnify == Magnify::Off || config.island.motion == Mode::Reduced {
        return;
    }

    let (growing, inside) = {
        let pointers = Pointers::read();

        pointers
            .by
            .get(monitor)
            .map_or((false, false), |pointer| (pointer.growing, pointer.inside))
    };

    let now = Instant::now();
    let animation_speed = config.animation_speed;
    let motion = config.island.motion;

    {
        let mut pointed = POINTED.locked();
        let same = pointed
            .get(monitor)
            .is_some_and(|entry| (entry.target - x).abs() < 0.25);

        if !same || !growing {
            // the last place stays after the pointer leaves, so the icons shrink back toward it
            match pointed.get_mut(monitor) {
                Some(entry) if growing && inside => {
                    if entry.spring.mode() != motion {
                        let current = entry.spring.at(now);
                        entry.spring = Spring::new(current, motion);
                        entry.spring.damp(CRITICAL);
                    }
                    entry.target = x;
                    entry.spring.to(
                        [x],
                        config::scale_animation(POINTER_FOLLOW, animation_speed),
                        now,
                    );
                }
                _ => {
                    let mut spring = Spring::new([x], motion);
                    spring.damp(CRITICAL);
                    pointed.insert(monitor.to_owned(), SmoothedPointer { target: x, spring });
                }
            }

            if inside {
                request_frame();
            }
        }

        // growing already, or nowhere to grow from, a move changes nothing a window draws
        if growing || !inside {
            return;
        }
    }

    let mut pointers = Pointers::write();

    pointers.part(&monitor);

    let pointer = pointers
        .by
        .entry(monitor.to_owned())
        .or_insert_with(Pointer::new);

    // from the first move after the pointer comes in, as its x is only known then
    if pointer.growing || !pointer.inside {
        pointers.quiet();
        return;
    }

    pointer.growing = true;
    pointer.retime(now);
    pointer
        .grow
        .to([100.0], config::scale_animation(GROW, animation_speed), now);
}

// The spring shapes the wave. Only the actual cursor anchors the hit targets.
pub(super) fn pointer_at(
    monitor: &str,
    mode: Mode,
    now: Instant,
    size: Size,
) -> Option<(f32, f32)> {
    POINTED
        .locked()
        .get(monitor)
        .map(|entry| entry.sample(mode, now, size))
}

impl SmoothedPointer {
    fn sample(&self, mode: Mode, now: Instant, size: Size) -> (f32, f32) {
        // A fast sweep should never leave the wave peaking several icons behind.
        let lag = size.icon * 0.4;
        let position = self.spring.at_in(mode, now)[0];
        let delta = position - self.target;
        // Within half the budget, retargeting leaves the sampled spring exactly
        // where it was. Ease only the excess lag into the remaining half.
        let half = lag / 2.0;
        let wave = if delta.abs() <= half {
            position
        } else {
            self.target + delta.signum() * half * (1.0 + ((delta.abs() - half) / half).tanh())
        };
        (self.target, wave)
    }
}

#[test]
fn retargeting_within_a_slot_keeps_the_wave_continuous() {
    let now = Instant::now();
    let size = Size::of(DockSize::Medium);
    let mut pointer = SmoothedPointer {
        target: 100.0,
        spring: Spring::new([100.0], Mode::Spring),
    };
    for target in [105.0, 95.0] {
        pointer.target = target;
        pointer.spring.to([target], POINTER_FOLLOW, now);
        assert_eq!(pointer.sample(Mode::Spring, now, size), (target, 100.0));
    }
}

#[test]
fn fast_sweeps_bound_wave_lag_without_moving_the_hit_anchor() {
    let now = Instant::now();
    let size = Size::of(DockSize::Medium);
    let mut pointer = SmoothedPointer {
        target: 500.0,
        spring: Spring::new([0.0], Mode::Spring),
    };
    pointer.spring.damp(CRITICAL);
    pointer.spring.to([pointer.target], POINTER_FOLLOW, now);
    let (anchor, wave) = pointer.sample(Mode::Spring, now, size);
    assert_eq!(anchor, 500.0);
    assert!(wave < anchor && anchor - wave < size.icon / 2.0);
    assert_eq!(pointer.sample(Mode::Reduced, now, size), (anchor, anchor));
    assert!(!moving(
        &pointer.spring,
        Mode::Spring,
        now + Duration::from_secs(1)
    ));
}

pub(super) fn pointer_moving(monitor: &str, mode: Mode, now: Instant) -> bool {
    POINTED
        .locked()
        .get(monitor)
        .is_some_and(|entry| moving(&entry.spring, mode, now))
}
