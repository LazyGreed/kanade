use smithay_client_toolkit::shm::{Shm, slot::SlotPool};
use tiny_skia::Pixmap;
use wayland_client::{
    Proxy,
    protocol::{wl_shm::Format, wl_surface::WlSurface},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PixelOrder {
    Rgba,
    Bgra,
}

pub(crate) struct ShmSurface {
    pool: Option<SlotPool>,
    pool_bytes: usize,
    order: PixelOrder,
}

impl ShmSurface {
    pub(crate) fn new() -> Self {
        Self {
            pool: None,
            pool_bytes: 0,
            order: PixelOrder::Bgra,
        }
    }

    pub(crate) fn present(
        &mut self,
        shm: &Shm,
        wl_surface: &WlSurface,
        pixmap: &Pixmap,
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

        // Recreate if uninitialized or if the surface shrank dramatically (>4x oversize).
        if self.pool.is_none() || self.pool_bytes > target_bytes.saturating_mul(4) {
            self.order = if shm.formats().contains(&Format::Abgr8888) {
                PixelOrder::Rgba
            } else {
                PixelOrder::Bgra
            };
            let pool = SlotPool::new(target_bytes, shm)
                .map_err(|err| format!("failed to create wl_shm SlotPool: {err}"))?;
            self.pool = Some(pool);
            self.pool_bytes = target_bytes;
        }

        let pool = self
            .pool
            .as_mut()
            .ok_or_else(|| "wl_shm SlotPool unavailable".to_owned())?;

        let format = match self.order {
            PixelOrder::Rgba => Format::Abgr8888,
            PixelOrder::Bgra => Format::Argb8888,
        };

        let (buffer, canvas) = pool
            .create_buffer(width as i32, height as i32, stride as i32, format)
            .map_err(|err| format!("failed to allocate wl_shm buffer: {err}"))?;

        if canvas.len() < frame_bytes {
            return Err("wl_shm buffer smaller than pixmap frame".to_owned());
        }

        let src = pixmap.data();
        match self.order {
            PixelOrder::Rgba => {
                canvas[..frame_bytes].copy_from_slice(&src[..frame_bytes]);
            }
            PixelOrder::Bgra => {
                rgba_to_bgra(&src[..frame_bytes], &mut canvas[..frame_bytes]);
            }
        }

        buffer
            .attach_to(wl_surface)
            .map_err(|err| format!("failed to attach wl_shm buffer: {err}"))?;

        if wl_surface.version() >= 4 {
            wl_surface.damage_buffer(0, 0, width as i32, height as i32);
        } else {
            wl_surface.damage(0, 0, i32::MAX, i32::MAX);
        }
        wl_surface.commit();

        Ok(())
    }
}

pub(crate) fn rgba_to_bgra(src: &[u8], dst: &mut [u8]) {
    let (to, _) = dst.as_chunks_mut::<4>();
    let (from, _) = src.as_chunks::<4>();
    for (out_px, in_px) in to.iter_mut().zip(from) {
        *out_px = [in_px[2], in_px[1], in_px[0], in_px[3]];
    }
}
