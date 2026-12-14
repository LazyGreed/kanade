//! What each output's lock screen shows, as `kanade-lock` draws it: fonts, face and wallpaper.

use std::cell::OnceCell;
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use fontconfig::{CharSet, FC_FAMILY, FC_WEIGHT, Fontconfig, Pattern};
use kanade_lock::{Backdrop, FontFile, Fonts, Image, Locker, Palette, Picture, Scene};
use kanade_runtime::{Color, LayerWindow, Monitor, Monitors, Rectangle};
use kanade_runtime::{MutexExt, service::Service};

use crate::clock::Note;
use crate::look::{Corners, Finish, LockBackdrop, LockMedia, Tone};
use crate::sources::battery::BatteryLevel;
use crate::sources::notifications::Notifications;
use crate::sources::playback::{Keys, NowPlaying, Remote};
use crate::sources::wallpaper;
use crate::{clock, config, theme};

use super::keyboard::Keyboard;
use super::who::Who;
use super::{Said, Status, locker};

/*
 * give `kanade-lock` each monitor's scene through a hidden window, even while unlocked, so locking
 * has a first frame ready; refresh it when its inputs change, including each minute
 */
pub fn scene(monitor: &Monitor) -> LayerWindow {
    if let Ok(locker) = locker() {
        locker.scene(&monitor.name, scened(monitor));
    }

    LayerWindow::new()
        .width(1.0)
        .height(1.0)
        .visible(false)
        .namespace("kanade-lock")
        .child(Rectangle::new().width(0.0).height(0.0))
}

// the scene of every output as it stands, for a lock about to be asked for
pub(super) fn hand(locker: &Locker) {
    for monitor in Monitors::read().all() {
        locker.scene(&monitor.name, scened(monitor));
    }
}

fn scened(monitor: &Monitor) -> Scene {
    let _scope = theme::Output::enter(&monitor.name);
    let config = config::on(&monitor.name);
    let backdrop = config.lock_backdrop;

    // reading subscribes the scene to the wallpaper awww shows
    let wallpaper = (backdrop != LockBackdrop::Solid)
        .then(|| wallpaper::Shown::read().on(&monitor.name).cloned())
        .flatten();

    let roles = theme::island();
    let appearance = &config.appearance;

    let backdrop = background(
        backdrop,
        appearance.tone,
        roles,
        wallpaper.map(|wall| (Image::new(wall.path), wall.light)),
    );

    // reading subscribes the scene to what it says and who is signed in
    let said = Said::read().clone();
    let who = Who::read().clone();

    // what PAM said, ahead of the status: a prompt for the next secret, a prompt to touch a
    // reader, or why it refused
    let (status, critical) = match (&said.prompt, &said.note) {
        (Some(prompt), _) if !prompt.is_empty() => (prompt.as_str(), false),
        (Some(_), _) => ("Enter your password", false),
        (None, Some(Note::Info(text))) => (text.as_str(), false),
        (None, Some(Note::Error(text))) => (text.as_str(), true),
        (None, None) => match said.status {
            Status::None => ("", false),
            Status::Checking => ("Checking…", false),
            Status::Sleeping => ("Locked for sleep", false),
            Status::Again => ("Enter your password again", false),
            Status::Wrong => ("Wrong password", true),
        },
    };

    // reading subscribes the scene to the layout in use
    let layout = Keyboard::read().label.clone();

    // the battery, and how many notifications wait: numbers only, never a notification's words
    let battery = {
        let level = BatteryLevel::read();
        level.percent.map(|percent| kanade_lock::Battery {
            percent,
            charging: level.charging,
        })
    };
    let waiting = Notifications::read().list().len();

    let media = player(
        config.lock_media,
        || Remote::read().keys,
        || NowPlaying::read().0.clone(),
    );

    // the date and status are English, in the face
    let fonts = fonts_for(&who.name);

    // the clock is read, and with it the minute timer armed, only while a lock shows it
    let (date, time) = if said.locked {
        (
            clock::today().format("%A, %-d %B").to_string(),
            clock::now(config.clock),
        )
    } else {
        Default::default()
    };

    Scene {
        preferences: preferences(&config),
        backdrop,
        date,
        time,
        name: who.name,
        face: who.face.filter(|_| config.lock_avatar).map(Image::new),
        status: String::from(status),
        critical,
        refused: said.wrong,
        layout,
        battery,
        waiting,
        media,
        palette: palette(appearance.finish, appearance.tone, roles),
        fonts,
    }
}

fn background(
    mode: LockBackdrop,
    tone: Tone,
    roles: theme::ThemeRoles,
    wallpaper: Option<(Image, Option<f32>)>,
) -> Backdrop {
    match wallpaper {
        Some((image, light)) => Backdrop::Wallpaper {
            image,
            blurred: mode == LockBackdrop::Blurred,
            shade: color(theme::lock_shade(light, mode == LockBackdrop::Dimmed)),
            scrim: color(theme::lock_scrim(tone)),
            otherwise: color(roles.surface),
        },
        None => Backdrop::Solid(color(roles.surface)),
    }
}

fn preferences(config: &config::Config) -> kanade_lock::Preferences {
    kanade_lock::Preferences {
        clock_px: config.lock_clock_size.clamp(64, 112) as u8,
        avatar: config.lock_avatar,
        radius: match config.appearance.shape {
            Corners::Finish | Corners::Rounded => None,
            Corners::Balanced => Some(10),
            Corners::Square => Some(0),
        },
    }
}

pub(crate) fn preview(
    config: &config::Config,
    roles: theme::ThemeRoles,
    size: (u32, u32),
) -> Option<Picture> {
    let a = &config.appearance;
    let wallpaper = (config.lock_backdrop != LockBackdrop::Solid).then(|| {
        (
            Image {
                path: PathBuf::new(),
                modified: None,
            },
            None,
        )
    });
    let backdrop = background(config.lock_backdrop, a.tone, roles, wallpaper);
    let media = (config.lock_media != LockMedia::Off).then(|| kanade_lock::Media {
        playing: true,
        previous: true,
        play_pause: true,
        next: true,
        details: (config.lock_media == LockMedia::Details).then(|| kanade_lock::Details {
            title: "Daybreak".into(),
            artist: "Sample Artist".into(),
            cover: None,
            progress: None,
        }),
    });
    palette(a.finish, a.tone, roles).preview(backdrop, preferences(config), media, size)
}

fn palette(finish: Finish, tone: Tone, roles: theme::ThemeRoles) -> Palette {
    use kanade_lock::Finish as Material;
    let (finish, action, on_action) = match finish {
        Finish::Mono => (
            Material::Mono,
            theme::WIDGET_ACTION.0,
            theme::WIDGET_ACTION.1,
        ),
        Finish::Paper => (Material::Paper, roles.primary, roles.on_primary),
        Finish::Blur => (Material::Blur, roles.primary, roles.on_primary),
    };
    let mut critical = theme::Palette::notebook(tone).critical;
    let mut plate = color(roles.surface_container);
    if finish == Material::Blur {
        plate.alpha = 196;
        // Keep errors readable on translucent plates over the opposite wallpaper extreme.
        critical = theme::mix(critical, roles.on_surface, 0.24);
    }
    Palette {
        finish,
        text: color(roles.on_surface),
        muted: color(roles.on_surface_variant),
        critical: color(critical),
        plate,
        rim: color(roles.outline),
        action: color(action),
        on_action: color(on_action),
    }
}

#[test]
fn lock_preview_draws_the_clock_player_avatar_and_empty_field() {
    use kanade_lock::Preferences;
    let pixel = |frame: &Picture, x: usize, y: usize| {
        let i = (y * frame.width as usize + x) * 4;
        kanade_lock::Color::rgba(
            frame.rgba[i],
            frame.rgba[i + 1],
            frame.rgba[i + 2],
            frame.rgba[i + 3],
        )
    };
    for tone in [Tone::Light, Tone::Dark] {
        let tinted = match tone {
            Tone::Light => theme::tint::paper(theme::tint::NEUTRAL),
            Tone::Dark => theme::tint::roles(theme::tint::NEUTRAL),
        };
        for (finish, roles) in [
            (Finish::Mono, theme::widget(tone, |_| None)),
            (Finish::Paper, theme::Palette::notebook(tone).shell()),
            (Finish::Blur, tinted),
        ] {
            let p = palette(finish, tone, roles);
            let surface = color(roles.surface);
            let draw = |prefs: Preferences| {
                let mut cfg = config::Config {
                    lock_backdrop: LockBackdrop::Solid,
                    lock_avatar: prefs.avatar,
                    lock_clock_size: prefs.clock_px.into(),
                    ..Default::default()
                };
                cfg.appearance.finish = finish;
                cfg.appearance.tone = tone;
                if prefs.radius == Some(0) {
                    cfg.appearance.shape = Corners::Square;
                }
                preview(&cfg, roles, (640, 800)).unwrap()
            };
            let frame = draw(Preferences::default());
            assert_eq!(
                (frame.width, frame.height, frame.rgba.len()),
                (640, 800, 640 * 800 * 4)
            );
            assert_eq!(pixel(&frame, 0, 0), surface);
            assert_eq!(pixel(&frame, 320, 395), p.action);
            let ink = |frame: &Picture, rows: std::ops::Range<usize>| {
                rows.map(|y| (140..500).filter(|&x| pixel(frame, x, y) == p.text).count())
                    .sum::<usize>()
            };
            assert!(ink(&frame, 70..110) > 50);
            assert!(ink(&frame, 120..230) > 1000);
            assert!(ink(&frame, 510..590) > 20);
            if finish != Finish::Blur {
                assert_eq!(pixel(&frame, 221, 678), p.plate);
            }
            let compact = draw(Preferences {
                clock_px: 64,
                avatar: false,
                radius: Some(0),
            });
            assert!(ink(&compact, 120..230) < ink(&frame, 120..230) / 2);
            assert_eq!(ink(&compact, 510..590), 0);
            assert_ne!(pixel(&frame, 202, 662), pixel(&compact, 202, 662));
            assert_ne!(pixel(&frame, 232, 370), pixel(&compact, 232, 370));
            assert_eq!(pixel(&frame, 221, 678), pixel(&compact, 221, 678));
            assert!(preview(&config::Config::default(), roles, (320, 0)).is_none());
        }
    }
}

#[test]
fn lock_colors_cover_both_wallpaper_extremes_and_the_solid_fallback() {
    use theme::{contrast, over, tint};
    let rgb = |c: kanade_lock::Color| Color::rgba(c.red, c.green, c.blue, c.alpha);
    for tone in [Tone::Light, Tone::Dark] {
        let notebook = theme::Palette::notebook(tone);
        let tinted = match tone {
            Tone::Light => tint::paper(tint::NEUTRAL),
            Tone::Dark => tint::roles(tint::NEUTRAL),
        };
        for (finish, roles) in [
            (Finish::Mono, theme::widget(tone, |_| None)),
            (Finish::Paper, notebook.shell()),
            (Finish::Blur, tinted),
        ] {
            let p = palette(finish, tone, roles);
            assert_eq!(p.text, color(roles.on_surface));
            assert_eq!(p.muted, color(roles.on_surface_variant));
            if finish == Finish::Paper {
                assert_eq!(p.plate, color(notebook.inset));
                assert_eq!(p.critical, color(notebook.critical));
            }
            assert_eq!(p.rim, color(roles.outline));
            assert_eq!(
                p.action,
                color(if finish == Finish::Mono {
                    theme::WIDGET_ACTION.0
                } else {
                    roles.primary
                })
            );
            assert_eq!(p.plate.alpha < 255, finish == Finish::Blur);
            assert!(contrast(rgb(p.action), rgb(p.on_action)) >= 4.5);
            for background in [Color::BLACK, Color::WHITE, roles.surface] {
                let labels = over(theme::lock_scrim(tone), background);
                assert!(contrast(rgb(p.text), labels) >= 4.5);
                assert!(contrast(rgb(p.text), roles.surface) >= 4.5);
                let plate = over(rgb(p.plate), background);
                for ink in [p.text, p.muted] {
                    assert!(
                        contrast(rgb(ink), plate) >= 4.5,
                        "{finish:?} {tone:?} {ink:?} {plate:?}"
                    );
                }
                assert!(
                    contrast(rgb(p.critical), over(rgb(p.plate), labels)) >= 4.5,
                    "{finish:?} {tone:?}"
                );
                assert!(contrast(rgb(p.critical), roles.surface) >= 4.5);
            }
        }
    }
}

fn player(
    mode: LockMedia,
    keys: impl FnOnce() -> Option<Keys>,
    details: impl FnOnce() -> Option<kanade_lock::Details>,
) -> Option<kanade_lock::Media> {
    if mode == LockMedia::Off {
        return None;
    }
    let keys = keys()?;
    Some(kanade_lock::Media {
        playing: keys.playing,
        previous: keys.can_previous,
        play_pause: keys.can_play_pause,
        next: keys.can_next,
        details: (mode == LockMedia::Details).then(details).flatten(),
    })
}

#[test]
fn lock_media_only_reads_track_data_by_request() {
    let keys = || {
        Some(Keys {
            playing: true,
            can_previous: false,
            can_play_pause: true,
            can_next: true,
        })
    };
    let private = || panic!("private metadata read");
    assert!(player(LockMedia::Off, || panic!(), private).is_none());
    assert!(player(LockMedia::Details, || None, private).is_none());
    let controls = player(LockMedia::default(), keys, private).unwrap();
    assert!(controls.details.is_none() && controls.play_pause && !controls.previous);
    let details = player(LockMedia::Details, keys, || {
        Some(kanade_lock::Details {
            title: "Song".into(),
            artist: String::new(),
            cover: None,
            progress: None,
        })
    })
    .unwrap();
    assert_eq!(details.details.unwrap().title, "Song");
}

fn color(color: Color) -> kanade_lock::Color {
    kanade_lock::Color::rgba(color.red(), color.green(), color.blue(), color.alpha())
}

/*
 * the shell's family (`theme::font`) in the weights the lock screen sets, found once. Unset uses
 * the vendored Open Sauce One, the same bytes as the shell's labels. The time is in Inter Display,
 * as SF Pro sets large text in its display cut, only when `appearance.font` is Inter
 */
fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();

    FONTS.get_or_init(|| {
        let unset = config::get().appearance.font.is_none();
        if unset {
            crate::face::install();
        }

        let family = family();
        let fontconfig = OnceCell::new();
        let matched = |family: &str, weight| {
            fontconfig
                .get_or_init(Fontconfig::new)
                .as_ref()
                .and_then(|fontconfig| font(fontconfig, family, weight))
        };

        // fontconfig's weights, and the same as CSS's, which a variable font is set to. Unset draws
        // the vendored face; a weight it does not hold falls through rather than ending the lock
        let weighted = |style: &str, weight: (i32, f32)| {
            if unset && let Some(bytes) = crate::face::bytes(style) {
                return FontFile {
                    path: PathBuf::from(format!("embedded:{style}")),
                    index: 0,
                    weight: weight.1,
                    bytes: Some(bytes),
                };
            }

            matched(family, weight).unwrap_or_default()
        };

        let regular = weighted("Regular", (80, 400.0));
        let semibold = weighted("SemiBold", (180, 600.0));

        // Inter Display only for an explicit Inter, and only when that cut is installed
        let display = (!unset && family.eq_ignore_ascii_case("Inter"))
            .then(|| matched("Inter Display", (180, 600.0)))
            .flatten()
            .filter(|display| display.path != semibold.path || display.index != semibold.index)
            .unwrap_or_else(|| semibold.clone());

        Fonts {
            medium: weighted("Medium", (100, 500.0)),
            regular,
            semibold,
            display,
            fallback: None,
        }
    })
}

// the shell's family, as at the first lock screen: `appearance.font` takes a restart
fn family() -> &'static str {
    static FAMILY: OnceLock<String> = OnceLock::new();

    FAMILY.get_or_init(|| {
        config::get()
            .appearance
            .font
            .clone()
            .unwrap_or_else(|| String::from(theme::FONT))
    })
}

/*
 * the fonts, with a fallback for `text` beyond ASCII, which the face may lack, as a name in
 * another script: the face fontconfig likes best with all its characters, set to the weight of
 * each face it stands in for. The last one is kept
 */
fn fonts_for(text: &str) -> Fonts {
    static LAST: Mutex<Option<(String, Option<FontFile>)>> = Mutex::new(None);

    let mut fonts = fonts().clone();
    if text.is_ascii() {
        return fonts;
    }

    let mut last = LAST.locked();
    if let Some((kept, fallback)) = last.as_ref()
        && kept == text
    {
        fonts.fallback = fallback.clone();
        return fonts;
    }

    let fallback = Fontconfig::new().and_then(|fontconfig| {
        let mut characters = CharSet::new(&fontconfig).ok()?;
        for character in text.chars().filter(|character| !character.is_ascii()) {
            characters.add_char(character).ok()?;
        }

        let mut pattern = Pattern::new(&fontconfig).ok()?;
        pattern
            .add_string(FC_FAMILY, &CString::new(family()).ok()?)
            .ok()?;
        pattern.add_integer(FC_WEIGHT, 180).ok()?;
        pattern.add_charset(characters).ok()?;

        let found = pattern.font_match().ok()?;
        Some(FontFile {
            path: PathBuf::from(found.filename().ok()?),
            index: u32::try_from(found.face_index().ok()?).ok()?,
            weight: 0.0,
            bytes: None,
        })
    });

    *last = Some((String::from(text), fallback.clone()));
    fonts.fallback = fallback;
    fonts
}

/*
 * the file fontconfig matches `family` in `weight` to: its fallback for a family not installed,
 * except for Inter Display, which only Inter's own replaces. No file draws no text
 */
fn font(fontconfig: &Fontconfig, family: &str, (weight, css): (i32, f32)) -> Option<FontFile> {
    let mut pattern = Pattern::new(fontconfig).ok()?;
    pattern
        .add_string(FC_FAMILY, &CString::new(family).ok()?)
        .ok()?;
    pattern.add_integer(FC_WEIGHT, weight).ok()?;

    let found = pattern.font_match().ok()?;
    if family == "Inter Display"
        && !found
            .get_string(FC_FAMILY)
            .ok()?
            .eq_ignore_ascii_case(family)
    {
        return None;
    }

    Some(FontFile {
        path: PathBuf::from(found.filename().ok()?),
        index: u32::try_from(found.face_index().ok()?).ok()?,
        weight: css,
        bytes: None,
    })
}

// a wallpaper or face, as `kanade-lock` draws it
pub(super) fn decode(path: &Path, vector_side: u32) -> Option<Picture> {
    let (width, height, rgba) = wallpaper::decoded(path, vector_side as f32)?;

    Some(Picture {
        width,
        height,
        rgba,
    })
}
