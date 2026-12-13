/*
 * Where each letter of a line draws: a caret or a selection in text that mixes directions follows
 * the visual order, not the logical one. The letters are measured once and put in the order the
 * shaping puts them, so an index into the text can be turned into a place on the line.
 */

use unicode_bidi::{BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation;

use crate::Weight;
use crate::graphics::{font, shape};

// one grapheme where it draws, `from` and `to` in bytes of the line
struct Letter {
    from: usize,
    to: usize,
    x: f32,
    width: f32,
    right_to_left: bool,
}

// a line laid out in visual order
pub struct Line {
    letters: Vec<Letter>,
    width: f32,
}

impl Line {
    pub fn new(text: &str, size: f32) -> Self {
        Self::weighted(text, size, Weight::Regular)
    }

    pub fn weighted(text: &str, size: f32, weight: impl Into<Weight>) -> Self {
        let face = font::load_weighted(None, weight.into());
        let advances = shape::grapheme_advances(text, face, size);

        let mut letters: Vec<Letter> = text
            .grapheme_indices(true)
            .enumerate()
            .map(|(index, (at, cluster))| Letter {
                from: at,
                to: at + cluster.len(),
                x: 0.0,
                width: advances.get(index).copied().unwrap_or(0.0),
                right_to_left: false,
            })
            .collect();

        let levels = levels(text, &letters);

        let mut pen = 0.0;

        for index in BidiInfo::reorder_visual(&levels) {
            let letter = &mut letters[index];

            letter.x = pen;
            letter.right_to_left = levels[index].is_rtl();

            pen += letter.width;
        }

        Self {
            letters,
            width: pen,
        }
    }

    // The nearest grapheme edge in visual order, in bytes of the original text.
    pub fn hit(&self, x: f32) -> usize {
        let Some(letter) = self.letters.iter().min_by(|a, b| {
            let distance = |l: &Letter| (l.x - x).max(x - l.x - l.width).max(0.0);
            distance(a).total_cmp(&distance(b))
        }) else {
            return 0;
        };
        if (x < letter.x + letter.width / 2.0) != letter.right_to_left {
            letter.from
        } else {
            letter.to
        }
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    /*
     * Where a caret at byte `at` draws. A caret takes the edge of the letter before it, except
     * one entering a right-to-left run, which takes that run's own start on its right: the two
     * ends of a run then show on their own side instead of folding onto one.
     */
    pub fn caret(&self, at: usize) -> f32 {
        let before = self
            .letters
            .iter()
            .take_while(|letter| letter.to <= at)
            .count();

        match before.checked_sub(1).map(|index| &self.letters[index]) {
            Some(letter) if letter.right_to_left => letter.x,
            Some(letter) => match self.letters.get(before) {
                Some(next) if next.right_to_left => next.x + next.width,
                _ => letter.x + letter.width,
            },
            // the line's start takes the first letter's edge, which is its right if it runs so
            None => match self.letters.first() {
                Some(letter) if letter.right_to_left => letter.x + letter.width,
                Some(letter) => letter.x,
                None => 0.0,
            },
        }
    }

    // the pieces a selection covers, left to right: text that mixes directions is not one box
    pub fn selection(&self, from: usize, to: usize) -> Vec<(f32, f32)> {
        let mut pieces: Vec<(f32, f32)> = self
            .letters
            .iter()
            .filter(|letter| letter.from >= from && letter.to <= to)
            .map(|letter| (letter.x, letter.x + letter.width))
            .collect();

        pieces.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut merged: Vec<(f32, f32)> = Vec::with_capacity(pieces.len());

        for (left, right) in pieces {
            match merged.last_mut() {
                Some(last) if left <= last.1 + 0.5 => last.1 = last.1.max(right),
                _ => merged.push((left, right)),
            }
        }

        merged
    }
}

// the bidi level of each letter, after the line's trailing spaces are put back as a line end does
fn levels(text: &str, letters: &[Letter]) -> Vec<Level> {
    let bidi = BidiInfo::new(text, None);

    let mut levels = Vec::with_capacity(letters.len());

    for paragraph in &bidi.paragraphs {
        let range = paragraph.range.clone();
        let resolved = bidi.reordered_levels(paragraph, range.clone());

        for letter in letters.iter().filter(|letter| range.contains(&letter.from)) {
            levels.push(resolved[letter.from]);
        }
    }

    levels
}

#[cfg(test)]
mod tests {
    use super::*;

    // each end of a right-to-left run shows on its own side, not folded onto the other
    #[test]
    fn a_caret_in_mixed_text_follows_the_runs() {
        let text = "abc אבג def";
        let line = Line::new(text, 16.0);

        // "abc " then the Hebrew run, right to left, then " def"
        let entering = line.caret(4);
        let leaving = line.caret(10);

        assert_eq!(line.caret(0), 0.0);
        assert_eq!(line.caret(text.len()), line.width());

        assert!(entering > line.caret(3));
        assert!(leaving < entering);
        assert!(leaving < line.caret(11));

        // inside the run the caret walks left, as the letters are drawn
        assert!(line.caret(7) < entering);
        assert!(line.caret(7) > leaving);
    }

    #[test]
    fn a_selection_over_a_right_to_left_run_is_one_box() {
        let line = Line::new("abc אבג def", 16.0);

        let whole: Vec<(f32, f32)> = line.selection(0, 14);

        assert_eq!(whole.len(), 1);
        assert!((whole[0].1 - line.width()).abs() < 0.01);

        // the Hebrew run alone is one box, inside the line
        let hebrew = line.selection(4, 10);

        assert_eq!(hebrew.len(), 1);
        assert!(hebrew[0].0 > 0.0 && hebrew[0].1 < line.width());

        assert!(line.selection(4, 4).is_empty());
    }
}
