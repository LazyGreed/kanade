//! Playback and recording share a row model for painting, navigation and scrolling.

use kanade_runtime::service::Service as _;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{Center, Column, Cursor, End, Parent, Rectangle, Row, Text, Widget, children};

use crate::sources::pulse::Audio;

use super::WIDTH;
use super::focus::{Act, At, Focus, Subsurface};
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
    Stream(&'a Stream, usize, usize),
    Choice(&'a Stream, Option<&'a Device>),

    // the app's output or microphone
    Route(&'a Stream, &'a [Device], bool),
}

impl Line<'_> {
    // what the row is, for the pointer to follow as the rows reorder
    fn identity(self) -> (u8, Option<Node>, Option<Node>) {
        match self {
            Line::Speaker => (0, None, None),
            Line::Microphone => (1, None, None),
            Line::Device(device, Direction::Output) => (2, Some(device.node), None),
            Line::Device(device, Direction::Input) => (3, Some(device.node), None),
            Line::Stream(stream, ..) => (4, Some(stream.node), None),
            Line::Route(stream, ..) => (5, Some(stream.node), None),
            Line::Choice(stream, d) => (6, Some(stream.node), d.map(|d| d.node)),
        }
    }
    fn at(self) -> At {
        match self {
            Line::Speaker => At::Speaker,
            Line::Microphone => At::MicrophoneLevel,
            Line::Device(device, Direction::Output) => At::Output(device.node),
            Line::Device(device, Direction::Input) => At::Input(device.node),
            Line::Stream(stream, ..) => At::Stream(stream.node),
            Line::Route(stream, ..) => At::Route(stream.node),
            Line::Choice(stream, d) => At::Destination(stream.node, d.map(|d| d.node)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub direction: Direction,
    pub playback_apps: bool,
    pub recording_apps: bool,
    pub picker: Option<Node>,
}
pub const PLAYBACK: View = View {
    direction: Direction::Output,
    playback_apps: false,
    recording_apps: false,
    picker: None,
};
impl View {
    fn apps_only(self) -> bool {
        if self.direction == Direction::Output {
            self.playback_apps
        } else {
            self.recording_apps
        }
    }
}

pub fn press(mut focus: Focus, at: At, mixer: &Mixer) -> Focus {
    let Some(Subsurface::Audio(mut view)) = focus.sub else {
        return focus;
    };
    match at {
        At::Tab(direction) => view.direction = direction,
        At::AppsOnly => match view.direction {
            Direction::Output => view.playback_apps = !view.playback_apps,
            Direction::Input => view.recording_apps = !view.recording_apps,
        },
        At::Route(node) => {
            if view.picker == Some(node) {
                return focus.out();
            }
            view.picker = Some(node);
            let lines = lines(mixer, view);
            let target = At::Destination(node, None);
            let Some(index) = lines.iter().position(|l| l.at() == target) else {
                return focus;
            };
            // Reveal the first devices as well as the reset action when opening near the bottom.
            let last = lines[index..]
                .iter()
                .take(3)
                .take_while(|line| matches!(line, Line::Choice(..)))
                .count();
            focus.offset = list::ROOMY.reveal(focus.offset, index + last - 1, lines.len());
            return focus.audio_view(view, target);
        }
        At::Destination(node, device) if view.picker == Some(node) => {
            if lines(mixer, view).iter().any(|line| line.at() == at) {
                crate::sources::audio::ask_route(node, device);
                let mut closed = focus.out();
                view.picker = None;
                let rows = lines(mixer, view);
                if let Some(index) = rows.iter().position(|l| l.at() == At::Route(node)) {
                    closed.offset = list::ROOMY.reveal(closed.offset, index, rows.len());
                }
                return closed;
            }
            return focus;
        }
        _ => return focus,
    }
    focus.offset = 0.0;
    view.picker = None;
    focus.audio_view(view, at)
}

fn lines(mixer: &Mixer, view: View) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let (level, devices) = match view.direction {
        Direction::Output => (Line::Speaker, &mixer.outputs),
        Direction::Input => (Line::Microphone, &mixer.inputs),
    };
    if !view.apps_only() && !devices.is_empty() {
        lines.push(level);
        lines.extend(
            devices
                .iter()
                .map(|device| Line::Device(device, view.direction)),
        );
    }
    // The mixer orders streams by direction, application and node id.
    for group in mixer
        .streams
        .chunk_by(|a, b| a.plays == b.plays && a.app == b.app)
    {
        if group[0].plays != (view.direction == Direction::Output) {
            continue;
        }
        for (i, stream) in group.iter().enumerate() {
            let open = view.picker == Some(stream.node);
            lines.push(Line::Stream(stream, i + 1, group.len()));
            lines.push(Line::Route(stream, devices, open));
            if open {
                lines.push(Line::Choice(stream, None));
                lines.extend(devices.iter().map(|d| Line::Choice(stream, Some(d))));
            }
        }
    }
    lines
}

fn tab(direction: Direction, view: View, ring: Option<&At>) -> Rectangle {
    let (id, title) = match direction {
        Direction::Output => ("playback", "Playback"),
        Direction::Input => ("recording", "Recording"),
    };
    let active = view.direction == direction;
    let roles = theme::island();
    let at = At::Tab(direction);
    Rectangle::new()
        .width((WIDTH - list::HEADER - 104.0 - 18.0) / 2.0)
        .height(list::HEADER)
        .radius(theme::panel_radius(list::HEADER / 2.0))
        .fill(if active {
            roles.primary
        } else {
            roles.surface_container
        })
        .align_child(Center, Center)
        .focus_border(ring == Some(&at), active)
        .child(list::label(title).color(if active {
            roles.on_primary
        } else {
            roles.on_surface
        }))
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Tab, id).label(title).selected(active))
        .on_click(super::super::on_left(move || {
            super::click(Act::Press(at.clone()))
        }))
}

// its targets, one a row
pub fn rows(mixer: &Mixer, view: View) -> Vec<Vec<(At, f32)>> {
    lines(mixer, view)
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
    view: View,
    offset: f32,
    ring: Option<&At>,
) -> Column {
    let lines = lines(mixer, view);
    let apps_only = view.apps_only();

    let list: Box<dyn Widget> = if lines.is_empty() {
        let (icon, title, detail) = match (view.direction, apps_only) {
            (Direction::Output, true) => (
                Icon::Speaker(0),
                "No playback apps",
                "Apps appear when they play audio",
            ),
            (Direction::Input, true) => (
                Icon::Microphone,
                "No recording apps",
                "Apps appear when they record audio",
            ),
            (Direction::Output, false) => (
                Icon::Speaker(0),
                "No audio outputs",
                "Connect a speaker or check PipeWire",
            ),
            (Direction::Input, false) => (
                Icon::Microphone,
                "No audio inputs",
                "Connect a microphone or check PipeWire",
            ),
        };
        Box::new(list::ROOMY.state(icon, title, detail))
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
    let header = Row::new(children![
        list::back(ring == Some(&At::Back)),
        tab(Direction::Output, view, ring),
        tab(Direction::Input, view, ring),
        filter
    ])
    .gap(6.0)
    .align(Center);
    Column::new(vec![Box::new(header) as Box<dyn Widget>, list])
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

fn route(stream: &Stream, devices: &[Device], expanded: bool, at: At, ring: bool) -> Rectangle {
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
        children![if expanded {
            Icon::Back.draw(16.0)
        } else {
            Icon::Forward.draw(16.0)
        }],
        ring,
        Some(at),
    )
    .semantics(|| {
        Semantics::new(Role::Button, "route")
            .label(action)
            .selected(expanded)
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
        Line::Route(stream, devices, expanded) => route(stream, devices, expanded, at, ring),
        Line::Choice(stream, device) => {
            let selected = stream.target == device.map(|d| d.node);
            let name = device.map_or("System default", |d| d.name.as_str());
            let mut trailing = Vec::<Box<dyn Widget>>::new();
            if selected {
                trailing.push(Box::new(Icon::Check.on(ICON, theme::island().primary)));
            }
            list::row(
                Box::new(Rectangle::new().width(BADGE + 32.0).height(BADGE)),
                name,
                Some((&route_title(stream), false)),
                trailing,
                ring,
                Some(at),
            )
            .semantics(|| {
                Semantics::new(Role::Button, "destination")
                    .content(format!("{} · {name}", stream_title(stream)))
                    .selected(selected)
            })
        }
        Line::Stream(stream, index, total) => {
            let mut title = stream_title(stream);
            if total > 1 {
                title = format!("{index}/{total} · {title}");
            }
            let icon = if stream.plays {
                speaker(stream.level)
            } else {
                microphone(stream.level)
            };

            level(
                at,
                icon,
                &title,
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
                rows(
                    &mixer,
                    View {
                        direction: Direction::Input,
                        recording_apps: apps_only,
                        ..PLAYBACK
                    }
                ),
                vec![
                    vec![(At::Stream(Node::of(1)), 0.5)],
                    vec![(At::Route(Node::of(1)), 0.5)]
                ]
            );
        }
    }

    #[test]
    fn tabs_keep_independent_filters_and_close_a_picker_without_routing() {
        let node = Node::of(1);
        let mixer = Mixer {
            streams: vec![Stream {
                node,
                app: "Call".into(),
                title: None,
                plays: true,
                level: Level {
                    volume: 60,
                    muted: false,
                },
                target: None,
            }],
            ..Mixer::default()
        };
        let focus = Focus::default()
            .of(1, true)
            .enter(Subsurface::Audio(PLAYBACK));
        let focus = press(focus, At::AppsOnly, &mixer);
        let focus = press(focus, At::Route(node), &mixer);
        let Some(Subsurface::Audio(view)) = focus.sub else {
            panic!()
        };
        let grid = focus.grid(rows(&mixer, view), false);
        assert_eq!(focus.ring(&grid), Some(At::Destination(node, None)));
        assert_eq!(
            press(
                focus.clone(),
                At::Destination(node, Some(node.again())),
                &mixer
            ),
            focus
        );
        let (focus, _) = focus.step(Key::Escape, &grid).unwrap();
        assert_eq!(focus.ring(&grid), Some(At::Route(node)));
        let focus = press(focus, At::Tab(Direction::Input), &mixer);
        let Some(Subsurface::Audio(recording)) = focus.sub else {
            panic!()
        };
        assert!(!recording.apps_only());
        assert!(rows(&mixer, recording).is_empty());
        assert_eq!(
            press(focus, At::Tab(Direction::Output), &mixer).sub,
            Some(Subsurface::Audio(View {
                playback_apps: true,
                ..PLAYBACK
            }))
        );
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
            streams: vec![stream(1, true), stream(2, true)],
            ..Mixer::default()
        };
        let view = View {
            playback_apps: true,
            ..PLAYBACK
        };
        let focus = Focus::default().of(1, true).enter(Subsurface::Audio(view));
        let grid = focus.grid(rows(&mixer, view), false);
        let (focus, _) = focus.step(Key::Down, &grid).unwrap();
        let (focus, _) = focus.step(Key::Down, &grid).unwrap();
        mixer.streams.swap(0, 1);
        let grid = focus.grid(rows(&mixer, view), false);
        assert_eq!(focus.ring(&grid), Some(At::Stream(Node::of(2))));
        mixer.streams.remove(0);
        let grid = focus.grid(rows(&mixer, view), false);
        let (focus, action) = focus.step(Key::Enter, &grid).unwrap();
        assert_eq!(action, None);
        assert_eq!(focus.ring(&grid), Some(At::Stream(Node::of(1))));
    }
}
