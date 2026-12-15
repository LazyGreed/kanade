//! The Controls Surface's Audio sub-surface: the default speaker's level, then the outputs to play
//! on; the default microphone's level, then the inputs to record from; then each app's level, those
//! playing first. Apps can cycle through outputs or microphones and return to the system default.
//! A device pressed becomes the default of its list, and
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

    // the app's output or microphone
    Route(&'a Stream, &'a [Device]),
}

impl Line<'_> {
    // what the row is, for the pointer to follow as the rows reorder
    fn identity(self) -> (u8, Option<Node>) {
        match self {
            Line::Speaker => (0, None),
            Line::Microphone => (1, None),
            Line::Device(device, Direction::Output) => (2, Some(device.node)),
            Line::Device(device, Direction::Input) => (3, Some(device.node)),
            Line::Stream(stream) => (4, Some(stream.node)),
            Line::Route(stream, _) => (5, Some(stream.node)),
        }
    }

    fn at(self) -> At {
        match self {
            Line::Speaker => At::Speaker,
            Line::Microphone => At::MicrophoneLevel,
            Line::Device(device, Direction::Output) => At::Output(device.node),
            Line::Device(device, Direction::Input) => At::Input(device.node),
            Line::Stream(stream) => At::Stream(stream.node),
            Line::Route(stream, _) => At::Route(stream.node),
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

    for stream in &mixer.streams {
        lines.push(Line::Stream(stream));

        if let Some(devices) = mixer.routes(stream) {
            lines.push(Line::Route(stream, devices));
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
                row(line, &defaults, switching, ring == Some(&line.at())).identity(line.identity()),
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

fn stream_title(stream: &Stream) -> String {
    match stream
        .title
        .as_deref()
        .filter(|detail| !detail.is_empty() && *detail != stream.app)
    {
        Some(detail) => format!("{} · {detail}", stream.app),
        None => stream.app.clone(),
    }
}

// The stream can scroll out of view while its route remains visible.
fn route_title(stream: &Stream) -> String {
    let kind = if stream.plays { "Output" } else { "Mic" };
    format!("{kind} · {}", stream.app)
}

fn route(stream: &Stream, devices: &[Device], at: At, ring: bool) -> Rectangle {
    let (icon, action) = if stream.plays {
        (Icon::Speaker(100), "Change output")
    } else {
        (Icon::Microphone, "Change mic")
    };
    let target = stream
        .target
        .and_then(|node| devices.iter().find(|device| device.node == node));
    let destination = match target {
        Some(device) => format!("Pinned · {}", device.name),
        None => devices.iter().find(|device| device.default).map_or_else(
            || String::from("System default"),
            |device| format!("Default · {}", device.name),
        ),
    };
    let title = route_title(stream);
    let leading = Rectangle::new()
        .width(BADGE + 20.0)
        .height(BADGE)
        .align_child(End, Center)
        .child(icon.on(16.0, theme::island().on_surface_variant));
    list::row(
        Box::new(leading),
        &title,
        Some((&destination, false)),
        children![Icon::Forward.draw(16.0)],
        ring,
        Some(at),
    )
    .semantics(|| {
        Semantics::new(Role::Button, "route")
            .label(action)
            .content(format!("{} · {destination}", stream_title(stream)))
    })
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

fn row(line: Line, defaults: &Defaults, switching: Switching, ring: bool) -> Rectangle {
    let at = line.at();

    match line {
        Line::Speaker => level(
            at,
            speaker(defaults.speaker),
            "Speaker output",
            Slider::Speaker,
            defaults.speaker,
            ring,
        ),
        Line::Microphone => level(
            at,
            microphone(defaults.microphone),
            "Microphone input",
            Slider::Microphone,
            defaults.microphone,
            ring,
        ),
        Line::Device(device, direction) => self::device(device, direction, switching, at, ring),
        Line::Route(stream, devices) => route(stream, devices, at, ring),
        Line::Stream(stream) => {
            let icon = if stream.plays {
                speaker(stream.level)
            } else {
                microphone(stream.level)
            };

            level(
                at,
                icon,
                &stream_title(stream),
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
    name: &str,
    slider: Slider,
    Level { volume, muted }: Level,
    ring: bool,
) -> Rectangle {
    let tone = if muted {
        theme::island().on_surface_variant
    } else {
        theme::island().primary
    };

    let app = matches!(at, At::Stream(_));
    let icon = list::badge(icon, !muted && !app)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Toggle, "mute").checked(muted))
        .on_click(super::super::on_left(move || {
            super::click(Act::Press(at.clone()));
        }));

    let mut words = children![
        Text::new(name)
            .size(theme::text::LABEL)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide()
    ];
    if muted {
        words.insert(
            0,
            Box::new(list::label("Muted").color(theme::signals().critical)),
        );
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
        .fill(if ring || !app {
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
        Some((
            match direction {
                Direction::Output => "Default output",
                Direction::Input => "Default input",
            },
            false,
        ))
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
        Box::new(
            Rectangle::new()
                .width(BADGE)
                .height(BADGE)
                .align_child(Center, Center)
                .child(icon.on(18.0, theme::island().on_surface_variant)),
        ),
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
    fn scrolled_routes_keep_direction_and_app_without_repeating_the_stream_title() {
        let mut stream = Stream {
            node: Node::of(1),
            app: "LibreWolf".into(),
            title: Some("Concert".into()),
            plays: true,
            level: Level {
                volume: 50,
                muted: false,
            },
            target: Some(Node::of(2)),
        };
        assert_eq!(route_title(&stream), "Output · LibreWolf");
        assert_eq!(stream_title(&stream), "LibreWolf · Concert");
        stream.plays = false;
        stream.title = Some(stream.app.clone());
        assert_eq!(route_title(&stream), "Mic · LibreWolf");
        let mixer = Mixer {
            streams: vec![stream],
            ..Mixer::default()
        };
        for apps_only in [false, true] {
            assert_eq!(
                rows(&mixer, apps_only),
                vec![
                    vec![(At::Stream(Node::of(1)), 0.5)],
                    vec![(At::Route(Node::of(1)), 0.5)]
                ]
            );
        }
    }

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
