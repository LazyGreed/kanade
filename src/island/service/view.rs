use super::*;
use geometry::Edge;

impl DismissDrag {
    fn sample(&mut self, dx: f32, dy: f32, now: Instant) -> [f32; 2] {
        let (toward, across) = match self.edge {
            Edge::Top => (-dy, dx),
            Edge::Bottom => (dy, dx),
            Edge::Left => (-dx, dy),
            Edge::Right => (dx, dy),
        };
        let distance = if toward > across.abs() { toward } else { 0.0 };
        let elapsed = now.saturating_duration_since(self.sampled).as_secs_f32();
        self.velocity = if elapsed > 0.0 {
            (toward - self.distance) / elapsed
        } else {
            0.0
        };
        self.sampled = now;
        self.distance = toward;
        self.aligned = distance > 0.0;
        let travel = (distance - 5.0).max(0.0);
        let shrink = -48.0 * travel / (48.0 + travel);
        match self.edge {
            Edge::Top | Edge::Bottom => [0.0, shrink],
            Edge::Left | Edge::Right => [shrink, 0.0],
        }
    }

    fn commits(&self, now: Instant) -> bool {
        self.aligned
            && (self.distance >= 64.0
                || (self.distance >= 18.0
                    && self.velocity >= 700.0
                    && now.saturating_duration_since(self.sampled) <= Duration::from_millis(80)))
    }
}

impl IslandService {
    pub fn presentation(&self, monitor: &str) -> Presentation {
        self.presentations.get(monitor)
    }

    // for motion outside the island, like the Media Surface's own dissolve
    pub fn timings(&self) -> Timings {
        self.timings
    }

    pub fn timings_on(&self, monitor: &str) -> Timings {
        self.output_timings
            .get(monitor)
            .copied()
            .unwrap_or(self.timings)
    }

    pub fn set_output_timings(&mut self, timings: HashMap<String, Timings>, now: Instant) -> bool {
        if self.output_timings == timings {
            return false;
        }
        self.output_timings = timings;
        self.retime_press(now);
        self.sync(now);
        true
    }

    // the config's timings, at start and on each reload; a motion under way keeps its own
    pub fn retime(&mut self, timings: Timings) {
        let changed_mode = self.timings.motion != timings.motion;
        self.timings = timings;
        let now = Instant::now();
        let changed_layout = !self.isolated && self.preferences(now);

        self.retime_press(now);
        if changed_layout || changed_mode {
            self.sync(now);
        } else {
            self.follow_progress(now);
        }
    }

    fn retime_press(&mut self, now: Instant) {
        let timings = self
            .pressed_on
            .as_deref()
            .map_or(self.timings, |name| self.timings_on(name));
        // a reload across reduced motion puts the swell at rest rather than carrying a target the
        // new mode cannot show, so turning motion on or off never jumps
        if self.press.mode() != timings.motion {
            self.press
                .aim([1.0], timings.for_motion(PRESS), timings.motion, now);
        }
    }

    /*
     * a left press swells the island a little and the release settles it back, on a short
     * critically damped spring. A press already headed where it asks is not written again, since
     * a write wakes every window. Reduced motion never swells
     */
    pub fn set_pressed(&mut self, monitor: &str, pressed: bool, now: Instant) {
        let timings = self.timings_on(monitor);
        if pressed {
            if self.pressed_on.as_deref() == Some(monitor) && self.press.target() == [PRESS_SCALE] {
                return;
            }
            if self.pressed_on.as_deref() != Some(monitor) {
                self.press = Spring::new([1.0], timings.motion);
                self.pressed_on = Some(monitor.to_owned());
            }
            self.press.damp(CRITICAL);
            self.press.aim(
                [PRESS_SCALE],
                timings.for_motion(PRESS),
                timings.motion,
                now,
            );
        } else {
            if self.pressed_on.as_deref() != Some(monitor) || self.press.target() == [1.0] {
                return;
            }
            self.press.damp(CRITICAL);
            self.press
                .aim([1.0], timings.for_motion(PRESS), timings.motion, now);
        }
    }

    pub fn can_dismiss(&self, monitor: &str) -> bool {
        self.expanded(monitor)
            && !self.overview()
            && !self.waits(monitor)
            && !self.presentations.auth_open()
            && self.presentation(monitor) != Presentation::Expanded(Surface::Session)
    }

    pub fn dismissing(&self, monitor: &str) -> bool {
        self.get(monitor).dismiss.is_some()
    }

    pub fn begin_dismiss(&mut self, monitor: &str, visit: u64, now: Instant) {
        if self.visit() != visit || !self.can_dismiss(monitor) {
            return;
        }
        self.claim(now);
        let edge = self.sizes.hang.edge;
        let island = self.island(monitor);
        if island.due.take().is_some() {
            nudge();
        }
        island.dismiss = Some(DismissDrag {
            visit,
            edge,
            distance: 0.0,
            aligned: false,
            sampled: now,
            velocity: 0.0,
        });
    }

    pub fn drag_dismiss(&mut self, monitor: &str, dx: f32, dy: f32, now: Instant) {
        let mode = self.timings_on(monitor).motion;
        let island = self.island(monitor);
        let Some(drag) = &mut island.dismiss else {
            return;
        };
        let offset = drag.sample(dx, dy, now);
        if mode == Mode::Spring {
            island.stretch = Some(Spring::new(offset, mode));
        }
    }

    pub fn end_dismiss(&mut self, monitor: &str, released: bool, now: Instant) {
        let island = self.island(monitor);
        let Some(drag) = island.dismiss.take() else {
            return;
        };
        if let Some(stretch) = &mut island.stretch {
            stretch.damp(CRITICAL);
            stretch.to([0.0; 2], PRESS, now);
        }
        if self.visit() != drag.visit || !self.can_dismiss(monitor) {
            return;
        }
        if released && drag.edge == self.sizes.hang.edge && drag.commits(now) {
            self.input(monitor, Input::Collapse, now);
        } else if !self.inside(monitor) && !self.pinned(monitor) {
            self.island(monitor).due = Some(Due {
                at: now + self.timings.grace,
                input: Input::Collapse,
            });
            nudge();
        }
    }

    pub fn begin_pull(&mut self, monitor: &str) {
        let island = self.island(monitor);
        island.pull = Some(Pull {
            segment: island.segment,
            dragged: false,
            commit: false,
        });
    }

    pub fn pulling(&self, monitor: &str) -> bool {
        self.get(monitor).pull.is_some()
    }

    pub fn pull(&mut self, monitor: &str, dx: f32, dy: f32) {
        let mode = self.timings_on(monitor).motion;
        let Some(island) = self.islands.get_mut(monitor) else {
            return;
        };
        let Some(pull) = &mut island.pull else { return };
        // Once outside tap slop, returning to the origin cancels instead of clicking.
        pull.dragged |= dx.hypot(dy) >= 6.0;
        let down = dy > dx.abs();
        pull.commit = down && dy >= 40.0;
        if pull.dragged && mode == Mode::Spring {
            let distance = if down { (dy - 6.0).max(0.0) } else { 0.0 };
            let stretch = 24.0 * distance / (distance + 32.0);
            island.stretch = Some(Spring::new([0.0, stretch], mode));
        }
    }

    // A missing pull was already cancelled by Escape. Consume its pending release too.
    pub fn end_pull(&mut self, monitor: &str, released: bool, now: Instant) -> bool {
        let island = self.island(monitor);
        let Some(pull) = island.pull.take() else {
            return true;
        };
        if let Some(stretch) = &mut island.stretch
            && stretch.target() != [0.0; 2]
        {
            stretch.to([0.0; 2], PRESS, now);
        }
        if released && pull.commit && !self.expanded(monitor) && !self.overview() {
            self.input(monitor, Input::Click(pull.segment), now);
        }
        pull.dragged
    }

    // the island's press swell now; exactly 1.0, never moving, on other monitors or under reduced motion
    pub fn press_scale(&self, monitor: &str, now: Instant) -> f32 {
        if self.timings_on(monitor).motion == Mode::Reduced
            || self.pressed_on.as_deref() != Some(monitor)
        {
            return 1.0;
        }

        self.press.at(now)[0]
    }

    // false while the press swell still moves on `monitor`, so the view keeps asking for frames
    pub fn press_settled(&self, monitor: &str, now: Instant) -> bool {
        self.timings_on(monitor).motion == Mode::Reduced
            || self.pressed_on.as_deref() != Some(monitor)
            || self.press.settled(now)
    }

    /*
     * the config's largest body and what each output holds of it, where the Island hangs and what
     * the time's Peek holds, at start, on each reload and as outputs change; a body
     * headed for the old ones morphs to the new, a small form standing upright along a side edge
     */
    pub fn resize(
        &mut self,
        (largest, peek): (Shape, TimePeek),
        fits: HashMap<String, Holds>,
        hang: Hang,
        now: Instant,
    ) -> bool {
        let changed = largest != self.sizes.largest
            || peek != self.sizes.peek
            || fits != self.sizes.fits
            || hang != self.sizes.hang;

        if changed {
            self.sizes.largest = largest;
            self.sizes.peek = peek;
            self.sizes.fits = fits;
            self.sizes.hang = hang;
            self.forget_gone(now);
            if !self.output_layouts.is_empty() || !self.output_timings.is_empty() {
                self.sync(now);
            }
            self.retarget(now);
        }

        changed
    }

    pub fn measure_compact(&mut self, mut widths: HashMap<Id, u16>, now: Instant) -> bool {
        // Use the full compact slot for media. Title, transport state and privacy
        // indicators share that space without moving the Split hit boundary.
        widths.retain(|id, _| id.kind() != Kind::Media);
        if self.sizes.compact == widths {
            return false;
        }
        self.sizes.compact = widths;
        self.retarget(now);
        true
    }

    pub fn compact_width(&self, monitor: &str, content: Option<&Content>) -> f32 {
        // A shown form lays out at its own width, even while fading out. Hit testing
        // passes None and always needs the Compact segment width.
        if let Some(content) = content
            && content.presentation == Presentation::Peek
        {
            return geometry::peek_width(content);
        }
        let island = self.get(monitor);
        if let Some(content) = content
            && island
                .content
                .outgoing(0.0)
                .is_some_and(|outgoing| outgoing == content)
            && let Some(width) = island.compact_from
        {
            return width.min(self.sizes.holds(monitor).largest.width);
        }
        self.sizes.compact_width(
            content.unwrap_or_else(|| self.get(monitor).content.target()),
            self.sizes.holds(monitor),
        )
    }

    /*
     * an output that left keeps no island and no raised Surface or pin of its own, so nothing
     * names it again and no state grows with each one plugged in. An AutoExpand on it gives back
     * what it changed first, since its Surface went with the output
     */
    pub(super) fn forget_gone(&mut self, now: Instant) {
        let here = Monitors::read();
        let exists = |monitor: &str| here.has(monitor);

        if self
            .auto
            .as_ref()
            .is_some_and(|auto| !exists(&auto.monitor))
        {
            self.restore(now);
        }

        if self
            .pressed_on
            .as_deref()
            .is_some_and(|monitor| !exists(monitor))
        {
            self.pressed_on = None;
            self.press = Spring::new([1.0], self.timings.motion);
        }

        self.presentations.retain(exists);
        self.islands.retain(|monitor, _| exists(monitor));
    }

    /*
     * how tall a list Surface's content asks its body to be, `fresh` as a new visit opens it and
     * `visit` in the one open now, posted by its sources and key handlers as it changes
     */
    pub fn fit(
        &mut self,
        surface: Surface,
        fresh: f32,
        visit: Option<(u64, f32)>,
        now: Instant,
    ) -> bool {
        let changed = self.sizes.ask(surface, fresh, visit);

        if changed {
            self.retarget(now);
        }

        changed
    }

    // a body headed for a size no longer asked for heads for the new one from where it stands
    pub(super) fn retarget(&mut self, now: Instant) {
        let visit = self.visit();
        let response = self.timings.for_motion(self.timings.expand);

        for (monitor, island) in &mut self.islands {
            let sizes = (&self.sizes, visit, self.sizes.holds(monitor));
            let timings = self
                .output_timings
                .get(monitor)
                .copied()
                .unwrap_or(self.timings);
            reaim(
                island,
                sizes,
                timings,
                timings.for_motion(timings.expand),
                now,
            );
        }

        let sizes = (&self.sizes, visit, self.sizes.holds(""));
        reaim(&mut self.untouched, sizes, self.timings, response, now);
    }

    // the canvas this output's island moves its body in, before the output clamps it
    pub(super) fn canvas(&self, monitor: &str) -> Canvas {
        Canvas::around(self.sizes.largest_on(monitor), self.sizes.hang)
    }

    // the Surfaces whose Module is off, once at start: none of them opens, by click, command or AutoExpand
    pub fn withhold(&mut self, surfaces: &[Surface]) {
        self.presentations.withhold(surfaces);
    }

    // `launcher.style`, at start and on each reload, from a watcher outside this module
    pub fn set_launcher_style(&mut self, style: LauncherStyle) {
        self.presentations.set_launcher_style(style);
    }

    // where the Launcher opens, and while Detached the output and visit it shows on, if any
    pub fn launcher_style(&self) -> LauncherStyle {
        self.presentations.launcher_style()
    }

    pub fn detached_on(&self) -> Option<(&str, u64)> {
        self.presentations.detached_on()
    }

    // the output the Launcher stands on, in either host, if it is open at all
    pub fn open_launcher_on(&self) -> Option<String> {
        self.presentations
            .detached_on()
            .map(|(monitor, _)| monitor.to_owned())
            .or_else(|| {
                self.presentations
                    .expanded()
                    .filter(|&(_, surface)| surface == Surface::Launcher)
                    .map(|(monitor, _)| monitor.to_owned())
            })
    }

    // the tray items there are now; the pointer at Rest shows them, a slot each
    pub fn set_tray(&mut self, count: usize, now: Instant) {
        self.presentations.set_tray(count);
        self.sync(now);
    }

    pub fn tray(&self) -> usize {
        self.presentations.tray()
    }

    // niri's overview is open, so every island rests and passes the pointer through
    pub fn overview(&self) -> bool {
        self.presentations.overview()
    }

    // where FocusedOutput Activities and IPC commands go; every monitor while niri does not say
    pub fn focused(&self, monitor: &str) -> bool {
        self.focused_output
            .as_deref()
            .is_none_or(|focused| focused == monitor)
    }

    // The selected compositor's confirmed, present output; never a navigation fallback.
    pub fn confirmed_output(&self) -> Option<&str> {
        self.confirmed_output.as_deref()
    }

    /*
     * everything niri tells the core, in one update reconciled once, and whether it changed
     * anything. Focus moves the FocusedOutput Activities; the focused island is touched, so every
     * untouched one is unfocused
     */
    pub fn set_niri(
        &mut self,
        focused_output: Option<String>,
        overview: bool,
        now: Instant,
    ) -> bool {
        self.set_compositor(focused_output.clone(), focused_output, overview, now)
    }

    pub fn set_compositor(
        &mut self,
        focused_output: Option<String>,
        confirmed_output: Option<String>,
        overview: bool,
        now: Instant,
    ) -> bool {
        if focused_output == self.focused_output
            && confirmed_output == self.confirmed_output
            && overview == self.presentations.overview()
        {
            return false;
        }

        if let Some(monitor) = &focused_output {
            self.island(monitor);
        }

        // the overview ends every open Surface, so there is nothing to give back once it closes
        if overview && self.auto.take().is_some() {
            nudge();
        }

        let was = self.expanded_on().map(str::to_owned);

        self.focused_output = focused_output;
        self.confirmed_output = confirmed_output;
        self.presentations.set_overview(overview);
        self.sync(now);

        if overview {
            self.settle_focus(was.as_deref(), now);
        }

        true
    }

    // what the Arbiter shows on this island at `now`
    pub fn frame(&self, monitor: &str, now: Instant) -> Frame {
        self.stack(monitor, now, false)
            .select(self.get(monitor).selected.as_ref())
    }

    pub(super) fn stack(&self, monitor: &str, now: Instant, beneath: bool) -> Frame {
        self.arbiter.stack_on(
            now,
            arbiter::Island {
                focused: self.focused(monitor),
            },
            monitor,
            beneath,
        )
    }

    // the Activity registered under `id`, shown or not
    pub fn activity(&self, id: &Id) -> Option<&Activity> {
        self.arbiter.activity(id)
    }

    // every Activity registered, shown or not, in no order
    pub fn activities(&self) -> impl Iterator<Item = &Activity> {
        self.arbiter.activities()
    }

    pub fn dnd(&self) -> bool {
        self.arbiter.dnd()
    }

    // the Surface open on any island; at most one island is Expanded
    pub fn surface(&self) -> Option<Surface> {
        self.presentations.expanded().map(|(_, surface)| surface)
    }

    // what the time's Peek holds on any output, for one not named
    pub fn peek(&self) -> TimePeek {
        self.sizes.peek
    }

    // the monitor of the one Expanded island, if any
    pub fn expanded_on(&self) -> Option<&str> {
        self.presentations.expanded().map(|(monitor, _)| monitor)
    }

    pub fn expanded(&self, monitor: &str) -> bool {
        matches!(self.presentation(monitor), Presentation::Expanded(_))
    }

    /*
     * whether the OSD floats over a Peek, an open Surface, or an active banner rather than ends or
     * displaces it; not over a Peek of the OSD itself. Only a Transient Feedback floats, as the
     * view's own fullscreen guard asks: a Persistent one would float over the Peek for good
     */
    pub fn floats(&self, monitor: &str, frame: &Frame) -> bool {
        let raised = matches!(
            self.presentation(monitor),
            Presentation::Peek | Presentation::Expanded(_)
        );
        let monitor_covered = !self.isolated
            && !self.overview()
            && Monitors::read()
                .all()
                .iter()
                .find(|m| m.name == monitor)
                .is_some_and(monitor_covered);
        let banner_active = !self.isolated && !monitor_covered && banner_active(monitor);

        frame.feedback()
            && matches!(
                frame.primary.as_ref().map(Activity::lifetime),
                Some(Lifetime::Transient(_))
            )
            && (raised || banner_active)
            && self.presentations.peeked(monitor) != frame.primary.as_ref().map(Activity::id)
    }

    // re-syncs islands when Banners change so a waiting Feedback OSD surfaces or suppresses immediately
    pub fn sync_banners(&mut self, now: Instant) -> bool {
        if self
            .arbiter
            .activities()
            .any(|activity| activity.priority() == Priority::Feedback)
        {
            self.sync(now);
            true
        } else {
            false
        }
    }

    // read in the view at the frame's time
    pub fn shape(&self, monitor: &str, now: Instant) -> Shape {
        let mut shape = self.spring(monitor).map_or(
            self.sizes
                .target(Presentation::Rest, 0, self.sizes.holds(monitor)),
            |spring| Shape::from(spring.at(now)),
        );
        if let Some(stretch) = self.get(monitor).stretch {
            let [width, height] = stretch.at(now);
            shape.width += width;
            shape.height += height;
        }
        geometry::bounded(shape, self.canvas(monitor))
    }

    // what shows at `now` and how strongly, at most one of them visible
    pub fn content(&self, monitor: &str, now: Instant) -> [Option<(Content, f32)>; 2] {
        let island = self.get(monitor);

        let progress = island
            .shape
            .as_ref()
            .map_or(1.0, |spring| spring.progress(now));

        island.content.shown(progress)
    }

    pub fn media_peek(&self, monitor: &str, now: Instant) -> Option<&(Id, Track)> {
        let island = self.get(monitor);
        let peek = island.media_peek.as_ref()?;
        (!island.shape.as_ref()?.settled(now)).then_some(peek)
    }

    pub fn surface_offset(&self, monitor: &str, now: Instant) -> f32 {
        let island = self.get(monitor);
        let progress = island.shape.as_ref().map_or(1.0, |body| body.progress(now));
        island
            .content
            .offset(progress, self.timings_on(monitor).motion)
    }

    pub fn arrival(&self, monitor: &str, now: Instant) -> f32 {
        let island = self.get(monitor);
        let progress = island.shape.as_ref().map_or(1.0, |body| body.progress(now));
        island.content.arrival(progress)
    }

    // Raw body velocity for deterministic motion inspection, before canvas bounding.
    pub fn velocity(&self, monitor: &str, now: Instant) -> [f32; 3] {
        self.spring(monitor)
            .map_or([0.0; 3], |body| body.velocity(now))
    }

    pub fn progress(&self, activity: &Activity, now: Instant) -> Option<(f32, bool)> {
        let (serial, amount) = progress_target(activity)?;
        let progress = self
            .progress
            .get(activity.id())
            .and_then(|states| states.iter().find(|progress| progress.serial == serial));
        Some(
            progress.map_or((f32::from(amount) / 1000.0, false), |progress| {
                (
                    (progress.amount.at(now)[0] / 1000.0).clamp(0.0, 1.0),
                    !progress.amount.settled(now),
                )
            }),
        )
    }

    pub(super) fn follow_progress(&mut self, now: Instant) {
        let visible = |id: &Id, serial| {
            std::iter::once(&self.untouched)
                .chain(self.islands.values())
                .any(|island| {
                    let phase = island.shape.as_ref().map_or(1.0, |body| body.progress(now));
                    island.content.outgoing(phase).is_some_and(|content| {
                        [&content.activity, &content.satellite]
                            .into_iter()
                            .flatten()
                            .any(|activity| {
                                activity.id() == id
                                    && progress_target(activity)
                                        .is_some_and(|(start, _)| start == serial)
                            })
                    })
                })
        };
        self.progress.retain(|id, states| {
            states.retain(|progress| {
                self.arbiter.activities().any(|activity| {
                    activity.id() == id
                        && progress_target(activity)
                            .is_some_and(|(serial, _)| serial == progress.serial)
                }) || visible(id, progress.serial)
            });
            !states.is_empty()
        });
        for activity in self.arbiter.activities() {
            let Some((serial, amount)) = progress_target(activity) else {
                continue;
            };
            let target = [f32::from(amount)];
            let states = self.progress.entry(activity.id().clone()).or_default();
            let index = states
                .iter()
                .position(|progress| progress.serial == serial)
                .unwrap_or_else(|| {
                    states.push(Progress {
                        serial,
                        amount: Spring::new(target, self.timings.motion),
                        mode: self.timings.motion,
                    });
                    states.len() - 1
                });
            let progress = &mut states[index];
            if progress.amount.target() != target || progress.mode != self.timings.motion {
                progress.mode = self.timings.motion;
                let response = if self.timings.motion == Mode::Spring {
                    self.timings.expand
                } else {
                    Duration::ZERO
                };
                progress
                    .amount
                    .aim(target, response, self.timings.motion, now);
            }
        }
    }

    /*
     * the track the content shows dissolving to the current one; the view checks it is the one it
     * draws, since a Crossfade fading a Media Activity out has already moved on from it
     */
    pub fn track(&self, monitor: &str) -> Option<&Dissolve<Track>> {
        self.get(monitor).track.as_ref()
    }

    // false while the view has to keep asking for frames
    pub fn settled(&self, monitor: &str, now: Instant) -> bool {
        let island = self.get(monitor);

        island
            .shape
            .as_ref()
            .is_none_or(|spring| spring.settled(now))
            && island.stretch.is_none_or(|stretch| stretch.settled(now))
            && island.track.as_ref().is_none_or(|track| track.settled(now))
            && island.satellites.settled(now)
            && island.swap.as_ref().is_none_or(|swap| swap.settled(now))
    }

    // how far a Split's segments still are from where they now stand, 1 where they traded places
    pub fn swap(&self, monitor: &str, now: Instant) -> f32 {
        self.get(monitor)
            .swap
            .as_ref()
            .map_or(0.0, |swap| swap.at(now)[0])
    }

    pub fn segment(&self, monitor: &str) -> Segment {
        self.get(monitor).segment
    }

    // The wheel belongs to the stack before the view's speaker shortcut.
    pub fn pointed(&self, monitor: &str) -> Option<&Id> {
        if self.get(monitor).can_browse {
            return None;
        }
        self.presentations.under(monitor, self.segment(monitor))
    }

    pub fn satellites(&self, monitor: &str) -> &Satellites {
        &self.get(monitor).satellites
    }

    pub fn armed(&self, monitor: &str) -> bool {
        self.get(monitor).armed
    }

    pub fn inside(&self, monitor: &str) -> bool {
        self.get(monitor).inside
    }

    pub fn under(&self, monitor: &str) -> Option<Shape> {
        self.get(monitor).under
    }

    // the pointer moved to `x`, `y` in the canvas; over the body the island heads for, it lets go of the small form it was under
    pub fn moved(&mut self, monitor: &str, x: f32, y: f32, canvas: Canvas) {
        let hang = self.sizes.hang;
        let Some(spring) = self.spring(monitor) else {
            return;
        };
        let target = geometry::bounded(Shape::from(spring.target()), canvas);
        let area = geometry::input_area(geometry::body(target, hang, canvas), canvas);

        if area.holds(x, y) {
            self.island(monitor).under = None;
        }
    }

    // the earliest moment some island or the Arbiter changes on its own
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.islands
            .values()
            .filter_map(|island| island.due.map(|due| due.at))
            .chain(self.arbiter.deadline())
            .chain(self.auto.as_ref().map(|auto| auto.until))
            .min()
    }

    // deadline, or a collapse whose Surface has faded and whose freed heap can be trimmed
    pub(super) fn next_wake(&self) -> Option<Instant> {
        self.deadline()
            .into_iter()
            .chain(self.untouched.release_at)
            .chain(self.untouched.restore.map(|restore| restore.at))
            .chain(self.islands.values().filter_map(|island| island.release_at))
            .chain(
                self.islands
                    .values()
                    .filter_map(|island| island.restore.map(|restore| restore.at)),
            )
            .chain(self.untouched.shape.as_ref().and_then(Body::next_due))
            .chain(self.untouched.departure_at)
            .chain(
                self.islands
                    .values()
                    .filter_map(|island| island.departure_at),
            )
            .chain(
                self.islands
                    .values()
                    .filter_map(|island| island.shape.as_ref().and_then(Body::next_due)),
            )
            .min()
    }

    // where the body is going while it moves, None once it rests
    pub fn heading(&self, monitor: &str, now: Instant) -> Option<Shape> {
        self.spring(monitor)
            .filter(|spring| !spring.settled(now))
            .map(|spring| geometry::bounded(Shape::from(spring.target()), self.canvas(monitor)))
    }

    pub(super) fn spring(&self, monitor: &str) -> Option<&Body> {
        self.get(monitor).shape.as_ref()
    }

    // right clicked to stay open after the pointer leaves
    pub fn pinned(&self, monitor: &str) -> bool {
        self.presentations.pinned(monitor)
    }

    /*
     * the Surface open in this visit waits for the user, as `kanade dmenu` does and the first-start
     * tour: it stays open until the user answers, with Escape, a choice or another
     * Surface, however long they take
     */
    pub fn wait(&mut self, monitor: &str) {
        let visit = self.visit();
        let island = self.island(monitor);
        island.waits = Some(visit);

        if island.due.take().is_some() {
            nudge();
        }
    }

    pub(super) fn waits(&self, monitor: &str) -> bool {
        self.get(monitor).waits == Some(self.visit())
    }

    // opened without a press, so it holds the keyboard until it collapses
    pub fn held(&self, monitor: &str) -> bool {
        self.get(monitor).held
    }

    // this opening of a Surface, see `Presentations::visit`
    pub fn visit(&self) -> u64 {
        self.presentations.visit()
    }

    pub fn focus_files(&mut self, monitor: &str, visit: u64) {
        if self.visit() == visit
            && self.presentation(monitor) == Presentation::Expanded(Surface::Files)
        {
            self.island(monitor).files_focus = Some(visit);
        }
    }

    /*
     * OnDemand focuses only on a press, so it must be on before the press that expands.
     * Exclusive would keep the keyboard from overlays opened later (niri gives it to the first
     * mapped exclusive surface), so only an island opened without a press holds it
     */
    pub fn keyboard(&self, monitor: &str) -> Keyboard {
        // Exclusive cancels an incoming GTK drag. During a drag Wayland sends data offers
        // instead of pointer enters to both the island and its full-output backdrop.
        let awaiting_pointer = self.presentation(monitor) == Presentation::Expanded(Surface::Files)
            && !self.inside(monitor)
            && self.get(monitor).files_focus != Some(self.visit());
        if self.held(monitor) && !awaiting_pointer {
            Keyboard::Exclusive
        } else if self.expanded(monitor) || self.armed(monitor) || self.pulling(monitor) {
            Keyboard::OnDemand
        } else {
            Keyboard::None
        }
    }
}

#[cfg(test)]
mod dismiss_tests {
    use super::*;

    #[test]
    fn resistance_and_release_follow_each_edge() {
        let start = Instant::now();
        for (edge, dx, dy) in [
            (Edge::Top, 0., -1.),
            (Edge::Bottom, 0., 1.),
            (Edge::Left, -1., 0.),
            (Edge::Right, 1., 0.),
        ] {
            let mut drag = DismissDrag {
                visit: 1,
                edge,
                distance: 0.,
                aligned: false,
                sampled: start,
                velocity: 0.,
            };
            let at = |ms| start + Duration::from_millis(ms);
            let [x, y] = drag.sample(dx * 24., dy * 24., at(20));
            assert!(x + y < 0. && x + y > -24.);
            assert_eq!((x * dy, y * dx), (0., 0.));
            assert!(drag.commits(at(25)));
            assert!(!drag.commits(at(110)));
            let [x, y] = drag.sample(dx * 180., dy * 180., at(600));
            assert!(x + y > -48.);
            assert!(drag.commits(at(900)));
            drag.sample(dx * 25., dy * 25., at(920));
            assert!(!drag.commits(at(925)));
            for (x, y) in [
                (-dx * 90., -dy * 90.),
                (dx * 70. + dy * 100., dy * 70. + dx * 100.),
                (dx * 4., dy * 4.),
            ] {
                assert_eq!(drag.sample(x, y, at(950)), [0.; 2]);
                assert!(!drag.commits(at(951)));
            }
        }
    }

    #[test]
    fn dismiss_cancellation_preserves_the_visit_and_springs_back() {
        let mut service = IslandService::new();
        let monitor = "eDP-1";
        let start = Instant::now();
        service.hover(monitor, true, true, start);
        service.open(monitor, Surface::Controls, start);
        let now = start + Duration::from_secs(1);
        let visit = service.visit();
        let before = service.shape(monitor, now);
        let keyboard = service.keyboard(monitor);
        service.begin_dismiss(monitor, visit, now);
        service.drag_dismiss(monitor, 0., -90., now);
        let during = service.shape(monitor, now);
        assert!(during.height < before.height);
        service.end_dismiss(monitor, false, now);
        service.end_dismiss(monitor, true, now);
        assert_eq!(service.shape(monitor, now), during);
        assert_eq!(service.shape(monitor, now + Duration::from_secs(1)), before);
        assert_eq!(service.visit(), visit);
        assert_eq!(service.keyboard(monitor), keyboard);
        assert!(service.expanded(monitor));
    }

    #[test]
    fn reduced_dismiss_tracks_no_motion_and_cannot_close_another_visit() {
        let mut service = IslandService::new();
        let monitor = "eDP-1";
        let now = Instant::now();
        service.retime(Timings {
            motion: Mode::Reduced,
            ..Timings::default()
        });
        service.open(monitor, Surface::Controls, now);
        let before = service.shape(monitor, now);
        service.begin_dismiss(monitor, service.visit(), now);
        service.drag_dismiss(monitor, 0., -90., now);
        assert_eq!(service.shape(monitor, now), before);
        service.open(monitor, Surface::Calendar, now);
        service.end_dismiss(monitor, true, now);
        assert_eq!(service.surface(), Some(Surface::Calendar));
        service.begin_dismiss(monitor, service.visit(), now);
        service.drag_dismiss(monitor, 0., -90., now);
        service.end_dismiss(monitor, true, now);
        assert!(!service.expanded(monitor));
        for surface in [Surface::Session, Surface::Welcome, Surface::Auth] {
            service.open(monitor, surface, now);
            service.begin_dismiss(monitor, service.visit(), now);
            assert!(!service.dismissing(monitor));
        }
    }
}
