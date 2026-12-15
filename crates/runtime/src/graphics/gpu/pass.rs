use std::cell::OnceCell;

use vello::wgpu::util::{BufferInitDescriptor, DeviceExt};
use vello::wgpu::{
    BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendState, Buffer, BufferBindingType,
    BufferUsages, ColorTargetState, ColorWrites, CommandEncoder, Device, FragmentState, LoadOp,
    Operations, PipelineLayoutDescriptor, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipeline, RenderPipelineDescriptor, ShaderModule, ShaderStages, StoreOp, TextureFormat,
    TextureSampleType, TextureView, TextureViewDimension, VertexState, include_wgsl,
};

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
            cache: None,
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
        encoder: &mut CommandEncoder,
        source: &TextureView,
        target: &TextureView,
        settings: [f32; 4],
    ) {
        self.run_scissored(device, encoder, source, target, settings, None);
    }

    pub(super) fn run_scissored(
        &self,
        device: &Device,
        encoder: &mut CommandEncoder,
        source: &TextureView,
        target: &TextureView,
        settings: [f32; 4],
        scissor: Option<Scissor>,
    ) {
        let clip = scissor.and_then(|s| s.fractional_bounds);
        let create = || {
            let uniform = [settings, clip.unwrap_or_default()];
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
                dynamic = create();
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

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(attachment)],
            ..Default::default()
        });

        let source = source.texture();
        if let Some(Scissor {
            rect: [x, y, width, height],
            ..
        }) = scissor
        {
            pass.set_scissor_rect(x, y, width, height);
        } else if source.size() != target.texture().size() {
            pass.set_scissor_rect(0, 0, source.width(), source.height());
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
