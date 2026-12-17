mod lines;

use std::cell::RefCell;
use std::collections::HashMap;

use ttf_parser::Face;

use crate::graphics::{Area, Renderer, font};
use crate::{Color, Size, Weight};

use super::Widget;

use lines::Rules;

const CELL_CACHE_LIMIT: usize = 128;

thread_local! {
    // Cached widest ASCII digit width per (face_ptr, size_bits) for Text::tabular().
    static DIGIT_CELLS: RefCell<HashMap<(usize, u32), f32>> = RefCell::new(HashMap::new());
}

fn digit_cell(face: &'static Face<'static>, size: f32) -> f32 {
    let key = (std::ptr::from_ref(face) as usize, size.to_bits());
    if let Some(width) = DIGIT_CELLS.with_borrow(|cells| cells.get(&key).copied()) {
        return width;
    }

    let width = ('0'..='9')
        .map(|digit| lines::measure(digit.encode_utf8(&mut [0; 4]), face, size))
        .fold(0.0, f32::max);

    DIGIT_CELLS.with_borrow_mut(|cells| {
        if cells.len() >= CELL_CACHE_LIMIT {
            cells.clear();
        }
        cells.insert(key, width);
    });

    width
}

// Yields slices of `content`: each ASCII digit alone (is_digit = true), and contiguous non-digit runs.
fn for_each_tabular_run(content: &str, mut visit: impl FnMut(&str, bool)) {
    let bytes = content.as_bytes();
    let mut start = 0;

    for (i, &b) in bytes.iter().enumerate() {
        if b.is_ascii_digit() {
            if start < i {
                visit(&content[start..i], false);
            }
            visit(&content[i..i + 1], true);
            start = i + 1;
        }
    }

    if start < content.len() {
        visit(&content[start..], false);
    }
}

pub struct Text {
    content: String,
    size: f32,
    color: Color,
    font: Option<String>,
    weight: Weight,
    rules: Rules,

    // sized by the letters' own shapes instead of their advance, so an icon centers exactly
    tight: bool,

    // every digit in a cell as wide as the widest, so a changing number does not shift its neighbours
    tabular: bool,
}

impl Text {
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            size: 16.0,
            color: Color::BLACK,
            font: None,
            weight: Weight::Regular,
            rules: Rules::default(),
            tight: false,
            tabular: false,
        }
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;

        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;

        self
    }

    pub fn font(mut self, family: &str) -> Self {
        self.font = Some(String::from(family));

        self
    }

    pub fn weight(mut self, weight: impl Into<Weight>) -> Self {
        self.weight = weight.into();

        self
    }

    pub fn wrap(mut self) -> Self {
        self.rules.wrap = true;

        self
    }

    // Like word wrapping, but oversized tokens (e.g. an action ID) also fit the available width.
    pub fn wrap_anywhere(mut self) -> Self {
        self.rules.wrap = true;
        self.rules.break_words = true;
        self
    }

    pub fn elide(mut self) -> Self {
        self.rules.elide = true;

        self
    }

    pub fn max_lines(mut self, count: usize) -> Self {
        self.rules.max_lines = Some(count);

        self
    }

    pub fn tight(mut self) -> Self {
        self.tight = true;

        self
    }

    /*
     * Digits take equal room, a clock or a level that counts does not jitter. The shaper draws
     * each digit as it is; the cell is laid here, so a family whose digits differ in width still
     * lines up. For short, one-line numerals, not wrapped or elided text
     */
    pub fn tabular(mut self) -> Self {
        debug_assert!(
            !(self.rules.wrap || self.rules.elide || self.tight),
            "tabular text is one line of numerals, not wrapped, elided or tight"
        );
        self.tabular = true;

        self
    }

    // the room one digit takes when digits are tabular
    fn cell(&self, face: &'static Face<'static>) -> f32 {
        digit_cell(face, self.size)
    }

    // how tall it is once laid out in this width, for wrapped text whose height depends on it
    pub fn height_in(&self, width: f32) -> f32 {
        let font = self.face();

        if !self.rules.wrap && !self.rules.break_words {
            let count = usize::from(self.rules.max_lines != Some(0));
            return lines::stack_height(font, self.size, count);
        }

        let arranged = lines::arrange(&self.content, font, self.size, width, self.rules);

        lines::stack_height(font, self.size, arranged.len())
    }

    fn face(&self) -> &'static Face<'static> {
        font::load_weighted(self.font.as_deref(), self.weight)
    }
}

impl Widget for Text {
    fn width(&self) -> Size {
        // wrapped or elided text takes the width it is given and fits itself into it
        if self.rules.wrap || self.rules.elide {
            return Size::Parent;
        }

        if self.tight {
            let (left, right) = lines::ink(&self.content, self.face(), self.size);

            return Size::Fixed(right - left);
        }

        if self.tabular {
            let face = self.face();
            let cell = self.cell(face);
            let mut total = 0.0;

            for_each_tabular_run(&self.content, |run, is_digit| {
                if is_digit {
                    total += cell;
                } else {
                    total += lines::measure(run, face, self.size);
                }
            });

            return Size::Fixed(total);
        }

        Size::Fixed(lines::measure(&self.content, self.face(), self.size))
    }

    fn height(&self) -> Size {
        /*
         * the width is only known when drawing,
         * so wrapped text without a line limit cannot know its height yet
         */
        let count = match (self.rules.wrap, self.rules.max_lines) {
            (false, _) => 1,
            (true, Some(count)) => count,
            (true, None) => return Size::Parent,
        };

        Size::Fixed(lines::stack_height(self.face(), self.size, count))
    }

    fn draw(&self, renderer: &mut Renderer, area: Area) {
        let font = self.face();

        // the ink starts at the area's left edge, not the pen
        let area = if self.tight {
            let (left, _) = lines::ink(&self.content, font, self.size);

            Area::new(area.x - left, area.y, area.width, area.height)
        } else {
            area
        };

        if self.tabular {
            let line_height = lines::height(font, self.size);
            let cell = self.cell(font);
            let mut left = area.x;

            for_each_tabular_run(&self.content, |run, is_digit| {
                let own = lines::measure(run, font, self.size);
                let (width, inset) = if is_digit {
                    (cell, (cell - own) / 2.0)
                } else {
                    (own, 0.0)
                };

                renderer.text(
                    run,
                    font,
                    self.size,
                    self.color,
                    Area::new(left + inset, area.y, own.max(1.0), line_height),
                );

                left += width;
            });

            return;
        }

        // Fast path for single-line text without wrapping or word-breaking: draw directly without
        // allocating a Vec<String> in lines::arrange().
        if !self.rules.wrap && !self.rules.break_words {
            if self.rules.max_lines == Some(0) {
                return;
            }
            if !self.rules.elide || lines::measure(&self.content, font, self.size) <= area.width {
                let line_height = lines::height(font, self.size);
                let line_area = Area::new(area.x, area.y, area.width, line_height);
                renderer.text(&self.content, font, self.size, self.color, line_area);
                return;
            }
        }

        let arranged = lines::arrange(&self.content, font, self.size, area.width, self.rules);

        let line_height = lines::height(font, self.size);
        let spacing = lines::spacing(font, self.size);

        let mut top = area.y;

        for line in arranged {
            let line_area = Area::new(area.x, top, area.width, line_height);

            renderer.text(&line, font, self.size, self.color, line_area);

            top += spacing;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabular_digit_cell_is_cached_and_matches_max_digit_width() {
        let text = Text::new("12:34%").size(16.0).tabular();
        let face = text.face();
        let expected_cell = ('0'..='9')
            .map(|d| lines::measure(d.encode_utf8(&mut [0; 4]), face, 16.0))
            .fold(0.0, f32::max);

        assert_eq!(text.cell(face), expected_cell);
        assert_eq!(text.cell(face), expected_cell);

        let expected_width = expected_cell * 4.0
            + lines::measure(":", face, 16.0)
            + lines::measure("%", face, 16.0);
        assert_eq!(text.width(), Size::Fixed(expected_width));
    }

    #[test]
    fn plain_single_line_text_fast_path_draws_and_respects_max_lines_zero() {
        let mut renderer = Renderer::new(1.0);
        let text = Text::new("Hello").size(16.0);
        text.draw(&mut renderer, Area::new(0.0, 0.0, 200.0, 24.0));
        assert!(!renderer.finish().is_empty());

        let mut empty_renderer = Renderer::new(1.0);
        let hidden = Text::new("Hello").size(16.0).max_lines(0);
        hidden.draw(&mut empty_renderer, Area::new(0.0, 0.0, 200.0, 24.0));
        assert!(empty_renderer.finish().is_empty());
    }
}
