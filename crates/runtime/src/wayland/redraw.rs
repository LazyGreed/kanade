use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::FrameCallbackData;
use smithay_client_toolkit::shm::Shm;
use wayland_client::{Proxy, backend::ObjectId};

use crate::clock;
use crate::frame;
use crate::graphics::cpu::{self, CpuBackend};
use crate::graphics::{Command, Gpu, Renderer};
use crate::timing::{self, Timing};

use super::surface::{Content, OpenWindow, View};

thread_local! {
    // Each event loop consumes input on its own thread. A callback clears
    // frame_requested before redraw, so remember which surfaces got more input.
    static INPUT: RefCell<HashSet<ObjectId>> = RefCell::new(HashSet::new());
}

fn queue_input(surface: ObjectId, size: (u32, u32), pending: bool) -> bool {
    if size.0 == 0 || size.1 == 0 {
        return false;
    }
    INPUT.with_borrow_mut(|queued| queued.insert(surface));
    !pending
}

pub(super) fn take_input(surface: ObjectId) -> bool {
    INPUT.with_borrow_mut(|queued| queued.remove(&surface))
}

fn needs_callback(input: bool, moving: bool, pending: bool) -> bool {
    (input || moving) && !pending
}

fn needs_commit(presented: bool, request: bool, changed: bool) -> bool {
    !presented && (request || changed)
}

fn force_gpu_from_env(value: Option<&OsStr>) -> bool {
    matches!(
        value.and_then(OsStr::to_str),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

fn force_gpu() -> bool {
    static FORCE_GPU: OnceLock<bool> = OnceLock::new();
    *FORCE_GPU.get_or_init(|| force_gpu_from_env(std::env::var_os("KANADE_FORCE_GPU").as_deref()))
}

// Surfaces whose drawn command bounding box exceeds ~724x724 physical pixels (e.g. full-monitor
// screenshot selection overlays at 2M-8M px) route to Gpu for 120-144Hz zero-lag interaction,
// while resting/peeking Island (even on a 1384x1144 canvas), Dock, Banners, and OSD stay on
// CpuBackend (0 MiB GPU GEM).
const CPU_MAX_DRAWN_PIXELS: u64 = 524_288;

fn cpu_frame_bounds(
    commands: &[Command],
    buffer_width: u32,
    buffer_height: u32,
    force_gpu: bool,
) -> Option<Option<cpu::DirtyRect>> {
    if force_gpu || !cpu::can_render(commands) {
        return None;
    }
    let bounds = cpu::commands_bounds(commands, buffer_width, buffer_height);
    (bounds.map_or(0, cpu::DirtyRect::area_pixels) <= CPU_MAX_DRAWN_PIXELS).then_some(bounds)
}

#[cfg(test)]
fn should_use_cpu(
    commands: &[Command],
    buffer_width: u32,
    buffer_height: u32,
    force_gpu: bool,
) -> bool {
    cpu_frame_bounds(commands, buffer_width, buffer_height, force_gpu).is_some()
}

pub(super) enum Clear {
    Gpu,
    Buffer,
    Skipped,
}

pub(super) struct PrebuiltView {
    pub started: Instant,
    pub target: Instant,
    pub viewed: Option<Instant>,
    pub content: Content,
    pub reads: crate::changes::Reads,
}

impl OpenWindow {
    pub(super) fn after_frame(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.after_frame();
        } else {
            crate::graphics::after_frame();
        }
    }
    // whether the view drawn says the window is to be shown; a normal window always is
    pub(super) fn shown(&self, content: &Content) -> bool {
        let Content::Layer(window) = content else {
            return true;
        };

        window.visible
    }

    // True when the first input can draw without waiting for a callback.
    pub(super) fn queue_input(&self) -> bool {
        queue_input(
            self.role.wl_surface().id(),
            (self.width, self.height),
            self.frame_requested,
        )
    }

    // one frame: run the view, send its settings, draw it and show it
    pub fn redraw(&mut self, shm: &Shm) {
        self.redraw_with(None, shm);
    }

    pub(super) fn redraw_with(&mut self, prebuilt: Option<PrebuiltView>, shm: &Shm) {
        let input = take_input(self.role.wl_surface().id());

        // views and drawing work in the virtual space, the compositor's pixels over the UI scale
        let ui = self.ui_scale;

        // keep view layout stable while awaiting configure; the live dimensions below gate drawing
        let (w, h) = if self.width == 0 {
            self.configured.unwrap_or((0, 0))
        } else {
            (self.width, self.height)
        };
        let (width, height) = (w as f32 / ui, h as f32 / ui);

        let trace = timing::enabled();
        let (started, target, content, reads, viewed) = match prebuilt {
            Some(prebuilt) => (
                prebuilt.started,
                prebuilt.target,
                prebuilt.content,
                prebuilt.reads,
                prebuilt.viewed,
            ),
            None => {
                let started = Instant::now();

                /*
                 * one instant for the whole frame, moved to where this frame is likely to present:
                 * the views sample it rather than the frame callback's own arrival. A window that is
                 * hidden or unconfigured resets the clock, so no gap across that period teaches it
                 */
                let unconfigured = self.width == 0 || self.height == 0;
                let target = timing::sample(
                    &mut self.frame_clock,
                    started,
                    unconfigured,
                    self.frame_requested,
                );

                clock::set(target);

                let (content, reads) = frame::run_view(|| self.view.run(), width, height);
                let viewed = trace.then(Instant::now);

                (started, target, content, reads, viewed)
            }
        };

        // a later change to one of these services draws this window again
        self.reads = reads;

        let name = content.name();

        self.name = match &self.view {
            View::Normal(shown, ..) => shown,
            _ => name,
        };

        // An unconfigured or hidden window cannot promise its next view's key handler yet.
        self.keyboard_ready.drawn(None);

        // whether a layer change still needs a commit, which only the frame below would make
        let changed = self.update_surface(&content);
        let shown = self.shown(&content);
        if !shown {
            // Hidden layers have no replacement frame to retire their handlers.
            // Keep on_lost until the compositor delivers keyboard leave.
            self.pointer.set_targets(Vec::new());
            self.on_key = None;
        }

        // 0 until the compositor configures the window, and again while it is hidden
        if self.width == 0 || self.height == 0 {
            self.frame_clock.reset();
            clock::clear();

            if changed {
                self.role.commit();
                self.after_frame();
            }

            return;
        }

        /*
         * a hidden window can still be configured, by a layer surface the compositor resized while
         * it is unmapped; presenting a buffer then shows it again, so its view says first
         */
        if !shown {
            self.frame_clock.reset();
            clock::clear();

            return;
        }

        let parts = content.into_parts();

        // a window without a child has nothing to show, which is a mistake but not a crash
        let Some(root) = parts.root else {
            eprintln!("kanade: {name} has no child to draw, see child()");

            self.frame_clock.reset();
            clock::clear();

            if changed {
                self.role.commit();
            }

            return;
        };

        // the output's scale times the UI scale puts the virtual space on the real pixels
        let frame = frame::build(root.as_ref(), width, height, self.scale * ui);

        // some widgets read services while drawing
        self.reads.extend(frame.reads);

        // the handlers are rebuilt with the view, so each frame replaces the last frame's
        self.pointer.set_targets(frame.targets);

        self.on_key = parts.on_key;
        self.on_lost = parts.on_lost;

        // Arm the callback with this commit. Without more input or animation
        // the next callback draws once and stops.
        let request = needs_callback(input, frame.moving, self.frame_requested);
        if request {
            self.ask_for_frame();
        }

        let drawn = trace.then(Instant::now);

        let (presented, hidden_wait) = self.present(frame.renderer, name, shm);
        // A final callback can have the same pixels as its predecessor. Retire
        // burst capacity even when that frame was skipped.
        if !self.frame_requested
            && let Some(gpu) = &mut self.gpu
        {
            gpu.settle_spares();
        }

        // the frame's predicted instant is done; what follows measures real time
        clock::clear();

        self.keyboard_ready
            .drawn(self.on_key.as_ref().and(parts.on_keyboard_ready));

        /*
         * the frame is on screen, so its time is measured; the wait below frees what it held and
         * would otherwise be counted as part of presenting, drain.rs
         */
        let shown = if presented {
            let shown = Instant::now();
            self.after_frame();
            crate::diagnostics::record(shown.duration_since(started));
            Some(shown)
        } else {
            trace.then(Instant::now)
        };
        if let (Some(viewed), Some(drawn), Some(shown)) = (viewed, drawn, shown) {
            let timing = Timing {
                started,
                target,
                viewed,
                drawn,
                presented: shown,
                hidden_wait,
            };
            timing::log(
                name,
                self.width,
                self.height,
                self.last_frame,
                &timing,
                presented,
                self.gpu.as_ref(),
            );
            self.last_frame = Some(started);
        }

        // a skipped frame commits nothing, so the request goes out on its own
        if needs_commit(presented, request, changed) {
            self.role.commit();
        }
    }

    pub fn request_frame(&mut self, shm: &Shm) {
        /*
         * a hidden or unconfigured window gets no frame callbacks,
         * so the view runs right away to see if the window should show
         */
        if self.width == 0 || self.height == 0 {
            self.redraw(shm);

            return;
        }

        if matches!(self.view, View::Normal(..)) {
            if !self.frame_requested {
                self.ask_for_frame();
                self.role.commit();
            }

            return;
        }

        /*
         * a window that wants to hide should do so promptly rather than waiting
         * for a frame callback on a surface that is about to hide.
         */
        let ui = self.ui_scale;
        clock::set(self.frame_clock.probe_now(Instant::now()));

        let (content, _) = frame::run_view(
            || frame::probe_visibility(|| self.view.run()),
            self.width as f32 / ui,
            self.height as f32 / ui,
        );

        clock::clear();

        if !self.shown(&content) {
            self.redraw(shm);

            return;
        }

        // changes that land before the next frame all draw together in it
        if self.frame_requested {
            return;
        }
        self.ask_for_frame();

        self.role.commit();
    }

    // the compositor answers once, when the next frame is due
    fn ask_for_frame(&mut self) {
        if self.frame_requested {
            return;
        }

        self.frame_requested = true;

        let surface = self.role.wl_surface();

        let callback = FrameCallbackData(surface.clone());
        if timing::enabled() {
            surface.frame(
                &self.qh,
                super::compositor::TimedFrame {
                    callback,
                    requested: Instant::now(),
                    name: match self.view {
                        View::Normal(..) => "normal",
                        _ => self.name,
                    },
                },
            );
        } else {
            surface.frame(&self.qh, callback);
        }
    }

    /*
     * false when the gpu skipped the frame, so nothing was committed; the window
     * is measured in the compositor's logical pixels, the buffer in real ones, and the
     * output's scale (not the UI scale, which is in the drawing) goes out with the commit
     * that presenting the frame makes
     */
    fn present(
        &mut self,
        renderer: Renderer,
        name: &'static str,
        shm: &Shm,
    ) -> (bool, Option<Duration>) {
        let mut hidden_wait = None;
        let commands = renderer.finish();

        if commands.is_empty() && (self.viewport.is_some() || (self.width == 1 && self.height == 1))
        {
            let size = (self.width as i32, self.height as i32);
            if self.gpu.is_none() && self.cpu.is_none() && self.hidden_size == Some(size) {
                return (false, None);
            }

            if self.hidden_buffer.is_none() {
                self.hidden_buffer = self.hidden_buffers.create_buffer(&self.qh);
            }

            if self.hidden_buffer.is_some() {
                if let Some(gpu) = self.gpu.take() {
                    hidden_wait = gpu.retire_for_hidden_buffer();
                    // Other windows may still draw with the shared renderer this turn.
                    // The coalesced visit wake releases its pool and trims the heap once.
                    crate::memory::release_visit();
                }
                self.cpu = None;

                if self.attach_hidden_buffer(size.0, size.1) {
                    return (true, hidden_wait);
                }
            }
        }

        let was_hidden = self.hidden_size.take().is_some();
        let (buffer_width, buffer_height) = self.target_buffer_size(self.width, self.height);

        if let Some(frame_rect) =
            cpu_frame_bounds(&commands, buffer_width, buffer_height, force_gpu())
        {
            // Flicker-free Gpu -> Cpu handoff: retire Vulkan WSI (VkSwapchainKHR + VkSurfaceKHR)
            // without committing an intermediate 1x1 buffer, then atomically commit the new wl_shm buffer.
            let retired_gpu = if let Some(gpu) = self.gpu.take() {
                hidden_wait = gpu.retire_for_hidden_buffer();
                crate::memory::release_visit();
                true
            } else {
                false
            };

            let cpu = self.cpu.get_or_insert_with(CpuBackend::new);
            if was_hidden || retired_gpu {
                cpu.invalidate();
            }

            match cpu.present(
                shm,
                self.role.wl_surface(),
                buffer_width,
                buffer_height,
                self.scale * self.ui_scale,
                &commands,
                frame_rect,
            ) {
                Ok(presented) => return (presented, hidden_wait),
                Err(error) => {
                    eprintln!("kanade: cpu present failed ({name}): {error}, falling back to gpu");
                    self.cpu = None;
                }
            }
        }

        // Flicker-free Cpu -> Gpu handoff: keep the last wl_shm buffer displayed while Gpu
        // initializes and presents the first dmabuf, then drop the CPU shm pool immediately.
        let display = self.connection.backend().display_ptr().cast();
        let surface = self.role.wl_surface().id().as_ptr().cast();
        let gpu = self.gpu.get_or_insert_with(|| Gpu::new(display, surface));

        let submitted = if !commands.is_empty()
            && let Some(presentation) = &self.presentation
        {
            gpu.draw_with_feedback(commands, buffer_width, buffer_height, || {
                presentation.request(self.role.wl_surface(), &self.qh, name);
            })
        } else {
            gpu.draw(commands, buffer_width, buffer_height)
        };
        if submitted {
            gpu.finish_spares();
        }
        self.cpu = None;
        (submitted, hidden_wait)
    }

    // draw or attach a transparent 1x1 frame to keep the layer surface mapped without visual artifacts or unmap races
    pub(super) fn clear_to_hidden(&mut self) -> Clear {
        // Attaching a buffer before the compositor's initial `configure` is a wlr-layer-shell protocol error.
        if self.configured.is_none() {
            return Clear::Skipped;
        }

        if self.gpu.is_none() {
            return if self.attach_hidden_buffer(1, 1) {
                self.cpu = None;
                Clear::Buffer
            } else {
                Clear::Skipped
            };
        }

        let (buffer_width, buffer_height) = self.target_buffer_size(1, 1);

        let Some(gpu) = self.gpu.as_mut() else {
            return Clear::Skipped;
        };

        if gpu.draw(Vec::new(), buffer_width, buffer_height) {
            Clear::Gpu
        } else {
            Clear::Skipped
        }
    }

    fn target_buffer_size(&mut self, logical_width: u32, logical_height: u32) -> (u32, u32) {
        if self.fractional.is_some() {
            if let Some(viewport) = &self.viewport {
                viewport.set_destination(logical_width as i32, logical_height as i32);
                self.viewport_scaled = true;
            }

            (
                to_real_pixels(logical_width, self.scale),
                to_real_pixels(logical_height, self.scale),
            )
        } else {
            if self.viewport_scaled
                && let Some(viewport) = &self.viewport
            {
                viewport.set_destination(-1, -1);
                self.viewport_scaled = false;
            }

            // a whole number of pixels per logical pixel, at least one: set_buffer_scale(0)
            // is a protocol error, and a buffer of no pixels shows nothing
            let whole = self.scale.round().max(1.0) as u32;

            self.role.wl_surface().set_buffer_scale(whole as i32);

            (logical_width * whole, logical_height * whole)
        }
    }

    fn attach_hidden_buffer(&mut self, dest_width: i32, dest_height: i32) -> bool {
        // Never attach a wl_shm/spb buffer while Vulkan WSI owns the surface.
        if self.gpu.is_some() {
            return false;
        }

        if self.hidden_buffer.is_none() {
            self.hidden_buffer = self.hidden_buffers.create_buffer(&self.qh);
        }

        let Some(buffer) = &self.hidden_buffer else {
            return false;
        };

        let surface = self.role.wl_surface();
        surface.set_buffer_scale(1);

        if let Some(viewport) = &self.viewport {
            viewport.set_destination(dest_width, dest_height);
            self.viewport_scaled = true;
        }

        surface.attach(Some(buffer), 0, 0);
        surface.damage_buffer(0, 0, 1, 1);
        surface.commit();
        self.hidden_size = Some((dest_width, dest_height));

        true
    }
}

// a logical size in real pixels at a fractional scale
pub(super) fn to_real_pixels(size: u32, scale: f32) -> u32 {
    let pixels = size as f32 * scale;

    (pixels.round() as u32).max(1)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::PathBuf;
    use std::sync::Arc;

    use crate::graphics::cpu::CpuBackend;
    use crate::graphics::image::Bitmap;
    use crate::graphics::{Area, Color, Command, Corners, Transform};

    use super::{
        ObjectId, force_gpu_from_env, needs_callback, needs_commit, queue_input, should_use_cpu,
        take_input,
    };

    #[test]
    fn force_gpu_env_parsing_respects_truthy_values_only() {
        assert!(!force_gpu_from_env(None));
        assert!(!force_gpu_from_env(Some(OsStr::new(""))));
        assert!(!force_gpu_from_env(Some(OsStr::new("0"))));
        assert!(!force_gpu_from_env(Some(OsStr::new("false"))));
        assert!(force_gpu_from_env(Some(OsStr::new("1"))));
        assert!(force_gpu_from_env(Some(OsStr::new("true"))));
        assert!(force_gpu_from_env(Some(OsStr::new("TRUE"))));
        assert!(force_gpu_from_env(Some(OsStr::new("yes"))));
        assert!(force_gpu_from_env(Some(OsStr::new("YES"))));
    }

    #[test]
    fn cpu_routing_respects_can_render_and_force_gpu_override() {
        let ui_commands = vec![Command::Rectangle {
            area: Area::new(0.0, 0.0, 120.0, 40.0),
            radius: Corners::from(12.0),
            transform: Transform::IDENTITY,
            color: Color::WHITE,
        }];
        assert!(should_use_cpu(&ui_commands, 200, 100, false));
        assert!(!should_use_cpu(&ui_commands, 200, 100, true));

        let img = Arc::new(Bitmap::empty());
        let transition_img = crate::Image::transition(img.clone(), img, "ripple", 0.5, (0.5, 0.5));
        let Some(crate::style::Picture::Transition(frame)) = transition_img.picture else {
            panic!("expected transition");
        };
        let transition_commands = vec![Command::Transition {
            frame,
            area: Area::new(0.0, 0.0, 1920.0, 1080.0),
            radius: Corners::default(),
            transform: Transform::IDENTITY,
        }];
        assert!(!should_use_cpu(&transition_commands, 1920, 1080, false));
        assert!(!should_use_cpu(&transition_commands, 1920, 1080, true));

        let custom_shader = vec![Command::Shader {
            shader: PathBuf::from("/nonexistent/custom_user_shader.wgsl"),
            values: vec![],
            area: Area::new(0.0, 0.0, 64.0, 64.0),
            path: None,
            transform: Transform::IDENTITY,
        }];
        assert!(!should_use_cpu(&custom_shader, 200, 200, false));
    }

    #[test]
    fn cpu_routing_routes_large_drawn_overlays_to_gpu_and_keeps_island_pills_on_cpu() {
        // Full-monitor 1920x1080 screenshot selection scrim draws 2.07M physical pixels -> GPU.
        let screenshot_overlay = vec![Command::Rectangle {
            area: Area::new(0.0, 0.0, 1920.0, 1080.0),
            radius: Corners::default(),
            transform: Transform::IDENTITY,
            color: Color::rgba(0, 0, 0, 128),
        }];
        assert!(!should_use_cpu(&screenshot_overlay, 1920, 1080, false));

        // 1384x1144 Island canvas (2x scale) drawing a 400x76 logical media peek pill (~122k px) -> CPU.
        let media_peek = vec![Command::Rectangle {
            area: Area::new(146.0, 8.0, 400.0, 76.0),
            radius: Corners::from(24.0),
            transform: Transform::from_scale(2.0, 2.0),
            color: Color::rgba(24, 24, 28, 220),
        }];
        assert!(should_use_cpu(&media_peek, 1384, 1144, false));

        // Dock bar (500x68 logical at 2x = 136k px) -> CPU.
        let dock_bar = vec![Command::Rectangle {
            area: Area::new(0.0, 0.0, 500.0, 68.0),
            radius: Corners::from(18.0),
            transform: Transform::from_scale(2.0, 2.0),
            color: Color::rgba(24, 24, 28, 220),
        }];
        assert!(should_use_cpu(&dock_bar, 1000, 136, false));
    }

    #[test]
    fn cpu_backend_slot_drops_and_recreates_cleanly() {
        let mut slot: Option<CpuBackend> = None;
        let cpu = slot.get_or_insert_with(CpuBackend::new);
        cpu.invalidate();
        assert!(slot.is_some());

        // Simulates hide() / Cpu -> Gpu handoff freeing wl_shm pool memory.
        assert!(slot.take().is_some());
        assert!(slot.is_none());

        // Simulates later Gpu -> Cpu handoff recreating CpuBackend fresh.
        let cpu = slot.get_or_insert_with(CpuBackend::new);
        cpu.invalidate();
        assert!(slot.is_some());
    }

    #[test]
    fn skipped_input_frame_still_commits_its_callback() {
        let request = needs_callback(true, false, false);
        assert!(needs_commit(false, request, false));
        assert!(!needs_commit(true, request, false));
        assert!(!needs_commit(false, false, false));
        assert!(needs_commit(false, false, true));
    }

    #[test]
    fn first_input_draws_now_then_callbacks_pace_the_burst_and_stop() {
        let surface = ObjectId::null();
        let size = (800, 600);
        assert!(queue_input(surface.clone(), size, false));
        assert!(needs_callback(take_input(surface.clone()), false, false));
        for _ in 0..3 {
            for _ in 0..16 {
                assert!(!queue_input(surface.clone(), size, true));
            }
            assert!(needs_callback(take_input(surface.clone()), false, false));
        }
        assert!(!needs_callback(take_input(surface), false, false));
    }

    #[test]
    fn missing_dimensions_never_arm_input_and_animation_shares_the_callback() {
        let surface = ObjectId::null();
        for size in [(0, 0), (0, 600), (800, 0)] {
            assert!(!queue_input(surface.clone(), size, false));
            assert!(!take_input(surface.clone()));
        }
        assert!(needs_callback(false, true, false));
        assert!(!needs_callback(true, true, true));
    }
}
