use std::sync::Arc;

use crate::graphics::image::{self, Bitmap};

use super::Gpu;

// Keep a few recently unshown GPU textures warm while the window stays visible so stepping
// A -> B -> A hits the uploaded texture; release_images() clears everything on hide/close.
const RETAINED_UNSHOWN: usize = 3;
const RETAINED_UNSHOWN_BYTES: usize = 64 << 20;

fn evict_unshown(unshown: &[(usize, u64, usize)], max_count: usize, max_bytes: usize) -> Vec<usize> {
    let mut ordered = unshown.to_vec();
    ordered.sort_unstable_by(|a, b| b.1.cmp(&a.1));

    let mut kept_count = 0usize;
    let mut kept_bytes = 0usize;
    let mut evict = Vec::new();

    for (key, _, bytes) in ordered {
        if kept_count < max_count && kept_bytes.saturating_add(bytes) <= max_bytes {
            kept_count += 1;
            kept_bytes += bytes;
        } else {
            evict.push(key);
        }
    }

    evict
}

/*
 * a window draws everything it shows every frame, keeping only a tiny bounded LRU of recently
 * unshown images while visible so rapid back-and-forth stepping avoids re-uploading
 */
impl Gpu {
    // hiding skips draw(), so evict all images without discarding reusable drawing resources
    pub(crate) fn release_images(&mut self) {
        if self.shown.is_empty() {
            return;
        }

        let keys: Vec<usize> = self.shown.keys().copied().collect();
        for key in keys {
            self.images.remove(&key);
            self.quads.forget(key);
            self.shown_used.remove(&key);
            self.shown.remove(&key);
        }
        self.drawn.clear();
        image::forget_unheld_full();

        // image textures can now be destroyed even if the window draws no further frames
        let _ = self.device.poll(vello::wgpu::PollType::Poll);
    }

    // keeps the image alive while this window's copies of it are kept
    pub(super) fn note_shown(&mut self, image: &Arc<Bitmap>) {
        let key = Arc::as_ptr(image) as usize;
        self.image_tick = self.image_tick.wrapping_add(1);

        self.shown.entry(key).or_insert_with(|| Arc::clone(image));
        self.shown_used.insert(key, self.image_tick);

        self.drawn.insert(key);
    }

    pub(super) fn forget_unshown(&mut self) {
        let unshown: Vec<(usize, u64, usize)> = self
            .shown
            .iter()
            .filter(|(key, _)| !self.drawn.contains(key))
            .map(|(key, image)| {
                (
                    *key,
                    self.shown_used.get(key).copied().unwrap_or(0),
                    image.pixels.len(),
                )
            })
            .collect();

        let evict = evict_unshown(&unshown, RETAINED_UNSHOWN, RETAINED_UNSHOWN_BYTES);
        let mut removed_any = false;

        for key in evict {
            let Some(image) = self.shown.remove(&key) else {
                continue;
            };
            self.shown_used.remove(&key);
            self.images.remove(&key);
            self.quads.forget(key);

            // drop before trimming so unheld bitmaps reach strong_count == 1
            drop(image);
            removed_any = true;
        }

        self.drawn.clear();

        if removed_any {
            image::trim_full();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::evict_unshown;

    #[test]
    fn unshown_lru_keeps_newest_within_count_and_byte_caps() {
        let items = [
            (1, 10, 10 << 20),
            (2, 20, 10 << 20),
            (3, 30, 10 << 20),
            (4, 40, 10 << 20),
        ];
        assert_eq!(evict_unshown(&items, 3, 64 << 20), vec![1]);

        let large = [
            (1, 10, 40 << 20),
            (2, 20, 40 << 20),
            (3, 30, 10 << 20),
        ];
        assert_eq!(evict_unshown(&large, 3, 64 << 20), vec![1]);

        let oversized = [(1, 10, 96 << 20)];
        assert_eq!(evict_unshown(&oversized, 3, 64 << 20), vec![1]);
    }
}
