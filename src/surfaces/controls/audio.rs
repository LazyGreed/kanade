//! The Controls Surface's Audio sub-surface: the default speaker's level, then the outputs to play
//! on; the default microphone's level, then the inputs to record from; then each app's level, those
//! playing first, each with a row under it, while there are two outputs, saying where it plays and
//! moving it to the next output when pressed. A device pressed becomes the default of its list, and
//! says so while it switches or once it failed to. A level's icon, or Enter on it, mutes it; Left and Right move it, as a
//! press or drag along its bar does. The wheel scrolls the rows, so it moves no level here.

use kanade_runtime::service::Service as _;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{Center, Column, Cursor, End, Parent, Rectangle, Row, Text, Widget, children};

use crate::sources::pulse::Audio;

use super::WIDTH;
use super::focus::{Act, At};
use super::list::{self, BADGE, GAP, ICON, ICON_GAP, ROW_INSET};
use crate::icon::Icon;
use crate::sources::audio::{Device, Direction, Level, Mixer, Node, Stream, Switching};
use crate::surfaces::Outline;
use crate::surfaces::slider::Slider;
use crate::theme;

// a level's bar, between its badge and its number
const BAR: f32 = WIDTH - 2.0 * ROW_INSET - BADGE - super::NUMBER - 2.0 * ICON_GAP;

// one row, as they show
#[derive(Debug, Clone, Copy, PartialEq)]
enum Line<'a> {
    Speaker,
    Microphone,
    Device(&'a Device, Direction),
    Stream(&'a Stream),

    // where a playing app plays: the default output or the one it was moved to
    Route(&'a Stream),
}

impl Line<'_> {
    // what the row is, for the pointer to follow as the rows reorder
    fn identity(self) -> (u8, Option<crate::sources::audio::Node>) {
        match self {
            Line::Speaker => (0, None),
            Line::Microphone => (1, None),
            Line::Device(device, Direction::Output) => (2, Some(device.node)),
            Line::Device(device, Direction::Input) => (3, Some(device.node)),
            Line::Stream(stream) => (4, Some(stream.node)),
            Line::Route(stream) => (5, Some(stream.node)),
        }
    }

    fn at(self) -> At {
        match self {
            Line::Speaker => At::Speaker,
            Line::Microphone => At::MicrophoneLevel,
            Line::Device(device, Direction::Output) => At::Output(device.node),
            Line::Device(device, Direction::Input) => At::Input(device.node),
            Line::Stream(stream) => At::Stream(stream.node),
            Line::Route(stream) => At::Route(stream.node),
        }
    }
}

// the speaker's level and the outputs, while there are any, the same for the microphone, then apps
fn lines(mixer: &Mixer, apps_only: bool) -> Vec<Line<'_>> {
    let mut lines = Vec::new();

    for (level, devices, direction) in [
        (Line::Speaker, &mixer.outputs, Direction::Output),
        (Line::Microphone, &mixer.inputs, Direction::Input),
    ] {
        if !apps_only && !devices.is_empty() {
            lines.push(level);
            lines.extend(devices.iter().map(|device| Line::Device(device, direction)));
        }
    }

    // an app that plays can be moved with a second output to move it to
    for stream in &mixer.streams {
        lines.push(Line::Stream(stream));

        if stream.plays && mixer.outputs.len() > 1 {
            lines.push(Line::Route(stream));
        }
    }

    lines
}

// its targets, one a row
pub fn rows(mixer: &Mixer, apps_only: bool) -> Vec<Vec<(At, f32)>> {
    lines(mixer, apps_only)
        .into_iter()
        .map(|line| vec![(line.at(), 0.5)])
        .collect()
}

/*
 * the header, then the rows scrolled `offset` down. `ring` is what the ring is on, none while it
 * hides
 */
pub fn sound(
    mixer: &Mixer,
    switching: Switching,
    apps_only: bool,
    offset: f32,
    ring: Option<&At>,
) -> Column {
    let lines = lines(mixer, apps_only);

    let list: Box<dyn Widget> = if apps_only && lines.is_empty() {
        Box::new(list::ROOMY.state(
            Icon::Speaker(0),
            "No active apps",
            "Apps appear when they play or record audio",
        ))
    } else if lines.is_empty() {
        Box::new(list::ROOMY.state(
            Icon::Speaker(0),
            "No sound devices",
            "Or PipeWire isn\u{2019}t running",
        ))
    } else {
        let defaults = Defaults::read();

        Box::new(list::ROOMY.list(lines.len(), offset, |index| {
            let line = lines[index];

            Box::new(
                row(
                    line,
                    &mixer.outputs,
                    &defaults,
                    switching,
                    ring == Some(&line.at()),
                )
                .identity(line.identity()),
            )
        }))
    };

    let roles = theme::island();
    let (fill, ink) = if apps_only {
        (roles.primary, roles.on_primary)
    } else {
        (roles.surface_container_high, roles.on_surface)
    };
    let mut parts = children![list::label("Apps only").color(ink)];
    if apps_only {
        parts.insert(0, Box::new(Icon::Check.on(14.0, ink)));
    }
    let filter = Rectangle::new()
        .width(104.0)
        .height(list::HEADER)
        .radius(theme::panel_radius(list::HEADER / 2.0))
        .fill(fill)
        .focus_border(ring == Some(&At::AppsOnly), apps_only)
        .align_child(Center, Center)
        .child(Row::new(parts).gap(4.0).align(Center))
        .cursor(Cursor::Pointer)
        .semantics(|| {
            Semantics::new(Role::Toggle, "apps-only")
                .label("Apps only")
                .checked(apps_only)
        })
        .on_click(super::super::on_left(|| {
            super::click(Act::Press(At::AppsOnly))
        }));
    Column::new(vec![
        Box::new(list::heading(
            "Audio mixer",
            ring,
            Some(Row::new(children![filter])),
        )) as Box<dyn Widget>,
        list,
    ])
    .width(WIDTH)
    .gap(GAP)
}

/*
 * the output an app plays on, under its level: where it was moved to, else the default output.
 * Pressing moves it to the next, the default after the last
 */
fn route(stream: &Stream, outputs: &[Device], at: At, ring: bool) -> Rectangle {
    let target = stream
        .target
        .and_then(|node| outputs.iter().find(|output| output.node == node));
    let (name, status) = match target {
        Some(output) => (output.name.as_str(), "Custom output"),
        None => (
            outputs
                .iter()
                .find(|output| output.default)
                .map_or("Default output", |output| output.name.as_str()),
            "System default",
        ),
    };

    list::row(
        Box::new(list::badge(Icon::Speaker(100), stream.target.is_some())),
        name,
        Some((status, false)),
        children![list::label("Change output"), Icon::Forward.draw(14.0)],
        ring,
        Some(at),
    )
    .semantics(|| Semantics::new(Role::Button, "route").content(name))
}

// the output after the one `stream` was moved to, none (the default) after the last, so repeated
// presses visit every output once
pub fn next_route(stream: &Stream, outputs: &[Device]) -> Option<Node> {
    let at = stream
        .target
        .and_then(|node| outputs.iter().position(|output| output.node == node));

    match at {
        None => outputs.first(),
        Some(at) => outputs.get(at + 1),
    }
    .map(|output| output.node)
}

// the default speaker's and microphone's levels, read once for every row
struct Defaults {
    speaker: Level,
    microphone: Level,
}

impl Defaults {
    fn read() -> Defaults {
        let audio = Audio::read();

        Defaults {
            speaker: Level {
                volume: audio.volume(),
                muted: audio.muted(),
            },
            microphone: Level {
                volume: audio.microphone_volume(),
                muted: audio.microphone_muted(),
            },
        }
    }
}

fn row(
    line: Line,
    outputs: &[Device],
    defaults: &Defaults,
    switching: Switching,
    ring: bool,
) -> Rectangle {
    let at = line.at();

    match line {
        Line::Speaker => level(
            at,
            speaker(defaults.speaker),
            ("Output", None),
            Slider::Speaker,
            defaults.speaker,
            ring,
        ),
        Line::Microphone => level(
            at,
            microphone(defaults.microphone),
            ("Input", None),
            Slider::Microphone,
            defaults.microphone,
            ring,
        ),
        Line::Device(device, direction) => self::device(device, direction, switching, at, ring),
        Line::Route(stream) => route(stream, outputs, at, ring),
        Line::Stream(stream) => {
            let icon = if stream.plays {
                speaker(stream.level)
            } else {
                microphone(stream.level)
            };

            level(
                at,
                icon,
                (&stream.app, stream.title.as_deref()),
                Slider::Stream(stream.node),
                stream.level,
                ring,
            )
        }
    }
}

fn speaker(level: Level) -> Icon {
    if level.muted {
        Icon::SpeakerMuted
    } else {
        Icon::Speaker(level.volume)
    }
}

fn microphone(level: Level) -> Icon {
    if level.muted {
        Icon::MicrophoneMuted
    } else {
        Icon::Microphone
    }
}

/*
 * its icon, which presses `at` to mute it, its name and what it plays over its bar, then its
 * number, the ring on the whole of it
 */
fn level(
    at: At,
    icon: Icon,
    (name, detail): (&str, Option<&str>),
    slider: Slider,
    Level { volume, muted }: Level,
    ring: bool,
) -> Rectangle {
    let tone = if muted {
        theme::island().on_surface_variant
    } else {
        theme::island().primary
    };

    // as wide as a device's badge, so the names line up
    let icon = list::badge(icon, !muted)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Toggle, "mute").checked(muted))
        .on_click(super::super::on_left(move || {
            super::click(Act::Press(at.clone()));
        }));

    let title = match detail.filter(|detail| !detail.is_empty() && *detail != name) {
        Some(detail) => format!("{name} · {detail}"),
        None => name.to_owned(),
    };
    let mut words = children![
        Text::new(title)
            .size(theme::text::LABEL)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide()
    ];
    if muted {
        words.push(Box::new(list::label("Muted")));
    }

    let fraction = (f32::from(volume) / 100.0).min(1.0);

    let middle = Column::new(children![
        Row::new(words).width(Parent).gap(6.0).align(Center),
        if ring {
            slider.bar_ringed(BAR, fraction, tone, true)
        } else {
            slider.bar(BAR, fraction, tone)
        },
    ])
    .width(BAR);

    let number = Rectangle::new()
        .width(super::NUMBER)
        .height(BADGE)
        .align_child(End, Center)
        .child(
            Text::new(format!("{volume}%"))
                .tabular()
                .size(theme::text::LABEL_SMALL)
                .weight(theme::text::SEMIBOLD)
                .color(theme::island().on_surface_variant),
        );

    list::ROOMY
        .frame(
            Row::new(children![icon, middle, number])
                .width(Parent)
                .gap(ICON_GAP)
                .align(Center),
            ring,
        )
        .fill(if ring {
            theme::island().surface_container_high
        } else {
            theme::island().surface_container
        })
        .semantics(|| Semantics::new(Role::Item, "row").content(name))
}

// what a device's row says under its name, and whether that is an error
fn status(
    device: &Device,
    direction: Direction,
    switching: Switching,
) -> Option<(&'static str, bool)> {
    if switching.doing(device.node, direction) {
        Some(("Switching\u{2026}", false))
    } else if switching.failed(device.node, direction) {
        Some(("Couldn\u{2019}t switch", true))
    } else if device.default {
        Some(("Default", false))
    } else {
        Some(("Set as default", false))
    }
}

/*
 * its name, checked while it is the default. Pressing another makes it the default, unless one is
 * being switched to
 */
fn device(
    device: &Device,
    direction: Direction,
    switching: Switching,
    at: At,
    ring: bool,
) -> Rectangle {
    let icon = match direction {
        Direction::Output => Icon::Speaker(100),
        Direction::Input => Icon::Microphone,
    };

    let mut trailing: Vec<Box<dyn Widget>> = Vec::new();

    if device.default {
        trailing.push(Box::new(Icon::Check.on(ICON, theme::island().primary)));
    }

    list::row(
        Box::new(list::badge(icon, device.default)),
        &device.name,
        status(device, direction, switching),
        trailing,
        ring,
        (!device.default && !switching.busy()).then_some(at),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surfaces::controls::focus::{Focus, Subsurface};
    use kanade_runtime::Key;

    #[test]
    fn apps_only_tracks_stream_identity_across_reordering_and_removal() {
        let stream = |id, plays| Stream {
            node: Node::of(id),
            app: "Browser".into(),
            title: None,
            plays,
            level: Level {
                volume: 55,
                muted: false,
            },
            target: None,
        };
        let mut mixer = Mixer {
            streams: vec![stream(1, true), stream(2, false)],
            ..Mixer::default()
        };
        let focus = Focus::default()
            .of(1, true)
            .enter(Subsurface::Audio { apps_only: true });
        let grid = focus.grid(rows(&mixer, true), false);
        let (focus, _) = focus.step(Key::Down, &grid).unwrap();
        mixer.streams.swap(0, 1);
        let grid = focus.grid(rows(&mixer, true), false);
        assert_eq!(focus.ring(&grid), Some(At::Stream(Node::of(2))));
        mixer.streams.remove(0);
        let grid = focus.grid(rows(&mixer, true), false);
        let (focus, action) = focus.step(Key::Enter, &grid).unwrap();
        assert_eq!(action, None);
        assert_eq!(focus.ring(&grid), Some(At::Stream(Node::of(1))));
    }
}
