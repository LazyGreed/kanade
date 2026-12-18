use smithay_client_toolkit::shm::{
    Shm,
    slot::{Slot, SlotPool},
};
use tiny_skia::Pixmap;
use wayland_client::{
    Proxy,
    protocol::{wl_shm::Format, wl_surface::WlSurface},
};

use super::paint::DirtyRect;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PixelOrder {
    Rgba,
    Bgra,
}

struct SlotState {
    slot: Slot,
    drawn: Option<DirtyRect>,
}

pub(crate) struct ShmSurface {
    pool: Option<SlotPool>,
    slots: Vec<SlotState>,
    size: (u32, u32),
    pool_bytes: usize,
    order: PixelOrder,
}

impl ShmSurface {
    pub(crate) fn new() -> Self {
        Self {
            pool: None,
            slots: Vec::new(),
            size: (0, 0),
            pool_bytes: 0,
            order: PixelOrder::Bgra,
        }
    }

    pub(crate) fn present(
        &mut self,
        shm: &Shm,
        wl_surface: &WlSurface,
        pixmap: &Pixmap,
        frame_rect: Option<DirtyRect>,
        damage_rect: Option<DirtyRect>,
    ) -> Result<(), String> {
        let width = pixmap.width();
        let height = pixmap.height();
        let stride = width
            .checked_mul(4)
            .ok_or_else(|| "shm stride overflow".to_owned())?;
        let frame_bytes = (stride as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| "shm buffer size overflow".to_owned())?;
        if frame_bytes == 0 {
            return Ok(());
        }

        // Double-buffered capacity so front/back flips avoid pool reallocation.
        let target_bytes = frame_bytes.saturating_mul(2);

        // Recreate on first frame, dimension change, or dramatic shrink (>4x oversize).
        if self.pool.is_none()
            || self.size != (width, height)
            || self.pool_bytes > target_bytes.saturating_mul(4)
        {
            self.order = if shm.formats().contains(&Format::Abgr8888) {
                PixelOrder::Rgba
            } else {
                PixelOrder::Bgra
            };
            self.slots.clear();
            let pool = SlotPool::new(target_bytes, shm)
                .map_err(|err| format!("failed to create wl_shm SlotPool: {err}"))?;
            self.pool = Some(pool);
            self.size = (width, height);
            self.pool_bytes = target_bytes;
        }

        let pool = self
            .pool
            .as_mut()
            .ok_or_else(|| "wl_shm SlotPool unavailable".to_owned())?;

        let slot_idx = if let Some(idx) = self
            .slots
            .iter()
            .position(|state| !state.slot.has_active_buffers())
        {
            idx
        } else {
            let slot = pool
                .new_slot(frame_bytes)
                .map_err(|err| format!("failed to allocate wl_shm slot: {err}"))?;
            self.pool_bytes = pool.len();
            self.slots.push(SlotState { slot, drawn: None });
            self.slots.len() - 1
        };

        let slot_state = &mut self.slots[slot_idx];
        let copy_rect = DirtyRect::union_opt(slot_state.drawn, frame_rect);
        let canvas = slot_state
            .slot
            .canvas(pool)
            .ok_or_else(|| "wl_shm slot unexpectedly active".to_owned())?;

        if canvas.len() < frame_bytes {
            return Err("wl_shm buffer smaller than pixmap frame".to_owned());
        }

        if let Some(rect) = copy_rect {
            copy_dirty_rect(
                pixmap.data(),
                &mut canvas[..frame_bytes],
                width as usize,
                rect,
                self.order,
            );
        }
        slot_state.drawn = frame_rect;

        let format = match self.order {
            PixelOrder::Rgba => Format::Abgr8888,
            PixelOrder::Bgra => Format::Argb8888,
        };

        let buffer = pool
            .create_buffer_in(
                &slot_state.slot,
                width as i32,
                height as i32,
                stride as i32,
                format,
            )
            .map_err(|err| format!("failed to allocate wl_shm buffer: {err}"))?;

        buffer
            .attach_to(wl_surface)
            .map_err(|err| format!("failed to attach wl_shm buffer: {err}"))?;

        if let Some(damage) = damage_rect {
            if wl_surface.version() >= 4 {
                wl_surface.damage_buffer(
                    damage.x0,
                    damage.y0,
                    damage.width() as i32,
                    damage.height() as i32,
                );
            } else {
                wl_surface.damage(0, 0, i32::MAX, i32::MAX);
            }
        }
        wl_surface.commit();

        Ok(())
    }
}

fn copy_dirty_rect(src: &[u8], dst: &mut [u8], width: usize, rect: DirtyRect, order: PixelOrder) {
    let x0 = rect.x0 as usize;
    let x1 = rect.x1 as usize;
    let row_bytes = (x1 - x0) * 4;
    for y in rect.y0 as usize..rect.y1 as usize {
        let start = (y * width + x0) * 4;
        let end = start + row_bytes;
        match order {
            PixelOrder::Rgba => dst[start..end].copy_from_slice(&src[start..end]),
            PixelOrder::Bgra => rgba_to_bgra(&src[start..end], &mut dst[start..end]),
        }
    }
}

pub(crate) fn rgba_to_bgra(src: &[u8], dst: &mut [u8]) {
    let (to, _) = dst.as_chunks_mut::<4>();
    let (from, _) = src.as_chunks::<4>();
    for (out_px, in_px) in to.iter_mut().zip(from) {
        *out_px = [in_px[2], in_px[1], in_px[0], in_px[3]];
    }
}
