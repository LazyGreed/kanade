use wayland_client::{
    Connection, Dispatch, QueueHandle,
    protocol::wl_region::{self, WlRegion},
};

use crate::{InputArea, LayerWindow};

use super::{
    WaylandState,
    layer::{self, Settings},
    redraw::Clear,
    surface::{Content, OpenWindow, Role},
};

impl OpenWindow {
    /*
     * settings changed by input or services reach the compositor before anything is drawn; true
     * when a change is queued that only a commit sends, which the caller makes when it draws no
     * frame to carry it
     */
    pub fn update_surface(&mut self, content: &Content) -> bool {
        // a normal window's title and size are only read when it opens
        let window = match content {
            Content::Layer(window) => window,

            Content::Normal(_) => return false,
        };

        let region_changed = self.update_input_region(window, self.ui_scale);

        // a region in the compositor's logical pixels, so a changed UI scale resends it
        if !window.visible {
            self.blur
                .set(&[], self.role.wl_surface(), &self.compositor, &self.qh);
        } else {
            self.blur.set(
                &compositor_pixels(&window.blur, self.ui_scale),
                self.role.wl_surface(),
                &self.compositor,
                &self.qh,
            );
        }

        // a normal window has no layer settings
        let Role::Layer {
            surface: layer_surface,
            settings: current,
        } = &mut self.role
        else {
            return false;
        };

        let settings = Settings::new(window, self.ui_scale);

        if settings == *current {
            return region_changed;
        }

        let was_visible = current.visible;

        *current = settings;

        layer::apply(layer_surface, &settings);

        if !settings.visible {
            if was_visible {
                self.hide();
            }

            return false;
        }

        true
    }

    // only a changed region is sent, it takes effect with the next commit like the rest
    pub fn update_input_region(&mut self, window: &LayerWindow, ui: f32) -> bool {
        let region = if !window.visible {
            Some(Vec::new())
        } else {
            window
                .input_region
                .as_deref()
                .map(|areas| compositor_pixels(areas, ui))
        };

        if region == self.input_region {
            return false;
        }

        self.input_region = region;

        let surface = self.role.wl_surface();

        // no region set means the whole window takes the pointer again
        let Some(areas) = &self.input_region else {
            surface.set_input_region(None);

            return true;
        };

        let region = self.compositor.create_region(&self.qh, ());

        for area in areas {
            region.add(area.x, area.y, area.width, area.height);
        }

        surface.set_input_region(Some(&region));

        // the surface keeps its own copy, so the region can go right away
        region.destroy();

        true
    }

    fn hide(&mut self) {
        if let Role::Layer { surface, settings } = &mut self.role {
            layer::apply(surface, settings);
        }

        // Present a 1x1 transparent frame to clear visual contents without unmapping.
        // Keeping the surface mapped with exclusive zone 0, empty input region, and size 1x1
        // completely avoids Smithay's unmap configure reset race (wrong configure serial).
        if let Some(mut gpu) = self.gpu.take() {
            gpu.release_images();
            crate::graphics::drain();
            drop(gpu);
            if matches!(self.clear_to_hidden(), Clear::Skipped) {
                self.role.commit();
            }
            self.cpu = None;
            crate::memory::release_visit();
            crate::allocator::trim_heap();
        } else {
            if matches!(self.clear_to_hidden(), Clear::Skipped) {
                self.role.commit();
            }
            if self.cpu.take().is_some() {
                crate::allocator::trim_heap();
            }
        }

        // 0 dimensions while hidden gate drawing until configured again
        self.width = 0;
        self.height = 0;

        // a frame callback asked for before hiding may never come
        self.frame_requested = false;
    }
}

// areas of the virtual space in the compositor's logical pixels, grown to whole ones
fn compositor_pixels(areas: &[InputArea], ui: f32) -> Vec<InputArea> {
    areas
        .iter()
        .map(|area| {
            let left = (area.x as f32 * ui).floor() as i32;
            let top = (area.y as f32 * ui).floor() as i32;
            let right = ((area.x + area.width) as f32 * ui).ceil() as i32;
            let bottom = ((area.y + area.height) as f32 * ui).ceil() as i32;

            InputArea {
                x: left,
                y: top,
                width: right - left,
                height: bottom - top,
            }
        })
        .collect()
}

// a region never sends events, but wayland-client still needs somewhere to send them
impl Dispatch<WlRegion, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &WlRegion,
        _: wl_region::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
