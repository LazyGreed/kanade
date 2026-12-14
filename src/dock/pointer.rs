//! The Dock's pointer: where it is over each output's Dock, the smoothing that keeps the icons
//! from popping as they grow to it, and the drag that reorders the pinned apps.

use super::*;

/*
 * how far the pinned slot at `index` stands from its place while `drag` pulls one along the row:
 * the dragged one with the pointer, the ones between it and its provisional place parting by one
 * slot. Nothing moves before the drag passes its threshold, so a click never shifts the row
 */
pub(super) fn offset(index: usize, drag: &Drag) -> f32 {
    if drag.axis.abs() < DRAG_THRESHOLD {
        return 0.0;
    }

    if index == drag.from {
        return drag.axis;
    }

    let last = drag.pinned.max(1) as isize - 1;
    let from = drag.from as isize;
    let destination = (from + (drag.axis / drag.pitch).round() as isize).clamp(0, last);
    let index = index as isize;

    if from < destination && (from..=destination).contains(&index) {
        -drag.pitch
    } else if destination < from && (destination..from).contains(&index) {
        drag.pitch
    } else {
        0.0
    }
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
    pointers.start_or_update(pin, from, pinned, pitch, local);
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
    let dragging = Pointers::read().dragging();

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

    let shift = (drag.axis / drag.pitch).round() as isize;

    if !released || drag.axis.abs() < DRAG_THRESHOLD || shift == 0 {
        return;
    }

    // the list may have been reloaded since the drag started, so the pin is followed by its id
    let pins = config::get().pinned.clone();
    let from = pins
        .iter()
        .position(|pinned| pinned == pin)
        .unwrap_or(drag.from);
    let order = reordered(&pins, from, shift);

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
    pub(super) pin: String,
    pub(super) from: usize,
    pub(super) pinned: usize,
    pub(super) anchor: f32,
    pub(super) axis: f32,
    pub(super) pitch: f32,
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
    // whether a pinned icon is being dragged
    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    // the pinned icon being dragged, and how far along the row
    pub(super) fn drag(&self) -> Option<&Drag> {
        self.drag.as_ref()
    }

    /*
     * starts dragging `pin`, the `from`th of `pinned` a slot `pitch` apart, at `local` along its
     * row, or moves the drag already on it there; says how far it has come
     */
    pub(super) fn start_or_update(
        &mut self,
        pin: &str,
        from: usize,
        pinned: usize,
        pitch: f32,
        local: f32,
    ) -> f32 {
        if self.drag.as_ref().is_some_and(|drag| drag.pin == pin) {
            if let Some(drag) = &mut self.drag {
                drag.axis = local - drag.anchor;
            }
        } else {
            // a new press: what the last drag's release does is not this one's
            self.moved = false;
            self.drag = Some(Drag {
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

    if inside {
        pointer.left = None;

        // back in before it hid, it is out or coming out already
        if autohide && pointer.shown.target() != [100.0] {
            if pointer.shown(config.island.motion, now) <= 0.02 {
                // hidden at rest: require brief edge-dwell hysteresis to suppress accidental brushes
                pointer.entered = Some(now);
                let monitor = monitor.to_owned();

                thread::spawn(move || {
                    thread::sleep(REVEAL_DWELL);

                    let still_dwelling = |pointers: &Pointers| {
                        pointers
                            .by
                            .get(&monitor)
                            .is_some_and(|pointer| pointer.inside && pointer.entered == Some(now))
                    };

                    if still_dwelling(&Pointers::read()) {
                        let mut pointers = Pointers::write();

                        if still_dwelling(&pointers) {
                            pointers.part(&monitor);

                            let now = Instant::now();
                            let config = config::get();
                            let pointer = pointers.by.get_mut(&monitor).expect("dwelling found it");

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
                    }
                });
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
        if pointer.grow.at(now) != [0.0] {
            pointer.grow.to(
                [0.0],
                config::scale_animation(SHRINK, config.animation_speed),
                now,
            );
        }

        if !autohide {
            return;
        }

        let monitor = monitor.to_owned();

        // an autohidden Dock waits a moment, so a pointer passing out and back keeps it
        thread::spawn(move || {
            thread::sleep(DELAY);

            let latest = |pointers: &Pointers| {
                pointers
                    .by
                    .get(&monitor)
                    .is_some_and(|pointer| pointer.left == Some(now))
            };

            if latest(&Pointers::read()) {
                let mut pointers = Pointers::write();

                if latest(&pointers) {
                    pointers.part(&monitor);

                    let now = Instant::now();
                    let animation_speed = config::get().animation_speed;
                    let pointer = pointers.by.get_mut(&monitor).expect("latest found it");

                    // going, it never passes the edge and swings back into view
                    pointer.retime(now);
                    pointer.shown.damp(CRITICAL);
                    pointer
                        .shown
                        .to([0.0], config::scale_animation(HIDE, animation_speed), now);
                } else {
                    pointers.quiet();
                }
            }
        });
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

        if !same {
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
        if (same && growing) || !inside {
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
pub(super) fn pointer_at(monitor: &str, mode: Mode, now: Instant) -> Option<(f32, f32)> {
    POINTED
        .locked()
        .get(monitor)
        .map(|entry| (entry.target, entry.spring.at_in(mode, now)[0]))
}

pub(super) fn pointer_moving(monitor: &str, mode: Mode, now: Instant) -> bool {
    POINTED
        .locked()
        .get(monitor)
        .is_some_and(|entry| moving(&entry.spring, mode, now))
}
