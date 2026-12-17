mod cap;
mod color;
pub mod continuous;
// `render_to_pixmap` is used by headless parity tests.
#[allow(dead_code)]
pub(crate) mod cpu;
pub(crate) mod emoji;
pub mod font;
mod geometry;
mod gpu;
mod gradient;
pub mod image;
pub mod letter;
mod outline;
mod path;
mod renderer;
pub(crate) mod shape;
mod transform;
mod weight;

pub use cap::Cap;
pub use color::Color;
pub use geometry::{Area, Corners};
pub use gpu::Gpu;
pub(crate) use gpu::{
    after_frame, drain, is_active as is_gpu_active, release_pool,
    teardown_device as teardown_gpu_if_unused,
};
pub use gradient::Gradient;
pub use outline::Outline;
pub use path::{BezierPath, PathBuilder};
pub(crate) use renderer::Command;
pub use renderer::{Renderer, VALUE_ROWS};
pub use transform::Transform;
pub use weight::Weight;
