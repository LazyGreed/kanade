//! Window-only snapshots. One worker for the overview and dock. Views renew demand
//! by reading again after a redraw. The worker never polls an idle desktop.
use std::collections::VecDeque;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::{
    Bitmap, Image, MutexExt,
    service::{self, Service},
};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

use crate::lock;
use crate::sources::{
    niri::{self, Niri},
    recording,
    umbriel::Umbriel,
    wake,
};

const LIMIT: usize = 32;
const TICK: Duration = Duration::from_millis(200);
const REFRESH: Duration = Duration::from_millis(800);
const LEASE: Duration = Duration::from_millis(1200);
const RETRY: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Niri { stream: u64, window: u64 },
    Umbriel { window: u64, identifier: String },
}

fn source(window: u64) -> Option<Source> {
    if lock::holds() {
        return None;
    }
    let state = Umbriel::read();
    if state.connected {
        return Some(Source::Umbriel {
            window,
            identifier: state.capture_identifier(window)?,
        });
    }
    drop(state);
    let state = Niri::read();
    (state.connected
        && state.seen.casts.is_empty()
        && state.seen.windows.iter().any(|w| w.id == window))
    .then_some(Source::Niri {
        stream: state.stream_id,
        window,
    })
}

impl Source {
    fn current(&self) -> bool {
        let window = match self {
            Self::Niri { window, .. } | Self::Umbriel { window, .. } => *window,
        };
        source(window).as_ref() == Some(self)
    }

    fn capture(&self) -> Option<Bitmap> {
        if !self.current()
            || !matches!(
                recording::status(),
                recording::Status::Idle
                    | recording::Status::Failed { .. }
                    | recording::Status::Saved { .. }
            )
        {
            return None;
        }
        match self {
            Self::Umbriel { identifier, .. } => {
                // grim fails if the handle is absent. Never substitute a geometry or output.
                let bytes = read_frame(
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
                let cast = recording::Cast::open_checked(*window)
                    .inspect_err(|error| {
                        if error.stop_failed {
                            STOP_FAILED.store(true, Ordering::Relaxed);
                        }
                    })
                    .ok()?;
                let image = self.niri_frame(cast.node, *window);
                if !cast.stop() {
                    STOP_FAILED.store(true, Ordering::Relaxed);
                    return None;
                }
                image
            }
        }
    }

    fn niri_frame(&self, node: u64, window: u64) -> Option<Bitmap> {
        let matches = || {
            self.current()
                && niri::ask("\"Casts\"").is_ok_and(|casts| is_window(&casts, node, window))
        };
        if !matches() {
            return None;
        }
        // Niri supplies DMA-BUF. Download through EGL before converting on CPU.
        let size = 320 * 180 * 4;
        let bytes = read_frame(
            recording::ENCODER,
            &[
                "-q",
                "pipewiresrc",
                &format!("path={node}"),
                "num-buffers=1",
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

fn read_frame(program: &str, args: &[&str], limit: usize) -> Option<Vec<u8>> {
    if lock::holds() {
        return None;
    }
    let mut child = wake::hold_stream(program, args).ok()?;
    let result = (|| {
        let mut output = child.stdout.take()?;
        fcntl_setfl(&output, fcntl_getfl(&output).ok()? | OFlags::NONBLOCK).ok()?;
        let until = Instant::now() + Duration::from_millis(1500);
        let mut bytes = Vec::new();
        let mut block = [0; 16384];
        while Instant::now() < until && !lock::holds() {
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

struct Entry {
    source: Source,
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
    fn request(&mut self, source: Source, now: Instant) -> Option<Image> {
        self.expire(now);
        if let Some(entry) = self.entries.iter_mut().find(|e| e.source == source) {
            entry.requested = now;
            return entry.image.clone().map(Image::contain_bitmap);
        }
        if self.entries.len() < LIMIT {
            self.entries.push_back(Entry {
                source,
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

    fn clear(&mut self) {
        self.entries.clear();
        self.epoch = self.epoch.wrapping_add(1);
    }

    fn publish(&mut self, source: &Source, epoch: u64, image: Option<Arc<Bitmap>>, now: Instant) {
        if self.epoch != epoch {
            return;
        }
        if let Some(entry) = self.entries.iter_mut().find(|e| &e.source == source) {
            entry.image = image;
            entry.due = now
                + if entry.image.is_some() {
                    REFRESH
                } else {
                    RETRY
                };
        }
    }

    fn next(&mut self, now: Instant) -> Option<(Source, u64)> {
        self.expire(now);
        let i = self.entries.iter().position(|e| e.due <= now)?;
        let entry = self.entries.remove(i)?;
        let source = entry.source.clone();
        self.entries.push_back(entry);
        Some((source, self.epoch))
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
        service::watch::<lock::Said>(|| {
            QUEUE.locked().clear();
        });
        Self
    }
}

pub(super) fn request(window: u64) -> Option<Image> {
    drop(lock::Said::read());
    let source = source(window)?;
    drop(Frames::read());
    let mut queue = QUEUE.locked();
    let image = queue.request(source, Instant::now());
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
        if let Some((source, epoch)) = job {
            let image = source.capture().map(Arc::new);
            let image = image.filter(|_| source.current());
            QUEUE
                .locked()
                .publish(&source, epoch, image, Instant::now());
        }
        drop(Frames::write());
        thread::sleep(TICK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        queue.request(source.clone(), now);
        queue.publish(&source, 0, Some(frame.clone()), now);
        assert!(queue.request(source.clone(), now).is_some());
        assert!(queue.next(now + TICK).is_none());
        queue.clear();
        queue.request(source.clone(), now);
        queue.publish(&source, 0, Some(frame), now);
        assert!(queue.request(source.clone(), now).is_none());
        queue.publish(&source, 1, None, now);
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
        assert!(queue.request(source.clone(), now).is_none());
        queue.publish(&source, 0, Some(first.clone()), now);
        let refresh = now + REFRESH;
        assert!(queue.next(refresh - TICK).is_none());
        assert!(queue.request(source.clone(), refresh).is_some());
        assert_eq!(queue.next(refresh), Some((source.clone(), 0)));
        queue.publish(&source, 0, Some(second.clone()), refresh);
        assert_eq!(Arc::strong_count(&first), 1);
        assert!(queue.request(source, refresh + TICK).is_some());
        assert_eq!(Arc::strong_count(&second), 2);
        assert!(queue.next(refresh + TICK + LEASE).is_none());
        assert_eq!(Arc::strong_count(&second), 1);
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
            queue.request(source(id), now);
        }
        assert_eq!(queue.entries.len(), LIMIT);
        assert_eq!(queue.next(now), Some((source(0), 1)));
        assert_eq!(queue.next(now), Some((source(1), 1)));
        assert_eq!(queue.next(now + LEASE), None);
        assert!(queue.entries.is_empty());
    }
}
