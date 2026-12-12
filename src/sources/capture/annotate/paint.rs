//! Rasterizing the editor's marks onto the screenshot's pixels, on the save worker, and the png a
//! saved annotation is written as. The preview draws the same geometry as vectors; nothing here
//! runs on the draw thread.

use kanade_runtime::Color;

use super::text::{self, Seg};
use super::{Mark, Shape, Tool};

/*
 * the stroke's width in image pixels, the same for every shape: a fraction of the image's longest
 * side, so a mark reads the same on a small window and on a large one, but never a hairline
 */
pub fn stroke(width: u32, height: u32) -> f32 {
    (width.max(height) as f32 / 400.0).clamp(2.0, 12.0)
}

// a highlighter is a wide, soft stroke, and a redaction a solid box
const HIGHLIGHT: f32 = 3.5;

/*
 * the arrowhead's three points, its tip at `end` whichever way the arrow was drawn: the tip, then
 * the two base corners behind it. None for a shaft of no length
 */
pub fn arrow_head(start: (f32, f32), end: (f32, f32), thickness: f32) -> Option<[(f32, f32); 3]> {
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let length = (dx * dx + dy * dy).sqrt();

    if length < f32::EPSILON {
        return None;
    }

    let (unit_x, unit_y) = (dx / length, dy / length);
    let reach = (length * 0.3)
        .clamp(thickness * 3.0, thickness * 7.0)
        .min(length);
    let base = (end.0 - unit_x * reach, end.1 - unit_y * reach);
    let spread = reach * 0.45;

    // the base corners stand off the shaft's line, a half width each way
    Some([
        (end.0, end.1),
        (base.0 - unit_y * spread, base.1 + unit_x * spread),
        (base.0 + unit_y * spread, base.1 - unit_x * spread),
    ])
}

// draws `marks` onto plain RGBA `pixels`, width * height of them
pub fn paint(pixels: &mut [u8], width: u32, height: u32, marks: &[Mark]) {
    let thickness = stroke(width, height);

    for mark in marks {
        match mark {
            Mark::Shape(shape) => shape_mark(pixels, width, height, shape, thickness),
            Mark::Text(text_mark) => {
                let Some(layout) = text::layout(&text_mark.text, text_mark.size) else {
                    continue;
                };

                let edges = flatten(&layout.segments, text_mark.at);
                fill(pixels, width, height, &edges, text_mark.colour);
            }
        }
    }
}

fn shape_mark(pixels: &mut [u8], width: u32, height: u32, shape: &Shape, thickness: f32) {
    match shape.tool {
        Tool::Rectangle => {
            let (left, top) = (shape.min_x(), shape.min_y());
            let (right, bottom) = (shape.max_x(), shape.max_y());

            for (start, end) in [
                ((left, top), (right, top)),
                ((right, top), (right, bottom)),
                ((right, bottom), (left, bottom)),
                ((left, bottom), (left, top)),
            ] {
                segment(pixels, width, height, start, end, thickness, shape.colour);
            }
        }
        Tool::Arrow => {
            segment(
                pixels,
                width,
                height,
                shape.start,
                shape.end,
                thickness,
                shape.colour,
            );

            if let Some(head) = arrow_head(shape.start, shape.end, thickness) {
                triangle(pixels, width, height, head, shape.colour);
            }
        }
        Tool::Highlighter => segment(
            pixels,
            width,
            height,
            shape.start,
            shape.end,
            thickness * HIGHLIGHT,
            shape.colour,
        ),
        Tool::Redaction => rectangle(
            pixels,
            width,
            height,
            (shape.min_x(), shape.min_y()),
            (shape.max_x(), shape.max_y()),
            shape.colour,
        ),
        Tool::Crop | Tool::Text => {}
    }
}

fn segment(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    start: (f32, f32),
    end: (f32, f32),
    thickness: f32,
    colour: Color,
) {
    let half = thickness / 2.0;
    let left = (start.0.min(end.0) - half).floor() as i64;
    let right = (start.0.max(end.0) + half).ceil() as i64;
    let top = (start.1.min(end.1) - half).floor() as i64;
    let bottom = (start.1.max(end.1) + half).ceil() as i64;

    for y in top.max(0)..=bottom.min(i64::from(height) - 1) {
        for x in left.max(0)..=right.min(i64::from(width) - 1) {
            let distance = distance(x as f32 + 0.5, y as f32 + 0.5, start, end);
            let coverage = (half + 0.5 - distance).clamp(0.0, 1.0);

            if coverage > 0.0 {
                blend(pixels, width, x as u32, y as u32, colour, coverage);
            }
        }
    }
}

fn triangle(pixels: &mut [u8], width: u32, height: u32, points: [(f32, f32); 3], colour: Color) {
    let [a, b, c] = points;
    let left = a.0.min(b.0).min(c.0).floor() as i64;
    let right = a.0.max(b.0).max(c.0).ceil() as i64;
    let top = a.1.min(b.1).min(c.1).floor() as i64;
    let bottom = a.1.max(b.1).max(c.1).ceil() as i64;

    for y in top.max(0)..=bottom.min(i64::from(height) - 1) {
        for x in left.max(0)..=right.min(i64::from(width) - 1) {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let first = edge(a, b, px, py);
            let second = edge(b, c, px, py);
            let third = edge(c, a, px, py);
            let inside = (first >= 0.0 && second >= 0.0 && third >= 0.0)
                || (first <= 0.0 && second <= 0.0 && third <= 0.0);
            let margin = first.abs().min(second.abs()).min(third.abs());
            let coverage = (if inside { margin } else { -margin } + 0.5).clamp(0.0, 1.0);

            if coverage > 0.0 {
                blend(pixels, width, x as u32, y as u32, colour, coverage);
            }
        }
    }
}

// an axis-aligned box, its edges half covered so a redaction hides everything under it
fn rectangle(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    (left, top): (f32, f32),
    (right, bottom): (f32, f32),
    colour: Color,
) {
    let first_x = left.floor().max(0.0) as i64;
    let last_x = right.ceil().min(width as f32) as i64;
    let first_y = top.floor().max(0.0) as i64;
    let last_y = bottom.ceil().min(height as f32) as i64;

    for y in first_y..last_y {
        let vertical = ((y as f32 + 1.0).min(bottom) - (y as f32).max(top)).clamp(0.0, 1.0);

        for x in first_x..last_x {
            let horizontal = ((x as f32 + 1.0).min(right) - (x as f32).max(left)).clamp(0.0, 1.0);

            if vertical > 0.0 && horizontal > 0.0 {
                blend(
                    pixels,
                    width,
                    x as u32,
                    y as u32,
                    colour,
                    vertical * horizontal,
                );
            }
        }
    }
}

// the signed distance from the point to the line through `a` and `b`, positive on one side
fn edge(a: (f32, f32), b: (f32, f32), x: f32, y: f32) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = (dx * dx + dy * dy).sqrt();

    if length < f32::EPSILON {
        return 0.0;
    }

    ((x - a.0) * dy - (y - a.1) * dx) / length
}

// the distance from the point to the segment `start`-`end`
fn distance(x: f32, y: f32, start: (f32, f32), end: (f32, f32)) -> f32 {
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let length_squared = dx * dx + dy * dy;

    if length_squared < f32::EPSILON {
        return ((x - start.0).powi(2) + (y - start.1).powi(2)).sqrt();
    }

    let t = (((x - start.0) * dx + (y - start.1) * dy) / length_squared).clamp(0.0, 1.0);
    let (near_x, near_y) = (start.0 + t * dx, start.1 + t * dy);

    ((x - near_x).powi(2) + (y - near_y).powi(2)).sqrt()
}

fn blend(pixels: &mut [u8], width: u32, x: u32, y: u32, colour: Color, coverage: f32) {
    let index = (y as usize * width as usize + x as usize) * 4;
    let alpha = (colour.alpha() as f32 / 255.0) * coverage.clamp(0.0, 1.0);

    let Some(pixel) = pixels.get_mut(index..index + 4) else {
        return;
    };

    for (channel, source) in pixel
        .iter_mut()
        .zip([colour.red(), colour.green(), colour.blue()])
    {
        *channel = (source as f32 * alpha + *channel as f32 * (1.0 - alpha)).round() as u8;
    }

    // a screenshot is opaque, so a mark neither cuts a hole nor fades it
    pixel[3] = 255;
}

// one straight edge of a filled outline, in image pixels
#[derive(Debug, Clone, Copy)]
struct Edge {
    from: (f32, f32),
    to: (f32, f32),
}

/*
 * the glyph outlines as straight edges, curves split finely enough that a letter's edge reads
 * smooth at any size. `at` puts the run's top left corner where the text was placed
 */
fn flatten(segments: &[Seg], at: (f32, f32)) -> Vec<Edge> {
    let mut edges = Vec::new();
    let mut pen = at;
    let mut start = at;

    for segment in segments {
        match *segment {
            Seg::Move(x, y) => {
                pen = (x + at.0, y + at.1);
                start = pen;
            }
            Seg::Line(x, y) => {
                let next = (x + at.0, y + at.1);
                edges.push(Edge {
                    from: pen,
                    to: next,
                });
                pen = next;
            }
            Seg::Quad(x1, y1, x, y) => {
                let control = (x1 + at.0, y1 + at.1);
                let end = (x + at.0, y + at.1);
                let steps = steps(pen, control, end);

                let mut last = pen;
                for step in 1..=steps {
                    let t = step as f32 / steps as f32;
                    let point = quadratic(pen, control, end, t);
                    edges.push(Edge {
                        from: last,
                        to: point,
                    });
                    last = point;
                }
                pen = end;
            }
            Seg::Cubic(x1, y1, x2, y2, x, y) => {
                let first = (x1 + at.0, y1 + at.1);
                let second = (x2 + at.0, y2 + at.1);
                let end = (x + at.0, y + at.1);
                let steps = steps(pen, first, second).max(steps(pen, second, end));

                let mut last = pen;
                for step in 1..=steps {
                    let t = step as f32 / steps as f32;
                    let point = cubic(pen, first, second, end, t);
                    edges.push(Edge {
                        from: last,
                        to: point,
                    });
                    last = point;
                }
                pen = end;
            }
            Seg::Close => {
                if pen != start {
                    edges.push(Edge {
                        from: pen,
                        to: start,
                    });
                }
                pen = start;
            }
        }
    }

    edges
}

fn steps(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> usize {
    let span = (a.0 - b.0).abs() + (a.1 - b.1).abs() + (b.0 - c.0).abs() + (b.1 - c.1).abs();

    (span.ceil() as usize).clamp(4, 32)
}

fn quadratic(a: (f32, f32), b: (f32, f32), c: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    (
        u * u * a.0 + 2.0 * u * t * b.0 + t * t * c.0,
        u * u * a.1 + 2.0 * u * t * b.1 + t * t * c.1,
    )
}

fn cubic(a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    (
        u * u * u * a.0 + 3.0 * u * u * t * b.0 + 3.0 * u * t * t * c.0 + t * t * t * d.0,
        u * u * u * a.1 + 3.0 * u * u * t * b.1 + 3.0 * u * t * t * c.1 + t * t * t * d.1,
    )
}

/*
 * fills the outline `edges` bound, by the nonzero rule the font draws with: four sub-scanlines a
 * row, each span added to the pixels it crosses, so an edge is as smooth as the preview's
 */
fn fill(pixels: &mut [u8], width: u32, height: u32, edges: &[Edge], colour: Color) {
    if edges.is_empty() {
        return;
    }

    let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);

    for edge in edges {
        min_x = min_x.min(edge.from.0).min(edge.to.0);
        max_x = max_x.max(edge.from.0).max(edge.to.0);
        min_y = min_y.min(edge.from.1).min(edge.to.1);
        max_y = max_y.max(edge.from.1).max(edge.to.1);
    }

    let first_y = min_y.floor().max(0.0) as i64;
    let last_y = max_y.ceil().min(height as f32) as i64;
    let first_x = min_x.floor().max(0.0) as i64;
    let last_x = max_x.ceil().min(width as f32) as i64;

    if first_y >= last_y || first_x >= last_x {
        return;
    }

    const SAMPLES: usize = 4;

    let mut coverage = vec![0.0f32; (last_x - first_x + 2) as usize];
    let mut crossings: Vec<(f32, i32)> = Vec::new();

    for y in first_y..last_y {
        coverage.fill(0.0);

        for sample in 0..SAMPLES {
            let at = y as f32 + (sample as f32 + 0.5) / SAMPLES as f32;
            crossings.clear();

            for edge in edges {
                let ((ax, ay), (bx, by)) = (edge.from, edge.to);

                if (ay <= at && at < by) || (by <= at && at < ay) {
                    let t = (at - ay) / (by - ay);
                    crossings.push((ax + t * (bx - ax), if by > ay { 1 } else { -1 }));
                }
            }

            crossings.sort_by(|left, right| left.0.total_cmp(&right.0));

            let mut winding = 0;
            let mut start = 0.0;

            for &(x, direction) in crossings.iter() {
                let was = winding;
                winding += direction;

                if was == 0 && winding != 0 {
                    start = x;
                } else if was != 0 && winding == 0 {
                    span(&mut coverage, first_x, start, x, 1.0 / SAMPLES as f32);
                }
            }
        }

        for (index, amount) in coverage.iter().enumerate() {
            if *amount > 0.0 {
                blend(
                    pixels,
                    width,
                    (first_x + index as i64) as u32,
                    y as u32,
                    colour,
                    *amount,
                );
            }
        }
    }
}

// adds the horizontal part of the span `from`-`to` that each pixel covers, `weight` of a row
fn span(coverage: &mut [f32], first_x: i64, from: f32, to: f32, weight: f32) {
    if to <= from {
        return;
    }

    let first = from.floor() as i64;
    let last = to.ceil() as i64;

    for x in first..last {
        let left = (x as f32).max(from);
        let right = ((x + 1) as f32).min(to);

        if right > left {
            let index = (x - first_x) as usize;
            if let Some(slot) = coverage.get_mut(index) {
                *slot += (right - left) * weight;
            }
        }
    }
}

// an 8-bit RGBA png of the pixels
pub fn encode(width: u32, height: u32, pixels: &[u8]) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();

    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);

    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(pixels))
        .map_err(|error| format!("cannot encode the picture: {error}"))?;

    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(tool: Tool, start: (f32, f32), end: (f32, f32), colour: Color) -> Mark {
        Mark::Shape(Shape {
            tool,
            start,
            end,
            colour,
        })
    }

    #[test]
    fn an_arrowhead_sits_at_its_end_whichever_way_it_was_drawn() {
        let starts = [(0.0, 0.0), (100.0, 100.0), (100.0, 0.0), (0.0, 100.0)];
        let ends = [(100.0, 100.0), (0.0, 0.0), (0.0, 100.0), (100.0, 0.0)];

        for (start, end) in starts.into_iter().zip(ends) {
            let [tip, left, right] = arrow_head(start, end, 3.0).expect("a shaft has a head");

            assert_eq!(tip, end);

            for corner in [left, right] {
                let behind =
                    (corner.0 - tip.0) * (start.0 - end.0) + (corner.1 - tip.1) * (start.1 - end.1);

                assert!(behind > 0.0, "{corner:?} is not behind {tip:?}");
            }

            let length = ((start.0 - end.0).powi(2) + (start.1 - end.1).powi(2)).sqrt();
            let head = ((left.0 - tip.0).powi(2) + (left.1 - tip.1).powi(2)).sqrt();

            assert!(head < length, "the head is longer than its arrow");
        }
    }

    #[test]
    fn a_mark_draws_on_the_pixels_without_a_hole() {
        let mut pixels = vec![0u8; 20 * 20 * 4];

        paint(
            &mut pixels,
            20,
            20,
            &[mark(
                Tool::Rectangle,
                (4.0, 4.0),
                (16.0, 16.0),
                Color::WHITE,
            )],
        );

        let at = |x: usize, y: usize| pixels[(y * 20 + x) * 4];
        assert!(at(4, 10) > 0, "the left edge was not drawn");
        assert!(at(10, 4) > 0, "the top edge was not drawn");
        assert_eq!(at(10, 10), 0, "the rectangle's middle was drawn");
        assert_eq!(pixels[(10 * 20 + 4) * 4 + 3], 255);
    }

    #[test]
    fn a_redaction_hides_every_pixel_under_it() {
        // a busy picture: every pixel different, so a leak would show
        let mut pixels: Vec<u8> = (0..20 * 20 * 4).map(|index| (index * 37) as u8).collect();
        let before = pixels.clone();

        paint(
            &mut pixels,
            20,
            20,
            &[mark(
                Tool::Redaction,
                (5.0, 5.0),
                (15.0, 15.0),
                Color::BLACK,
            )],
        );

        // inside is the solid colour, whatever was under it
        for y in 6..15 {
            for x in 6..15 {
                let index = (y * 20 + x) * 4;
                assert_eq!(&pixels[index..index + 4], &[0, 0, 0, 255]);
            }
        }

        // and outside is untouched
        assert_eq!(&pixels[0..4], &before[0..4]);
    }

    #[test]
    fn a_highlighter_keeps_what_it_covers_readable() {
        let mut pixels = vec![255u8; 20 * 20 * 4];

        paint(
            &mut pixels,
            20,
            20,
            &[mark(
                Tool::Highlighter,
                (2.0, 10.0),
                (18.0, 10.0),
                Color::rgba(255, 230, 0, 120),
            )],
        );

        // tinted, not replaced: the white under it stays light
        let middle = (10 * 20 + 10) * 4;
        assert!(pixels[middle + 1] < 255 && pixels[middle + 2] < 255);
        assert_eq!(pixels[middle + 3], 255);
    }

    #[test]
    fn text_fills_its_letters_and_leaves_the_space_between_them() {
        let mut pixels = vec![255u8; 200 * 80 * 4];

        paint(
            &mut pixels,
            200,
            80,
            &[Mark::Text(super::super::TextMark {
                at: (10.0, 10.0),
                text: String::from("H"),
                colour: Color::BLACK,
                size: 48.0,
            })],
        );

        let dark = (0..200 * 80)
            .filter(|index| pixels[index * 4] < 128)
            .count();

        assert!(dark > 20, "the H drew nothing");
        assert!(dark < 200 * 80 / 2, "the H filled the whole box");
    }
}
