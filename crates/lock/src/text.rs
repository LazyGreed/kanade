//! Text on the lock screen: shaped by rustybuzz and filled from the font's own outlines, so it
//! needs no text stack of its own; a variable font is set to the weight asked.

use std::path::PathBuf;
use std::sync::Arc;

use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder, Tag};
use rustybuzz::{Face, Feature, UnicodeBuffer, Variation};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::Color;

/*
 * a font file, the face in it, and its weight: a variable font is set to it, a static one is the
 * weight already
 */
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FontFile {
    pub path: PathBuf,

    // as fontconfig says it: a variable font's named instance above the face's own index
    pub index: u32,
    pub weight: f32,

    // set when the shell embeds the face, so the lock does not read `path`
    pub bytes: Option<&'static [u8]>,
}

impl FontFile {
    // the face in the file, without the named instance, which `weight` stands for
    fn face(&self) -> u32 {
        self.index & 0xFFFF
    }
}

// a face of a font file read, which others of the same file share
#[derive(Clone)]
pub(crate) struct Font {
    file: FontFile,
    data: Arc<[u8]>,
}

impl Font {
    // none if the face does not parse, so one kept always does
    pub(crate) fn new(file: &FontFile, data: Arc<[u8]>) -> Option<Font> {
        Face::from_slice(&data, file.face())?;

        Some(Font {
            file: file.clone(),
            data,
        })
    }

    pub(crate) fn family<'a>(&'a self, fallbacks: &'a [Font], text: &str) -> Family<'a> {
        let weight = self.file.weight;
        let mut faces = Vec::with_capacity(1 + if text.is_ascii() { 0 } else { fallbacks.len() });
        if let Some(face) = self.face(weight) {
            faces.push(face);
        }
        if !text.is_ascii() {
            faces.extend(fallbacks.iter().filter_map(|font| font.face(weight)));
        }
        Family(faces)
    }

    fn face(&self, weight: f32) -> Option<Face<'_>> {
        let mut face = Face::from_slice(&self.data, self.file.face())?;

        face.set_variations(&[Variation {
            tag: Tag::from_bytes(b"wght"),
            value: weight,
        }]);

        Some(face)
    }
}

// Reuse the parsed faces when fitting and drawing a label.
pub(crate) struct Family<'a>(Vec<Face<'a>>);

impl Family<'_> {
    pub(crate) fn fitted(&self, text: &str, size: f32, width: f32) -> Line {
        let line = self.shape(text, size, false);
        if text.is_empty() || width <= 0.0 || line.width <= width {
            return line;
        }
        let starts = text.char_indices().map(|(i, _)| i).collect::<Vec<_>>();
        let end = starts.partition_point(|&i| {
            self.shape(&format!("{}…", &text[..i]), size, false).width <= width
        });
        self.shape(
            &format!("{}…", &text[..starts[end.saturating_sub(1)]]),
            size,
            false,
        )
    }

    /*
     * `text` laid out at `size` pixels, its figures all as wide if `tabular`, so a clock does not
     * shift as it ticks
     */
    pub(crate) fn shape(&self, text: &str, size: f32, tabular: bool) -> Line {
        let Some(face) = self.0.first() else {
            return Line {
                glyphs: Vec::new(),
                width: 0.0,
                size,
                ascender: 0.0,
                descender: 0.0,
                cap: size * 0.7,
            };
        };
        let scale = size / face.units_per_em() as f32;
        let features = if tabular {
            vec![Feature::new(Tag::from_bytes(b"tnum"), 1, ..)]
        } else {
            Vec::new()
        };
        let mut x = 0.0;
        let mut glyphs = Vec::new();
        let mut run = |index: usize, part: &str| {
            let face = &self.0[index];
            let scale = size / face.units_per_em() as f32;
            let mut buffer = UnicodeBuffer::new();
            buffer.push_str(part);
            let shaped = rustybuzz::shape(face, &features, buffer);
            for (info, position) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
                glyphs.push(Glyph {
                    face: index,
                    id: info.glyph_id as u16,
                    x: x + position.x_offset as f32 * scale,
                    y: position.y_offset as f32 * scale,
                });
                x += position.x_advance as f32 * scale;
            }
        };
        let (mut start, mut current) = (0, 0);
        if self.0.len() > 1 {
            for (i, ch) in text.char_indices() {
                if ch.is_whitespace() && self.0[current].glyph_index(ch).is_some() {
                    continue;
                }
                let index = self
                    .0
                    .iter()
                    .position(|f| f.glyph_index(ch).is_some())
                    .unwrap_or(0);
                if current != index {
                    if i > start {
                        run(current, &text[start..i]);
                    }
                    (start, current) = (i, index);
                }
            }
        }
        run(current, &text[start..]);

        Line {
            glyphs,
            width: x,
            size,
            ascender: f32::from(face.ascender()) * scale,
            descender: -f32::from(face.descender()) * scale,
            cap: face
                .capital_height()
                .map_or(size * 0.7, |cap| f32::from(cap) * scale),
        }
    }

    /*
     * `line` filled in `color` with its baseline's left end at `x`, `baseline`, faded by
     * `opacity`
     */
    pub(crate) fn draw(
        &self,
        pixmap: &mut Pixmap,
        line: &Line,
        (x, baseline): (f32, f32),
        color: Color,
        opacity: f32,
    ) {
        let mut outline = Outline {
            path: PathBuilder::new(),
            scale: 0.0,
            x: 0.0,
            y: 0.0,
        };

        for glyph in &line.glyphs {
            let Some(face) = self.0.get(glyph.face) else {
                continue;
            };
            outline.scale = line.size / face.units_per_em() as f32;
            outline.x = x + glyph.x;
            outline.y = baseline - glyph.y;
            face.outline_glyph(GlyphId(glyph.id), &mut outline);
        }

        let Some(path) = outline.path.finish() else {
            return;
        };

        let mut paint = Paint::default();
        paint.set_color(color.faded(opacity).skia());
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[derive(Debug, Clone, Copy)]
struct Glyph {
    face: usize,
    id: u16,
    x: f32,
    y: f32,
}

// a run of text laid out, in pixels
pub(crate) struct Line {
    glyphs: Vec<Glyph>,
    pub width: f32,
    size: f32,

    // how far above and below the baseline the font reaches, and how tall its capitals are
    pub ascender: f32,
    pub descender: f32,
    pub cap: f32,
}

// the outlines of glyphs, from font units up, into one path at a pen position
struct Outline {
    path: PathBuilder,
    scale: f32,
    x: f32,
    y: f32,
}

impl Outline {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.y - y * self.scale)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.at(x1, y1), self.at(x, y));
        self.path.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.path.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.path.close();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fitted_does_not_panic_on_empty_text_or_non_positive_width() {
        let (_, faces) = crate::preview::embedded_faces().expect("embedded fonts parse");
        let family = faces.regular.family(&[], "");

        let empty_neg = family.fitted("", 16.0, -10.0);
        assert_eq!(empty_neg.width, 0.0);

        let empty_zero = family.fitted("", 16.0, 0.0);
        assert_eq!(empty_zero.width, 0.0);

        let text_zero = family.fitted("hello", 16.0, 0.0);
        assert!(text_zero.width > 0.0);

        let text_neg = family.fitted("hello", 16.0, -5.0);
        assert!(text_neg.width > 0.0);
    }
}
