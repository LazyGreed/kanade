//! Miniatures share a coordinate system so only the chosen property changes between options.
use super::*;
use crate::config::Config;
use crate::look::{Corners, Finish, LockBackdrop, LockMedia, Tone};
use kanade_runtime::{Bitmap, Image};
use std::sync::Arc;

#[derive(PartialEq)]
struct LockSample {
    roles: theme::ThemeRoles,
    finish: Finish,
    tone: Tone,
    shape: Corners,
    backdrop: LockBackdrop,
    media: LockMedia,
    clock: u32,
    avatar: bool,
}

fn lock_bitmap(config: &Config) -> Option<Arc<Bitmap>> {
    thread_local! {
        static LAST: RefCell<Option<(LockSample, Arc<Bitmap>)>> = const { RefCell::new(None) };
    }
    // The file snapshot has the lock choices, but omits profile, scheduled tone and contrast resolution.
    let live = crate::config::get();
    let a = &live.appearance;
    let key = LockSample {
        roles: theme::island(),
        finish: a.finish,
        tone: a.tone,
        shape: a.shape,
        backdrop: config.lock_backdrop,
        media: config.lock_media,
        clock: config.lock_clock_size,
        avatar: config.lock_avatar,
    };
    LAST.with_borrow_mut(|last| {
        if let Some((sample, bitmap)) = last
            && *sample == key
        {
            return Some(Arc::clone(bitmap));
        }
        let picture = crate::lock::preview(config, a, key.roles, (960, 600))?;
        let bitmap = Arc::new(Bitmap::from_rgba(
            picture.width,
            picture.height,
            picture.rgba,
        ));
        *last = Some((key, Arc::clone(&bitmap)));
        Some(bitmap)
    })
}

pub(super) fn lock_preview(config: &Config, roles: &Palette) -> Box<dyn Widget> {
    let Some(bitmap) = lock_bitmap(config) else {
        return Box::new(notice("Lock screen preview unavailable", roles.warning));
    };
    let height = (content() / 1.6).min(if short_window() { 144.0 } else { 232.0 });
    Box::new(
        Column::new(children![
            Rectangle::new()
                .width(height * 1.6)
                .height(height)
                .fill(Image::contain_bitmap(bitmap))
                .border(1.0, roles.rule)
        ])
        .width(content())
        .align(Center),
    )
}

#[test]
fn lock_preview_reuses_pixels_until_visible_settings_change() {
    let mut cfg = Config::default();
    let first = lock_bitmap(&cfg).unwrap();
    assert!(Arc::ptr_eq(&first, &lock_bitmap(&cfg).unwrap()));
    let mut previous = first;
    for mode in [LockMedia::Off, LockMedia::Details, LockMedia::Controls] {
        cfg.lock_media = mode;
        let next = lock_bitmap(&cfg).unwrap();
        assert!(previous.pixels != next.pixels);
        previous = next;
    }
    for mode in [
        LockBackdrop::Wallpaper,
        LockBackdrop::Dimmed,
        LockBackdrop::Solid,
    ] {
        cfg.lock_backdrop = mode;
        let next = lock_bitmap(&cfg).unwrap();
        assert!(previous.pixels != next.pixels);
        previous = next;
    }
}

fn block(x: f32, y: f32, w: f32, h: f32, color: Color) -> Rectangle {
    Rectangle::new()
        .width(w)
        .height(h)
        .translate(x, y)
        .fill(color)
}

pub(super) fn tone_preview(option: &str) -> Box<dyn Widget> {
    let p = Palette::preview(Tone::named(option));
    let mut layers = children![
        block(0.0, 0.0, 116.0, 54.0, p.paper).border(1.0, p.graphite),
        block(1.0, 1.0, 33.0, 52.0, p.inset),
        block(6.0, 7.0, 19.0, 4.0, p.ink),
        block(5.0, 17.0, 25.0, 8.0, p.paper),
        block(5.0, 17.0, 2.0, 8.0, p.cobalt),
        block(10.0, 20.0, 16.0, 2.0, p.link),
        block(10.0, 31.0, 12.0, 2.0, p.graphite),
        block(10.0, 42.0, 17.0, 2.0, p.graphite),
        block(41.0, 7.0, 40.0, 5.0, p.ink),
        block(41.0, 17.0, 67.0, 1.0, p.rule),
        block(41.0, 34.0, 67.0, 1.0, p.rule),
    ];
    for (y, on) in [(22.0, true), (39.0, false)] {
        layers.push(Box::new(block(41.0, y, 23.0, 3.0, p.ink)));
        layers.push(Box::new(block(41.0, y + 5.0, 37.0, 2.0, p.graphite)));
        layers.push(Box::new(
            block(93.0, y, 15.0, 8.0, if on { p.cobalt } else { p.graphite }).radius(4.0),
        ));
        layers.push(Box::new(
            block(if on { 101.0 } else { 94.0 }, y + 1.0, 6.0, 6.0, p.paper).radius(3.0),
        ));
    }
    Box::new(Stack::new(layers).width(116.0).height(54.0))
}

#[cfg(test)]
#[test]
fn finish_picker_and_live_shell_follow_tone() {
    use crate::config::{self, Kind};
    // Installing a live config affects every thread, so isolate this test from the suite.
    const CHILD: &str = "KANADE_TEST_PAPER_TONE";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "settings::view::previews::finish_picker_and_live_shell_follow_tone",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let Kind::Choice(options, _) = &config::setting("appearance.finish").unwrap().kind else {
        panic!()
    };
    assert_eq!(humanize(options, options.names[0]), "Mono");
    let mut cfg = config::Config::default();
    cfg.appearance.finish = Finish::Paper;
    for tone in [Tone::Light, Tone::Dark] {
        let preview = finish_preview("paper", tone);
        assert_eq!(fixed(preview.width()), 116.0);
        assert_eq!(fixed(preview.height()), 54.0);
        let expected = crate::appearance::island_roles(Finish::Paper, tone);
        assert_eq!(expected, Palette::notebook(tone).shell());
        cfg.appearance.tone = tone;
        config::install(cfg.clone());
        assert_eq!(theme::island(), expected);
        assert_eq!(theme::pane_rim(), expected.outline);
        assert_eq!(theme::panel_radius(32.0), 0.0);
        assert!(theme::contrast(theme::signals().critical, expected.track()) >= 4.5);
    }
    check_lock_sample();
    let overrides = "[output.external.appearance]\nshape='balanced'\nfinish='mono'\naccent='custom'\ncustom_accent='#fe4521'\ntone='dark'".parse::<toml::Table>().unwrap();
    assert!(config::apply_table(&mut cfg, &overrides).is_empty());
    cfg.appearance.high_contrast = true;
    let contrast = "[output.bright.appearance]\nfinish='blur'\ntone='light'"
        .parse::<toml::Table>()
        .unwrap();
    assert!(config::apply_table(&mut cfg, &contrast).is_empty());
    config::install(cfg);
    {
        let _output = theme::Output::enter("bright");
        let bright = config::on("bright");
        assert_eq!(bright.appearance.finish, Finish::Paper);
        let roles = theme::island();
        let frame = crate::lock::preview(&bright, &bright.appearance, roles, (640, 800)).unwrap();
        let plate = roles.surface_container;
        let at = (671 * 640 + 190) * 4;
        assert_eq!(
            &frame.rgba[at..at + 4],
            &[plate.red(), plate.green(), plate.blue(), 255]
        );
    }
    {
        let _output = theme::Output::enter("external");
        assert_eq!(theme::finish(), Finish::Mono);
        assert_eq!(theme::panel_radius(32.0), 10.0);
        assert_eq!(theme::body_radius(16.0), 10.0);
        let roles = theme::island();
        assert_ne!(roles.primary, roles.on_surface);
        assert!(theme::contrast(roles.primary, roles.on_primary) >= 7.0);
        let external = config::on("external");
        assert_eq!(external.appearance.shape, Corners::Balanced);
        let frame =
            crate::lock::preview(&external, &external.appearance, roles, (640, 800)).unwrap();
        let at = (380 * 640 + 320) * 4;
        assert_eq!(
            &frame.rgba[at..at + 3],
            &[
                roles.primary.red(),
                roles.primary.green(),
                roles.primary.blue()
            ]
        );
    }
    assert_eq!(theme::finish(), Finish::Paper);
    assert_eq!(theme::panel_radius(32.0), 0.0);
    assert_eq!(theme::body_radius(16.0), 16.0);
}

// Called in the isolated process above because the shell reads its installed appearance.
#[cfg(test)]
fn check_lock_sample() {
    use crate::look::{Accent, Profile};
    let file = Config {
        lock_backdrop: LockBackdrop::Solid,
        ..Default::default()
    };
    let mut live = file.clone();
    live.appearance.profile = Profile::Notebook;
    live.appearance.finish = Finish::Paper;
    live.appearance.shape = Corners::Square;
    live.appearance.tone = Tone::Light;
    crate::config::install(live.clone());
    let mut last = lock_bitmap(&file).unwrap();
    let expected =
        crate::lock::preview(&live, &live.appearance, theme::island(), (960, 600)).unwrap();
    assert!(*last.pixels == expected.rgba);
    let mut changed = |cfg: &Config| {
        crate::config::install(cfg.clone());
        let next = lock_bitmap(&file).unwrap();
        assert!(last.pixels != next.pixels);
        assert!(Arc::ptr_eq(&next, &lock_bitmap(&file).unwrap()));
        last = next;
    };
    live.appearance.profile = Profile::Custom;
    live.appearance.shape = Corners::Rounded;
    changed(&live);
    live.appearance.shape = Corners::Balanced;
    changed(&live);
    for finish in [Finish::Mono, Finish::Blur, Finish::Paper] {
        live.appearance.finish = finish;
        live.appearance.accent = Accent::Wallpaper;
        changed(&live);
        live.appearance.accent = Accent::Custom;
        for hex in ["#008822", "#880022"] {
            live.appearance.custom_accent = Some(hex.into());
            changed(&live);
            let roles = theme::island();
            assert!(theme::contrast(roles.primary, roles.on_primary) >= 4.5);
        }
    }
}

pub(super) fn finish_preview(option: &str, tone: Tone) -> Box<dyn Widget> {
    let finish = Finish::named(option);
    let shell = if finish == Finish::Mono && theme::finish() == Finish::Mono {
        theme::island()
    } else {
        crate::appearance::island_roles(finish, tone)
    };
    if finish == Finish::Paper {
        return Box::new(
            Stack::new(children![
                block(0.0, 0.0, 116.0, 54.0, shell.surface_container),
                block(9.0, 9.0, 98.0, 36.0, shell.surface).border(1.0, shell.outline),
                block(17.0, 17.0, 15.0, 15.0, shell.on_surface),
                block(22.0, 21.0, 2.0, 7.0, shell.surface),
                block(26.0, 21.0, 2.0, 7.0, shell.surface),
                block(38.0, 18.0, 51.0, 4.0, shell.on_surface),
                block(38.0, 26.0, 32.0, 3.0, shell.on_surface_variant),
                block(17.0, 36.0, 82.0, 2.0, shell.outline),
                block(17.0, 36.0, 49.0, 2.0, shell.primary),
            ])
            .width(116.0)
            .height(54.0),
        );
    }
    let widget = finish == Finish::Mono;
    let glass = finish == Finish::Blur;
    let surface = if glass {
        theme::faded(shell.surface, crate::pane::BLUR_FILL)
    } else {
        shell.surface
    };
    // Sample the synced desktop palette only inside the shell finish diagram.
    let desktop = theme::roles();
    let mut layers = children![
        block(0.0, 0.0, 116.0, 54.0, desktop.surface),
        block(18.0, 0.0, 38.0, 54.0, desktop.ring()),
        block(56.0, 0.0, 60.0, 54.0, desktop.card()),
        block(86.0, 0.0, 30.0, 54.0, desktop.edge()),
        block(9.0, 12.0, 98.0, 30.0, surface)
            .radius(15.0)
            .border(if widget { 0.0 } else { 1.0 }, shell.outline),
        block(18.0, 20.0, 14.0, 14.0, shell.primary).radius(if widget { 7.0 } else { 3.0 }),
        block(37.0, 22.0, 32.0, 4.0, shell.on_surface),
        block(37.0, 29.0, 22.0, 3.0, shell.on_surface_variant),
    ];
    if widget {
        for x in [22.0, 26.0] {
            layers.push(Box::new(block(x, 24.0, 2.0, 6.0, shell.on_primary)));
        }
    }
    for (i, h) in [6.0, 12.0, 16.0, 8.0, 12.0].into_iter().enumerate() {
        layers.push(Box::new(block(
            77.0 + i as f32 * 4.0,
            27.0 - h / 2.0,
            2.0,
            h,
            shell.on_surface,
        )));
    }
    Box::new(Stack::new(layers).width(116.0).height(54.0))
}
