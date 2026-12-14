use crate::graphics::image::Bitmap;
use crate::graphics::path::Segment;
use std::path::PathBuf;
use std::sync::Arc;

use ttf_parser::Face;

use crate::graphics::{Area, BezierPath, Cap, Color, Corners, Gradient, Transform};

pub(crate) enum Command {
    // one letter as a picture, at a whole device pixel; x and y are where its baseline starts
    Glyph {
        face: &'static Face<'static>,
        id: u16,
        size: f32,
        color: Color,
        x: f32,
        y: f32,
    },

    // a rounded rectangle, kept as one so the gpu can draw it without tracing its outline
    Rectangle {
        area: Area,
        radius: Corners,
        transform: Transform,
        color: Color,
    },

    // a line along the inside edge of a rounded rectangle
    Border {
        area: Area,
        radius: Corners,
        thickness: f32,
        transform: Transform,
        color: Color,
    },

    Fill {
        path: BezierPath,
        transform: Transform,
        color: Color,
    },

    // the area says where the gradient starts and ends
    Gradient {
        path: BezierPath,
        area: Area,
        transform: Transform,
        gradient: Gradient,
    },

    // a line along the path, centered on it
    Stroke {
        path: BezierPath,
        transform: Transform,
        thickness: f32,
        color: Color,
        cap: Cap,
    },

    Transition {
        frame: crate::style::Transition,
        area: Area,
        radius: Corners,
        transform: Transform,
    },

    // the image is only shown inside the rounded rectangle
    Image {
        image: Arc<Bitmap>,
        transform: Transform,
        area: Area,
        radius: Corners,
        clip_transform: Transform,
    },

    // a soft copy of the rounded rectangle, blur is in logical pixels
    Shadow {
        area: Area,
        radius: Corners,
        transform: Transform,
        color: Color,
        blur: f32,
    },

    // the color inside the clip path, fading out toward the rounded hole
    InnerShadow {
        clip: BezierPath,
        hole: Area,
        radius: Corners,
        transform: Transform,
        color: Color,
        blur: f32,
    },

    // a custom shader run over the area, trimmed to the path when it has one; values are passed to it
    Shader {
        shader: PathBuf,
        values: Vec<[f32; 4]>,
        area: Area,
        path: Option<BezierPath>,
        transform: Transform,
    },

    // erases the inside of the path from what the commands before it drew, strength 1 erases fully
    Cut {
        path: BezierPath,
        transform: Transform,
        strength: f32,
    },

    // commands drawn on their own, then laid over the rest at an opacity
    Group {
        commands: Vec<Command>,
        opacity: f32,
    },

    // commands that only show inside the rounded rectangle
    Clip {
        area: Area,
        radius: Corners,
        transform: Transform,
        commands: Vec<Command>,
    },
}

impl Command {
    // deterministic FNV-1a 64-bit fingerprint over frame dimensions, atlas generation, and commands
    pub(crate) fn fingerprint_frame(
        commands: &[Command],
        width: u32,
        height: u32,
        atlas_drops: u64,
    ) -> u64 {
        let mut hasher = FnvHasher::new();
        hasher.write_u32(width);
        hasher.write_u32(height);
        hasher.write_u64(atlas_drops);
        hasher.write_usize(commands.len());

        for command in commands {
            hash_command(&mut hasher, command);
        }

        hasher.finish()
    }
}

struct FnvHasher(u64);

impl FnvHasher {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    fn new() -> Self {
        Self(Self::OFFSET_BASIS)
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.write_bytes(&[value]);
    }

    fn write_u16(&mut self, value: u16) {
        self.write_bytes(&value.to_le_bytes());
    }

    fn write_u32(&mut self, value: u32) {
        self.write_bytes(&value.to_le_bytes());
    }

    fn write_u64(&mut self, value: u64) {
        self.write_bytes(&value.to_le_bytes());
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }

    fn write_f32(&mut self, value: f32) {
        self.write_u32(value.to_bits());
    }

    fn finish(self) -> u64 {
        self.0
    }
}

fn hash_color(hasher: &mut FnvHasher, color: Color) {
    hasher.write_bytes(&[color.r, color.g, color.b, color.a]);
}

fn hash_area(hasher: &mut FnvHasher, area: Area) {
    hasher.write_f32(area.x);
    hasher.write_f32(area.y);
    hasher.write_f32(area.width);
    hasher.write_f32(area.height);
}

fn hash_corners(hasher: &mut FnvHasher, radius: Corners) {
    hasher.write_f32(radius.top_left);
    hasher.write_f32(radius.top_right);
    hasher.write_f32(radius.bottom_right);
    hasher.write_f32(radius.bottom_left);
    hasher.write_u8(u8::from(radius.continuous));
}

fn hash_transform(hasher: &mut FnvHasher, transform: Transform) {
    hasher.write_f32(transform.sx);
    hasher.write_f32(transform.ky);
    hasher.write_f32(transform.kx);
    hasher.write_f32(transform.sy);
    hasher.write_f32(transform.tx);
    hasher.write_f32(transform.ty);
}

fn hash_path(hasher: &mut FnvHasher, path: &BezierPath) {
    hasher.write_usize(path.segments.len());
    for segment in &path.segments {
        match *segment {
            Segment::MoveTo(x, y) => {
                hasher.write_u8(0);
                hasher.write_f32(x);
                hasher.write_f32(y);
            }
            Segment::LineTo(x, y) => {
                hasher.write_u8(1);
                hasher.write_f32(x);
                hasher.write_f32(y);
            }
            Segment::QuadTo(x1, y1, x, y) => {
                hasher.write_u8(2);
                hasher.write_f32(x1);
                hasher.write_f32(y1);
                hasher.write_f32(x);
                hasher.write_f32(y);
            }
            Segment::CubicTo(x1, y1, x2, y2, x, y) => {
                hasher.write_u8(3);
                hasher.write_f32(x1);
                hasher.write_f32(y1);
                hasher.write_f32(x2);
                hasher.write_f32(y2);
                hasher.write_f32(x);
                hasher.write_f32(y);
            }
            Segment::Close => {
                hasher.write_u8(4);
            }
        }
    }
}

fn hash_gradient(hasher: &mut FnvHasher, gradient: &Gradient) {
    match gradient {
        Gradient::Linear { angle, stops } => {
            hasher.write_u8(0);
            hasher.write_f32(*angle);
            hasher.write_usize(stops.len());
            for &(offset, color) in stops {
                hasher.write_f32(offset);
                hash_color(hasher, color);
            }
        }
        Gradient::Radial { stops } => {
            hasher.write_u8(1);
            hasher.write_usize(stops.len());
            for &(offset, color) in stops {
                hasher.write_f32(offset);
                hash_color(hasher, color);
            }
        }
    }
}

fn hash_cap(hasher: &mut FnvHasher, cap: Cap) {
    let tag = match cap {
        Cap::Butt => 0,
        Cap::Round => 1,
        Cap::Square => 2,
    };
    hasher.write_u8(tag);
}

fn hash_command(hasher: &mut FnvHasher, command: &Command) {
    match command {
        Command::Glyph {
            face,
            id,
            size,
            color,
            x,
            y,
        } => {
            hasher.write_u8(0);
            hasher.write_usize(std::ptr::from_ref(*face) as usize);
            hasher.write_u16(*id);
            hasher.write_f32(*size);
            hash_color(hasher, *color);
            hasher.write_f32(*x);
            hasher.write_f32(*y);
        }
        Command::Rectangle {
            area,
            radius,
            transform,
            color,
        } => {
            hasher.write_u8(1);
            hash_area(hasher, *area);
            hash_corners(hasher, *radius);
            hash_transform(hasher, *transform);
            hash_color(hasher, *color);
        }
        Command::Border {
            area,
            radius,
            thickness,
            transform,
            color,
        } => {
            hasher.write_u8(2);
            hash_area(hasher, *area);
            hash_corners(hasher, *radius);
            hasher.write_f32(*thickness);
            hash_transform(hasher, *transform);
            hash_color(hasher, *color);
        }
        Command::Fill {
            path,
            transform,
            color,
        } => {
            hasher.write_u8(3);
            hash_path(hasher, path);
            hash_transform(hasher, *transform);
            hash_color(hasher, *color);
        }
        Command::Gradient {
            path,
            area,
            transform,
            gradient,
        } => {
            hasher.write_u8(4);
            hash_path(hasher, path);
            hash_area(hasher, *area);
            hash_transform(hasher, *transform);
            hash_gradient(hasher, gradient);
        }
        Command::Stroke {
            path,
            transform,
            thickness,
            color,
            cap,
        } => {
            hasher.write_u8(5);
            hash_path(hasher, path);
            hash_transform(hasher, *transform);
            hasher.write_f32(*thickness);
            hash_color(hasher, *color);
            hash_cap(hasher, *cap);
        }
        Command::Transition {
            frame,
            area,
            radius,
            transform,
        } => {
            hasher.write_u8(13);
            for image in [&frame.from, &frame.to] {
                hasher.write_usize(Arc::as_ptr(image) as usize);
                hasher.write_usize(Arc::as_ptr(&image.pixels) as usize);
            }
            hasher.write_u8(frame.effect as u8);
            hasher.write_f32(frame.progress);
            hasher.write_f32(frame.origin.0);
            hasher.write_f32(frame.origin.1);
            hash_area(hasher, *area);
            hash_corners(hasher, *radius);
            hash_transform(hasher, *transform);
        }
        Command::Image {
            image,
            transform,
            area,
            radius,
            clip_transform,
        } => {
            hasher.write_u8(6);
            hasher.write_usize(Arc::as_ptr(image) as usize);
            hasher.write_usize(Arc::as_ptr(&image.pixels) as usize);
            hasher.write_u32(image.width());
            hasher.write_u32(image.height());
            hash_transform(hasher, *transform);
            hash_area(hasher, *area);
            hash_corners(hasher, *radius);
            hash_transform(hasher, *clip_transform);
        }
        Command::Shadow {
            area,
            radius,
            transform,
            color,
            blur,
        } => {
            hasher.write_u8(7);
            hash_area(hasher, *area);
            hash_corners(hasher, *radius);
            hash_transform(hasher, *transform);
            hash_color(hasher, *color);
            hasher.write_f32(*blur);
        }
        Command::InnerShadow {
            clip,
            hole,
            radius,
            transform,
            color,
            blur,
        } => {
            hasher.write_u8(8);
            hash_path(hasher, clip);
            hash_area(hasher, *hole);
            hash_corners(hasher, *radius);
            hash_transform(hasher, *transform);
            hash_color(hasher, *color);
            hasher.write_f32(*blur);
        }
        Command::Shader {
            shader,
            values,
            area,
            path,
            transform,
        } => {
            hasher.write_u8(9);
            let path_bytes = shader.as_os_str().as_encoded_bytes();
            hasher.write_usize(path_bytes.len());
            hasher.write_bytes(path_bytes);
            hasher.write_usize(values.len());
            for row in values {
                for &component in row {
                    hasher.write_f32(component);
                }
            }
            hash_area(hasher, *area);
            match path {
                None => hasher.write_u8(0),
                Some(path) => {
                    hasher.write_u8(1);
                    hash_path(hasher, path);
                }
            }
            hash_transform(hasher, *transform);
        }
        Command::Cut {
            path,
            transform,
            strength,
        } => {
            hasher.write_u8(10);
            hash_path(hasher, path);
            hash_transform(hasher, *transform);
            hasher.write_f32(*strength);
        }
        Command::Group { commands, opacity } => {
            hasher.write_u8(11);
            hasher.write_f32(*opacity);
            hasher.write_usize(commands.len());
            for child in commands {
                hash_command(hasher, child);
            }
        }
        Command::Clip {
            area,
            radius,
            transform,
            commands,
        } => {
            hasher.write_u8(12);
            hash_area(hasher, *area);
            hash_corners(hasher, *radius);
            hash_transform(hasher, *transform);
            hasher.write_usize(commands.len());
            for child in commands {
                hash_command(hasher, child);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::{PathBuilder, Renderer, Weight, font};

    fn sample_path() -> BezierPath {
        let mut builder = PathBuilder::new();
        builder.move_to(0.0, 0.0);
        builder.line_to(10.0, 0.0);
        builder.cubic_to(12.0, 2.0, 12.0, 8.0, 10.0, 10.0);
        builder.close();
        builder.finish().expect("non-empty path")
    }

    fn sample_rect(x: f32, color: Color) -> Command {
        Command::Rectangle {
            area: Area::new(x, 2.0, 40.0, 20.0),
            radius: Corners::from(4.0),
            transform: Transform::IDENTITY,
            color,
        }
    }

    #[test]
    fn identical_commands_produce_same_fingerprint() {
        let bitmap = Arc::new(Bitmap::empty());
        let build = || {
            vec![
                sample_rect(1.0, Color::RED),
                Command::Border {
                    area: Area::new(0.0, 0.0, 20.0, 20.0),
                    radius: Corners::from(2.0),
                    thickness: 1.5,
                    transform: Transform::IDENTITY,
                    color: Color::WHITE,
                },
                Command::Fill {
                    path: sample_path(),
                    transform: Transform::from_translate(3.0, 4.0),
                    color: Color::BLUE,
                },
                Command::Gradient {
                    path: sample_path(),
                    area: Area::new(0.0, 0.0, 10.0, 10.0),
                    transform: Transform::IDENTITY,
                    gradient: Gradient::linear(90.0, [(0.0, Color::BLACK), (1.0, Color::WHITE)]),
                },
                Command::Stroke {
                    path: sample_path(),
                    transform: Transform::IDENTITY,
                    thickness: 2.0,
                    color: Color::GREEN,
                    cap: Cap::Round,
                },
                Command::Image {
                    image: Arc::clone(&bitmap),
                    transform: Transform::IDENTITY,
                    area: Area::new(0.0, 0.0, 16.0, 16.0),
                    radius: Corners::default(),
                    clip_transform: Transform::IDENTITY,
                },
                Command::Shadow {
                    area: Area::new(0.0, 0.0, 20.0, 20.0),
                    radius: Corners::from(6.0),
                    transform: Transform::IDENTITY,
                    color: Color::rgba(0, 0, 0, 128),
                    blur: 8.0,
                },
                Command::InnerShadow {
                    clip: sample_path(),
                    hole: Area::new(1.0, 1.0, 8.0, 8.0),
                    radius: Corners::from(2.0),
                    transform: Transform::IDENTITY,
                    color: Color::BLACK,
                    blur: 4.0,
                },
                Command::Shader {
                    shader: PathBuf::from("effect.wgsl"),
                    values: vec![[1.0, 2.0, 3.0, 4.0]],
                    area: Area::new(0.0, 0.0, 32.0, 32.0),
                    path: Some(sample_path()),
                    transform: Transform::IDENTITY,
                },
                Command::Cut {
                    path: sample_path(),
                    transform: Transform::IDENTITY,
                    strength: 0.75,
                },
                Command::Group {
                    commands: vec![sample_rect(5.0, Color::WHITE)],
                    opacity: 0.5,
                },
                Command::Clip {
                    area: Area::new(0.0, 0.0, 50.0, 50.0),
                    radius: Corners::from(4.0),
                    transform: Transform::IDENTITY,
                    commands: vec![sample_rect(6.0, Color::BLACK)],
                },
            ]
        };

        let a = Command::fingerprint_frame(&build(), 800, 600, 3);
        let b = Command::fingerprint_frame(&build(), 800, 600, 3);
        assert_eq!(a, b);
    }

    #[test]
    fn different_coords_color_size_or_atlas_changes_fingerprint() {
        let base = vec![sample_rect(10.0, Color::RED)];
        let base_fp = Command::fingerprint_frame(&base, 800, 600, 0);

        let moved = vec![sample_rect(11.0, Color::RED)];
        assert_ne!(base_fp, Command::fingerprint_frame(&moved, 800, 600, 0));

        let recolored = vec![sample_rect(10.0, Color::BLUE)];
        assert_ne!(base_fp, Command::fingerprint_frame(&recolored, 800, 600, 0));

        assert_ne!(base_fp, Command::fingerprint_frame(&base, 801, 600, 0));
        assert_ne!(base_fp, Command::fingerprint_frame(&base, 800, 601, 0));
        assert_ne!(base_fp, Command::fingerprint_frame(&base, 800, 600, 1));
    }

    #[test]
    fn different_text_or_glyph_changes_fingerprint() {
        let face = font::load_weighted(None, Weight::Regular);
        let render_text = |text: &str| {
            let mut renderer = Renderer::new(1.0);
            renderer.text(
                text,
                face,
                14.0,
                Color::WHITE,
                Area::new(0.0, 0.0, 200.0, 30.0),
            );
            renderer.finish()
        };

        let hello_a = render_text("hello");
        let hello_b = render_text("hello");
        let world = render_text("world");

        assert_eq!(
            Command::fingerprint_frame(&hello_a, 400, 100, 0),
            Command::fingerprint_frame(&hello_b, 400, 100, 0),
        );
        assert_ne!(
            Command::fingerprint_frame(&hello_a, 400, 100, 0),
            Command::fingerprint_frame(&world, 400, 100, 0),
        );
    }

    #[test]
    fn transition_redraws_when_either_bitmap_or_effect_inputs_change() {
        use crate::style::Picture;
        let a = Arc::new(Bitmap::empty());
        let b = Arc::new(Bitmap::empty());
        let hash = |from: &Arc<Bitmap>, to: &Arc<Bitmap>, kind, t, origin| {
            let image = crate::Image::transition(from.clone(), to.clone(), kind, t, origin);
            let Some(Picture::Transition(frame)) = image.picture else {
                panic!("missing transition")
            };
            let mut renderer = Renderer::new(1.0);
            renderer.transition(Area::new(0.0, 0.0, 200.0, 100.0), Corners::default(), frame);
            Command::fingerprint_frame(&renderer.finish(), 200, 100, 0)
        };
        let center = (0.5, 0.5);
        let base = hash(&a, &b, "ripple", 0.2, center);
        assert_eq!(base, hash(&a, &b, "ripple", 0.2, center));
        assert_ne!(base, hash(&b, &b, "ripple", 0.2, center));
        assert_ne!(base, hash(&a, &a, "ripple", 0.2, center));
        assert_ne!(base, hash(&a, &b, "outline", 0.2, center));
        assert_ne!(base, hash(&a, &b, "ripple", 0.3, center));
        assert_ne!(base, hash(&a, &b, "ripple", 0.2, (0.7, 0.5)));
    }

    #[test]
    fn different_image_or_shader_uniforms_changes_fingerprint() {
        let img_a = Arc::new(Bitmap::empty());
        let img_b = Arc::new(Bitmap::empty());

        let cmd_a = vec![Command::Image {
            image: img_a,
            transform: Transform::IDENTITY,
            area: Area::new(0.0, 0.0, 10.0, 10.0),
            radius: Corners::default(),
            clip_transform: Transform::IDENTITY,
        }];
        let cmd_b = vec![Command::Image {
            image: img_b,
            transform: Transform::IDENTITY,
            area: Area::new(0.0, 0.0, 10.0, 10.0),
            radius: Corners::default(),
            clip_transform: Transform::IDENTITY,
        }];
        assert_ne!(
            Command::fingerprint_frame(&cmd_a, 100, 100, 0),
            Command::fingerprint_frame(&cmd_b, 100, 100, 0),
        );

        let shader_a = vec![Command::Shader {
            shader: PathBuf::from("a.wgsl"),
            values: vec![[1.0, 0.0, 0.0, 0.0]],
            area: Area::new(0.0, 0.0, 10.0, 10.0),
            path: None,
            transform: Transform::IDENTITY,
        }];
        let shader_b = vec![Command::Shader {
            shader: PathBuf::from("a.wgsl"),
            values: vec![[1.0, 0.0, 0.0, 0.5]],
            area: Area::new(0.0, 0.0, 10.0, 10.0),
            path: None,
            transform: Transform::IDENTITY,
        }];
        assert_ne!(
            Command::fingerprint_frame(&shader_a, 100, 100, 0),
            Command::fingerprint_frame(&shader_b, 100, 100, 0),
        );
    }
}
