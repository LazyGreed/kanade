//! Process-wide redraw work and retained GPU texture estimates.
//! Submission is measured on the CPU. Compositor presentation and GPU completion are unknown.
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use crate::MutexExt;

const WINDOW: usize = 512;
static FRAMES: Mutex<History> = Mutex::new(History::new());

#[derive(Clone, Copy, Debug)]
pub struct FrameTimes {
    pub samples: usize,
    pub p50: Duration,
    pub p95: Duration,
    pub p99: Duration,
    pub max: Duration,
    /// (refresh rate in Hz, samples taking longer than one refresh period).
    pub misses: [(u32, usize); 3],
}

#[derive(Clone, Copy, Debug)]
pub struct TextureCache {
    pub entries: u64,
    pub bytes: u64,
    pub hits: u64,
    pub misses: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Snapshot {
    /// Nearest ranks over the last 512 successful redraws across all windows.
    pub frames: Option<FrameTimes>,
    /// Quad image uploads, including mip levels. Mipmap upgrades count as misses.
    pub pictures: TextureCache,
    /// Idle canvas and scratch textures. Hits count successful pool takes.
    pub spares: TextureCache,
    pub glyph_atlas_bytes: u64,
}

impl Snapshot {
    /// Retained texels only. Excludes padding, driver allocations, Vello and in-flight work.
    pub fn estimated_gpu_bytes(&self) -> u64 {
        self.pictures.bytes + self.spares.bytes + self.glyph_atlas_bytes
    }
}

/// Cache counters are cumulative. Individual gauges may change concurrently.
pub fn snapshot() -> Snapshot {
    let mut history = *FRAMES.locked();
    Snapshot {
        frames: history.summary(),
        pictures: PICTURES.snapshot(),
        spares: SPARES.snapshot(),
        glyph_atlas_bytes: ATLAS.bytes.load(Relaxed),
    }
}

pub(crate) fn record(elapsed: Duration) {
    FRAMES.locked().push(elapsed);
}

#[derive(Clone, Copy)]
struct History {
    times: [Duration; WINDOW],
    next: usize,
    len: usize,
}

impl History {
    const fn new() -> Self {
        Self {
            times: [Duration::ZERO; WINDOW],
            next: 0,
            len: 0,
        }
    }

    fn push(&mut self, elapsed: Duration) {
        self.times[self.next] = elapsed;
        self.next = (self.next + 1) % WINDOW;
        self.len = (self.len + 1).min(WINDOW);
    }

    fn summary(&mut self) -> Option<FrameTimes> {
        let times = &mut self.times[..self.len];
        times.sort_unstable();
        let max = *times.last()?;
        let rank = |p: usize| times[(times.len() * p).div_ceil(100) - 1];
        Some(FrameTimes {
            samples: times.len(),
            p50: rank(50),
            p95: rank(95),
            p99: rank(99),
            max,
            misses: [60, 120, 144].map(|hz| {
                let budget = Duration::from_nanos(1_000_000_000 / u64::from(hz));
                (hz, times.len() - times.partition_point(|&t| t <= budget))
            }),
        })
    }
}

pub(crate) static PICTURES: Cache = Cache::new();
pub(crate) static SPARES: Cache = Cache::new();
pub(crate) static ATLAS: Cache = Cache::new();

pub(crate) struct Cache {
    entries: AtomicU64,
    bytes: AtomicU64,
    hits: AtomicU64,
    misses: AtomicU64,
}

pub(crate) struct Allocation(&'static Cache, u64);

impl Drop for Allocation {
    fn drop(&mut self) {
        self.0.entries.fetch_sub(1, Relaxed);
        self.0.bytes.fetch_sub(self.1, Relaxed);
    }
}

impl Cache {
    const fn new() -> Self {
        Self {
            entries: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        }
    }

    pub(crate) fn hit(&self) {
        self.hits.fetch_add(1, Relaxed);
    }
    pub(crate) fn miss(&self) {
        self.misses.fetch_add(1, Relaxed);
    }

    pub(crate) fn track(&'static self, bytes: u64) -> Allocation {
        self.entries.fetch_add(1, Relaxed);
        self.bytes.fetch_add(bytes, Relaxed);
        Allocation(self, bytes)
    }

    pub(crate) fn rgba(&'static self, texture: &vello::wgpu::Texture) -> Allocation {
        self.track(rgba_bytes(
            texture.width(),
            texture.height(),
            texture.mip_level_count(),
        ))
    }

    fn snapshot(&self) -> TextureCache {
        TextureCache {
            entries: self.entries.load(Relaxed),
            bytes: self.bytes.load(Relaxed),
            hits: self.hits.load(Relaxed),
            misses: self.misses.load(Relaxed),
        }
    }
}

fn rgba_bytes(width: u32, height: u32, levels: u32) -> u64 {
    (0..levels)
        .map(|i| 4 * u64::from((width >> i).max(1)) * u64::from((height >> i).max(1)))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_ranks_and_strict_budget_boundaries() {
        let mut history = History::new();
        assert!(history.summary().is_none());
        for ns in [16_666_667, 8_333_333, 6_944_444, 16_666_666] {
            history.push(Duration::from_nanos(ns));
        }
        let s = history.summary().unwrap();
        assert_eq!(s.misses, [(60, 1), (120, 2), (144, 3)]);
        assert_eq!(s.p50.as_nanos(), 8_333_333);
        assert_eq!(s.p95, s.max);
        for i in 1..=WINDOW {
            history.push(Duration::from_millis(i as u64));
        }
        let s = history.summary().unwrap();
        assert_eq!(s.samples, WINDOW);
        assert_eq!(s.p95.as_millis(), 487);
        assert_eq!(s.p99.as_millis(), 507);
    }

    #[test]
    fn retained_bytes_follow_texture_lifetime() {
        static CACHE: Cache = Cache::new();
        let base = CACHE.track(rgba_bytes(5, 1, 1));
        let mip = CACHE.track(rgba_bytes(5, 1, 3));
        CACHE.hit();
        CACHE.miss();
        assert_eq!(CACHE.snapshot().bytes, 52);
        drop(base);
        let s = CACHE.snapshot();
        assert_eq!((s.entries, s.bytes, s.hits, s.misses), (1, 32, 1, 1));
        drop(mip);
        assert_eq!(CACHE.snapshot().bytes, 0);
    }
}
