//! The same logical geometry drives painting and pointer input.

use std::time::Duration;

use super::*;
use crate::{Details, Media, Progress};

const INSET: f32 = 16.0;
const ART: f32 = 44.0;
const ROW: f32 = 68.0;
const SEEK: f32 = 24.0;
const STAMP: f32 = 52.0;

struct Layout<'a> {
    body: Body,
    details: Option<&'a Details>,
    bar: Option<(Rect, Progress)>,
    buttons: Vec<(MediaControl, Rect)>,
}

fn visible_details((width, height): (f32, f32), media: &Media) -> Option<&Details> {
    media
        .details
        .as_ref()
        .filter(|_| width >= 320.0 && height >= 560.0)
}

// A blink checks the timestamp without building the buttons or their hit rectangles.
pub(crate) fn progress(size: (f32, f32), media: &Media) -> Option<Progress> {
    visible_details(size, media)?
        .progress
        .filter(|p| !p.length.is_zero())
}

fn layout((width, height): (f32, f32), media: &Media, placement: Placement) -> Option<Layout<'_>> {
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

    let details = visible_details((width, height), media);
    if controls.is_empty() && details.is_none() {
        return None;
    }
    let pitch = BUTTON + MEDIA_GAP;
    let span = (controls.len() as f32 * pitch - MEDIA_GAP).max(0.0);
    let progress = progress((width, height), media);
    let w = if details.is_some() {
        (width - 32.0).min(246.0 + span)
    } else {
        span + 24.0
    };
    let h = if details.is_none() {
        56.0
    } else {
        ROW + if progress.is_some() { SEEK - 8.0 } else { 0.0 }
    };
    if w + 16.0 > width || height < 500.0 {
        return None;
    }
    let x = placement.middle(width) - w / 2.0;
    let y = column(height).player - h / 2.0;
    let row = if details.is_some() { ROW } else { h };
    let buttons_left = x + w - span - 12.0;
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
            let left = buttons_left + i as f32 * pitch;
            Some((
                control,
                Rect::from_xywh(left, y + (row - BUTTON) / 2.0, BUTTON, BUTTON)?,
            ))
        })
        .collect();
    let bar = progress.and_then(|p| {
        let inset = INSET + STAMP;
        Some((
            Rect::from_xywh(x + inset, y + h - SEEK, w - 2.0 * inset, SEEK)?,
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

// A separate strip leaves the buttons and seek target in exactly the same place.
fn meter(body: Body, height: f32) -> Option<Body> {
    if body.x < 54.0 && height < 640.0 {
        return None;
    }
    let (x, y) = if body.x >= 54.0 {
        (body.x - 48.0, body.y + body.height * 0.5 - 18.0)
    } else {
        (body.x + body.width * 0.5 - 20.0, body.y - 44.0)
    };
    Some(Body {
        x,
        y,
        width: 40.0,
        height: 36.0,
        radius: 14.0,
    })
}

pub(crate) fn spectrum_visible(size: (f32, f32), scene: &Scene) -> bool {
    scene
        .media
        .as_ref()
        .filter(|m| m.playing)
        .and_then(|m| layout(size, m, scene.preferences.placement))
        .and_then(|panel| meter(panel.body, size.1))
        .is_some()
}

pub(crate) fn hit(
    size: (f32, f32),
    media: &Media,
    placement: Placement,
    position: (f64, f64),
) -> Option<MediaControl> {
    let layout = layout(size, media, placement)?;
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
    let Some(layout) = layout(look.size, media, look.scene.preferences.placement) else {
        return;
    };
    let body = layout.body;
    let scale = look.scale;
    let palette = look.scene.palette;
    plate(pixmap, look, body);
    let block = |pixmap: &mut Pixmap, x, y, width, height, color| {
        if width > 0.0
            && let Some(path) = rounded(
                Body {
                    x,
                    y,
                    width,
                    height,
                    radius: plate_radius(look, height / 2.0),
                },
                scale,
            )
        {
            fill(pixmap, &path, color);
        }
    };
    if media.playing
        && let Some(bars) = look.effects.bars
        && let Some(strip) = meter(body, look.size.1)
    {
        plate(pixmap, look, strip);
        for (i, level) in bars.into_iter().enumerate() {
            let h = 3.0 + 19.0 * f32::from(level.min(100)) / 100.0;
            block(
                pixmap,
                strip.x + 9.0 + i as f32 * 6.0,
                strip.y + (strip.height - h) * 0.5,
                4.0,
                h,
                palette.text,
            );
        }
    }
    let right = layout
        .buttons
        .first()
        .map_or(body.x + body.width - INSET, |(_, rect)| rect.x() - 8.0);
    for (control, button) in layout.buttons {
        let primary = control == MediaControl::PlayPause;
        if primary {
            block(
                pixmap,
                button.x() + 3.0,
                button.y() + 3.0,
                38.0,
                38.0,
                palette.action,
            );
        }
        media_glyph(
            pixmap,
            button,
            control,
            media.playing,
            if primary {
                palette.on_action
            } else {
                palette.text
            },
            scale,
        );
    }
    let Some(details) = layout.details else {
        return;
    };
    let mut left = body.x + INSET;
    let side = (ART * scale).round() as u32;
    if right - left >= ART + 96.0
        && let Some(cover) = details.cover.as_ref().and_then(|cover| cover.pixmap())
        && let Some(mut image) = picture::cover(&cover, side, side)
        && let Some(mut mask) = tiny_skia::Mask::new(side, side)
        && let Some(shape) = rounded(
            Body {
                x: 0.0,
                y: 0.0,
                width: ART,
                height: ART,
                radius: plate_radius(look, 10.0),
            },
            scale,
        )
    {
        mask.fill_path(&shape, FillRule::Winding, true, Transform::identity());
        image.apply_mask(&mask);
        pixmap.draw_pixmap(
            (left * scale).round() as i32,
            ((body.y + (ROW - ART) / 2.0) * scale).round() as i32,
            image.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        left += ART + 12.0;
    }
    if let Some(faces) = look.faces {
        let mut label = |font: &Font, text: &str, size: f32, baseline: f32, color: Color| {
            let font = font.family(&faces.fallbacks, text);
            let line = font.fitted(text, size * scale, (right - left) * scale);
            font.draw(
                pixmap,
                &line,
                (left * scale, (body.y + baseline) * scale),
                color,
                1.0,
            );
        };
        label(
            &faces.semibold,
            &details.title,
            16.0,
            if details.artist.is_empty() {
                40.0
            } else {
                30.0
            },
            palette.text,
        );
        label(&faces.regular, &details.artist, 13.0, 49.0, palette.muted);
    }
    if let Some((bar, progress)) = layout.bar {
        let position = look
            .position
            .unwrap_or(progress.position)
            .min(progress.length);
        let fraction = (position.as_secs_f64() / progress.length.as_secs_f64()) as f32;
        let y = bar.y() + bar.height() / 2.0;
        if let Some(faces) = look.faces {
            let font = faces.medium.family(&[], "");
            for (time, end) in [(position, false), (progress.length, true)] {
                let seconds = time.as_secs();
                let text = format!("{}:{:02}", seconds / 60, seconds % 60);
                let line = font.shape(&text, 12.0 * scale, true);
                if line.width <= (STAMP - 8.0) * scale {
                    let x = if end {
                        (body.x + body.width - INSET) * scale - line.width
                    } else {
                        (body.x + INSET) * scale
                    };
                    font.draw(
                        pixmap,
                        &line,
                        (x, y * scale + line.cap / 2.0),
                        palette.muted,
                        1.0,
                    );
                }
            }
        }
        let filled = bar.width() * fraction;
        block(
            pixmap,
            bar.x(),
            y - 1.5,
            bar.width(),
            3.0,
            palette.text.faded(0.18),
        );
        block(pixmap, bar.x(), y - 1.5, filled, 3.0, palette.action);
        block(
            pixmap,
            bar.x() + filled - 4.0,
            y - 4.0,
            8.0,
            8.0,
            palette.action,
        );
    }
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
    fn side_placement_moves_buttons_and_seek_targets_together() {
        let media = player();
        let size = (1280.0, 800.0);
        for (placement, x) in [(Placement::Left, 320.0), (Placement::Right, 960.0)] {
            let shown = layout(size, &media, placement).unwrap();
            assert_eq!(shown.body.x + shown.body.width / 2.0, x);
            for (control, rect) in shown.buttons {
                let point = (f64::from(rect.x() + 22.0), f64::from(rect.y() + 22.0));
                assert_eq!(hit(size, &media, placement, point), Some(control));
                assert_eq!(hit(size, &media, Placement::Center, point), None);
            }
            let (bar, progress) = shown.bar.unwrap();
            let point = (f64::from(x), f64::from(bar.y() + 12.0));
            assert_eq!(
                hit(size, &media, placement, point),
                Some(MediaControl::Seek {
                    at: progress.at,
                    to: Duration::from_secs(60),
                })
            );
        }
    }

    #[test]
    fn lock_media_only_targets_drawn_controls_and_seekable_tracks() {
        let mut media = player();
        let size = (1280.0, 720.0);
        let shown = layout(size, &media, Placement::Auto).unwrap();
        for (control, rect) in shown.buttons {
            assert_eq!(
                hit(
                    size,
                    &media,
                    Placement::Auto,
                    (f64::from(rect.x() + 22.0), f64::from(rect.y() + 22.0))
                ),
                Some(control)
            );
        }
        let (bar, progress) = shown.bar.unwrap();
        let point = (640.0, f64::from(bar.y() + 12.0));
        assert_eq!(
            hit(size, &media, Placement::Auto, point),
            Some(MediaControl::Seek {
                at: progress.at,
                to: Duration::from_secs(60)
            })
        );
        assert_eq!(
            hit(
                size,
                &media,
                Placement::Auto,
                (f64::from(bar.right()), point.1)
            ),
            None
        );
        media.details.as_mut().unwrap().progress = None;
        assert_eq!(hit(size, &media, Placement::Auto, point), None);
        media.details = None;
        assert_eq!(hit(size, &media, Placement::Auto, point), None);
        assert_eq!(
            hit(
                size,
                &media,
                Placement::Auto,
                (640.0, f64::from(column(size.1).player))
            ),
            Some(MediaControl::PlayPause)
        );
        assert_eq!(
            hit(
                size,
                &media,
                Placement::Auto,
                (f64::from(bar.left()), point.1)
            ),
            None
        );
        media.previous = false;
        assert_eq!(
            layout(size, &media, Placement::Auto).unwrap().buttons.len(),
            2
        );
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
            let bar = layout(size, &media, Placement::Auto).and_then(|layout| layout.bar);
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
        for size in [
            (800.0, 600.0),
            (320.0, 560.0),
            (640.0, 500.0),
            (260.0, 900.0),
        ] {
            let shown = layout(size, &media, Placement::Auto).unwrap();
            let detailed = size.0 >= 320.0 && size.1 >= 560.0;
            assert_eq!(shown.details.is_some(), detailed);
            assert_eq!(shown.bar.is_some(), detailed);
            let column = column(size.1);
            assert!(shown.body.y > column.date_top + 130.0);
            assert!(shown.body.y + shown.body.height < column.field_top - 48.0 - AVATAR);
            for (_, button) in shown.buttons {
                assert_eq!((button.width(), button.height()), (44.0, 44.0));
                if let Some((bar, _)) = shown.bar {
                    assert!(button.bottom() <= bar.top());
                }
            }
        }
        for size in [(640.0, 480.0), (128.0, 720.0)] {
            assert!(layout(size, &media, Placement::Auto).is_none());
            assert_eq!(hit(size, &media, Placement::Auto, (0.0, 0.0)), None);
        }
    }
}
