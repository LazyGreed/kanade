mod caret;
mod field;
pub(crate) mod fields;
mod targets;

pub use field::single_line;

use std::rc::Rc;

use crate::graphics::{Area, Renderer};
use crate::input::{Target, focus};
use crate::{Color, Size, Text};

use super::Widget;

pub use caret::Line;
use field::Field;

// shared, so the key handler kept after a redraw still reaches it
pub type TextHandler = Rc<dyn Fn(String)>;

const CURSOR_WIDTH: f32 = 1.5;

// the letters of the composed text an input method's preedit takes
struct Composing {
    from: usize,
    to: usize,

    // the letters of the preedit its cursor marks, none when the method hides it
    marked: Option<(usize, usize)>,
}

pub struct TextInput {
    // the view builds a fresh input on every redraw, so the text is kept under this name
    id: &'static str,

    placeholder: String,
    size: f32,
    color: Color,
    width: Size,

    // shows a dot in place of each letter
    password: bool,

    // takes the keyboard as soon as it is drawn, without a click
    focused: bool,

    on_change: Option<TextHandler>,
    on_submit: Option<TextHandler>,
}

impl TextInput {
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            placeholder: String::new(),
            size: 16.0,
            color: Color::BLACK,
            width: Size::Parent,
            password: false,
            focused: false,
            on_change: None,
            on_submit: None,
        }
    }

    pub fn width(mut self, width: impl Into<Size>) -> Self {
        self.width = width.into();

        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;

        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;

        self
    }

    // shown faded while the input is empty
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();

        self
    }

    pub fn password(mut self) -> Self {
        self.password = true;

        self
    }

    pub fn focused(mut self) -> Self {
        self.focused = true;

        self
    }

    // replaces what the input holds, with the cursor at the end
    pub fn set_text(id: &'static str, text: &str) {
        let field = Field {
            text: String::from(text),
            cursor: text.chars().count(),
            ..Field::default()
        };

        fields::set(id, field);
    }

    // what the input holds now; on the draw thread, which the inputs live on
    pub fn text(id: &'static str) -> String {
        fields::get(id).text
    }

    // the input of this id takes the keyboard when it is next drawn
    pub fn focus(id: &'static str) {
        focus::want(id);
    }

    // whether this input currently receives keys
    pub fn is_focused(id: &'static str) -> bool {
        focus::has(id)
    }

    // gives up the keyboard only when this input has it
    pub fn blur_if_focused(id: &'static str) -> bool {
        focus::clear_if(id)
    }

    // takes the keyboard from whichever input has it
    pub fn blur() {
        focus::clear();
    }

    // no input is being composed in any more, which is what the input method leaving means
    pub(crate) fn end_composition() {
        fields::end_composition();
    }

    // runs after every change to the text, with the whole new text
    pub fn on_change(mut self, handler: impl Fn(String) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));

        self
    }

    // runs when Enter is pressed
    pub fn on_submit(mut self, handler: impl Fn(String) + 'static) -> Self {
        self.on_submit = Some(Rc::new(handler));

        self
    }

    // the text as it is drawn, which hides a password
    fn shown(&self, text: &str) -> String {
        if !self.password {
            return String::from(text);
        }

        "•".repeat(text.chars().count())
    }

    fn label(&self, content: impl Into<String>, color: Color) -> Text {
        Text::new(content).size(self.size).color(color)
    }

    // the text with what an input method is composing at the cursor, which is not in the field yet
    fn composed(field: &Field) -> String {
        let Some(preedit) = &field.preedit else {
            return field.text.clone();
        };

        let mut text = field.text.clone();

        text.insert_str(field.byte_index(field.cursor), &preedit.text);

        text
    }

    // the letters of the composed text the preedit takes, and where its cursor sits among them
    fn composing(field: &Field) -> Option<Composing> {
        let preedit = field.preedit.as_ref()?;

        let letters = |end: usize| preedit.text[..end].chars().count();

        let marked = preedit
            .cursor
            .map(|(from, to)| (letters(from), letters(to)));

        Some(Composing {
            from: field.cursor,
            to: field.cursor + letters(preedit.text.len()),
            marked,
        })
    }

    // the letter index the caret stands at, none while the input method hides it
    fn caret_at(field: &Field) -> Option<usize> {
        match Self::composing(field) {
            None => Some(field.cursor),
            Some(Composing { from, marked, .. }) => marked.map(|(_, to)| from + to),
        }
    }

    fn draw_cursor(&self, renderer: &mut Renderer, x: f32, area: Area) {
        let cursor = Area::new(area.x + x, area.y, CURSOR_WIDTH, area.height);

        renderer.rectangle(cursor, self.color, 0.0);
    }

    // the text color at a third of its strength, behind the letters a range covers
    fn tint(
        &self,
        renderer: &mut Renderer,
        line: &Line,
        from: usize,
        to: usize,
        scroll: f32,
        area: Area,
    ) {
        let tint = Color::rgba(self.color.r, self.color.g, self.color.b, self.color.a / 3);

        for (left, right) in line.selection(from, to) {
            renderer.rectangle(
                Area::new(area.x + left - scroll, area.y, right - left, area.height),
                tint,
                0.0,
            );
        }
    }

    // an underline below the letters an input method is composing, the marked part tinted
    fn draw_preedit(
        &self,
        renderer: &mut Renderer,
        shown: &str,
        line: &Line,
        field: &Field,
        scroll: f32,
        area: Area,
    ) {
        let Some(Composing { from, to, marked }) = Self::composing(field) else {
            return;
        };

        if let Some((begin, end)) = marked.filter(|(begin, end)| begin != end) {
            self.tint(
                renderer,
                line,
                byte_index(shown, from + begin),
                byte_index(shown, from + end),
                scroll,
                area,
            );
        }

        for (left, right) in line.selection(byte_index(shown, from), byte_index(shown, to)) {
            let underline = Area::new(
                area.x + left - scroll,
                area.y + area.height - 1.0,
                right - left,
                1.0,
            );

            renderer.rectangle(underline, self.color, 0.0);
        }
    }

    // where the caret is, for an input method's popup to sit by; wide enough to point at
    fn caret_area(&self, field: &Field, area: Area) -> Area {
        let text = Self::composed(field);
        let shown = self.shown(&text);
        let line = Line::new(&shown, self.size);

        let at = Self::caret_at(field)
            .or_else(|| Self::composing(field).map(|composing| composing.to))
            .unwrap_or(field.cursor);

        // a password's caret would tell its length to the input method, so it stays at the start
        let offset = match self.password {
            true => 0.0,
            false => {
                let caret = line.caret(byte_index(&shown, at));

                (caret - scrolled(field, &line, caret, area)).clamp(0.0, area.width)
            }
        };

        Area::new(area.x + offset, area.y, 1.0, area.height)
    }
}

// a String is indexed by bytes, and one letter can take several
fn byte_index(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(at, _)| at)
}

// how far the text is scrolled left so the caret stays in the input, from the scroll it had
fn scrolled(field: &Field, line: &Line, caret: f32, area: Area) -> f32 {
    let room = (area.width - CURSOR_WIDTH).max(0.0);

    // the most it can scroll without leaving a gap past the text's end
    let most = (line.width() - area.width).max(0.0);

    let mut scroll = field.scroll;

    if caret < scroll {
        scroll = caret;
    } else if caret > scroll + room {
        scroll = caret - room;
    }

    scroll.clamp(0.0, most)
}

impl Widget for TextInput {
    fn width(&self) -> Size {
        self.width
    }

    fn height(&self) -> Size {
        self.label("", self.color).height()
    }

    fn draw(&self, renderer: &mut Renderer, area: Area) {
        let mut field = fields::get(self.id);

        let text = Self::composed(&field);
        let shown = self.shown(&text);
        let line = Line::new(&shown, self.size);

        let caret = Self::caret_at(&field).map(|at| line.caret(byte_index(&shown, at)));

        // the widget is built again every redraw, so how far the text is scrolled is kept in the field
        let scroll = scrolled(&field, &line, caret.unwrap_or(0.0), area);

        if scroll != field.scroll {
            field.scroll = scroll;
            fields::set(self.id, field.clone());
        }

        // the placeholder is the text color at half strength
        let faded = Color::rgba(self.color.r, self.color.g, self.color.b, self.color.a / 2);

        let label = if text.is_empty() {
            self.label(self.placeholder.as_str(), faded)
        } else {
            self.label(shown.as_str(), self.color)
        };

        // text longer than the input is scrolled under its edge, which cuts it
        let mut inside = renderer.group();

        let focused = focus::has(self.id);

        if focused && let Some((from, to)) = field.selection() {
            self.tint(
                &mut inside,
                &line,
                byte_index(&shown, from),
                byte_index(&shown, to),
                scroll,
                area,
            );
        }

        let at = Area::new(area.x - scroll, area.y, area.width, area.height);

        label.draw(&mut inside, at);

        if focused {
            self.draw_preedit(&mut inside, &shown, &line, &field, scroll, area);

            if let Some(x) = caret {
                self.draw_cursor(&mut inside, x - scroll, area);
            }
        }

        renderer.clip(inside, area, 0.0);
    }

    fn collect_targets(&self, area: Area, targets: &mut Vec<Target>) {
        targets::collect_targets(self, area, targets);
    }
}
