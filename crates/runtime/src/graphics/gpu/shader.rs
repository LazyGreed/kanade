use std::borrow::Cow;
use std::fs;
use std::path::Path;

use vello::wgpu::naga::ShaderStage;
use vello::wgpu::{
    BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingType, BlendState,
    BufferBindingType, ColorTargetState, ColorWrites, Device, FragmentState, PipelineCache,
    PipelineLayoutDescriptor, RenderPipeline, RenderPipelineDescriptor, ShaderModule,
    ShaderModuleDescriptor, ShaderSource, ShaderStages, TextureFormat, VertexState,
};

// the runtime's vertex half, which also gives wgsl shaders their inputs
const VERTEX: &str = include_str!("shader.wgsl");

// what a shader that could not be read draws: nothing, as if the rectangle had no shader
const EMPTY: &str = "
@fragment
fn main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}
";

const WGSL_INPUTS: &str = "
@group(0) @binding(0) var<uniform> size: vec2<f32>;
@group(0) @binding(1) var<uniform> time: f32;
@group(0) @binding(3) var<uniform> values: array<vec4<f32>, 16>;
";

const GLSL_INPUTS: &str = "#version 450
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 color;
layout(set = 0, binding = 0) uniform Size { vec2 size; };
layout(set = 0, binding = 1) uniform Time { float time; };
layout(set = 0, binding = 3) uniform Values { vec4 values[16]; };
";

/*
 * a user's fragment shader over a rectangle: it gets uv from 0 to 1 across the rectangle,
 * size in logical pixels, time in seconds, the rectangle's values (16 is VALUE_ROWS), and returns
 * a plain, not premultiplied, color
 */
pub struct Shader {
    pub pipeline: RenderPipeline,
    pub inputs: BindGroupLayout,
}

impl Shader {
    // .glsl and .frag files are glsl, anything else is wgsl; a file that cannot be read draws
    // nothing, since a shader the user deleted or broke must cost its rectangle, not the shell
    pub fn load(device: &Device, path: &Path, cache: Option<&PipelineCache>) -> Self {
        let source = match fs::read_to_string(path) {
            Ok(source) => source,

            Err(error) => {
                eprintln!("kanade: failed to read shader {}: {error}", path.display());

                return Self::wgsl(device, EMPTY, cache);
            }
        };

        let extension = path.extension().and_then(|extension| extension.to_str());

        let is_glsl = matches!(extension, Some("glsl" | "frag"));

        if is_glsl {
            let shader = format!("{GLSL_INPUTS}{source}");

            let fragment = module(
                device,
                ShaderSource::Glsl {
                    shader: Cow::Owned(shader),
                    stage: ShaderStage::Fragment,
                    defines: Default::default(),
                },
            );
            let vertex = module(device, ShaderSource::Wgsl(Cow::Borrowed(VERTEX)));
            Self::built(device, &vertex, &fragment, cache)
        } else {
            Self::wgsl(device, &source, cache)
        }
    }

    fn wgsl(device: &Device, source: &str, cache: Option<&PipelineCache>) -> Self {
        let combined = module(device, ShaderSource::Wgsl(Cow::Owned(wgsl_source(source))));
        Self::built(device, &combined, &combined, cache)
    }

    fn built(
        device: &Device,
        vertex: &ShaderModule,
        fragment: &ShaderModule,
        cache: Option<&PipelineCache>,
    ) -> Self {
        let inputs = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                uniform(0, ShaderStages::FRAGMENT),
                uniform(1, ShaderStages::FRAGMENT),
                uniform(2, ShaderStages::VERTEX),
                uniform(3, ShaderStages::FRAGMENT),
            ],
        });

        let pipeline = pipeline(device, &inputs, vertex, fragment, cache);

        Self { pipeline, inputs }
    }
}

fn wgsl_source(fragment: &str) -> String {
    format!("{VERTEX}{WGSL_INPUTS}{fragment}")
}

fn module(device: &Device, source: ShaderSource) -> ShaderModule {
    device.create_shader_module(ShaderModuleDescriptor {
        label: Some("custom shader"),
        source,
    })
}

fn pipeline(
    device: &Device,
    inputs: &BindGroupLayout,
    vertex: &ShaderModule,
    fragment: &ShaderModule,
    cache: Option<&PipelineCache>,
) -> RenderPipeline {
    let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(inputs)],
        immediate_size: 0,
    });

    // drawn onto a clear texture, so blending turns the plain color into a premultiplied one
    let target = ColorTargetState {
        format: TextureFormat::Rgba8Unorm,
        blend: Some(BlendState::ALPHA_BLENDING),
        write_mask: ColorWrites::ALL,
    };

    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: None,
        layout: Some(&layout),
        vertex: VertexState {
            module: vertex,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(FragmentState {
            module: fragment,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            targets: &[Some(target)],
        }),
        multiview_mask: None,
        cache,
    })
}

fn uniform(binding: u32, visibility: ShaderStages) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

#[test]
fn custom_wgsl_and_fallback_supply_both_pipeline_stages() {
    use vello::wgpu::naga::{
        front::wgsl,
        valid::{Capabilities, ValidationFlags, Validator},
    };

    let fragment = "@fragment fn main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
        return vec4<f32>(uv * size, time, values[0].x);
    }";
    for source in [fragment, EMPTY] {
        let module = wgsl::parse_str(&wgsl_source(source)).unwrap();
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap();
        for (name, stage) in [
            ("vertex", ShaderStage::Vertex),
            ("main", ShaderStage::Fragment),
        ] {
            assert!(
                module
                    .entry_points
                    .iter()
                    .any(|entry| entry.name == name && entry.stage == stage)
            );
        }
    }
}
