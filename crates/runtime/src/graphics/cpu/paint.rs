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

use super::{blend, sdf};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DirtyRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl DirtyRect {
    pub(crate) fn from_clamped(
        min_x: f32,
        min_y: f32,
        max_x: f32,
        max_y: f32,
        width: u32,
        height: u32,
    ) -> Option<Self> {
        if !min_x.is_finite()
            || !min_y.is_finite()
            || !max_x.is_finite()
            || !max_y.is_finite()
            || width == 0
            || height == 0
        {
            return None;
        }
        let x0 = (min_x.floor() as i32).clamp(0, width as i32);
        let y0 = (min_y.floor() as i32).clamp(0, height as i32);
        let x1 = (max_x.ceil() as i32).clamp(0, width as i32);
        let y1 = (max_y.ceil() as i32).clamp(0, height as i32);
        (x0 < x1 && y0 < y1).then_some(Self { x0, y0, x1, y1 })
    }

    pub(crate) fn full(width: u32, height: u32) -> Option<Self> {
        (width > 0 && height > 0).then_some(Self {
            x0: 0,
            y0: 0,
            x1: width as i32,
            y1: height as i32,
        })
    }

    #[inline]
    pub(crate) fn width(self) -> u32 {
        (self.x1 - self.x0).max(0) as u32
    }

    #[inline]
    pub(crate) fn height(self) -> u32 {
        (self.y1 - self.y0).max(0) as u32
    }

    #[inline]
    pub(crate) fn area_pixels(self) -> u64 {
        u64::from(self.width()) * u64::from(self.height())
    }

    #[inline]
    pub(crate) fn union(self, other: Self) -> Self {
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    #[inline]
    pub(crate) fn union_opt(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        match (a, b) {
            (Some(a), Some(b)) => Some(a.union(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    #[inline]
    pub(crate) fn intersect(self, other: Self) -> Option<Self> {
        let x0 = self.x0.max(other.x0);
        let y0 = self.y0.max(other.y0);
        let x1 = self.x1.min(other.x1);
        let y1 = self.y1.min(other.y1);
        (x0 < x1 && y0 < y1).then_some(Self { x0, y0, x1, y1 })
    }
}

#[inline]
fn shift_transform(t: Transform, offset: (f32, f32)) -> Transform {
    Transform {
        tx: t.tx - offset.0,
        ty: t.ty - offset.1,
        ..t
    }
}

fn area_bounds(
    area: Area,
    transform: Transform,
    pad: f32,
    width: u32,
    height: u32,
) -> Option<DirtyRect> {
    if area.width <= 0.0 || area.height <= 0.0 {
        return None;
    }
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
            return None;
        }
        min_x = min_x.min(cx);
        min_y = min_y.min(cy);
        max_x = max_x.max(cx);
        max_y = max_y.max(cy);
    }
    DirtyRect::from_clamped(
        min_x - pad,
        min_y - pad,
        max_x + pad,
        max_y + pad,
        width,
        height,
    )
}

fn path_bounds(
    path: &BezierPath,
    transform: Transform,
    pad: f32,
    width: u32,
    height: u32,
) -> Option<DirtyRect> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut include = |x: f32, y: f32| {
        let (mx, my) = transform.map(x, y);
        if mx.is_finite() && my.is_finite() {
            min_x = min_x.min(mx);
            min_y = min_y.min(my);
            max_x = max_x.max(mx);
            max_y = max_y.max(my);
        }
    };
    for &seg in &path.segments {
        match seg {
            Segment::MoveTo(x, y) | Segment::LineTo(x, y) => include(x, y),
            Segment::QuadTo(x1, y1, x, y) => {
                include(x1, y1);
                include(x, y);
            }
            Segment::CubicTo(x1, y1, x2, y2, x, y) => {
                include(x1, y1);
                include(x2, y2);
                include(x, y);
            }
            Segment::Close => {}
        }
    }
    if !min_x.is_finite() {
        return None;
    }
    DirtyRect::from_clamped(
        min_x - pad,
        min_y - pad,
        max_x + pad,
        max_y + pad,
        width,
        height,
    )
}

fn command_bounds(
    command: &Command,
    width: u32,
    height: u32,
    offset: (f32, f32),
) -> Option<DirtyRect> {
    match command {
        Command::Glyph {
            face,
            id,
            size,
            color,
            x,
            y,
        } => {
            if color.a == 0 || *size <= 0.0 || !size.is_finite() {
                return None;
            }
            let gx = *x - offset.0;
            let gy = *y - offset.1;
            if let Some(picture) = emoji::picture(face, GlyphId(*id)) {
                let scale = *size / picture.pixels_per_em;
                let w = picture.image.width() as f32 * scale;
                let h = picture.image.height() as f32 * scale;
                let left = (gx + picture.left * scale).round();
                let top = (gy - picture.bottom * scale - h).round();
                return DirtyRect::from_clamped(
                    left - 1.0,
                    top - 1.0,
                    left + w + 1.0,
                    top + h + 1.0,
                    width,
                    height,
                );
            }
            let letter = GLYPHS.with_borrow_mut(|cache| cache.get(face, *id, *size))?;
            let x0 = (gx + letter.left).round();
            let y0 = (gy + letter.top).round();
            DirtyRect::from_clamped(
                x0,
                y0,
                x0 + letter.width as f32,
                y0 + letter.height as f32,
                width,
                height,
            )
        }
        Command::Rectangle {
            area,
            transform,
            color,
            ..
        } => {
            if color.a == 0 {
                return None;
            }
            area_bounds(
                *area,
                shift_transform(*transform, offset),
                1.0,
                width,
                height,
            )
        }
        Command::Border {
            area,
            thickness,
            transform,
            color,
            ..
        } => {
            if *thickness <= 0.0 || color.a == 0 {
                return None;
            }
            area_bounds(
                *area,
                shift_transform(*transform, offset),
                1.0,
                width,
                height,
            )
        }
        Command::Fill {
            path,
            transform,
            color,
        } => {
            if color.a == 0 {
                return None;
            }
            path_bounds(
                path,
                shift_transform(*transform, offset),
                1.0,
                width,
                height,
            )
        }
        Command::Gradient {
            path, transform, ..
        } => path_bounds(
            path,
            shift_transform(*transform, offset),
            1.0,
            width,
            height,
        ),
        Command::Stroke {
            path,
            transform,
            thickness,
            color,
            ..
        } => {
            if *thickness <= 0.0 || color.a == 0 {
                return None;
            }
            let t = shift_transform(*transform, offset);
            let pad = (*thickness * transform_scale(t) * 0.5 * 4.0).ceil() + 2.0;
            path_bounds(path, t, pad, width, height)
        }
        Command::Image {
            area,
            clip_transform,
            ..
        } => area_bounds(
            *area,
            shift_transform(*clip_transform, offset),
            1.0,
            width,
            height,
        ),
        Command::Shadow {
            area,
            transform,
            color,
            blur,
            ..
        } => {
            if color.a == 0 {
                return None;
            }
            let t = shift_transform(*transform, offset);
            let sigma = (*blur / 2.0) * transform_scale(t);
            let pad = if sigma > 0.01 && sigma.is_finite() {
                (sigma * 3.0).ceil().clamp(1.0, 128.0) + 1.0
            } else {
                1.0
            };
            area_bounds(*area, t, pad, width, height)
        }
        Command::InnerShadow {
            clip,
            transform,
            color,
            ..
        } => {
            if color.a == 0 {
                return None;
            }
            path_bounds(
                clip,
                shift_transform(*transform, offset),
                1.0,
                width,
                height,
            )
        }
        Command::Shader {
            area, transform, ..
        } => area_bounds(
            *area,
            shift_transform(*transform, offset),
            1.0,
            width,
            height,
        ),
        Command::Cut {
            path,
            transform,
            strength,
        } => {
            if *strength <= 0.0 {
                return None;
            }
            path_bounds(
                path,
                shift_transform(*transform, offset),
                1.0,
                width,
                height,
            )
        }
        Command::Group { commands, opacity } => {
            if *opacity <= 0.0 {
                return None;
            }
            commands_bounds(commands, width, height, offset)
        }
        Command::Clip {
            area,
            transform,
            commands,
            ..
        } => {
            let clip_rect = area_bounds(
                *area,
                shift_transform(*transform, offset),
                1.0,
                width,
                height,
            )?;
            let child_rect = commands_bounds(commands, width, height, offset)?;
            clip_rect.intersect(child_rect)
        }
        Command::Transition {
            area, transform, ..
        } => area_bounds(
            *area,
            shift_transform(*transform, offset),
            1.0,
            width,
            height,
        ),
    }
}

pub(crate) fn commands_bounds(
    commands: &[Command],
    width: u32,
    height: u32,
    offset: (f32, f32),
) -> Option<DirtyRect> {
    let mut acc: Option<DirtyRect> = None;
    for command in commands {
        if let Some(rect) = command_bounds(command, width, height, offset) {
            acc = Some(match acc {
                Some(prev) => prev.union(rect),
                None => rect,
            });
        }
    }
    acc
}

#[cfg(test)]
pub(crate) fn drawn_physical_pixels(commands: &[Command], width: u32, height: u32) -> u64 {
    commands_bounds(commands, width, height, (0.0, 0.0)).map_or(0, DirtyRect::area_pixels)
}

pub(crate) fn clear_rect(pixmap: &mut Pixmap, rect: DirtyRect) {
    let pw = pixmap.width() as usize;
    let x0 = rect.x0 as usize;
    let x1 = rect.x1 as usize;
    let row_bytes = (x1 - x0) * 4;
    let data = pixmap.data_mut();
    for y in rect.y0 as usize..rect.y1 as usize {
        let start = (y * pw + x0) * 4;
        data[start..start + row_bytes].fill(0);
    }
}

pub(crate) fn paint_commands(pixmap: &mut Pixmap, commands: &[Command]) {
    paint_commands_offset(pixmap, commands, (0.0, 0.0));
}

fn paint_commands_offset(pixmap: &mut Pixmap, commands: &[Command], offset: (f32, f32)) {
    for command in commands {
        paint_command(pixmap, command, offset);
    }
}

fn paint_command(pixmap: &mut Pixmap, command: &Command, offset: (f32, f32)) {
    match command {
        Command::Glyph {
            face,
            id,
            size,
            color,
            x,
            y,
        } => draw_glyph(
            pixmap,
            face,
            *id,
            *size,
            *color,
            *x - offset.0,
            *y - offset.1,
        ),

        Command::Rectangle {
            area,
            radius,
            transform,
            color,
        } => draw_rectangle(
            pixmap,
            *area,
            *radius,
            shift_transform(*transform, offset),
            *color,
        ),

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
            shift_transform(*transform, offset),
            *color,
        ),

        Command::Fill {
            path,
            transform,
            color,
        } => draw_fill(pixmap, path, shift_transform(*transform, offset), *color),

        Command::Gradient {
            path,
            area,
            transform,
            gradient,
        } => draw_gradient(
            pixmap,
            path,
            *area,
            shift_transform(*transform, offset),
            gradient,
        ),

        Command::Stroke {
            path,
            transform,
            thickness,
            color,
            cap,
        } => draw_stroke(
            pixmap,
            path,
            shift_transform(*transform, offset),
            *thickness,
            *color,
            *cap,
        ),

        Command::Image {
            image,
            transform,
            area,
            radius,
            clip_transform,
        } => draw_image(
            pixmap,
            image,
            shift_transform(*transform, offset),
            *area,
            *radius,
            shift_transform(*clip_transform, offset),
        ),

        Command::Shadow {
            area,
            radius,
            transform,
            color,
            blur,
        } => draw_shadow(
            pixmap,
            *area,
            *radius,
            shift_transform(*transform, offset),
            *color,
            *blur,
        ),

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
            shift_transform(*transform, offset),
            *color,
            *blur,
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
            let shifted = shift_transform(*transform, offset);
            if let Some(outline) = path {
                let Some((mx0, my0, mask)) =
                    build_scoped_path_mask(pixmap.width(), pixmap.height(), outline, shifted)
                else {
                    return;
                };
                sdf::render(
                    kind,
                    pixmap,
                    values,
                    *area,
                    shifted,
                    Some((mx0, my0, &mask)),
                );
            } else {
                sdf::render(kind, pixmap, values, *area, shifted, None);
            }
        }

        Command::Cut {
            path,
            transform,
            strength,
        } => draw_cut(pixmap, path, shift_transform(*transform, offset), *strength),

        Command::Group { commands, opacity } => {
            draw_group(pixmap, commands, *opacity, offset);
        }

        Command::Clip {
            area,
            radius,
            transform,
            commands,
        } => draw_clip(pixmap, *area, *radius, *transform, commands, offset),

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

fn build_scoped_path_mask(
    width: u32,
    height: u32,
    path: &BezierPath,
    transform: Transform,
) -> Option<(i32, i32, Mask)> {
    let rect = path_bounds(path, transform, 1.0, width, height)?;
    let skia_path = to_skia_path(path)?;
    let mut mask = Mask::new(rect.width(), rect.height())?;
    let shifted = skia_transform(shift_transform(transform, (rect.x0 as f32, rect.y0 as f32)));
    mask.fill_path(&skia_path, FillRule::Winding, true, shifted);
    Some((rect.x0, rect.y0, mask))
}

fn build_scoped_area_mask(
    rect: DirtyRect,
    area: Area,
    radius: Corners,
    transform: Transform,
) -> Option<Mask> {
    if area.width <= 0.0 || area.height <= 0.0 {
        return None;
    }
    let path = area.trace(radius)?;
    let skia_path = to_skia_path(&path)?;
    let mut mask = Mask::new(rect.width(), rect.height())?;
    let shifted = skia_transform(shift_transform(transform, (rect.x0 as f32, rect.y0 as f32)));
    mask.fill_path(&skia_path, FillRule::Winding, true, shifted);
    Some(mask)
}

fn apply_mask_in_place(pixmap: &mut Pixmap, mask: &Mask) {
    let data = pixmap.data_mut();
    let mask_data = mask.data();
    for (px, &m) in data.as_chunks_mut::<4>().0.iter_mut().zip(mask_data) {
        if m == 255 {
            continue;
        }
        if m == 0 {
            px.fill(0);
        } else {
            let m16 = u16::from(m);
            px[0] = ((u16::from(px[0]) * m16 + 127) / 255) as u8;
            px[1] = ((u16::from(px[1]) * m16 + 127) / 255) as u8;
            px[2] = ((u16::from(px[2]) * m16 + 127) / 255) as u8;
            px[3] = ((u16::from(px[3]) * m16 + 127) / 255) as u8;
        }
    }
}

fn draw_rectangle(
    pixmap: &mut Pixmap,
    area: Area,
    radius: Corners,
    transform: Transform,
    color: Color,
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
        None,
    );
}

fn draw_border(
    pixmap: &mut Pixmap,
    area: Area,
    radius: Corners,
    thickness: f32,
    transform: Transform,
    color: Color,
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
        None,
    );
}

fn draw_fill(pixmap: &mut Pixmap, path: &BezierPath, transform: Transform, color: Color) {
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
        None,
    );
}

fn draw_gradient(
    pixmap: &mut Pixmap,
    path: &BezierPath,
    area: Area,
    transform: Transform,
    gradient: &Gradient,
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
            None,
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
        None => match stops.last() {
            Some((_, color)) => solid_paint(*color),
            None => return,
        },
    };

    pixmap.fill_path(
        &skia_path,
        &paint,
        FillRule::Winding,
        skia_transform(transform),
        None,
    );
}

fn draw_stroke(
    pixmap: &mut Pixmap,
    path: &BezierPath,
    transform: Transform,
    thickness: f32,
    color: Color,
    cap: Cap,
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
    pixmap.stroke_path(&skia_path, &paint, &stroke, skia_transform(transform), None);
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
    let max_x = dst_x0.saturating_add(gw).min(pw);
    let max_y = dst_y0.saturating_add(gh).min(ph);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let pw_usize = pixmap.width() as usize;
    let gw_usize = letter.width as usize;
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
            let cov = u32::from(letter.coverage[glyph_row + gx]);
            if cov == 0 {
                continue;
            }
            let sa = (ca * cov + 127) / 255;
            if sa == 0 {
                continue;
            }
            let sr = (cr * sa + 127) / 255;
            let sg = (cg * sa + 127) / 255;
            let sb = (cb * sa + 127) / 255;

            let off = (dst_row + px as usize) * 4;
            blend::source_over_premul(&mut data[off..off + 4], sr, sg, sb, sa);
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
) {
    let iw = image.width();
    let ih = image.height();
    if iw == 0 || ih == 0 || image.pixels.len() < (iw as usize * ih as usize * 4) {
        return;
    }

    let Some(rect) = area_bounds(area, clip_transform, 1.0, pixmap.width(), pixmap.height()) else {
        return;
    };
    let Some(mask) = build_scoped_area_mask(rect, area, radius, clip_transform) else {
        return;
    };

    // When downscaling past 1.5x (e.g. a 160-286px album cover drawn into a 26px media pill,
    // or a 256px SVG icon drawn at 20px), single-tap bilinear undersamples the source footprint
    // and shimmers/glitches during bass-pulse zoom animations. Integrate the exact source-space
    // box footprint per destination pixel instead.
    if let Some(inv) = transform.invert() {
        let rx = 0.5 * (inv.sx.abs() + inv.kx.abs());
        let ry = 0.5 * (inv.ky.abs() + inv.sy.abs());
        if rx > 0.75 || ry > 0.75 {
            draw_image_area_box(pixmap, image, inv, rx, ry, rect, &mask);
            return;
        }
    }

    let pixel_count = iw as usize * ih as usize;
    if pixel_count <= SMALL_IMAGE_PIXELS {
        let Some(mut src) = Pixmap::new(iw, ih) else {
            return;
        };
        let src_data = src.data_mut();
        for (dst, px) in src_data
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(image.pixels.as_chunks::<4>().0)
        {
            let a = u16::from(px[3]);
            if a == 255 {
                *dst = *px;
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
        let Some(mut layer) = Pixmap::new(rect.width(), rect.height()) else {
            return;
        };
        let shifted = shift_transform(transform, (rect.x0 as f32, rect.y0 as f32));
        layer.draw_pixmap(
            0,
            0,
            src.as_ref(),
            &paint,
            skia_transform(shifted),
            Some(&mask),
        );
        let blit = PixmapPaint {
            opacity: 1.0,
            blend_mode: BlendMode::SourceOver,
            quality: FilterQuality::Nearest,
        };
        pixmap.draw_pixmap(
            rect.x0,
            rect.y0,
            layer.as_ref(),
            &blit,
            SkiaTransform::identity(),
            None,
        );
        return;
    }

    // Large image: stream-sample with bilinear interpolation without copying the full bitmap.
    let Some(inv) = transform.invert() else {
        return;
    };

    let pw = pixmap.width() as usize;
    let mw = mask.width() as usize;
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

    for py in rect.y0..rect.y1 {
        let py_f = py as f32 + 0.5;
        let row = py as usize * pw;
        let mrow = (py - rect.y0) as usize * mw;
        for px in rect.x0..rect.x1 {
            let m = mask_data[mrow + (px - rect.x0) as usize];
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
            let off = (row + px as usize) * 4;
            blend::source_over_premul(&mut dst[off..off + 4], sr, sg, sb, sa);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_image_area_box(
    pixmap: &mut Pixmap,
    image: &Arc<Bitmap>,
    inv: Transform,
    rx: f32,
    ry: f32,
    rect: DirtyRect,
    mask: &Mask,
) {
    const MAX_TAPS_PER_AXIS: i32 = 16;

    if !rx.is_finite() || !ry.is_finite() {
        return;
    }

    let iw = image.width();
    let ih = image.height();
    let iw_i = iw as i32;
    let ih_i = ih as i32;
    let iw_f = iw_i as f32;
    let ih_f = ih_i as f32;
    let iw_u = iw as usize;
    let pw = pixmap.width() as usize;
    let mw = mask.width() as usize;
    let src = &image.pixels;
    let mask_data = mask.data();
    let dst = pixmap.data_mut();

    let rx = rx.max(0.5);
    let ry = ry.max(0.5);

    for py in rect.y0..rect.y1 {
        let py_f = py as f32 + 0.5;
        let row = py as usize * pw;
        let mrow = (py - rect.y0) as usize * mw;
        for px in rect.x0..rect.x1 {
            let m = mask_data[mrow + (px - rect.x0) as usize];
            if m == 0 {
                continue;
            }
            let (cx, cy) = inv.map(px as f32 + 0.5, py_f);
            if !cx.is_finite() || !cy.is_finite() {
                continue;
            }
            let fx0 = (cx - rx).clamp(0.0, iw_f);
            let fx1 = (cx + rx).clamp(0.0, iw_f);
            let fy0 = (cy - ry).clamp(0.0, ih_f);
            let fy1 = (cy + ry).clamp(0.0, ih_f);
            if fx0 >= fx1 || fy0 >= fy1 {
                continue;
            }
            let ix0 = fx0.floor() as i32;
            let ix1 = fx1.ceil() as i32;
            let iy0 = fy0.floor() as i32;
            let iy1 = fy1.ceil() as i32;
            let span_x = ix1.saturating_sub(ix0).max(1);
            let span_y = iy1.saturating_sub(iy0).max(1);
            let step_x = (span_x.saturating_add(MAX_TAPS_PER_AXIS - 1) / MAX_TAPS_PER_AXIS).max(1);
            let step_y = (span_y.saturating_add(MAX_TAPS_PER_AXIS - 1) / MAX_TAPS_PER_AXIS).max(1);

            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;
            let mut total_w = 0.0_f32;

            let mut iy = iy0;
            while iy < iy1 {
                let wy = (fy1.min((iy + 1) as f32) - fy0.max(iy as f32)).max(0.0);
                if wy > 0.0 {
                    let cy_clamped = iy.clamp(0, ih_i - 1) as usize;
                    let src_row = cy_clamped * iw_u;
                    let mut ix = ix0;
                    while ix < ix1 {
                        let wx = (fx1.min((ix + 1) as f32) - fx0.max(ix as f32)).max(0.0);
                        if wx > 0.0 {
                            let w = wx * wy;
                            let cx_clamped = ix.clamp(0, iw_i - 1) as usize;
                            let off = (src_row + cx_clamped) * 4;
                            let a = f32::from(src[off + 3]) / 255.0;
                            let wa = w * a;
                            acc_r += f32::from(src[off]) * wa;
                            acc_g += f32::from(src[off + 1]) * wa;
                            acc_b += f32::from(src[off + 2]) * wa;
                            acc_a += wa;
                            total_w += w;
                        }
                        ix = ix.saturating_add(step_x);
                    }
                }
                iy = iy.saturating_add(step_y);
            }

            if total_w <= 0.0 {
                continue;
            }
            let norm = (f32::from(m) / 255.0) / total_w;
            let sr = (acc_r * norm + 0.5) as u32;
            let sg = (acc_g * norm + 0.5) as u32;
            let sb = (acc_b * norm + 0.5) as u32;
            let sa = (acc_a * 255.0 * norm + 0.5) as u32;
            if sa == 0 {
                continue;
            }
            let off = (row + px as usize) * 4;
            blend::source_over_premul(&mut dst[off..off + 4], sr, sg, sb, sa);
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
) {
    if area.width <= 0.0 || area.height <= 0.0 || color.a == 0 {
        return;
    }
    let sigma = (blur / 2.0) * transform_scale(transform);
    if sigma <= 0.01 || !sigma.is_finite() {
        draw_rectangle(pixmap, area, radius, transform, color);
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
    let dst_x0 = (min_x.floor() as i32).saturating_sub(pad).max(0);
    let dst_y0 = (min_y.floor() as i32).saturating_sub(pad).max(0);
    let dst_x1 = (max_x.ceil() as i32).saturating_add(pad).min(pw);
    let dst_y1 = (max_y.ceil() as i32).saturating_add(pad).min(ph);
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
            let sa = (a * 255.0 + 0.5) as u32;
            if sa == 0 {
                continue;
            }
            let sr = (cr * a * 255.0 + 0.5) as u32;
            let sg = (cg * a * 255.0 + 0.5) as u32;
            let sb = (cb * a * 255.0 + 0.5) as u32;
            let off = (dst_row + px as usize) * 4;
            blend::source_over_premul(&mut data[off..off + 4], sr, sg, sb, sa);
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
) {
    if color.a == 0 {
        return;
    }
    let Some((cx0, cy0, clip_region)) =
        build_scoped_path_mask(pixmap.width(), pixmap.height(), clip, transform)
    else {
        return;
    };
    let cw = clip_region.width();
    let ch = clip_region.height();

    let sigma = (blur / 2.0) * transform_scale(transform);
    let pad = if sigma > 0.01 && sigma.is_finite() {
        (sigma * 3.0).ceil().clamp(1.0, 128.0) as i32
    } else {
        0
    };
    let hole_blurred = if hole.width > 0.0 && hole.height > 0.0 {
        if let Some(hole_path) = hole.trace(radius).and_then(|p| to_skia_path(&p)) {
            let buf_w = cw + (2 * pad) as u32;
            let buf_h = ch + (2 * pad) as u32;
            if let Some(mut hole_mask) = Mask::new(buf_w, buf_h) {
                let shifted = skia_transform(transform)
                    .post_translate(-((cx0 - pad) as f32), -((cy0 - pad) as f32));
                hole_mask.fill_path(&hole_path, FillRule::Winding, true, shifted);
                let data = if sigma > 0.01 && sigma.is_finite() {
                    blur_alpha(hole_mask.data(), buf_w as usize, buf_h as usize, sigma)
                } else {
                    hole_mask
                        .data()
                        .iter()
                        .map(|&v| f32::from(v) / 255.0)
                        .collect()
                };
                Some((buf_w as usize, pad as usize, data))
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let pw = pixmap.width() as usize;
    let cw_u = cw as usize;
    let clip_data = clip_region.data();
    let data = pixmap.data_mut();
    let cr = f32::from(color.r) / 255.0;
    let cg = f32::from(color.g) / 255.0;
    let cb = f32::from(color.b) / 255.0;
    let ca = f32::from(color.a) / 255.0;

    for ly in 0..ch as usize {
        let py = cy0 as usize + ly;
        let dst_row = py * pw;
        let clip_row = ly * cw_u;
        for lx in 0..cw_u {
            let cm = clip_data[clip_row + lx];
            if cm == 0 {
                continue;
            }
            let hole_cov = hole_blurred
                .as_ref()
                .map_or(0.0, |(bw, p, hb)| hb[(ly + p) * bw + (lx + p)]);
            let a = (f32::from(cm) / 255.0) * (1.0 - hole_cov).clamp(0.0, 1.0) * ca;
            let sa = (a * 255.0 + 0.5) as u32;
            if sa == 0 {
                continue;
            }
            let sr = (cr * a * 255.0 + 0.5) as u32;
            let sg = (cg * a * 255.0 + 0.5) as u32;
            let sb = (cb * a * 255.0 + 0.5) as u32;
            let off = (dst_row + cx0 as usize + lx) * 4;
            blend::source_over_premul(&mut data[off..off + 4], sr, sg, sb, sa);
        }
    }
}

fn draw_cut(pixmap: &mut Pixmap, path: &BezierPath, transform: Transform, strength: f32) {
    let strength = strength.clamp(0.0, 1.0);
    if strength <= 0.0 {
        return;
    }
    let Some((mx0, my0, mask)) =
        build_scoped_path_mask(pixmap.width(), pixmap.height(), path, transform)
    else {
        return;
    };
    let pw = pixmap.width() as usize;
    let mw = mask.width() as usize;
    let mh = mask.height() as usize;
    let mask_data = mask.data();
    let data = pixmap.data_mut();
    for ly in 0..mh {
        let dst_row = (my0 as usize + ly) * pw;
        let mrow = ly * mw;
        for lx in 0..mw {
            let m = mask_data[mrow + lx];
            if m == 0 {
                continue;
            }
            let keep = 1.0 - (f32::from(m) / 255.0) * strength;
            let off = (dst_row + mx0 as usize + lx) * 4;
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
}

fn draw_group(pixmap: &mut Pixmap, commands: &[Command], opacity: f32, offset: (f32, f32)) {
    let opacity = opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 || commands.is_empty() {
        return;
    }
    if opacity >= 1.0 && !contains_cut(commands) {
        paint_commands_offset(pixmap, commands, offset);
        return;
    }
    let Some(rect) = commands_bounds(commands, pixmap.width(), pixmap.height(), offset) else {
        return;
    };
    let Some(mut layer) = Pixmap::new(rect.width(), rect.height()) else {
        return;
    };
    paint_commands_offset(
        &mut layer,
        commands,
        (offset.0 + rect.x0 as f32, offset.1 + rect.y0 as f32),
    );
    let paint = PixmapPaint {
        opacity,
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Nearest,
    };
    pixmap.draw_pixmap(
        rect.x0,
        rect.y0,
        layer.as_ref(),
        &paint,
        SkiaTransform::identity(),
        None,
    );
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
    offset: (f32, f32),
) {
    if commands.is_empty() || area.width <= 0.0 || area.height <= 0.0 {
        return;
    }
    let shifted = shift_transform(transform, offset);
    let Some(clip_rect) = area_bounds(area, shifted, 1.0, pixmap.width(), pixmap.height()) else {
        return;
    };
    let Some(child_rect) = commands_bounds(commands, pixmap.width(), pixmap.height(), offset)
    else {
        return;
    };
    let Some(rect) = clip_rect.intersect(child_rect) else {
        return;
    };
    let Some(mask) = build_scoped_area_mask(rect, area, radius, shifted) else {
        return;
    };
    let Some(mut layer) = Pixmap::new(rect.width(), rect.height()) else {
        return;
    };
    paint_commands_offset(
        &mut layer,
        commands,
        (offset.0 + rect.x0 as f32, offset.1 + rect.y0 as f32),
    );
    apply_mask_in_place(&mut layer, &mask);
    let paint = PixmapPaint {
        opacity: 1.0,
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Nearest,
    };
    pixmap.draw_pixmap(
        rect.x0,
        rect.y0,
        layer.as_ref(),
        &paint,
        SkiaTransform::identity(),
        None,
    );
}
