use std::cell::OnceCell;

use vello::wgpu::util::{BufferInitDescriptor, DeviceExt};
use vello::wgpu::{
    BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendState, Buffer, BufferBindingType,
    BufferUsages, ColorTargetState, ColorWrites, Device, FragmentState, LoadOp, Operations,
    PipelineCache, PipelineLayoutDescriptor, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipeline, RenderPipelineDescriptor, ShaderModule, ShaderStages, StoreOp, TextureFormat,
    TextureSampleType, TextureView, TextureViewDimension, VertexState, include_wgsl,
};

use super::{FrameEncoder, upload::Input};

/*
 * a fragment shader from passes.wgsl reading the source at device coordinates
 */
pub struct Pass {
    pipeline: RenderPipeline,
    inputs: BindGroupLayout,
    opaque: [OnceCell<Buffer>; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Scissor {
    pub rect: [u32; 4],
    pub fractional_bounds: Option<[f32; 4]>,
}

fn draw_rect(source: [u32; 2], target: [u32; 2], rect: Option<[u32; 4]>) -> Option<[u32; 4]> {
    let right = source[0].min(target[0]);
    let bottom = source[1].min(target[1]);
    let [x, y, width, height] = rect.unwrap_or([0, 0, right, bottom]);
    let width = width.min(right.saturating_sub(x));
    let height = height.min(bottom.saturating_sub(y));
    (width > 0 && height > 0).then_some([x, y, width, height])
}

impl Pass {
    pub fn module(device: &Device) -> ShaderModule {
        device.create_shader_module(include_wgsl!("passes.wgsl"))
    }

    pub fn new(
        device: &Device,
        module: &ShaderModule,
        fragment: &str,
        format: TextureFormat,
        blend: Option<BlendState>,
        cache: Option<&PipelineCache>,
    ) -> Self {
        let inputs = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[source_entry(), settings_entry()],
        });

        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&inputs)],
            immediate_size: 0,
        });

        let target = ColorTargetState {
            format,
            blend,
            write_mask: ColorWrites::ALL,
        };

        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: VertexState {
                module,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(FragmentState {
                module,
                entry_point: Some(fragment),
                compilation_options: Default::default(),
                targets: &[Some(target)],
            }),
            multiview_mask: None,
            cache,
        });

        Self {
            pipeline,
            inputs,
            opaque: Default::default(),
        }
    }

    pub fn run(
        &self,
        device: &Device,
        frame: &mut FrameEncoder,
        source: &TextureView,
        target: &TextureView,
        settings: [f32; 4],
    ) {
        self.run_scissored(device, frame, source, target, settings, None);
    }

    pub(super) fn run_scissored(
        &self,
        device: &Device,
        frame: &mut FrameEncoder,
        source: &TextureView,
        target: &TextureView,
        settings: [f32; 4],
        scissor: Option<Scissor>,
    ) {
        let target_size = [target.texture().width(), target.texture().height()];
        let Some([x, y, width, height]) = draw_rect(
            [source.texture().width(), source.texture().height()],
            target_size,
            scissor.map(|s| s.rect),
        ) else {
            return;
        };
        let clip = scissor.and_then(|s| s.fractional_bounds);
        let uniform = [settings, clip.unwrap_or_default()];
        let create = || {
            device.create_buffer_init(&BufferInitDescriptor {
                label: None,
                contents: uniform
                    .map(|v| v.map(f32::to_ne_bytes))
                    .as_flattened()
                    .as_flattened(),
                usage: BufferUsages::UNIFORM,
            })
        };
        let dynamic;
        let settings = match (settings, clip) {
            ([1.0, y @ (0.0 | 1.0), 0.0, 0.0], None) => self.opaque[y as usize].get_or_init(create),
            _ => {
                dynamic = frame.upload(device, Input::Settings, uniform.as_flattened());
                &dynamic
            }
        };

        let inputs = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &self.inputs,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(source),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: settings.as_entire_binding(),
                },
            ],
        });

        // the target keeps what it had, the blend state decides how the new pixels land on it
        let attachment = RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Load,
                store: StoreOp::Store,
            },
        };

        let mut pass = frame
            .acquire(device)
            .begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(attachment)],
                ..Default::default()
            });

        if [width, height] != target_size {
            pass.set_scissor_rect(x, y, width, height);
        }
        pass.set_pipeline(&self.pipeline);

        pass.set_bind_group(0, &inputs, &[]);

        // three corners make one triangle that covers the whole target
        pass.draw(0..3, 0..1);
    }
}

fn source_entry() -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: false },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn settings_entry() -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding: 1,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

#[cfg(test)]
mod tests {
    use super::draw_rect;

    #[test]
    fn resize_limits_each_axis_to_both_textures() {
        let source = [800, 600];
        assert_eq!(draw_rect(source, [640, 480], None), Some([0, 0, 640, 480]));
        assert_eq!(draw_rect(source, [960, 720], None), Some([0, 0, 800, 600]));
        assert_eq!(draw_rect(source, [640, 720], None), Some([0, 0, 640, 600]));
        assert_eq!(draw_rect(source, [960, 480], None), Some([0, 0, 800, 480]));
    }

    #[test]
    fn resize_intersects_explicit_scissors_and_skips_empty_draws() {
        let draw = |rect| draw_rect([800, 600], [640, 720], Some(rect));
        assert_eq!(draw([10, 20, 30, 40]), Some([10, 20, 30, 40]));
        assert_eq!(draw([630, 580, u32::MAX, 80]), Some([630, 580, 10, 20]));
        assert_eq!(draw([650, 10, 30, 40]), None);
        assert_eq!(draw([10, 600, 30, 40]), None);
    }
}
