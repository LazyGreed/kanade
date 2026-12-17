use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use tiny_skia::{
    BlendMode, Color as SkiaColor, FillRule, FilterQuality, GradientStop, LineCap, LineJoin,
    LinearGradient, Mask, Paint, Path as SkiaPath, PathBuilder as SkiaPathBuilder, Pixmap,
    PixmapPaint, Point, RadialGradient, SpreadMode, Stroke, Transform as SkiaTransform,
};
use ttf_parser::{Face, GlyphId};

use crate::graphics::image::Bitmap;
use crate::graphics::letter::{self, Letter};
use crate::graphics::path::Segment;
use crate::graphics::renderer::Command;
use crate::graphics::{Area, BezierPath, Cap, Color, Corners, Gradient, Transform, emoji};

use super::sdf;

const MAX_GLYPHS: usize = 2048;
const SMALL_IMAGE_PIXELS: usize = 256 * 256;

type GlyphKey = (usize, u16, u32);

struct GlyphCache {
    generation: u64,
    entries: HashMap<GlyphKey, Option<Arc<Letter>>>,
}

impl GlyphCache {
    fn new() -> Self {
        Self {
            generation: 0,
            entries: HashMap::new(),
        }
    }

    fn get(&mut self, face: &'static Face<'static>, id: u16, size: f32) -> Option<Arc<Letter>> {
        let generation = crate::memory::generation();
        if self.generation != generation {
            self.generation = generation;
            self.entries.clear();
        }
        let key = (std::ptr::from_ref(face) as usize, id, size.to_bits());
        if let Some(cached) = self.entries.get(&key) {
            return cached.clone();
        }
        if self.entries.len() >= MAX_GLYPHS {
            self.entries.clear();
        }
        let rasterized = letter::rasterize(face, id, size).map(Arc::new);
        self.entries.insert(key, rasterized.clone());
        rasterized
    }
}

thread_local! {
    static GLYPHS: RefCell<GlyphCache> = RefCell::new(GlyphCache::new());
}

pub(crate) fn can_render(commands: &[Command]) -> bool {
    commands.iter().all(|command| match command {
        Command::Transition { .. } => false,
        Command::Shader { shader, .. } => sdf::identify(shader).is_some(),
        Command::Group { commands, .. } | Command::Clip { commands, .. } => can_render(commands),
        Command::Glyph { .. }
        | Command::Rectangle { .. }
        | Command::Border { .. }
        | Command::Fill { .. }
        | Command::Gradient { .. }
        | Command::Stroke { .. }
        | Command::Image { .. }
        | Command::Shadow { .. }
        | Command::InnerShadow { .. }
        | Command::Cut { .. } => true,
    })
}

pub(crate) fn paint_commands(pixmap: &mut Pixmap, commands: &[Command], clip_mask: Option<&Mask>) {
    for command in commands {
        paint_command(pixmap, command, clip_mask);
    }
}

fn paint_command(pixmap: &mut Pixmap, command: &Command, clip_mask: Option<&Mask>) {
    match command {
        Command::Glyph {
            face,
            id,
            size,
            color,
            x,
            y,
        } => draw_glyph(pixmap, face, *id, *size, *color, *x, *y, clip_mask),

        Command::Rectangle {
            area,
            radius,
            transform,
            color,
        } => draw_rectangle(pixmap, *area, *radius, *transform, *color, clip_mask),

        Command::Border {
            area,
            radius,
            thickness,
            transform,
            color,
        } => draw_border(
            pixmap,
            *area,
            *radius,
            *thickness,
            *transform,
            *color,
            clip_mask,
        ),

        Command::Fill {
            path,
            transform,
            color,
        } => draw_fill(pixmap, path, *transform, *color, clip_mask),

        Command::Gradient {
            path,
            area,
            transform,
            gradient,
        } => draw_gradient(pixmap, path, *area, *transform, gradient, clip_mask),

        Command::Stroke {
            path,
            transform,
            thickness,
            color,
            cap,
        } => draw_stroke(pixmap, path, *transform, *thickness, *color, *cap, clip_mask),

        Command::Image {
            image,
            transform,
            area,
            radius,
            clip_transform,
        } => draw_image(
            pixmap,
            image,
            *transform,
            *area,
            *radius,
            *clip_transform,
            clip_mask,
        ),

        Command::Shadow {
            area,
            radius,
            transform,
            color,
            blur,
        } => draw_shadow(pixmap, *area, *radius, *transform, *color, *blur, clip_mask),

        Command::InnerShadow {
            clip,
            hole,
            radius,
            transform,
            color,
            blur,
        } => draw_inner_shadow(
            pixmap,
            clip,
            *hole,
            *radius,
            *transform,
            *color,
            *blur,
            clip_mask,
        ),

        Command::Shader {
            shader,
            values,
            area,
            path,
            transform,
        } => {
            let Some(kind) = sdf::identify(shader) else {
                return;
            };
            if let Some(outline) = path {
                let Some(mask) =
                    build_path_mask(pixmap.width(), pixmap.height(), outline, *transform, clip_mask)
                else {
                    return;
                };
                sdf::render(kind, pixmap, values, *area, *transform, Some(&mask));
            } else {
                sdf::render(kind, pixmap, values, *area, *transform, clip_mask);
            }
        }

        Command::Cut {
            path,
            transform,
            strength,
        } => draw_cut(pixmap, path, *transform, *strength, clip_mask),

        Command::Group { commands, opacity } => {
            draw_group(pixmap, commands, *opacity, clip_mask);
        }

        Command::Clip {
            area,
            radius,
            transform,
            commands,
        } => draw_clip(pixmap, *area, *radius, *transform, commands, clip_mask),

        Command::Transition { .. } => {}
    }
}

#[inline]
fn skia_color(c: Color) -> SkiaColor {
    SkiaColor::from_rgba8(c.r, c.g, c.b, c.a)
}

#[inline]
fn skia_transform(t: Transform) -> SkiaTransform {
    SkiaTransform::from_row(t.sx, t.ky, t.kx, t.sy, t.tx, t.ty)
}

fn push_bezier(pb: &mut SkiaPathBuilder, path: &BezierPath) {
    for &seg in &path.segments {
        match seg {
            Segment::MoveTo(x, y) => pb.move_to(x, y),
            Segment::LineTo(x, y) => pb.line_to(x, y),
            Segment::QuadTo(x1, y1, x, y) => pb.quad_to(x1, y1, x, y),
            Segment::CubicTo(x1, y1, x2, y2, x, y) => pb.cubic_to(x1, y1, x2, y2, x, y),
            Segment::Close => pb.close(),
        }
    }
}

fn to_skia_path(path: &BezierPath) -> Option<SkiaPath> {
    let mut pb = SkiaPathBuilder::new();
    push_bezier(&mut pb, path);
    pb.finish()
}

fn solid_paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(skia_color(color));
    paint.anti_alias = true;
    paint
}

fn intersect_mask(dst: &mut Mask, outer: &Mask) {
    let dst_data = dst.data_mut();
    let outer_data = outer.data();
    for (d, &o) in dst_data.iter_mut().zip(outer_data) {
        *d = ((u16::from(*d) * u16::from(o) + 127) / 255) as u8;
    }
}

fn build_path_mask(
    width: u32,
    height: u32,
    path: &BezierPath,
    transform: Transform,
    outer: Option<&Mask>,
) -> Option<Mask> {
    let skia_path = to_skia_path(path)?;
    let mut mask = Mask::new(width, height)?;
    mask.fill_path(&skia_path, FillRule::Winding, true, skia_transform(transform));
    if let Some(outer) = outer {
        intersect_mask(&mut mask, outer);
    }
    Some(mask)
}

fn build_area_mask(
    width: u32,
    height: u32,
    area: Area,
    radius: Corners,
    transform: Transform,
    outer: Option<&Mask>,
) -> Option<Mask> {
    if area.width <= 0.0 || area.height <= 0.0 {
        return None;
    }
    let path = area.trace(radius)?;
    build_path_mask(width, height, &path, transform, outer)
}

fn draw_rectangle(
    pixmap: &mut Pixmap,
    area: Area,
    radius: Corners,
    transform: Transform,
    color: Color,
    clip_mask: Option<&Mask>,
) {
    if area.width <= 0.0 || area.height <= 0.0 || color.a == 0 {
        return;
    }
    let Some(path) = area.trace(radius) else {
        return;
    };
    let Some(skia_path) = to_skia_path(&path) else {
        return;
    };
    let paint = solid_paint(color);
    pixmap.fill_path(
        &skia_path,
        &paint,
        FillRule::Winding,
        skia_transform(transform),
        clip_mask,
    );
}

fn draw_border(
    pixmap: &mut Pixmap,
    area: Area,
    radius: Corners,
    thickness: f32,
    transform: Transform,
    color: Color,
    clip_mask: Option<&Mask>,
) {
    if thickness <= 0.0 || area.width <= 0.0 || area.height <= 0.0 || color.a == 0 {
        return;
    }
    let Some(outer) = area.trace(radius) else {
        return;
    };
    let mut pb = SkiaPathBuilder::new();
    push_bezier(&mut pb, &outer);

    let inner = Area::new(
        area.x + thickness,
        area.y + thickness,
        area.width - 2.0 * thickness,
        area.height - 2.0 * thickness,
    );
    let fill_rule = if inner.width > 0.0 && inner.height > 0.0 {
        if let Some(hole) = inner.trace(radius.map(|r| (r - thickness).max(0.0))) {
            push_bezier(&mut pb, &hole);
        }
        FillRule::EvenOdd
    } else {
        FillRule::Winding
    };

    let Some(skia_path) = pb.finish() else {
        return;
    };
    let paint = solid_paint(color);
    pixmap.fill_path(
        &skia_path,
        &paint,
        fill_rule,
        skia_transform(transform),
        clip_mask,
    );
}

fn draw_fill(
    pixmap: &mut Pixmap,
    path: &BezierPath,
    transform: Transform,
    color: Color,
    clip_mask: Option<&Mask>,
) {
    if color.a == 0 {
        return;
    }
    let Some(skia_path) = to_skia_path(path) else {
        return;
    };
    let paint = solid_paint(color);
    pixmap.fill_path(
        &skia_path,
        &paint,
        FillRule::Winding,
        skia_transform(transform),
        clip_mask,
    );
}

fn draw_gradient(
    pixmap: &mut Pixmap,
    path: &BezierPath,
    area: Area,
    transform: Transform,
    gradient: &Gradient,
    clip_mask: Option<&Mask>,
) {
    let Some(skia_path) = to_skia_path(path) else {
        return;
    };

    let stops = match gradient {
        Gradient::Linear { stops, .. } | Gradient::Radial { stops } => stops,
    };
    if stops.is_empty() {
        return;
    }
    if stops.len() == 1 {
        let paint = solid_paint(stops[0].1);
        pixmap.fill_path(
            &skia_path,
            &paint,
            FillRule::Winding,
            skia_transform(transform),
            clip_mask,
        );
        return;
    }

    let skia_stops: Vec<GradientStop> = stops
        .iter()
        .map(|&(offset, color)| GradientStop::new(offset.clamp(0.0, 1.0), skia_color(color)))
        .collect();

    let shader = match gradient {
        Gradient::Linear { angle, .. } => {
            let (sin, cos) = angle.to_radians().sin_cos();
            let half_length = (area.width * sin.abs() + area.height * cos.abs()) / 2.0;
            let center_x = area.x + area.width / 2.0;
            let center_y = area.y + area.height / 2.0;
            let step_x = sin * half_length;
            let step_y = -cos * half_length;
            let start = Point::from_xy(center_x - step_x, center_y - step_y);
            let end = Point::from_xy(center_x + step_x, center_y + step_y);
            LinearGradient::new(
                start,
                end,
                skia_stops,
                SpreadMode::Pad,
                SkiaTransform::identity(),
            )
        }
        Gradient::Radial { .. } => {
            let center = Point::from_xy(area.x + area.width / 2.0, area.y + area.height / 2.0);
            let radius = area.width.hypot(area.height) / 2.0;
            if radius <= 0.0 {
                None
            } else {
                RadialGradient::new(
                    center,
                    0.0,
                    center,
                    radius,
                    skia_stops,
                    SpreadMode::Pad,
                    SkiaTransform::identity(),
                )
            }
        }
    };

    let paint = match shader {
        Some(shader) => Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        },
        None => solid_paint(stops.last().unwrap().1),
    };

    pixmap.fill_path(
        &skia_path,
        &paint,
        FillRule::Winding,
        skia_transform(transform),
        clip_mask,
    );
}

fn draw_stroke(
    pixmap: &mut Pixmap,
    path: &BezierPath,
    transform: Transform,
    thickness: f32,
    color: Color,
    cap: Cap,
    clip_mask: Option<&Mask>,
) {
    if thickness <= 0.0 || color.a == 0 {
        return;
    }
    let Some(skia_path) = to_skia_path(path) else {
        return;
    };
    let line_cap = match cap {
        Cap::Butt => LineCap::Butt,
        Cap::Round => LineCap::Round,
        Cap::Square => LineCap::Square,
    };
    let stroke = Stroke {
        width: thickness,
        line_cap,
        line_join: LineJoin::Miter,
        ..Stroke::default()
    };
    let paint = solid_paint(color);
    pixmap.stroke_path(
        &skia_path,
        &paint,
        &stroke,
        skia_transform(transform),
        clip_mask,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_glyph(
    pixmap: &mut Pixmap,
    face: &'static Face<'static>,
    id: u16,
    size: f32,
    color: Color,
    x: f32,
    y: f32,
    clip_mask: Option<&Mask>,
) {
    if color.a == 0 || size <= 0.0 || !size.is_finite() {
        return;
    }

    // Defensive support if a color-emoji glyph is emitted directly as Command::Glyph.
    if let Some(picture) = emoji::picture(face, GlyphId(id)) {
        let scale = size / picture.pixels_per_em;
        let width = picture.image.width() as f32 * scale;
        let height = picture.image.height() as f32 * scale;
        let left = (x + picture.left * scale).round();
        let top = (y - picture.bottom * scale - height).round();
        draw_image(
            pixmap,
            &picture.image,
            Transform::from_row(scale, 0.0, 0.0, scale, left, top),
            Area::new(left, top, width, height),
            Corners::default(),
            Transform::IDENTITY,
            clip_mask,
        );
        return;
    }

    let Some(letter) = GLYPHS.with_borrow_mut(|cache| cache.get(face, id, size)) else {
        return;
    };

    let dst_x0 = (x + letter.left).round() as i32;
    let dst_y0 = (y + letter.top).round() as i32;
    let gw = letter.width as i32;
    let gh = letter.height as i32;
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;

    let min_x = dst_x0.max(0);
    let min_y = dst_y0.max(0);
    let max_x = (dst_x0 + gw).min(pw);
    let max_y = (dst_y0 + gh).min(ph);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let pw_usize = pixmap.width() as usize;
    let gw_usize = letter.width as usize;
    let mask_data = clip_mask.map(Mask::data);
    let data = pixmap.data_mut();

    let cr = u32::from(color.r);
    let cg = u32::from(color.g);
    let cb = u32::from(color.b);
    let ca = u32::from(color.a);

    for py in min_y..max_y {
        let gy = (py - dst_y0) as usize;
        let glyph_row = gy * gw_usize;
        let dst_row = py as usize * pw_usize;
        for px in min_x..max_x {
            let gx = (px - dst_x0) as usize;
            let mut cov = u32::from(letter.coverage[glyph_row + gx]);
            if cov == 0 {
                continue;
            }
            let pixel_idx = dst_row + px as usize;
            if let Some(md) = mask_data {
                let m = u32::from(md[pixel_idx]);
                if m == 0 {
                    continue;
                }
                cov = (cov * m + 127) / 255;
            }

            let sa = (ca * cov + 127) / 255;
            if sa == 0 {
                continue;
            }
            let sr = (cr * sa + 127) / 255;
            let sg = (cg * sa + 127) / 255;
            let sb = (cb * sa + 127) / 255;

            let off = pixel_idx * 4;
            if sa >= 255 {
                data[off] = sr as u8;
                data[off + 1] = sg as u8;
                data[off + 2] = sb as u8;
                data[off + 3] = 255;
            } else {
                let inv_a = 255 - sa;
                data[off] = (sr + (u32::from(data[off]) * inv_a + 127) / 255).min(255) as u8;
                data[off + 1] =
                    (sg + (u32::from(data[off + 1]) * inv_a + 127) / 255).min(255) as u8;
                data[off + 2] =
                    (sb + (u32::from(data[off + 2]) * inv_a + 127) / 255).min(255) as u8;
                data[off + 3] =
                    (sa + (u32::from(data[off + 3]) * inv_a + 127) / 255).min(255) as u8;
            }
        }
    }
}

fn draw_image(
    pixmap: &mut Pixmap,
    image: &Arc<Bitmap>,
    transform: Transform,
    area: Area,
    radius: Corners,
    clip_transform: Transform,
    clip_mask: Option<&Mask>,
) {
    let iw = image.width();
    let ih = image.height();
    if iw == 0 || ih == 0 || image.pixels.len() < (iw as usize * ih as usize * 4) {
        return;
    }

    let Some(mask) = build_area_mask(
        pixmap.width(),
        pixmap.height(),
        area,
        radius,
        clip_transform,
        clip_mask,
    ) else {
        return;
    };

    let pixel_count = iw as usize * ih as usize;
    if pixel_count <= SMALL_IMAGE_PIXELS {
        let Some(mut src) = Pixmap::new(iw, ih) else {
            return;
        };
        let src_data = src.data_mut();
        for (dst, px) in src_data
            .chunks_exact_mut(4)
            .zip(image.pixels.chunks_exact(4))
        {
            let a = u16::from(px[3]);
            if a == 255 {
                dst.copy_from_slice(px);
            } else if a == 0 {
                dst.fill(0);
            } else {
                dst[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
                dst[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
                dst[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
                dst[3] = px[3];
            }
        }
        let is_exact_1_1 = (transform.sx - 1.0).abs() < 1e-4
            && (transform.sy - 1.0).abs() < 1e-4
            && transform.kx == 0.0
            && transform.ky == 0.0
            && transform.tx.fract().abs() < 1e-4
            && transform.ty.fract().abs() < 1e-4;
        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: BlendMode::SourceOver,
            quality: if is_exact_1_1 {
                FilterQuality::Nearest
            } else {
                FilterQuality::Bilinear
            },
        };
        pixmap.draw_pixmap(0, 0, src.as_ref(), &paint, skia_transform(transform), Some(&mask));
        return;
    }

    // Large image: stream-sample with bilinear interpolation without copying the full bitmap.
    let Some(inv) = transform.invert() else {
        return;
    };
    let corners = [
        clip_transform.map(area.x, area.y),
        clip_transform.map(area.x + area.width, area.y),
        clip_transform.map(area.x, area.y + area.height),
        clip_transform.map(area.x + area.width, area.y + area.height),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (cx, cy) in corners {
        if !cx.is_finite() || !cy.is_finite() {
            return;
        }
        min_x = min_x.min(cx);
        min_y = min_y.min(cy);
        max_x = max_x.max(cx);
        max_y = max_y.max(cy);
    }

    let x0 = (min_x.floor() as i32).clamp(0, pixmap.width() as i32);
    let y0 = (min_y.floor() as i32).clamp(0, pixmap.height() as i32);
    let x1 = (max_x.ceil() as i32).clamp(0, pixmap.width() as i32);
    let y1 = (max_y.ceil() as i32).clamp(0, pixmap.height() as i32);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let pw = pixmap.width() as usize;
    let iw_i = iw as i32;
    let ih_i = ih as i32;
    let src = &image.pixels;
    let mask_data = mask.data();
    let dst = pixmap.data_mut();

    let sample_premul = |sx: i32, sy: i32| -> [f32; 4] {
        let cx = sx.clamp(0, iw_i - 1) as usize;
        let cy = sy.clamp(0, ih_i - 1) as usize;
        let off = (cy * iw as usize + cx) * 4;
        let a = f32::from(src[off + 3]) / 255.0;
        [
            f32::from(src[off]) / 255.0 * a,
            f32::from(src[off + 1]) / 255.0 * a,
            f32::from(src[off + 2]) / 255.0 * a,
            a,
        ]
    };

    for py in y0..y1 {
        let py_f = py as f32 + 0.5;
        let row = py as usize * pw;
        for px in x0..x1 {
            let pixel_idx = row + px as usize;
            let m = mask_data[pixel_idx];
            if m == 0 {
                continue;
            }
            let (sx, sy) = inv.map(px as f32 + 0.5, py_f);
            let u = sx - 0.5;
            let v = sy - 0.5;
            let ix = u.floor() as i32;
            let iy = v.floor() as i32;
            let fx = u - ix as f32;
            let fy = v - iy as f32;

            let p00 = sample_premul(ix, iy);
            let p10 = sample_premul(ix + 1, iy);
            let p01 = sample_premul(ix, iy + 1);
            let p11 = sample_premul(ix + 1, iy + 1);

            let w00 = (1.0 - fx) * (1.0 - fy);
            let w10 = fx * (1.0 - fy);
            let w01 = (1.0 - fx) * fy;
            let w11 = fx * fy;

            let mf = f32::from(m) / 255.0;
            let sr = ((p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11) * mf * 255.0
                + 0.5) as u32;
            let sg = ((p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11) * mf * 255.0
                + 0.5) as u32;
            let sb = ((p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11) * mf * 255.0
                + 0.5) as u32;
            let sa = ((p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11) * mf * 255.0
                + 0.5) as u32;

            if sa == 0 {
                continue;
            }
            let off = pixel_idx * 4;
            if sa >= 255 {
                dst[off] = sr.min(255) as u8;
                dst[off + 1] = sg.min(255) as u8;
                dst[off + 2] = sb.min(255) as u8;
                dst[off + 3] = 255;
            } else {
                let inv_a = 255 - sa;
                dst[off] = (sr + (u32::from(dst[off]) * inv_a + 127) / 255).min(255) as u8;
                dst[off + 1] = (sg + (u32::from(dst[off + 1]) * inv_a + 127) / 255).min(255) as u8;
                dst[off + 2] = (sb + (u32::from(dst[off + 2]) * inv_a + 127) / 255).min(255) as u8;
                dst[off + 3] = (sa + (u32::from(dst[off + 3]) * inv_a + 127) / 255).min(255) as u8;
            }
        }
    }
}

fn transform_scale(t: Transform) -> f32 {
    let sx = t.sx.hypot(t.ky);
    let sy = t.kx.hypot(t.sy);
    0.5 * (sx + sy)
}

fn gaussian_kernel(sigma: f32) -> (usize, Vec<f32>) {
    let radius = (sigma * 3.0).ceil().clamp(1.0, 128.0) as usize;
    let mut kernel = Vec::with_capacity(radius * 2 + 1);
    let inv_two_sigma2 = 1.0 / (2.0 * sigma * sigma);
    let mut sum = 0.0_f32;
    for i in -(radius as isize)..=(radius as isize) {
        let d = i as f32;
        let w = (-d * d * inv_two_sigma2).exp();
        kernel.push(w);
        sum += w;
    }
    let inv_sum = 1.0 / sum;
    for w in &mut kernel {
        *w *= inv_sum;
    }
    (radius, kernel)
}

fn blur_alpha(src: &[u8], width: usize, height: usize, sigma: f32) -> Vec<f32> {
    let (radius, kernel) = gaussian_kernel(sigma);
    let mut horiz = vec![0.0_f32; width * height];
    let mut out = vec![0.0_f32; width * height];

    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let mut acc = 0.0_f32;
            for (k_idx, &w) in kernel.iter().enumerate() {
                let sx = x as isize + k_idx as isize - radius as isize;
                if sx >= 0 && sx < width as isize {
                    acc += f32::from(src[row + sx as usize]) * w;
                }
            }
            horiz[row + x] = acc;
        }
    }

    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let mut acc = 0.0_f32;
            for (k_idx, &w) in kernel.iter().enumerate() {
                let sy = y as isize + k_idx as isize - radius as isize;
                if sy >= 0 && sy < height as isize {
                    acc += horiz[sy as usize * width + x] * w;
                }
            }
            out[row + x] = acc / 255.0;
        }
    }

    out
}

fn draw_shadow(
    pixmap: &mut Pixmap,
    area: Area,
    radius: Corners,
    transform: Transform,
    color: Color,
    blur: f32,
    clip_mask: Option<&Mask>,
) {
    if area.width <= 0.0 || area.height <= 0.0 || color.a == 0 {
        return;
    }
    let sigma = (blur / 2.0) * transform_scale(transform);
    if sigma <= 0.01 || !sigma.is_finite() {
        draw_rectangle(pixmap, area, radius, transform, color, clip_mask);
        return;
    }

    let Some(path) = area.trace(radius) else {
        return;
    };
    let Some(skia_path) = to_skia_path(&path) else {
        return;
    };

    let pad = (sigma * 3.0).ceil().clamp(1.0, 128.0) as i32;
    let corners = [
        transform.map(area.x, area.y),
        transform.map(area.x + area.width, area.y),
        transform.map(area.x, area.y + area.height),
        transform.map(area.x + area.width, area.y + area.height),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (cx, cy) in corners {
        if !cx.is_finite() || !cy.is_finite() {
            return;
        }
        min_x = min_x.min(cx);
        min_y = min_y.min(cy);
        max_x = max_x.max(cx);
        max_y = max_y.max(cy);
    }

    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let dst_x0 = (min_x.floor() as i32 - pad).max(0);
    let dst_y0 = (min_y.floor() as i32 - pad).max(0);
    let dst_x1 = (max_x.ceil() as i32 + pad).min(pw);
    let dst_y1 = (max_y.ceil() as i32 + pad).min(ph);
    if dst_x0 >= dst_x1 || dst_y0 >= dst_y1 {
        return;
    }

    // Add extra source margin so blur doesn't darken at the canvas boundary.
    let buf_x0 = dst_x0 - pad;
    let buf_y0 = dst_y0 - pad;
    let buf_w = (dst_x1 - dst_x0 + 2 * pad) as u32;
    let buf_h = (dst_y1 - dst_y0 + 2 * pad) as u32;
    let Some(mut mask) = Mask::new(buf_w, buf_h) else {
        return;
    };
    let shifted = skia_transform(transform).post_translate(-(buf_x0 as f32), -(buf_y0 as f32));
    mask.fill_path(&skia_path, FillRule::Winding, true, shifted);

    let blurred = blur_alpha(mask.data(), buf_w as usize, buf_h as usize, sigma);
    let bw = buf_w as usize;
    let pw_usize = pixmap.width() as usize;
    let mask_data = clip_mask.map(Mask::data);
    let data = pixmap.data_mut();

    let cr = f32::from(color.r) / 255.0;
    let cg = f32::from(color.g) / 255.0;
    let cb = f32::from(color.b) / 255.0;
    let ca = f32::from(color.a) / 255.0;

    for py in dst_y0..dst_y1 {
        let by = (py - buf_y0) as usize;
        let dst_row = py as usize * pw_usize;
        for px in dst_x0..dst_x1 {
            let bx = (px - buf_x0) as usize;
            let a = blurred[by * bw + bx] * ca;
            if a <= 0.0 {
                continue;
            }
            let pixel_idx = dst_row + px as usize;
            let mc = match mask_data {
                Some(md) => {
                    let m = md[pixel_idx];
                    if m == 0 {
                        continue;
                    }
                    f32::from(m) / 255.0
                }
                None => 1.0,
            };
            let sa = (a * mc * 255.0 + 0.5) as u32;
            if sa == 0 {
                continue;
            }
            let sr = (cr * a * mc * 255.0 + 0.5) as u32;
            let sg = (cg * a * mc * 255.0 + 0.5) as u32;
            let sb = (cb * a * mc * 255.0 + 0.5) as u32;
            let off = pixel_idx * 4;
            let inv_a = 255 - sa.min(255);
            data[off] = (sr + (u32::from(data[off]) * inv_a + 127) / 255).min(255) as u8;
            data[off + 1] = (sg + (u32::from(data[off + 1]) * inv_a + 127) / 255).min(255) as u8;
            data[off + 2] = (sb + (u32::from(data[off + 2]) * inv_a + 127) / 255).min(255) as u8;
            data[off + 3] = (sa + (u32::from(data[off + 3]) * inv_a + 127) / 255).min(255) as u8;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_inner_shadow(
    pixmap: &mut Pixmap,
    clip: &BezierPath,
    hole: Area,
    radius: Corners,
    transform: Transform,
    color: Color,
    blur: f32,
    clip_mask: Option<&Mask>,
) {
    if color.a == 0 {
        return;
    }
    let width = pixmap.width();
    let height = pixmap.height();
    let Some(clip_region) = build_path_mask(width, height, clip, transform, clip_mask) else {
        return;
    };

    let sigma = (blur / 2.0) * transform_scale(transform);
    let hole_blurred = if hole.width > 0.0 && hole.height > 0.0 {
        if let Some(hole_path) = hole.trace(radius).and_then(|p| to_skia_path(&p)) {
            if let Some(mut hole_mask) = Mask::new(width, height) {
                hole_mask.fill_path(&hole_path, FillRule::Winding, true, skia_transform(transform));
                if sigma > 0.01 && sigma.is_finite() {
                    Some(blur_alpha(
                        hole_mask.data(),
                        width as usize,
                        height as usize,
                        sigma,
                    ))
                } else {
                    Some(
                        hole_mask
                            .data()
                            .iter()
                            .map(|&v| f32::from(v) / 255.0)
                            .collect(),
                    )
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let clip_data = clip_region.data();
    let data = pixmap.data_mut();
    let cr = f32::from(color.r) / 255.0;
    let cg = f32::from(color.g) / 255.0;
    let cb = f32::from(color.b) / 255.0;
    let ca = f32::from(color.a) / 255.0;

    for (idx, &cm) in clip_data.iter().enumerate() {
        if cm == 0 {
            continue;
        }
        let hole_cov = hole_blurred.as_ref().map_or(0.0, |hb| hb[idx]);
        let a = (f32::from(cm) / 255.0) * (1.0 - hole_cov).clamp(0.0, 1.0) * ca;
        let sa = (a * 255.0 + 0.5) as u32;
        if sa == 0 {
            continue;
        }
        let sr = (cr * a * 255.0 + 0.5) as u32;
        let sg = (cg * a * 255.0 + 0.5) as u32;
        let sb = (cb * a * 255.0 + 0.5) as u32;
        let off = idx * 4;
        let inv_a = 255 - sa.min(255);
        data[off] = (sr + (u32::from(data[off]) * inv_a + 127) / 255).min(255) as u8;
        data[off + 1] = (sg + (u32::from(data[off + 1]) * inv_a + 127) / 255).min(255) as u8;
        data[off + 2] = (sb + (u32::from(data[off + 2]) * inv_a + 127) / 255).min(255) as u8;
        data[off + 3] = (sa + (u32::from(data[off + 3]) * inv_a + 127) / 255).min(255) as u8;
    }
}

fn draw_cut(
    pixmap: &mut Pixmap,
    path: &BezierPath,
    transform: Transform,
    strength: f32,
    clip_mask: Option<&Mask>,
) {
    let strength = strength.clamp(0.0, 1.0);
    if strength <= 0.0 {
        return;
    }
    let Some(mask) = build_path_mask(pixmap.width(), pixmap.height(), path, transform, clip_mask)
    else {
        return;
    };
    let mask_data = mask.data();
    let data = pixmap.data_mut();
    for (idx, &m) in mask_data.iter().enumerate() {
        if m == 0 {
            continue;
        }
        let keep = 1.0 - (f32::from(m) / 255.0) * strength;
        let off = idx * 4;
        if keep <= 0.0 {
            data[off..off + 4].fill(0);
        } else {
            data[off] = (f32::from(data[off]) * keep + 0.5) as u8;
            data[off + 1] = (f32::from(data[off + 1]) * keep + 0.5) as u8;
            data[off + 2] = (f32::from(data[off + 2]) * keep + 0.5) as u8;
            data[off + 3] = (f32::from(data[off + 3]) * keep + 0.5) as u8;
        }
    }
}

fn draw_group(pixmap: &mut Pixmap, commands: &[Command], opacity: f32, clip_mask: Option<&Mask>) {
    let opacity = opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 || commands.is_empty() {
        return;
    }
    let Some(mut layer) = Pixmap::new(pixmap.width(), pixmap.height()) else {
        return;
    };
    paint_commands(&mut layer, commands, clip_mask);
    let paint = PixmapPaint {
        opacity,
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Nearest,
    };
    pixmap.draw_pixmap(0, 0, layer.as_ref(), &paint, SkiaTransform::identity(), None);
}

fn contains_cut(commands: &[Command]) -> bool {
    commands.iter().any(|cmd| match cmd {
        Command::Cut { .. } => true,
        Command::Group { commands, .. } | Command::Clip { commands, .. } => contains_cut(commands),
        _ => false,
    })
}

fn draw_clip(
    pixmap: &mut Pixmap,
    area: Area,
    radius: Corners,
    transform: Transform,
    commands: &[Command],
    clip_mask: Option<&Mask>,
) {
    if commands.is_empty() || area.width <= 0.0 || area.height <= 0.0 {
        return;
    }
    let Some(mask) = build_area_mask(
        pixmap.width(),
        pixmap.height(),
        area,
        radius,
        transform,
        clip_mask,
    ) else {
        return;
    };

    if contains_cut(commands) {
        let Some(mut layer) = Pixmap::new(pixmap.width(), pixmap.height()) else {
            return;
        };
        paint_commands(&mut layer, commands, None);
        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: BlendMode::SourceOver,
            quality: FilterQuality::Nearest,
        };
        pixmap.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &paint,
            SkiaTransform::identity(),
            Some(&mask),
        );
    } else {
        paint_commands(pixmap, commands, Some(&mask));
    }
}
