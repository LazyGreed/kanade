//! The same logical geometry drives painting and pointer input.

use std::time::Duration;

use super::*;
use crate::{Details, Media, Progress};

const INSET: f32 = 16.0;
const ART: f32 = 48.0;
const INK: Color = Color::rgba(255, 255, 255, 255);

struct Layout<'a> {
    body: Body,
    details: Option<&'a Details>,
    bar: Option<(Rect, Progress)>,
    buttons: Vec<(MediaControl, Rect)>,
}

// Reserve the clock column and avatar through status, including room for font metrics.
fn bounds(height: f32) -> (f32, f32) {
    let top = height * ABOVE + DATE * 1.5 + GAP + TIME;
    let bottom = height * (1.0 - BELOW) - STATUS - HEIGHT - GAP * 3.0 - AVATAR - NAME * 1.6;
    (top, bottom - top)
}

fn visible_details((width, height): (f32, f32), media: &Media) -> Option<&Details> {
    media
        .details
        .as_ref()
        .filter(|_| width >= 312.0 && bounds(height).1 >= 144.0)
}

// A blink checks the timestamp without building the buttons or their hit rectangles.
pub(crate) fn progress(size: (f32, f32), media: &Media) -> Option<Progress> {
    visible_details(size, media)?
        .progress
        .filter(|p| !p.length.is_zero())
}

fn layout((width, height): (f32, f32), media: &Media) -> Option<Layout<'_>> {
    let mut controls = Vec::with_capacity(3);
    if media.previous {
        controls.push(MediaControl::Previous);
    }
    if media.play_pause {
        controls.push(MediaControl::PlayPause);
    }
    if media.next {
        controls.push(MediaControl::Next);
    }

    let (top, room) = bounds(height);
    let details = visible_details((width, height), media);
    if controls.is_empty() && details.is_none() {
        return None;
    }
    let pitch = BUTTON + MEDIA_GAP;
    let span = (controls.len() as f32 * pitch - MEDIA_GAP).max(0.0);
    let progress = progress((width, height), media);
    let w = if details.is_some() {
        (width - 32.0).min(352.0)
    } else {
        span + 24.0
    };
    let h = if details.is_none() {
        56.0
    } else {
        80.0 + if progress.is_some() { 20.0 } else { 0.0 }
            + if controls.is_empty() { 0.0 } else { BUTTON }
    };
    if w + 16.0 > width || h > room {
        return None;
    }
    let x = (width - w) / 2.0;
    let y = top + (room - h) * 0.56;
    let body = Body {
        x,
        y,
        width: w,
        height: h,
        radius: if details.is_some() { 22.0 } else { 28.0 },
    };
    let buttons = controls
        .into_iter()
        .enumerate()
        .filter_map(|(i, control)| {
            let left = (width - span) / 2.0 + i as f32 * pitch;
            Some((
                control,
                Rect::from_xywh(left, y + h - BUTTON - 6.0, BUTTON, BUTTON)?,
            ))
        })
        .collect();
    let bar = progress.and_then(|p| {
        Some((
            Rect::from_xywh(x + INSET, y + 66.0, w - 2.0 * INSET, 24.0)?,
            p,
        ))
    });
    Some(Layout {
        body,
        details,
        bar,
        buttons,
    })
}

pub(crate) fn hit(size: (f32, f32), media: &Media, position: (f64, f64)) -> Option<MediaControl> {
    let layout = layout(size, media)?;
    let (x, y) = (position.0 as f32, position.1 as f32);
    let inside = |r: Rect| x >= r.left() && x < r.right() && y >= r.top() && y < r.bottom();
    if let Some((bar, progress)) = layout.bar
        && inside(bar)
    {
        let fraction = f64::from((x - bar.left()) / bar.width());
        let to = Duration::try_from_secs_f64(progress.length.as_secs_f64() * fraction).ok()?;
        return Some(MediaControl::Seek {
            at: progress.at,
            to: to.min(progress.length),
        });
    }
    layout
        .buttons
        .into_iter()
        .find(|(_, rect)| inside(*rect))
        .map(|(control, _)| control)
}

pub(super) fn draw(pixmap: &mut Pixmap, look: &Look) {
    let Some(media) = &look.scene.media else {
        return;
    };
    let Some(layout) = layout(look.size, media) else {
        return;
    };
    let body = layout.body;
    let scale = look.scale;
    // Tint toward the backdrop under this player. Limit even a white sample for white type.
    let sample = pixmap.pixel(
        ((body.x + body.width / 2.0) * scale) as u32,
        ((body.y + body.height / 2.0) * scale) as u32,
    );
    let base = sample.map_or(look.scene.palette.pill, |p| {
        Color::rgba(16 + p.red() / 4, 16 + p.green() / 4, 16 + p.blue() / 4, 232)
    });
    Pill {
        fill: base,
        rim: INK.faded(0.17),
        scale,
    }
    .draw(pixmap, body);
    let block = |pixmap: &mut Pixmap, x, y, width, height, color| {
        if width > 0.0
            && let Some(path) = rounded(
                Body {
                    x,
                    y,
                    width,
                    height,
                    radius: height / 2.0,
                },
                scale,
            )
        {
            fill(pixmap, &path, color);
        }
    };
    let buttons = !layout.buttons.is_empty();
    for (control, button) in layout.buttons {
        let primary = control == MediaControl::PlayPause;
        if primary {
            block(pixmap, button.x() + 3.0, button.y() + 3.0, 38.0, 38.0, INK);
        }
        media_glyph(
            pixmap,
            button,
            control,
            media.playing,
            if primary {
                Color { alpha: 255, ..base }
            } else {
                INK
            },
            scale,
        );
    }
    let Some(details) = layout.details else {
        return;
    };
    let mut left = body.x + INSET;
    let right = body.x + body.width - INSET;
    let side = (ART * scale).round() as u32;
    if let Some(cover) = details.cover.as_ref().and_then(|cover| cover.pixmap())
        && let Some(mut image) = picture::cover(&cover, side, side)
        && let Some(mut mask) = tiny_skia::Mask::new(side, side)
        && let Some(shape) = rounded(
            Body {
                x: 0.0,
                y: 0.0,
                width: ART,
                height: ART,
                radius: 10.0,
            },
            scale,
        )
    {
        mask.fill_path(&shape, FillRule::Winding, true, Transform::identity());
        image.apply_mask(&mask);
        pixmap.draw_pixmap(
            (left * scale).round() as i32,
            ((body.y + 14.0) * scale).round() as i32,
            image.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        left += ART + 12.0;
    }
    if let Some(faces) = look.faces {
        let mut label = |font: &Font, text: &str, size: f32, baseline: f32, opacity: f32| {
            let font = faces.covering(font, text);
            let line = fitted(&font, text, size * scale, (right - left) * scale);
            font.draw(
                pixmap,
                &line,
                (left * scale, (body.y + baseline) * scale),
                INK,
                opacity,
            );
        };
        label(
            &faces.semibold,
            &details.title,
            16.0,
            if details.artist.is_empty() {
                43.0
            } else {
                33.0
            },
            1.0,
        );
        label(&faces.regular, &details.artist, 13.0, 53.0, 0.82);
    }
    if let Some((bar, progress)) = layout.bar
        && let Some(position) = look.position
    {
        if buttons && let Some(faces) = look.faces {
            for (time, end) in [(position, false), (progress.length, true)] {
                let seconds = time.as_secs();
                let text = format!("{}:{:02}", seconds / 60, seconds % 60);
                let line = faces.medium.shape(&text, 12.0 * scale, true);
                if line.width <= 44.0 * scale {
                    let x = if end {
                        right * scale - line.width
                    } else {
                        (body.x + INSET) * scale
                    };
                    faces.medium.draw(
                        pixmap,
                        &line,
                        (x, (body.y + body.height - 28.0) * scale + line.cap / 2.0),
                        INK,
                        0.82,
                    );
                }
            }
        }
        let fraction = (position.as_secs_f64() / progress.length.as_secs_f64()) as f32;
        let y = bar.y() + bar.height() / 2.0;
        let filled = bar.width() * fraction;
        block(pixmap, bar.x(), y - 2.0, bar.width(), 4.0, INK.faded(0.28));
        block(pixmap, bar.x(), y - 2.0, filled, 4.0, INK);
        block(pixmap, bar.x() + filled - 4.0, y - 4.0, 8.0, 8.0, INK);
    }
}

fn fitted(font: &Font, text: &str, size: f32, width: f32) -> Line {
    let line = font.shape(text, size, false);
    if line.width <= width {
        return line;
    }
    let starts = text.char_indices().map(|(i, _)| i).collect::<Vec<_>>();
    let end = starts
        .partition_point(|&i| font.shape(&format!("{}…", &text[..i]), size, false).width <= width);
    font.shape(
        &format!("{}…", &text[..starts[end.saturating_sub(1)]]),
        size,
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn player() -> Media {
        Media {
            playing: true,
            previous: true,
            play_pause: true,
            next: true,
            details: Some(Details {
                title: "Track".into(),
                artist: "Artist".into(),
                cover: None,
                progress: Some(Progress {
                    at: Instant::now(),
                    position: Duration::from_secs(5),
                    length: Duration::from_secs(120),
                    rate: 1.5,
                }),
            }),
        }
    }

    #[test]
    fn lock_media_follows_rate_and_freezes_on_pause() {
        let mut progress = player().details.unwrap().progress.unwrap();
        assert_eq!(
            progress.position(progress.at + Duration::from_secs(4)),
            Duration::from_secs(11)
        );
        assert_eq!(
            progress.position(progress.at + Duration::from_secs(300)),
            progress.length
        );
        progress.rate = 0.0;
        assert_eq!(
            progress.position(progress.at + Duration::from_secs(4)),
            progress.position
        );
    }

    #[test]
    fn lock_media_only_targets_drawn_controls_and_seekable_tracks() {
        let mut media = player();
        let size = (1280.0, 720.0);
        let shown = layout(size, &media).unwrap();
        for (control, rect) in shown.buttons {
            assert_eq!(
                hit(
                    size,
                    &media,
                    (f64::from(rect.x() + 22.0), f64::from(rect.y() + 22.0))
                ),
                Some(control)
            );
        }
        let (bar, progress) = shown.bar.unwrap();
        let point = (640.0, f64::from(bar.y() + 12.0));
        assert_eq!(
            hit(size, &media, point),
            Some(MediaControl::Seek {
                at: progress.at,
                to: Duration::from_secs(60)
            })
        );
        assert_eq!(hit(size, &media, (f64::from(bar.right()), point.1)), None);
        media.details.as_mut().unwrap().progress = None;
        assert_eq!(hit(size, &media, point), None);
        media.details = None;
        // The compact play button now occupies the old midpoint, with no bar on either side.
        assert_eq!(hit(size, &media, point), Some(MediaControl::PlayPause));
        assert_eq!(hit(size, &media, (f64::from(bar.left()), point.1)), None);
        media.previous = false;
        assert_eq!(layout(size, &media).unwrap().buttons.len(), 2);
    }

    #[test]
    fn lock_media_only_ticks_for_a_visible_bar() {
        let mut media = player();
        for size in [
            (1280.0, 720.0),
            (800.0, 600.0),
            (260.0, 900.0),
            (640.0, 480.0),
        ] {
            let bar = layout(size, &media).and_then(|layout| layout.bar);
            assert_eq!(progress(size, &media), bar.map(|(_, p)| p));
        }
        let size = (1280.0, 720.0);
        assert!(progress(size, &media).is_some());
        media
            .details
            .as_mut()
            .unwrap()
            .progress
            .as_mut()
            .unwrap()
            .length = Duration::ZERO;
        assert!(progress(size, &media).is_none());
        media.details = None;
        assert!(progress(size, &media).is_none());
    }

    #[test]
    fn lock_media_collapses_then_yields_to_clock_and_password() {
        let media = player();
        for size in [(800.0, 600.0), (260.0, 900.0)] {
            let shown = layout(size, &media).unwrap();
            assert!(shown.details.is_none() && shown.bar.is_none());
            assert!(shown.body.y > size.1 * ABOVE + DATE + GAP + TIME);
            assert!(
                shown.body.y + shown.body.height
                    < size.1 * (1.0 - BELOW) - STATUS - GAP * 3.0 - HEIGHT - NAME - AVATAR
            );
        }
        for size in [(640.0, 480.0), (128.0, 720.0)] {
            assert!(layout(size, &media).is_none());
            assert_eq!(hit(size, &media, (0.0, 0.0)), None);
        }
    }
}
