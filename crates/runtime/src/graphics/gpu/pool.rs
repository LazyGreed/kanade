use vello::wgpu::{
    Color, LoadOp, Operations, RenderPassColorAttachment, RenderPassDescriptor, StoreOp, Texture,
    TextureUsages,
};

use super::{Gpu, texture};

// Two UHD RGBA8 surfaces fit. Reserve the main canvas first, then Vello scratch,
// then a group canvas if it fits. Independent quotas prevent per-pass eviction churn.
const MAX_SPARE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SPARE_SCRATCH: usize = 4;
// Between animations keep at most 2 MiB of spare canvas + scratch per settled window.
const SETTLED_BYTES: u64 = 2 * 1024 * 1024;

fn settled_budget(canvas: u64) -> (usize, u64) {
    let keep = usize::from(canvas > 0 && canvas <= SETTLED_BYTES);
    let scratch = SETTLED_BYTES - canvas * keep as u64;
    (keep, scratch.min(canvas))
}

pub(super) struct Spare {
    texture: Texture,
    _allocation: crate::diagnostics::Allocation,
    fresh: bool,
}

fn bytes(width: u32, height: u32) -> u64 {
    (u64::from(width) * u64::from(height)).saturating_mul(4)
}

fn budget(canvas: u64) -> (usize, u64) {
    if canvas == 0 || canvas > MAX_SPARE_BYTES {
        return (0, MAX_SPARE_BYTES.min(canvas));
    }
    let scratch = canvas.min(MAX_SPARE_BYTES - canvas);
    let canvases = if canvas <= MAX_SPARE_BYTES / 3 { 2 } else { 1 };
    (canvases, scratch)
}

/*
 * textures the size of the window are needed several times a frame,
 * so finished ones are kept and handed out again instead of allocated
 */
impl Gpu {
    // a reused canvas still holds the last drawing, so it's cleared first
    pub(super) fn take_canvas(&mut self, width: u32, height: u32) -> Texture {
        let Some(canvas) = self.take(width, height, texture::CANVAS) else {
            return texture::canvas(&self.device, width, height);
        };

        self.clear(&canvas);

        canvas
    }

    // vello overwrites every pixel of it, so no clearing needed
    pub(super) fn take_scratch(&mut self, width: u32, height: u32) -> Texture {
        match self.take(width, height, texture::SCRATCH) {
            Some(scratch) => scratch,
            None => texture::scratch(&self.device, width, height),
        }
    }

    pub(super) fn give_back(&mut self, texture: Texture) {
        let usage = texture.usage();
        let (canvases, scratch) = budget(bytes(self.config.width, self.config.height));
        let matching = self.spare.iter().filter(|s| s.texture.usage() == usage);
        if usage == texture::SCRATCH {
            let size = bytes(texture.width(), texture.height());
            if size > scratch {
                return;
            }
            let mut count = 0;
            let mut total = size;
            for spare in matching {
                let t = &spare.texture;
                // Retiring several painted scenes at once should not crowd
                // out other sizes with duplicates of the same bucket.
                if t.width() == texture.width() && t.height() == texture.height() {
                    return;
                }
                total += bytes(t.width(), t.height());
                count += 1;
            }
            while count >= MAX_SPARE_SCRATCH || total > scratch {
                let Some(old) = self.spare.iter().position(|s| s.texture.usage() == usage) else {
                    return;
                };
                let t = self.spare.remove(old).texture;
                total -= bytes(t.width(), t.height());
                count -= 1;
            }
        } else if usage != texture::CANVAS || matching.count() >= canvases {
            return;
        }
        self.spare.push(Spare {
            _allocation: crate::diagnostics::SPARES.rgba(&texture),
            texture,
            fresh: true,
        });
    }

    // A take removes the spare and a return marks it fresh again. Drop buckets
    // that sat unused for an entire submitted frame after a burst.
    pub(crate) fn finish_spares(&mut self) {
        self.spare.retain_mut(|s| std::mem::take(&mut s.fresh));
    }

    pub(crate) fn settle_spares(&mut self) {
        let (mut canvases, mut scratch) =
            settled_budget(bytes(self.config.width, self.config.height));
        self.spare.retain(|spare| {
            let texture = &spare.texture;
            if texture.usage() == texture::CANVAS {
                return std::mem::take(&mut canvases) != 0;
            }
            let size = bytes(texture.width(), texture.height());
            if size > scratch {
                return false;
            }
            scratch -= size;
            true
        });
    }

    pub(crate) fn spare_bytes(&self) -> u64 {
        self.spare
            .iter()
            .map(|s| bytes(s.texture.width(), s.texture.height()))
            .sum()
    }

    pub(super) fn evict_other_sizes(&mut self, width: u32, height: u32) {
        self.spare
            .retain(|s| s.texture.width() == width && s.texture.height() == height);
    }

    // The compositor keeps the presented buffer. Discard intermediate scenes and
    // glyphs here even when the next draw would skip an identical fingerprint.
    pub(crate) fn release_spares(&mut self) {
        self.spare = Vec::new();
        self.painted = Vec::new();
        self.forget_cold();
        self.images.shrink_to_fit();
        self.shown.shrink_to_fit();
        self.drawn.shrink_to_fit();
    }

    pub(crate) fn release_idle_resources(&mut self) {
        self.release_spares();
        self.frame.release_idle_uploads();
    }

    fn take(&mut self, width: u32, height: u32, usage: TextureUsages) -> Option<Texture> {
        let fits = |texture: &Texture| {
            texture.width() == width && texture.height() == height && texture.usage() == usage
        };

        let index = self.spare.iter().position(|s| fits(&s.texture));
        if let Some(index) = index {
            crate::diagnostics::SPARES.hit();
            Some(self.spare.remove(index).texture)
        } else {
            crate::diagnostics::SPARES.miss();
            None
        }
    }

    fn clear(&mut self, canvas: &Texture) {
        let view = texture::view(canvas);

        let attachment = RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(Color::TRANSPARENT),
                store: StoreOp::Store,
            },
        };

        let encoder = self.frame.acquire(&self.device);

        encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(attachment)],
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settled_frames_keep_at_most_one_canvas_and_two_mib_per_window() {
        let bar = bytes(1920, 48);
        let panel = bytes(600, 600);
        let hd = bytes(1920, 1080);
        assert_eq!(settled_budget(bar), (1, bar));
        assert_eq!(settled_budget(panel), (1, SETTLED_BYTES - panel));
        assert_eq!(settled_budget(SETTLED_BYTES), (1, 0));
        assert_eq!(settled_budget(SETTLED_BYTES + 1), (0, SETTLED_BYTES));
        assert_eq!(settled_budget(hd), (0, SETTLED_BYTES));
        for size in [
            0,
            1,
            bar,
            panel,
            hd,
            SETTLED_BYTES,
            SETTLED_BYTES + 1,
            u64::MAX,
        ] {
            let (count, scratch) = settled_budget(size);
            assert!(count <= 1);
            assert!(count as u64 * size + scratch <= SETTLED_BYTES);
        }
    }

    #[test]
    fn active_textures_fit_the_budget_at_every_scale() {
        let hd = bytes(1920, 1080);
        let uhd = bytes(3840, 2160);
        assert_eq!(budget(hd), (2, hd));
        assert_eq!(budget(uhd), (1, uhd));
        assert_eq!(budget(bytes(7680, 4320)), (0, MAX_SPARE_BYTES));
        for size in [
            0,
            hd,
            uhd,
            MAX_SPARE_BYTES / 3 + 1,
            MAX_SPARE_BYTES / 2 + 1,
            MAX_SPARE_BYTES,
            bytes(u32::MAX, u32::MAX),
        ] {
            let (count, scratch) = budget(size);
            assert!(count as u64 * size + scratch <= MAX_SPARE_BYTES);
            assert!(scratch <= size);
        }
    }
}
