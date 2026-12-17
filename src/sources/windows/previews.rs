//! Window-only snapshots. One worker for the overview, window controls and dock. Views renew demand
//! by reading again after a redraw. The worker never polls an idle desktop.
use std::collections::VecDeque;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::{
    Bitmap, Image, Monitors, MutexExt,
    service::{self, Service},
};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

use crate::island::{presentation::Surface, service::IslandService};
use crate::lock;
use crate::sources::{
    compositor::{self, Compositor},
    niri::{self, Niri},
    recording,
    umbriel::Umbriel,
    wake,
};

const LIMIT: usize = 32;
const TICK: Duration = Duration::from_millis(200);
const REFRESH: Duration = Duration::from_millis(400);
const INTERACTIVE_REFRESH: Duration = Duration::from_millis(250);
const BETWEEN_WINDOWS: Duration = Duration::from_millis(35);
const LEASE: Duration = Duration::from_millis(1200);
const RETRY: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Niri { stream: u64, window: u64 },
    Umbriel { window: u64, identifier: String },
}

fn view_source(window: u64) -> Option<Source> {
    drop(lock::Said::read());
    source(window)
}

fn source(window: u64) -> Option<Source> {
    if lock::holds() {
        return None;
    }
    select_source(
        compositor::active(),
        || niri_source(&Niri::read(), window),
        || {
            Some(Source::Umbriel {
                window,
                identifier: Umbriel::read().capture_identifier(window)?,
            })
        },
    )
}

fn select_source(
    active: Compositor,
    niri: impl FnOnce() -> Option<Source>,
    umbriel: impl FnOnce() -> Option<Source>,
) -> Option<Source> {
    match active {
        Compositor::Niri => niri(),
        Compositor::Umbriel => umbriel(),
        // Workspace-only adapters also publish connected Niri state.
        Compositor::None => None,
    }
}

fn niri_source(state: &Niri, window: u64) -> Option<Source> {
    (state.connected
        && state.seen.casts.is_empty()
        && state.seen.windows.iter().any(|w| w.id == window))
    .then_some(Source::Niri {
        stream: state.stream_id,
        window,
    })
}

impl Source {
    fn matches_stream(&self, niri_stream: Option<u64>) -> bool {
        match self {
            Self::Niri { stream, .. } => Some(*stream) == niri_stream,
            Self::Umbriel { .. } => niri_stream.is_none(),
        }
    }

    fn current(&self) -> bool {
        let window = match self {
            Self::Niri { window, .. } | Self::Umbriel { window, .. } => *window,
        };
        // The recorder posts to the island under its mutex. Only check it on the worker.
        matches!(
            recording::status(),
            recording::Status::Idle
                | recording::Status::Failed { .. }
                | recording::Status::Saved { .. }
        ) && source(window).as_ref() == Some(self)
    }

    fn capture(&self, job: &Job) -> Option<Bitmap> {
        if !job.active() || !self.current() {
            return None;
        }
        match self {
            Self::Umbriel { identifier, .. } => {
                // grim fails if the handle is absent. Never substitute a geometry or output.
                let bytes = read_frame(
                    job,
                    "grim",
                    &["-T", identifier, "-s", "0.2", "-l", "1", "-"],
                    4 * 1024 * 1024,
                )?;
                decode(&bytes)
            }
            Self::Niri { window, .. } => {
                // Stop requesting casts after an unconfirmed teardown.
                static STOP_FAILED: AtomicBool = AtomicBool::new(false);
                if STOP_FAILED.load(Ordering::Relaxed) || !wake::found(recording::ENCODER) {
                    return None;
                }
                // ScreenshotWindow always changes the clipboard. Use the recorder's
                // ledger and private per-window PipeWire node instead.
                let cast = recording::Cast::open_checked(*window, || !job.active())
                    .inspect_err(|error| {
                        if error.stop_failed {
                            STOP_FAILED.store(true, Ordering::Relaxed);
                        }
                    })
                    .ok()?;
                let image = self.niri_frame(job, cast.node, *window);
                if !cast.stop() {
                    STOP_FAILED.store(true, Ordering::Relaxed);
                    return None;
                }
                image
            }
        }
    }

    fn niri_frame(&self, job: &Job, node: u64, window: u64) -> Option<Bitmap> {
        let matches = || {
            job.active()
                && self.current()
                && niri::ask("\"Casts\"").is_ok_and(|casts| is_window(&casts, node, window))
        };
        if !matches() {
            return None;
        }
        // Niri supplies DMA-BUF. Download through EGL before converting on CPU.
        let size = 320 * 180 * 4;
        let bytes = read_frame(
            job,
            recording::ENCODER,
            &[
                "-q",
                "pipewiresrc",
                &format!("path={node}"),
                "num-buffers=1",
                "do-timestamp=true",
                "!",
                "video/x-raw(ANY),pixel-aspect-ratio=1/1",
                "!",
                "glupload",
                "!",
                "gldownload",
                "!",
                "video/x-raw",
                "!",
                "videoconvertscale",
                "add-borders=true",
                "!",
                "video/x-raw,format=RGBA,width=320,height=180,pixel-aspect-ratio=1/1",
                "!",
                "fdsink",
                "fd=1",
            ],
            size,
        )?;
        (bytes.len() == size && matches()).then(|| Bitmap::from_rgba(320, 180, bytes))
    }
}

fn is_window(casts: &serde_json::Value, node: u64, window: u64) -> bool {
    casts["Casts"].as_array().is_some_and(|casts| {
        casts.iter().any(|cast| {
            cast["pw_node_id"] == node
                && cast["target"]["Window"]["id"] == window
                && cast["is_dynamic_target"] != true
        })
    })
}

fn decode(bytes: &[u8]) -> Option<Bitmap> {
    let mut reader = png::Decoder::new(io::Cursor::new(bytes)).read_info().ok()?;
    let size = reader
        .output_buffer_size()
        .filter(|&n| n <= 8 * 1024 * 1024)?;
    let mut data = vec![0; size];
    let frame = reader.next_frame(&mut data).ok()?;
    if frame.bit_depth != png::BitDepth::Eight
        || !matches!(frame.color_type, png::ColorType::Rgb | png::ColorType::Rgba)
    {
        return None;
    }
    let (w, h) = (frame.width as usize, frame.height as usize);
    let step = w.max(h).div_ceil(320).max(1);
    let mut pixels = Vec::with_capacity(w.div_ceil(step) * h.div_ceil(step) * 4);
    for row in data[..frame.buffer_size()]
        .chunks_exact(frame.line_size)
        .step_by(step)
    {
        for pixel in row.chunks_exact(frame.color_type.samples()).step_by(step) {
            pixels.extend_from_slice(&pixel[..3]);
            pixels.push(pixel.get(3).copied().unwrap_or(255));
        }
    }
    Some(Bitmap::from_rgba(
        w.div_ceil(step) as u32,
        h.div_ceil(step) as u32,
        pixels,
    ))
}

fn read_frame(job: &Job, program: &str, args: &[&str], limit: usize) -> Option<Vec<u8>> {
    if !job.active() {
        return None;
    }
    let mut child = wake::hold_stream(program, args).ok()?;
    let result = (|| {
        let mut output = child.stdout.take()?;
        fcntl_setfl(&output, fcntl_getfl(&output).ok()? | OFlags::NONBLOCK).ok()?;
        let until = Instant::now() + Duration::from_millis(1500);
        let mut bytes = Vec::new();
        let mut block = [0; 16384];
        while Instant::now() < until && job.active() {
            match output.read(&mut block) {
                Ok(0) => {
                    if let Some(status) = child.try_wait().ok()? {
                        return status.success().then_some(bytes);
                    }
                }
                Ok(n) if bytes.len() + n <= limit => {
                    bytes.extend_from_slice(&block[..n]);
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                _ => return None,
            }
            thread::sleep(Duration::from_millis(5));
        }
        None
    })();
    if result.is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    result
}

// A view already holds an IslandService read. Only the worker and watcher
// look up the current visit, always before taking the queue lock.
fn preview_visit() -> Option<u64> {
    let island = IslandService::read();
    matches!(island.surface(), Some(Surface::Strip | Surface::Window)).then(|| island.visit())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Job {
    source: Source,
    visit: Option<u64>,
    epoch: u64,
}

impl Job {
    fn active(&self) -> bool {
        !lock::holds()
            && self
                .visit
                .is_none_or(|visit| preview_visit() == Some(visit))
            && QUEUE.locked().entries.iter().any(|e| &e.job == self)
    }
}

struct Entry {
    job: Job,
    preferred: bool,
    requested: Instant,
    due: Instant,
    image: Option<Arc<Bitmap>>,
}

struct Queue {
    entries: VecDeque<Entry>,
    running: bool,
    epoch: u64,
}

impl Queue {
    #[cfg(test)]
    fn request(&mut self, source: Source, visit: Option<u64>, now: Instant) -> Option<Arc<Bitmap>> {
        self.demand(source, visit, false, now)
    }

    fn demand(
        &mut self,
        source: Source,
        visit: Option<u64>,
        preferred: bool,
        now: Instant,
    ) -> Option<Arc<Bitmap>> {
        self.expire(now);
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.job.source == source && e.job.visit == visit)
        {
            entry.requested = now;
            entry.preferred = preferred;
            return entry.image.clone();
        }
        if preferred
            && self.entries.len() == LIMIT
            && let Some(index) = self
                .entries
                .iter()
                .rposition(|e| !e.preferred && e.job.visit.is_some())
        {
            self.entries.remove(index);
        }
        if self.entries.len() < LIMIT {
            // Cancelled captures must not publish into renewed demand for the same ID.
            self.epoch = self.epoch.wrapping_add(1);
            self.entries.push_back(Entry {
                job: Job {
                    source,
                    visit,
                    epoch: self.epoch,
                },
                preferred,
                requested: now,
                due: now,
                image: None,
            });
        }
        None
    }

    fn expire(&mut self, now: Instant) {
        self.entries
            .retain(|e| now.saturating_duration_since(e.requested) < LEASE);
    }

    fn retain_visit(&mut self, visit: Option<u64>) {
        self.entries
            .retain(|entry| entry.job.visit.is_none() || entry.job.visit == visit);
    }

    fn clear(&mut self) {
        self.entries.clear();
    }

    fn publish(&mut self, job: &Job, image: Option<Arc<Bitmap>>, now: Instant) {
        if let Some(entry) = self.entries.iter_mut().find(|e| &e.job == job) {
            // A slow capture can outlast the lease before its redraw renews demand.
            // Allow one redraw, but only a real view read can renew the next capture.
            let refresh = if entry.preferred {
                INTERACTIVE_REFRESH
            } else {
                REFRESH
            };
            if job.visit.is_some()
                && now.saturating_duration_since(entry.requested) > LEASE - refresh
            {
                entry.requested = now - (LEASE - refresh);
            }
            entry.image = image;
            entry.due = now
                + if entry.image.is_some() {
                    refresh
                } else {
                    RETRY
                };
        }
    }

    fn next(&mut self, now: Instant) -> Option<Job> {
        self.expire(now);
        // Give interactive windows one refresh interval of head start. Older
        // requests still win, and equal deadlines keep their round-robin order.
        let (i, _) = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.due <= now)
            .min_by_key(|(_, e)| if e.preferred { e.due } else { e.due + REFRESH })?;
        let entry = self.entries.remove(i)?;
        let job = entry.job.clone();
        self.entries.push_back(entry);
        Some(job)
    }
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    entries: VecDeque::new(),
    running: false,
    epoch: 0,
});

struct Frames;
impl Service for Frames {
    fn new() -> Self {
        service::watch::<IslandService>(|| {
            if recording::recording(&IslandService::read()).is_some() {
                QUEUE.locked().clear();
            } else {
                let visit = preview_visit();
                QUEUE.locked().retain_visit(visit);
            }
        });
        service::watch::<Monitors>(|| QUEUE.locked().clear());
        service::watch::<Niri>(|| {
            let state = Niri::read();
            QUEUE
                .locked()
                .entries
                .retain(|entry| match &entry.job.source {
                    Source::Niri { window, .. } => {
                        niri_source(&state, *window).as_ref() == Some(&entry.job.source)
                    }
                    Source::Umbriel { .. } => true,
                });
        });
        service::watch::<Umbriel>(|| {
            let state = Umbriel::read();
            QUEUE
                .locked()
                .entries
                .retain(|entry| match &entry.job.source {
                    Source::Umbriel { window, identifier } => {
                        state.capture_identifier(*window).as_ref() == Some(identifier)
                    }
                    Source::Niri { .. } => true,
                });
        });
        service::watch::<lock::Said>(|| {
            QUEUE.locked().clear();
        });
        Self
    }
}

impl super::Windows {
    pub(crate) fn focused_preview(
        window: u64,
        visit: u64,
        niri_stream: Option<u64>,
    ) -> Option<Arc<Bitmap>> {
        let source = view_source(window)?;
        if !source.matches_stream(niri_stream) {
            return None;
        }
        QUEUE
            .locked()
            .entries
            .retain(|e| e.job.visit != Some(visit) || e.job.source == source);
        preview(source, Some(visit), true)
    }

    pub(crate) fn overview_preview(window: u64, visit: u64, preferred: bool) -> Option<Image> {
        preview(view_source(window)?, Some(visit), preferred).map(Image::contain_bitmap)
    }
}

pub(super) fn request(window: u64) -> Option<Image> {
    preview(view_source(window)?, None, true).map(Image::contain_bitmap)
}

fn preview(source: Source, visit: Option<u64>, preferred: bool) -> Option<Arc<Bitmap>> {
    drop(Frames::read());
    let mut queue = QUEUE.locked();
    let image = queue.demand(source, visit, preferred, Instant::now());
    if !queue.running {
        queue.running = thread::Builder::new()
            .name("window-previews".into())
            .spawn(run)
            .is_ok();
    }
    image
}

fn run() {
    loop {
        let job = {
            let mut queue = QUEUE.locked();
            let job = queue.next(Instant::now());
            if queue.entries.is_empty() {
                queue.running = false;
                return;
            }
            job
        };
        let delay = if let Some(job) = job {
            let image = job.source.capture(&job).map(Arc::new);
            if job.active() {
                let image = image.filter(|_| job.source.current());
                QUEUE.locked().publish(&job, image, Instant::now());
            } else {
                QUEUE.locked().entries.retain(|e| e.job != job);
            }
            BETWEEN_WINDOWS
        } else {
            let now = Instant::now();
            QUEUE
                .locked()
                .entries
                .iter()
                .map(|e| e.due.saturating_duration_since(now))
                .min()
                .unwrap_or(TICK)
                .min(TICK)
        };
        drop(Frames::write());
        thread::sleep(delay);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focused_preview_rejects_reused_ids_after_reconnect_or_backend_switch() {
        let source = Source::Niri {
            stream: 4,
            window: 7,
        };
        assert!(source.matches_stream(Some(4)));
        assert!(!source.matches_stream(Some(5)));
        assert!(!source.matches_stream(None));
        let source = Source::Umbriel {
            window: 7,
            identifier: "ab".into(),
        };
        assert!(source.matches_stream(None));
        assert!(!source.matches_stream(Some(4)));
    }

    #[test]
    fn renewed_interactive_demand_rejects_cancelled_frames_and_obeys_refresh_limit() {
        let mut queue = Queue {
            entries: VecDeque::new(),
            running: true,
            epoch: 0,
        };
        let now = Instant::now();
        let source = Source::Niri {
            stream: 1,
            window: 8,
        };
        queue.demand(source.clone(), Some(4), true, now);
        let old = queue.next(now).unwrap();
        queue.retain_visit(None);
        queue.demand(source.clone(), Some(4), true, now);
        let frame = Arc::new(Bitmap::from_rgba(1, 1, vec![0; 4]));
        queue.publish(&old, Some(frame.clone()), now);
        assert!(queue.demand(source.clone(), Some(4), true, now).is_none());
        let current = queue.next(now).unwrap();
        queue.publish(&current, Some(frame), now);
        assert!(
            queue
                .next(now + INTERACTIVE_REFRESH - Duration::from_millis(1))
                .is_none()
        );
        assert_eq!(queue.next(now + INTERACTIVE_REFRESH), Some(current.clone()));
        queue.clear(); // output topology changed during refresh
        queue.demand(source.clone(), Some(4), true, now + INTERACTIVE_REFRESH);
        queue.publish(
            &current,
            Some(Arc::new(Bitmap::from_rgba(1, 1, vec![0; 4]))),
            now + INTERACTIVE_REFRESH,
        );
        assert!(
            queue
                .demand(source, Some(4), true, now + INTERACTIVE_REFRESH)
                .is_none()
        );
    }

    #[test]
    fn workspace_only_adapters_never_consult_capture_providers() {
        let selected = select_source(
            Compositor::None,
            || panic!("workspace handles cannot identify Niri windows"),
            || panic!("workspace handles cannot identify Umbriel windows"),
        );
        assert_eq!(selected, None);
    }

    #[test]
    fn cast_must_still_target_the_requested_window() {
        let mut casts =
            serde_json::json!({"Casts":[{"pw_node_id":42,"target":{"Window":{"id":7}}}]});
        assert!(is_window(&casts, 42, 7));
        assert!(!is_window(&casts, 42, 8));
        assert!(!is_window(&casts, 41, 7));
        casts["Casts"][0]["is_dynamic_target"] = true.into();
        assert!(!is_window(&casts, 42, 7));
        casts["Casts"][0] = serde_json::json!({"pw_node_id":42,"target":{"Output":{"name":"DP"}}});
        assert!(!is_window(&casts, 42, 7));
    }

    #[test]
    fn lock_discards_in_flight_pixels_and_failures_back_off() {
        let now = Instant::now();
        let mut queue = Queue {
            entries: VecDeque::new(),
            running: false,
            epoch: 0,
        };
        let source = Source::Niri {
            stream: 7,
            window: 2,
        };
        let frame = Arc::new(Bitmap::from_rgba(1, 1, vec![0; 4]));
        queue.request(source.clone(), None, now);
        let job = queue.next(now).unwrap();
        queue.publish(&job, Some(frame.clone()), now);
        assert!(queue.request(source.clone(), None, now).is_some());
        assert!(queue.next(now + TICK).is_none());
        queue.clear();
        queue.request(source.clone(), None, now);
        queue.publish(&job, Some(frame), now);
        assert!(queue.request(source.clone(), None, now).is_none());
        let fresh = queue.next(now).unwrap();
        queue.publish(&fresh, None, now);
        assert!(queue.next(now + REFRESH).is_none());
    }

    #[test]
    fn visible_window_refreshes_and_releases_its_last_frame_after_dismissal() {
        let now = Instant::now();
        let mut queue = Queue {
            entries: VecDeque::new(),
            running: true,
            epoch: 0,
        };
        let source = Source::Niri {
            stream: 7,
            window: 2,
        };
        let first = Arc::new(Bitmap::from_rgba(1, 1, vec![255, 0, 0, 255]));
        let second = Arc::new(Bitmap::from_rgba(1, 1, vec![0, 255, 0, 255]));
        assert!(queue.request(source.clone(), Some(4), now).is_none());
        let job = queue.next(now).unwrap();
        let now = now + LEASE;
        queue.publish(&job, Some(first.clone()), now);
        let refresh = now + REFRESH;
        let redraw = now + TICK;
        assert!(queue.next(redraw).is_none());
        assert!(queue.request(source.clone(), Some(4), redraw).is_some());
        assert_eq!(queue.next(refresh), Some(job.clone()));
        queue.publish(&job, Some(second.clone()), refresh);
        assert_eq!(Arc::strong_count(&first), 1);
        assert!(queue.request(source, Some(4), refresh + TICK).is_some());
        assert_eq!(Arc::strong_count(&second), 2);
        assert!(queue.next(refresh + TICK + LEASE).is_none());
        assert_eq!(Arc::strong_count(&second), 1);
    }

    #[test]
    fn failed_refresh_releases_the_last_picture_and_backs_off() {
        let mut queue = Queue {
            entries: VecDeque::new(),
            running: true,
            epoch: 0,
        };
        let now = Instant::now();
        let source = Source::Umbriel {
            window: 2,
            identifier: "abc".into(),
        };
        queue.request(source.clone(), Some(3), now);
        let job = queue.next(now).unwrap();
        let image = Arc::new(Bitmap::from_rgba(1, 1, vec![0; 4]));
        queue.publish(&job, Some(image.clone()), now);
        assert!(queue.request(source.clone(), Some(3), now).is_some());
        queue.publish(&job, None, now + REFRESH);
        assert_eq!(Arc::strong_count(&image), 1);
        assert!(queue.request(source, Some(3), now + REFRESH).is_none());
        assert!(queue.next(now + 2 * REFRESH).is_none());
    }

    #[test]
    fn a_slow_capture_cannot_schedule_more_work_without_a_view_read() {
        let now = Instant::now();
        let mut queue = Queue {
            entries: VecDeque::new(),
            running: true,
            epoch: 0,
        };
        queue.request(
            Source::Niri {
                stream: 8,
                window: 1,
            },
            Some(4),
            now,
        );
        let job = queue.next(now).unwrap();
        queue.publish(
            &job,
            Some(Arc::new(Bitmap::from_rgba(1, 1, vec![0; 4]))),
            now + LEASE,
        );
        assert!(queue.next(now + LEASE + REFRESH).is_none());
        assert!(queue.entries.is_empty());
    }

    #[test]
    fn hiding_drops_the_overview_without_cancelling_dock_demand_or_reviving_old_pixels() {
        let mut queue = Queue {
            entries: VecDeque::new(),
            running: true,
            epoch: 0,
        };
        let now = Instant::now();
        let source = Source::Niri {
            stream: 8,
            window: 1,
        };
        queue.request(source.clone(), Some(1), now);
        let old = queue.next(now).unwrap();
        queue.request(source.clone(), None, now);
        queue.retain_visit(None);
        assert_eq!(queue.entries.len(), 1);
        assert_eq!(queue.next(now).unwrap().visit, None);
        queue.request(source.clone(), Some(2), now);
        queue.publish(
            &old,
            Some(Arc::new(Bitmap::from_rgba(1, 1, vec![0; 4]))),
            now,
        );
        assert!(queue.request(source, Some(2), now).is_none());
        assert!(queue.entries.iter().all(|e| e.image.is_none()));
    }

    #[test]
    fn interactive_demand_preempts_a_full_queue_without_starving_older_frames() {
        let mut queue = Queue {
            entries: VecDeque::new(),
            running: false,
            epoch: 1,
        };
        let now = Instant::now();
        let source = |window| Source::Niri { stream: 8, window };
        for id in 0..LIMIT as u64 {
            queue.request(source(id), Some(3), now);
        }
        queue.demand(source(99), Some(3), true, now);
        assert_eq!(queue.entries.len(), LIMIT);
        let first = queue.next(now).unwrap();
        assert_eq!(first.source, source(99));
        queue.publish(
            &first,
            Some(Arc::new(Bitmap::from_rgba(1, 1, vec![0; 4]))),
            now + TICK,
        );
        assert_eq!(queue.next(now + TICK + REFRESH).unwrap().source, source(0));
    }

    #[test]
    fn demand_is_bounded_fair_and_expires_without_reads() {
        let now = Instant::now();
        let mut queue = Queue {
            entries: VecDeque::new(),
            running: false,
            epoch: 1,
        };
        let source = |window| Source::Niri { stream: 8, window };
        for id in 0..100 {
            queue.request(source(id), None, now);
        }
        assert_eq!(queue.entries.len(), LIMIT);
        assert_eq!(queue.next(now).unwrap().source, source(0));
        assert_eq!(queue.next(now).unwrap().source, source(1));
        assert_eq!(queue.next(now + LEASE), None);
        assert!(queue.entries.is_empty());
    }
}
