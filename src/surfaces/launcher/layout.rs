//! Geometry constants, viewport sizing, and row layout for the Launcher Surface.

use crate::island::geometry;
use crate::theme;
use crate::theme::space::{INSET, TARGET};
use crate::view;

// the content's width, which every row fills, as wide as the largest body (`island.width`)
pub(super) fn width() -> f32 {
    view::largest().width - 2.0 * INSET
}

pub(super) const FIELD: f32 = 50.0;
pub(super) const FIELD_INSET: f32 = 10.0;
pub(super) const DIVIDER: f32 = 1.0;
pub(super) const GAP: f32 = 6.0;
pub(super) const HEADER_CHROME: f32 = FIELD + DIVIDER + 2.0 * GAP;
pub(super) const HINT_SPACE: f32 = 44.0;

// raw vertical list room left by the largest body (`island.height`)
pub(super) fn available_room() -> f32 {
    (view::largest().height - 2.0 * INSET - HEADER_CHROME).max(ROW)
}

// snaps an available list height down to an exact integer count of full rows + gaps so the
// scroll viewport never clips a partial row at its bottom edge
pub(super) fn snapped_room(available: f32, row_height: f32) -> f32 {
    let step = row_height + ROW_GAP;
    let count = ((available + ROW_GAP + 1e-3) / step).floor().max(1.0);
    (count * row_height + (count - 1.0) * ROW_GAP).min(available)
}

// what the rows scroll in: exact whole rows within what the largest body (`island.height`) leaves
pub(super) fn room() -> f32 {
    snapped_room(available_room(), ROW)
}

// what a state, as no match, takes of the list
pub(super) const STATE: f32 = 120.0;

// `ROWS` at a time in the least largest body, more in a taller one
pub(super) const LEAST_LIST: f32 = geometry::CALENDAR.height - 2.0 * INSET - HEADER_CHROME;

pub(super) const ROWS: usize = 5;
pub(super) const ROW_GAP: f32 = 4.0;
pub(super) const ROW: f32 =
    ((LEAST_LIST - (ROWS - 1) as f32 * ROW_GAP) / ROWS as f32) as u32 as f32;
pub(super) const ROW_INSET: f32 = 10.0;

// a section's heading, above the answers it names
pub(super) const HEADER: f32 = 24.0;

// a row of the actions `Ctrl+K` opens, and the line under them that says a pin was refused
pub(super) const OFFER: f32 = 40.0;
pub(super) const NOTE: f32 = 22.0;

pub(super) const ICON: f32 = 28.0;
pub(super) const ICON_GAP: f32 = 12.0;

// the typed text's size, and the caret after it
pub(super) const QUERY: f32 = theme::text::TITLE_LARGE;
pub(super) const CARET: f32 = 2.0;

// a calculator's value read out in dots this far apart and this round, and the return keycap's room
pub(super) const DOT_PITCH: f32 = 3.5;
pub(super) const DOT_RADIUS: f32 = 1.4;
pub(super) const KEYCAP: f32 = 24.0;

pub(super) const QUERY_START: f32 = FIELD_INSET + TARGET + ICON_GAP;

// pixels per wheel line
pub(super) const WHEEL: f32 = 40.0;

/*
 * the list as the search scrolls it: a row for each answer and, with nothing typed, a heading
 * before each section's first. A heading has its own height, so the rows below keep their place
 * whatever a section holds
 */
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Layout {
    // each row top down, with its top and height
    pub(super) rows: Vec<(Line, f32, f32)>,

    // the top of each answer's row
    pub(super) answers: Vec<f32>,

    // the list's height, headings and gaps included
    pub(super) content: f32,
}

// a row of the list: a section's heading, or the answer at that place
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Line {
    Heading(&'static str),
    Answer(usize),
}

// a heading over a run of answers, and the answer it starts at
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Section {
    pub(super) title: &'static str,
    pub(super) at: usize,
}

impl Layout {
    // the answers alone, as a ranked query finds them
    #[cfg(test)]
    pub(super) fn plain(count: usize) -> Layout {
        Layout::of(&[], count)
    }

    pub(super) fn of(sections: &[Section], count: usize) -> Layout {
        let mut rows = Vec::with_capacity(count + sections.len());
        let mut answers = Vec::with_capacity(count);
        let mut top = 0.0;
        let mut next = sections.iter().peekable();

        for at in 0..count {
            // a section with nothing to list shows no heading
            while let Some(section) = next.peek()
                && section.at <= at
            {
                rows.push((Line::Heading(section.title), top, HEADER));
                top += HEADER + ROW_GAP;
                next.next();
            }

            answers.push(top);
            rows.push((Line::Answer(at), top, ROW));
            top += ROW + ROW_GAP;
        }

        Layout {
            rows,
            answers,
            content: (top - ROW_GAP).max(0.0),
        }
    }

    // how far the list can scroll: none while it fits
    pub(super) fn most(&self) -> f32 {
        (self.content - room()).max(0.0)
    }

    // the list as tall as its rows, scrolling once they reach past the room
    pub(super) fn listed(&self) -> f32 {
        self.content.min(room())
    }

    // the least scroll from `offset` that shows the answer at `at` whole
    pub(super) fn reveal(&self, offset: f32, at: usize) -> f32 {
        let Some(&top) = self.answers.get(at) else {
            return offset.clamp(0.0, self.most());
        };

        offset
            .min(top)
            .max(top + ROW - room())
            .clamp(0.0, self.most())
    }

    // the first and last answers that show whole at `offset`, the nearest when none does
    pub(super) fn whole(&self, offset: f32) -> (usize, usize) {
        let end = offset + room();
        let start = self.answers.partition_point(|&top| top < offset - 0.5);
        let mut first = None;
        let mut last = 0;

        for (at, &top) in self.answers[start..].iter().enumerate() {
            if top + ROW > end + 0.5 {
                break;
            }
            let index = start + at;
            first.get_or_insert(index);
            last = index;
        }

        first.map_or_else(
            || {
                let nearest = self
                    .answers
                    .partition_point(|&top| top + ROW <= offset)
                    .min(self.answers.len().saturating_sub(1));

                (nearest, nearest)
            },
            |first| (first, last),
        )
    }
}

// how tall a list `list` pixels high asks the body to be, or a state for none; the island caps it
pub(super) fn asks(list: f32) -> f32 {
    let list = if list <= 0.0 { STATE } else { list };

    2.0 * INSET + HEADER_CHROME + list
}
