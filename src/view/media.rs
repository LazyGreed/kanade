//! The Media forms, and the tiles, art and visualizer other forms borrow.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use kanade_runtime::MutexExt;
use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Button, Center, Color, Column, Cursor, Image, Padding, Parent, Rectangle, Row, Stack, Start,
    Text, Widget, children, request_frame,
};

use crate::config;
use crate::icon::{Icon, Slot};
use crate::island::activity::Track;
use crate::island::fade::{Dissolve, InPlace, swap};
use crate::island::motion::Mode;
use crate::island::presentation::Presentation;
use crate::look::Visualizer;
use crate::sources::media::{self, Control};
use crate::sources::pulse::Audio;
use crate::sources::{playback, spectrum};
use crate::surfaces::slider::clamp_fraction;
use crate::theme::{self, ThemeRoles};

use super::forms::sized;
use super::shape::{shape, upright};
use super::standing::{stacked, stacked_tile};

/*
 * art, title, then whether it plays. The art is inset evenly top and bottom and further from the
 * body's round end, which would crowd its corner; the state mark keeps clear of the other end
 */
pub(super) fn media_compact(change: Change, _now: Instant) -> Rectangle {
    if upright() {
        return stacked(children![
            change.art(stacked_tile(), theme::radius::ART_COMPACT),
            state(change, change.accent()),
        ]);
    }

    let shape = shape(Presentation::Compact);
    let inset = 6.0;
    let lead = 10.0;

    sized(Presentation::Compact)
        .padding(Padding {
            top: 0.0,
            right: 14.0,
            bottom: 0.0,
            left: lead,
        })
        .align_child(Start, Center)
        .child(
            Row::new(children![
                change.art(shape.height - 2.0 * inset, theme::radius::ART_COMPACT),
                change
                    .line(|track| &track.title, theme::island().on_surface)
                    .size(theme::text::LABEL)
                    .weight(theme::text::SEMIBOLD)
                    .elide(),
                state(change, change.accent()),
            ])
            .width(Parent)
            .gap(9.0)
            .align(Center),
        )
}

const PEEK_BUTTON: f32 = 30.0;
const PEEK_GAP: f32 = 8.0;
const PEEK_TIMELINE_HEIGHT: f32 = 9.0;
const PEEK_TIMELINE_GAP: f32 = 1.0;

// Keep at least 96px for the title beside the controls.
fn peek_slots(room: f32) -> std::ops::Range<usize> {
    if room >= 96.0 + 3.0 * PEEK_BUTTON {
        0..3
    } else if room >= 96.0 + PEEK_BUTTON {
        1..2
    } else {
        0..0
    }
}

fn peek_button(
    target: media::PeekTarget,
    control: Option<Control>,
    icon: Icon,
    name: &'static str,
) -> Rectangle {
    let roles = theme::island();
    let enabled = control.is_some();
    let ink = if enabled {
        roles.on_surface
    } else {
        theme::faded(roles.on_surface, theme::DISABLED)
    };
    // Even disabled buttons take the click so it cannot expand the island underneath.
    let button = Rectangle::new()
        .width(PEEK_BUTTON)
        .height(PEEK_BUTTON)
        .identity(("media-peek", &target, name, enabled))
        .align_child(Center, Center)
        .semantics(|| Semantics::new(Role::Button, name).disabled(!enabled))
        .on_click(move |button| {
            if button == Button::Left
                && let Some(control) = &control
            {
                media::press(target.clone(), control.clone());
            }
        })
        .child(match icon {
            Icon::Play | Icon::Pause => icon.changing(Slot::Playback, 16.0, ink),
            _ => icon.on(16.0, ink),
        });
    if enabled {
        button.cursor(Cursor::Pointer)
    } else {
        button
    }
}

fn peek_volume() -> Rectangle {
    let audio = Audio::read();
    let muted = audio.muted();
    let icon = if muted {
        Icon::SpeakerMuted
    } else {
        Icon::Speaker(audio.volume())
    };
    Rectangle::new()
        .width(PEEK_BUTTON)
        .height(PEEK_BUTTON)
        .identity(("peek-mute", muted))
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Toggle, "mute").checked(muted))
        .on_click(|button| {
            if button == Button::Left && crate::modules::on("audio") {
                Audio::toggle_mute();
            }
        })
        .child(icon.changing(Slot::PeekVolume, 16.0, theme::island().on_surface))
}

// 4 Hz cap: a ~100px peek progress bar moves <1px/sec on a typical track, so 250ms wakes
// keep it moving without spinning at the display's refresh rate.
const PEEK_TIMELINE_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Default)]
struct PeekTimelineTick;

impl Service for PeekTimelineTick {
    fn new() -> Self {
        Self
    }

    fn listen() {}
}

static PEEK_TIMELINE_NEXT: Mutex<Option<Instant>> = Mutex::new(None);
static PEEK_TIMELINE_WAKE: LazyLock<crate::reactor::WakeHandle> = LazyLock::new(|| {
    crate::reactor::schedule("peek-timeline", crate::reactor::Next::Wait, || {
        *PEEK_TIMELINE_NEXT.locked() = None;
        drop(PeekTimelineTick::write());
        crate::reactor::Next::Wait
    })
});

fn next_timeline_wake(scheduled: &mut Option<Instant>, now: Instant) -> Option<Instant> {
    if scheduled.is_some_and(|at| at > now) {
        return None;
    }
    let next = now + PEEK_TIMELINE_INTERVAL;
    *scheduled = Some(next);
    Some(next)
}

fn schedule_peek_timeline(now: Instant) -> bool {
    drop(PeekTimelineTick::read());
    let next = {
        let mut scheduled = PEEK_TIMELINE_NEXT.locked();
        next_timeline_wake(&mut scheduled, now)
    };
    if let Some(at) = next {
        PEEK_TIMELINE_WAKE.wake_at(at);
        true
    } else {
        false
    }
}

fn peek_timeline(peek: &media::PeekControls, width: f32, ink: Color, now: Instant) -> Rectangle {
    let timeline = peek.timeline;
    let fraction = timeline.fraction(now);
    let enabled = peek.can_seek && !timeline.length.is_zero();
    if timeline.rate > 0.0
        && fraction < 1.0
        && !timeline.length.is_zero()
        && config::get().island.motion != Mode::Reduced
    {
        schedule_peek_timeline(now);
    }
    let target = peek.target.clone();
    let rail = Rectangle::new()
        .width(width)
        .height(PEEK_TIMELINE_HEIGHT)
        .identity(("peek-timeline", &target, timeline.length, enabled))
        .align_child(Start, Center)
        .semantics(|| {
            Semantics::new(Role::Slider, "timeline")
                .level(fraction)
                .disabled(!enabled)
        })
        .on_click(|_| {})
        .child(super::bar(width, fraction, ink));
    if !enabled {
        return rail.opacity(theme::DISABLED);
    }
    rail.cursor(Cursor::Pointer).on_drag(move |point| {
        let at = clamp_fraction(point.x / width);
        media::peek_seek(target.clone(), timeline.length.mul_f64(f64::from(at)));
    })
}

pub(super) fn media_peek(change: Change, now: Instant, shared_art: bool) -> Rectangle {
    let shape = shape(Presentation::Peek);
    let art = shape.height - 2.0 * super::artwork::TOP;
    let lead = super::artwork::LEAD;
    let right = 12.0;
    let room = shape.width - lead - right - art - 2.0 * PEEK_GAP;
    let slots = peek_slots(room);
    let mut row = children![change.art_slot(art, theme::radius::ART_PEEK, shared_art)];
    if !slots.is_empty()
        && let Some(mut peek) = media::peek(change.to)
    {
        let volume = room >= 96.0 + 4.0 * PEEK_BUTTON && crate::modules::on("audio");
        let width = room - (slots.len() + usize::from(volume)) as f32 * PEEK_BUTTON;
        let timeline = peek_timeline(&peek, width, change.accent(), now);
        row.push(Box::new(
            Column::new(children![peek_lines(change), timeline])
                .width(Parent)
                .gap(PEEK_TIMELINE_GAP),
        ));
        let toggle = if change.to.playing {
            (Icon::Pause, "pause")
        } else {
            (Icon::Play, "play")
        };
        let icons = [(Icon::Previous, "previous"), toggle, (Icon::Next, "next")];
        let mut buttons: Vec<Box<dyn Widget>> = slots
            .map(|i| {
                let (icon, name) = icons[i];
                Box::new(peek_button(
                    peek.target.clone(),
                    peek.buttons[i].take(),
                    icon,
                    name,
                )) as Box<dyn Widget>
            })
            .collect();
        if volume {
            buttons.push(Box::new(peek_volume()));
        }
        row.push(Box::new(Row::new(buttons).align(Center)));
    } else {
        row.push(Box::new(peek_lines(change)));
    }

    sized(Presentation::Peek)
        .padding(Padding {
            top: 0.0,
            right,
            bottom: 0.0,
            left: lead,
        })
        .align_child(Start, Center)
        .child(Row::new(row).width(Parent).gap(PEEK_GAP).align(Center))
}

/*
 * the title over the artist; the artist's line is there even when it names none, so a track
 * without one stands where the one before it did and nothing moves
 */
fn peek_lines(change: Change) -> Column {
    Column::new(children![
        peek_title(change),
        change
            .line(|track| &track.artist, theme::island().on_surface_variant)
            .size(theme::text::LABEL_SMALL)
            .weight(theme::text::MEDIUM)
            .elide(),
    ])
    .width(Parent)
    .gap(0.0)
}

fn peek_title(change: Change) -> Text {
    change
        .line(|track| &track.title, theme::island().on_surface)
        .size(theme::text::LABEL)
        .weight(theme::text::SEMIBOLD)
        .elide()
}

/*
 * a track as it dissolves where it stands: the one it replaces still beneath, and how far
 * the new one has risen over it. Only a dissolve to the track drawn counts, since a Media Activity
 * that fades out whole has a Crossfade that moved on from it
 */
#[derive(Clone, Copy)]
pub(crate) struct Change<'a> {
    from: &'a [(Track, f32)],
    to: &'a Track,
    rise: f32,
    bars: Option<[u8; spectrum::BARS]>,
}

impl<'a> Change<'a> {
    pub(crate) fn of(to: &'a Track, dissolve: Option<&'a Dissolve<Track>>, now: Instant) -> Self {
        let settings = config::get();
        let bars = live(to.playing, settings.visualizer, settings.island.motion)
            .then(|| spectrum::sample(now))
            .flatten();
        Self::with_bars(to, dissolve, now, bars)
    }

    pub(crate) fn of_without_spectrum(
        to: &'a Track,
        dissolve: Option<&'a Dissolve<Track>>,
        now: Instant,
    ) -> Self {
        Self::with_bars(to, dissolve, now, None)
    }

    fn with_bars(
        to: &'a Track,
        dissolve: Option<&'a Dissolve<Track>>,
        now: Instant,
        bars: Option<[u8; spectrum::BARS]>,
    ) -> Self {
        match dissolve.filter(|dissolve| dissolve.target().in_place(to)) {
            Some(dissolve) => Self {
                from: dissolve.layers(now),
                to,
                rise: dissolve.rise(now),
                bars,
            },
            None => Self {
                from: &[],
                to,
                rise: 1.0,
                bars,
            },
        }
    }

    pub(crate) fn art_slot(self, side: f32, radius: f32, shared: bool) -> Stack {
        if shared {
            Stack::new(Vec::new()).width(side).height(side)
        } else {
            self.art(side, radius)
        }
    }

    // the new cover rises over the old, so no tile shows between them and nothing dips
    pub(crate) fn art(self, side: f32, radius: f32) -> Stack {
        let to = Rectangle::new()
            .width(side)
            .height(side)
            .opacity(self.rise)
            .child(cover(self.to, side, radius, zoom(self.bars)));

        let mut layers: Vec<Box<dyn Widget>> = Vec::with_capacity(self.from.len() + 1);
        for (track, opacity) in self.from {
            layers.push(Box::new(
                Rectangle::new()
                    .width(side)
                    .height(side)
                    .opacity(*opacity)
                    .child(art(track, side, radius)),
            ));
        }
        layers.push(Box::new(to));

        Stack::new(layers).width(side).height(side)
    }

    pub(crate) fn has_spectrum(self) -> bool {
        self.bars.is_some()
    }

    fn accent(self) -> Color {
        let to = accent(self.to);
        let Some(((base, _), overlays)) = self.from.split_first() else {
            return to;
        };
        // Replay interrupted covers in paint order. Even readable endpoints can mix too dark.
        let from = overlays.iter().fold(accent(base), |ink, (track, rise)| {
            theme::mix(ink, accent(track), *rise)
        });
        playback::fit(Some(theme::mix(from, to, self.rise)))
    }

    // what one line shows and how strongly; a line both tracks share stays as it is
    fn text(self, line: fn(&Track) -> &str) -> (&'a str, f32) {
        let from = self.from.iter().fold(None, |shown, (track, rise)| {
            Some(swap(shown, line(track), *rise))
        });

        swap(from, line(self.to), self.rise)
    }

    // one line of text, the old fading out before the new fades in at the same place
    pub(crate) fn line(self, line: fn(&Track) -> &str, color: Color) -> Text {
        let (text, opacity) = self.text(line);

        Text::new(text).color(theme::faded(color, opacity))
    }
}

fn live(playing: bool, style: Visualizer, motion: Mode) -> bool {
    playing && style != Visualizer::Off && motion != Mode::Reduced
}

// Bass drives the cover inside its fixed frame. The lower mids carry lighter percussion.
fn zoom(bars: Option<[u8; spectrum::BARS]>) -> f32 {
    let [bass, low_mid, ..] = bars.unwrap_or_default();
    let strength = (0.8 * f32::from(bass) + 0.2 * f32::from(low_mid)) / f32::from(spectrum::PEAK);
    1.0 + 0.07 * strength.min(1.0)
}

fn art(track: &Track, side: f32, radius: f32) -> Stack {
    cover(track, side, radius, 1.0)
}

// Only the picture moves. Its placeholder and outline stay put while it decodes.
fn cover(track: &Track, side: f32, radius: f32, zoom: f32) -> Stack {
    let roles = theme::island();

    tile_with(
        track.art.as_deref(),
        Icon::Music.on(side * 0.5, roles.on_surface_variant),
        side,
        radius,
        &roles,
        zoom,
        crate::surfaces::media::ART,
    )
}

// a picture over a quiet tile with a mark, like `art`
pub(crate) fn tile(
    picture: Option<&str>,
    mark: &str,
    side: f32,
    radius: f32,
    roles: &ThemeRoles,
) -> Stack {
    tile_with(
        picture,
        Text::new(mark)
            .size(side * 0.5)
            .color(roles.on_surface_variant),
        side,
        radius,
        roles,
        1.0,
        side,
    )
}

fn tile_with(
    picture: Option<&str>,
    mark: impl Widget + 'static,
    side: f32,
    radius: f32,
    roles: &ThemeRoles,
    zoom: f32,
    decode_side: f32,
) -> Stack {
    let tile = Rectangle::new()
        .width(side)
        .height(side)
        .radius(radius)
        .continuous()
        .fill(roles.surface_container_high)
        .align_child(Center, Center)
        .child(mark);

    let mut layers = children![tile];

    if let Some(path) = picture {
        // One cache key throughout the morph, including both endpoint tiles.
        let pixels = (decode_side * 2.0) as u32;

        let image = Rectangle::new()
            .width(side)
            .height(side)
            .fill(Image::cover(path).thumbnail(pixels, pixels));
        let picture = if zoom > 1.0 {
            Rectangle::new()
                .width(side)
                .height(side)
                .radius(radius)
                .continuous()
                .clip()
                .child(image.scale(zoom))
        } else {
            image.radius(radius).continuous()
        };
        layers.push(Box::new(picture));
    }

    // crisp 1px inner hairline so dark album art never merges invisibly into the Island surface
    layers.push(Box::new(
        Rectangle::new()
            .width(side)
            .height(side)
            .radius(radius)
            .continuous()
            .border(1.0, theme::faded(roles.on_surface, 0.14)),
    ));

    Stack::new(layers).width(side).height(side)
}

// seconds a playing track's disc takes to turn once, slow as a record
const TURN: f32 = 8.0;

// the longest step the disc turns by between two draws, so one after a long rest does not spin on
const STEP: f32 = 0.1;

// where the disc stands on each output, in degrees, and when it last turned; one output drawing it
// must not turn another's, so each keeps its own
static DISC: LazyLock<Mutex<HashMap<String, (Instant, f32)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/*
 * the cover as a disc in a Satellite on `output`: it turns clockwise while the track plays and
 * keeps its angle while paused, so pausing never snaps it back. Reduced motion holds it still
 */
pub(crate) fn disc(track: &Track, output: &str, side: f32, now: Instant) -> Rectangle {
    let angle = if track.art.is_some() {
        turn(track.playing, output, now)
    } else {
        0.0
    };

    Rectangle::new()
        .width(side)
        .height(side)
        .rotate(angle)
        .child(art(track, side, side / 2.0))
}

// the angle the disc on `output` stands at when drawn now, in degrees: each output has its own, so
// two showing it turn it once per refresh between them, not twice
fn turn(playing: bool, output: &str, now: Instant) -> f32 {
    let mut disc = DISC.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

    // the key is built only for an output the map does not hold yet, not on every frame it turns
    let entry = disc.entry(String::from(output)).or_insert((now, 0.0));
    let (last, angle) = *entry;

    let angle = if playing && config::get().island.motion != Mode::Reduced {
        request_frame();

        let step = now.saturating_duration_since(last).as_secs_f32().min(STEP);

        (angle + step * 360.0 / TURN) % 360.0
    } else {
        angle
    };

    *entry = (now.max(last), angle);

    angle
}

// the track's accent fitted to the island, or the neutral foreground for grey art and none
pub(crate) fn accent(track: &Track) -> Color {
    playback::fit(track.accent.map(|(r, g, b)| Color::rgb(r, g, b)))
}

// how tall the visualizer's row is
const TALL: f32 = 14.0;

pub(super) fn compact_state_width(playing: bool) -> f32 {
    if !playing {
        return 8.0;
    }
    match config::get().visualizer {
        Visualizer::Off => 13.0,
        Visualizer::Bars | Visualizer::Audio => 18.0,
        Visualizer::Wave => 23.0,
        Visualizer::Dots => 24.0,
    }
}

// gentle sqrt loudness curve so quiet audio still animates smoothly like iOS's waveform
fn waveform_curve(norm: f32) -> f32 {
    norm.clamp(0.0, 1.0).sqrt()
}

// outer bars carry a delicate depth taper while inner peak bars stand at full opacity
fn bar_opacity(index: usize, total: usize) -> f32 {
    if total <= 2 || (index > 0 && index + 1 < total) {
        1.0
    } else {
        0.82
    }
}

pub(crate) fn state(change: Change, ink: Color) -> Row {
    if !change.to.playing {
        let paused = theme::island().on_surface_variant;
        let bars = children![mark(3.0, 10.0, paused, 0.85), mark(3.0, 10.0, paused, 0.85)];
        return Row::new(bars).height(TALL).gap(2.5).align(Center);
    }

    let style = config::get().visualizer;
    // A disconnected monitor must not look like a sustained chord.
    let bars = change.bars.unwrap_or([0; spectrum::BARS]);
    match style {
        Visualizer::Bars | Visualizer::Audio => audio_bars(bars, ink),
        Visualizer::Wave => audio_wave(bars, ink),
        Visualizer::Dots => audio_dots(bars, ink),
        Visualizer::Off => {
            let color = theme::island().on_surface;
            let bars = children![
                mark(3.0, 7.0, color, 0.82),
                mark(3.0, 12.0, color, 1.0),
                mark(3.0, 9.0, color, 0.82),
            ];
            Row::new(bars).height(TALL).gap(2.0).align(Center)
        }
    }
}

// the 4 frequency bars the spectrum gave, each up to `TALL`
fn audio_bars(bars: [u8; spectrum::BARS], ink: Color) -> Row {
    let total = bars.len();
    let marks: Vec<Box<dyn Widget>> = bars
        .into_iter()
        .enumerate()
        .map(|(index, bar)| {
            Box::new(audio_bar(bar, ink, bar_opacity(index, total))) as Box<dyn Widget>
        })
        .collect();

    Row::new(marks).height(TALL).gap(2.0).align(Center)
}

fn audio_bar(bar: u8, ink: Color, opacity: f32) -> Rectangle {
    let level = f32::from(bar) / f32::from(spectrum::PEAK);
    mark(3.0, 3.5 + (TALL - 3.5) * level, ink, opacity)
}

// 7 wave bars interpolated from the spectrum's frequency bins
fn audio_wave(bars: [u8; spectrum::BARS], ink: Color) -> Row {
    let norm = |b: u8| waveform_curve(f32::from(b) / f32::from(spectrum::PEAK));
    let marks: Vec<Box<dyn Widget>> = (0..7)
        .map(|at| {
            let pos = at as f32 * 0.5;
            let idx = pos.floor() as usize;
            let frac = pos.fract();
            let val = if idx >= 3 {
                norm(bars[3])
            } else {
                norm(bars[idx]) * (1.0 - frac) + norm(bars[idx + 1]) * frac
            };
            let height = 3.0 + (TALL - 4.0) * val;

            Box::new(mark(2.0, height, ink, bar_opacity(at, 7))) as Box<dyn Widget>
        })
        .collect();

    Row::new(marks).height(TALL).gap(1.5).align(Center)
}

// 3 dots scaled and faded by bass, mids, and treble
fn audio_dots(bars: [u8; spectrum::BARS], ink: Color) -> Row {
    let norm = |b: u8| f32::from(b) / f32::from(spectrum::PEAK);
    let bass = norm(bars[0]);
    let mids = 0.5 * (norm(bars[1]) + norm(bars[2]));
    let treble = norm(bars[3]);

    let marks: Vec<Box<dyn Widget>> = [bass, mids, treble]
        .into_iter()
        .map(|val| {
            let side = 4.0 + 2.0 * val;
            let opacity = 0.35 + 0.65 * val;

            Box::new(
                Rectangle::new()
                    .width(6.0)
                    .height(6.0)
                    .align_child(Center, Center)
                    .child(mark(side, side, ink, opacity)),
            ) as Box<dyn Widget>
        })
        .collect();

    Row::new(marks).height(TALL).gap(3.0).align(Center)
}

// a rounded bar or dot of the visualizer
pub(super) fn mark(width: f32, height: f32, ink: Color, opacity: f32) -> Rectangle {
    Rectangle::new()
        .width(width)
        .height(height)
        .radius(width.min(height) / 2.0)
        .fill(ink)
        .opacity(opacity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanade_runtime::{Size, Widget};
    use std::time::Duration;

    #[test]
    fn media_peek_keeps_the_full_transport_and_title_beside_the_cover() {
        let side = crate::island::geometry::PEEK.height - 2.0 * super::super::artwork::TOP;
        let width = crate::island::geometry::PEEK.width;
        let room = width - super::super::artwork::LEAD - 12.0 - side - 2.0 * PEEK_GAP;
        assert_eq!(peek_slots(room), 0..3);
        assert!(room - 4.0 * PEEK_BUTTON >= 96.0);
        let track = Track::default();
        let change = Change::of(&track, None, Instant::now());
        for shared in [false, true] {
            let slot = change.art_slot(side, theme::radius::ART_PEEK, shared);
            assert_eq!(Widget::width(&slot), Size::Fixed(side));
            assert_eq!(Widget::height(&slot), Size::Fixed(side));
        }
    }

    #[test]
    fn peek_title_omits_the_visualizer_so_title_gets_full_width() {
        let track = Track {
            title: "Song".into(),
            artist: "Artist".into(),
            playing: true,
            ..Track::default()
        };
        let plain = Text::new("Song")
            .size(theme::text::LABEL)
            .weight(theme::text::SEMIBOLD)
            .elide();
        for bars in [None, Some([0, 50, 100, 25])] {
            let change = Change {
                from: &[],
                to: &track,
                rise: 1.0,
                bars,
            };
            assert_eq!(Widget::width(&peek_title(change)), Widget::width(&plain));
            assert_eq!(Widget::width(&peek_lines(change)), Size::Parent);
        }
    }

    #[test]
    fn peek_gives_up_skips_before_squeezing_the_title() {
        assert_eq!(peek_slots(220.0), 0..3);
        assert_eq!(peek_slots(160.0), 1..2);
        assert!(peek_slots(120.0).is_empty());
    }

    #[test]
    fn audio_bars_renders_four_bars_sized_by_audio() {
        let ink = Color::rgb(255, 255, 255);
        let row = audio_bars([0, 50, 100, 25], ink);
        assert_eq!(Widget::width(&row), Size::Fixed(18.0));
        for (level, height) in [(0, 3.5), (50, 8.75), (100, TALL)] {
            assert_eq!(
                Widget::height(&audio_bar(level, ink, 1.0)),
                Size::Fixed(height)
            );
        }
        assert_eq!(Widget::height(&row), Size::Fixed(TALL));
    }

    #[test]
    fn audio_wave_renders_seven_interpolated_bars() {
        let row = audio_wave([0, 50, 100, 25], Color::rgb(255, 255, 255));
        assert_eq!(Widget::height(&row), Size::Fixed(TALL));
    }

    #[test]
    fn audio_dots_renders_three_dots_for_bass_mids_treble() {
        let row = audio_dots([0, 50, 100, 25], Color::rgb(255, 255, 255));
        assert_eq!(Widget::height(&row), Size::Fixed(TALL));
    }

    #[test]
    fn state_paused_renders_pause_mark() {
        let track = Track::default();
        let row = state(
            Change::of(&track, None, Instant::now()),
            Color::rgb(255, 255, 255),
        );
        assert_eq!(Widget::height(&row), Size::Fixed(TALL));
    }

    #[test]
    fn live_and_unavailable_audio_keep_the_same_meter_slot() {
        let track = Track {
            playing: true,
            ..Track::default()
        };
        for bars in [None, Some([10, 40, 70, 100]), Some([0; 4])] {
            let change = Change {
                from: &[],
                to: &track,
                rise: 1.0,
                bars,
            };
            assert_eq!(change.has_spectrum(), bars.is_some());
            let row = state(change, Color::rgb(255, 255, 255));
            assert_eq!(Widget::height(&row), Size::Fixed(TALL));
        }
    }

    #[test]
    fn a_third_track_keeps_both_covers_and_the_displayed_line() {
        let song = |title: &str| Track {
            title: title.into(),
            artist: "Artist".into(),
            art: Some(title.into()),
            ..Track::default()
        };
        let start = Instant::now();
        let response = Duration::from_millis(100);
        for elapsed in [49, 51] {
            let mut track = Dissolve::new(song("A"), Mode::Reduced);
            track.to(song("B"), response, start);
            let now = start + Duration::from_millis(elapsed);
            let before = Change::of(track.target(), Some(&track), now);
            let rise = before.rise;
            let (title, opacity) = before.text(|track| &track.title);
            assert_eq!(title, if elapsed < 50 { "A" } else { "B" });
            assert!(opacity > 0.0 && opacity < 0.1);

            track.to(song("C"), response, now);
            let after = Change::of(track.target(), Some(&track), now);
            assert_eq!(after.from, &[(song("A"), 1.0), (song("B"), rise)]);
            assert_eq!(after.rise, 0.0);
            assert_eq!(
                after.text(|track| &track.title),
                (if elapsed < 50 { "A" } else { "B" }, opacity)
            );
            assert_eq!(after.text(|track| &track.artist), ("Artist", 1.0));

            let end = Change::of(track.target(), Some(&track), now + response);
            assert!(end.from.is_empty());
            assert_eq!(end.text(|track| &track.title), ("C", 1.0));
        }
    }

    #[test]
    fn accent_follows_the_cover_mix_across_a_skip_to_missing_art() {
        let song = |art: &str, accent| Track {
            art: Some(art.into()),
            accent: Some(accent),
            ..Track::default()
        };
        let a = song("A", (255, 100, 90));
        let b = song("B", (50, 255, 120));
        let start = Instant::now();
        let response = Duration::from_millis(100);
        let mut track = Dissolve::new(a.clone(), Mode::Reduced);
        track.to(b.clone(), response, start);
        let now = start + response / 2;
        let before = Change::of(track.target(), Some(&track), now);
        let ink = before.accent();
        let mixed = theme::mix(accent(&a), accent(&b), before.rise);
        assert_eq!(ink, playback::fit(Some(mixed)));

        track.to(Track::default(), response, now);
        assert_eq!(Change::of(track.target(), Some(&track), now).accent(), ink);
        let end = Change::of(track.target(), Some(&track), now + response);
        assert_eq!(end.accent(), playback::fit(None));
    }

    #[test]
    fn capture_requires_motion_and_a_playing_track() {
        for style in [
            Visualizer::Audio,
            Visualizer::Bars,
            Visualizer::Wave,
            Visualizer::Dots,
        ] {
            assert!(live(true, style, Mode::Spring));
            assert!(!live(false, style, Mode::Spring));
            assert!(!live(true, style, Mode::Reduced));
        }
        assert!(!live(true, Visualizer::Off, Mode::Spring));
    }

    #[test]
    fn cover_responds_to_low_bands_and_rests_at_native_size() {
        assert_eq!(zoom(None), 1.0);
        assert_eq!(zoom(Some([0; 4])), 1.0);
        assert_eq!(zoom(Some([0, 0, 100, 100])), 1.0);
        let beat = zoom(Some([100, 0, 0, 0]));
        assert!(beat > zoom(Some([0, 100, 0, 0])));
        assert!(beat < zoom(Some([100; 4])));
        assert_eq!(zoom(Some([100; 4])), 1.07);
    }

    /*
     * the defect this keys the angle by output for: one process-wide angle turned twice per
     * refresh when two monitors drew the disc, so it spun at double speed on both
     */
    #[test]
    fn a_disc_on_one_output_turns_only_its_own_angle() {
        let t0 = Instant::now();
        let quarter = Duration::from_millis(500);

        assert_eq!(turn(true, "eDP-1", t0), 0.0);

        let one = turn(true, "eDP-1", t0 + quarter);

        assert!(one > 0.0);

        // a second output drawn now starts its own angle instead of taking this one's
        assert_eq!(turn(true, "HDMI-A-5", t0 + quarter), 0.0);

        // and the first keeps its own, rather than the two draws adding up
        assert_eq!(turn(true, "eDP-1", t0 + quarter), one);

        // each turns on from its own last draw: the second has stepped once, the first twice
        let first = turn(true, "eDP-1", t0 + 2 * quarter);
        let second = turn(true, "HDMI-A-5", t0 + 2 * quarter);

        assert!(first > one && second < first);

        // a paused track keeps the angle it had
        assert_eq!(turn(false, "eDP-1", t0 + 3 * quarter), first);
    }

    #[test]
    fn waveform_curve_lifts_quiet_levels_and_clamps_bounds() {
        assert_eq!(waveform_curve(-0.2), 0.0);
        assert_eq!(waveform_curve(0.0), 0.0);
        assert!((waveform_curve(0.25) - 0.5).abs() < 1e-6);
        assert_eq!(waveform_curve(1.5), 1.0);
    }

    #[test]
    fn bar_opacity_tapers_outer_bars_only() {
        assert!(bar_opacity(0, 4) < 1.0);
        assert_eq!(bar_opacity(1, 4), 1.0);
        assert_eq!(bar_opacity(2, 4), 1.0);
        assert!(bar_opacity(3, 4) < 1.0);
        assert_eq!(bar_opacity(0, 2), 1.0);
    }

    #[test]
    fn peek_timeline_throttles_wakes_and_fits_compact_height() {
        let t0 = Instant::now();
        let mut scheduled = None;

        // First call schedules one wake after PEEK_TIMELINE_INTERVAL.
        let first = next_timeline_wake(&mut scheduled, t0);
        assert_eq!(first, Some(t0 + PEEK_TIMELINE_INTERVAL));

        // Repeated calls within the interval (e.g. 144Hz redraws) do not schedule again.
        assert_eq!(
            next_timeline_wake(&mut scheduled, t0 + Duration::from_millis(7)),
            None
        );
        assert_eq!(
            next_timeline_wake(
                &mut scheduled,
                t0 + PEEK_TIMELINE_INTERVAL - Duration::from_millis(1)
            ),
            None
        );

        // Once the interval elapses, the next wake is scheduled.
        let t1 = t0 + PEEK_TIMELINE_INTERVAL;
        assert_eq!(
            next_timeline_wake(&mut scheduled, t1),
            Some(t1 + PEEK_TIMELINE_INTERVAL)
        );

        // Clearing `scheduled` inside the reactor callback lets an early/in-flight frame re-arm
        // instead of stalling permanently in `Next::Wait`.
        scheduled = None;
        let early = t1 + Duration::from_millis(1);
        assert_eq!(
            next_timeline_wake(&mut scheduled, early),
            Some(early + PEEK_TIMELINE_INTERVAL)
        );

        // Peek builds a static Change without sampling the audio spectrum.
        let playing = Track {
            title: "Song".into(),
            artist: "Artist".into(),
            playing: true,
            ..Track::default()
        };
        assert!(!Change::of_without_spectrum(&playing, None, t0).has_spectrum());

        // The peek timeline container + title/artist stack fits comfortably inside PEEK.height (54px)
        // with balanced top/bottom breathing room matching the album art.
        let track = Track {
            title: "Song Title".into(),
            artist: "Artist Name".into(),
            playing: true,
            ..Track::default()
        };
        let change = Change {
            from: &[],
            to: &track,
            rise: 1.0,
            bars: None,
        };
        let lines = peek_lines(change);
        let Size::Fixed(lines_height) = Widget::height(&lines) else {
            panic!("fixed peek lines height")
        };
        let total = lines_height + PEEK_TIMELINE_GAP + PEEK_TIMELINE_HEIGHT;
        assert_eq!(PEEK_TIMELINE_HEIGHT, 9.0);
        assert!(
            total <= crate::island::geometry::PEEK.height - 9.0,
            "peek stack height {total} crowds {}px pill",
            crate::island::geometry::PEEK.height
        );
    }
}
