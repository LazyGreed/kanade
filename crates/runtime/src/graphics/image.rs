mod decode;
mod shrink;
mod svg;

use std::any::TypeId;
use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::changes;
use crate::unpoisoned::MutexExt;

pub use decode::{Format, MOST_PIXELS, decode, decode_png, format, side_fits};

// one size for every svg; keying the cache by the shown size would sharpen a big svg that looks soft
const ICON_SIDE: f32 = 256.0;

// how many images decode at once: a grid of thumbnails fills in parallel, and the rest of the
// machine keeps its cores
const WORKERS: usize = 3;

/*
 * bound cached thumbnails by count and bytes, evicting the least recently used unheld copies; the
 * limits retain several scrolled Wallpapers grids alongside magnified Dock icons and other Surfaces.
 */
const THUMBNAILS: usize = 128;
const THUMBNAIL_BYTES: usize = 32 << 20;

// Small grid/icon copies use the thumbnail pool; larger monitor-sized covers share the full-size
// queue, wake marker, unheld limit, and hide-time release policy.
const THUMBNAIL_MAX_PIXELS: u64 = 512 * 512 * 2;

fn is_thumbnail_cover(cover: Option<(u32, u32)>) -> bool {
    cover.is_some_and(|(w, h)| u64::from(w).saturating_mul(u64::from(h)) <= THUMBNAIL_MAX_PIXELS)
}

// how often a cached path's on-disk metadata is re-checked, avoiding per-frame statx syscalls
const STAMP_TTL: Duration = Duration::from_secs(2);

// the most thumbnails waiting for a worker; past this, the longest unused go so scrolling
// past many pictures doesn't keep them waiting or decode them after they're gone
const QUEUED: usize = 64;

// full-size preview decodes stay tightly bounded while waiting and when no longer displayed
const FULL_QUEUED: usize = 4;
const FULL_UNHELD: usize = 3;

// an svg's bytes drawn with the longest side `longest` pixels across: width, height, plain RGBA
pub fn draw_svg(bytes: &[u8], longest: f32) -> Option<(u32, u32, Vec<u8>)> {
    // the side bounds the square the drawing fits in, so a request past `MOST_PIXELS` is refused
    side_fits(longest).then(|| svg::rasterize(bytes, longest))?
}

// rgba pixels with plain, not premultiplied, alpha
pub struct Bitmap {
    width: u32,
    height: u32,

    // shared with the gpu, which draws from the same pixels instead of a copy
    pub pixels: Arc<Vec<u8>>,
}

impl Bitmap {
    // one clear pixel, for a texture slot that has to hold something
    pub fn empty() -> Self {
        Self {
            width: 1,
            height: 1,
            pixels: Arc::new(vec![0; 4]),
        }
    }

    // plain RGBA pixels, width * height * 4 of them
    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        Self {
            width,
            height,
            pixels: Arc::new(pixels),
        }
    }

    // the same pixels one picture hands to several windows, drawn without a copy each time
    pub fn shared(width: u32, height: u32, pixels: Arc<Vec<u8>>) -> Self {
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    fn bytes(&self) -> usize {
        self.pixels.len()
    }
}

// how an image asked for stands
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageState {
    // waiting for a worker, or decoding
    Loading,
    Ready,

    // unreadable, or not an image the runtime decodes
    Failed,
}

/*
 * what a window waiting on an image counts as having read, so a finished
 * decode only draws the windows still missing a picture, not every window;
 * thumbnails use a separate marker so grid decodes never wake full-size previews
 */
struct Decoded;
struct DecodedThumbnail;

fn decoded_type(cover: Option<(u32, u32)>) -> TypeId {
    if is_thumbnail_cover(cover) {
        TypeId::of::<DecodedThumbnail>()
    } else {
        TypeId::of::<Decoded>()
    }
}

// file path, optional cover size, and modification time plus length for a queued decode job
type Job = (PathBuf, Option<(u32, u32)>, Stamp);

// what a file read when it was asked for; one gone or unreadable stamps as none, and reading it
// fails, so every such ask of that path shares one
fn stamp(path: &Path) -> Stamp {
    let metadata = path.metadata().ok()?;

    Some((metadata.modified().ok()?, metadata.len()))
}

type Stamp = Option<(SystemTime, u64)>;

enum Slot {
    Loading,
    Ready(Arc<Bitmap>),
    Failed,
}

struct Entry {
    slot: Slot,

    // the tick it was last asked for at
    used: u64,

    // modification time and length when this entry was loaded or last verified
    stamp: Stamp,

    // when on-disk metadata was last checked
    checked: Instant,
}

// every image asked for, and those waiting for a worker
#[derive(Default)]
struct Loader {
    // nested by PathBuf -> cover so lookups by (&Path, cover) allocate nothing
    entries: HashMap<PathBuf, HashMap<Option<(u32, u32)>, Entry>>,

    // the last asked decodes first, so the pictures in view fill in before ones scrolled past
    waiting: Vec<Job>,

    // counts every ask, for which small copy went unused longest
    tick: u64,

    workers: usize,
}

static LOADER: LazyLock<Mutex<Loader>> = LazyLock::new(Mutex::default);

// wakes a worker for a key waiting
static WAITING: Condvar = Condvar::new();

/*
 * decoding a large image takes long enough to drop frames, so it happens
 * on a worker; until it is done this gives none and the image is
 * left out, then the window is woken to draw it
 */
pub fn load(path: &Path, cover: Option<(u32, u32)>) -> Option<Arc<Bitmap>> {
    ask(path, cover).1
}

// how the image stands, asking for it if nothing did yet
pub fn state(path: &Path, cover: Option<(u32, u32)>) -> ImageState {
    ask(path, cover).0
}

fn ask(path: &Path, cover: Option<(u32, u32)>) -> (ImageState, Option<Arc<Bitmap>>) {
    let now = Instant::now();

    // Fast path: zero-alloc lookup by (&Path, cover), zero syscalls while within STAMP_TTL.
    {
        let mut loader = LOADER.locked();
        loader.tick += 1;
        let tick = loader.tick;

        if let Some(entry) = loader.get_entry_mut(path, cover) {
            entry.used = tick;

            match &entry.slot {
                Slot::Loading => {
                    loader.prioritize(path, cover);
                    drop(loader);
                    changes::note_read(decoded_type(cover));
                    return (ImageState::Loading, None);
                }
                Slot::Ready(image) if now.saturating_duration_since(entry.checked) < STAMP_TTL => {
                    return (ImageState::Ready, Some(Arc::clone(image)));
                }
                Slot::Failed if now.saturating_duration_since(entry.checked) < STAMP_TTL => {
                    return (ImageState::Failed, None);
                }
                _ => {}
            }
        }
    }

    // Slow path (cache miss or TTL expired): statx happens outside the LOADER mutex.
    let current_stamp = stamp(path);
    let checked = Instant::now();

    let mut loader = LOADER.locked();
    loader.tick += 1;
    let tick = loader.tick;

    if let Some(entry) = loader.get_entry_mut(path, cover) {
        entry.used = tick;

        if entry.stamp == current_stamp {
            entry.checked = checked;

            return match &entry.slot {
                Slot::Loading => {
                    loader.prioritize(path, cover);
                    drop(loader);
                    changes::note_read(decoded_type(cover));
                    (ImageState::Loading, None)
                }
                Slot::Ready(image) => (ImageState::Ready, Some(Arc::clone(image))),
                Slot::Failed => (ImageState::Failed, None),
            };
        }

        // File changed on disk: replace in place and re-decode.
        entry.slot = Slot::Loading;
        entry.stamp = current_stamp;
        entry.checked = checked;
        loader
            .waiting
            .retain(|(p, c, _)| p.as_path() != path || *c != cover);
    } else {
        loader.insert_entry(
            path.to_path_buf(),
            cover,
            Entry {
                slot: Slot::Loading,
                used: tick,
                stamp: current_stamp,
                checked,
            },
        );
    }

    loader
        .waiting
        .push((path.to_path_buf(), cover, current_stamp));
    loader.trim_waiting();

    if loader.workers < WORKERS {
        loader.workers += 1;
        thread::spawn(work);
    }

    drop(loader);
    WAITING.notify_one();

    changes::note_read(decoded_type(cover));

    (ImageState::Loading, None)
}

// decodes what waits, for good
fn work() {
    loop {
        let job = {
            let mut loader = LOADER.locked();

            loop {
                if let Some(job) = loader.pop_waiting() {
                    break job;
                }

                loader = WAITING.wait(loader).unwrap_or_else(PoisonError::into_inner);
            }
        };

        // a decoder that panics on a broken file fails that image, not the worker
        let image = panic::catch_unwind(AssertUnwindSafe(|| read_job(&job)))
            .ok()
            .flatten();

        finish(job, image);
    }
}

/// Returns a ready cached bitmap for `(path, cover)`, or decodes and caches it synchronously.
/// Intended for background decode threads such as wallpaper transitions.
pub fn load_cached_or_decode(path: &Path, cover: Option<(u32, u32)>) -> Option<Arc<Bitmap>> {
    let now = Instant::now();
    let current_stamp = stamp(path);
    let checked = Instant::now();

    {
        let mut loader = LOADER.locked();
        loader.tick += 1;
        let tick = loader.tick;

        if let Some(entry) = loader.get_entry_mut(path, cover) {
            entry.used = tick;
            if entry.stamp == current_stamp || now.saturating_duration_since(entry.checked) < STAMP_TTL {
                if let Slot::Ready(image) = &entry.slot
                    && entry.stamp == current_stamp
                {
                    entry.checked = checked;
                    return Some(Arc::clone(image));
                }
                if matches!(entry.slot, Slot::Failed) && entry.stamp == current_stamp {
                    entry.checked = checked;
                    return None;
                }
            }
        }
    }

    let job = (path.to_path_buf(), cover, current_stamp);
    let decoded = read_job(&job).map(Arc::new);

    let mut loader = LOADER.locked();
    loader.tick += 1;
    let tick = loader.tick;

    let result = if let Some(entry) = loader.get_entry_mut(path, cover)
        && entry.stamp == current_stamp
        && let Slot::Ready(existing) = &entry.slot
    {
        entry.used = tick;
        entry.checked = checked;
        Some(Arc::clone(existing))
    } else {
        let slot = match &decoded {
            Some(image) => Slot::Ready(Arc::clone(image)),
            None => Slot::Failed,
        };
        loader.insert_entry(
            path.to_path_buf(),
            cover,
            Entry {
                slot,
                used: tick,
                stamp: current_stamp,
                checked,
            },
        );
        loader
            .waiting
            .retain(|(p, c, _)| p.as_path() != path || *c != cover);
        if is_thumbnail_cover(cover) {
            loader.trim();
        } else {
            loader.trim_full();
        }
        decoded
    };

    drop(loader);
    changes::mark(decoded_type(cover));
    result
}

fn read_job(job: &Job) -> Option<Bitmap> {
    let (path, cover, _) = job;
    let vector_side = match cover {
        Some((w, h)) if !is_thumbnail_cover(*cover) => {
            let side = (*w).max(*h) as f32;
            if side_fits(side) { side } else { ICON_SIDE }
        }
        _ => ICON_SIDE,
    };

    let image = read_with_side(path, vector_side)?;

    // only the small copy is kept, the full size one is dropped here
    Some(match cover {
        Some((width, height)) => shrink::to_cover(image, *width, *height),
        None => image,
    })
}

fn finish(job: Job, image: Option<Bitmap>) {
    let (path, cover, job_stamp) = job;
    let mut loader = LOADER.locked();

    let Some(entry) = loader.get_entry_mut(&path, cover) else {
        return;
    };

    if entry.stamp != job_stamp {
        return;
    }

    entry.slot = match image {
        Some(image) => Slot::Ready(Arc::new(image)),
        None => Slot::Failed,
    };

    if is_thumbnail_cover(cover) {
        loader.trim();
    } else {
        loader.trim_full();
    }

    drop(loader);

    changes::mark(decoded_type(cover));
}

impl Loader {
    fn get_entry(&self, path: &Path, cover: Option<(u32, u32)>) -> Option<&Entry> {
        self.entries.get(path)?.get(&cover)
    }

    fn get_entry_mut(&mut self, path: &Path, cover: Option<(u32, u32)>) -> Option<&mut Entry> {
        self.entries.get_mut(path)?.get_mut(&cover)
    }

    #[cfg(test)]
    fn contains_entry(&self, path: &Path, cover: Option<(u32, u32)>) -> bool {
        self.get_entry(path, cover).is_some()
    }

    fn insert_entry(&mut self, path: PathBuf, cover: Option<(u32, u32)>, entry: Entry) {
        self.entries.entry(path).or_default().insert(cover, entry);
    }

    fn remove_entry(&mut self, path: &Path, cover: Option<(u32, u32)>) -> Option<Entry> {
        let covers = self.entries.get_mut(path)?;
        let removed = covers.remove(&cover);
        if covers.is_empty() {
            self.entries.remove(path);
        }
        removed
    }

    // moves an image asked again to the back of the queue, so it decodes before older ones
    fn prioritize(&mut self, path: &Path, cover: Option<(u32, u32)>) {
        if let Some(pos) = self
            .waiting
            .iter()
            .position(|(p, c, _)| p.as_path() == path && *c == cover)
        {
            let job = self.waiting.remove(pos);
            self.waiting.push(job);
        }
    }

    // pops the most recently requested full-size decode ahead of any queued thumbnails
    fn pop_waiting(&mut self) -> Option<Job> {
        if let Some(pos) = self
            .waiting
            .iter()
            .rposition(|(_, cover, _)| !is_thumbnail_cover(*cover))
        {
            return Some(self.waiting.remove(pos));
        }

        self.waiting.pop()
    }

    // queued requests past their limit go, the longest unused first
    fn trim_waiting(&mut self) {
        self.trim_waiting_kind(true, QUEUED);
        self.trim_waiting_kind(false, FULL_QUEUED);
    }

    fn trim_waiting_kind(&mut self, thumbnail: bool, limit: usize) {
        while self
            .waiting
            .iter()
            .filter(|k| is_thumbnail_cover(k.1) == thumbnail)
            .count()
            > limit
        {
            let oldest = self
                .waiting
                .iter()
                .enumerate()
                .filter(|(_, k)| is_thumbnail_cover(k.1) == thumbnail)
                .min_by_key(|(_, (path, cover, _))| {
                    self.get_entry(path, *cover).map(|e| e.used).unwrap_or(0)
                })
                .map(|(i, _)| i);

            let Some(pos) = oldest else {
                break;
            };

            let (path, cover, _) = self.waiting.remove(pos);
            self.remove_entry(&path, cover);
        }
    }

    /*
     * keeps at most FULL_UNHELD unheld full-size decodes warm, evicting the longest unused first;
     * held bitmaps and decodes in flight stay
     */
    fn trim_full(&mut self) {
        let mut unheld: Vec<(u64, PathBuf, Option<(u32, u32)>)> = Vec::new();
        for (path, covers) in &self.entries {
            for (cover, entry) in covers {
                if is_thumbnail_cover(*cover) {
                    continue;
                }
                let is_unheld = match &entry.slot {
                    Slot::Ready(image) => Arc::strong_count(image) == 1,
                    Slot::Failed => true,
                    Slot::Loading => false,
                };
                if is_unheld {
                    unheld.push((entry.used, path.clone(), *cover));
                }
            }
        }

        if unheld.len() <= FULL_UNHELD {
            return;
        }

        unheld.sort_unstable_by_key(|(used, ..)| *used);

        let remove = unheld.len() - FULL_UNHELD;
        for (_, path, cover) in unheld.into_iter().take(remove) {
            self.remove_entry(&path, cover);
        }
    }

    fn forget_unheld_matching(&mut self, include_thumbnails: bool) {
        self.entries.retain(|_, covers| {
            covers.retain(|cover, entry| {
                if !include_thumbnails && is_thumbnail_cover(*cover) {
                    return true;
                }

                match &entry.slot {
                    Slot::Ready(kept) => Arc::strong_count(kept) > 1,
                    Slot::Failed => false,
                    Slot::Loading => true,
                }
            });

            !covers.is_empty()
        });
    }

    // drops every unheld full-size entry while preserving held bitmaps, loads in flight, and thumbnails
    fn forget_unheld_full(&mut self) {
        self.forget_unheld_matching(false);
    }

    // drops every unheld entry (full-size and thumbnail) while preserving held bitmaps and loads in flight
    fn forget_unheld(&mut self) {
        self.forget_unheld_matching(true);
    }

    /*
     * small copies past THUMBNAILS or THUMBNAIL_BYTES go, the longest unused first; one a window
     * holds stays, and so does one still decoding. A failed one goes too, so a file being written
     * then is read again later
     */
    fn trim(&mut self) {
        let mut count = 0usize;
        let mut bytes = 0usize;

        for covers in self.entries.values() {
            for (cover, entry) in covers {
                if !is_thumbnail_cover(*cover) {
                    continue;
                }

                let size = match &entry.slot {
                    Slot::Ready(image) => image.bytes(),
                    Slot::Failed => 0,
                    Slot::Loading => continue,
                };

                count += 1;
                bytes += size;
            }
        }

        if count <= THUMBNAILS && bytes <= THUMBNAIL_BYTES {
            return;
        }

        type ThumbnailEviction = (u64, PathBuf, Option<(u32, u32)>, usize);
        let mut unheld: Vec<ThumbnailEviction> = Vec::new();

        for (path, covers) in &self.entries {
            for (cover, entry) in covers {
                if !is_thumbnail_cover(*cover) {
                    continue;
                }

                let (is_unheld, size) = match &entry.slot {
                    Slot::Ready(image) => (Arc::strong_count(image) == 1, image.bytes()),
                    Slot::Failed => (true, 0),
                    Slot::Loading => continue,
                };

                if is_unheld {
                    unheld.push((entry.used, path.clone(), *cover, size));
                }
            }
        }

        unheld.sort_unstable_by_key(|(used, ..)| *used);

        for (_, path, cover, size) in unheld {
            if count <= THUMBNAILS && bytes <= THUMBNAIL_BYTES {
                break;
            }

            self.remove_entry(&path, cover);
            count -= 1;
            bytes -= size;
        }
    }
}

// trims unheld full-size bitmaps down to FULL_UNHELD after a window stops drawing old frames
pub(crate) fn trim_full() {
    LOADER.locked().trim_full();
}

// drops all unheld full-size bitmaps when a layer hides
pub(crate) fn forget_unheld_full() {
    LOADER.locked().forget_unheld_full();
}

// drops all unheld bitmaps (full-size and thumbnails) when a Surface visit finishes
pub(crate) fn forget_unheld() {
    LOADER.locked().forget_unheld();
}

// none for a file that can't be read or decoded, like one still being written
fn read_with_side(path: &Path, vector_side: f32) -> Option<Bitmap> {
    let (width, height, pixels) = decode(path, vector_side)?;

    Some(Bitmap {
        width,
        height,
        pixels: Arc::new(pixels),
    })
}

// tests touching global LOADER take turns with memory::trim_if_due tests
#[cfg(test)]
pub(crate) static TEST_TURN: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    use std::fs;
    use std::time::Duration;

    // a png of one clear pixel at `path`, of `extra` bytes past its end
    fn write_png(path: &Path, extra: usize) {
        write_png_of(path, [0, 0, 0, 0]);

        if extra > 0 {
            let mut bytes = fs::read(path).unwrap();
            bytes.extend(std::iter::repeat_n(0, extra));
            fs::write(path, bytes).unwrap();
        }
    }

    // a png of one pixel of `pixels` at `path`
    fn write_png_of(path: &Path, pixels: [u8; 4]) {
        let file = fs::File::create(path).unwrap();

        let mut encoder = png::Encoder::new(file, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);

        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
    }

    /*
     * an image replaced in place keeps its path, so the cache tells the new file from the old one
     * by its stamp instead of serving the old pixels; an icon overwritten by an update did that
     * forever
     */
    #[test]
    fn a_replaced_file_is_asked_for_again() {
        let path = std::env::temp_dir().join(format!("kanade-replaced-{}.png", std::process::id()));

        write_png(&path, 0);
        let first = stamp(&path).expect("a file written has a stamp");

        // the same path, written again and a byte longer, so both tell it apart
        thread::sleep(Duration::from_millis(10));
        write_png(&path, 1);
        let second = stamp(&path).expect("a file written again has a stamp");

        assert_ne!(
            first, second,
            "a replaced file stamped the same, so its old pixels were served"
        );

        fs::remove_file(&path).unwrap();
    }

    /*
     * the whole path a window takes: a file replaced in place is read again, not answered from the
     * cache with its old pixels, which is what a stamp-less key did forever
     */
    #[test]
    fn a_replaced_file_is_drawn_from_its_new_pixels() {
        let _turn = TEST_TURN.locked();
        let path = std::env::temp_dir().join(format!("kanade-newer-{}.png", std::process::id()));

        // a clear pixel, then an opaque one, at the same path
        write_png(&path, 0);
        let before = wait_for(&path, [0, 0, 0, 0]);

        thread::sleep(Duration::from_millis(10));
        write_png_of(&path, [9, 8, 7, 255]);

        let after = wait_for(&path, [9, 8, 7, 255]);

        assert!(
            !Arc::ptr_eq(&before, &after),
            "a file replaced in place was still drawn from its old pixels"
        );

        fs::remove_file(&path).unwrap();
    }

    // the bitmap a file is drawn from with `want` as its one pixel, waiting while it is read
    fn wait_for(path: &Path, want: [u8; 4]) -> Arc<Bitmap> {
        let started = std::time::Instant::now();

        loop {
            if let Some(image) = load(path, None)
                && image.pixels[..] == want
            {
                return image;
            }

            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the image was never drawn with the pixels it was written with"
            );

            thread::sleep(Duration::from_millis(10));
        }
    }

    // a file gone or unreadable stamps as none, one stamp for every such ask of that path
    #[test]
    fn a_missing_file_stamps_none() {
        let path = std::env::temp_dir().join("kanade-nowhere-at-all.png");

        assert_eq!(stamp(&path), None);
        assert_eq!(stamp(&path), None);
    }

    /*
     * thumbnails waiting for a worker are bounded so a fast scroll past many pictures doesn't keep
     * them queued or decode them after they are gone; one asked for again after eviction re-queues
     * and decodes correctly
     */
    #[test]
    fn queued_thumbnails_are_bounded_and_reload_after_eviction() {
        let _turn = TEST_TURN.locked();
        let path = std::env::temp_dir().join(format!("kanade-queue-{}.png", std::process::id()));
        write_png(&path, 0);

        // overflow the queue with thumbnail requests so older ones are evicted
        for i in 1..=300 {
            let cover = Some((32, i as u32));
            state(&path, cover);
        }

        let evicted_cover = {
            let loader = LOADER.locked();
            let waiting_thumbnails = loader.waiting.iter().filter(|k| k.1.is_some()).count();
            assert!(
                waiting_thumbnails <= QUEUED,
                "waiting thumbnails exceeded the bound: {waiting_thumbnails} > {QUEUED}"
            );

            (1..=300)
                .map(|i| Some((32, i as u32)))
                .find(|cover| !loader.contains_entry(&path, *cover))
                .expect("overflowing the queue must evict older thumbnails")
        };

        // the evicted thumbnail was removed from entries; asking for it again re-queues and loads it
        let started = std::time::Instant::now();
        loop {
            if let Some(image) = load(&path, evicted_cover) {
                assert_eq!(image.pixels[..], [0, 0, 0, 0]);
                break;
            }

            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the evicted thumbnail was never loaded when asked for again"
            );

            thread::sleep(Duration::from_millis(10));
        }

        fs::remove_file(&path).unwrap();
    }

    fn test_entry(slot: Slot, used: u64) -> Entry {
        Entry {
            slot,
            used,
            stamp: None,
            checked: Instant::now(),
        }
    }

    #[test]
    fn full_size_loads_take_priority_and_bound_waiting_and_unheld_entries() {
        let _turn = TEST_TURN.locked();

        assert_ne!(decoded_type(Some((32, 32))), decoded_type(None));
        assert_eq!(decoded_type(None), TypeId::of::<Decoded>());

        let job =
            |name: &str, cover: Option<(u32, u32)>| -> Job { (PathBuf::from(name), cover, None) };

        let mut loader = Loader::default();
        let total_full = FULL_QUEUED + 3;
        for i in 1..=total_full {
            let name = format!("full-{i}.png");
            loader.insert_entry(
                PathBuf::from(&name),
                None,
                test_entry(Slot::Loading, i as u64),
            );
            loader.waiting.push(job(&name, None));
        }

        for i in 1..=2 {
            let name = format!("thumb-{i}.png");
            loader.insert_entry(
                PathBuf::from(&name),
                Some((32, 32)),
                test_entry(Slot::Loading, (total_full + i) as u64),
            );
            loader.waiting.push(job(&name, Some((32, 32))));
        }

        loader.trim_waiting();

        // stale full-size requests are evicted beyond FULL_QUEUED while newer ones and thumbnails stay
        assert_eq!(
            loader.waiting.iter().filter(|k| k.1.is_none()).count(),
            FULL_QUEUED
        );
        for i in 1..=3 {
            assert!(!loader.contains_entry(Path::new(&format!("full-{i}.png")), None));
        }
        for i in 4..=total_full {
            assert!(loader.contains_entry(Path::new(&format!("full-{i}.png")), None));
        }
        assert!(loader.contains_entry(Path::new("thumb-1.png"), Some((32, 32))));
        assert!(loader.contains_entry(Path::new("thumb-2.png"), Some((32, 32))));

        // workers pop the most recent full-size request ahead of queued thumbnails
        assert_eq!(
            loader.pop_waiting(),
            Some(job(&format!("full-{total_full}.png"), None))
        );

        // trim_full bounds unheld completed full-size entries while keeping held, loading, and thumbnails
        let mut cache = Loader::default();
        let held_bitmap = Arc::new(Bitmap::empty());
        cache.insert_entry(
            PathBuf::from("held.png"),
            None,
            test_entry(Slot::Ready(Arc::clone(&held_bitmap)), 1),
        );
        cache.insert_entry(
            PathBuf::from("loading.png"),
            None,
            test_entry(Slot::Loading, 2),
        );
        cache.insert_entry(
            PathBuf::from("thumb.png"),
            Some((64, 64)),
            test_entry(Slot::Ready(Arc::new(Bitmap::empty())), 3),
        );

        // 5 unheld completed full-size entries: 2 oldest (tick 10, 11) should be evicted
        cache.insert_entry(
            PathBuf::from("unheld-1.png"),
            None,
            test_entry(Slot::Ready(Arc::new(Bitmap::empty())), 10),
        );
        cache.insert_entry(
            PathBuf::from("unheld-2-failed.png"),
            None,
            test_entry(Slot::Failed, 11),
        );
        for (i, used) in [(3, 12), (4, 13), (5, 14)] {
            cache.insert_entry(
                PathBuf::from(format!("unheld-{i}.png")),
                None,
                test_entry(Slot::Ready(Arc::new(Bitmap::empty())), used),
            );
        }

        cache.trim_full();

        assert!(!cache.contains_entry(Path::new("unheld-1.png"), None));
        assert!(!cache.contains_entry(Path::new("unheld-2-failed.png"), None));
        for i in 3..=5 {
            assert!(cache.contains_entry(Path::new(&format!("unheld-{i}.png")), None));
        }
        assert!(cache.contains_entry(Path::new("held.png"), None));
        assert!(cache.contains_entry(Path::new("loading.png"), None));
        assert!(cache.contains_entry(Path::new("thumb.png"), Some((64, 64))));

        // forget_unheld_full drops all remaining unheld full-size entries, keeping held, loading, and thumbnails
        cache.forget_unheld_full();

        for i in 3..=5 {
            assert!(!cache.contains_entry(Path::new(&format!("unheld-{i}.png")), None));
        }
        assert!(cache.contains_entry(Path::new("held.png"), None));
        assert!(cache.contains_entry(Path::new("loading.png"), None));
        assert!(cache.contains_entry(Path::new("thumb.png"), Some((64, 64))));

        // finish ignores keys already evicted from LOADER without inserting them back
        let missing = job("evicted-before-finish.png", None);
        finish(missing, Some(Bitmap::empty()));
        assert!(
            !LOADER
                .locked()
                .contains_entry(Path::new("evicted-before-finish.png"), None)
        );

        // global forget_unheld_full drops unheld full-size bitmaps and keeps held ones
        let global_held = Arc::new(Bitmap::empty());
        {
            let mut global = LOADER.locked();
            global.insert_entry(
                PathBuf::from("global-held.png"),
                None,
                test_entry(Slot::Ready(Arc::clone(&global_held)), 100),
            );
            global.insert_entry(
                PathBuf::from("global-unheld.png"),
                None,
                test_entry(Slot::Ready(Arc::new(Bitmap::empty())), 101),
            );
        }
        forget_unheld_full();
        {
            let mut global = LOADER.locked();
            assert!(global.contains_entry(Path::new("global-held.png"), None));
            assert!(!global.contains_entry(Path::new("global-unheld.png"), None));
            global.remove_entry(Path::new("global-held.png"), None);
        }
        drop(global_held);
    }

    #[test]
    fn forget_unheld_evicts_unheld_thumbnails_and_keeps_held_ones() {
        let _turn = TEST_TURN.locked();
        let mut cache = Loader::default();

        let held_thumb = Arc::new(Bitmap::empty());

        cache.insert_entry(
            PathBuf::from("thumb-held.png"),
            Some((64, 64)),
            test_entry(Slot::Ready(Arc::clone(&held_thumb)), 1),
        );
        cache.insert_entry(
            PathBuf::from("thumb-unheld.png"),
            Some((64, 64)),
            test_entry(Slot::Ready(Arc::new(Bitmap::empty())), 2),
        );
        cache.insert_entry(
            PathBuf::from("thumb-failed.png"),
            Some((64, 64)),
            test_entry(Slot::Failed, 3),
        );
        cache.insert_entry(
            PathBuf::from("thumb-loading.png"),
            Some((64, 64)),
            test_entry(Slot::Loading, 4),
        );
        cache.insert_entry(
            PathBuf::from("full-unheld.png"),
            None,
            test_entry(Slot::Ready(Arc::new(Bitmap::empty())), 5),
        );

        cache.forget_unheld();

        assert!(cache.contains_entry(Path::new("thumb-held.png"), Some((64, 64))));
        assert!(cache.contains_entry(Path::new("thumb-loading.png"), Some((64, 64))));
        assert!(!cache.contains_entry(Path::new("thumb-unheld.png"), Some((64, 64))));
        assert!(!cache.contains_entry(Path::new("thumb-failed.png"), Some((64, 64))));
        assert!(!cache.contains_entry(Path::new("full-unheld.png"), None));

        // global forget_unheld evicts unheld thumbnails while keeping held thumbnails
        let global_held_thumb = Arc::new(Bitmap::empty());
        {
            let mut global = LOADER.locked();
            global.insert_entry(
                PathBuf::from("global-thumb-held.png"),
                Some((64, 64)),
                test_entry(Slot::Ready(Arc::clone(&global_held_thumb)), 200),
            );
            global.insert_entry(
                PathBuf::from("global-thumb-unheld.png"),
                Some((64, 64)),
                test_entry(Slot::Ready(Arc::new(Bitmap::empty())), 201),
            );
        }
        forget_unheld();
        {
            let mut global = LOADER.locked();
            assert!(global.contains_entry(Path::new("global-thumb-held.png"), Some((64, 64))));
            assert!(!global.contains_entry(Path::new("global-thumb-unheld.png"), Some((64, 64))));
            global.remove_entry(Path::new("global-thumb-held.png"), Some((64, 64)));
        }
        drop(global_held_thumb);
        drop(held_thumb);
    }

    #[test]
    fn cached_entry_serves_without_restat_until_ttl_expires() {
        let _turn = TEST_TURN.locked();
        let path = std::env::temp_dir().join(format!("kanade-ttl-{}.png", std::process::id()));
        write_png(&path, 0);

        let first = wait_for(&path, [0, 0, 0, 0]);
        write_png_of(&path, [1, 2, 3, 255]);

        // Within STAMP_TTL, load serves the cached bitmap without restatting.
        let cached = load(&path, None).expect("cached bitmap should be served");
        assert!(Arc::ptr_eq(&first, &cached));

        // Expiring the entry's checked timestamp triggers a re-stat and reload.
        {
            let mut loader = LOADER.locked();
            if let Some(entry) = loader.get_entry_mut(&path, None) {
                entry.checked = Instant::now() - STAMP_TTL - Duration::from_millis(1);
            }
        }

        let updated = wait_for(&path, [1, 2, 3, 255]);
        assert!(!Arc::ptr_eq(&first, &updated));

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn monitor_sized_covers_share_full_budget_and_cache_sync_loads() {
        let _turn = TEST_TURN.locked();
        assert!(is_thumbnail_cover(Some((470, 294))));
        assert!(!is_thumbnail_cover(Some((1920, 1080))));
        assert!(!is_thumbnail_cover(Some((2560, 1440))));
        assert!(!is_thumbnail_cover(None));
        assert_eq!(decoded_type(Some((2560, 1440))), decoded_type(None));
        assert_ne!(
            decoded_type(Some((2560, 1440))),
            decoded_type(Some((470, 294)))
        );

        let path = std::env::temp_dir().join(format!("kanade-sync-{}.png", std::process::id()));
        write_png_of(&path, [10, 20, 30, 255]);
        let cover = Some((1920, 1080));

        let first = load_cached_or_decode(&path, cover).expect("sync decode succeeds");
        let second = load_cached_or_decode(&path, cover).expect("sync cache hit succeeds");
        assert!(Arc::ptr_eq(&first, &second));
        let async_hit = load(&path, cover).expect("async load reuses cached sync bitmap");
        assert!(Arc::ptr_eq(&first, &async_hit));

        // Dropping callers and calling forget_unheld_full evicts monitor-sized covers while keeping thumbnails.
        let thumb_cover = Some((64, 64));
        let thumb = load_cached_or_decode(&path, thumb_cover).expect("thumb decode succeeds");
        drop((first, second, async_hit, thumb));
        forget_unheld_full();
        {
            let mut loader = LOADER.locked();
            assert!(!loader.contains_entry(&path, cover));
            assert!(loader.contains_entry(&path, thumb_cover));
            loader.remove_entry(&path, thumb_cover);
        }

        fs::remove_file(&path).unwrap();
    }
}
