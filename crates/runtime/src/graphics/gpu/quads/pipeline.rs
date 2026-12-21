use std::cell::OnceCell;
use std::collections::HashMap;
use std::rc::Rc;

use vello::wgpu::{
    AddressMode, BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout,
    BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingResource, BindingType, BlendState,
    BufferBindingType, ColorTargetState, ColorWrites, Device, FilterMode, FragmentState,
    MipmapFilterMode, PipelineCache, PipelineLayoutDescriptor, Queue, RenderPipeline,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor,
    ShaderModuleDescriptor, ShaderSource, ShaderStages, Texture, TextureFormat, TextureSampleType,
    TextureViewDimension, VertexState,
};

use crate::graphics::gpu::atlas::Atlas;
use crate::graphics::gpu::{picture, texture};
use crate::graphics::image::Bitmap;

use super::Quads;

// stateless quad pipeline objects shared by every window on the device
pub struct QuadsShared {
    pub pipeline: RenderPipeline,
    module: vello::wgpu::ShaderModule,
    pipeline_cache: Option<Rc<PipelineCache>>,
    transition_pipeline: OnceCell<RenderPipeline>,
    pub inputs: BindGroupLayout,
    pub picture_inputs: BindGroupLayout,
    pub sampler: Sampler,
    pub blank: BindGroup,
}

impl QuadsShared {
    pub fn new(device: &Device, queue: &Queue, pipeline_cache: Option<Rc<PipelineCache>>) -> Self {
        let inputs = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[quads_entry(), canvas_entry(), texture_entry(2, false)],
        });

        let picture_inputs = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[texture_entry(0, true), sampler_entry()],
        });

        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&inputs), Some(&picture_inputs)],
            immediate_size: 0,
        });

        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("quads"),
            source: ShaderSource::Wgsl(
                concat!(
                    include_str!("../../continuous.wgsl"),
                    include_str!("../quads.wgsl"),
                    include_str!("../transition.wgsl")
                )
                .into(),
            ),
        });

        let pipeline = make_pipeline(
            device,
            &module,
            &layout,
            "vertex",
            "fragment",
            pipeline_cache.as_deref(),
        );

        // smooth between pixels and between the prepared sizes
        let sampler = device.create_sampler(&SamplerDescriptor {
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            ..Default::default()
        });

        let empty = Bitmap::empty();
        let empty = picture::upload(device, queue, &empty, false);

        let blank = picture_group(device, &picture_inputs, &empty, &sampler);

        Self {
            pipeline,
            module,
            pipeline_cache,
            transition_pipeline: OnceCell::new(),
            inputs,
            picture_inputs,
            sampler,
            blank,
        }
    }

    pub(super) fn transition_pipeline(&self, device: &Device) -> &RenderPipeline {
        self.transition_pipeline.get_or_init(|| {
            let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("image transition"),
                bind_group_layouts: &[
                    Some(&self.inputs),
                    Some(&self.picture_inputs),
                    Some(&self.picture_inputs),
                ],
                immediate_size: 0,
            });
            make_pipeline(
                device,
                &self.module,
                &layout,
                "transition_vertex",
                "transition_fragment",
                self.pipeline_cache.as_deref(),
            )
        })
    }
}

fn make_pipeline(
    device: &Device,
    module: &vello::wgpu::ShaderModule,
    layout: &vello::wgpu::PipelineLayout,
    vertex: &str,
    fragment: &str,
    cache: Option<&PipelineCache>,
) -> RenderPipeline {
    // the canvas holds premultiplied colors, so the quads land on it the same way
    let target = ColorTargetState {
        format: TextureFormat::Rgba8Unorm,
        blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        write_mask: ColorWrites::ALL,
    };

    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: None,
        layout: Some(layout),
        vertex: VertexState {
            module,
            entry_point: Some(vertex),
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
    })
}

impl Quads {
    pub fn new(device: &Device, shared: &Rc<QuadsShared>) -> Self {
        Self {
            shared: Rc::clone(shared),
            picture_inputs: shared.picture_inputs.clone(),
            sampler: shared.sampler.clone(),
            atlas: Atlas::new(device),
            pictures: HashMap::new(),
            waiting: Vec::new(),
            group_bounds: None,
            runs: Vec::new(),
            deferred: Vec::new(),
        }
    }
}

pub fn picture_group(
    device: &Device,
    layout: &BindGroupLayout,
    texture: &Texture,
    sampler: &Sampler,
) -> BindGroup {
    let view = texture::view(texture);

    device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn quads_entry() -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::VERTEX_FRAGMENT,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn canvas_entry() -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding: 1,
        visibility: ShaderStages::VERTEX,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture_entry(binding: u32, filterable: bool) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry() -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding: 1,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Sampler(SamplerBindingType::Filtering),
        count: None,
    }
}

#[test]
#[ignore = "requires a Vulkan adapter"]
fn transition_pipeline_is_lazy_and_shared_across_windows() {
    use crate::graphics::gpu::{FrameEncoder, shared, wait::wait};
    use crate::graphics::{Area, Transform};
    use crate::style::{Image, Picture};

    let adapter = wait(shared::instance().request_adapter(&Default::default())).unwrap();
    let (device, queue) = wait(adapter.request_device(&Default::default())).unwrap();
    let shared = Rc::new(QuadsShared::new(&device, &queue, None));
    let mut first = Quads::new(&device, &shared);
    let mut second = Quads::new(&device, &shared);
    let canvas = texture::canvas(&device, 1, 1);
    let mut frame = FrameEncoder::default();
    let area = Area::new(0.0, 0.0, 1.0, 1.0);
    let from = std::sync::Arc::new(Bitmap::empty());
    first.picture(&device, &queue, &from, area, Default::default());
    first.draw(&device, &queue, &canvas, &mut frame);
    assert!(shared.transition_pipeline.get().is_none());

    let image = Image::transition(from, Bitmap::empty().into(), "fade", 0.5, (0.5, 0.5));
    let Some(Picture::Transition(transition)) = image.picture else {
        panic!("expected a transition");
    };
    let mut draw = |window: &mut Quads| {
        window.transition(
            &device,
            &queue,
            transition.clone(),
            area,
            Default::default(),
            Transform::IDENTITY,
            Default::default(),
        );
        window.draw(&device, &queue, &canvas, &mut frame);
        window.shared.transition_pipeline.get().unwrap().clone()
    };
    let pipeline = draw(&mut first);
    assert_eq!(pipeline, draw(&mut second));
    frame.flush(&device, &queue);
}
