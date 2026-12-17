//! The screenshot annotation editor (`capture.annotate`): after `capture screenshot`
//! saves a shot, it opens over the focused output with that file, and the pointer draws
//! rectangles, arrows, highlighter strokes, opaque redactions and text, or crops the picture.
//! Save writes `<stem>-annotated.png` beside it. Escape closes without writing and Ctrl+Z takes
//! back the last mark. Its preview is the runtime's image and its own vector marks; only Save
//! rasterizes, on a worker, never on a frame.
//!
//! It opens only for a path a `capture screenshot` asked for and niri then announced, so it never
//! races the file and never opens on a screenshot niri's own bind took. It is its own Overlay
//! window: no global grab and no second Wayland connection.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use kanade_runtime::Shape as _;
use kanade_runtime::service::Service;
use kanade_runtime::{
    Bitmap, Canvas, Cap, Center, Color, Cursor, Image, Key, Keyboard, Layer, LayerWindow, Line,
    MOST_PIXELS, Monitor, MutexExt, Padding, Parent, Path as Vector, Point, Rectangle, Row, Stack,
    Text, TextInput, Widget, Zone, decode_image,
};

use super::free;
use crate::atomic::{self, Mode};
use crate::config;
use crate::sources::live;
use crate::theme::{self, radius};

mod paint;
mod text;

// the toolbar's height, and the room between the image and the output's edges
const BAR: f32 = 64.0;
const MARGIN: f32 = 32.0;

// the largest screenshot file the editor opens, before it even decodes it
const MOST_FILE: u64 = 64 << 20;

// how many screenshot paths `capture screenshot` may ask for and not yet hear of
const WAITING: usize = 8;

// the toolbar's text field, kept by name across redraws
const TEXT: &str = "annotate-text";

// the colours a mark may take, from the theme: the signal hues, a scene violet, and the two ends
// that read on any picture
const PALETTE: [Color; 6] = [
    theme::SEMANTIC.critical,
    theme::SEMANTIC.capture,
    theme::SEMANTIC.privacy,
    theme::SCENE[2],
    theme::ISLAND_DARK.primary,
    theme::ISLAND_DARK.surface,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Rectangle,
    Arrow,
    Highlighter,
    Redaction,
    Crop,
    Text,
}

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Tool::Rectangle => "Rectangle",
            Tool::Arrow => "Arrow",
            Tool::Highlighter => "Highlighter",
            Tool::Redaction => "Redaction",
            Tool::Crop => "Crop",
            Tool::Text => "Text",
        }
    }
}

// one mark drawn by dragging, in the screenshot's own pixels
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub tool: Tool,
    pub start: (f32, f32),
    pub end: (f32, f32),
    pub colour: Color,
}

impl Shape {
    fn min_x(&self) -> f32 {
        self.start.0.min(self.end.0)
    }

    fn max_x(&self) -> f32 {
        self.start.0.max(self.end.0)
    }

    fn min_y(&self) -> f32 {
        self.start.1.min(self.end.1)
    }

    fn max_y(&self) -> f32 {
        self.start.1.max(self.end.1)
    }

    // a click or a nudge too small to be a mark, which a release then drops
    fn tiny(&self) -> bool {
        match self.tool {
            Tool::Redaction => self.min_x() == self.max_x() || self.min_y() == self.max_y(),
            Tool::Arrow => {
                let (dx, dy) = (self.end.0 - self.start.0, self.end.1 - self.start.1);

                dx * dx + dy * dy < 6.0 * 6.0
            }
            _ => self.max_x() - self.min_x() < 3.0 && self.max_y() - self.min_y() < 3.0,
        }
    }

    // Every touched pixel is replaced, including fractional edges and translucent swatches.
    fn redaction(&self, width: u32, height: u32) -> (u32, u32, u32, u32, Color) {
        let colour = Color::rgb(self.colour.red(), self.colour.green(), self.colour.blue());
        if self.tiny() {
            return (0, 0, 0, 0, colour);
        }
        (
            (self.min_x().floor() as u32).min(width),
            (self.min_y().floor() as u32).min(height),
            (self.max_x().ceil() as u32).min(width),
            (self.max_y().ceil() as u32).min(height),
            colour,
        )
    }

    fn shift(&mut self, dx: f32, dy: f32) {
        self.start = (self.start.0 + dx, self.start.1 + dy);
        self.end = (self.end.0 + dx, self.end.1 + dy);
    }
}

// text placed on the picture, its top left corner at `at`
#[derive(Debug, Clone, PartialEq)]
pub struct TextMark {
    pub at: (f32, f32),
    pub text: String,
    pub colour: Color,
    pub size: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    Shape(Shape),
    Text(TextMark),
}

impl Mark {
    fn shift(&mut self, dx: f32, dy: f32) {
        match self {
            Mark::Shape(shape) => shape.shift(dx, dy),
            Mark::Text(text) => text.at = (text.at.0 + dx, text.at.1 + dy),
        }
    }

    // whether any of it is still on a picture of this size after a crop
    fn within(&self, width: f32, height: f32) -> bool {
        match self {
            Mark::Shape(shape) => {
                shape.max_x() >= 0.0
                    && shape.max_y() >= 0.0
                    && shape.min_x() <= width
                    && shape.min_y() <= height
            }
            Mark::Text(text) => {
                text.at.0 >= 0.0 && text.at.1 >= 0.0 && text.at.0 <= width && text.at.1 <= height
            }
        }
    }
}

// the marks fixed so far and the one the pointer is still drawing
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawing {
    pub marks: Vec<Mark>,
    pub drag: Option<Shape>,
}

impl Drawing {
    fn begin(&mut self, tool: Tool, at: (f32, f32), colour: Color) {
        // a highlighter tints what it covers, so its own opacity is part of the mark
        let colour = match tool {
            Tool::Highlighter => theme::faded(colour, 0.45),
            _ => colour,
        };

        self.drag = Some(Shape {
            tool,
            start: at,
            end: at,
            colour,
        });
    }

    fn extend(&mut self, at: (f32, f32)) {
        if let Some(drag) = &mut self.drag {
            drag.end = at;
        }
    }

    // fixes the shape just released; a crop is handed back for the editor to apply
    fn finish(&mut self) -> Option<Shape> {
        let shape = self.drag.take().filter(|shape| !shape.tiny())?;

        if shape.tool != Tool::Crop {
            self.marks.push(Mark::Shape(shape));
        }

        Some(shape)
    }

    fn undo(&mut self) {
        if self.drag.take().is_none() {
            self.marks.pop();
        }
    }
}

// the picture being annotated: its pixels and the bitmap the preview draws, shared not copied
#[derive(Clone)]
pub struct Base {
    width: u32,
    height: u32,
    pixels: Arc<Vec<u8>>,
    picture: Arc<Bitmap>,
}

impl Base {
    fn new(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        let pixels = Arc::new(pixels);
        let picture = Arc::new(Bitmap::shared(width, height, Arc::clone(&pixels)));

        Self {
            width,
            height,
            pixels,
            picture,
        }
    }

    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    // the part `left, top` to `right, bottom` keeps, in the picture's own pixels
    fn cropped(&self, left: u32, top: u32, right: u32, bottom: u32) -> Base {
        let width = right.saturating_sub(left);
        let height = bottom.saturating_sub(top);
        let mut pixels = Vec::with_capacity((width as usize * height as usize) * 4);

        for y in top..bottom {
            let start = ((y as usize * self.width as usize) + left as usize) * 4;
            let end = start + width as usize * 4;
            pixels.extend_from_slice(&self.pixels[start..end]);
        }

        Base::new(width, height, pixels)
    }
}

// where the image stands in the editor's window: scaled to fit, letterboxed in its own room
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub image: (f32, f32),
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

impl Frame {
    // the room the image may fill: the output, inset on every side and above the toolbar
    fn room(width: f32, height: f32) -> (f32, f32, f32, f32) {
        (
            MARGIN,
            MARGIN,
            (width - 2.0 * MARGIN).max(1.0),
            (height - BAR - 2.0 * MARGIN).max(1.0),
        )
    }

    fn fit(image: (u32, u32), width: f32, height: f32) -> Frame {
        let (left, top, room_width, room_height) = Self::room(width, height);
        let (image_width, image_height) = (image.0.max(1) as f32, image.1.max(1) as f32);
        let scale = (room_width / image_width).min(room_height / image_height);
        let (width, height) = (image_width * scale, image_height * scale);

        Frame {
            image: (image_width, image_height),
            x: left + (room_width - width) / 2.0,
            y: top + (room_height - height) / 2.0,
            width,
            height,
            scale,
        }
    }

    // the image pixel under a point of the window, held inside the image
    fn to_image(self, point: Point) -> (f32, f32) {
        (
            ((point.x - self.x) / self.scale).clamp(0.0, self.image.0),
            ((point.y - self.y) / self.scale).clamp(0.0, self.image.1),
        )
    }

    // where an image pixel is drawn in the window
    fn to_window(self, (x, y): (f32, f32)) -> (f32, f32) {
        (self.x + x * self.scale, self.y + y * self.scale)
    }
}

// a screenshot being annotated: its file, its picture, and the output it opened on
#[derive(Clone)]
struct Shot {
    path: PathBuf,
    base: Base,
    monitor: String,
}

// Share the original bitmap across crops. Rebuild earlier views only on undo.
struct CropUndo {
    original: Base,
    bounds: (u32, u32, u32, u32),
    before: Vec<Mark>,
    retained: usize,
}

pub struct Editor {
    shot: Option<Shot>,
    tool: Tool,
    drawing: Drawing,
    colour: Color,

    // where a text mark will be placed, while the text tool is chosen
    text_at: Option<(f32, f32)>,

    crop_undo: Vec<CropUndo>,

    saving: bool,

    // why the last save was refused, in the editor's own words; never a path
    why: Option<String>,

    // so a save that finishes after the editor closed, or another shot opened, changes nothing
    serial: u64,
}

impl Service for Editor {
    fn new() -> Self {
        Self {
            shot: None,
            tool: Tool::Rectangle,
            drawing: Drawing::default(),
            colour: PALETTE[0],
            text_at: None,
            crop_undo: Vec::new(),
            saving: false,
            why: None,
            serial: 0,
        }
    }

    fn listen() {}
}

impl Editor {
    fn close(&mut self) {
        self.shot = None;
        self.drawing = Drawing::default();
        self.colour = PALETTE[0];
        self.text_at = None;
        self.crop_undo.clear();
        self.saving = false;
        self.why = None;
        self.serial = self.serial.wrapping_add(1);
    }

    fn undo(&mut self) {
        self.why = None;
        if self.drawing.drag.is_some()
            || self
                .crop_undo
                .last()
                .is_none_or(|crop| self.drawing.marks.len() > crop.retained)
        {
            self.drawing.undo();
            return;
        }
        if let (Some(shot), Some(crop)) = (&mut self.shot, self.crop_undo.pop()) {
            shot.base = match self.crop_undo.last() {
                Some(previous) => {
                    let (left, top, right, bottom) = previous.bounds;
                    crop.original.cropped(left, top, right, bottom)
                }
                None => crop.original,
            };
            self.drawing.marks = crop.before;
            self.text_at = None;
        }
    }

    // the picture the editor shows, for the output it opened on
    fn showing_on(&self, monitor: &str) -> Option<&Shot> {
        self.shot.as_ref().filter(|shot| shot.monitor == monitor)
    }

    fn status(&self) -> String {
        match &self.why {
            Some(why) => format!("{} \u{b7} {why}", self.tool.name()),
            None if self.saving => format!("{} \u{b7} saving", self.tool.name()),
            None => format!("{} \u{b7} unsaved", self.tool.name()),
        }
    }
}

/*
 * the paths a `capture screenshot` asked niri for: niri saves after it answers, so the editor opens
 * on its own announcement, when the file is there. A stale one goes after `WAITING`, as a picker
 * the user left never announces
 */
static ASKED: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

// `capture screenshot` took this path, for the editor to open on niri's word of it
pub fn asked(path: &str) {
    if !config::get().capture_annotate {
        return;
    }

    let mut asked = ASKED.locked();

    if asked.len() == WAITING {
        asked.pop_front();
    }

    asked.push_back(path.to_owned());
}

/*
 * niri saved a screenshot, the path or none when it only copied, on the niri thread. One a
 * `capture screenshot` asked for, with the editor still on, opens in it and its saved notice waits
 * until the editor closes; any other, or one asked for before the editor was turned off, is not the
 * editor's, and is shown at once
 */
pub fn heard(path: Option<String>) {
    let Some(path) = path else {
        live::screenshot_captured(None);

        return;
    };

    let asked = {
        let mut asked = ASKED.locked();

        asked
            .iter()
            .position(|waiting| *waiting == path)
            .and_then(|place| asked.remove(place))
    };

    if asked.is_some() && config::get().capture_annotate {
        open(path);
    } else {
        live::screenshot_captured(Some(path));
    }
}

/*
 * opens the editor on `path`, on a thread of its own: its pixels are read to learn its size, which
 * waits on the disk, and niri's thread must not
 */
fn open(path: String) {
    let spawned = thread::Builder::new()
        .name(String::from("annotate-open"))
        .spawn({
            let path = path.clone();

            move || opened(path)
        });

    if let Err(error) = spawned {
        eprintln!("capture: annotate: {error}");

        // it never opened, so its notice shows at once, as any other screenshot's does
        live::screenshot_captured(Some(path));
    }
}

// the worker `open` starts: the file's picture, then the editor on it
fn opened(path: String) {
    if crate::lock::holds() {
        return;
    }

    let base = match read(Path::new(&path)) {
        Ok(base) => base,
        Err(why) => {
            live::annotation_failed(&why);
            live::screenshot_captured(Some(path));

            return;
        }
    };
    let Some(monitor) = focused_monitor() else {
        live::screenshot_captured(Some(path));

        return;
    };

    commit_open(PathBuf::from(path), base, monitor);
}

fn commit_open(path: PathBuf, base: Base, monitor: String) {
    let replaced = {
        let mut editor = Editor::write();

        if crate::lock::holds() {
            if editor.shot.is_some() {
                editor.close();
            } else {
                editor.quiet();
            }

            return;
        }

        editor.serial = editor.serial.wrapping_add(1);

        // a shot still standing here is replaced, not closed: its own notice posts below
        let previous = editor.shot.replace(Shot {
            path,
            base,
            monitor,
        });

        editor.tool = Tool::Rectangle;
        editor.drawing = Drawing::default();
        editor.colour = PALETTE[0];
        editor.text_at = None;
        editor.crop_undo.clear();
        editor.saving = false;
        editor.why = None;

        previous
    };

    // the shot it stands in for never closed, so it keeps its own saved notice
    if let Some(replaced) = replaced.and_then(|shot| shot.path.to_str().map(str::to_owned)) {
        live::screenshot_captured(Some(replaced));
    }
}

// the focused output's name, else the first monitor compositor lists; none with no monitor to show on
fn focused_monitor() -> Option<String> {
    let monitors = kanade_runtime::Monitors::read();
    crate::sources::compositor::focused_output()
        .filter(|name| monitors.has(name))
        .or_else(|| monitors.all().first().map(|monitor| monitor.name.clone()))
}

// the screenshot's pixels, refusing a file too large to read or an image too large to draw
fn read(path: &Path) -> Result<Base, String> {
    let meta = std::fs::metadata(path)
        .map_err(|_| String::from("the screenshot cannot be read, so nothing opens"))?;

    if !meta.is_file() {
        return Err(String::from(
            "the screenshot is not a file Kanade can annotate",
        ));
    }

    if meta.len() > MOST_FILE {
        return Err(String::from(
            "the screenshot is larger than the 64 MiB the editor opens",
        ));
    }

    decode_image(path, 64.0)
        .map(|(width, height, pixels)| Base::new(width, height, pixels))
        .ok_or_else(|| {
            format!(
                "the screenshot is not an image the editor draws, or is larger than the {} megapixels it draws",
                MOST_PIXELS / 1_000_000
            )
        })
}

// `<stem>-annotated.png` beside the original, and never over a file already there
fn save_path(original: &Path, taken: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let dir = original.parent()?;
    let stem = original.file_stem()?.to_str()?;

    Some(free(dir, &format!("{stem}-annotated"), "png", taken))
}

// the letters of a text mark at a size that reads on this picture
fn text_size(width: u32, height: u32) -> f32 {
    (width.max(height) as f32 / 40.0).clamp(16.0, 72.0)
}

/*
 * the picture with `marks` drawn on it, as a png, written beside it; the new file's path. Runs on
 * the save worker, never on a frame, and keeps no path or pixel in an error
 */
fn compose(path: &Path, base: &Base, marks: &[Mark]) -> Result<PathBuf, String> {
    let (width, height) = base.size();
    let mut pixels = base.pixels.as_ref().clone();

    paint::paint(&mut pixels, width, height, marks);

    let bytes = paint::encode(width, height, &pixels)?;
    let target = save_path(path, |taken| taken.exists())
        .ok_or_else(|| String::from("the screenshot's name is not one Kanade can write beside"))?;

    atomic::write(&target, &bytes, Mode::Shared)
        .map_err(|_| String::from("the annotated copy could not be written"))?;

    Ok(target)
}

fn saving() {
    let (serial, shot, marks) = {
        let mut editor = Editor::write();
        let Some(shot) = editor.shot.clone() else {
            editor.quiet();

            return;
        };

        if editor.saving {
            editor.quiet();

            return;
        }

        editor.saving = true;
        editor.why = None;

        (editor.serial, shot, editor.drawing.marks.clone())
    };

    let spawned = thread::Builder::new()
        .name(String::from("annotate-save"))
        .spawn(move || match compose(&shot.path, &shot.base, &marks) {
            Ok(target) => {
                // the saved notice names the copy, as niri's own does for a screenshot
                if let Some(path) = target.to_str() {
                    live::screenshot_captured(Some(path.to_owned()));
                }

                let mut editor = Editor::write();

                if editor.serial == serial {
                    editor.close();
                } else {
                    editor.quiet();
                }
            }
            Err(why) => {
                let mut editor = Editor::write();

                if editor.serial == serial {
                    editor.saving = false;
                    editor.why = Some(why);
                } else {
                    editor.quiet();
                }
            }
        });

    if let Err(error) = spawned {
        // no worker, so nothing was written: the editor keeps its shot and its keyboard, and says
        // why, rather than waiting on a save that will never come
        let mut editor = Editor::write();

        if editor.serial == serial {
            editor.saving = false;
            editor.why = Some(format!("saving could not start: {error}"));
        } else {
            editor.quiet();
        }
    }
}

fn choose(tool: Tool) {
    let mut editor = Editor::write();

    if editor.shot.is_none() || editor.saving {
        editor.quiet();

        return;
    }

    editor.tool = tool;

    if tool == Tool::Text {
        TextInput::focus(TEXT);
    } else {
        TextInput::blur_if_focused(TEXT);
        editor.text_at = None;
    }
}

fn choose_colour(colour: Color) {
    let mut editor = Editor::write();

    if editor.shot.is_none() || editor.saving {
        editor.quiet();

        return;
    }

    editor.colour = colour;
}

// places the text typed in the toolbar at the point last pressed, then empties the field
fn commit_text(text: String) {
    let mut editor = Editor::write();

    let Some((width, height)) = editor.shot.as_ref().map(|shot| shot.base.size()) else {
        editor.quiet();

        return;
    };

    if editor.saving {
        editor.quiet();

        return;
    }

    let text = text.trim();

    if text.is_empty() {
        editor.quiet();

        return;
    }

    let at = editor.text_at.unwrap_or((MARGIN, MARGIN));

    let colour = editor.colour;

    editor.drawing.marks.push(Mark::Text(TextMark {
        at,
        text: text.to_owned(),
        colour,
        size: text_size(width, height),
    }));

    editor.text_at = None;
    TextInput::set_text(TEXT, "");
}

fn undo() {
    let mut editor = Editor::write();

    if editor.shot.is_none() || editor.saving {
        editor.quiet();

        return;
    }

    editor.undo();
}

// Escape: closes without writing, and the screenshot's saved notice shows then, not before
fn dismiss() {
    TextInput::blur_if_focused(TEXT);

    let path = {
        let mut editor = Editor::write();

        let Some(path) = editor.shot.as_ref().map(|shot| shot.path.clone()) else {
            editor.quiet();

            return;
        };

        // a save already under way finishes and names its copy; Escape does not race it
        if editor.saving {
            editor.quiet();

            return;
        }

        editor.close();

        path
    };

    // the original is untouched and still on disk, unless it was deleted while the editor stood:
    // its notice would name a file that is not there
    if path.exists()
        && let Some(path) = path.to_str()
    {
        live::screenshot_captured(Some(path.to_owned()));
    }
}

// a key while the editor shows: Escape closes without writing, Ctrl+Z takes the last mark back
fn press(key: Key) {
    match key {
        Key::Escape => {
            // Escape leaves the text tool first, so typing can end without closing the editor
            let typing = Editor::read().tool == Tool::Text;

            if typing {
                choose(Tool::Rectangle);
            } else {
                dismiss();
            }
        }
        Key::Shortcut('z') => undo(),
        _ => {}
    }
}

// the pointer pressed or moved while drawing
fn drag(monitor: &str, size: (f32, f32), point: Point) {
    let mut editor = Editor::write();

    let Some(frame) = editor
        .showing_on(monitor)
        .map(|shot| Frame::fit(shot.base.size(), size.0, size.1))
    else {
        editor.quiet();

        return;
    };

    if editor.saving {
        editor.quiet();

        return;
    }

    let at = frame.to_image(point);

    if editor.tool == Tool::Text {
        if editor.drawing.drag.is_none() {
            editor.text_at = Some(at);
            TextInput::focus(TEXT);
        }

        return;
    }

    let (tool, colour) = (editor.tool, editor.colour);

    if editor.drawing.drag.is_some() {
        editor.drawing.extend(at);
    } else {
        editor.drawing.begin(tool, at, colour);
    }
}

// the pointer released: the shape drawn is fixed, or a crop is cut out
fn finished(monitor: &str) {
    let mut editor = Editor::write();

    if editor.showing_on(monitor).is_none() || editor.saving {
        editor.quiet();

        return;
    }

    if editor.tool == Tool::Text {
        editor.quiet();

        return;
    }

    let Some(shape) = editor.drawing.finish() else {
        editor.quiet();

        return;
    };

    if shape.tool == Tool::Crop {
        crop(&mut editor, shape);
    }
}

// cuts the picture to `shape`'s box and moves every mark with it
fn crop(editor: &mut Editor, shape: Shape) {
    let Some((width, height)) = editor.shot.as_ref().map(|shot| shot.base.size()) else {
        return;
    };

    let left = shape.min_x().floor().clamp(0.0, width as f32) as u32;
    let top = shape.min_y().floor().clamp(0.0, height as f32) as u32;
    let right = shape.max_x().ceil().clamp(0.0, width as f32) as u32;
    let bottom = shape.max_y().ceil().clamp(0.0, height as f32) as u32;

    if right.saturating_sub(left) < 4 || bottom.saturating_sub(top) < 4 {
        editor.why = Some(String::from("that crop keeps no picture"));

        return;
    }

    let before = editor.drawing.marks.clone();
    let Some(shot) = &mut editor.shot else { return };
    let (original, x, y) = match editor.crop_undo.last() {
        Some(previous) => (
            previous.original.clone(),
            previous.bounds.0,
            previous.bounds.1,
        ),
        None => (shot.base.clone(), 0, 0),
    };
    shot.base = shot.base.cropped(left, top, right, bottom);
    let (width, height) = shot.base.size();
    let (dx, dy) = (-(left as f32), -(top as f32));

    for mark in &mut editor.drawing.marks {
        mark.shift(dx, dy);
    }

    editor
        .drawing
        .marks
        .retain(|mark| mark.within(width as f32, height as f32));

    editor.text_at = editor
        .text_at
        .map(|(x, y)| (x + dx, y + dy))
        .filter(|(x, y)| *x >= 0.0 && *y >= 0.0 && *x <= width as f32 && *y <= height as f32);
    editor.crop_undo.push(CropUndo {
        original,
        bounds: (x + left, y + top, x + right, y + bottom),
        before,
        retained: editor.drawing.marks.len(),
    });
    editor.why = None;
}

// a filled or outlined box in window coordinates
fn boxed(
    (left, top): (f32, f32),
    (right, bottom): (f32, f32),
    colour: Color,
    stroke: Option<f32>,
) -> Box<dyn kanade_runtime::Shape> {
    let path = Vector::new()
        .move_to(left, top)
        .line_to(right, top)
        .line_to(right, bottom)
        .line_to(left, bottom)
        .close();

    match stroke {
        Some(thickness) => Box::new(path.stroke(thickness, colour)),
        None => Box::new(path.fill(colour)),
    }
}

// the marks as vectors over the image, the fixed ones, the one still drawn, and the crop's frame
fn drawn(
    editor: &Editor,
    frame: &Frame,
    colour: Color,
    window: (f32, f32),
) -> Vec<Box<dyn kanade_runtime::Shape>> {
    let thickness =
        (paint::stroke(frame.image.0 as u32, frame.image.1 as u32) * frame.scale).max(1.0);

    let mut shapes: Vec<Box<dyn kanade_runtime::Shape>> = Vec::new();

    let paint_mark = |mark: &Mark, shapes: &mut Vec<Box<dyn kanade_runtime::Shape>>| match mark {
        Mark::Text(text) => {
            if let Some(layout) = text::layout(&text.text, text.size) {
                let (x, y) = frame.to_window(text.at);
                let scale = frame.scale;
                let mut path = Vector::new();

                for segment in &layout.segments {
                    path = match *segment {
                        text::Seg::Move(a, b) => path.move_to(x + a * scale, y + b * scale),
                        text::Seg::Line(a, b) => path.line_to(x + a * scale, y + b * scale),
                        text::Seg::Quad(a, b, c, d) => {
                            path.quad_to(x + a * scale, y + b * scale, x + c * scale, y + d * scale)
                        }
                        text::Seg::Cubic(a, b, c, d, e, f) => path.cubic_to(
                            x + a * scale,
                            y + b * scale,
                            x + c * scale,
                            y + d * scale,
                            x + e * scale,
                            y + f * scale,
                        ),
                        text::Seg::Close => path.close(),
                    };
                }

                shapes.push(Box::new(path.fill(text.colour)));
            }
        }
        Mark::Shape(shape) => {
            let start = frame.to_window(shape.start);
            let end = frame.to_window(shape.end);

            match shape.tool {
                Tool::Rectangle => {
                    let left = frame.x + shape.min_x() * frame.scale;
                    let top = frame.y + shape.min_y() * frame.scale;
                    let right = frame.x + shape.max_x() * frame.scale;
                    let bottom = frame.y + shape.max_y() * frame.scale;

                    shapes.push(Box::new(
                        Vector::new()
                            .move_to(left, top)
                            .line_to(right, top)
                            .line_to(right, bottom)
                            .line_to(left, bottom)
                            .close()
                            .stroke(thickness, shape.colour),
                    ));
                }
                Tool::Arrow => {
                    shapes.push(Box::new(
                        Line::new()
                            .from(start.0, start.1)
                            .to(end.0, end.1)
                            .stroke(thickness, shape.colour)
                            .cap(Cap::Round),
                    ));

                    if let Some([tip, left, right]) =
                        paint::arrow_head(shape.start, shape.end, thickness / frame.scale)
                    {
                        let tip = frame.to_window(tip);
                        let left = frame.to_window(left);
                        let right = frame.to_window(right);

                        shapes.push(Box::new(
                            Vector::new()
                                .move_to(tip.0, tip.1)
                                .line_to(left.0, left.1)
                                .line_to(right.0, right.1)
                                .close()
                                .fill(shape.colour),
                        ));
                    }
                }
                Tool::Highlighter => {
                    shapes.push(Box::new(
                        Line::new()
                            .from(start.0, start.1)
                            .to(end.0, end.1)
                            .stroke(thickness * 3.5, shape.colour)
                            .cap(Cap::Round),
                    ));
                }
                Tool::Redaction => {
                    let (left, top, right, bottom, colour) =
                        shape.redaction(frame.image.0 as u32, frame.image.1 as u32);
                    if left < right && top < bottom {
                        shapes.push(boxed(
                            frame.to_window((left as f32, top as f32)),
                            frame.to_window((right as f32, bottom as f32)),
                            colour,
                            None,
                        ));
                    }
                }
                Tool::Crop | Tool::Text => {}
            }
        }
    };

    // the drag is drawn as the mark it would become
    let drag = editor.drawing.drag.map(Mark::Shape);

    for mark in editor.drawing.marks.iter().chain(drag.as_ref()) {
        paint_mark(mark, &mut shapes);
    }

    // the text tool's caret, where the next text lands
    if editor.tool == Tool::Text
        && let Some((x, y)) = editor.text_at
    {
        let (x, y) = frame.to_window((x, y));
        let height = text_size(frame.image.0 as u32, frame.image.1 as u32) * frame.scale;

        shapes.push(Box::new(
            Line::new()
                .from(x, y)
                .to(x, y + height)
                .stroke(2.0, colour)
                .cap(Cap::Round),
        ));
    }

    // while cropping, everything the cut would drop is dimmed and the kept part outlined
    if let Some(drag) = editor.drawing.drag.filter(|drag| drag.tool == Tool::Crop) {
        let (left, top) = frame.to_window((drag.min_x(), drag.min_y()));
        let (right, bottom) = frame.to_window((drag.max_x(), drag.max_y()));
        let (width, height) = window;

        for (a, b) in [
            ((0.0, 0.0), (width, top)),
            ((0.0, bottom), (width, height)),
            ((0.0, top), (left, bottom)),
            ((right, top), (width, bottom)),
        ] {
            if b.0 > a.0 && b.1 > a.1 {
                shapes.push(boxed(a, b, theme::REGION_SCRIM, None));
            }
        }

        shapes.push(boxed(
            (left, top),
            (right, bottom),
            theme::REGION_BORDER,
            Some(1.5),
        ));
    }

    shapes
}

fn button(label: &str, width: f32, active: bool, press: impl Fn() + 'static) -> Box<dyn Widget> {
    let roles = theme::island();

    let (fill, ink) = if active {
        (roles.primary, roles.on_primary)
    } else {
        (theme::REGION_BADGE_BG, theme::REGION_BADGE_TEXT)
    };

    Box::new(
        Rectangle::new()
            .width(width)
            .height(40.0)
            .radius(radius::ROW)
            .fill(fill)
            .border(1.0, theme::REGION_BADGE_BORDER)
            .cursor(Cursor::Pointer)
            .align_child(Center, Center)
            .on_click(move |_| press())
            .child(
                Text::new(label)
                    .size(theme::text::LABEL_SMALL)
                    .color(ink)
                    .weight(theme::text::MEDIUM),
            ),
    )
}

fn swatch(colour: Color, chosen: bool) -> Box<dyn Widget> {
    Box::new(
        Rectangle::new()
            .width(24.0)
            .height(24.0)
            .radius(radius::ROW)
            .fill(colour)
            .border(
                if chosen { 2.0 } else { 1.0 },
                if chosen {
                    theme::REGION_BADGE_TEXT
                } else {
                    theme::REGION_BADGE_BORDER
                },
            )
            .cursor(Cursor::Pointer)
            .on_click(move |_| choose_colour(colour)),
    )
}

// the field a text mark is typed in
fn text_field() -> Box<dyn Widget> {
    Box::new(
        Rectangle::new()
            .width(200.0)
            .height(40.0)
            .radius(radius::ROW)
            .fill(theme::REGION_BADGE_BG)
            .border(1.0, theme::REGION_BADGE_BORDER)
            .padding(Padding {
                top: 10.0,
                bottom: 10.0,
                left: 12.0,
                right: 12.0,
            })
            .child(
                TextInput::new(TEXT)
                    .size(theme::text::LABEL)
                    .color(theme::REGION_BADGE_TEXT)
                    .placeholder("Text, then Enter")
                    .on_submit(commit_text),
            ),
    )
}

// the hidden window of an output the editor does not stand on, taking nothing
fn nothing() -> LayerWindow {
    LayerWindow::new()
        .width(kanade_runtime::Full)
        .height(kanade_runtime::Full)
        .layer(Layer::Overlay)
        .space(Zone::Ignore)
        .namespace("kanade-annotate")
        .visible(false)
        .click_through()
        .child(Rectangle::new().width(Parent).height(Parent))
}

/*
 * the editor on this output: the screenshot scaled to fit over a dim backdrop, the marks over it,
 * and a toolbar of the tools, their colours, Undo and Save with a status line. Only the output it
 * opened on gets it, and only that one takes the keyboard
 */
pub fn window(monitor: &Monitor) -> LayerWindow {
    let editor = Editor::read();

    // a text field left focused by a closed editor must not keep the keyboard
    if editor.shot.is_none() {
        TextInput::blur_if_focused(TEXT);
    }

    let Some(shot) = editor.showing_on(&monitor.name) else {
        return nothing();
    };

    let (width, height) = (monitor.width.max(1) as f32, monitor.height.max(1) as f32);
    let frame = Frame::fit(shot.base.size(), width, height);
    let picture = Arc::clone(&shot.base.picture);
    let colour = theme::island().primary;
    let status = editor.status();
    let (tool, chosen) = (editor.tool, editor.colour);
    let marks = drawn(&editor, &frame, colour, (width, height));

    let mut tools: Vec<Box<dyn Widget>> = vec![
        button("Rect", 60.0, tool == Tool::Rectangle, || {
            choose(Tool::Rectangle)
        }),
        button("Arrow", 60.0, tool == Tool::Arrow, || choose(Tool::Arrow)),
        button("Mark", 60.0, tool == Tool::Highlighter, || {
            choose(Tool::Highlighter)
        }),
        button("Redact", 64.0, tool == Tool::Redaction, || {
            choose(Tool::Redaction)
        }),
        button("Crop", 60.0, tool == Tool::Crop, || choose(Tool::Crop)),
        button("Text", 60.0, tool == Tool::Text, || choose(Tool::Text)),
    ];

    if tool == Tool::Text {
        tools.push(text_field());
    }

    tools.push(Box::new(
        Text::new(status)
            .size(theme::text::LABEL_SMALL)
            .color(theme::REGION_BADGE_TEXT),
    ));

    tools.push(Box::new(
        Row::new(
            PALETTE
                .iter()
                .map(|colour| swatch(*colour, *colour == chosen))
                .collect(),
        )
        .height(40.0)
        .align(Center),
    ));

    tools.push(button("Undo", 60.0, false, undo));
    tools.push(button("Save", 60.0, false, saving));

    let layers: Vec<Box<dyn Widget>> = vec![
        Box::new(
            Rectangle::new()
                .width(Parent)
                .height(Parent)
                .fill(theme::REGION_SCRIM),
        ),
        Box::new(
            Rectangle::new()
                .width(frame.width)
                .height(frame.height)
                .translate(frame.x, frame.y)
                .fill(Image::contain_bitmap(picture)),
        ),
        Box::new(Canvas::new().width(Parent).height(Parent).shapes(marks)),
        Box::new(
            Rectangle::new()
                .width(Parent)
                .height((height - BAR).max(1.0))
                .cursor(Cursor::Crosshair)
                .on_drag({
                    let name = monitor.name.clone();
                    let size = (width, height);

                    move |point| drag(&name, size, point)
                })
                .on_drag_end({
                    let name = monitor.name.clone();

                    move |_| finished(&name)
                }),
        ),
        Box::new(
            Rectangle::new()
                .width(Parent)
                .height(BAR)
                .translate(0.0, (height - BAR).max(0.0))
                .fill(theme::REGION_BADGE_BG)
                .padding(Padding {
                    top: 12.0,
                    bottom: 12.0,
                    left: 24.0,
                    right: 24.0,
                })
                .child(
                    Row::new(tools)
                        .width(Parent)
                        .height(40.0)
                        .justify(kanade_runtime::SpaceBetween)
                        .align(Center),
                ),
        ),
    ];

    drop(editor);

    LayerWindow::new()
        .width(kanade_runtime::Full)
        .height(kanade_runtime::Full)
        .layer(Layer::Overlay)
        .keyboard(Keyboard::Exclusive)
        .space(Zone::Ignore)
        .namespace("kanade-annotate")
        .on_key(press)
        .child(
            Rectangle::new()
                .width(Parent)
                .height(Parent)
                .child(Stack::new(layers).width(Parent).height(Parent)),
        )
}

// the editor closes if the session locks, so its exclusive keyboard never stands over the lock
pub fn spawn() {
    kanade_runtime::service::watch::<crate::lock::Said>(|| {
        if crate::lock::holds() {
            let mut editor = Editor::write();

            if editor.shot.is_some() {
                editor.close();
            } else {
                editor.quiet();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(tool: Tool, start: (f32, f32), end: (f32, f32)) -> Shape {
        Shape {
            tool,
            start,
            end,
            colour: Color::WHITE,
        }
    }

    #[test]
    fn a_mark_is_added_on_release_and_undone() {
        let mut drawing = Drawing::default();

        drawing.begin(Tool::Rectangle, (10.0, 10.0), Color::WHITE);
        drawing.extend((40.0, 30.0));
        drawing.finish();
        drawing.begin(Tool::Arrow, (5.0, 5.0), Color::WHITE);
        drawing.extend((60.0, 50.0));
        drawing.finish();

        assert_eq!(drawing.marks.len(), 2);
        assert_eq!(
            drawing.marks[0],
            Mark::Shape(shape(Tool::Rectangle, (10.0, 10.0), (40.0, 30.0)))
        );
        assert_eq!(
            drawing.marks[1],
            Mark::Shape(shape(Tool::Arrow, (5.0, 5.0), (60.0, 50.0)))
        );

        drawing.undo();
        assert_eq!(drawing.marks.len(), 1);
        drawing.undo();
        assert!(drawing.marks.is_empty());
        drawing.undo();
        assert!(drawing.marks.is_empty());
    }

    #[test]
    fn a_mark_too_small_to_see_is_dropped() {
        let mut drawing = Drawing::default();

        drawing.begin(Tool::Rectangle, (10.0, 10.0), Color::WHITE);
        drawing.extend((11.0, 11.0));
        drawing.finish();

        drawing.begin(Tool::Arrow, (10.0, 10.0), Color::WHITE);
        drawing.extend((12.0, 12.0));
        drawing.finish();

        assert!(drawing.marks.is_empty());
    }

    fn test_editor() -> Editor {
        let mut editor = Editor::new();
        let pixels = (0..144).flat_map(|n| [n, 12, 34, 255]).collect();
        editor.shot = Some(Shot {
            base: Base::new(12, 12, pixels),
            path: PathBuf::from("shot.png"),
            monitor: String::from("test"),
        });
        editor
    }

    #[test]
    fn undo_walks_back_drawings_and_nested_crops_in_order() {
        let mut editor = test_editor();
        let original = Mark::Shape(shape(Tool::Redaction, (0.0, 0.0), (1.0, 1.0)));
        editor.drawing.marks.push(original.clone());
        crop(&mut editor, shape(Tool::Crop, (10.0, 11.0), (2.0, 3.0)));
        assert!(editor.drawing.marks.is_empty());
        let first = editor.shot.as_ref().unwrap().base.clone();
        assert_eq!(first.size(), (8, 8));
        editor.drawing.begin(Tool::Arrow, (0.0, 0.0), Color::WHITE);
        editor.drawing.extend((7.0, 7.0));
        editor.drawing.finish();
        let drawing = editor.drawing.clone();
        crop(&mut editor, shape(Tool::Crop, (1.0, 2.0), (6.0, 7.0)));
        assert_eq!(editor.shot.as_ref().unwrap().base.pixels[0], 63);
        editor
            .drawing
            .begin(Tool::Rectangle, (0.0, 0.0), Color::WHITE);
        editor.undo();
        assert_eq!(editor.shot.as_ref().unwrap().base.size(), (5, 5));
        editor.undo();
        assert_eq!(editor.shot.as_ref().unwrap().base.pixels, first.pixels);
        assert_eq!(editor.drawing, drawing);
        editor.undo();
        assert!(editor.drawing.marks.is_empty());
        assert_eq!(editor.shot.as_ref().unwrap().base.size(), (8, 8));
        editor.undo();
        assert_eq!(editor.shot.as_ref().unwrap().base.size(), (12, 12));
        assert_eq!(editor.drawing.marks, [original]);
    }

    #[test]
    fn failed_crop_and_empty_redaction_preserve_undo() {
        let mut editor = test_editor();
        crop(&mut editor, shape(Tool::Crop, (1.0, 1.0), (9.0, 9.0)));
        crop(&mut editor, shape(Tool::Crop, (1.0, 1.0), (2.0, 8.0)));
        assert!(editor.why.is_some());
        editor
            .drawing
            .begin(Tool::Redaction, (1.5, 0.0), Color::WHITE);
        editor.drawing.extend((1.5, 8.0));
        assert!(editor.drawing.finish().is_none());
        editor.undo();
        assert_eq!(editor.shot.as_ref().unwrap().base.size(), (12, 12));
        assert!(editor.why.is_none());
    }

    #[test]
    fn saved_crop_replaces_every_touched_pixel_even_with_a_translucent_swatch() {
        let mut editor = test_editor();
        editor
            .drawing
            .begin(Tool::Redaction, (6.1, 7.9), Color::rgba(7, 8, 9, 20));
        editor.drawing.extend((1.9, 4.8));
        editor.drawing.finish();
        crop(&mut editor, shape(Tool::Crop, (3.0, 3.0), (10.0, 10.0)));
        let base = &editor.shot.as_ref().unwrap().base;
        let dir = std::env::temp_dir().join(format!("kanade-redact-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let original = dir.join("shot.png");
        std::fs::write(&original, b"original").unwrap();
        let saved = compose(&original, base, &editor.drawing.marks).unwrap();
        let copy = read(&saved).unwrap();
        assert_eq!(std::fs::read(original).unwrap(), b"original");
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(copy.size(), (7, 7));
        for (index, pixel) in copy.pixels.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (index % 7, index / 7);
            if x < 4 && (1..5).contains(&y) {
                assert_eq!(pixel, &[7, 8, 9, 255]);
            } else {
                assert_eq!(pixel, &base.pixels[index * 4..index * 4 + 4]);
            }
        }
    }

    #[test]
    fn a_crop_is_handed_back_not_kept_as_a_mark() {
        let mut drawing = Drawing::default();

        drawing.begin(Tool::Crop, (2.0, 2.0), Color::WHITE);
        drawing.extend((30.0, 20.0));

        let cropped = drawing.finish().expect("a crop is a shape");

        assert_eq!(cropped.tool, Tool::Crop);
        assert!(drawing.marks.is_empty());
    }

    #[test]
    fn undo_takes_back_the_mark_still_being_drawn_before_a_fixed_one() {
        let mut drawing = Drawing::default();

        drawing.begin(Tool::Rectangle, (0.0, 0.0), Color::WHITE);
        drawing.extend((30.0, 30.0));
        drawing.finish();
        drawing.begin(Tool::Arrow, (0.0, 0.0), Color::WHITE);
        drawing.extend((40.0, 40.0));

        drawing.undo();

        assert!(drawing.drag.is_none());
        assert_eq!(drawing.marks.len(), 1);
    }

    #[test]
    fn the_save_path_is_beside_the_original_and_never_over_it() {
        let original =
            Path::new("/home/me/Pictures/Screenshots/Screenshot from 2026-02-01 10-00-00.png");

        assert_eq!(
            save_path(original, |_| false),
            Some(PathBuf::from(
                "/home/me/Pictures/Screenshots/Screenshot from 2026-02-01 10-00-00-annotated.png"
            ))
        );

        // a copy already there takes the next free name, never the original's
        let taken = PathBuf::from(
            "/home/me/Pictures/Screenshots/Screenshot from 2026-02-01 10-00-00-annotated.png",
        );
        let next = save_path(original, |path| path == taken).expect("a free name");

        assert_eq!(
            next,
            PathBuf::from(
                "/home/me/Pictures/Screenshots/Screenshot from 2026-02-01 10-00-00-annotated (2).png"
            )
        );
        assert_ne!(next, original);
    }

    #[test]
    fn the_frame_maps_a_pointer_to_its_image_pixel() {
        // a 100 x 50 image in a 200 x 200 room: 200 x 100, centred
        let frame = Frame::fit((100, 50), 200.0 + 2.0 * MARGIN, 200.0 + BAR + 2.0 * MARGIN);

        assert_eq!((frame.width, frame.height), (200.0, 100.0));
        assert_eq!(frame.scale, 2.0);
        assert_eq!(frame.x, MARGIN);
        assert_eq!(frame.y, MARGIN + 50.0);

        let middle = frame.to_image(Point {
            x: frame.x + 100.0,
            y: frame.y + 50.0,
        });
        assert_eq!(middle, (50.0, 25.0));

        // outside the image holds to its edge
        assert_eq!(
            frame.to_image(Point {
                x: frame.x - 20.0,
                y: frame.y - 20.0,
            }),
            (0.0, 0.0)
        );
        assert_eq!(
            frame.to_image(Point {
                x: frame.x + 500.0,
                y: frame.y + 500.0,
            }),
            (100.0, 50.0)
        );

        // and back
        assert_eq!(
            frame.to_window((50.0, 25.0)),
            (frame.x + 100.0, frame.y + 50.0)
        );
    }

    #[test]
    fn a_crop_keeps_its_pixels_and_moves_the_marks_with_it() {
        // a 4 x 3 picture, each pixel's red channel its index
        let pixels: Vec<u8> = (0..4 * 3)
            .flat_map(|index| [index as u8, 0, 0, 255])
            .collect();
        let base = Base::new(4, 3, pixels);
        let cropped = base.cropped(1, 1, 4, 3);

        assert_eq!(cropped.size(), (3, 2));
        assert_eq!(&cropped.pixels[0..4], &[5, 0, 0, 255]);
        // the bottom right of the kept part is the original's (3, 2), pixel 5 of the crop
        assert_eq!(&cropped.pixels[20..24], &[11, 0, 0, 255]);

        let mut mark = Mark::Shape(shape(Tool::Rectangle, (2.0, 1.0), (3.0, 2.0)));
        mark.shift(-1.0, -1.0);
        assert!(mark.within(3.0, 2.0));

        let mut outside = Mark::Text(TextMark {
            at: (0.0, 0.0),
            text: String::from("gone"),
            colour: Color::WHITE,
            size: 16.0,
        });
        outside.shift(-5.0, -5.0);
        assert!(!outside.within(3.0, 2.0));
    }

    // a png claiming `width` by `height`, with no pixels: its header is what a decode refuses
    fn header_only_png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();

        {
            let mut encoder = png::Encoder::new(&mut bytes, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);

            drop(encoder.write_header().expect("a png header"));
        }

        bytes
    }

    #[test]
    fn an_image_past_what_the_runtime_draws_is_refused() {
        let dir = std::env::temp_dir().join(format!("kanade-annotate-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);

        let wide = dir.join("wide.png");
        std::fs::write(&wide, header_only_png(7681, 4320)).expect("a header");

        assert!(read(&wide).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn locked_session_refuses_editor_open() {
        const TEST: &str = "sources::capture::annotate::tests::locked_session_refuses_editor_open";
        if std::env::var_os("KANADE_ANNOTATE_LOCK_FIXTURE").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env("KANADE_ANNOTATE_LOCK_FIXTURE", "1")
                .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }

        let dir = std::env::temp_dir().join(format!("kanade-annotate-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shot_path = dir.join("shot.png");

        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[255, 255, 255, 255])
                .unwrap();
        }
        std::fs::write(&shot_path, png_bytes).unwrap();

        kanade_runtime::Monitors::publish(vec![Monitor {
            name: String::from("eDP-1"),
            width: 1920,
            height: 1080,
        }]);

        crate::lock::pending_fixture();
        opened(shot_path.to_string_lossy().into_owned());
        assert!(Editor::read().shot.is_none());

        commit_open(
            shot_path.clone(),
            read(&shot_path).expect("a readable shot"),
            String::from("eDP-1"),
        );
        assert!(Editor::read().shot.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
