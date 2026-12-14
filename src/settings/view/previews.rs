//! Miniatures share a coordinate system so only the chosen property changes between options.
use super::*;
use crate::look::{Finish, Tone};

fn block(x: f32, y: f32, w: f32, h: f32, color: Color) -> Rectangle {
    Rectangle::new()
        .width(w)
        .height(h)
        .translate(x, y)
        .fill(color)
}

pub(super) fn tone_preview(option: &str) -> Box<dyn Widget> {
    let p = Palette::for_tone(Tone::named(option));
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
}

pub(super) fn finish_preview(option: &str, tone: Tone) -> Box<dyn Widget> {
    let finish = Finish::named(option);
    let shell = crate::appearance::island_roles(finish, tone);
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
        block(
            18.0,
            20.0,
            14.0,
            14.0,
            if widget {
                theme::WIDGET_ACTION.0
            } else {
                shell.primary
            }
        )
        .radius(if widget { 7.0 } else { 3.0 }),
        block(37.0, 22.0, 32.0, 4.0, shell.on_surface),
        block(37.0, 29.0, 22.0, 3.0, shell.on_surface_variant),
    ];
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
