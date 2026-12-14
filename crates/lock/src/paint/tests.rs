use super::*;
use crate::{FontFile, Fonts, Image, Media};

fn scene(palette: Palette, otherwise: Color, scrim: Color) -> Scene {
    Scene {
        preferences: Default::default(),
        palette,
        backdrop: Backdrop::Wallpaper {
            image: Image {
                path: Default::default(),
                modified: None,
            },
            blurred: false,
            shade: Color::rgba(0, 0, 0, 30),
            scrim,
            otherwise,
        },
        date: "Monday, 1 January".into(),
        time: "12:34".into(),
        name: "Alex".into(),
        face: None,
        status: "Wrong password".into(),
        critical: true,
        refused: 0,
        layout: "US".into(),
        battery: Some(Battery {
            percent: 78,
            charging: false,
        }),
        waiting: 3,
        media: Some(Media {
            playing: true,
            previous: true,
            next: true,
            play_pause: true,
            details: None,
        }),
        fonts: Fonts {
            regular: FontFile::default(),
            medium: FontFile::default(),
            semibold: FontFile::default(),
            display: FontFile::default(),
            fallback: None,
        },
    }
}

fn render(scene: &Scene, wallpaper: Option<&Pixmap>) -> Pixmap {
    let size = (640, 800);
    let prepared = picture::prepare(&scene.backdrop, wallpaper, size, 1.0).unwrap();
    let bytes = include_bytes!("../../../../assets/fonts/OpenSauceOne-Regular.ttf");
    let regular = Font::new(&scene.fonts.regular, bytes.as_slice().into()).unwrap();
    let faces = Faces {
        medium: regular.clone(),
        semibold: regular.clone(),
        display: regular.clone(),
        regular,
        fallback: None,
    };
    let look = Look {
        scene,
        position: None,
        faces: Some(&faces),
        prepared: Some(&prepared),
        face: None,
        field: Field {
            typed: 4,
            caps_lock: true,
        },
        shaken: 0.0,
        size: (size.0 as f32, size.1 as f32),
        scale: 1.0,
    };
    let mut frame = paint(&look, size).unwrap();
    draw_caret(&mut frame, &look, caret(&look).unwrap());
    frame
}

#[test]
fn lock_preview_matches_the_prepared_lock_frame() {
    let (fonts, faces) = crate::preview::embedded_faces().unwrap();
    let light = Color::rgba(247, 247, 242, 255);
    let dark = Color::rgba(23, 25, 27, 255);
    for (surface, text) in [(light, dark), (dark, light)] {
        for finish in [Finish::Mono, Finish::Paper, Finish::Blur] {
            let palette = Palette {
                finish,
                text,
                muted: text,
                critical: text,
                plate: surface.faded(if finish == Finish::Blur { 0.77 } else { 1.0 }),
                rim: text,
                action: text,
                on_action: surface,
            };
            let mut sample = scene(palette, surface, surface);
            sample.backdrop = Backdrop::Solid(surface);
            sample.fonts = fonts.clone();
            sample.status.clear();
            sample.critical = false;
            let size = (640, 400);
            let prepared = picture::prepare(&sample.backdrop, None, size, 0.5).unwrap();
            let look = Look {
                scene: &sample,
                position: None,
                faces: Some(&faces),
                prepared: Some(&prepared),
                face: None,
                field: Field {
                    typed: 0,
                    caps_lock: false,
                },
                shaken: 0.0,
                size: (1280.0, 800.0),
                scale: 0.5,
            };
            let expected = paint(&look, size).unwrap();
            let preview = crate::preview(palette, surface, sample.preferences, size).unwrap();
            assert!(preview.rgba == expected.data(), "{finish:?} {surface:?}");
        }
    }
}

#[test]
fn paper_frame_uses_the_plate_ink_and_action_even_when_wallpaper_decode_fails() {
    let surface = Color::rgba(247, 247, 242, 255);
    let palette = Palette {
        finish: Finish::Paper,
        text: Color::rgba(23, 25, 27, 255),
        muted: Color::rgba(101, 106, 103, 255),
        critical: Color::rgba(179, 38, 30, 255),
        plate: Color::rgba(239, 239, 232, 255),
        rim: Color::rgba(220, 221, 213, 255),
        action: Color::rgba(72, 91, 255, 255),
        on_action: surface,
    };
    let scene = scene(palette, surface, Color::rgba(255, 255, 255, 160));
    let frame = render(&scene, None);
    let pixels = |frame: Pixmap| {
        move |x, y| {
            let p = frame.pixel(x, y).unwrap();
            Color::rgba(p.red(), p.green(), p.blue(), p.alpha())
        }
    };
    let pixel = pixels(frame);
    assert_eq!(pixel(0, 0), surface);
    assert_eq!(pixel(232, 370), surface);
    assert_eq!(pixel(235, 395), palette.plate);
    // First password dot, caret and pause button.
    assert_eq!(pixel(221, 678), palette.text);
    assert_eq!(pixel(261, 678), palette.action);
    assert_eq!(pixel(320, 395), palette.action);
    assert!((712..740).any(|y| (240..400).any(|x| pixel(x, y) == palette.critical)));

    for (background, plate) in [
        (surface, palette.plate),
        (Color::rgba(23, 25, 27, 255), Color::rgba(40, 42, 44, 255)),
    ] {
        let mut detailed = scene.clone();
        detailed.palette.plate = plate;
        detailed.backdrop = Backdrop::Solid(background);
        detailed.media.as_mut().unwrap().details = Some(crate::Details {
            title: String::new(),
            artist: String::new(),
            cover: Some(std::sync::Arc::new(picture::Picture {
                width: 1,
                height: 1,
                rgba: vec![255, 0, 0, 255],
            })),
            progress: None,
        });
        let pixel = pixels(render(&detailed, None));
        assert_eq!(pixel(202, 662), background);
        assert_eq!(pixel(205, 678), plate);
        assert_eq!(pixel(146, 332), background);
        assert_eq!(pixel(161, 345), plate);
        assert_eq!(pixel(184, 368), Color::rgba(255, 0, 0, 255));
    }

    let mut black = Pixmap::new(1, 1).unwrap();
    black.fill(tiny_skia::Color::BLACK);
    let frame = render(&scene, Some(&black));
    // Even a black wallpaper is lifted behind the clock and name, but stays sharp in the middle.
    for y in [100, 630] {
        assert_eq!(frame.pixel(0, y).unwrap().red(), 160);
    }
    assert_eq!(frame.pixel(0, 400).unwrap().red(), 0);
}
