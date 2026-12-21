//! Playback and recording share a row model for painting, navigation and scrolling.

use std::time::{Duration, Instant};

use kanade_runtime::service::Service as _;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, End, Parent, Rectangle, Row, Stack, Text, Widget, children, clock,
    request_frame,
};

use crate::sources::pulse::Audio;

use super::WIDTH;
use super::focus::{Act, At, Focus, Subsurface};
use super::list::{self, BADGE, GAP, ICON, ICON_GAP, ROW_INSET};
use super::motion::{self, Control};
use crate::icon::Icon;
use crate::island::motion::{Mode, Spring};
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
    Choice(&'a Stream, Option<&'a Device>, usize),
    CopyPlayback(&'a Stream, Option<&'a Device>, usize),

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
            Line::Choice(stream, d, _) => (6, Some(stream.node), d.map(|d| d.node)),
            Line::CopyPlayback(stream, ..) => (7, Some(stream.node), None),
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
            Line::Choice(stream, d, _) => At::Destination(stream.node, d.map(|d| d.node)),
            // Streams cannot be devices. The stream itself identifies the picker’s
            // copy action in the focus grid and never reaches pw-metadata.
            Line::CopyPlayback(stream, ..) => At::Destination(stream.node, Some(stream.node)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub direction: Direction,
    pub playback_apps: bool,
    pub recording_apps: bool,
    pub picker: Option<Node>,
    pub(super) slide: Option<Spring<1>>,
}
pub const PLAYBACK: View = View {
    direction: Direction::Output,
    playback_apps: false,
    recording_apps: false,
    picker: None,
    slide: None,
};
impl View {
    fn select(&mut self, direction: Direction, now: Instant, mode: Mode, response: Duration) {
        if self.direction == direction {
            return;
        }
        let slide = self
            .slide
            .get_or_insert_with(|| Spring::new([position(self.direction)], mode));
        slide.aim([position(direction)], response, mode, now);
        self.direction = direction;
    }

    fn indicator(&self, now: Instant, mode: Mode) -> (f32, bool) {
        if let Some(slide) = &self.slide
            && mode != Mode::Reduced
            && !slide.settled_in(mode, now)
        {
            return (slide.at_in(mode, now)[0].clamp(0.0, SEGMENT), true);
        }
        (position(self.direction), false)
    }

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
        At::Tab(direction) => {
            let config = crate::config::get();
            view.select(
                direction,
                clock::now(),
                config.island.motion,
                config.animation_duration(Duration::from_millis(95)),
            );
        }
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
            if let Some(line) = lines(mixer, view).into_iter().find(|line| line.at() == at) {
                match line {
                    Line::CopyPlayback(..) => mixer.copy_playback(node),
                    Line::Choice(..) => crate::sources::audio::ask_route(node, device),
                    _ => return focus,
                }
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
                lines.push(Line::Choice(stream, None, 0));
                for (i, device) in devices.iter().enumerate() {
                    lines.push(Line::Choice(stream, Some(device), i + 1));
                }
                if stream.plays
                    && group.len() > 1
                    && !stream.app.is_empty()
                    && stream.level.volume <= 100
                {
                    let output = devices.iter().find(|d| Some(d.node) == stream.target);
                    if stream.target.is_none() || output.is_some() {
                        lines.push(Line::CopyPlayback(stream, output, group.len()));
                    }
                }
            }
        }
    }
    lines
}

const FILTER: f32 = 104.0;
const HEADER_GAP: f32 = 6.0;
const SEGMENT: f32 = (WIDTH - list::HEADER - FILTER - 2.0 * HEADER_GAP) / 2.0;
const COUNT: f32 = 30.0;
const COUNT_GAP: f32 = 5.0;

fn position(direction: Direction) -> f32 {
    match direction {
        Direction::Output => 0.0,
        Direction::Input => SEGMENT,
    }
}

fn counts(mixer: &Mixer) -> (usize, usize) {
    let playback = mixer.streams.iter().filter(|s| s.plays).count();
    (playback, mixer.streams.len() - playback)
}

fn count_label(count: usize) -> String {
    if count > 99 {
        "99+".into()
    } else {
        count.to_string()
    }
}

fn count_text(count: usize) -> Text {
    Text::new(count_label(count))
        .size(11.0)
        .weight(theme::text::SEMIBOLD)
        .tabular()
}

fn tab(direction: Direction, active: bool, count: usize, ring: Option<&At>) -> Rectangle {
    let (id, title) = match direction {
        Direction::Output => ("playback", "Playback"),
        Direction::Input => ("recording", "Recording"),
    };
    let roles = theme::island();
    let at = At::Tab(direction);
    let (fill, ink) = if active {
        (roles.primary, roles.on_primary)
    } else {
        (roles.surface_container_high, roles.on_surface_variant)
    };
    let badge = Rectangle::new()
        .width(COUNT)
        .height(16.0)
        .radius(theme::panel_radius(8.0))
        .fill(fill)
        .align_child(Center, Center)
        .child(count_text(count).color(ink));
    Rectangle::new()
        .width(SEGMENT)
        .height(list::HEADER)
        .radius(theme::panel_radius(list::HEADER / 2.0))
        .align_child(Center, Center)
        .focus_border(ring == Some(&at), false)
        .child(
            Row::new(children![
                list::label(title).color(if active {
                    roles.on_surface
                } else {
                    roles.on_surface_variant
                }),
                badge
            ])
            .gap(COUNT_GAP)
            .align(Center),
        )
        .cursor(Cursor::Pointer)
        .semantics(|| {
            let unit = if count == 1 { "stream" } else { "streams" };
            Semantics::new(Role::Tab, id)
                .label(format!("{title}, {count} {unit}"))
                .selected(active)
                .focused(ring == Some(&at))
        })
        .on_click(super::super::on_left(move || {
            super::click(Act::Press(at.clone()))
        }))
}

fn tabs(mixer: &Mixer, view: View, ring: Option<&At>) -> Rectangle {
    let roles = theme::island();
    let (playback, recording) = counts(mixer);
    let (x, moving) = view.indicator(clock::now(), crate::config::get().island.motion);
    if moving {
        request_frame();
    }
    let indicator = Rectangle::new()
        .width(SEGMENT - 4.0)
        .height(list::HEADER - 4.0)
        .radius(theme::panel_radius(list::HEADER / 2.0 - 2.0))
        .translate(x + 2.0, 2.0);
    let indicator = if let Some(p) = theme::paper() {
        indicator.fill(p.paper).border(1.0, p.graphite)
    } else {
        indicator.fill(theme::over(
            theme::faded(roles.primary, 0.22),
            roles.surface_container,
        ))
    };
    let buttons = Row::new(children![
        tab(
            Direction::Output,
            view.direction == Direction::Output,
            playback,
            ring
        ),
        tab(
            Direction::Input,
            view.direction == Direction::Input,
            recording,
            ring
        )
    ]);
    Rectangle::new()
        .width(2.0 * SEGMENT)
        .height(list::HEADER)
        .radius(theme::panel_radius(list::HEADER / 2.0))
        .fill(roles.surface_container)
        .child(
            Stack::new(children![indicator, buttons])
                .width(2.0 * SEGMENT)
                .height(list::HEADER),
        )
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
        let reveal = view
            .picker
            .map_or(0.0, |node| motion::sample(Control::Route(node), 1.0));

        Box::new(list::ROOMY.list(lines.len(), offset, |index| {
            let line = lines[index];

            Box::new(
                row(line, &defaults, switching, ring == Some(&line.at()), reveal)
                    .identity(line.identity()),
            )
        }))
    };

    let roles = theme::island();
    let (fill, ink) = if apps_only {
        (roles.primary, roles.on_primary)
    } else {
        (roles.surface_container, roles.on_surface)
    };
    let mut parts = children![list::label("Apps only").color(ink)];
    if apps_only {
        parts.insert(0, Box::new(Icon::Check.on(14.0, ink)));
    }
    let filter = Rectangle::new()
        .width(FILTER)
        .height(list::HEADER)
        .radius(theme::panel_radius(list::HEADER / 2.0))
        .fill(fill)
        .border(
            1.0,
            if apps_only {
                roles.primary
            } else {
                roles.outline
            },
        )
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
        tabs(mixer, view, ring),
        filter
    ])
    .gap(HEADER_GAP)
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
    let disclosure = motion::sample(Control::Route(stream.node), f32::from(expanded));
    let chevron = if expanded { Icon::Back } else { Icon::Forward };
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
        children![chevron.draw(16.0).translate(-6.0 * disclosure, 0.0)],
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

fn row(
    line: Line,
    defaults: &Defaults,
    switching: Switching,
    ring: bool,
    reveal: f32,
) -> Rectangle {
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
        Line::Choice(stream, device, index) => {
            let selected = stream.target == device.map(|d| d.node);
            let name = device.map_or("System default", |d| d.name.as_str());
            let mut trailing = Vec::<Box<dyn Widget>>::new();
            if selected {
                trailing.push(Box::new(Icon::Check.on(ICON, theme::island().primary)));
            }
            // Slide the label inside its full, stationary hit target.
            let indent = BADGE + 16.0 + 16.0 * motion::choice_reveal(reveal, index);
            list::row(
                Box::new(Rectangle::new().width(indent).height(BADGE)),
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
        Line::CopyPlayback(stream, output, count) => {
            let name = output.map_or("System default", |d| d.name.as_str());
            let title = format!("Copy volume and output to all {count} streams");
            let detail = format!("{}% · {name} · {}", stream.level.volume, stream.app);
            list::row(
                Box::new(list::badge(Icon::Speaker(stream.level.volume), false)),
                &title,
                Some((&detail, false)),
                vec![],
                ring,
                Some(at),
            )
            .semantics(|| {
                Semantics::new(Role::Button, "copy-playback")
                    .label(title)
                    .content(detail)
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

    use kanade_runtime::{Key, Size};

    #[test]
    fn mixer_shortcuts_reveal_the_tab_and_clear_scrolled_routes() {
        for sub in [
            None,
            Some(Subsurface::Wifi),
            Some(Subsurface::Bluetooth),
            Some(Subsurface::Focus),
        ] {
            let mut focus = Focus::default().of(1, true);
            focus.sub = sub;
            let grid = focus.grid(vec![], false);
            for digit in ['1', '2'] {
                assert!(focus.clone().step(Key::Shortcut(digit), &grid).is_none());
            }
        }
        let mut focus = Focus::default().of(1, false).enter(Subsurface::Audio(View {
            picker: Some(Node::of(1)),
            playback_apps: true,
            ..PLAYBACK
        }));
        let grid = focus.grid(vec![], false);
        for key in [Key::Character('1'), Key::Character('2'), Key::Shortcut('3')] {
            assert!(focus.clone().step(key, &grid).is_none());
        }
        for (digit, direction) in [('2', Direction::Input), ('1', Direction::Output)] {
            focus.offset = 100.0;
            let (next, action) = focus.step(Key::Shortcut(digit), &grid).unwrap();
            assert_eq!(action, Some(Act::Press(At::Tab(direction))));
            focus = super::super::act(next, action.unwrap(), 1);
            assert_eq!(focus.offset, 0.0);
            assert_eq!(focus.ring(&grid), Some(At::Tab(direction)));
            let Some(Subsurface::Audio(view)) = focus.sub else {
                panic!()
            };
            assert_eq!(view.direction, direction);
            assert_eq!(view.picker, None);
            assert_eq!(view.apps_only(), direction == Direction::Output);
        }
    }

    #[test]
    fn header_fits_both_counts_and_the_checked_filter() {
        assert_eq!(list::HEADER + 2.0 * (HEADER_GAP + SEGMENT) + FILTER, WIDTH);
        let width = |text: Text| match text.width() {
            Size::Fixed(value) => value.ceil(),
            _ => panic!("expected a measured label"),
        };
        for title in ["Playback", "Recording"] {
            assert!(width(list::label(title)) + COUNT_GAP + COUNT + 12.0 <= SEGMENT);
        }
        assert!(width(list::label("Apps only")) + 14.0 + 4.0 + 12.0 <= FILTER);
        for count in [0, 1, 88, 99, 100, usize::MAX] {
            assert!(width(count_text(count)) + 4.0 <= COUNT);
        }
        assert_eq!(count_label(0), "0");
        assert_eq!(count_label(99), "99");
        assert_eq!(count_label(100), "99+");
        assert_eq!(count_label(usize::MAX), "99+");
    }

    #[test]
    fn indicator_reverses_in_place_and_stops_requesting_frames() {
        let start = Instant::now();
        let response = Duration::from_millis(95);
        let mut view = PLAYBACK;
        assert_eq!(view.indicator(start, Mode::Spring), (0.0, false));
        view.select(Direction::Input, start, Mode::Spring, response);
        let now = start + Duration::from_millis(40);
        let (x, moving) = view.indicator(now, Mode::Spring);
        assert!(moving && x > 0.0 && x < SEGMENT);
        assert_eq!(view.indicator(now, Mode::Reduced), (SEGMENT, false));
        view.select(Direction::Output, now, Mode::Spring, response);
        assert_eq!(view.indicator(now, Mode::Spring), (x, true));
        let end = now + Duration::from_millis(300);
        assert_eq!(view.indicator(end, Mode::Spring), (0.0, false));
        view.select(Direction::Input, end, Mode::Reduced, response);
        assert_eq!(view.indicator(end, Mode::Reduced), (SEGMENT, false));
        assert_eq!(view.indicator(end, Mode::Spring), (SEGMENT, false));
    }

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
        let Some(Subsurface::Audio(playback)) =
            press(focus, At::Tab(Direction::Output), &mixer).sub
        else {
            panic!()
        };
        assert_eq!(
            View {
                slide: None,
                ..playback
            },
            View {
                playback_apps: true,
                ..PLAYBACK
            }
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
        let mut mixer = Mixer::default();
        assert_eq!(counts(&mixer), (0, 0));
        mixer.streams = vec![stream(1, true), stream(2, true), stream(3, false)];
        assert_eq!(counts(&mixer), (2, 1));
        let view = View {
            playback_apps: true,
            ..PLAYBACK
        };
        let picker = View {
            picker: Some(Node::of(1)),
            ..view
        };
        let copy = At::Destination(Node::of(1), Some(Node::of(1)));
        assert!(lines(&mixer, picker).iter().any(|line| line.at() == copy));
        assert!(!lines(&mixer, view).iter().any(|line| line.at() == copy));
        let focus = Focus::default().of(1, true).enter(Subsurface::Audio(view));
        let grid = focus.grid(rows(&mixer, view), false);
        let (focus, _) = focus.step(Key::Down, &grid).unwrap();
        let (focus, _) = focus.step(Key::Down, &grid).unwrap();
        mixer.streams.swap(0, 1);
        let grid = focus.grid(rows(&mixer, view), false);
        assert_eq!(focus.ring(&grid), Some(At::Stream(Node::of(2))));
        mixer.streams.remove(0);
        let open = Focus::default()
            .of(1, true)
            .enter(Subsurface::Audio(picker));
        assert_eq!(press(open.clone(), copy, &mixer), open);
        assert_eq!(counts(&mixer), (1, 1));
        let grid = focus.grid(rows(&mixer, view), false);
        let (focus, action) = focus.step(Key::Enter, &grid).unwrap();
        assert_eq!(action, None);
        assert_eq!(focus.ring(&grid), Some(At::Stream(Node::of(1))));
    }
}
