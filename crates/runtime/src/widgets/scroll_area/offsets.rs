use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Offset {
    current: f32,
    motion: Option<Motion>,
}

struct Motion {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
}

impl Offset {
    fn sample(&mut self, max: f32, smooth: bool, now: Instant) -> (f32, bool) {
        if let Some(motion) = &mut self.motion {
            self.current = self.current.clamp(0.0, max);
            motion.to = motion.to.min(max);
            let elapsed = now.saturating_duration_since(motion.start);
            if smooth && elapsed < motion.duration {
                let remaining = 1.0 - elapsed.as_secs_f32() / motion.duration.as_secs_f32();
                let next = motion.to + (motion.from - motion.to) * remaining.powi(3);
                // Input time can precede the last frame's predicted presentation time.
                self.current = next.clamp(self.current.min(motion.to), self.current.max(motion.to));
            } else {
                self.current = motion.to;
            }
            if self.current == motion.to {
                self.motion = None;
            }
        }
        (self.current.clamp(0.0, max), self.motion.is_some())
    }
}

thread_local! {
    // how far each scroll area has moved, kept apart from the widgets that are rebuilt each redraw
    static OFFSETS: RefCell<HashMap<&'static str, Offset>> = RefCell::new(HashMap::new());
}

pub fn get(id: &'static str) -> f32 {
    OFFSETS.with_borrow(|offsets| offsets.get(id).map_or(0.0, |offset| offset.current))
}

pub fn set(id: &'static str, offset: f32) {
    OFFSETS.with_borrow_mut(|offsets| {
        offsets.insert(
            id,
            Offset {
                current: offset,
                motion: None,
            },
        );
    });
}

pub(super) fn sample(id: &'static str, max: f32, smooth: bool, now: Instant) -> (f32, bool) {
    OFFSETS.with_borrow_mut(|offsets| {
        offsets
            .get_mut(id)
            .map_or((0.0, false), |offset| offset.sample(max, smooth, now))
    })
}

pub(super) fn scroll(
    id: &'static str,
    lines: f32,
    wheel: f32,
    max: f32,
    duration: Duration,
    now: Instant,
) {
    let delta = lines * wheel;
    if delta == 0.0 || !delta.is_finite() {
        return;
    }
    OFFSETS.with_borrow_mut(|offsets| {
        let offset = offsets.entry(id).or_default();
        offset.current = offset.current.clamp(0.0, max);
        // A reversal starts at the displayed position, discarding any queued travel.
        // Follow fine touchpad deltas directly unless they extend a wheel animation.
        let smooth = !duration.is_zero();
        let mut animate = smooth && lines.abs() >= 1.0;
        let mut base = offset.current;
        if smooth
            && let Some(motion) = &offset.motion
            && (motion.to - offset.current).signum() == delta.signum()
        {
            animate = true;
            base = motion.to.min(max);
            offset.sample(max, true, now);
        }
        let to = (base + delta).clamp(0.0, max);
        if !animate || to == offset.current {
            offset.current = to;
            offset.motion = None;
        } else if offset.motion.as_ref().is_none_or(|motion| motion.to != to) {
            offset.motion = Some(Motion {
                from: offset.current,
                to,
                start: now,
                duration,
            });
        }
    });
}

pub(crate) fn forget_prefixed(prefix: &str) {
    OFFSETS.with_borrow_mut(|offsets| {
        offsets.retain(|id, _| !id.starts_with(prefix));
        if offsets.is_empty() {
            *offsets = HashMap::new();
        } else {
            offsets.shrink_to_fit();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTLE: Duration = super::super::ScrollArea::DEFAULT_SMOOTH_DURATION;

    fn scroll(id: &'static str, delta: f32, max: f32, smooth: bool, now: Instant) {
        let duration = if smooth { SETTLE } else { Duration::ZERO };
        super::scroll(id, delta, 1.0, max, duration, now);
    }

    #[test]
    fn wheel_accumulates_eases_and_stops_at_the_bound() {
        let id = "wheel";
        let now = Instant::now();
        scroll(id, 48.0, 80.0, true, now);
        scroll(id, 48.0, 80.0, true, now);
        assert_eq!(sample(id, 80.0, true, now), (0.0, true));
        assert_eq!(sample(id, 80.0, true, now + SETTLE / 2), (70.0, true));
        scroll(id, 48.0, 80.0, true, now + SETTLE / 2);
        assert_eq!(sample(id, 80.0, true, now + SETTLE), (80.0, false));
        scroll(id, 48.0, 80.0, true, now + SETTLE);
        assert_eq!(sample(id, 80.0, true, now + SETTLE), (80.0, false));
    }

    #[test]
    fn reversal_discards_queued_distance_and_resize_cancels_travel() {
        let id = "reverse";
        let now = Instant::now();
        scroll(id, 200.0, 300.0, true, now);
        let mid = now + SETTLE / 2;
        assert_eq!(sample(id, 300.0, true, mid), (175.0, true));
        scroll(id, -10.0, 300.0, true, mid);
        assert_eq!(sample(id, 300.0, true, mid + SETTLE / 2), (166.25, true));
        assert_eq!(sample(id, 0.0, true, mid + SETTLE / 2), (0.0, false));
        assert_eq!(sample(id, 300.0, true, mid + SETTLE), (0.0, false));
    }

    #[test]
    fn disabling_motion_snaps_and_forgetting_clears_pending_travel() {
        let now = Instant::now();
        scroll("settings a", 100.0, 300.0, true, now);
        scroll("other", 48.0, 300.0, true, now);
        assert_eq!(sample("other", 300.0, false, now), (48.0, false));
        forget_prefixed("settings ");
        assert_eq!(
            sample("settings a", 300.0, true, now + SETTLE),
            (0.0, false)
        );
        assert_eq!(sample("other", 300.0, true, now + SETTLE), (48.0, false));
    }

    #[test]
    fn forget_prefixed_drops_matching_keys_and_keeps_others() {
        set("settings appearance", 120.0);
        set("strip workspaces", 48.0);

        forget_prefixed("settings ");

        assert_eq!(get("settings appearance"), 0.0);
        assert_eq!(get("strip workspaces"), 48.0);

        forget_prefixed("strip ");
        assert_eq!(get("strip workspaces"), 0.0);
    }
}
