//! What each output's lock screen shows, as `kanade-lock` draws it: fonts, face and wallpaper.

mod reveal;
pub(super) use reveal::transition;

use std::cell::OnceCell;
use std::ffi::CString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use fontconfig::{CharSet, FC_FAMILY, FC_WEIGHT, Fontconfig, Pattern};
use kanade_lock::{Backdrop, FontFile, Fonts, Image, Locker, Palette, Picture, Scene};
use kanade_runtime::{Color, LayerWindow, Monitor, Monitors};
use kanade_runtime::{MutexExt, service::Service};

use crate::clock::Note;
use crate::island::motion::Mode;
use crate::look::{Corners, Finish, LockBackdrop, LockMedia, Tone};
use crate::sources::battery::BatteryLevel;
use crate::sources::notifications::Notifications;
use crate::sources::playback::{Keys, NowPlaying, Remote};
use crate::sources::spectrum;
use crate::sources::wallpaper;
use crate::sources::weather::Weather;
use crate::{clock, config, theme};

use super::keyboard::Keyboard;
use super::who::Who;
use super::{Said, Status, locker};

/*
 * give `kanade-lock` each monitor's scene even while unlocked, so locking
 * has a first frame ready; refresh it when its inputs change, including each minute
 */
pub fn scene(monitor: &Monitor) -> LayerWindow {
    // Lock requests hand over a fresh scene synchronously, even during the fade.
    let opacity = reveal::opacity();
    if opacity == 0.0
        && let Ok(locker) = locker()
    {
        send(locker, monitor);
    }

    reveal::window(monitor, opacity)
}

// the scene of every output as it stands, for a lock about to be asked for
pub(super) fn hand(locker: &Locker) {
    reveal::begin_lock();
    for monitor in Monitors::read().all() {
        send(locker, monitor);
    }
}

fn effects(config: &config::Config) -> kanade_lock::Effects {
    let motion = config.island.motion != Mode::Reduced;
    kanade_lock::Effects {
        depth: config.lock_depth,
        animated: motion && config.lock_animated,
        spectrum: motion && config.lock_spectrum && config.lock_media != LockMedia::Off,
    }
}

// Re-enabling motion must not replay refusals seen while it was reduced.
fn refusal_count(mode: Mode, wrong: u64, baseline: &AtomicU64) -> u64 {
    match mode {
        Mode::Reduced => {
            baseline.store(wrong, Ordering::Relaxed);
            0
        }
        Mode::Spring => wrong.saturating_sub(baseline.load(Ordering::Relaxed)),
    }
}

fn send(locker: &Locker, monitor: &Monitor) {
    static REFUSAL_BASELINE: AtomicU64 = AtomicU64::new(0);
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
    let mut preferences = preferences(&config, appearance);
    if said.locked {
        preferences.clock_px = reveal::clock_size(preferences.clock_px, config.island.motion);
    }
    let battery = if preferences.battery {
        let level = BatteryLevel::read();
        level.percent.map(|percent| kanade_lock::Battery {
            percent,
            charging: level.charging,
        })
    } else {
        None
    };
    let temperature = if preferences.weather && crate::modules::on("weather") {
        temperature(&config, &Weather::read(), clock::unix_seconds())
    } else {
        None
    };
    let waiting = Notifications::read().list().len();

    let media = player(
        config.lock_media,
        || Remote::read().keys,
        || NowPlaying::read().0.clone(),
    );

    // the clock is read, and with it the minute timer armed, only while a lock shows it
    let (date, time) = if said.locked {
        (
            clock::today().format("%A, %-d %B").to_string(),
            clock::now(config.clock),
        )
    } else {
        Default::default()
    };

    let fonts = fonts_for(
        &who.name,
        &layout,
        status,
        &date,
        temperature.as_deref(),
        media.as_ref(),
    );

    let scene = Scene {
        preferences,
        backdrop,
        date,
        time,
        name: who.name,
        face: who.face.filter(|_| config.lock_avatar).map(Image::new),
        status: String::from(status),
        critical,
        refused: refusal_count(config.island.motion, said.wrong, &REFUSAL_BASELINE),
        layout,
        battery,
        temperature,
        waiting,
        media,
        palette: palette(appearance.finish, appearance.tone, roles),
        fonts,
    };
    locker.scene_with_effects(&monitor.name, scene, effects(&config), spectrum::sample);
}

fn temperature(config: &config::Config, weather: &Weather, now: i64) -> Option<String> {
    let forecast = weather.forecast.as_ref()?;
    if config.location.as_ref() != Some(&forecast.location) || weather.stale(now) {
        return None;
    }
    Some(config.units.temperature(forecast.current.temperature))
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

fn preferences(
    config: &config::Config,
    appearance: &config::Appearance,
) -> kanade_lock::Preferences {
    let shape = appearance.shape;
    kanade_lock::Preferences {
        placement: match config.lock_placement {
            "left" => kanade_lock::Placement::Left,
            "right" => kanade_lock::Placement::Right,
            "center" => kanade_lock::Placement::Center,
            _ => kanade_lock::Placement::Auto,
        },
        clock_px: config.lock_clock_size.clamp(64, 112) as u8,
        clock_layout: match config.lock_clock_layout {
            "stacked" => kanade_lock::ClockLayout::Stacked,
            "compact" => kanade_lock::ClockLayout::Compact,
            _ => kanade_lock::ClockLayout::Classic,
        },
        battery: matches!(config.lock_widgets, "battery" | "both"),
        weather: matches!(config.lock_widgets, "weather" | "both"),
        avatar: config.lock_avatar,
        radius: (shape != Corners::Finish)
            .then(|| shape.radius(appearance.finish, f32::from(u8::MAX)) as u8),
    }
}

pub(crate) fn preview(
    config: &config::Config,
    a: &config::Appearance,
    roles: theme::ThemeRoles,
    size: (u32, u32),
) -> Option<Picture> {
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
    palette(a.finish, a.tone, roles).preview_with_effects(
        backdrop,
        preferences(config, a),
        media,
        size,
        effects(config),
    )
}

fn palette(finish: Finish, tone: Tone, roles: theme::ThemeRoles) -> Palette {
    use kanade_lock::Finish as Material;
    let finish = match finish {
        Finish::Mono => Material::Mono,
        Finish::Paper => Material::Paper,
        Finish::Blur => Material::Blur,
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
        action: color(roles.primary),
        on_action: color(roles.on_primary),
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
            fallbacks: Vec::new(),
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

fn fonts_for(
    name: &str,
    layout: &str,
    status: &str,
    date: &str,
    temperature: Option<&str>,
    media: Option<&kanade_lock::Media>,
) -> Fonts {
    static LAST: Mutex<Option<(u64, Vec<FontFile>)>> = Mutex::new(None);
    let mut fonts = fonts().clone();
    let details = media.and_then(|media| media.details.as_ref());
    let mut chars: Vec<_> = [name, layout, status, date]
        .into_iter()
        .chain(temperature)
        .chain(
            details
                .into_iter()
                .flat_map(|d| [d.title.as_str(), d.artist.as_str()]),
        )
        .flat_map(str::chars)
        .filter(|c| !c.is_ascii() && !c.is_control() && !c.is_whitespace())
        .collect();
    if chars.is_empty() {
        return fonts;
    }

    // Cache only the coverage fingerprint, never the labels or their character order.
    chars.sort_unstable_by_key(|c| (c.is_alphanumeric(), *c));
    chars.dedup();
    let mut hash = DefaultHasher::new();
    chars.hash(&mut hash);
    let key = hash.finish();
    let mut last = LAST.locked();
    if let Some((kept, files)) = last.as_ref()
        && *kept == key
    {
        fonts.fallbacks.clone_from(files);
        return fonts;
    }
    if let Some(bytes) = fonts.regular.bytes
        && let Some(face) = rustybuzz::Face::from_slice(bytes, 0)
    {
        chars.retain(|&c| face.glyph_index(c).is_none());
    }
    if !chars.is_empty()
        && let Some(fc) = Fontconfig::new()
    {
        // Ask for letters first. A bitmap emoji or an unsupported symbol must not
        // cost the title its fallback. Bound the work even for arbitrary metadata.
        for _ in 0..8 {
            let Some(ch) = chars.pop() else { break };
            let Some(file) = fallback(&fc, ch) else {
                continue;
            };
            let Ok(bytes) = std::fs::read(&file.path) else {
                continue;
            };
            let Some(face) = rustybuzz::Face::from_slice(&bytes, file.index & 0xffff) else {
                continue;
            };
            if face
                .glyph_index(ch)
                .and_then(|id| face.glyph_bounding_box(id))
                .is_some()
            {
                chars.retain(|&c| face.glyph_index(c).is_none());
                fonts.fallbacks.push(file);
            }
        }
    }
    *last = Some((key, fonts.fallbacks.clone()));
    fonts
}

fn fallback(fc: &Fontconfig, ch: char) -> Option<FontFile> {
    let mut characters = CharSet::new(fc).ok()?;
    characters.add_char(ch).ok()?;
    let mut pattern = Pattern::new(fc).ok()?;
    pattern.add_charset(characters).ok()?;
    pattern.add_integer(FC_WEIGHT, 180).ok()?;
    let found = pattern.font_match().ok()?;
    Some(FontFile {
        path: PathBuf::from(found.filename().ok()?),
        index: u32::try_from(found.face_index().ok()?).ok()?,
        ..Default::default()
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_motion_skips_refusals_without_replaying_them() {
        let baseline = AtomicU64::new(0);
        assert_eq!(refusal_count(Mode::Spring, 1, &baseline), 1);
        assert_eq!(refusal_count(Mode::Reduced, 1, &baseline), 0);
        assert_eq!(refusal_count(Mode::Reduced, 2, &baseline), 0);
        assert_eq!(refusal_count(Mode::Spring, 2, &baseline), 0);
        assert_eq!(refusal_count(Mode::Spring, 3, &baseline), 1);
    }

    #[test]
    fn reduced_motion_keeps_depth_without_requesting_live_effects() {
        let mut config = config::Config {
            lock_depth: true,
            lock_animated: true,
            lock_spectrum: true,
            lock_media: LockMedia::Controls,
            ..Default::default()
        };
        config.island.motion = Mode::Spring;
        assert!(effects(&config).animated && effects(&config).spectrum);
        config.lock_media = LockMedia::Off;
        assert!(!effects(&config).spectrum);
        config.lock_media = LockMedia::Details;
        config.island.motion = Mode::Reduced;
        assert_eq!(
            effects(&config),
            kanade_lock::Effects {
                depth: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn lock_weather_only_shows_a_fresh_temperature_for_the_selected_location() {
        use crate::sources::weather::{Condition, Current, Forecast, State, Units};
        let location = config::Location::new(10.0, 20.0).unwrap();
        let mut config = config::Config {
            location: Some(location),
            units: Units::Imperial,
            ..Default::default()
        };
        assert_eq!(temperature(&config, &Weather::default(), 100), None);
        let weather = Weather {
            state: State::Fetched,
            forecast: Some(Forecast {
                location,
                at: 100,
                offset: 0,
                current: Current {
                    temperature: 10.0,
                    feels: None,
                    humidity: None,
                    wind: None,
                    condition: Condition::Clear,
                    day: true,
                },
                days: vec![],
            }),
        };
        assert_eq!(temperature(&config, &weather, 100).as_deref(), Some("50°"));
        assert_eq!(temperature(&config, &weather, 86_500), None);
        config.location = Some(config::Location::new(30.0, 40.0).unwrap());
        assert_eq!(temperature(&config, &weather, 100), None);
    }

    #[test]
    fn lock_placement_moves_the_whole_preview_except_the_corner() {
        let roles = theme::Palette::notebook(Tone::Light).shell();
        let draw = |placement, width| {
            let config = config::Config {
                lock_placement: placement,
                lock_avatar: true,
                lock_media: LockMedia::Controls,
                lock_widgets: "both",
                lock_backdrop: LockBackdrop::Solid,
                ..Default::default()
            };
            preview(&config, &config.appearance, roles, (width, 800))
                .unwrap()
                .rgba
        };
        let centered = draw("center", 1280);
        assert!(draw("auto", 1280) == centered);
        for (placement, center) in [("left", 320), ("right", 960)] {
            let frame = draw(placement, 1280);
            assert!(frame != centered);
            assert!(frame[..48 * 1280 * 4] == centered[..48 * 1280 * 4]);
            // Compare extents, since subpixel rasterization can change edge coverage.
            for rows in [100..260, 345..420, 520..575, 640..700] {
                let bounds = |pixels: &[u8]| {
                    let mut left = 1280;
                    let mut right = 0;
                    for y in rows.clone() {
                        let row = &pixels[y * 1280 * 4..(y + 1) * 1280 * 4];
                        for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
                            if pixel != &pixels[..4] {
                                left = left.min(x);
                                right = right.max(x);
                            }
                        }
                    }
                    assert!(left < right);
                    (left, right)
                };
                let (left, right) = bounds(&frame);
                let (a, b) = bounds(&centered);
                assert!((left + 640).abs_diff(a + center) <= 1);
                assert!((right + 640).abs_diff(b + center) <= 1);
            }
            assert!(draw(placement, 320) == draw("center", 320));
        }
    }

    #[test]
    fn lock_preview_options_change_only_the_clock_and_corner() {
        let roles = theme::Palette::notebook(Tone::Light).shell();
        let draw = |layout, widgets| {
            let config = config::Config {
                lock_clock_layout: layout,
                lock_widgets: widgets,
                lock_backdrop: LockBackdrop::Solid,
                ..Default::default()
            };
            preview(&config, &config.appearance, roles, (160, 400))
                .unwrap()
                .rgba
        };
        let classic = draw("classic", "none");
        let stacked = draw("stacked", "none");
        let compact = draw("compact", "none");
        let corner = 24 * 160 * 4;
        let below = 130 * 160 * 4;
        for (a, b) in [
            (&classic, &stacked),
            (&stacked, &compact),
            (&compact, &classic),
        ] {
            assert!(a[..corner] == b[..corner]);
            assert!(a[corner..below] != b[corner..below]);
            assert!(a[below..] == b[below..]);
        }
        let battery = draw("classic", "battery");
        let weather = draw("classic", "weather");
        let both = draw("classic", "both");
        let frames = [&classic, &battery, &weather, &both];
        for (i, frame) in frames.iter().enumerate() {
            assert!(frame[corner..] == classic[corner..]);
            for previous in &frames[..i] {
                assert!(frame[..corner] != previous[..corner]);
            }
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
                    preview(&cfg, &cfg.appearance, roles, (640, 800)).unwrap()
                };
                let frame = draw(Preferences::default());
                assert_eq!(
                    (frame.width, frame.height, frame.rgba.len()),
                    (640, 800, 640 * 800 * 4)
                );
                assert_eq!(pixel(&frame, 0, 0), surface);
                assert_eq!(pixel(&frame, 320, 380), p.action);
                let ink = |frame: &Picture, rows: std::ops::Range<usize>| {
                    rows.map(|y| (140..500).filter(|&x| pixel(frame, x, y) == p.text).count())
                        .sum::<usize>()
                };
                assert!(ink(&frame, 100..130) > 50);
                assert!(ink(&frame, 140..246) > 1000);
                assert!(ink(&frame, 535..570) > 20);
                if finish != Finish::Blur {
                    assert_eq!(pixel(&frame, 190, 671), p.plate);
                }
                let compact = draw(Preferences {
                    clock_px: 64,
                    avatar: false,
                    radius: Some(0),
                    ..Preferences::default()
                });
                assert!(ink(&compact, 140..246) < ink(&frame, 140..246) / 2);
                assert_eq!(ink(&compact, 535..570), 0);
                // Compare the curved and square corners relative to each field's top.
                assert_ne!(pixel(&frame, 179, 651), pixel(&compact, 179, 613));
                assert_eq!(
                    pixel(&frame, 243, 355) == pixel(&compact, 243, 355),
                    finish == Finish::Paper
                );
                assert_eq!(pixel(&frame, 190, 671), pixel(&compact, 190, 633));
                let cfg = config::Config::default();
                assert!(preview(&cfg, &cfg.appearance, roles, (320, 0)).is_none());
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
                assert_eq!(p.action, color(roles.primary));
                assert_eq!(p.on_action, color(roles.on_primary));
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

    #[test]
    fn lock_fallback_covers_visible_cjk_with_a_latin_account_and_mixed_labels() {
        let media = kanade_lock::Media {
            playing: true,
            previous: true,
            play_pause: true,
            next: true,
            details: Some(kanade_lock::Details {
                title: "Sunrise 夜明け 中文 \u{1f389}\u{10ffff}".into(),
                artist: "가수".into(),
                cover: None,
                progress: None,
            }),
        };
        assert!(
            fonts_for("Alex", "US", "", "Monday", None, None)
                .fallbacks
                .is_empty()
        );
        let Some(fc) = Fontconfig::new() else { return };
        let installed = |ch| {
            let mut chars = CharSet::new(&fc).unwrap();
            chars.add_char(ch).unwrap();
            let mut pattern = Pattern::new(&fc).unwrap();
            pattern.add_charset(chars).unwrap();
            fontconfig::list_fonts(&pattern, None)
                .unwrap()
                .iter()
                .next()
                .is_some()
        };
        for (fonts, required) in [
            (
                fonts_for("Alex", "US", "", "Monday", None, Some(&media)),
                "夜明け中文가수",
            ),
            (
                fonts_for("林 Alex 김", "US", "", "Monday", None, None),
                "林김",
            ),
            (fonts_for("Alex", "한", "", "Monday", None, None), "한"),
            (
                fonts_for("Alex", "US", "再試行", "Monday", None, None),
                "再試行",
            ),
            (fonts_for("Alex", "US", "", "月曜日", None, None), "月曜日"),
        ] {
            let mut missing: Vec<_> = required.chars().filter(|&ch| installed(ch)).collect();
            for file in fonts.fallbacks {
                let bytes = std::fs::read(file.path).unwrap();
                let face = rustybuzz::Face::from_slice(&bytes, file.index & 0xffff).unwrap();
                missing.retain(|&ch| {
                    face.glyph_index(ch)
                        .and_then(|id| face.glyph_bounding_box(id))
                        .is_none()
                });
            }
            assert!(missing.is_empty(), "missing installed glyphs {missing:?}");
        }
    }
}
