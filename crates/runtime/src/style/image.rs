use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::graphics::Area;
use crate::graphics::image::{self, Bitmap, ImageState};

pub struct Image {
    pub(crate) path: PathBuf,
    pub(crate) fit: Fit,

    // the size it is shrunk to cover when decoded, none keeps every pixel
    pub(crate) thumbnail: Option<(u32, u32)>,

    // pixels a caller already decoded, drawn as they are and no file read
    pub(crate) picture: Option<Picture>,
}

pub(crate) enum Picture {
    Still(Arc<Bitmap>),
    Transition(Transition),
}

#[derive(Clone)]
pub(crate) struct Transition {
    pub from: Arc<Bitmap>,
    pub to: Arc<Bitmap>,
    pub effect: Effect,
    pub progress: f32,
    pub origin: (f32, f32),
}

#[derive(Clone, Copy)]
pub(crate) enum Effect {
    Fade = 0,
    Contagion = 1,
    Outline = 2,
    Ripple = 3,
    Liquid = 4,
    Ink = 5,
    Pixelate = 6,
    Burn = 7,
    Depth = 8,
    Wipe = 9,
    Grow = 10,
    Outer = 11,
    Simple = 12,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    // fills the rectangle exactly, bending the image's shape to match
    Stretch,

    // fills the whole rectangle, cutting off what spills past the edges
    Cover,

    // shows the whole image, leaving the rest of the rectangle uncovered
    Contain,
}

impl Image {
    pub fn cover(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            fit: Fit::Cover,
            thumbnail: None,
            picture: None,
        }
    }

    pub fn contain(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            fit: Fit::Contain,
            thumbnail: None,
            picture: None,
        }
    }

    pub fn stretch(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            fit: Fit::Stretch,
            thumbnail: None,
            picture: None,
        }
    }

    /*
     * pixels the caller decoded itself, drawn at once with no file to read: a
     * picture whose frames arrive one at a time hands over each as it comes
     */
    pub fn bitmap(picture: Arc<Bitmap>) -> Self {
        Self {
            path: PathBuf::new(),
            fit: Fit::Cover,
            thumbnail: None,
            picture: Some(Picture::Still(picture)),
        }
    }

    /// Cover the box with two bitmaps. Progress and the top-left-relative origin
    /// are normalized. Unknown effects crossfade.
    pub fn transition(
        from: Arc<Bitmap>,
        to: Arc<Bitmap>,
        kind: &str,
        progress: f32,
        origin: (f32, f32),
    ) -> Self {
        if progress.is_nan() || progress <= 0.0 {
            return Self::bitmap(from);
        }
        if progress >= 1.0 {
            return Self::bitmap(to);
        }
        let effect = match kind {
            "contagion" => Effect::Contagion,
            "outline" => Effect::Outline,
            "ripple" => Effect::Ripple,
            "liquid" => Effect::Liquid,
            "ink" => Effect::Ink,
            "pixelate" => Effect::Pixelate,
            "burn" => Effect::Burn,
            "depth" => Effect::Depth,
            "wipe" => Effect::Wipe,
            "grow" => Effect::Grow,
            "outer" => Effect::Outer,
            "simple" => Effect::Simple,
            _ => Effect::Fade,
        };
        let unit = |v: f32| if v.is_nan() { 0.5 } else { v.clamp(0.0, 1.0) };
        Self {
            path: PathBuf::new(),
            fit: Fit::Cover,
            thumbnail: None,
            picture: Some(Picture::Transition(Transition {
                from,
                to,
                effect,
                progress,
                origin: (unit(origin.0), unit(origin.1)),
            })),
        }
    }

    /// Pixels the caller decoded itself, scaled to fit wholly inside its box.
    pub fn contain_bitmap(picture: Arc<Bitmap>) -> Self {
        Self {
            path: PathBuf::new(),
            fit: Fit::Contain,
            thumbnail: None,
            picture: Some(Picture::Still(picture)),
        }
    }

    /*
     * keeps a small copy big enough to cover width by height, for pictures
     * shown far smaller than their file, like a list of wallpapers
     */
    pub fn thumbnail(mut self, width: u32, height: u32) -> Self {
        self.thumbnail = Some((width, height));

        self
    }

    /*
     * starts decoding the file if nothing asked for it yet, and says whether
     * it is ready to draw; a file that can't be read never becomes ready
     */
    pub fn loaded(path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();

        image::load(path, None).is_some()
    }

    /*
     * how the copy this draws stands, starting its decode if nothing asked for it yet, so a
     * picture still loading or unreadable can show something in its place; a window that reads
     * one loading is drawn again once it is done
     */
    pub fn state(&self) -> ImageState {
        if self.picture.is_some() {
            return ImageState::Ready;
        }

        image::state(&self.path, self.thumbnail)
    }
}

impl Fit {
    pub fn place(self, area: Area, image_width: f32, image_height: f32) -> Area {
        let horizontal_scale = area.width / image_width;
        let vertical_scale = area.height / image_height;

        let scale = match self {
            Fit::Stretch => return area,
            Fit::Cover => f32::max(horizontal_scale, vertical_scale),
            Fit::Contain => f32::min(horizontal_scale, vertical_scale),
        };

        let width = image_width * scale;
        let height = image_height * scale;

        let x = area.x + (area.width - width) / 2.0;
        let y = area.y + (area.height - height) / 2.0;

        Area::new(x, y, width, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EFFECTS: &[(&str, u8)] = &[
        ("contagion", 1),
        ("outline", 2),
        ("ripple", 3),
        ("liquid", 4),
        ("ink", 5),
        ("pixelate", 6),
        ("burn", 7),
        ("depth", 8),
        ("wipe", 9),
        ("grow", 10),
        ("outer", 11),
        ("simple", 12),
        ("fade", 0),
        ("unknown", 0),
    ];

    #[test]
    fn transition_endpoints_draw_the_original_bitmaps_directly() {
        let from = Arc::new(Bitmap::empty());
        let to = Arc::new(Bitmap::empty());
        for &(kind, _) in EFFECTS {
            for (t, expected) in [
                (f32::NAN, &from),
                (-1.0, &from),
                (0.0, &from),
                (1.0, &to),
                (2.0, &to),
            ] {
                let image = Image::transition(from.clone(), to.clone(), kind, t, (0.5, 0.5));
                assert_eq!(image.fit, Fit::Cover);
                assert!(
                    matches!(image.picture, Some(Picture::Still(value)) if Arc::ptr_eq(&value, expected))
                );
            }
        }
    }

    #[test]
    fn transition_params_are_ready_for_the_gpu() {
        for &(kind, code) in EFFECTS {
            let image = Image::transition(
                Arc::new(Bitmap::empty()),
                Arc::new(Bitmap::empty()),
                kind,
                0.4,
                (1.3, f32::NAN),
            );
            assert_eq!(image.state(), ImageState::Ready);
            let Some(Picture::Transition(frame)) = image.picture else {
                panic!("missing transition")
            };
            assert_eq!(frame.effect as u8, code);
            assert_eq!(frame.origin, (1.0, 0.5));
            assert_eq!(frame.progress, 0.4);
        }
    }
}
