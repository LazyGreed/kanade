//! The clock, playback controls and sign-in field share one column.

pub(crate) mod player;

use std::f32::consts::TAU;

use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform};

use crate::picture;
use crate::text::{Font, Line};
use crate::{
    Backdrop, Battery, ClockLayout, Color, Finish, MediaControl, Palette, Placement, Scene,
};

#[cfg(test)]
mod tests;

const WIDTH: f32 = 288.0;
const HEIGHT: f32 = 46.0;
const STATUS: f32 = 20.0;
const AVATAR: f32 = 76.0;
const DATE: f32 = 20.0;
const TIME: f32 = 112.0;
const NAME: f32 = 18.0;
const BODY: f32 = 15.0;

impl Placement {
    // Leave room for the widest player, the field shake and the clock on either side.
    fn middle(self, width: f32) -> f32 {
        let inset = (width * 0.25).max(240.0).min(width * 0.5);
        match self {
            Self::Left => inset,
            Self::Right => width - inset,
            Self::Auto | Self::Center => width * 0.5,
        }
    }
}

// Keep the three groups together on tall outputs, even when the avatar is off.
struct Column {
    date_top: f32,
    player: f32,
    field_top: f32,
}

fn column(height: f32) -> Column {
    let middle = height * 0.5;
    let reach = (height * 0.34).min(308.0);
    Column {
        date_top: (middle - reach - 16.0).max(48.0),
        player: middle - 20.0,
        field_top: (middle + reach - 24.0).min(height - HEIGHT - 46.0),
    }
}

// the layout label's size, and the room it takes at the field's end (three capitals and a gap)
const LAYOUT: f32 = 12.0;
const LAYOUT_ROOM: f32 = 32.0;

// a dot of the password, and how far apart they are
const DOT: f32 = 3.5;
const PITCH: f32 = 11.0;

// the soft shadow under the pill, as the shell's panes cast, in logical pixels, and how dark
const SHADOW_BLUR: f32 = 12.0;
const SHADOW_DROP: f32 = 4.0;
const SHADOW: u8 = 36;

// the corner's margin, the battery's size and the small text beside it
const CORNER: f32 = 24.0;
const SMALL: f32 = 13.0;
const BATTERY: (f32, f32) = (20.0, 10.0);
const BELL: f32 = 12.0;

// a media control's glyph box, the square a press may land in, and the space between two
const GLYPH: f32 = 20.0;
const BUTTON: f32 = 44.0;
const MEDIA_GAP: f32 = 2.0;

// how far the field shakes either way at first
pub(crate) const SHAKE: f32 = 12.0;

// the fonts of a scene, read
pub(crate) struct Faces {
    pub regular: Font,
    pub medium: Font,
    pub semibold: Font,
    pub display: Font,
    pub fallbacks: Vec<Font>,
}

// the field as typed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Field {
    // how many characters are typed, shown as dots
    pub typed: usize,
    pub caps_lock: bool,
}

// a rounded field or avatar, in logical pixels
#[derive(Debug, Clone, Copy, PartialEq)]
struct Body {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Frame {
    pub depth: bool,
    pub phase: Option<f32>,
    pub bars: Option<[u8; 4]>,
}

// all a lock surface is drawn from
pub(crate) struct Look<'a> {
    pub scene: &'a Scene,
    pub effects: Frame,
    pub position: Option<std::time::Duration>,

    // none when they do not read: the lock screen still takes a password, with no text
    pub faces: Option<&'a Faces>,
    pub prepared: Option<&'a Pixmap>,
    pub subject: Option<&'a tiny_skia::Mask>,

    // their picture, cut round at `avatar` across
    pub face: Option<&'a Pixmap>,
    pub field: Field,

    // how far the field is shaken aside now, in logical pixels
    pub shaken: f32,

    // the output's logical size, and physical pixels per logical one
    pub size: (f32, f32),
    pub scale: f32,
}

// The clock stays fixed while the account name and visible corner widgets can change.
pub(crate) fn scrim(pixmap: &mut Pixmap, color: Color, scale: f32, placement: Placement) {
    let column = column(pixmap.height() as f32 / scale);
    let x = placement.middle(pixmap.width() as f32 / scale);
    let (low, high) = luminance_range(
        pixmap,
        x * scale,
        (column.date_top + 68.0) * scale,
        420.0 * scale,
        76.0 * scale,
    );
    if low >= 0.18 || high <= 0.18 {
        return;
    }
    feather(
        pixmap,
        color,
        scale,
        (x, column.date_top + 62.0),
        (500.0, 236.0),
    );
}

// Sample every pixel so that a bright detail on dark artwork cannot hide in the mean.
fn luminance_range(pixmap: &Pixmap, x: f32, y: f32, width: f32, half_height: f32) -> (f32, f32) {
    static LINEAR: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let left = (x - width / 2.0).floor().max(0.0) as u32;
    let right = ((x + width / 2.0).ceil().max(0.0) as u32).min(pixmap.width());
    let top = (y - half_height).floor().max(0.0) as u32;
    let bottom = ((y + half_height).ceil().max(0.0) as u32).min(pixmap.height());
    let (mut low, mut high) = (1.0_f32, 0.0_f32);
    for row in top..bottom {
        for col in left..right {
            let Some(p) = pixmap.pixel(col, row) else {
                continue;
            };
            let luma = 0.2126 * LINEAR[p.red() as usize]
                + 0.7152 * LINEAR[p.green() as usize]
                + 0.0722 * LINEAR[p.blue() as usize];
            low = low.min(luma);
            high = high.max(luma);
        }
    }
    (low, high)
}

// Preparation already evened out busy regions. The center now identifies the contrasting ink.
fn clock_ink(pixmap: &Pixmap, x: f32, y: f32) -> Color {
    let (low, _) = luminance_range(pixmap, x, y, 2.0, 1.0);
    let value = if low >= 0.18 { 0 } else { 255 };
    Color::rgba(value, value, value, 255)
}

fn name_ink(pixmap: &mut Pixmap, x: f32, y: f32, width: f32, scale: f32) -> Color {
    let (low, high) = luminance_range(pixmap, x, y, width, NAME * scale * 0.65);
    // At 0.18 relative luminance either black or white clears 4.5:1.
    if low >= 0.18 {
        return Color::rgba(0, 0, 0, 255);
    }
    if high > 0.18 {
        let alpha = if high > 0.45 { 150 } else { 96 };
        feather(
            pixmap,
            Color::rgba(0, 0, 0, alpha),
            1.0,
            (x, y),
            (width * 1.4 + 60.0 * scale, 80.0 * scale),
        );
    }
    Color::rgba(255, 255, 255, 255)
}

// Keep full contrast under the glyphs, then ease to transparent at the ellipse boundary.
fn feather(
    pixmap: &mut Pixmap,
    color: Color,
    scale: f32,
    (x, y): (f32, f32),
    (rx, ry): (f32, f32),
) {
    use tiny_skia::{GradientStop, Point, RadialGradient, SpreadMode};
    let (x, y, rx, ry) = (x * scale, y * scale, rx * scale, ry * scale);
    let Some(bounds) = Rect::from_xywh(x - rx, y - ry, rx * 2.0, ry * 2.0) else {
        return;
    };
    let stops = (0..=12)
        .map(|step| {
            let t = step as f32 / 12.0;
            let opacity = 1.0 - t * t * (3.0 - 2.0 * t);
            GradientStop::new(0.4 + 0.6 * t, color.faded(opacity).skia())
        })
        .collect();
    let origin = Point::from_xy(0.0, 0.0);
    let Some(shader) = RadialGradient::new(
        origin,
        0.0,
        origin,
        1.0,
        stops,
        SpreadMode::Pad,
        Transform::from_row(rx, 0.0, 0.0, ry, x, y),
    ) else {
        return;
    };
    pixmap.fill_rect(
        bounds,
        &Paint {
            shader,
            ..Paint::default()
        },
        Transform::identity(),
        None,
    );
}

// A slow accent wash passes behind the player. Its edges fade before the clock and field.
fn drift(pixmap: &mut Pixmap, ink: Color, phase: f32) {
    use tiny_skia::{GradientStop, LinearGradient, Point, SpreadMode};
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let mid = h * (0.47 + 0.055 * phase.sin());
    let slope = 0.06 * phase.cos() * h / w;
    let radius = h * 0.19;
    let start = Point::from_xy(w * 0.5 - slope * radius, mid - radius);
    let end = Point::from_xy(w * 0.5 + slope * radius, mid + radius);
    let clear = ink.faded(0.0).skia();
    let Some(shader) = LinearGradient::new(
        start,
        end,
        vec![
            GradientStop::new(0.0, clear),
            GradientStop::new(0.48, ink.faded(0.22).skia()),
            GradientStop::new(1.0, clear),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    if let Some(rect) = Rect::from_xywh(0.0, 0.16 * h, w, 0.62 * h) {
        pixmap.fill_rect(
            rect,
            &Paint {
                shader,
                ..Paint::default()
            },
            Transform::identity(),
            None,
        );
    }
}

// how many physical pixels across the face is drawn at `scale`
pub(crate) fn avatar(scale: f32) -> u32 {
    (AVATAR * scale).round() as u32
}

/*
 * the lock surface as `width` by `height` physical pixels; none only when it is too large to
 * allocate
 */
pub(crate) fn paint(look: &Look, (width, height): (u32, u32)) -> Option<Pixmap> {
    let fits = |pixmap: &Pixmap| pixmap.width() == width && pixmap.height() == height;
    let prepared = look.prepared.filter(|prepared| fits(prepared));

    // the backdrop, or the flat color it is
    let solid;
    let backdrop = match prepared {
        Some(prepared) => prepared,
        None => {
            let mut pixmap = Pixmap::new(width.max(1), height.max(1))?;
            let color = match &look.scene.backdrop {
                Backdrop::Wallpaper { otherwise, .. } | Backdrop::Solid(otherwise) => *otherwise,
            };
            pixmap.fill(color.skia());
            solid = pixmap;
            &solid
        }
    };
    let mut pixmap = backdrop.clone();
    if let Some(phase) = look.effects.phase {
        drift(&mut pixmap, look.scene.palette.action, phase);
    }

    let scale = look.scale;
    let (logical_width, logical_height) = look.size;
    let palette = look.scene.palette;
    let scene = look.scene;
    if let (Some(_), Backdrop::Wallpaper { scrim, .. }) = (prepared, &scene.backdrop) {
        let battery = scene.preferences.battery && scene.battery.is_some();
        let weather = scene.preferences.weather && scene.temperature.is_some();
        let span = f32::from(u8::from(battery)) * 76.0
            + f32::from(u8::from(weather)) * 48.0
            + f32::from(u8::from(scene.waiting > 0)) * 60.0;
        if span > 0.0 {
            feather(
                &mut pixmap,
                *scrim,
                scale,
                (logical_width - CORNER - span / 2.0, CORNER + SMALL / 2.0),
                (span * 1.3 + 56.0, 108.0),
            );
        }
    }
    let middle = scene.preferences.placement.middle(logical_width);
    let span = 2.0 * middle.min(logical_width - middle);
    let available = (span - 32.0).max(1.0) * scale;
    let column = column(logical_height);
    let clock = match (prepared, &scene.backdrop) {
        (Some(image), Backdrop::Wallpaper { .. }) => {
            clock_ink(image, middle * scale, (column.date_top + 68.0) * scale)
        }
        _ => palette.text,
    };
    let text = |pixmap: &mut Pixmap,
                font: fn(&Faces) -> &Font,
                text: &str,
                size: f32,
                baseline: &dyn Fn(&Line) -> f32,
                account_y: Option<f32>,
                ink: Color| {
        let Some(faces) = look.faces else { return };
        let font = font(faces).family(&faces.fallbacks, text);
        let line = font.shape(text, size * scale, false);
        let line = if line.width > available {
            let fitted = (size * available / line.width).max(BODY - 1.0);
            font.fitted(text, fitted * scale, available)
        } else {
            line
        };
        let x = middle * scale - line.width / 2.0;
        let ink = match (account_y, prepared, &scene.backdrop) {
            (Some(y), Some(_), Backdrop::Wallpaper { .. }) => {
                name_ink(pixmap, middle * scale, y * scale, line.width, scale)
            }
            _ => ink,
        };
        font.draw(pixmap, &line, (x, baseline(&line) * scale), ink, 1.0);
    };

    let field = field(look);
    let status_top = field.y + HEIGHT + 14.0;
    let name_middle = field.y - 26.0;
    let avatar_top = field.y - 48.0 - AVATAR;
    let clock_bottom = if look.scene.preferences.avatar {
        avatar_top
    } else {
        name_middle - 14.0
    };
    let time_top = column.date_top + 34.0;
    if clock_bottom > time_top + 40.0
        && let Some(faces) = look.faces
    {
        let layout = look.scene.preferences.clock_layout;
        let room = if scene.media.is_some() && logical_height >= 500.0 {
            clock_bottom.min(column.player - 42.0)
        } else {
            clock_bottom
        };
        let size = f32::from(look.scene.preferences.clock_px)
            .clamp(64.0, TIME)
            .min(room - time_top - 10.0);
        let compact = layout == ClockLayout::Compact;
        let date_top = if compact {
            column.date_top + size * 0.6 + 6.0
        } else {
            column.date_top
        };
        text(
            &mut pixmap,
            |faces| &faces.medium,
            &look.scene.date,
            if compact {
                BODY
            } else {
                (size * DATE / TIME).max(BODY)
            },
            &|line| date_top + line.cap / scale,
            None,
            clock,
        );
        let font = faces.display.family(&faces.fallbacks, &look.scene.time);
        let (digits, suffix) = match look.scene.time.rsplit_once(' ') {
            Some((digits, half @ ("AM" | "PM"))) => (digits, Some(half)),
            _ => (look.scene.time.as_str(), None),
        };
        let row = |pixmap: &mut Pixmap, digits: &str, suffix: Option<&str>, top: f32, size: f32| {
            // Fit both runs together so the smaller meridiem stays on the same baseline.
            let shape = |size: f32| {
                let line = font.shape(digits, size, true);
                let half = suffix.map(|half| font.shape(half, size * 0.28, false));
                let width = line.width + half.as_ref().map_or(0.0, |half| half.width + size * 0.1);
                (line, half, width)
            };
            let (mut line, mut half, mut width) = shape(size * scale);
            if width > available {
                (line, half, width) = shape(size * scale * available / width);
            }
            let x = middle * scale - width / 2.0;
            let baseline = top * scale + line.cap;
            // Only the bottom fifth of the digits can pass behind a subject. Save the
            // composed pixels first so animation and the scrim continue across the edge.
            let behind = look
                .subject
                .filter(|mask| {
                    look.effects.depth
                        && prepared.is_some()
                        && mask.width() == pixmap.width()
                        && mask.height() == pixmap.height()
                })
                .and_then(|mask| {
                    let rect =
                        Rect::from_xywh(x, baseline - line.cap * 0.2, line.width, line.cap * 0.25)?
                            .round_out()?;
                    let rect = rect.intersect(&tiny_skia::IntRect::from_xywh(
                        0,
                        0,
                        pixmap.width(),
                        pixmap.height(),
                    )?)?;
                    Some((mask, rect, pixmap.clone_rect(rect)?))
                });
            font.draw(pixmap, &line, (x, baseline), clock, 1.0);
            if let Some((mask, rect, behind)) = behind {
                pixmap.draw_pixmap(
                    rect.x(),
                    rect.y(),
                    behind.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    Some(mask),
                );
            }
            if let Some(half) = half {
                font.draw(
                    pixmap,
                    &half,
                    (x + width - half.width, baseline),
                    clock,
                    1.0,
                );
            }
        };
        if layout == ClockLayout::Stacked
            && let Some((hour, minute)) = digits.split_once(':')
        {
            row(&mut pixmap, hour, None, time_top, size * 0.52);
            row(
                &mut pixmap,
                minute,
                suffix,
                time_top + size * 0.48,
                size * 0.52,
            );
        } else if compact {
            row(&mut pixmap, digits, suffix, column.date_top, size * 0.6);
        } else {
            row(&mut pixmap, digits, suffix, time_top, size);
        }
    }

    text(
        &mut pixmap,
        |faces| &faces.semibold,
        &look.scene.name,
        NAME,
        &|name| name_middle + (name.ascender - name.descender) / scale / 2.0,
        Some(name_middle),
        palette.text,
    );
    player::draw(&mut pixmap, look);

    // their picture in a circle, else their initial
    let avatar = Body {
        x: middle - AVATAR / 2.0,
        y: avatar_top,
        width: AVATAR,
        height: AVATAR,
        radius: AVATAR / 2.0,
    };
    if look.scene.preferences.avatar && avatar_top >= 44.0 {
        match look.face {
            Some(face) => {
                pixmap.draw_pixmap(
                    (avatar.x * scale).round() as i32,
                    (avatar.y * scale).round() as i32,
                    face.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
                if let Some(shape) = rounded(avatar, scale) {
                    rim(&mut pixmap, &shape, palette.rim, scale);
                }
            }
            None => {
                draw_plate(&mut pixmap, look, avatar);

                let initial: String = look
                    .scene
                    .name
                    .chars()
                    .next()
                    .map(|first| first.to_uppercase().collect())
                    .unwrap_or_default();
                text(
                    &mut pixmap,
                    |faces| &faces.semibold,
                    &initial,
                    AVATAR * 0.42,
                    &|line| avatar_top + AVATAR / 2.0 + line.cap / scale / 2.0,
                    None,
                    palette.text,
                );
            }
        }
    }

    // the field, shaken aside after a password is refused
    draw_plate(&mut pixmap, look, field);
    if scene.critical
        && !scene.status.is_empty()
        && let Some(shape) = rounded(field, scale)
    {
        rim(&mut pixmap, &shape, palette.critical, scale);
    }
    typed(&mut pixmap, look, field);

    // what became of the last password
    if let Some(faces) = look.faces
        && !look.scene.status.is_empty()
    {
        let message = &look.scene.status;
        let font = faces.medium.family(&faces.fallbacks, message);
        let mut line = font.shape(message, BODY * scale, false);
        if line.width > available {
            line = font.shape(message, BODY * scale * available / line.width, false);
        }
        if matches!(look.scene.backdrop, Backdrop::Wallpaper { .. }) {
            let width = line.width / scale + 24.0;
            plate(
                &mut pixmap,
                look,
                Body {
                    x: middle - width / 2.0,
                    y: status_top - 4.0,
                    width,
                    height: STATUS + 8.0,
                    radius: 14.0,
                },
            );
        }
        let color = if look.scene.critical {
            palette.critical
        } else {
            palette.muted
        };
        let baseline = (status_top + STATUS / 2.0) * scale + line.cap / 2.0;
        font.draw(
            &mut pixmap,
            &line,
            (middle * scale - line.width / 2.0, baseline),
            color,
            1.0,
        );
    }

    // the battery and how many notifications wait, in the corner
    corner(&mut pixmap, look.faces, look.scene, logical_width, scale);

    Some(pixmap)
}

// the field, shaken aside after a password is refused
fn field(look: &Look) -> Body {
    let width = WIDTH.min((look.size.0 - 32.0).max(1.0));
    let top = column(look.size.1).field_top;
    Body {
        x: look.scene.preferences.placement.middle(look.size.0) - width / 2.0 + look.shaken,
        y: if look.scene.preferences.avatar {
            top
        } else {
            top - AVATAR / 2.0
        },
        width,
        height: HEIGHT,
        radius: look
            .scene
            .preferences
            .radius
            .map_or(HEIGHT / 2.0, f32::from),
    }
}

// how many dots the field shows: a character each, as many as fit, the newest kept as it scrolls
fn dots(look: &Look, field: Body) -> usize {
    let inset = HEIGHT / 2.0;
    let caps = 16.0;
    let room = field.width
        - inset * 2.0
        - if look.field.caps_lock {
            caps + 6.0
        } else {
            0.0
        }
        - if look.scene.layout.is_empty() {
            0.0
        } else {
            LAYOUT_ROOM
        };
    let fit = ((room - DOT * 2.0 - 5.0) / PITCH).floor().max(0.0) as usize + 1;

    look.field.typed.min(fit)
}

/*
 * the caret's rectangle in physical pixels, drawn over a `paint` by `draw_caret` and apart from it,
 * so a blink changes only this
 */
pub(crate) fn caret(look: &Look) -> Option<Rect> {
    let field = field(look);
    let dots = dots(look, field);
    let inset = HEIGHT / 2.0;
    let x = if dots == 0 {
        field.x + inset
    } else {
        field.x + inset + (dots - 1) as f32 * PITCH + DOT * 2.0 + 3.0
    };
    let scale = look.scale;

    Rect::from_xywh(
        x * scale,
        (field.y + field.height / 2.0 - 9.0) * scale,
        1.5 * scale,
        18.0 * scale,
    )
}

pub(crate) fn draw_caret(pixmap: &mut Pixmap, look: &Look, rect: Rect) {
    let mut paint = Paint::default();
    paint.set_color(look.scene.palette.action.skia());
    paint.anti_alias = true;
    pixmap.fill_rect(rect, &paint, Transform::identity(), None);
}

// what is typed in the field: a dot a character, else the placeholder, and caps lock
fn typed(pixmap: &mut Pixmap, look: &Look, field: Body) {
    let scale = look.scale;
    let palette = look.scene.palette;
    let inset = HEIGHT / 2.0;
    let middle = field.y + field.height / 2.0;
    let caps = 16.0;

    let dots = dots(look, field);

    let mut path = PathBuilder::new();
    for dot in 0..dots {
        let x = field.x + inset + DOT + dot as f32 * PITCH;
        path.push_circle(x * scale, middle * scale, DOT * scale);
    }
    if let Some(path) = path.finish() {
        fill(pixmap, &path, palette.text);
    }

    // caps lock on, as macOS's arrow at the field's end
    let mut right = field.x + field.width - inset;
    if look.field.caps_lock {
        if let Some(path) = caps_lock(right - caps, middle - caps / 2.0, caps, scale) {
            fill(pixmap, &path, palette.muted);
        }
        right -= caps + 6.0;
    }

    // the keyboard layout in use, right-aligned before it; nothing without text
    if !look.scene.layout.is_empty()
        && let Some(faces) = look.faces
    {
        let font = faces.semibold.family(&faces.fallbacks, &look.scene.layout);
        let line = font.fitted(
            &look.scene.layout,
            LAYOUT * scale,
            (LAYOUT_ROOM - 4.0) * scale,
        );
        let x = right - line.width / scale;
        right = x - 4.0;
        font.draw(
            pixmap,
            &line,
            (x * scale, (middle + line.cap / scale / 2.0) * scale),
            palette.muted,
            1.0,
        );
    }

    if look.field.typed == 0
        && let Some(faces) = look.faces
    {
        let font = faces.regular.family(&[], "Enter password");
        let line = font.shape("Enter password", BODY * scale, false);
        let left = field.x + inset + 4.0;
        if line.width <= (right - left) * scale {
            font.draw(
                pixmap,
                &line,
                (left * scale, middle * scale + line.cap / 2.0),
                palette.muted,
                1.0,
            );
        }
    }
}

// an arrow up over a bar, in a square `size` across from `x`, `y`
fn caps_lock(x: f32, y: f32, size: f32, scale: f32) -> Option<Path> {
    let at = |u: f32, v: f32| ((x + u * size) * scale, (y + v * size) * scale);
    let mut path = PathBuilder::new();

    let points = [
        (0.5, 0.0),
        (1.0, 0.5),
        (0.72, 0.5),
        (0.72, 0.72),
        (0.28, 0.72),
        (0.28, 0.5),
        (0.0, 0.5),
    ];
    let (u, v) = at(points[0].0, points[0].1);
    path.move_to(u, v);
    for (u, v) in points[1..].iter().map(|&(u, v)| at(u, v)) {
        path.line_to(u, v);
    }
    path.close();

    let (left, top) = at(0.28, 0.84);
    let (right, bottom) = at(0.72, 0.98);
    path.push_rect(Rect::from_ltrb(left, top, right, bottom)?);

    path.finish()
}

// a media control's glyph in the middle of its button, shaped from its box
fn media_glyph(
    pixmap: &mut Pixmap,
    button: Rect,
    control: MediaControl,
    playing: bool,
    color: Color,
    scale: f32,
) {
    let Some(glyph) = Rect::from_xywh(
        (button.x() + (BUTTON - GLYPH) / 2.0) * scale,
        (button.y() + (BUTTON - GLYPH) / 2.0) * scale,
        GLYPH * scale,
        GLYPH * scale,
    ) else {
        return;
    };
    let at = |u: f32, v: f32| {
        (
            glyph.x() + u * glyph.width(),
            glyph.y() + v * glyph.height(),
        )
    };
    let mut path = PathBuilder::new();

    match control {
        MediaControl::Seek { .. } => return,
        // a pause while it plays: two bars
        MediaControl::PlayPause if playing => {
            for u in [0.28, 0.56] {
                let (left, top) = at(u, 0.16);
                let (right, bottom) = at(u + 0.16, 0.84);
                if let Some(bar) = Rect::from_ltrb(left, top, right, bottom) {
                    path.push_rect(bar);
                }
            }
        }
        MediaControl::PlayPause => {
            let (x, y) = at(0.3, 0.14);
            path.move_to(x, y);
            let (x, y) = at(0.88, 0.5);
            path.line_to(x, y);
            let (x, y) = at(0.3, 0.86);
            path.line_to(x, y);
            path.close();
        }
        MediaControl::Previous | MediaControl::Next => {
            let next = control == MediaControl::Next;
            let (base, tip, bar) = if next {
                (0.2, 0.66, 0.76)
            } else {
                (0.8, 0.34, 0.14)
            };

            let (x, y) = at(tip, 0.5);
            path.move_to(x, y);
            let (x, y) = at(base, 0.14);
            path.line_to(x, y);
            let (x, y) = at(base, 0.86);
            path.line_to(x, y);
            path.close();

            let (left, top) = at(bar, 0.14);
            let (right, bottom) = at(bar + 0.1, 0.86);
            if let Some(stop) = Rect::from_ltrb(left, top, right, bottom) {
                path.push_rect(stop);
            }
        }
    }

    if let Some(path) = path.finish() {
        fill(pixmap, &path, color);
    }
}

// Keep the count and selected widgets on one line. Drop whole items that do not fit.
fn corner(pixmap: &mut Pixmap, faces: Option<&Faces>, scene: &Scene, width: f32, scale: f32) {
    let palette = scene.palette;
    let middle = CORNER + SMALL * 0.5;
    let mut right = width - CORNER;

    let label = |pixmap: &mut Pixmap, right: &mut f32, text: &str, icon: f32| {
        let Some(faces) = faces else {
            return *right >= CORNER + icon;
        };

        let font = faces.medium.family(&faces.fallbacks, text);
        let line = font.shape(text, SMALL * scale, true);
        let x = *right - line.width / scale;
        if x < CORNER + icon + 5.0 {
            return false;
        }
        font.draw(
            pixmap,
            &line,
            (x * scale, (middle + line.cap / scale / 2.0) * scale),
            palette.text,
            1.0,
        );
        *right = x - 5.0;
        true
    };

    if scene.preferences.battery
        && let Some(battery) = scene.battery
        && label(
            pixmap,
            &mut right,
            &format!("{}%", battery.percent),
            BATTERY.0,
        )
    {
        battery_glyph(
            pixmap,
            right - BATTERY.0,
            middle - BATTERY.1 / 2.0,
            battery,
            palette,
            scale,
        );
        right -= BATTERY.0 + 18.0;
    }

    if scene.waiting > 0 {
        let count = if scene.waiting > 99 {
            String::from("99+")
        } else {
            scene.waiting.to_string()
        };
        if label(pixmap, &mut right, &count, BELL)
            && let Some(path) = bell(right - BELL, middle - BELL / 2.0, BELL, scale)
        {
            fill(pixmap, &path, palette.text);
            right -= BELL + 18.0;
        }
    }
    if scene.preferences.weather
        && let Some(temperature) = &scene.temperature
    {
        label(pixmap, &mut right, temperature, 0.0);
    }
}

// the battery's outline and charge at `x`, `y`, with a bolt over it while charging
fn battery_glyph(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    battery: Battery,
    palette: Palette,
    scale: f32,
) {
    let outline = Body {
        x,
        y,
        width: BATTERY.0,
        height: BATTERY.1,
        radius: 3.0,
    };
    if let Some(shape) = rounded(outline, scale) {
        let mut paint = Paint::default();
        paint.set_color(palette.text.skia());
        paint.anti_alias = true;
        pixmap.stroke_path(
            &shape,
            &paint,
            &Stroke {
                width: scale,
                ..Stroke::default()
            },
            Transform::identity(),
            None,
        );
    }

    // the charge inside, at least a sliver, so an empty battery still reads as one
    let inner = 2.0;
    let filled = (BATTERY.0 - inner * 2.0) * (f32::from(battery.percent) / 100.0).clamp(0.08, 1.0);
    let charge = Body {
        x: x + inner,
        y: y + inner,
        width: filled,
        height: BATTERY.1 - inner * 2.0,
        radius: 1.0,
    };
    if let Some(shape) = rounded(charge, scale) {
        fill(pixmap, &shape, palette.text);
    }

    let mut paint = Paint::default();
    paint.set_color(palette.text.skia());
    if let Some(nub) = Rect::from_xywh(
        (x + BATTERY.0) * scale,
        (y + BATTERY.1 * 0.28) * scale,
        2.0 * scale,
        BATTERY.1 * 0.44 * scale,
    ) {
        pixmap.fill_rect(nub, &paint, Transform::identity(), None);
    }

    if battery.charging {
        let at = |u: f32, v: f32| ((x + u * BATTERY.0) * scale, (y + v * BATTERY.1) * scale);
        let points = [
            (0.58, 0.02),
            (0.28, 0.56),
            (0.48, 0.56),
            (0.4, 0.98),
            (0.72, 0.42),
            (0.52, 0.42),
        ];
        let mut path = PathBuilder::new();
        let (u, v) = at(points[0].0, points[0].1);
        path.move_to(u, v);
        for (u, v) in points[1..].iter().map(|&(u, v)| at(u, v)) {
            path.line_to(u, v);
        }
        path.close();

        if let Some(path) = path.finish() {
            fill(pixmap, &path, palette.plate);
        }
    }
}

// a bell, `size` across from `x`, `y`
fn bell(x: f32, y: f32, size: f32, scale: f32) -> Option<Path> {
    let at = |u: f32, v: f32| ((x + u * size) * scale, (y + v * size) * scale);
    let mut path = PathBuilder::new();

    let (u, v) = at(0.14, 0.82);
    path.move_to(u, v);
    let (u, v) = at(0.22, 0.3);
    let (top, v_top) = at(0.5, 0.08);
    path.quad_to(u, v, top, v_top);
    let (u, v) = at(0.78, 0.3);
    let (foot, v_foot) = at(0.86, 0.82);
    path.quad_to(u, v, foot, v_foot);
    let (u, v) = at(0.96, 0.86);
    path.line_to(u, v);
    let (u, v) = at(0.04, 0.86);
    path.line_to(u, v);
    path.close();

    let (u, v) = at(0.5, 0.95);
    path.push_circle(u, v, 0.07 * size * scale);

    path.finish()
}

fn fill(pixmap: &mut Pixmap, path: &Path, color: Color) {
    let mut paint = Paint::default();
    paint.set_color(color.skia());
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

/*
 * the shadow `body` casts, in logical pixels, blurred on a layer of its own; the pill over it
 * hides its middle
 */
fn shadow(pixmap: &mut Pixmap, body: Body, scale: f32) {
    let pad = SHADOW_BLUR * 2.0;
    let Some(mut layer) = Pixmap::new(
        ((body.width + pad * 2.0) * scale).ceil() as u32,
        ((body.height + pad * 2.0 + SHADOW_DROP) * scale).ceil() as u32,
    ) else {
        return;
    };

    let cast = Body {
        x: pad,
        y: pad + SHADOW_DROP,
        ..body
    };
    let Some(shape) = rounded(cast, scale) else {
        return;
    };
    fill(&mut layer, &shape, Color::rgba(0, 0, 0, SHADOW));

    // three box passes, as `picture::blur` makes them: about a gaussian of a third of `SHADOW_BLUR`
    picture::blur(
        &mut layer,
        (SHADOW_BLUR * scale / 3.0).round().max(1.0) as u32,
    );

    pixmap.draw_pixmap(
        ((body.x - pad) * scale).round() as i32,
        ((body.y - pad) * scale).round() as i32,
        layer.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

// how far the field is shaken aside `since` seconds after a password was refused
pub(crate) fn shaken(since: f32) -> Option<f32> {
    const LASTS: f32 = 0.36;
    const TIMES: f32 = 2.0;

    (since < LASTS).then(|| {
        let left = 1.0 - since / LASTS;
        SHAKE * (since / LASTS * TIMES * TAU).sin() * left * left * (3.0 - 2.0 * left)
    })
}

fn plate_radius(look: &Look, rounded: f32) -> f32 {
    match look.scene.preferences.radius {
        Some(limit) => rounded.min(f32::from(limit)),
        None if look.scene.palette.finish == Finish::Paper => 0.0,
        None => rounded,
    }
}

fn plate(pixmap: &mut Pixmap, look: &Look, mut body: Body) {
    body.radius = plate_radius(look, body.radius);
    draw_plate(pixmap, look, body);
}

fn draw_plate(pixmap: &mut Pixmap, look: &Look, body: Body) {
    let palette = look.scene.palette;
    let scale = look.scale;
    let Some(shape) = rounded(body, scale) else {
        return;
    };
    if palette.finish != Finish::Mono && body.height >= HEIGHT {
        shadow(pixmap, body, scale);
    }
    if palette.finish == Finish::Blur
        && matches!(
            look.scene.backdrop,
            Backdrop::Wallpaper { blurred: false, .. }
        )
        && let Some(backdrop) = look.prepared
        && backdrop.width() == pixmap.width()
        && backdrop.height() == pixmap.height()
        && let Some(rect) = shape.bounds().round_out()
        && let Some(mut frost) = backdrop.clone_rect(rect)
    {
        picture::blur(&mut frost, (scale * 6.0).round() as u32);
        let paint = Paint {
            shader: tiny_skia::Pattern::new(
                frost.as_ref(),
                tiny_skia::SpreadMode::Pad,
                tiny_skia::FilterQuality::Nearest,
                1.0,
                Transform::from_translate(rect.x().max(0) as f32, rect.y().max(0) as f32),
            ),
            ..Paint::default()
        };
        pixmap.fill_path(
            &shape,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    fill(pixmap, &shape, palette.plate);
    rim(pixmap, &shape, palette.rim, scale);
}

fn rim(pixmap: &mut Pixmap, shape: &Path, color: Color, scale: f32) {
    let mut paint = Paint::default();
    paint.set_color(color.skia());
    let stroke = Stroke {
        width: scale,
        ..Stroke::default()
    };
    pixmap.stroke_path(shape, &paint, &stroke, Transform::identity(), None);
}

// a body's rounded outline, in physical pixels
fn rounded(body: Body, scale: f32) -> Option<Path> {
    let (x, y, width, height) = (
        body.x * scale,
        body.y * scale,
        body.width * scale,
        body.height * scale,
    );
    let radius = (body.radius * scale).min(width / 2.0).min(height / 2.0);

    // a quarter circle's control points sit this far along each side, as a circle's are
    let k = radius * 0.552_284_8;
    let mut path = PathBuilder::new();

    path.move_to(x + radius, y);
    path.line_to(x + width - radius, y);
    path.cubic_to(
        x + width - radius + k,
        y,
        x + width,
        y + radius - k,
        x + width,
        y + radius,
    );
    path.line_to(x + width, y + height - radius);
    path.cubic_to(
        x + width,
        y + height - radius + k,
        x + width - radius + k,
        y + height,
        x + width - radius,
        y + height,
    );
    path.line_to(x + radius, y + height);
    path.cubic_to(
        x + radius - k,
        y + height,
        x,
        y + height - radius + k,
        x,
        y + height - radius,
    );
    path.line_to(x, y + radius);
    path.cubic_to(x, y + radius - k, x + radius - k, y, x + radius, y);
    path.close();

    path.finish()
}
