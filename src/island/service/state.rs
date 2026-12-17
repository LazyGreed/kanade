use super::*;

type CardOrder = (usize, Vec<(Id, Option<u32>)>);

fn activity_layout(layout: &'static str, frame: &Frame) -> &'static str {
    let ongoing = frame
        .primary
        .as_ref()
        .filter(|a| Frame::browsable(a))
        .map(Activity::kind);
    match (layout, ongoing) {
        ("media", Some(Kind::Media)) | ("timers", Some(Kind::Timer)) => "expanded",
        ("media" | "timers", _) => "auto",
        _ => layout,
    }
}

impl IslandService {
    /*
     * a Preempt Activity arriving collapses the open Surface it shows on, an
     * existing one turned Preempt included, unless that is its own Surface; a repost of one already
     * up does not, so a Surface reopened over it stays. A pending AutoExpand gives the islands back
     * first. An AutoExpand one arriving opens its own Surface, as `auto_expand`
     */
    pub fn post(&mut self, activity: Activity, now: Instant) {
        let scope = activity.scope();
        let global = scope == Scope::Global;
        let priority = activity.priority();
        let id = activity.id().clone();
        let kind = activity.kind();

        let up = self.arbiter.interrupt(&id, now);
        let arrives = activity.interrupt() == Interrupt::Preempt && up != Some(Interrupt::Preempt);
        let expands = match activity.interrupt() {
            Interrupt::AutoExpand(duration) if !matches!(up, Some(Interrupt::AutoExpand(_))) => {
                Some(duration)
            }
            _ => None,
        };

        self.change(|arbiter| arbiter.post(activity, now));

        // Output-only notices are satellites. DND may have dropped a toast entirely.
        if (!arrives && expands.is_none()) || scope == Scope::Output || !self.arbiter.contains(&id)
        {
            self.sync(now);
            return;
        }

        // Check beneath transient feedback so a volume key cannot mask the alert.
        if priority < Priority::Critical
            && let Some(monitor) = self
                .focused_output
                .as_deref()
                .or_else(|| self.expanded_on())
            && self
                .stack(monitor, now, true)
                .primary
                .is_some_and(|a| a.priority() == Priority::Critical)
        {
            self.sync(now);
            return;
        }

        // the islands go back first, so it preempts what it would have without the AutoExpand
        if arrives {
            self.restore(now);
        }

        // its own Surface already shows it, so stays
        let open = self
            .presentations
            .expanded()
            .filter(|(_, surface)| Surface::own(kind) != Some(*surface))
            .map(|(monitor, _)| monitor.to_owned());

        match open {
            Some(monitor) if arrives && (global || self.focused(&monitor)) => {
                self.give(&monitor, Input::Preempt, now);
            }
            _ => self.sync(now),
        }

        if let Some(duration) = expands {
            self.auto_expand(kind, duration, now);
        }
    }

    /*
     * opens the Kind's own Surface on the focused island for `duration`, then gives every island
     * it changed back what it showed. Another arriving meanwhile keeps the first's prior and
     * takes its own duration; nothing opens while the overview is or with no island to open on
     */
    pub(super) fn auto_expand(&mut self, kind: Kind, duration: Duration, now: Instant) {
        let Some(surface) = Surface::own(kind) else {
            return;
        };
        let Some(monitor) = self
            .focused_output
            .clone()
            .or_else(|| self.expanded_on().map(str::to_owned))
        else {
            return;
        };

        self.island(&monitor);

        let was = self.expanded_on().map(str::to_owned);
        let Some(prior) = self.presentations.auto_expand(&monitor, surface) else {
            return;
        };

        let (prior, mut held) = match self.auto.take() {
            Some(auto) => (auto.prior.and(prior), auto.held),
            None => (prior, Vec::new()),
        };

        // nobody opened it, so it waits for nothing and holds no keyboard until it gives back
        for name in prior.monitors() {
            let island = self.island(name);

            if island.held && !held.iter().any(|other| other == name) {
                held.push(name.to_owned());
            }
            island.held = false;
            island.due = None;
        }

        self.auto = Some(Auto {
            monitor,
            until: now + duration,
            prior,
            held,
        });
        nudge();

        self.sync(now);
        self.settle_focus(was.as_deref(), now);
    }

    /*
     * the AutoExpand's time ran out: every island it changed shows what it did before, and waits
     * as it would have, holding the keyboard again or collapsing after the grace with nobody on it
     */
    pub(super) fn restore(&mut self, now: Instant) {
        let was = self.expanded_on().map(str::to_owned);
        let Some(auto) = self.auto.take() else {
            return;
        };
        let monitors: Vec<String> = auto.prior.monitors().map(str::to_owned).collect();

        self.presentations.restore(auto.prior);

        for monitor in monitors {
            let presentation = self.presentation(&monitor);
            let pinned = self.pinned(&monitor);
            let grace = self.timings.grace;
            let was_held = auto.held.contains(&monitor);
            let island = self.island(&monitor);

            let expanded = matches!(presentation, Presentation::Expanded(_));
            island.held = was_held && expanded;

            island.due = match presentation {
                _ if island.inside || pinned => None,
                Presentation::Peek => Some((grace, Input::Unhover)),
                Presentation::Expanded(_) if island.held => Some((HOLD, Input::Collapse)),
                Presentation::Expanded(_) => Some((grace, Input::Collapse)),
                _ => None,
            }
            .map(|(delay, input)| Due {
                at: now + delay,
                input,
            });
        }

        nudge();
        self.sync(now);
        self.settle_focus(was.as_deref(), now);
    }

    /*
     * the user acted on the islands, so their choice owns them: a pending AutoExpand gives nothing
     * back, and its Surface waits like one the user opened, collapsing after the grace with nobody on it
     */
    pub fn claim(&mut self, now: Instant) {
        let Some(auto) = self.auto.take() else {
            return;
        };
        let expanded = self.expanded(&auto.monitor) && !self.pinned(&auto.monitor);
        let grace = self.timings.grace;
        let island = self.island(&auto.monitor);

        if expanded && !island.inside && island.due.is_none() {
            island.due = Some(Due {
                at: now + grace,
                input: Input::Collapse,
            });
        }

        nudge();
    }

    // an AutoExpand's Surface is open until it gives the islands back, so a click claims it
    pub fn auto(&self) -> bool {
        self.auto.is_some()
    }

    pub fn withdraw(&mut self, id: &Id, now: Instant) {
        self.change(|arbiter| {
            arbiter.withdraw(id, now);
        });
        self.sync(now);
    }

    pub fn set_dnd(&mut self, dnd: bool, now: Instant) {
        let was = self.dnd();
        self.change(|arbiter| arbiter.set_dnd(dnd, now));
        self.sync(now);
        if was != self.dnd() {
            self.cue(Cue::Toggle);
        }
    }

    fn active_surface(&self) -> Option<Surface> {
        self.surface()
            .or_else(|| self.detached_on().map(|_| Surface::Launcher))
    }

    // changes the Arbiter, telling listen() when that moves its deadline
    pub(super) fn change(&mut self, change: impl FnOnce(&mut Arbiter)) {
        let before = self.arbiter.deadline();

        change(&mut self.arbiter);

        if self.arbiter.deadline() != before {
            nudge();
        }
    }

    /*
     * what an IPC command does, decided on a read so a call that changes nothing never writes.
     * It goes to the focused output; without niri every monitor counts as focused, so it goes to
     * the open island, and with none open there is nowhere to open
     */
    pub fn resolve(&self, command: Command) -> Result<Option<Effect>, NoFocus> {
        /*
         * the detached Launcher is no island's Surface, but a window of its own on an output, and
         * an IPC close or toggle reaches it the same way
         */
        let open = self.presentations.expanded().or_else(|| {
            self.presentations
                .detached_on()
                .map(|(monitor, _)| (monitor, Surface::Launcher))
        });

        // an island open on another output is not the focused one's to close
        let focused = open.filter(|&(monitor, _)| self.focused(monitor));
        let collapse = || Ok(focused.map(|(monitor, _)| Effect::Collapse(monitor.to_owned())));

        let surface = match command {
            // Activities and DND reach the Arbiter whatever the islands show
            Command::Post(activity) => return Ok(Some(Effect::Post(activity))),
            Command::Withdraw(id) => {
                return Ok(self.arbiter.contains(&id).then_some(Effect::Withdraw(id)));
            }
            Command::ToggleDnd => return Ok(Some(Effect::Dnd(!self.dnd()))),
            Command::SetDnd(dnd) => return Ok((dnd != self.dnd()).then_some(Effect::Dnd(dnd))),

            // nothing is open or opens while the overview is, nor while Auth owns the Island
            _ if self.overview() || self.surface() == Some(Surface::Auth) => return Ok(None),

            Command::Collapse => return collapse(),

            // a hold of the Peek a hover would show; an open Surface or a pointer Peek is left as it is
            Command::PeekDown | Command::PeekUp => {
                let fallback;
                let monitor = match self.focused_output.as_deref() {
                    Some(m) => m,
                    None => {
                        fallback = fallback_output();
                        match fallback.as_deref() {
                            Some(m) => m,
                            None => return Err(NoFocus),
                        }
                    }
                };
                let down = matches!(command, Command::PeekDown);
                let changes = match down {
                    true => self.presentations.can_hold(monitor),
                    false => {
                        self.presentations.holding(monitor)
                            || self
                                .auto
                                .as_ref()
                                .is_some_and(|auto| auto.prior.holds(monitor))
                    }
                };

                return Ok(changes.then(|| Effect::Peek(monitor.to_owned(), down)));
            }

            Command::Close(surface) | Command::Toggle(surface)
                if focused.is_some_and(|(_, shown)| shown == surface) =>
            {
                return collapse();
            }

            // shows another Surface, or none
            Command::Close(_) => return Ok(None),

            // its Module is off, so it opens nowhere and takes nothing over
            Command::Open(surface) | Command::Toggle(surface)
                if !self.presentations.offers(surface) =>
            {
                return Ok(None);
            }

            Command::Open(surface) | Command::Toggle(surface) => surface,
        };

        let fallback;
        let monitor = match self
            .focused_output
            .as_deref()
            .or(open.map(|(monitor, _)| monitor))
        {
            Some(monitor) => monitor,
            None => {
                fallback = fallback_output();
                match fallback.as_deref() {
                    Some(m) => m,
                    None => return Err(NoFocus),
                }
            }
        };

        // opening the Surface already showing still restarts the hold, which a pointer on it has none of
        if self.presentation(monitor) == Presentation::Expanded(surface)
            && self.inside(monitor)
            && self.auto.is_none()
        {
            return Ok(None);
        }

        Ok(Some(Effect::Open(monitor.to_owned(), surface)))
    }

    pub fn apply(&mut self, effect: Effect, now: Instant) {
        match effect {
            Effect::Open(monitor, surface) => self.open(&monitor, surface, now),
            Effect::Collapse(monitor) => self.input(&monitor, Input::Collapse, now),
            Effect::Peek(monitor, down) => {
                if !down && let Some(auto) = &mut self.auto {
                    Presentations::clear_held_in_prior(&mut auto.prior, &monitor);
                }
                self.input(
                    &monitor,
                    if down { Input::Hold } else { Input::Release },
                    now,
                );
            }
            Effect::Post(activity) => self.post(activity, now),
            Effect::Withdraw(id) => self.withdraw(&id, now),
            Effect::Dnd(dnd) => self.set_dnd(dnd, now),
        }
    }

    // expands without a press, so the island holds the keyboard to still get Escape, for a while
    pub fn open(&mut self, monitor: &str, surface: Surface, now: Instant) {
        if surface != Surface::Auth && self.presentations.auth_open() {
            return;
        }

        /*
         * the detached Launcher is a window of its own: opening it ends what the island showed,
         * with the keyboard it held, so no island stays Expanded behind it and its HOLD expiry
         * cannot collapse the Launcher instead of itself
         */
        if surface == Surface::Launcher
            && self.presentations.launcher_style() == LauncherStyle::Detached
        {
            let open = self.presentations.expanded().map(|(_, surface)| surface);

            if let Some(open) = open {
                self.close_expanded(open, now);
            }
        }

        self.input(monitor, Input::Open(surface), now);

        // nothing opens while the overview is, and a hold without a Surface would starve the keyboard
        let expanded = self.expanded(monitor);

        /*
         * the first-start tour waits for the user and takes no keyboard: it opens over a
         * start with a window focused, where typing has to reach that window, and it stays until the
         * user closes it rather than for the hold
         */
        if surface == Surface::Welcome {
            let island = self.island(monitor);
            island.held = false;

            if island.due.take().is_some() {
                nudge();
            }

            // the visit it just opened, which the user's press then ends
            if expanded {
                self.wait(monitor);
            }

            return;
        }

        /*
         * polkit's prompt waits for an answer nothing else on screen can give, so it
         * holds the keyboard the password is typed with and stays until it is answered, cancelled, or
         * the session locks, rather than for the hold
         */
        if surface == Surface::Auth {
            self.island(monitor).held = expanded;

            if expanded {
                self.wait(monitor);
            }

            return;
        }

        let island = self.island(monitor);
        island.held = expanded;

        // a pointer already on it collapses after the grace once it leaves instead
        if expanded && !island.inside {
            island.due = Some(Due {
                at: now + HOLD,
                input: Input::Collapse,
            });
            nudge();
        }
    }

    /*
     * a key the open Surface consumed: someone is using it, so a held island the pointer is not on
     * waits the whole hold again. Keys it ignores never get here, so they still do not extend it
     */
    pub fn attend(&mut self, monitor: &str, now: Instant) {
        self.claim(now);

        let island = self.island(monitor);

        if island.held
            && !island.inside
            && island.due.is_some_and(|due| due.input == Input::Collapse)
        {
            island.due = Some(Due {
                at: now + HOLD,
                input: Input::Collapse,
            });
            nudge();
        }
    }

    /*
     * collapses `surface` where it is open, as a Preempt would: the islands go back first if a
     * pending AutoExpand would give it back, and a pending AutoExpand is not taken over
     */
    pub fn displace(&mut self, surface: Surface, now: Instant) {
        if self
            .auto
            .as_ref()
            .is_some_and(|auto| auto.prior.opens(surface))
        {
            self.restore(now);
        }

        self.close_expanded(surface, now);
    }

    // the user's input, or an IPC command, which takes a pending AutoExpand over
    pub fn input(&mut self, monitor: &str, input: Input, now: Instant) {
        if let Input::Wheel(lines) = input {
            self.browse(monitor, lines, now);
            return;
        }
        if input.claims() {
            self.claim(now);
        }

        self.give(monitor, input, now);
    }

    /*
     * collapses `surface` only while it is still the one opened in `visit`, in this one write, so
     * work that ends after its Surface closed never collapses the next one
     */
    pub fn finish(&mut self, monitor: &str, visit: u64, surface: Surface, now: Instant) {
        // the detached Launcher is no island's Surface, so its own visit ends it
        let detached = surface == Surface::Launcher
            && self.presentations.detached_on() == Some((monitor, visit));

        if detached
            || self.visit() == visit
                && self.presentation(monitor) == Presentation::Expanded(surface)
        {
            if surface == Surface::Auth {
                self.claim(now);
                self.close_expanded(surface, now);
            } else {
                self.input(monitor, Input::Collapse, now);
            }
        }
    }

    pub(super) fn close_expanded(&mut self, surface: Surface, now: Instant) {
        let was = self.expanded_on().map(str::to_owned);
        let Some(monitor) = self.presentations.close_surface(surface) else {
            return;
        };

        let island = self.island(&monitor);
        island.held = false;
        if island.due.take().is_some() {
            nudge();
        }
        self.sync(now);
        self.settle_focus(was.as_deref(), now);
    }

    fn browse(&mut self, monitor: &str, lines: f32, now: Instant) {
        if !self.wheel
            || !lines.is_finite()
            || !self.get(monitor).can_browse
            || self.overview()
            || self.expanded(monitor)
            || self.presentations.auth_open()
        {
            return;
        }
        let island = self.island(monitor);
        island.scroll += lines.clamp(-1.0, 1.0);
        if island.scroll.abs() < 1.0 {
            return;
        }
        let backwards = island.scroll < 0.0;
        island.scroll -= island.scroll.signum();

        let (current, cards) = self.card_order(monitor, now);
        if cards.len() >= 2 {
            let step = if backwards { cards.len() - 1 } else { 1 };
            self.select_activity(monitor, &cards[(current + step) % cards.len()].0, now);
        }
    }

    // Keep the live job generation so a replacement under the same ID cancels a drag.
    pub fn card_order(&self, monitor: &str, now: Instant) -> CardOrder {
        if !self.get(monitor).can_browse
            || self.overview()
            || self.expanded(monitor)
            || self.presentations.auth_open()
        {
            return (0, Vec::new());
        }
        // Walk the original ranking, including overflow. Rotating the already
        // selected frame would bounce between the top two on every scroll.
        let mut stack = self.stack(monitor, now, false);
        if self.floats(monitor, &stack) {
            stack = self.stack(monitor, now, true);
        }
        let ids: Vec<_> = stack
            .primary
            .iter()
            .chain(&stack.satellites)
            .filter(|a| Frame::browsable(a))
            .map(|a| {
                (
                    a.id().clone(),
                    match a.detail() {
                        Detail::Live(job) => Some(job.serial),
                        _ => None,
                    },
                )
            })
            .collect();
        if ids.len() < 2 || !stack.primary.as_ref().is_some_and(Frame::browsable) {
            return (0, Vec::new());
        }
        let current = self
            .get(monitor)
            .content
            .target()
            .activity
            .as_ref()
            .map(Activity::id);
        let index = ids
            .iter()
            .position(|(id, _)| Some(id) == current)
            .unwrap_or(0);
        (index, ids)
    }

    pub fn release_card(&mut self, monitor: &str, order: &CardOrder, index: usize, now: Instant) {
        if let Some((id, _)) = order.1.get(index)
            && index != order.0
            && &self.card_order(monitor, now) == order
        {
            self.select_activity(monitor, id, now);
        }
    }

    pub fn reveal_overflow(&mut self, monitor: &str, now: Instant) {
        if self.overview() || self.expanded(monitor) || self.presentations.auth_open() {
            return;
        }
        let mut stack = self.stack(monitor, now, false);
        if self.floats(monitor, &stack) {
            stack = self.stack(monitor, now, true);
        }
        if !stack.primary.as_ref().is_some_and(Frame::browsable) {
            return;
        }
        let selected = self.get(monitor).selected.as_ref();
        let visible = stack.clone().select(selected);
        let entries = &stack.satellites;
        // Continue past the selected entry so repeated clicks reach every hidden activity.
        let start = entries
            .iter()
            .position(|a| Some(a.id()) == selected)
            .map_or(0, |i| i + 1);
        if let Some(next) = entries[start..].iter().chain(&entries[..start]).find(|a| {
            Frame::browsable(a)
                && Some(a.id()) != selected
                && !visible.satellites.iter().any(|shown| shown.id() == a.id())
        }) {
            self.select_activity(monitor, next.id(), now);
        }
    }

    pub fn reveal_satellite(&mut self, monitor: &str, id: &Id, now: Instant) {
        if self.overview() || self.expanded(monitor) || self.presentations.auth_open() {
            return;
        }
        if self.frame(monitor, now).can_reveal(Some(id)) {
            self.select_activity(monitor, id, now);
        }
    }

    fn select_activity(&mut self, monitor: &str, next: &Id, now: Instant) {
        self.presentations.browse(monitor, next);
        let island = self.island(monitor);
        island.selected = Some(next.clone());
        if let Some(due) = &mut island.due
            && matches!(due.input, Input::Hover(_))
        {
            due.input = Input::Hover(Segment::Primary);
        }
        self.sync(now);
    }

    // an input to the Presentation, the user's or one the island gives itself
    pub(super) fn give(&mut self, monitor: &str, input: Input, now: Instant) {
        // touched before the Presentation is, so sync gives it its own Frame from now on
        let island = self.island(monitor);

        // Wheel input was handled separately and leaves hover and grace deadlines intact.
        if input.decides() && island.due.take().is_some() {
            nudge();
        }

        let was = self.expanded_on().map(str::to_owned);
        let before = self.active_surface();
        let pinned = self.pinned(monitor);
        self.presentations.input(monitor, input);
        let after = self.active_surface();
        if before != after {
            self.cue(if after.is_some() {
                Cue::Open
            } else {
                Cue::Close
            });
        } else if pinned != self.pinned(monitor) {
            self.cue(Cue::Toggle);
        }

        /*
         * a pinned island stays open with nobody on it, so it waits for nothing and gives back a
         * held keyboard: holding it unattended would starve every other window
         */
        if self.presentations.pinned(monitor)
            && self.presentations.get(monitor) != Presentation::Expanded(Surface::Auth)
        {
            let island = self.island(monitor);
            island.held = false;

            if island.due.take().is_some() {
                nudge();
            }
        }

        self.sync(now);
        self.settle_focus(was.as_deref(), now);
    }

    /*
     * every island follows its Frame and its Presentation, since a post reaches many islands and
     * opening one collapses any other. The primary of a Presentation is the Frame's
     */
    pub(super) fn sync(&mut self, now: Instant) {
        // Scope::Output is dropped from the shared untouched frame (`frame` passes ""). Name the
        // output first, or that island never gets the notice and a later hover clones the empty state.
        let outputs: Vec<String> = self
            .arbiter
            .activities()
            .filter_map(Activity::output)
            .chain(
                self.output_layouts
                    .keys()
                    .chain(self.output_timings.keys())
                    .filter(|name| self.sizes.fits.contains_key(*name))
                    .map(String::as_str),
            )
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();

        for output in &outputs {
            self.island(output);
        }

        for island in self.islands.values_mut() {
            if island
                .selected
                .as_ref()
                .is_some_and(|id| !self.arbiter.activity(id).is_some_and(Frame::browsable))
            {
                island.selected = None;
            }
        }

        let browsable = |frame: &Frame| {
            frame.primary.as_ref().is_some_and(Frame::browsable)
                && frame.satellites.iter().any(Frame::browsable)
        };
        let shared = arbiter::Island {
            focused: self.focused_output.is_none(),
        };
        let mut untouched = self.arbiter.frame(now, shared);
        if self.presentations.untouched() == Presentation::Peek
            && untouched.feedback()
            && matches!(
                untouched.primary.as_ref().map(Activity::lifetime),
                Some(Lifetime::Transient(_))
            )
        {
            untouched = self.arbiter.stack_on(now, shared, "", true).select(None);
        }
        self.untouched.can_browse = browsable(&untouched);
        let untouched_satellite = untouched.satellites.first().cloned();

        self.presentations
            .set_frame(None, &untouched, activity_layout(self.layout, &untouched));

        let frames: Vec<_> = self
            .islands
            .keys()
            .map(|monitor| {
                let mut frame = self.stack(monitor, now, false);

                // a Peek or a Surface stays open, the OSD floating over it (`view::hud`)
                if self.floats(monitor, &frame) {
                    frame = self.stack(monitor, now, true);
                }

                let can_browse = browsable(&frame);
                let frame = frame.select(self.get(monitor).selected.as_ref());
                (monitor.clone(), frame, can_browse)
            })
            .collect();

        for (monitor, frame, _) in &frames {
            let layout = self
                .output_layouts
                .get(monitor)
                .copied()
                .unwrap_or(self.layout);
            self.presentations
                .set_frame(Some(monitor), frame, activity_layout(layout, frame));
        }

        /*
         * the top Satellite is a segment of the body while it is Split; a Peek shows one Activity
         * alone, so the top Satellite is a dot beside it, unless it is the one peeked
         */
        let marks = |frame: &Frame, presentation, peeked: Option<&Id>| {
            if matches!(presentation, Presentation::Expanded(_)) {
                return Vec::new();
            }
            let segment = matches!(presentation, Presentation::Split)
                || peeked.is_some() && peeked == frame.satellites.first().map(Activity::id);

            Mark::of(frame, segment)
        };

        let presentation = self.presentations.untouched();
        follow(
            &mut self.untouched,
            Content::new(
                presentation,
                untouched.primary.clone(),
                untouched_satellite,
                untouched.primary.as_ref().map(Activity::id),
            ),
            marks(&untouched, presentation, None),
            self.timings,
            (
                &self.sizes,
                self.presentations.visit(),
                self.sizes.holds(""),
            ),
            now,
        );

        for (monitor, frame, can_browse) in frames {
            let satellite = frame.satellites.first().cloned();
            let presentation = self.presentations.get(&monitor);
            let peeked = self.presentations.peeked(&monitor);
            let marks = marks(&frame, presentation, peeked);
            let content = Content::new(presentation, frame.primary, satellite, peeked);

            let timings = self.timings_on(&monitor);
            if let Some(island) = self.islands.get_mut(&monitor) {
                if island.dismiss.as_ref().is_some_and(|drag| {
                    drag.visit != self.presentations.visit()
                        || !matches!(presentation, Presentation::Expanded(_))
                }) {
                    island.dismiss = None;
                    island.stretch = None;
                }
                island.can_browse = can_browse;
                if !can_browse {
                    island.scroll = 0.0;
                }
                let holds = self.sizes.holds(&monitor);
                let sizes = (&self.sizes, self.presentations.visit(), holds);
                follow(island, content, marks, timings, sizes, now);
            }
        }
        self.follow_progress(now);
    }

    pub(super) fn get(&self, monitor: &str) -> &Island {
        self.islands.get(monitor).unwrap_or(&self.untouched)
    }

    pub fn set_armed(&mut self, monitor: &str, armed: bool) {
        self.island(monitor).armed = armed;
    }

    // the pointer moved over `segment`; a Peek still due peeks the one it is over when it falls due
    pub fn set_segment(&mut self, monitor: &str, segment: Segment) {
        let island = self.island(monitor);

        island.segment = segment;

        if let Some(due) = &mut island.due
            && let Input::Hover(_) = due.input
        {
            due.input = Input::Hover(segment);
        }
    }

    /*
     * entering arms input and leaving disarms the keyboard; in, a Compact island may peek or a Rest
     * one show the Tray, and out, unpinned Peeks and Surfaces collapse after grace. each edge cancels
     * the other; with `peeks` off, entry shows neither
     */
    pub fn hover(&mut self, monitor: &str, inside: bool, peeks: bool, now: Instant) {
        let presentation = self.presentation(monitor);

        // nobody opened an AutoExpand's Surface, so the pointer leaving it is not a pointer leaving
        let pinned = self.pinned(monitor)
            || self.waits(monitor)
            || self
                .auto
                .as_ref()
                .is_some_and(|auto| auto.monitor == monitor);
        let Timings { hover, grace, .. } = self.timings;
        let isolated = self.isolated;
        let island = self.island(monitor);

        if island.inside == inside {
            return;
        }

        // before OnDemand, so a later Surface still knows who had the keyboard
        if inside && !isolated {
            island.hover_focus = Some(focused_toplevel());
        }

        // on before any press, since OnDemand focuses only on one
        island.inside = inside;
        island.scroll = 0.0;
        island.armed = inside;
        island.under = None;

        let due = match (inside, presentation) {
            (true, Presentation::Rest | Presentation::Compact | Presentation::Split) if peeks => {
                Some((hover, Input::Hover(island.segment)))
            }
            (false, Presentation::Peek) if !pinned => Some((grace, Input::Unhover)),
            (false, Presentation::Tray(_)) => Some((grace, Input::Unhover)),
            (false, Presentation::Expanded(_)) if !pinned && island.dismiss.is_none() => {
                Some((grace, Input::Collapse))
            }
            _ => None,
        };

        let due = due.map(|(delay, input)| Due {
            at: now + delay,
            input,
        });

        if island.due.is_some() || due.is_some() {
            island.due = due;
            nudge();
        }

        // a hover that never opened a Surface must not keep a stale toplevel for a later open
        if !inside && !matches!(presentation, Presentation::Expanded(_)) {
            island.hover_focus = None;
        }

        // in case sizes changed while the pointer was on the body
        if !inside {
            self.retarget(now);
        }
    }

    // applies every input that fell due by now, and drops the Transients that expired
    pub fn expire(&mut self, now: Instant) {
        if self.press.target() == [1.0] && self.press.settled(now) {
            self.pressed_on = None;
        }
        for island in std::iter::once(&mut self.untouched).chain(self.islands.values_mut()) {
            if let Some(body) = &mut island.shape {
                body.tick(now);
            }
            if island.departure_at.take_if(|at| *at <= now).is_some() {
                island.compact_from = None;
                island.content.rebase(1.0);
            }
        }
        let due: Vec<(String, Input)> = self
            .islands
            .iter_mut()
            .filter_map(|(monitor, island)| {
                // taken here, so the input below does not nudge listen() for its own deadline
                let due = island.due.take_if(|due| due.at <= now)?;

                Some((monitor.clone(), due.input))
            })
            .collect();

        for (monitor, input) in due {
            self.give(&monitor, input, now);
        }

        self.restore_focus(now);

        // the pointer still on its Surface keeps it open, as on one the user opened
        let ended = self.auto.as_ref().filter(|auto| auto.until <= now);

        match ended.map(|auto| self.inside(&auto.monitor)) {
            Some(true) => self.claim(now),
            Some(false) => self.restore(now),
            None => {}
        }

        // they were out of every Frame from their expiry on, the next sync shows that
        if self.arbiter.expire(now) {
            self.sync(now);
        }

        self.release_faded(now);
        self.follow_progress(now);
        let arbiter = &self.arbiter;
        self.sizes.compact.retain(|id, _| arbiter.contains(id));
    }

    // a collapse to Rest whose Surface has faded: one trim, not another island deadline
    pub(super) fn release_faded(&mut self, now: Instant) {
        let mut faded = self.untouched.release_at.take_if(|at| *at <= now).is_some();

        for island in self.islands.values_mut() {
            faded |= island.release_at.take_if(|at| *at <= now).is_some();
        }

        if faded && !self.isolated {
            release_visit();
        }
    }

    // the first touch starts from where every untouched island is, mid-morph included
    pub(super) fn island(&mut self, monitor: &str) -> &mut Island {
        self.islands
            .entry(monitor.to_owned())
            .or_insert_with(|| self.untouched.clone())
    }
}

#[test]
fn card_release_rechecks_selection_and_membership_without_wheel_input() {
    use super::super::activity::fixture::persistent;
    let now = Instant::now();
    let mut island = IslandService::for_inspection(Timings::default(), Hang::default(), now);
    island.wheel = false;
    for key in ["a", "b", "c"] {
        island.post(
            persistent(Id::new(Kind::Timer, key), Priority::Ongoing),
            now,
        );
    }
    let output = "inspection";
    let order = island.card_order(output, now);
    assert_eq!(order.1.len(), 3);
    island.release_card(output, &order, 1, now);
    assert_eq!(island.card_order(output, now).0, 1);
    island.release_card(output, &order, 2, now);
    assert_eq!(island.card_order(output, now).0, 1);
    let order = island.card_order(output, now);
    island.withdraw(&order.1[2].0, now);
    island.release_card(output, &order, 0, now);
    assert_eq!(island.card_order(output, now).0, 1);
}

#[test]
fn output_layout_applies_before_focus_and_falls_back_on_removal() {
    use super::super::activity::fixture::persistent;
    let now = Instant::now();
    let mut island = IslandService::for_inspection(Timings::default(), Hang::default(), now);
    island.output_layouts.insert("DP-1".into(), "media");
    island.post(
        persistent(Id::new(Kind::Media, "player"), Priority::Media),
        now,
    );
    assert_eq!(island.presentation("DP-1"), Presentation::Compact);
    let holds = island.sizes.holds("");
    island.sizes.fits.insert("DP-1".into(), holds);
    island.sync(now);
    assert_eq!(island.presentation("DP-1"), Presentation::Peek);
    assert_eq!(island.presentation("DP-2"), Presentation::Compact);
    island.output_layouts.clear();
    island.sync(now);
    assert_eq!(island.presentation("DP-1"), Presentation::Compact);
}

#[test]
fn activity_layout_tracks_the_primary_and_yields_to_alerts() {
    use super::super::activity::fixture::persistent;

    let now = Instant::now();
    for motion in [Mode::Spring, Mode::Reduced] {
        let mut island = IslandService::for_inspection(
            Timings {
                motion,
                ..Timings::default()
            },
            Hang::default(),
            now,
        );
        let media = persistent(Id::new(Kind::Media, "player"), Priority::Media);
        let timer = persistent(Id::new(Kind::Timer, "tea"), Priority::Ongoing);
        let alert = persistent(Id::new(Kind::Timer, "alarm"), Priority::Critical);
        island.post(media.clone(), now);
        island.layout = "media";
        island.sync(now);
        assert_eq!(island.presentation("inspection"), Presentation::Peek);
        assert_eq!(island.presentation("other"), Presentation::Peek);
        island.post(timer.clone(), now);
        assert_eq!(island.presentation("inspection"), Presentation::Split);
        island.layout = "timers";
        island.sync(now);
        assert_eq!(island.presentation("inspection"), Presentation::Peek);
        island.post(alert.clone(), now);
        assert_eq!(island.presentation("inspection"), Presentation::Split);
        assert_eq!(
            island.frame("inspection", now).primary.as_ref(),
            Some(&alert)
        );
        island.withdraw(alert.id(), now);
        assert_eq!(island.presentation("inspection"), Presentation::Peek);
        island.withdraw(timer.id(), now);
        assert_eq!(island.presentation("inspection"), Presentation::Compact);
        island.withdraw(media.id(), now);
        assert_eq!(island.presentation("inspection"), Presentation::Rest);
        assert_eq!(island.deadline(), None);
    }
}
