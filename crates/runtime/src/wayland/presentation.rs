use std::sync::{Arc, Mutex};
use std::time::Duration;

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, globals::GlobalList, protocol::wl_surface::WlSurface,
};
use wayland_protocols::wp::presentation_time::client::{
    wp_presentation,
    wp_presentation_feedback::{self, WpPresentationFeedback},
};

use super::WaylandState;
use crate::timing::Pacing;
use crate::unpoisoned::MutexExt;

pub(super) use wp_presentation::WpPresentation;

pub(super) fn bind(globals: &GlobalList, qh: &QueueHandle<WaylandState>) -> Option<WpPresentation> {
    if !crate::timing::enabled() {
        return None;
    }
    globals.bind(qh, 1..=2, ()).ok()
}

// Only subtract timestamps supplied by this compositor, regardless of its clock_id.
impl Dispatch<WpPresentation, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &WpPresentation,
        _: wp_presentation::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

// Outstanding feedback can outlive its window. Each new surface gets a fresh history.
pub(super) struct Presentation {
    manager: WpPresentation,
    last: Arc<Mutex<Option<Duration>>>,
}

impl Presentation {
    pub(super) fn new(manager: WpPresentation) -> Self {
        Self {
            manager,
            last: Arc::default(),
        }
    }

    pub(super) fn request(
        &self,
        surface: &WlSurface,
        qh: &QueueHandle<WaylandState>,
        name: &'static str,
    ) {
        self.manager.feedback(
            surface,
            qh,
            Feedback {
                name,
                surface: surface.id().protocol_id(),
                last: self.last.clone(),
            },
        );
    }
}

struct Feedback {
    name: &'static str,
    surface: u32,
    last: Arc<Mutex<Option<Duration>>>,
}

impl Feedback {
    fn record(&self, event: wp_presentation_feedback::Event) -> Option<Pacing> {
        use wp_presentation_feedback::Event;
        let name = self.name;
        let surface = self.surface;
        match event {
            Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                refresh,
                ..
            } => {
                let seconds = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
                let gap = presentation_gap(&mut self.last.locked(), seconds, tv_nsec);
                Some(Pacing::Presented(name, surface, gap, refresh))
            }
            Event::Discarded => Some(Pacing::Discarded(name, surface)),
            _ => None,
        }
    }
}

fn presentation_gap(last: &mut Option<Duration>, seconds: u64, nanos: u32) -> Option<Duration> {
    if nanos >= 1_000_000_000 {
        return None;
    }
    let now = Duration::new(seconds, nanos);
    now.checked_sub(last.replace(now)?)
}

impl Dispatch<WpPresentationFeedback, Feedback> for WaylandState {
    fn event(
        _: &mut Self,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        data: &Feedback,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(record) = data.record(event) {
            eprintln!("{record}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discarded_frames_leave_the_last_display_time_intact() {
        let feedback = Feedback {
            name: "dock",
            surface: 9,
            last: Arc::default(),
        };
        let presented =
            |tv_sec_hi, tv_sec_lo, tv_nsec, refresh| wp_presentation_feedback::Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                refresh,
                seq_hi: 0,
                seq_lo: 0,
                flags: wayland_client::WEnum::Value(wp_presentation_feedback::Kind::empty()),
            };
        assert_eq!(
            feedback
                .record(presented(0, u32::MAX, 995_000_000, 0))
                .unwrap()
                .to_string(),
            "presentation dock surface 9 presented gap_ns unknown refresh_ns 0"
        );
        assert_eq!(
            feedback
                .record(wp_presentation_feedback::Event::Discarded)
                .unwrap()
                .to_string(),
            "presentation dock surface 9 discarded"
        );
        assert_eq!(
            feedback
                .record(presented(1, 0, 5_000_000, 5_000_000))
                .unwrap()
                .to_string(),
            "presentation dock surface 9 presented gap_ns 10000000 refresh_ns 5000000"
        );
    }

    #[test]
    fn invalid_and_regressing_times_do_not_produce_spurious_gaps() {
        let mut last = Some(Duration::from_secs(10));
        assert_eq!(presentation_gap(&mut last, u64::MAX, u32::MAX), None);
        assert_eq!(last, Some(Duration::from_secs(10)));
        assert_eq!(presentation_gap(&mut last, 7, 0), None);
        assert_eq!(
            presentation_gap(&mut last, 7, 12),
            Some(Duration::from_nanos(12))
        );
    }
}
