use std::time::Instant;

use vello::Scene;
use vello::wgpu::{
    BlendComponent, BlendFactor, BlendOperation, BlendState, Device, PipelineCache, ShaderModule,
    Texture, TextureFormat,
};

use crate::graphics::{BezierPath, Color, Transform};

use super::pass::Pass;
use super::{Gpu, shape, texture};

impl Gpu {
    // the shape is drawn alone, then as much as it covers is taken away from the canvas
    pub(super) fn cut(
        &mut self,
        canvas: &Texture,
        path: &BezierPath,
        transform: Transform,
        strength: f32,
    ) {
        let mut scene = Scene::new();

        shape::fill(&mut scene, path, transform, Color::WHITE);

        self.erase_covered(&scene, canvas, strength, "cut");
    }

    // takes away from the canvas as much as the scene covers
    pub(super) fn erase_covered(
        &mut self,
        scene: &Scene,
        canvas: &Texture,
        strength: f32,
        kind: &str,
    ) {
        let start = crate::timing::enabled().then(Instant::now);
        let coverage = self.take_scratch(canvas.width(), canvas.height());
        self.render(scene, &coverage);

        // the shape still needs premultiplying, and its alpha is scaled by the strength
        self.erase.run(
            &self.device,
            &mut self.frame,
            &texture::view(&coverage),
            &texture::view(canvas),
            [strength, 1.0, 0.0, 0.0],
        );

        self.give_back(coverage);
        if let Some(start) = start {
            eprintln!(
                "gpu mask {kind} {}x{} elapsed_ns {}",
                canvas.width(),
                canvas.height(),
                start.elapsed().as_nanos()
            );
        }
    }
}

// keeps only the part of the canvas the shape leaves uncovered, whatever color the shape is
pub(super) fn erase(device: &Device, module: &ShaderModule, cache: Option<&PipelineCache>) -> Pass {
    let keep_uncovered = BlendComponent {
        src_factor: BlendFactor::Zero,
        dst_factor: BlendFactor::OneMinusSrcAlpha,
        operation: BlendOperation::Add,
    };

    let blend = BlendState {
        color: keep_uncovered,
        alpha: keep_uncovered,
    };

    Pass::new(
        device,
        module,
        "composite",
        TextureFormat::Rgba8Unorm,
        Some(blend),
        cache,
    )
}
