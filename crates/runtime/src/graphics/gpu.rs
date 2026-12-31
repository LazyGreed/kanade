mod atlas;
mod bounds;
mod clip;
mod convert;
mod cut;
mod dispatch;
mod drain;
mod flush;
mod forget;
mod glyph;
mod gradient;
mod group;
mod image;
mod paint;
mod painted;
mod pass;
mod picture;
mod pipeline_cache;
mod pool;
mod present;
mod quads;
mod shade;
mod shader;
mod shadow;
mod shape;
mod shared;
mod target;
mod texture;
mod upload;
mod wait;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use vello::peniko::ImageData;
use vello::wgpu::{CommandEncoder, Device, Queue, Surface, SurfaceConfiguration};

use crate::graphics::image::Bitmap;

use pass::Pass;
use shader::Shader;
use shared::Shared;

pub(crate) use drain::{after_frame, drain};
pub(crate) use shared::{is_active, release_pool, teardown_device};

/*
 * the only part of the runtime that knows how drawing is done,
 * vello draws the shapes and wgpu runs everything else on the gpu
 */
pub struct Gpu {
    device: Device,
    queue: Queue,

    surface: Surface<'static>,
    config: SurfaceConfiguration,

    // one renderer for every window, see shared.rs
    vello: Rc<RefCell<Option<vello::Renderer>>>,

    // images already turned into vello's form, keyed by where the loaded image lives
    images: HashMap<usize, ImageData>,

    // images this window keeps copies of, the ones it drew this frame, and recency ticks
    shown: HashMap<usize, Arc<Bitmap>>,
    shown_used: HashMap<usize, u64>,
    drawn: HashSet<usize>,
    image_tick: u64,

    // letters already drawn into pictures, none for letters without pixels like a space
    glyphs: HashMap<glyph::GlyphKey, Option<glyph::Glyph>>,

    // the visit whose glyph pictures were dropped; Rest's letters are in the atlas, not here
    glyph_generation: u64,

    quads: quads::Quads,

    // the shared count of atlas drops, and the one this window last sent its images again after
    atlas_drops: Rc<Cell<u64>>,
    atlas_seen: u64,

    // custom shaders, compiled once and kept by the path they were read from
    shaders: Rc<RefCell<HashMap<PathBuf, Rc<Shader>>>>,

    // optional Vulkan pipeline cache persisted across idle teardown
    pipeline_cache: Option<Rc<vello::wgpu::PipelineCache>>,

    // finished canvas and scratch textures waiting to be reused
    spare: Vec<pool::Spare>,

    // last frame's vello results in the order they were painted, and how far this frame got
    painted: Vec<Option<painted::Painted>>,
    painting: usize,

    composite: Rc<Pass>,
    present: Rc<Pass>,
    erase: Rc<Pass>,

    frame: FrameEncoder,

    // per-window double-buffered submission tracking
    submissions: drain::Submissions,

    // fingerprint of the last presented frame, to skip identical consecutive redraws
    last_frame: Option<u64>,
}

/*
 * per-frame command encoder shared across passes and submitted once in present (or flushed right
 * before vello's internal submission or an atlas restart that would overwrite unsubmitted reads)
 */
#[derive(Default)]
pub(super) struct FrameEncoder {
    encoder: Option<CommandEncoder>,
    atlas_used: bool,
    uploads: upload::Uploads,
}

impl FrameEncoder {
    pub(super) fn acquire(&mut self, device: &Device) -> &mut CommandEncoder {
        self.encoder
            .get_or_insert_with(|| device.create_command_encoder(&Default::default()))
    }

    pub(super) fn mark_atlas_used(&mut self) {
        self.atlas_used = true;
    }

    pub(super) fn atlas_used(&self) -> bool {
        self.atlas_used
    }

    pub(super) fn flush(&mut self, device: &Device, queue: &Queue) {
        if self.encoder.is_some() {
            let submission = self.submit(queue);
            drain::intermediate_submission(device, Some(submission));
        }
    }

    fn submit(&mut self, queue: &Queue) -> vello::wgpu::SubmissionIndex {
        self.atlas_used = false;
        let Some(encoder) = self.encoder.take() else {
            // A skipped present pass still needs a submission index for retirement.
            return queue.submit([]);
        };
        if let Some(belt) = &mut self.uploads.belt {
            belt.finish_and_recall_on_submit(&encoder);
        }
        queue.submit([encoder.finish()])
    }
}

impl Gpu {
    // the pointers are libwayland's display and surface, which have to outlive the gpu
    pub fn new(display: *mut c_void, surface: *mut c_void) -> Self {
        let surface = target::create(&shared::instance(), display, surface);

        let shared = shared::get(&surface);

        let config = target::configure(&surface, &shared.adapter);

        let present = shared.present(config.format);
        let quads = quads::Quads::new(&shared.device, &shared.quads);

        let Shared {
            device,
            queue,
            vello,
            atlas_drops,
            composite,
            erase,
            shaders,
            pipeline_cache,
            ..
        } = shared;

        Self {
            device,
            queue,

            surface,
            config,

            vello,

            images: HashMap::new(),
            shown: HashMap::new(),
            shown_used: HashMap::new(),
            drawn: HashSet::new(),
            image_tick: 0,
            glyphs: HashMap::new(),
            glyph_generation: 0,
            quads,
            atlas_drops,
            atlas_seen: 0,

            shaders,
            pipeline_cache: pipeline_cache.as_ref().map(|c| c.handle()),
            spare: Vec::new(),

            painted: Vec::new(),
            painting: 0,

            composite,
            present,
            erase,

            frame: FrameEncoder::default(),
            submissions: drain::Submissions::default(),
            last_frame: None,
        }
    }
}
