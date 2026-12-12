use super::*;

// niri has not said which output is focused and no island is open to stand in for it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoFocus;

impl std::fmt::Display for NoFocus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("island: no focused output known, is niri running?")
    }
}

// never blocks: a nudge already queued wakes listen() just the same
pub(super) fn nudge() {
    NUDGE.nudge();
}

/*
 * the toplevel to focus when a Surface that took the keyboard collapses. `previous` is who had it
 * when the keyboard was taken, `at_collapse` who has it now. Nothing was focused then, the user
 * focused a different toplevel since, or any Surface is still open, so collapse focuses nothing
 */
pub(super) fn focus_to_restore(
    took_keyboard: bool,
    any_expanded: bool,
    previous: Option<u64>,
    at_collapse: Option<u64>,
) -> Option<u64> {
    if !took_keyboard || any_expanded {
        return None;
    }

    let previous = previous?;

    match at_collapse {
        Some(now) if now != previous => None,
        _ => Some(previous),
    }
}

impl IslandService {
    // the keyboard any Surface holds: an island's Expanded one, or the detached Launcher's window
    fn holds_keyboard(&self) -> bool {
        self.expanded_on().is_some() || self.detached_on().is_some()
    }

    // a Surface opened or closed: remember who had the keyboard, and give it back on collapse
    pub(super) fn settle_focus(&mut self, was: Option<&str>, now: Instant) {
        if self.isolated {
            return;
        }
        if let Some(monitor) = was.filter(|monitor| !self.expanded(monitor)) {
            self.release_focus(monitor, now);
        }

        // opening on this monitor or another drops every waiting restore, not only the opener's
        if self.holds_keyboard() {
            self.clear_restores();
        }

        if let Some(monitor) = self.expanded_on().map(str::to_owned) {
            self.remember_focus(&monitor);
        }
    }

    pub(super) fn clear_restores(&mut self) {
        for island in self.islands.values_mut() {
            island.restore = None;
        }
    }

    pub(super) fn remember_focus(&mut self, monitor: &str) {
        if self.keyboard(monitor) == Keyboard::None {
            return;
        }

        // every island, not only this one: another monitor's retry must not fire under this Surface
        self.clear_restores();

        let island = self.island(monitor);

        if island.stolen.is_some() {
            return;
        }

        let current = focused_toplevel();
        let previous = match (current, island.hover_focus) {
            (Some(id), _) => Some(id),
            (None, Some(saved)) => saved,
            (None, None) => None,
        };

        island.stolen = Some(previous);
    }

    pub(super) fn release_focus(&mut self, monitor: &str, now: Instant) {
        let any_expanded = self.expanded_on().is_some();
        let island = self.island(monitor);
        let Some(previous) = island.stolen.take() else {
            return;
        };

        island.hover_focus = None;

        let Some(id) = focus_to_restore(true, any_expanded, previous, focused_toplevel()) else {
            return;
        };

        island.restore = Some(Restore {
            at: now + RESTORE_AFTER,
            id,
            left: RESTORE_TRIES,
        });
        nudge();
    }

    pub(super) fn restore_focus(&mut self, now: Instant) {
        // a Surface on any monitor holds the keyboard; a retry for one that collapsed must not fire
        if self.holds_keyboard() {
            self.clear_restores();
            return;
        }

        let due: Vec<(String, u64, u8)> = self
            .islands
            .iter_mut()
            .filter_map(|(monitor, island)| {
                let restore = island.restore?;

                (restore.at <= now).then(|| {
                    island.restore = None;
                    (monitor.clone(), restore.id, restore.left)
                })
            })
            .collect();

        for (monitor, id, left) in due {
            let Some(id) = focus_to_restore(
                true,
                self.expanded_on().is_some(),
                Some(id),
                focused_toplevel(),
            ) else {
                continue;
            };

            focus_toplevel(id);

            if left > 1 {
                self.island(&monitor).restore = Some(Restore {
                    at: now + RESTORE_AFTER,
                    id,
                    left: left - 1,
                });
                nudge();
            }
        }
    }
}
