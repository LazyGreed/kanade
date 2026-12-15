use crate::paint::{self, Faces, Field, Look};
use crate::text::Font;
use crate::{
    Backdrop, Battery, Color, FontFile, Fonts, Media, Palette, Picture, Preferences, Scene,
};

/// Draw a synthetic lock screen at 800 logical pixels tall with the caret blinked off.
/// Returns straight RGBA at the requested physical size (1–4096 per side). No session or user files are read.
pub fn preview(
    palette: Palette,
    surface: Color,
    preferences: Preferences,
    (width, height): (u32, u32),
) -> Option<Picture> {
    palette.preview(
        Backdrop::Solid(surface),
        preferences,
        Some(Media {
            playing: true,
            previous: true,
            play_pause: true,
            next: true,
            details: None,
        }),
        (width, height),
    )
}

impl Palette {
    /// Preview a sample account. Wallpaper paths are ignored and replaced with generated hills.
    pub fn preview(
        self,
        backdrop: Backdrop,
        preferences: Preferences,
        media: Option<Media>,
        (width, height): (u32, u32),
    ) -> Option<Picture> {
        self.preview_with_effects(
            backdrop,
            preferences,
            media,
            (width, height),
            crate::Effects::default(),
        )
    }

    /// A fixed frame and sample levels keep the miniature cacheable without audio capture.
    pub fn preview_with_effects(
        self,
        backdrop: Backdrop,
        preferences: Preferences,
        media: Option<Media>,
        (width, height): (u32, u32),
        effects: crate::Effects,
    ) -> Option<Picture> {
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return None;
        }
        let (fonts, faces) = embedded_faces()?;
        let scale = height as f32 / 800.0;
        let mut subject = None;
        let prepared = match &backdrop {
            Backdrop::Solid(_) => None,
            Backdrop::Wallpaper { otherwise, .. } => {
                let mut hills = tiny_skia::Pixmap::new(240, 150)?;
                hills.fill(otherwise.skia());
                let mut mask = tiny_skia::Pixmap::new(240, 150)?;
                for (x, y, radius, ink) in [
                    (183., 103., 76., self.muted),
                    (43., 103., 75., self.action),
                    (130., 65., 39., self.action),
                ] {
                    let path = tiny_skia::PathBuilder::from_circle(x, y, radius)?;
                    let mut paint = tiny_skia::Paint::default();
                    mask.fill_path(
                        &path,
                        &paint,
                        tiny_skia::FillRule::Winding,
                        tiny_skia::Transform::identity(),
                        None,
                    );
                    paint.set_color(ink.faded(0.45).skia());
                    hills.fill_path(
                        &path,
                        &paint,
                        tiny_skia::FillRule::Winding,
                        tiny_skia::Transform::identity(),
                        None,
                    );
                }
                if effects.depth {
                    subject = crate::picture::subject(
                        &hills,
                        &Picture {
                            width: mask.width(),
                            height: mask.height(),
                            rgba: mask.take(),
                        },
                        (width, height),
                    );
                }
                Some(crate::picture::prepare(
                    &backdrop,
                    Some(&hills),
                    (width, height),
                    scale,
                    preferences.placement,
                )?)
            }
        };
        let scene = Scene {
            preferences,
            backdrop,
            date: "Monday, 1 January".into(),
            time: "12:34".into(),
            name: "Alex".into(),
            face: None,
            status: String::new(),
            critical: false,
            refused: 0,
            layout: "US".into(),
            battery: Some(Battery {
                percent: 78,
                charging: false,
            }),
            temperature: preferences.weather.then(|| "21°".into()),
            waiting: 3,
            media,
            palette: self,
            fonts,
        };
        let look = Look {
            scene: &scene,
            effects: paint::Frame {
                depth: effects.depth,
                phase: effects.animated.then_some(0.0),
                bars: effects.spectrum.then_some([36, 90, 64, 24]),
            },
            position: None,
            faces: Some(&faces),
            prepared: prepared.as_ref(),
            subject: subject.as_ref(),
            face: None,
            field: Field {
                typed: 0,
                caps_lock: false,
            },
            shaken: 0.0,
            size: (width as f32 / scale, 800.0),
            scale,
        };
        let frame = paint::paint(&look, (width, height))?;
        let mut rgba = frame.take();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            let alpha = u16::from(pixel[3]);
            if alpha != 255 {
                for channel in &mut pixel[..3] {
                    *channel = (u16::from(*channel) * 255 + alpha / 2)
                        .checked_div(alpha)
                        .unwrap_or(0) as u8;
                }
            }
        }
        Some(Picture {
            width,
            height,
            rgba,
        })
    }
}

pub(crate) fn embedded_faces() -> Option<(Fonts, Faces)> {
    let embedded = |bytes: &'static [u8], weight| FontFile {
        bytes: Some(bytes),
        weight,
        ..Default::default()
    };
    let semibold = embedded(
        include_bytes!("../../../assets/fonts/OpenSauceOne-SemiBold.ttf"),
        600.0,
    );
    let fonts = Fonts {
        regular: embedded(
            include_bytes!("../../../assets/fonts/OpenSauceOne-Regular.ttf"),
            400.0,
        ),
        medium: embedded(
            include_bytes!("../../../assets/fonts/OpenSauceOne-Medium.ttf"),
            500.0,
        ),
        display: semibold.clone(),
        semibold,
        fallbacks: Vec::new(),
    };
    let read = |file: &FontFile| Font::new(file, file.bytes?.into());
    let semibold = read(&fonts.semibold)?;
    let faces = Faces {
        regular: read(&fonts.regular)?,
        medium: read(&fonts.medium)?,
        display: semibold.clone(),
        semibold,
        fallbacks: Vec::new(),
    };
    Some((fonts, faces))
}
