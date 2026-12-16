use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use vello::peniko;
use vello::wgpu::{Device, Texture};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};

use super::{Gpu, texture};

/*
 * dedicated renderer for path-only scenes: prevents vello from collapsing its atlas to
 * 1 texel wide when rendering scenes without images, which would evict glyph and image
 * uploads.
 */
thread_local! {
    static PATHS: RefCell<Paths<Renderer>> = const { RefCell::new(Paths::new()) };
    static ON_PREWARM: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

struct Paths<T> {
    presented: bool,
    renderer: Option<T>,
    worker: Option<JoinHandle<()>>,
    result: Option<Receiver<T>>,
}

impl<T: Send + 'static> Paths<T> {
    const fn new() -> Self {
        Self {
            presented: false,
            renderer: None,
            worker: None,
            result: None,
        }
    }

    fn after_present<F>(&mut self, prepare: impl FnOnce() -> F) -> bool
    where
        F: FnOnce() -> Option<T> + Send + 'static,
    {
        if self.presented {
            return false;
        }
        self.presented = true;
        if self.renderer.is_some() {
            return false;
        }
        let init = prepare();
        let (send, result) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("vello-paths".into())
            .spawn(move || {
                if let Some(renderer) = init() {
                    let _ = send.send(renderer);
                }
            });
        let Ok(worker) = worker else {
            return false;
        };
        self.worker = Some(worker);
        self.result = Some(result);
        true
    }

    fn get(&mut self, fallback: impl FnOnce() -> T) -> &mut T {
        if let Some(worker) = self.worker.take() {
            let start = crate::timing::enabled().then(Instant::now);
            let _ = worker.join();
            self.renderer = self.result.take().and_then(|result| result.try_recv().ok());
            if let Some(start) = start {
                eprintln!(
                    "gpu vello paths wait_ns {} ready {}",
                    start.elapsed().as_nanos(),
                    self.renderer.is_some()
                );
            }
        }
        self.renderer.get_or_insert_with(fallback)
    }

    // First use takes the receiver. Keep the worker handle so a late draw still
    // joins an unfinished build before constructing a replacement.
    fn discard_prewarm(&mut self) -> bool {
        self.result.take().is_some()
    }

    fn release(&mut self) {
        self.renderer = None;
        // Disconnect even an unfinished build. Only a later draw waits for it to
        // exit, so eviction never blocks or races a second build on this device.
        self.result = None;
    }
}

pub(super) fn after_present(device: &Device) {
    PATHS.with_borrow_mut(|paths| {
        if paths.after_present(|| {
            let device = device.clone();
            move || {
                renderer(&device, "paths_background")
                    .inspect_err(|error| eprintln!("kanade: background vello init failed: {error}"))
                    .ok()
            }
        }) {
            crate::memory::pool_used();
            if let Some(schedule) = ON_PREWARM.take() {
                schedule();
            }
        }
    });
}

pub(super) fn release_pool() {
    PATHS.with_borrow_mut(Paths::release);
}

impl Gpu {
    pub(crate) fn on_prewarm(schedule: impl FnOnce() + 'static) {
        ON_PREWARM.set(Some(Box::new(schedule)));
    }

    pub(crate) fn discard_prewarm() -> bool {
        PATHS.with_borrow_mut(Paths::discard_prewarm)
    }

    // vello always clears what it draws into, so it draws apart and the result is laid on top
    pub(super) fn paint(&mut self, scene: &mut Scene, canvas: &Texture, size: (u32, u32)) {
        // the same place in the frame usually gets the same scene as last frame
        let index = self.painting;

        self.painting += 1;

        if let Some(kept) = self.unchanged(index, scene, size).cloned() {
            self.lay(&kept, canvas, 1.0, true);
        } else {
            let scratch = self.take_scratch(size.0, size.1);
            self.render(scene, &scratch);

            self.lay(&scratch, canvas, 1.0, true);

            self.keep(index, scene, scratch);
        }

        scene.reset();
    }

    // Vello overwrites the entire scratch, including any transparent padding.
    pub(super) fn render(&mut self, scene: &Scene, scratch: &Texture) {
        let params = RenderParams {
            base_color: peniko::Color::TRANSPARENT,
            width: scratch.width(),
            height: scratch.height(),
            antialiasing_method: AaConfig::Area,
        };

        let target = texture::view(scratch);

        // vello submits internally on the queue, so flush earlier recorded passes first
        self.frame.flush(&self.device, &self.queue);

        if self.draws_alone(scene) {
            PATHS.with_borrow_mut(|paths| {
                let paths =
                    paths.get(|| renderer(&self.device, "paths").expect("failed to start vello"));

                paths
                    .render_to_texture(&self.device, &self.queue, scene, &target, &params)
                    .expect("failed to draw scene");
            });
        } else {
            // ensure the shared renderer exists before `keep_atlas` marks images/glyphs dirty on it
            {
                let mut vello = self.vello.borrow_mut();
                vello.get_or_insert_with(|| {
                    renderer(&self.device, "shared").expect("failed to start vello")
                });
            }

            // the atlas is dropped when the shared renderer is dropped (shared.rs)
            self.keep_atlas();

            let mut vello = self.vello.borrow_mut();
            let vello = vello.as_mut().expect("vello renderer initialized above");

            vello
                .render_to_texture(&self.device, &self.queue, scene, &target, &params)
                .expect("failed to draw scene");
        }

        crate::memory::pool_used();
        super::drain::intermediate_submission(&self.device, None);
    }

    pub(super) fn lay(
        &mut self,
        source: &Texture,
        canvas: &Texture,
        opacity: f32,
        premultiply: bool,
    ) {
        let premultiply = if premultiply { 1.0 } else { 0.0 };

        let encoder = self.frame.acquire(&self.device);

        self.composite.run(
            &self.device,
            encoder,
            &texture::view(source),
            &texture::view(canvas),
            [opacity, premultiply, 0.0, 0.0],
        );
    }

    /*
     * whether the scene can go to the renderer of its own, which leaves the shared image atlas as
     * it was
     */
    fn draws_alone(&self, scene: &Scene) -> bool {
        resolves_no_resources(scene)
    }
}

/*
 * a scene with no patch in it resolves no late bound resource at all, images and gradients and
 * glyph runs alike, so vello would answer it with a single texel wide image atlas
 */
fn resolves_no_resources(scene: &Scene) -> bool {
    scene.encoding().resources.patches.is_empty()
}

// the options the shared renderer is made with (shared.rs), so a scene draws alike either way
fn renderer(device: &Device, kind: &str) -> Result<Renderer, vello::Error> {
    let options = RendererOptions {
        antialiasing_support: AaSupport::area_only(),
        ..RendererOptions::default()
    };

    let start = crate::timing::enabled().then(Instant::now);
    let renderer = Renderer::new(device, options);
    if let Some(start) = start {
        eprintln!("gpu vello {kind} init_ns {}", start.elapsed().as_nanos());
    }
    renderer
}

#[cfg(test)]
mod tests {
    use vello::kurbo::BezPath;
    use vello::peniko::{
        Blob, ColorStop, Fill, Gradient, ImageAlphaType, ImageBrush, ImageData, ImageFormat,
    };

    use super::*;

    #[test]
    fn paths_needed_before_present_stay_synchronous() {
        let mut paths = Paths::new();
        assert_eq!(*paths.get(|| 1), 1);
        assert!(!paths.after_present(|| || Some(2)));
        assert_eq!(*paths.get(|| unreachable!()), 1);
    }

    #[test]
    fn first_present_hands_off_one_build_even_for_an_early_draw() {
        let mut paths = Paths::new();
        let (send, start) = mpsc::channel();
        assert!(paths.after_present(|| move || start.recv().ok()));
        assert!(!paths.after_present(|| || Some(2)));
        send.send(1).unwrap();
        assert_eq!(*paths.get(|| unreachable!()), 1);
        assert_eq!(*paths.get(|| unreachable!()), 1);
        paths.release();
        assert!(!paths.after_present(|| || Some(2)));
        assert_eq!(*paths.get(|| 3), 3);
    }

    #[test]
    fn eviction_disconnects_an_inflight_build_before_lazy_recreation() {
        let mut paths = Paths::new();
        let (send, start) = mpsc::channel();
        assert!(paths.after_present(|| move || start.recv().ok()));
        paths.release();
        send.send(1).unwrap();
        assert_eq!(*paths.get(|| 2), 2);
    }

    #[test]
    fn prewarm_timeout_keeps_a_motionless_visits_renderer() {
        let mut paths = Paths::new();
        assert!(paths.after_present(|| || Some(1)));
        assert_eq!(*paths.get(|| unreachable!()), 1);
        assert!(!paths.discard_prewarm());
        assert_eq!(*paths.get(|| unreachable!()), 1);
    }

    #[test]
    fn prewarm_timeout_disconnects_only_once_before_lazy_recreation() {
        let mut paths = Paths::new();
        let (send, start) = mpsc::channel();
        assert!(paths.after_present(|| move || start.recv().ok()));
        assert!(paths.discard_prewarm());
        assert!(!paths.discard_prewarm());
        send.send(1).unwrap();
        assert_eq!(*paths.get(|| 2), 2);
    }

    #[test]
    fn failed_background_build_falls_back_once() {
        let mut paths = Paths::new();
        assert!(paths.after_present(|| || None));
        assert_eq!(*paths.get(|| 1), 1);
        assert_eq!(*paths.get(|| unreachable!()), 1);
    }

    fn square() -> BezPath {
        let mut path = BezPath::new();

        path.move_to((0.0, 0.0));
        path.line_to((10.0, 0.0));
        path.line_to((10.0, 10.0));
        path.close_path();

        path
    }

    fn red() -> peniko::Color {
        peniko::Color::from_rgb8(255, 0, 0)
    }

    fn image() -> ImageData {
        ImageData {
            data: Blob::from(vec![255, 0, 0, 255]),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 1,
            height: 1,
        }
    }

    /*
     * vello answers a scene that resolves no image with a one texel atlas, which throws away the
     * images and letters every window put in the shared one; those scenes draw on their own
     */
    #[test]
    fn a_scene_of_paths_alone_leaves_the_shared_atlas_alone() {
        let mut paths = Scene::new();

        paths.fill(Fill::NonZero, Default::default(), red(), None, &square());

        assert!(resolves_no_resources(&paths));

        let mut images = Scene::new();

        images.draw_image(&ImageBrush::new(image()), Default::default());

        assert!(
            !resolves_no_resources(&images),
            "a scene with an image was drawn by the renderer for paths alone"
        );
    }

    // a gradient is a patch but no image, so it keeps the atlas' size: it must not be drawn alone
    #[test]
    fn a_scene_of_a_gradient_stays_on_the_shared_renderer() {
        let gradient = Gradient::new_linear((0.0, 0.0), (10.0, 0.0)).with_stops([
            ColorStop::from((0.0, red())),
            ColorStop::from((1.0, peniko::Color::from_rgb8(0, 0, 255))),
        ]);

        let mut scene = Scene::new();

        scene.fill(
            Fill::NonZero,
            Default::default(),
            &gradient,
            None,
            &square(),
        );

        assert!(
            !resolves_no_resources(&scene),
            "a gradient went to the renderer for paths alone, which has no ramps"
        );
    }
}
