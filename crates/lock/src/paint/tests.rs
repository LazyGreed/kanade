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
        temperature: None,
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
            fallbacks: Vec::new(),
        },
    }
}

fn render(scene: &Scene, wallpaper: Option<&Pixmap>) -> Pixmap {
    render_frame(scene, wallpaper, Frame::default())
}

fn render_frame(scene: &Scene, wallpaper: Option<&Pixmap>, effects: Frame) -> Pixmap {
    render_subject(scene, wallpaper, effects, None)
}

fn render_subject(
    scene: &Scene,
    wallpaper: Option<&Pixmap>,
    effects: Frame,
    subject: Option<&tiny_skia::Mask>,
) -> Pixmap {
    let size = (640, 800);
    let prepared = picture::prepare(
        &scene.backdrop,
        wallpaper,
        size,
        1.0,
        scene.preferences.placement,
    )
    .unwrap();
    let bytes = include_bytes!("../../../../assets/fonts/OpenSauceOne-Regular.ttf");
    let regular = Font::new(&scene.fonts.regular, bytes.as_slice().into()).unwrap();
    let faces = Faces {
        medium: regular.clone(),
        semibold: regular.clone(),
        display: regular.clone(),
        regular,
        fallbacks: Vec::new(),
    };
    let look = Look {
        scene,
        effects,
        position: None,
        faces: Some(&faces),
        prepared: Some(&prepared),
        subject,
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
            let prepared = picture::prepare(
                &sample.backdrop,
                None,
                size,
                0.5,
                sample.preferences.placement,
            )
            .unwrap();
            let look = Look {
                scene: &sample,
                effects: Frame::default(),
                position: None,
                faces: Some(&faces),
                prepared: Some(&prepared),
                subject: None,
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

fn paper() -> (Palette, Color) {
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
    (palette, surface)
}

#[test]
fn clock_depth_and_backdrop_motion_keep_the_sign_in_area_opaque_and_still() {
    let (palette, surface) = paper();
    let mut sample = scene(palette, surface, surface);
    let field = 640 * 620 * 4;
    let player = 640 * 320 * 4;
    for layout in [
        ClockLayout::Classic,
        ClockLayout::Compact,
        ClockLayout::Stacked,
    ] {
        sample.preferences.clock_layout = layout;
        let plain = render(&sample, None);
        let depth = Frame {
            depth: true,
            ..Frame::default()
        };
        assert!(plain.data() == render_frame(&sample, None, depth).data());
        let mut mask = tiny_skia::Mask::new(640, 800).unwrap();
        for row in mask.data_mut().as_chunks_mut::<640>().0 {
            row[..320].fill(255);
        }
        let layered = render_subject(&sample, None, depth, Some(&mask));
        assert!(plain.data()[player..] == layered.data()[player..]);
        let mut hidden = 0;
        for (i, (a, b)) in plain.pixels().iter().zip(layered.pixels()).enumerate() {
            if a != b {
                assert!(i % 640 < 320);
                let y = i / 640;
                let in_lower_digits = match layout {
                    ClockLayout::Classic => (200..245).contains(&y),
                    ClockLayout::Compact => (145..170).contains(&y),
                    ClockLayout::Stacked => (173..199).contains(&y) || (226..251).contains(&y),
                };
                assert!(in_lower_digits, "{layout:?} at y={y}");
                assert_eq!(*b, plain.pixel(0, 0).unwrap());
                hidden += 1;
            }
        }
        assert!(hidden > 0);
        assert!(
            plain.data() == render_subject(&sample, None, Frame::default(), Some(&mask)).data()
        );
    }
    for wallpaper in [None, Pixmap::new(1, 1)] {
        let draw = |phase| {
            render_frame(
                &sample,
                wallpaper.as_ref(),
                Frame {
                    phase: Some(phase),
                    ..Frame::default()
                },
            )
        };
        let start = draw(0.0);
        let later = draw(TAU / 4.0);
        assert!(start.data() != later.data());
        assert!(start.data()[field..] == later.data()[field..]);
        assert!(later.pixels().iter().all(|p| p.alpha() == 255));
    }
}

#[test]
fn refusal_motion_settles_within_the_field_margin() {
    assert_eq!(shaken(0.0), Some(0.0));
    assert!(shaken(0.045).unwrap() > shaken(0.225).unwrap());
    for ms in 0..360 {
        assert!(shaken(ms as f32 / 1000.0).unwrap().abs() <= SHAKE);
    }
    assert_eq!(shaken(0.36), None);
}

#[test]
fn live_bands_leave_controls_unchanged_and_vanish_on_pause() {
    let (palette, surface) = paper();
    let mut sample = scene(palette, surface, surface);
    let size = (640.0, 800.0);
    let draw = |s: &Scene, bars| {
        render_frame(
            s,
            None,
            Frame {
                bars,
                ..Frame::default()
            },
        )
    };
    assert!(player::spectrum_visible(size, &sample));
    assert!(!player::spectrum_visible((640.0, 400.0), &sample));
    let quiet = draw(&sample, None);
    let bass = draw(&sample, Some([100, 0, 0, 0]));
    let high = draw(&sample, Some([0, 0, 0, 100]));
    assert!(quiet.data() != bass.data());
    assert!(bass.data() != high.data());
    for y in 352..408 {
        for x in 240..400 {
            assert_eq!(quiet.pixel(x, y), bass.pixel(x, y));
        }
    }
    sample.media.as_mut().unwrap().playing = false;
    assert!(!player::spectrum_visible(size, &sample));
    assert!(draw(&sample, None).data() == draw(&sample, Some([80; 4])).data());
    sample.media = None;
    assert!(!player::spectrum_visible(size, &sample));
}

#[test]
fn narrow_corner_omits_widgets_that_would_clip() {
    let (palette, surface) = paper();
    let (_, faces) = crate::preview::embedded_faces().unwrap();
    let mut sample = scene(palette, surface, surface);
    sample.preferences.weather = true;
    sample.temperature = Some("-17°".into());
    for scale in [1.0, 1.5, 2.0] {
        let mut frame = Pixmap::new((56.0 * scale) as u32, (48.0 * scale) as u32).unwrap();
        corner(&mut frame, Some(&faces), &sample, 56.0, scale);
        assert!(frame.data().iter().all(|&byte| byte == 0));
    }
}

#[test]
fn compact_password_hint_leaves_the_layout_and_caps_lock_clear() {
    let (palette, surface) = paper();
    let (_, faces) = crate::preview::embedded_faces().unwrap();
    let mut sample = scene(palette, surface, surface);
    sample.layout = "日本語入力".into();
    for width in [200, 640] {
        let look = Look {
            scene: &sample,
            effects: Frame::default(),
            position: None,
            faces: Some(&faces),
            prepared: None,
            subject: None,
            face: None,
            field: Field {
                typed: 0,
                caps_lock: true,
            },
            shaken: 0.0,
            size: (width as f32, 800.0),
            scale: 1.0,
        };
        let body = field(&look);
        let mut frame = Pixmap::new(width, 800).unwrap();
        typed(&mut frame, &look, body);
        let right = (body.x + body.width - HEIGHT / 2.0) as u32;
        let layout = right - 22;
        let ink = |cols: std::ops::Range<u32>| {
            (body.y as u32..(body.y + HEIGHT) as u32).any(|y| {
                cols.clone()
                    .any(|x| frame.pixel(x, y).unwrap().alpha() != 0)
            })
        };
        assert_eq!(ink(0..layout - LAYOUT_ROOM as u32), width == 640);
        assert!(ink(layout - LAYOUT_ROOM as u32..layout));
        assert!(ink(right - 16..right));
    }
}

#[test]
fn finish_and_shape_control_plates_while_the_avatar_stays_round() {
    let (palette, surface) = paper();
    let mut sample = scene(palette, surface, surface);
    sample.backdrop = Backdrop::Solid(surface);
    for finish in [Finish::Mono, Finish::Paper, Finish::Blur] {
        sample.palette.finish = finish;
        for radius in [None, Some(0), Some(10), Some(u8::MAX)] {
            sample.preferences.radius = radius;
            let frame = render(&sample, None);
            let matches = |x, y, ink: Color| {
                frame.pixel(x, y).unwrap() == ink.skia().to_color_u8().premultiply()
            };
            let square = radius == Some(0) || (radius.is_none() && finish == Finish::Paper);
            assert_eq!(matches(242, 354, palette.plate), square);
            assert_eq!(matches(302, 362, palette.action), square);
            assert_eq!(matches(178, 650, palette.plate), radius == Some(0));
            assert!(!matches(284, 526, palette.plate));
            assert!(matches(242, 671, palette.action));
        }
    }
}

#[test]
fn paper_frame_uses_the_plate_ink_and_action_even_when_wallpaper_decode_fails() {
    let (palette, surface) = paper();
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
    assert_eq!(pixel(230, 346), surface);
    assert_eq!(pixel(250, 380), palette.plate);
    // First password dot, caret and pause button.
    assert_eq!(pixel(202, 671), palette.text);
    assert_eq!(pixel(242, 671), palette.action);
    assert_eq!(pixel(320, 380), palette.action);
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
        assert_eq!(pixel(166, 640), background);
        assert_eq!(pixel(185, 671), plate);
        assert_eq!(pixel(120, 334), background);
        assert_eq!(pixel(139, 380), plate);
        assert_eq!(pixel(165, 380), Color::rgba(255, 0, 0, 255));
    }

    let mut hidden = scene.clone();
    hidden.preferences.avatar = false;
    let without_avatar = pixels(render(&hidden, None));
    assert_eq!(without_avatar(320, 562), surface);
    assert_eq!(without_avatar(202, 633), palette.text);
    assert_eq!(without_avatar(242, 633), palette.action);
    assert!((670..690).any(|y| (240..400).any(|x| without_avatar(x, y) == palette.critical)));
    hidden.status.clear();
    let ready = pixels(render(&hidden, None));
    assert_eq!(ready(242, 633), palette.action);
    assert_eq!(ready(320, 680), surface);

    let mut black = Pixmap::new(1, 1).unwrap();
    black.fill(tiny_skia::Color::BLACK);
    let frame = render(&scene, Some(&black));
    assert_eq!(frame.pixel(0, 400).unwrap().red(), 0);
    let corner = frame.pixel(580, 16).unwrap().red();
    assert!(corner >= 160);
    let mut empty = scene;
    empty.preferences.battery = false;
    empty.waiting = 0;
    let frame = render(&empty, Some(&black));
    assert!(frame.pixel(580, 16).unwrap().red() < corner);
}

#[test]
fn account_ink_preserves_uniform_art_and_shades_only_busy_backgrounds() {
    let mut image = Pixmap::new(400, 200).unwrap();
    for (surface, expected) in [(tiny_skia::Color::BLACK, 255), (tiny_skia::Color::WHITE, 0)] {
        image.fill(surface);
        let original = image.clone();
        assert_eq!(name_ink(&mut image, 200.0, 100.0, 80.0, 1.0).red, expected);
        assert!(image.data() == original.data());
    }
    image.pixels_mut()[100 * 400 + 200] = tiny_skia::Color::BLACK.to_color_u8().premultiply();
    assert_eq!(name_ink(&mut image, 200.0, 100.0, 80.0, 1.0).red, 255);
    assert!(image.pixel(201, 100).unwrap().red() < 118);
    assert_eq!(image.pixel(0, 100).unwrap().red(), 255);
}

#[test]
fn uniform_clock_background_uses_contrasting_ink_without_a_halo() {
    let mut image = Pixmap::new(640, 800).unwrap();
    for (background, expected) in [
        (tiny_skia::Color::BLACK, 255),
        (tiny_skia::Color::WHITE, 0),
        (tiny_skia::Color::from_rgba8(167, 186, 198, 255), 0),
    ] {
        for tone in [0, 255] {
            image.fill(background);
            let original = image.clone();
            scrim(
                &mut image,
                Color::rgba(tone, tone, tone, 160),
                1.0,
                Placement::Auto,
            );
            assert!(image.data() == original.data());
            assert_eq!(clock_ink(&image, 320.0, 180.0).red, expected);
        }
    }
}

#[test]
fn wallpaper_fades_follow_the_clock_without_banding_the_landscape() {
    for (placement, x) in [
        (Placement::Left, 480),
        (Placement::Auto, 960),
        (Placement::Right, 1440),
    ] {
        for scale in [0.5, 1.0] {
            let mut image = Pixmap::new((1920.0 * scale) as u32, (1080.0 * scale) as u32).unwrap();
            image.fill(tiny_skia::Color::BLACK);
            // A bright detail away from the center still needs protection.
            let detail = (270.0 * scale) as usize * image.width() as usize
                + ((x + 110) as f32 * scale) as usize;
            image.pixels_mut()[detail] = tiny_skia::Color::WHITE.to_color_u8().premultiply();
            scrim(
                &mut image,
                Color::rgba(255, 255, 255, 160),
                scale,
                placement,
            );
            assert_eq!(clock_ink(&image, x as f32 * scale, 284.0 * scale).red, 0);
            let red = |x: i32, y: i32| {
                image
                    .pixel((x as f32 * scale) as u32, (y as f32 * scale) as u32)
                    .unwrap()
                    .red()
            };
            for y in [216, 320] {
                assert_eq!(red(x, y), 160);
                let direction = if x > 960 { -1 } else { 1 };
                let edge = red(x + direction * 300, y);
                assert!((1..160).contains(&edge));
                assert_eq!(red(x + direction * 540, y), 0);
            }
            assert_eq!(red(x, 540), 0);
            assert_eq!(red(x, 798), 0);
            assert_eq!(red(x, 0), 0);
            assert_eq!(red(x, 1079), 0);
        }
    }
}
