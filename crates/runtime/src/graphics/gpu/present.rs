use vello::wgpu::{CurrentSurfaceTexture, SurfaceTexture};

use crate::graphics::renderer::Command;

use super::{Gpu, texture};

impl Gpu {
    // false when the frame was skipped, so nothing was committed
    pub(crate) fn draw(&mut self, commands: Vec<Command>, width: u32, height: u32) -> bool {
        self.draw_with_feedback(commands, width, height, || {})
    }

    pub(crate) fn draw_with_feedback(
        &mut self,
        commands: Vec<Command>,
        width: u32,
        height: u32,
        before_present: impl FnOnce(),
    ) -> bool {
        let atlas_drops = self.atlas_drops.get();
        let resized = self.config.width != width || self.config.height != height;
        let atlas_changed = self.atlas_seen != atlas_drops;

        if resized || atlas_changed {
            self.last_frame = None;
        }

        let fingerprint = Command::fingerprint_frame(&commands, width, height, atlas_drops);

        if !commands.is_empty()
            && !resized
            && !atlas_changed
            && self.last_frame == Some(fingerprint)
        {
            return false;
        }

        self.forget_cold();

        if resized {
            self.config.width = width;
            self.config.height = height;

            self.surface.configure(&self.device, &self.config);

            // prior drawing had the old size; a spare of this size, from a previous visit, stays
            self.evict_other_sizes(width, height);
            self.painted.clear();
        }

        let Some(frame) = self.next_frame() else {
            self.last_frame = None;
            return false;
        };

        self.painting = 0;

        let canvas = self.take_canvas(width, height);

        self.run(commands, &canvas);

        let target = frame.texture.create_view(&Default::default());

        self.present.run(
            &self.device,
            &mut self.frame,
            &texture::view(&canvas),
            &target,
            [1.0, 0.0, 0.0, 0.0],
        );

        super::note_submitted(self.frame.submit(&self.queue));
        self.frame.uploads.end_frame();

        self.give_back(canvas);

        self.forget_unshown();

        self.forget_unpainted();

        // presenting attaches the frame to the wayland surface and commits it
        before_present();
        self.queue.present(frame);
        // Cached scenes and quad-only frames also reuse textures and upload buffers.
        crate::memory::pool_used();
        if self.last_frame.is_none() {
            super::flush::after_present(&self.device);
        }

        self.last_frame = Some(fingerprint);

        true
    }

    fn next_frame(&mut self) -> Option<SurfaceTexture> {
        match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) => Some(frame),

            CurrentSurfaceTexture::Suboptimal(frame) => Some(frame),

            // the swapchain no longer fits the surface, a fresh one takes its place
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                self.last_frame = None;
                self.surface.configure(&self.device, &self.config);

                match self.surface.get_current_texture() {
                    CurrentSurfaceTexture::Success(frame) => Some(frame),

                    _ => None,
                }
            }

            // a hidden or busy window skips this frame, the next redraw catches up
            CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => None,

            // already reported to the gpu error log, and the next redraw tries again
            CurrentSurfaceTexture::Validation => None,
        }
    }
}
