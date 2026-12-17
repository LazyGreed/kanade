use std::cell::RefCell;
use std::time::Instant;

use vello::peniko;
use vello::wgpu::{Device, Texture};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};

use super::{Gpu, texture};

/*
 * dedicated renderer for path-only scenes: prevents vello from collapsing its atlas to
 * 1 texel wide when rendering scenes without images, which would evict glyph and image
 * uploads. Lazily initialized on first path-only scene rather than prewarmed on cold start.
 */
thread_local! {
    static PATHS: RefCell<Paths<Renderer>> = const { RefCell::new(Paths::new()) };
}

struct Paths<T> {
    renderer: Option<T>,
}

impl<T> Paths<T> {
    const fn new() -> Self {
        Self { renderer: None }
    }

    fn get(&mut self, fallback: impl FnOnce() -> T) -> &mut T {
        self.renderer.get_or_insert_with(fallback)
    }

    fn release(&mut self) {
        self.renderer = None;
    }
}

pub(super) fn release_pool() {
    PATHS.with_borrow_mut(Paths::release);
}

impl Gpu {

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

                if let Err(error) =
                    paths.render_to_texture(&self.device, &self.queue, scene, &target, &params)
                {
                    eprintln!("kanade: vello paths render failed: {error}");
                }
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

            if let Err(error) =
                vello.render_to_texture(&self.device, &self.queue, scene, &target, &params)
            {
                eprintln!("kanade: vello render failed: {error}");
            }
        }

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

        self.composite.run(
            &self.device,
            &mut self.frame,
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
    fn paths_initializes_lazily_and_rebuilds_after_release() {
        let mut paths = Paths::new();
        assert!(paths.renderer.is_none());
        assert_eq!(*paths.get(|| 1), 1);
        assert_eq!(*paths.get(|| unreachable!()), 1);
        paths.release();
        assert!(paths.renderer.is_none());
        assert_eq!(*paths.get(|| 2), 2);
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
