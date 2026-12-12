//! The letters of a text annotation: shaped once into outlines that both the preview and the
//! saved copy draw, so the two never disagree about a glyph. The face is the shell's own family
//! (`appearance.font`, else the vendored Open Sauce One), read through fontconfig when it is set.

use std::ffi::CString;
use std::sync::OnceLock;

use fontconfig::{FC_FAMILY, FC_WEIGHT, Fontconfig, Pattern};
use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder};
use rustybuzz::{Face, UnicodeBuffer};

use crate::config;

// one step of a glyph outline, in the text's own pixels
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

// a run of text laid out with its top left corner at 0,0
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub segments: Vec<Seg>,
    pub width: f32,

    // how far the face reaches above and below the baseline
    pub ascent: f32,
    pub descent: f32,
}

// the face and its file, kept for the process: the bytes live as long as the outlines do
fn font() -> Option<(&'static [u8], u32)> {
    static FONT: OnceLock<Option<(&'static [u8], u32)>> = OnceLock::new();

    *FONT.get_or_init(|| {
        let Some(family) = config::get().appearance.font.clone() else {
            crate::face::install();

            return crate::face::bytes("Regular").map(|bytes| (bytes, 0));
        };

        let fontconfig = Fontconfig::new()?;
        let mut pattern = Pattern::new(&fontconfig).ok()?;
        pattern
            .add_string(FC_FAMILY, &CString::new(family).ok()?)
            .ok()?;
        pattern.add_integer(FC_WEIGHT, 80).ok()?;

        let found = pattern.font_match().ok()?;
        let index = u32::try_from(found.face_index().ok()?).ok()?;
        let bytes = std::fs::read(found.filename().ok()?).ok()?;
        let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());

        Some((bytes, index))
    })
}

// `text` at `size` pixels, its outlines in a box whose top left is 0,0
pub fn layout(text: &str, size: f32) -> Option<Layout> {
    if text.is_empty() || size <= 0.0 {
        return None;
    }

    let (data, index) = font()?;
    let face = Face::from_slice(data, index)?;
    let scale = size / face.units_per_em() as f32;
    let ascent = f32::from(face.ascender()) * scale;
    let descent = -f32::from(face.descender()) * scale;

    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);

    let shaped = rustybuzz::shape(&face, &[], buffer);
    let mut segments = Vec::new();
    let mut pen = 0.0;

    for (info, position) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        let x = pen + position.x_offset as f32 * scale;
        let baseline = ascent - position.y_offset as f32 * scale;

        let mut outline = Outline {
            segments: &mut segments,
            scale,
            x,
            baseline,
        };

        face.outline_glyph(GlyphId(info.glyph_id as u16), &mut outline);
        pen += position.x_advance as f32 * scale;
    }

    Some(Layout {
        segments,
        width: pen,
        ascent,
        descent,
    })
}

// a glyph's outline from font units into pixels, at the pen and baseline of the run
struct Outline<'a> {
    segments: &'a mut Vec<Seg>,
    scale: f32,
    x: f32,
    baseline: f32,
}

impl Outline<'_> {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.baseline - y * self.scale)
    }
}

impl OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.segments.push(Seg::Move(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.segments.push(Seg::Line(x, y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.at(x1, y1), self.at(x, y));
        self.segments.push(Seg::Quad(x1, y1, x, y));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.segments.push(Seg::Cubic(x1, y1, x2, y2, x, y));
    }

    fn close(&mut self) {
        self.segments.push(Seg::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_lays_out_its_letters_and_their_outlines() {
        let layout = layout("Hi", 32.0).expect("the shell's face draws letters");

        assert!(layout.width > 0.0, "the run has no width");
        assert!(layout.ascent > 0.0);
        assert!(!layout.segments.is_empty(), "no glyph outline");

        // every outline is in the run's own box, near its letters
        let xs: Vec<f32> = layout
            .segments
            .iter()
            .map(|segment| match *segment {
                Seg::Move(x, _) | Seg::Line(x, _) => x,
                Seg::Quad(_, _, x, _) | Seg::Cubic(_, _, _, _, x, _) => x,
                Seg::Close => 0.0,
            })
            .collect();

        assert!(xs.iter().all(|x| *x >= -1.0 && *x <= layout.width + 1.0));
    }

    #[test]
    fn no_text_has_no_layout() {
        assert!(layout("", 32.0).is_none());
        assert!(layout("Hi", 0.0).is_none());
    }
}
