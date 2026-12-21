//! The Media Surface: art, title and artist, timeline, prev/play/next, the speaker volume,
//! and which player it shows. Every part keeps its place in every state, so nothing moves when a
//! player opens, art loads, or a title runs long. A player that can seek has its timeline set by a
//! press or a drag along it, or Left and Right with the ring on it.

use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::sources::pulse::Audio;
use kanade_runtime::MutexExt;
use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Button, Center, Color, Column, Cursor, End, Key, Padding, Rectangle, Row, Scroll, SpaceBetween,
    Stack, Start, Text, Widget, children, request_frame,
};

use super::grid::moved;
use super::pad::Focus;
use super::slider::{Slider, clamp_fraction, thumb_offset};
use super::{Outline, store};
use crate::icon::Icon;
use crate::island::activity::Track;
use crate::island::geometry;
use crate::island::motion::{Mode, Spring};
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::island::timings::Timings;
use crate::modules;
use crate::sources::audio::{self, Direction, Mixer, Node, Switching};
use crate::sources::lyrics::{self, View};
use crate::sources::media::{self, Control, QueueAction};
use crate::sources::playback::{Choice, Deck, Playback, Queue, QueueView};
use crate::theme::space::{INSET, TARGET};
use crate::theme::{self, DISABLED, radius};
use crate::view::{Change, bar, rise, state};

// with INSET, concentric with the body's corner
pub(crate) const ART: f32 = 80.0;

const GAP: f32 = 14.0;

const QUEUE_WIDTH: f32 = 76.0;
const CHIP: f32 = 24.0;

// Cap moving lyric-underline redraws to ~30 Hz instead of spinning at display refresh rate.
const LYRICS_CADENCE: Duration = Duration::from_millis(33);

#[derive(Default)]
struct LyricsTick;

impl Service for LyricsTick {
    fn new() -> Self {
        Self
    }

    fn listen() {}
}

static LYRICS_TICK_NEXT: Mutex<Option<Instant>> = Mutex::new(None);
static LYRICS_TICK_WAKE: LazyLock<crate::reactor::WakeHandle> = LazyLock::new(|| {
    crate::reactor::schedule("media-lyrics-redraw", crate::reactor::Next::Wait, || {
        *LYRICS_TICK_NEXT.locked() = None;
        drop(LyricsTick::write());
        crate::reactor::Next::Wait
    })
});

fn next_lyrics_wake(scheduled: &mut Option<Instant>, now: Instant) -> Option<Instant> {
    if scheduled.is_some_and(|at| at > now) {
        return None;
    }
    let next = now + LYRICS_CADENCE;
    *scheduled = Some(next);
    Some(next)
}

fn schedule_lyrics_redraw(now: Instant) {
    drop(LyricsTick::read());
    let next = {
        let mut scheduled = LYRICS_TICK_NEXT.locked();
        next_lyrics_wake(&mut scheduled, now)
    };
    if let Some(at) = next {
        LYRICS_TICK_WAKE.wake_at(at);
    }
}
const CHIP_WIDTH: f32 = 110.0;
const CHIP_GAP: f32 = 6.0;

// as narrow as a chip gets and still reads a short name like "mpv 2"
const CHIP_MIN: f32 = 64.0;

const BUTTON: f32 = 36.0;
const PLAY: f32 = 44.0;
const TRANSPORT_GAP: f32 = 8.0;
const CONTROLS_GAP: f32 = 10.0;
const OUTPUT_WIDTH: f32 = 108.0;
const VOLUME_GAP: f32 = 6.0;

// the timeline's block: the ring's room around the bar and its thumb, then the times
const SIDE: f32 = 4.0;
const THUMB: f32 = 12.0;
const BLOCK: f32 = 36.0;

// how far Left and Right move a player
const STEP: i64 = 5;

// what the ring can be on
#[derive(Debug, Clone, PartialEq)]
enum At {
    // a player's chip, by its bus name, and the one that turns to the page after
    Chip(String),
    More(usize),
    Queue(u64, QueueAction),
    Lyric(String, Duration),
    Timeline,
    Previous,
    Play,
    Next,
    Speaker,
    Output,
    Controls,
}

impl Service for Focus<At> {
    fn new() -> Self {
        Focus::default()
    }

    fn listen() {}
}

/*
 * `open` says the Surface is open rather than fading out, so only then does it ask the follower
 * to keep it fed
 */
pub fn surface(
    monitor: &str,
    open: bool,
    visit: u64,
    held: bool,
    now: Instant,
    shared_art: bool,
) -> Rectangle {
    if open {
        media::watch();
    }

    super::slider::begin_thumbs(super::slider::ThumbSurface::Media, open.then_some(visit));
    let snapshot = Playback::read();
    let playback = snapshot.for_visit(open.then_some(visit));
    let shape = geometry::MEDIA;
    let width = shape.width - 2.0 * INSET;

    let deck = playback.shown.as_ref();
    let scope = deck
        .filter(|_| open)
        .map(|deck| feedback_scope(monitor, visit, deck));
    FEEDBACK.with_borrow_mut(|feedback| feedback.begin(scope));
    let lyrics = deck.and_then(|d| lyrics_view(d, now));
    let output = Output::read();
    let (grid, chips) = grid(&playback, lyrics.as_ref(), &output);
    let ring = open
        .then(|| Focus::<At>::read().of(visit, held).ring.on(&grid, chips))
        .flatten();
    let ring = ring.as_ref();
    let accent = deck.map_or(theme::island().on_surface, |deck| media_accent(deck, now));

    if open && deck.is_some_and(|deck| !deck.track.settled(now) || !deck.accent.settled(now)) {
        request_frame();
    }

    let nothing = Track {
        title: String::from("Nothing playing"),
        artist: String::new(),
        ..Track::default()
    };

    let track = deck.map_or(Change::of(&nothing, None, now), |deck| {
        Change::of(deck.track.target(), Some(&deck.track), now)
    });

    let surface = Rectangle::new()
        .width(shape.width)
        .height(shape.height)
        .padding(INSET)
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::Region, "media"))
        .child(
            Column::new(children![
                rise(
                    0,
                    header(
                        track,
                        &playback,
                        lyrics.as_ref(),
                        now,
                        ring,
                        open,
                        shared_art
                    )
                ),
                rise(
                    1,
                    timeline(deck, accent, width, now, ring == Some(&At::Timeline))
                ),
                rise(2, controls(monitor, deck, accent, width, ring, &output)),
            ])
            .width(width)
            .gap(12.0),
        );

    // the wheel anywhere on it sets the volume, unless `audio` is off
    if modules::on("audio") {
        surface.on_scroll(|Scroll { y, .. }| Slider::Speaker.wheel(y))
    } else {
        surface
    }
}

fn lyrics_view(deck: &Deck, now: Instant) -> Option<View> {
    let track = deck.track.target();
    lyrics::view(
        &deck.name,
        &track.title,
        &track.artist,
        deck.timeline.length,
        deck.timeline.position(now),
    )
}

fn lyric_seek(target: &str, can_seek: bool, length: Duration, at: Duration) -> Option<At> {
    (can_seek && at < length).then(|| At::Lyric(target.to_owned(), at))
}

fn line_progress(view: &View, position: Duration, length: Duration, reduced: bool) -> Option<f32> {
    let View::Lines {
        rows,
        active: Some(index),
        end: Some(end),
        ..
    } = view
    else {
        return None;
    };
    if reduced {
        return None;
    }
    let start = rows[*index].at;
    let end = if length.is_zero() {
        *end
    } else {
        (*end).min(length)
    };
    (start <= position && position < end)
        .then(|| (position - start).as_secs_f32() / (end - start).as_secs_f32())
}

const LYRIC_HEIGHT: f32 = 19.0;
const CAPTION_HEIGHT: f32 = 18.0;

fn lyric_meter_top(view: Option<&View>, live: bool) -> Option<f32> {
    match view {
        Some(View::Lines {
            active: Some(index),
            ..
        }) if live => Some(CAPTION_HEIGHT + *index as f32 * LYRIC_HEIGHT + 2.5),
        _ => None,
    }
}

fn lyric_accent(deck: &Deck, now: Instant) -> Color {
    let roles = theme::island();
    theme::readable_on(
        theme::paper().map_or_else(|| media_accent(deck, now), |p| p.link),
        roles.on_surface,
        &[roles.surface],
        crate::config::get().appearance.high_contrast,
    )
}

fn lyric_rows(
    view: &View,
    deck: &Deck,
    width: f32,
    now: Instant,
    ring: Option<&At>,
    open: bool,
) -> Column {
    let muted = theme::island().on_surface_variant;
    match view {
        View::Status(message) => Column::new(children![
            Text::new(*message)
                .size(theme::text::LABEL_SMALL)
                .color(muted)
                .elide()
        ]),
        View::Lines {
            rows,
            active,
            target,
            ..
        } => {
            let accent = lyric_accent(deck, now);
            let progress = line_progress(
                view,
                deck.timeline.position(now),
                deck.timeline.length,
                crate::config::get().island.motion == crate::island::motion::Mode::Reduced,
            );
            // The follower wakes at line boundaries. Cap moving-underline redraws to ~30 Hz.
            if open
                && progress.is_some()
                && deck.track.target().playing
                && deck.timeline.rate.is_finite()
                && deck.timeline.rate > 0.0
            {
                schedule_lyrics_redraw(now);
            }
            let lines = rows.iter().enumerate().map(|(index, line)| {
                let current = *active == Some(index);
                let text = Text::new(&line.text)
                    .size(theme::text::LABEL_SMALL)
                    .weight(if current {
                        theme::text::SEMIBOLD
                    } else {
                        theme::text::MEDIUM
                    })
                    .color(if current { accent } else { muted })
                    .elide();
                let mut contents = children![
                    Rectangle::new()
                        .width(width)
                        .height(LYRIC_HEIGHT)
                        .align_child(Start, Center)
                        .child(text)
                ];
                if current && let Some(fraction) = progress {
                    contents.push(Box::new(
                        Rectangle::new()
                            .width(width)
                            .height(LYRIC_HEIGHT)
                            .align_child(Start, End)
                            .child(
                                Rectangle::new()
                                    .width(width * fraction)
                                    .height(1.0)
                                    .fill(accent),
                            ),
                    ));
                }
                let row = Rectangle::new()
                    .width(width)
                    .height(LYRIC_HEIGHT)
                    .child(Stack::new(contents).width(width).height(LYRIC_HEIGHT));
                let at = line.at;
                let row = if let Some(focus) =
                    lyric_seek(target, deck.can_seek, deck.timeline.length, at)
                {
                    let target = target.clone();
                    row.border_if(ring == Some(&focus))
                        .cursor(Cursor::Pointer)
                        .semantics(|| {
                            Semantics::new(Role::Button, format!("Seek to {}", clock(at)))
                                .content(&line.text)
                                .selected(current)
                        })
                        .on_click(pointed(move || media::seek_lyric(target.clone(), at)))
                } else {
                    row
                };
                Box::new(row) as Box<dyn Widget>
            });
            Column::new(lines.collect())
        }
    }
}

// art, then title and artist, then the players to choose from
fn header(
    track: Change,
    playback: &Playback,
    lyrics: Option<&View>,
    now: Instant,
    ring: Option<&At>,
    open: bool,
    shared_art: bool,
) -> Row {
    let deck = playback.shown.as_ref();
    let words = geometry::MEDIA.width - 2.0 * INSET - ART - GAP;

    // the visualizer at the top right, the lines short of it
    const MOVING: f32 = 36.0;

    let title = track
        .line(|t| &t.title, theme::island().on_surface)
        .weight(theme::text::SEMIBOLD)
        .elide();
    let artist = track
        .line(|t| &t.artist, theme::island().on_surface_variant)
        .size(theme::text::LABEL)
        .weight(theme::text::MEDIUM)
        .elide();
    let available = words - MOVING;
    let browser = playback
        .queue
        .as_ref()
        .filter(|q| q.view != QueueView::Closed);
    let lines = if let Some(queue) = browser {
        queue_rows(
            queue,
            deck.and_then(|d| d.target.track_id.as_deref()),
            available,
            ring,
        )
    } else if let (Some(view), Some(deck)) = (lyrics, deck) {
        let title = title.size(theme::text::LABEL);
        let caption = if deck.track.target().artist.is_empty() {
            Row::new(children![title])
        } else {
            let left = available * 0.58;
            Row::new(children![
                Rectangle::new()
                    .width(left)
                    .height(CAPTION_HEIGHT)
                    .align_child(Start, Center)
                    .child(title),
                Rectangle::new()
                    .width(available - left - 6.0)
                    .height(CAPTION_HEIGHT)
                    .align_child(Start, Center)
                    .child(artist)
            ])
            .gap(6.0)
        };
        Column::new(children![
            caption.width(available).height(CAPTION_HEIGHT),
            lyric_rows(view, deck, available, now, ring, open)
        ])
    } else {
        Column::new(children![title.size(theme::text::TITLE), artist]).gap(3.0)
    };

    let shown = deck.map(|deck| deck.name.as_str());

    // no player, no visualizer: a paused one would read as a player that is paused
    let meter_top = lyric_meter_top(lyrics.filter(|_| browser.is_none()), track.has_spectrum());
    let moving = Rectangle::new()
        .width(words)
        .height(ART)
        .align_child(End, Start)
        .padding(Padding {
            top: meter_top.unwrap_or(4.0),
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        });
    let moving = match deck {
        Some(deck) => {
            let ink = if meter_top.is_some() {
                lyric_accent(deck, now)
            } else {
                media_accent(deck, now)
            };
            moving.child(state(track, ink))
        }
        None => moving,
    };

    Row::new(children![
        track.art_slot(
            ART,
            artwork_radius(crate::config::get().artwork_shape),
            shared_art
        ),
        Stack::new(children![
            lines.width(available),
            moving,
            Rectangle::new()
                .width(words)
                .height(ART)
                .align_child(Start, End)
                .child(header_buttons(playback, shown, words, ring)),
        ])
        .width(words)
        .height(ART),
    ])
    .gap(GAP)
}

fn queue_buttons(view: &QueueView) -> Vec<(&'static str, QueueAction)> {
    let mut buttons = vec![(
        if *view == QueueView::Closed {
            "Queue"
        } else {
            "Back"
        },
        QueueAction::Toggle,
    )];
    if let QueueView::Page {
        start,
        total,
        tracks,
    } = view
    {
        if *start > 0 {
            buttons.push((
                "Earlier",
                QueueAction::Page(start.saturating_sub(media::PAGE_SIZE)),
            ));
        }
        if start + tracks.len() < *total {
            buttons.push(("Later", QueueAction::Page(start + tracks.len())));
        }
    }
    buttons
}

fn choices_width(playback: &Playback, width: f32) -> f32 {
    if playback.queue.is_some() {
        width - QUEUE_WIDTH - CHIP_GAP
    } else {
        width
    }
}

fn header_buttons(playback: &Playback, shown: Option<&str>, width: f32, ring: Option<&At>) -> Row {
    let Some(queue) = playback.queue.as_ref() else {
        return choices(&playback.players, shown, playback.page, width, ring);
    };
    let mut buttons: Vec<Box<dyn Widget>> = Vec::new();
    if queue.view == QueueView::Closed {
        let room = choices_width(playback, width);
        buttons.push(Box::new(
            choices(&playback.players, shown, playback.page, room, ring).width(room),
        ));
    }
    for (label, action) in queue_buttons(&queue.view) {
        buttons.push(queue_chip(queue, label, action, QUEUE_WIDTH, false, ring));
    }
    Row::new(buttons).gap(CHIP_GAP)
}

fn queue_chip(
    queue: &Queue,
    label: &str,
    action: QueueAction,
    width: f32,
    selected: bool,
    ring: Option<&At>,
) -> Box<dyn Widget> {
    let focused = ring == Some(&At::Queue(queue.revision, action.clone()));
    chip(
        label,
        width,
        selected,
        focused,
        Control::Queue(queue.revision, action),
    )
}

fn queue_rows(queue: &Queue, current: Option<&str>, width: f32, ring: Option<&At>) -> Column {
    let status = match &queue.view {
        QueueView::Loading => "Loading queue…",
        QueueView::Unavailable => "Queue unavailable",
        QueueView::Page { tracks, .. } if !tracks.is_empty() => {
            return Column::new(
                tracks
                    .iter()
                    .map(|track| {
                        queue_chip(
                            queue,
                            &track.label,
                            QueueAction::GoTo(track.id.clone()),
                            width,
                            current == Some(track.id.as_str()),
                            ring,
                        )
                    })
                    .collect(),
            )
            .gap(3.0);
        }
        _ => "Queue empty",
    };
    Column::new(children![
        Text::new(status)
            .size(theme::text::LABEL)
            .color(theme::island().on_surface)
    ])
}

/*
 * one player says its name; more each get a chip, the shown one filled, pressed to show that one
 * until the Surface closes. Past what fits, a page of them, first the one with the shown player,
 * and a "+N" chip that only turns to the next page
 */
fn choices(
    players: &[Choice],
    shown: Option<&str>,
    page: Option<usize>,
    width: f32,
    ring: Option<&At>,
) -> Row {
    if let [only] = players {
        return Row::new(children![
            Text::new(&only.identity)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::MEDIUM)
                .elide()
        ])
        .width(width);
    }

    let index = players
        .iter()
        .position(|player| shown == Some(player.name.as_str()));
    let chips = Chips::of(players.len(), index, page, width);

    let page = players[chips.page.clone()].iter().map(|player| {
        let selected = shown == Some(player.name.as_str());

        let select = Control::Select(player.name.clone());

        let ring = ring == Some(&At::Chip(player.name.clone()));

        chip(&player.identity, chips.width, selected, ring, select)
    });

    let more = chips.more.map(|next| {
        let hidden = players.len() - chips.page.len();

        chip(
            &format!("+{hidden}"),
            chips.width,
            false,
            ring == Some(&At::More(next)),
            Control::Page(next),
        )
    });

    Row::new(page.chain(more).collect()).gap(CHIP_GAP)
}

fn chip(label: &str, width: f32, selected: bool, ring: bool, control: Control) -> Box<dyn Widget> {
    let roles = theme::island();
    let paper = theme::paper();
    let ink = if let Some(p) = paper {
        p.link
    } else if selected && theme::finish() == crate::look::Finish::Mono {
        roles.on_primary
    } else {
        roles.on_surface
    };
    let (hovered, held) = super::control::state(("media-chip", label));
    let chip = Rectangle::new()
        .width(width)
        .height(CHIP)
        .padding(Padding {
            top: 0.0,
            right: 10.0,
            bottom: 0.0,
            left: 10.0,
        })
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| {
            // a player is called as it names itself, "+N" turns the page
            match control {
                Control::Queue(_, QueueAction::GoTo(_)) => Semantics::new(Role::Button, "track")
                    .content(label)
                    .selected(selected),
                Control::Queue(..) => Semantics::new(Role::Button, "queue").label(label),
                Control::Page(_) => Semantics::new(Role::Button, "more").label(label),
                _ => Semantics::new(Role::Button, "player")
                    .content(label)
                    .selected(selected),
            }
        })
        .on_click(pointed(move || {
            media::control(control.clone());
        }))
        .child(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .color(if selected {
                    ink
                } else {
                    roles.on_surface_variant
                })
                .weight(theme::text::SEMIBOLD)
                .elide(),
        );

    let chip = super::control::interact(chip, ("media-chip", label));
    let chip = if selected {
        super::control::chrome(
            chip,
            CHIP,
            super::control::Tone::Selected,
            hovered,
            held,
            ring,
        )
    } else if paper.is_some() {
        super::control::chrome(
            chip,
            CHIP,
            super::control::Tone::Secondary,
            hovered,
            held,
            ring,
        )
    } else {
        let chip = chip.radius(theme::panel_radius(CHIP / 2.0));
        let chip = if held {
            chip.fill(theme::faded(roles.on_surface, 0.14))
        } else if hovered {
            chip.fill(theme::faded(roles.on_surface, 0.08))
        } else {
            chip
        };
        chip.border(1.0, roles.surface_container_high)
            .border_if(ring)
    };

    Box::new(chip)
}

// which player chips show, and how wide each is
#[derive(Debug, PartialEq)]
struct Chips {
    page: Range<usize>,

    // the next page, the last turning back to the first
    more: Option<usize>,

    width: f32,
}

impl Chips {
    // on `page` when turned to one, else on the page with the shown player
    fn of(count: usize, shown: Option<usize>, page: Option<usize>, width: f32) -> Chips {
        let slots = (((width + CHIP_GAP) / (CHIP_MIN + CHIP_GAP)) as usize).max(2);

        if count <= slots {
            return Chips {
                page: 0..count,
                more: None,
                width: chip_width(width, count),
            };
        }

        let per = slots - 1;
        let pages = count.div_ceil(per);

        // a page left behind by players closing is the last one there still is
        let page = page.unwrap_or(shown.unwrap_or(0) / per).min(pages - 1);
        let start = page * per;
        let end = (start + per).min(count);

        // every page as wide as the full ones, so turning the last one moves nothing
        Chips {
            page: start..end,
            more: Some((page + 1) % pages),
            width: chip_width(width, slots),
        }
    }
}

fn chip_width(width: f32, slots: usize) -> f32 {
    let slots = slots.max(1) as f32;

    ((width - CHIP_GAP * (slots - 1.0)) / slots).min(CHIP_WIDTH)
}

// A drag follows the widget identity across redraws. A new track needs a new press.
fn feedback_scope(monitor: &str, visit: u64, deck: &Deck) -> u64 {
    let track = deck.track.target();
    let mut hash = DefaultHasher::new();
    (
        monitor,
        visit,
        &deck.name,
        &deck.target,
        &track.title,
        &track.artist,
        deck.timeline.length,
    )
        .hash(&mut hash);
    hash.finish()
}

#[derive(Default)]
struct Feedback {
    scope: Option<u64>,
    preview: Option<f32>,
    buttons: [ButtonMotion; 3],
}

impl Feedback {
    fn begin(&mut self, scope: Option<u64>) {
        if scope.is_none() || self.scope != scope {
            *self = Self {
                scope,
                ..Self::default()
            };
        }
    }
}

thread_local! {
    static FEEDBACK: RefCell<Feedback> = RefCell::default();
}

fn seek_fraction(x: f32, inner: f32) -> f32 {
    clamp_fraction((x - SIDE) / inner)
}

// The preview shares the drag coordinates. Only playback sets the fill and accessible level.
fn timeline(deck: Option<&Deck>, accent: Color, width: f32, now: Instant, ring: bool) -> Rectangle {
    let timeline = deck.map(|deck| deck.timeline);
    let seek = deck.filter(|deck| deck.can_seek && !deck.timeline.length.is_zero());
    let (scope, preview) = FEEDBACK.with_borrow_mut(|feedback| {
        if seek.is_none() {
            feedback.preview = None;
        }
        (feedback.scope, feedback.preview)
    });
    let inner = width - 2.0 * SIDE;

    let fraction = timeline.map_or(0.0, |timeline| timeline.fraction(now));
    let (played, left) = timeline.map_or((String::new(), String::new()), |timeline| {
        let position = timeline.position(now);

        if timeline.length.is_zero() {
            (clock(position), String::new())
        } else {
            let left = Duration::from_secs(timeline.length.as_secs() - position.as_secs());

            (clock(position), format!("-{}", clock(left)))
        }
    });

    let time = |text: String| {
        theme::metadata(Text::new(text))
            .size(theme::text::LABEL_SMALL)
            .color(theme::island().on_surface_variant)
            .weight(theme::text::MEDIUM)
    };

    // the thumb's room is there with or without one, so nothing moves when a player can seek
    let mut track = children![
        Rectangle::new()
            .width(inner)
            .height(THUMB)
            .align_child(Start, Center)
            .child(bar(inner, fraction, accent)),
    ];

    let thumb = |at, color| {
        Rectangle::new()
            .width(THUMB)
            .height(THUMB)
            .radius(THUMB / 2.0)
            .fill(color)
            .translate(thumb_offset(inner, at, THUMB), 0.0)
    };
    if seek.is_some() {
        track.push(Box::new(thumb(fraction, accent)));
    }

    let mut times = children![time(played)];
    if let (Some(deck), Some(at)) = (seek, preview) {
        let roles = theme::island();
        track.push(Box::new(
            thumb(at, roles.on_surface).border(1.5, roles.surface),
        ));
        times.push(Box::new(
            time(clock(place(deck.timeline.length, at))).color(roles.on_surface),
        ));
    }
    times.push(Box::new(time(left)));

    let block = Rectangle::new()
        .width(width)
        .height(BLOCK)
        .radius(theme::panel_radius(8.0))
        .padding(Padding {
            top: 2.0,
            right: SIDE,
            bottom: 2.0,
            left: SIDE,
        })
        .align_child(Start, Start)
        .border_if(ring)
        .semantics(|| {
            Semantics::new(Role::Slider, "timeline")
                .level(fraction)
                .disabled(seek.is_none())
        })
        .child(
            Column::new(children![
                Stack::new(track).width(inner).height(THUMB),
                Row::new(times)
                    .width(inner)
                    .height(16.0)
                    .justify(SpaceBetween)
                    .align(Center),
            ])
            .gap(4.0),
        );

    let Some(deck) = seek else {
        return block;
    };

    let (target, length) = (deck.target.clone(), deck.timeline.length);

    block
        .identity(("media-timeline", scope))
        .cursor(Cursor::Pointer)
        .on_hover(|inside| {
            if !inside {
                FEEDBACK.with_borrow_mut(|feedback| feedback.preview = None);
            }
        })
        .on_move(move |point| {
            FEEDBACK
                .with_borrow_mut(|feedback| feedback.preview = Some(seek_fraction(point.x, inner)));
        })
        .on_drag(move |point| {
            crate::view::claim();
            hide();
            media::seek(target.clone(), place(length, seek_fraction(point.x, inner)));
        })
}

// where along a track `length` long a press at `fraction` of the bar is, the ends being its own
fn place(length: Duration, fraction: f32) -> Duration {
    length.mul_f64(f64::from(fraction.clamp(0.0, 1.0)))
}

// 3:07, or 1:02:07 past an hour
fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);

    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

struct Output {
    current: String,
    next: Option<Node>,
    busy: bool,
    retry: bool,
}

fn next_output(count: usize, current: Option<usize>, failed: Option<usize>) -> Option<usize> {
    let start = failed.or(current).map_or(0, |i| i + 1);
    (0..count)
        .map(|offset| (start + offset) % count)
        .find(|&i| Some(i) != current)
}

impl Output {
    fn read() -> Self {
        let mixer = Mixer::read();
        let devices = &mixer.outputs;
        let current = devices.iter().position(|d| d.default);
        let switching = *Switching::read();
        let failed = devices
            .iter()
            .position(|d| switching.failed(d.node, Direction::Output));
        let next = next_output(devices.len(), current, failed).map(|i| devices[i].node);
        let busy = switching.busy();
        let retry = !busy && next.is_some_and(|node| switching.failed(node, Direction::Output));
        Self {
            current: match current {
                Some(i) => devices[i].name.clone(),
                None if devices.is_empty() => "Unavailable".into(),
                None => "No default".into(),
            },
            next: next.filter(|_| !busy),
            busy,
            retry,
        }
    }

    fn display_text(&self) -> &str {
        if self.busy {
            "Switching…"
        } else if self.retry {
            "Retry output"
        } else {
            self.current.as_str()
        }
    }

    fn button(&self, ring: bool) -> Rectangle {
        let roles = theme::island();
        let switchable = self.next.is_some();
        let (hovered, held) = if switchable {
            super::control::state("media-output")
        } else {
            (false, false)
        };
        let pad_left = 10.0;
        let pad_right = if switchable { 8.0 } else { 10.0 };
        let chevron = 12.0;
        let gap = 4.0;
        let text_width =
            OUTPUT_WIDTH - pad_left - pad_right - if switchable { chevron + gap } else { 0.0 };

        let label = Text::new(self.display_text())
            .size(theme::text::LABEL_SMALL)
            .weight(theme::text::MEDIUM)
            .color(if switchable || self.busy {
                roles.on_surface
            } else {
                roles.on_surface_variant
            })
            .elide();

        let mut content: Vec<Box<dyn Widget>> = vec![Box::new(
            Rectangle::new()
                .width(text_width)
                .height(BUTTON)
                .align_child(Start, Center)
                .child(label),
        )];
        if switchable {
            content.push(Box::new(
                Icon::Forward.on(chevron, roles.on_surface_variant),
            ));
        }

        let button = Rectangle::new()
            .width(OUTPUT_WIDTH)
            .height(BUTTON)
            .padding(Padding {
                top: 0.0,
                right: pad_right,
                bottom: 0.0,
                left: pad_left,
            })
            .align_child(Start, Center)
            .semantics(|| {
                Semantics::new(Role::Button, "output")
                    .label(if switchable {
                        "Next system output"
                    } else {
                        "System output"
                    })
                    .content(&self.current)
                    .disabled(!switchable)
                    .focused(ring)
            })
            .child(Row::new(content).gap(gap).align(Center));

        let button = super::control::chrome(
            button,
            BUTTON,
            super::control::Tone::Secondary,
            hovered,
            held,
            ring,
        );

        match self.next {
            Some(node) => super::control::interact(button, "media-output")
                .cursor(Cursor::Pointer)
                .on_click(pointed(move || switch_output(node))),
            None => button,
        }
    }
}

fn switch_output(node: Node) {
    if modules::on("audio") {
        let mixer = Mixer::read();
        if let Some(device) = mixer.outputs.iter().find(|d| d.node == node && !d.default) {
            audio::ask_default(device, Direction::Output);
        }
    }
}

// Transport, speaker and level, system output, then Controls.
fn controls(
    monitor: &str,
    deck: Option<&Deck>,
    accent: Color,
    width: f32,
    ring: Option<&At>,
    output: &Output,
) -> Row {
    let transport = Row::new(children![
        button(
            Transport::Previous,
            BUTTON,
            None,
            able(deck, |deck| deck.can_previous).map(Control::Previous),
            ring == Some(&At::Previous),
        ),
        {
            let (glyph, control) = play_pause(deck);

            button(
                glyph,
                PLAY,
                Some(media_action(accent)),
                control,
                ring == Some(&At::Play),
            )
        },
        button(
            Transport::Next,
            BUTTON,
            None,
            able(deck, |deck| deck.can_next).map(Control::Next),
            ring == Some(&At::Next),
        ),
    ])
    .gap(TRANSPORT_GAP)
    .align(Center);

    // Controls is where the rest of the machine is, one press from the player
    let controls = modules::on("controls");
    let layout = controls_layout(width, controls, modules::on("audio"));
    let mut row: Vec<Box<dyn Widget>> = vec![
        Box::new(transport),
        Box::new(volume(
            layout.volume_bar,
            accent,
            ring == Some(&At::Speaker),
        )),
    ];
    if modules::on("audio") {
        row.push(Box::new(output.button(ring == Some(&At::Output))));
    }
    if controls {
        row.push(Box::new(to_controls(monitor, ring == Some(&At::Controls))));
    }

    Row::new(row).width(width).gap(CONTROLS_GAP).align(Center)
}

#[derive(Debug, Clone, Copy)]
struct ControlsLayout {
    volume_bar: f32,
    speaker_center: f32,
    output_center: f32,
    controls_center: f32,
}

fn controls_layout(width: f32, controls: bool, audio: bool) -> ControlsLayout {
    let transport = 2.0 * BUTTON + PLAY + 2.0 * TRANSPORT_GAP;
    let output_end = width - if controls { BUTTON + CONTROLS_GAP } else { 0.0 };
    let volume_end = output_end
        - if audio {
            OUTPUT_WIDTH + CONTROLS_GAP
        } else {
            0.0
        };
    let speaker = transport + CONTROLS_GAP;

    ControlsLayout {
        volume_bar: volume_end - speaker - TARGET - VOLUME_GAP,
        speaker_center: speaker + TARGET / 2.0,
        output_center: output_end - OUTPUT_WIDTH / 2.0,
        controls_center: width - BUTTON / 2.0,
    }
}

// opens Controls in place of the player
fn to_controls(monitor: &str, ring: bool) -> Rectangle {
    let monitor = monitor.to_owned();
    let roles = theme::island();
    let (hovered, held) = super::control::state("media-controls");

    let button = Rectangle::new()
        .width(BUTTON)
        .height(BUTTON)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, "controls"))
        .on_click(pointed(move || {
            crate::view::open(&monitor, Surface::Controls, false);
        }))
        .child(Icon::Sliders.on(18.0, roles.on_surface_variant));

    let button = super::control::interact(button, "media-controls");
    super::control::chrome(
        button,
        BUTTON,
        super::control::Tone::Secondary,
        hovered,
        held,
        ring,
    )
}

// the shown player's bus name when it can do what `can` says
fn able(deck: Option<&Deck>, can: fn(&Deck) -> bool) -> Option<String> {
    deck.filter(|deck| can(deck)).map(|deck| deck.name.clone())
}

// a playing player pauses, any other plays; each only when the player says it can
fn play_pause(deck: Option<&Deck>) -> (Transport, Option<Control>) {
    match deck {
        Some(deck) if deck.track.target().playing => (
            Transport::Pause,
            deck.can_pause.then(|| Control::Pause(deck.name.clone())),
        ),
        deck => (
            Transport::Play,
            deck.filter(|deck| deck.can_play)
                .map(|deck| Control::Play(deck.name.clone())),
        ),
    }
}

fn media_accent(deck: &Deck, now: Instant) -> Color {
    if theme::finish() == crate::look::Finish::Mono {
        theme::island().primary
    } else {
        deck.accent.at(now)
    }
}

fn media_action(accent: Color) -> (Color, Color) {
    if let Some(p) = theme::paper() {
        (p.ink, p.paper)
    } else {
        let roles = theme::island();
        if theme::finish() == crate::look::Finish::Blur {
            artwork_action(roles, accent, crate::config::get().appearance.high_contrast)
        } else {
            (roles.primary, roles.on_primary)
        }
    }
}

pub(crate) fn artwork_radius(shape: &str) -> f32 {
    match shape {
        "square" => 0.0,
        "rounded" => ART / 4.0,
        "circle" => ART / 2.0,
        _ => theme::panel_radius(radius::ROW),
    }
}

fn artwork_action(roles: theme::ThemeRoles, accent: Color, high_contrast: bool) -> (Color, Color) {
    let fill = theme::readable_on(accent, roles.on_surface, &[roles.surface], high_contrast);
    (fill, roles.surface)
}

#[derive(Default)]
struct ButtonMotion {
    hovered: bool,
    held: bool,
    scale: Option<Spring<1>>,
}

impl ButtonMotion {
    fn sample(&mut self, ring: bool, timings: Timings, now: Instant) -> (f32, bool) {
        if timings.motion == Mode::Reduced {
            self.scale = None;
            return (1.0, false);
        }
        let target = if self.held {
            0.90
        } else if self.hovered || ring {
            1.12
        } else {
            1.0
        };
        let spring = self
            .scale
            .get_or_insert_with(|| Spring::new([1.0], timings.motion));
        if spring.target() != [target] {
            let response = if self.held {
                timings.collapse
            } else {
                timings.expand
            };
            spring.to([target], response, now);
        }
        (spring.at(now)[0], !spring.settled(now))
    }
}

// Fade disabled controls without putting the whole button on a separate canvas.
fn button(
    glyph: Transport,
    side: f32,
    fill: Option<(Color, Color)>,
    control: Option<Control>,
    ring: bool,
) -> Rectangle {
    let fade = |color: Color| match control {
        Some(_) => color,
        None => faded(color),
    };

    let tone = if let Some((_, ink)) = fill {
        ink
    } else {
        fade(theme::island().on_surface)
    };

    let slot = match glyph {
        Transport::Previous => 0,
        Transport::Play | Transport::Pause => 1,
        Transport::Next => 2,
    };
    let (scope, scale, moving) = FEEDBACK.with_borrow_mut(|feedback| {
        let button = &mut feedback.buttons[slot];
        if control.is_none() || feedback.scope.is_none() {
            *button = ButtonMotion::default();
            return (feedback.scope, 1.0, false);
        }
        let (scale, moving) = button.sample(
            ring,
            crate::config::get().animation_timings(),
            kanade_runtime::clock::now(),
        );
        (feedback.scope, scale, moving)
    });
    if moving {
        request_frame();
    }

    let button = Rectangle::new()
        .width(side)
        .height(side)
        .identity(("media-transport", scope, slot))
        .radius(theme::panel_radius(side / 2.0))
        .align_child(Center, Center)
        .semantics(|| {
            let name = match glyph {
                Transport::Previous => "previous",
                Transport::Play => "play",
                Transport::Pause => "pause",
                Transport::Next => "next",
            };

            Semantics::new(Role::Button, name).disabled(control.is_none())
        })
        .child(glyph.draw(side * 0.5, tone).scale(scale));

    let button = match fill {
        Some((fill, _)) => button.fill(fade(fill)),
        None => button,
    }
    .border_if(ring);

    match control {
        Some(control) => button
            .cursor(Cursor::Pointer)
            .on_hover(move |inside| {
                FEEDBACK.with_borrow_mut(|feedback| feedback.buttons[slot].hovered = inside)
            })
            .on_hold(move |held| {
                FEEDBACK.with_borrow_mut(|feedback| feedback.buttons[slot].held = held)
            })
            .on_click(pointed(move || {
                media::control(control.clone());
            })),
        None => button,
    }
}

// as if drawn at DISABLED opacity
fn faded(color: Color) -> Color {
    theme::faded(color, DISABLED)
}

/*
 * the speaker's icon and its level `width` wide, set by a press or a drag along it; with `audio`
 * off Audio is never read, and both are faded and empty
 */
fn volume(width: f32, accent: Color, ring: bool) -> Rectangle {
    // the speaker and its bar, in the ring's room
    let level = |row: Row| {
        Rectangle::new()
            .width(TARGET + VOLUME_GAP + width)
            .height(TARGET)
            .radius(theme::panel_radius(TARGET / 2.0))
            .align_child(Start, Center)
            .child(row.gap(VOLUME_GAP).align(Center))
    };

    if !modules::on("audio") {
        return level(Row::new(children![
            Rectangle::new()
                .width(TARGET)
                .height(TARGET)
                .align_child(Center, Center)
                .opacity(DISABLED)
                .child(Icon::Speaker(0).draw(20.0)),
            Rectangle::new()
                .width(width)
                .height(TARGET)
                .align_child(Start, Center)
                .opacity(DISABLED)
                .child(bar(width, 0.0, accent)),
        ]));
    }

    let audio = Audio::read();
    let (percent, muted) = (audio.volume(), audio.muted());
    drop(audio);

    let icon = if muted {
        Icon::SpeakerMuted
    } else {
        Icon::Speaker(percent)
    };

    let speaker = Rectangle::new()
        .width(TARGET)
        .height(TARGET)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Toggle, "mute").checked(muted))
        .on_click(pointed(|| {
            Audio::toggle_mute();
        }))
        .child(icon.draw(20.0));

    let tone = if muted {
        theme::island().on_surface_variant
    } else {
        accent
    };

    let bar = Slider::Speaker.bar_ringed(width, f32::from(percent) / 100.0, tone, ring);

    level(Row::new(children![speaker, bar])).border_if(ring)
}

/*
 * the targets, row by row, each with where its middle is across the Surface from 0 to 1: the
 * player chips when there are several, then the timeline of a player that can seek, then the
 * transport, the speaker and Controls. The ring starts on the row after the chips, which are the
 * `header` rows
 */
fn grid(
    playback: &Playback,
    lyrics: Option<&View>,
    output: &Output,
) -> (Vec<Vec<(At, f32)>>, usize) {
    let width = geometry::MEDIA.width - 2.0 * INSET;
    let deck = playback.shown.as_ref();
    let mut rows = Vec::new();

    let browsing = playback
        .queue
        .as_ref()
        .is_some_and(|q| q.view != QueueView::Closed);
    if let Some(Queue {
        revision,
        view: QueueView::Page { tracks, .. },
        ..
    }) = &playback.queue
    {
        for track in tracks {
            rows.push(vec![(
                At::Queue(*revision, QueueAction::GoTo(track.id.clone())),
                0.5,
            )]);
        }
    }
    if !browsing
        && let (
            Some(deck),
            Some(View::Lines {
                rows: lines,
                target,
                ..
            }),
        ) = (deck, lyrics)
    {
        for line in lines {
            if let Some(target) = lyric_seek(target, deck.can_seek, deck.timeline.length, line.at) {
                rows.push(vec![(target, 0.5)]);
            }
        }
    }

    let mut buttons = Vec::new();
    if !browsing && playback.players.len() > 1 {
        let index = deck.and_then(|deck| {
            playback
                .players
                .iter()
                .position(|player| player.name == deck.name)
        });
        let chips = Chips::of(
            playback.players.len(),
            index,
            playback.page,
            choices_width(playback, width - ART - GAP),
        );

        let ats = playback.players[chips.page.clone()]
            .iter()
            .map(|player| At::Chip(player.name.clone()))
            .chain(chips.more.map(At::More));

        buttons.extend(ats.enumerate().map(|(place, at)| {
            let middle = ART + GAP + (place as f32 + 0.5) * (chips.width + CHIP_GAP);

            (at, middle / width)
        }));
    }
    if let Some(queue) = &playback.queue {
        let left = if browsing {
            ART + GAP
        } else {
            width - QUEUE_WIDTH
        };
        for (index, (_, action)) in queue_buttons(&queue.view).into_iter().enumerate() {
            let center = left + index as f32 * (QUEUE_WIDTH + CHIP_GAP) + QUEUE_WIDTH / 2.0;
            buttons.push((At::Queue(queue.revision, action), center / width));
        }
    }
    if !buttons.is_empty() {
        rows.push(buttons);
    }

    let header = rows.len();

    if deck.is_some_and(|deck| deck.can_seek) {
        rows.push(vec![(At::Timeline, 0.5)]);
    }

    // where each button's middle is along the transport
    let mut row = Vec::new();

    if able(deck, |deck| deck.can_previous).is_some() {
        row.push((At::Previous, BUTTON / 2.0 / width));
    }

    if play_pause(deck).1.is_some() {
        row.push((At::Play, (BUTTON + 8.0 + PLAY / 2.0) / width));
    }

    if able(deck, |deck| deck.can_next).is_some() {
        row.push((At::Next, (BUTTON + 8.0 + PLAY + 8.0 + BUTTON / 2.0) / width));
    }

    let audio = modules::on("audio");
    let layout = controls_layout(width, modules::on("controls"), audio);
    if audio {
        row.push((At::Speaker, layout.speaker_center / width));
        if output.next.is_some() {
            row.push((At::Output, layout.output_center / width));
        }
    }

    if modules::on("controls") {
        row.push((At::Controls, layout.controls_center / width));
    }

    if !row.is_empty() {
        rows.push(row);
    }

    (rows, header)
}

// what a key asks for beyond moving the ring
#[derive(Debug, PartialEq)]
enum Act {
    Press(At),

    // Left or Right on a level: -1 or 1
    Step(At, i64),
}

/*
 * the focus after a key and what it asks for, none when the key is not the Surface's, as Escape,
 * which closes it. A key while the ring hides only shows it, so nothing is pressed that it was not
 * seen on. On the timeline and the speaker Left and Right move the level, not the ring
 */
fn step(
    focus: Focus<At>,
    key: Key,
    grid: &[Vec<(At, f32)>],
    header: usize,
) -> Option<(Focus<At>, Option<Act>)> {
    let place = focus.ring.place(grid, header)?;
    let at = grid[place.row][place.column].0.clone();
    let level = matches!(at, At::Timeline | At::Speaker);

    let act = match key {
        Key::Enter | Key::Space if at != At::Timeline => Some(Act::Press(at.clone())),
        Key::Left if level => Some(Act::Step(at.clone(), -1)),
        Key::Right if level => Some(Act::Step(at.clone(), 1)),
        _ => None,
    };

    let to = match key {
        Key::Left | Key::Right if level => None,
        _ => moved(place, key, grid),
    };

    if act.is_none() && to.is_none() {
        return None;
    }

    if let Some(ring) = focus.ring.revealed(grid, header) {
        return Some((Focus { ring }, None));
    }

    let ring = match to {
        Some(to) => focus.ring.onto(grid[to.row][to.column].0.clone()),
        None => focus.ring,
    };

    Some((Focus { ring }, act))
}

/*
 * a key while this island shows the Media Surface; false for one it does not use, as Escape,
 * which the window's own keys then get to close it
 */
pub fn key(monitor: &str, key: Key) -> bool {
    let (visit, held) = {
        let island = IslandService::read();

        if island.presentation(monitor) != Presentation::Expanded(Surface::Media) {
            return false;
        }

        (island.visit(), island.held(monitor))
    };

    let playback = Playback::read().for_visit(Some(visit)).into_owned();
    let lyrics = playback
        .shown
        .as_ref()
        .and_then(|d| lyrics_view(d, Instant::now()));
    let output = Output::read();
    let (grid, header) = grid(&playback, lyrics.as_ref(), &output);

    let Some((focus, act)) = step(Focus::<At>::read().of(visit, held), key, &grid, header) else {
        return false;
    };

    if let Some(act) = act {
        press(monitor, playback.shown.as_ref(), act, &output);
    }

    store(focus);

    IslandService::write().attend(monitor, Instant::now());

    true
}

// what a key's act does, as the pointer would on the same target; what the player cannot do is nothing
fn press(monitor: &str, deck: Option<&Deck>, act: Act, output: &Output) {
    match act {
        Act::Press(At::Queue(revision, action)) => media::control(Control::Queue(revision, action)),
        Act::Press(At::Chip(name)) => media::control(Control::Select(name)),
        Act::Press(At::More(page)) => media::control(Control::Page(page)),
        Act::Press(At::Previous) => {
            if let Some(name) = able(deck, |deck| deck.can_previous) {
                media::control(Control::Previous(name));
            }
        }
        Act::Press(At::Play) => {
            if let Some(control) = play_pause(deck).1 {
                media::control(control);
            }
        }
        Act::Press(At::Next) => {
            if let Some(name) = able(deck, |deck| deck.can_next) {
                media::control(Control::Next(name));
            }
        }
        Act::Press(At::Speaker) => {
            if modules::on("audio") {
                Audio::toggle_mute();
            }
        }
        Act::Press(At::Output) => {
            if let Some(node) = output.next {
                switch_output(node);
            }
        }
        Act::Press(At::Controls) => crate::view::open(monitor, Surface::Controls, false),
        Act::Press(At::Lyric(target, at)) => {
            if deck.is_some_and(|d| d.can_seek && at < d.timeline.length) {
                media::seek_lyric(target, at);
            }
        }
        Act::Press(At::Timeline) => {}
        Act::Step(At::Timeline, direction) => {
            if let Some(deck) = deck.filter(|deck| deck.can_seek) {
                media::control(Control::SeekBy(deck.name.clone(), direction * STEP));
            }
        }

        // the wheel counts down as lower
        Act::Step(At::Speaker, direction) => Slider::Speaker.wheel(-direction as f32),
        Act::Step(..) => {}
    }
}

// a press or drag with the pointer: the ring hides, since the pointer is what moves now
fn pointed(press: impl Fn() + 'static) -> impl Fn(Button) + 'static {
    super::on_left(move || {
        hide();
        press();
    })
}

fn hide() {
    let visit = IslandService::read().visit();
    // bound first: a read guard left in `store`'s argument would block its write
    let ring = Focus::<At>::read().of(visit, false).ring.hidden();

    store(Focus { ring });
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Transport {
    Previous,
    Play,
    Pause,
    Next,
}

impl Transport {
    // in `tone`, so it can sit on a filled button
    fn draw(self, side: f32, tone: Color) -> Rectangle {
        let icon = match self {
            Transport::Previous => Icon::Previous,
            Transport::Play => Icon::Play,
            Transport::Pause => Icon::Pause,
            Transport::Next => Icon::Next,
        };

        icon.on(side, tone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_navigation_stops_at_each_end() {
        let track = crate::sources::playback::QueueTrack {
            id: "/song".into(),
            label: "Song".into(),
        };
        let first = QueueView::Page {
            start: 0,
            total: 3,
            tracks: vec![track.clone(), track.clone()],
        };
        let last = QueueView::Page {
            start: 2,
            total: 3,
            tracks: vec![track],
        };
        assert_eq!(
            queue_buttons(&first),
            vec![
                ("Back", QueueAction::Toggle),
                ("Later", QueueAction::Page(2))
            ]
        );
        assert_eq!(
            queue_buttons(&last),
            vec![
                ("Back", QueueAction::Toggle),
                ("Earlier", QueueAction::Page(0))
            ]
        );
        assert_eq!(
            queue_buttons(&QueueView::Unavailable),
            vec![("Back", QueueAction::Toggle)]
        );
    }

    #[test]
    fn preview_uses_drag_coordinates_and_expires_on_track_change() {
        use crate::island::fade::Dissolve;
        use crate::sources::playback::{Timeline, Tint, TrackTarget};

        let mut deck = Deck {
            name: "mpv".into(),
            target: TrackTarget {
                owner: ":1.2".into(),
                track_id: Some("/Track/0".into()),
            },
            track: Dissolve::new(Track::default(), Mode::Spring),
            timeline: Timeline {
                position: Duration::ZERO,
                at: Instant::now(),
                length: Duration::from_secs(120),
                rate: 0.0,
            },
            lyric: None,
            accent: Tint::new(None, Mode::Spring),
            can_play: true,
            can_pause: false,
            can_previous: true,
            can_next: true,
            can_seek: true,
        };
        let scope = |deck: &Deck| Some(feedback_scope("monitor", 1, deck));
        let mut feedback = Feedback::default();
        feedback.begin(scope(&deck));
        feedback.preview = Some(seek_fraction(SIDE + 50.0, 200.0));
        deck.timeline.position = Duration::from_secs(72);
        feedback.begin(scope(&deck));
        assert_eq!(feedback.preview, Some(0.25));
        assert_eq!(seek_fraction(0.0, 200.0), 0.0);
        assert_eq!(seek_fraction(300.0, 200.0), 1.0);
        deck.target.track_id = Some("/Track/1".into());
        feedback.begin(scope(&deck));
        assert_eq!(feedback.preview, None);
        let before = scope(&deck);
        deck.target.owner = ":1.3".into();
        assert_ne!(scope(&deck), before);
    }

    #[test]
    fn transport_reverses_in_place_and_stops_at_rest_or_reduced_motion() {
        let mut button = ButtonMotion::default();
        let mut timings = Timings::default();
        let now = Instant::now();
        let mid = now + Duration::from_millis(50);
        assert_eq!(button.sample(false, timings, now), (1.0, false));
        button.hovered = true;
        assert_eq!(button.sample(false, timings, now), (1.0, true));
        let (scale, moving) = button.sample(false, timings, mid);
        assert!(moving && scale > 1.0);
        button.held = true;
        assert_eq!(button.sample(false, timings, mid), (scale, true));
        let end = mid + Duration::from_secs(1);
        assert_eq!(button.sample(false, timings, end), (0.90, false));
        timings.motion = Mode::Reduced;
        assert_eq!(button.sample(false, timings, end), (1.0, false));
    }

    fn grid() -> Vec<Vec<(At, f32)>> {
        vec![
            vec![(At::Timeline, 0.5)],
            vec![(At::Play, 0.2), (At::Controls, 0.9)],
        ]
    }

    // a press hides the ring through the Focus Service: a read guard held across its write once froze
    // the shell at the first click
    #[test]
    fn hiding_the_ring_does_not_wait_on_itself() {
        let (done, ended) = std::sync::mpsc::channel();

        // shown, so that hiding it is a write, which `store` skips when nothing changes
        let visit = IslandService::read().visit();
        *Focus::<At>::write() = Focus {
            ring: crate::surfaces::ring::Ring::start(visit, true),
        };

        std::thread::spawn(move || {
            hide();
            let _ = done.send(());
        });

        assert!(
            ended
                .recv_timeout(std::time::Duration::from_secs(5))
                .is_ok()
        );
    }

    // a ring that hides is shown by the first key, which seeks nothing
    #[test]
    fn a_hidden_ring_is_shown_before_a_key_seeks() {
        let hidden = Focus::<At>::default().of(1, false);

        let (shown, act) = step(hidden, Key::Right, &grid(), 0).unwrap();

        assert_eq!(act, None);
        assert_eq!(shown.ring.on(&grid(), 0), Some(At::Timeline));

        let (_, act) = step(shown, Key::Left, &grid(), 0).unwrap();

        assert_eq!(act, Some(Act::Step(At::Timeline, -1)));
    }

    // Left and Right move a level, so the ring leaves the timeline only by Down or Tab
    #[test]
    fn arrows_on_the_timeline_do_not_move_the_ring() {
        let focus = Focus::<At>::default().of(1, true);

        let (after, _) = step(focus.clone(), Key::Right, &grid(), 0).unwrap();

        assert_eq!(after.ring.on(&grid(), 0), Some(At::Timeline));
        assert_eq!(step(focus.clone(), Key::Enter, &grid(), 0), None);

        let (after, _) = step(focus, Key::Down, &grid(), 0).unwrap();

        assert_eq!(after.ring.on(&grid(), 0), Some(At::Play));
    }

    #[test]
    fn output_fits_between_volume_and_controls() {
        let width = geometry::MEDIA.width - 2.0 * INSET;
        for controls in [false, true] {
            let layout = controls_layout(width, controls, true);
            let volume_end = layout.speaker_center + TARGET / 2.0 + VOLUME_GAP + layout.volume_bar;
            assert!(layout.volume_bar >= TARGET);
            assert!(volume_end < layout.output_center - OUTPUT_WIDTH / 2.0);
            let end = layout.output_center + OUTPUT_WIDTH / 2.0;
            assert!(end <= width);
            assert!(!controls || end < layout.controls_center - BUTTON / 2.0);
        }
    }

    #[test]
    fn output_cycles_only_when_another_device_is_available() {
        assert_eq!(next_output(0, None, None), None);
        assert_eq!(next_output(1, None, None), Some(0));
        assert_eq!(next_output(1, Some(0), None), None);
        assert_eq!(next_output(3, Some(1), None), Some(2));
        assert_eq!(next_output(3, Some(2), None), Some(0));
    }

    #[test]
    fn failed_output_is_skipped_unless_it_is_the_only_alternative() {
        let (a, b, c) = (Some(0), Some(1), Some(2));
        assert_eq!(next_output(3, a, None), b);
        assert_eq!(next_output(3, a, b), c);
        assert_eq!(next_output(3, c, None), a);
        assert_eq!(next_output(2, a, b), b);
        assert_eq!(next_output(3, c, a), b);
    }

    #[test]
    fn consecutive_failures_advance_past_each_failed_output_and_wrap_past_the_default() {
        let (a, b, c, d) = (Some(0), Some(1), Some(2), Some(3));
        assert_eq!(next_output(4, a, None), b);
        assert_eq!(next_output(4, a, b), c);
        assert_eq!(next_output(4, a, c), d);
        assert_eq!(next_output(4, a, d), b);
    }

    #[test]
    fn artwork_shapes_fit_the_player_frame() {
        assert_eq!(artwork_radius("theme"), theme::panel_radius(radius::ROW));
        assert_eq!(artwork_radius("square"), 0.0);
        assert_eq!(artwork_radius("rounded"), ART / 4.0);
        assert_eq!(artwork_radius("circle"), ART / 2.0);
    }

    #[test]
    fn artwork_ink_keeps_contrast_in_both_tones() {
        for roles in [theme::ISLAND_DARK, theme::ISLAND_LIGHT] {
            for (high, minimum) in [(false, 4.5), (true, 7.0)] {
                for accent in [roles.surface, roles.on_surface, Color::rgb(140, 90, 190)] {
                    let (fill, ink) = artwork_action(roles, accent, high);
                    assert!(theme::contrast(fill, ink) >= minimum);
                }
            }
        }
    }

    #[test]
    fn live_meter_follows_the_active_row_and_leaves_gaps_clear() {
        let lines = |active| View::Lines {
            rows: vec![],
            active,
            end: None,
            target: "song".into(),
        };
        assert_eq!(lyric_meter_top(Some(&lines(Some(0))), true), Some(20.5));
        assert_eq!(lyric_meter_top(Some(&lines(Some(1))), true), Some(39.5));
        assert_eq!(lyric_meter_top(Some(&lines(None)), true), None);
        assert_eq!(lyric_meter_top(Some(&lines(Some(0))), false), None);
        assert_eq!(lyric_meter_top(None, true), None);
    }

    #[test]
    fn lyric_progress_follows_seeks_and_stops_at_the_boundary() {
        let seconds = Duration::from_secs;
        let view = View::Lines {
            rows: vec![lyrics::Line {
                at: seconds(1),
                text: "line".into(),
            }],
            active: Some(0),
            end: Some(seconds(5)),
            target: "song".into(),
        };
        let at = |position| line_progress(&view, seconds(position), seconds(10), false);
        assert_eq!(at(3), Some(0.5));
        assert_eq!(at(1), Some(0.0));
        assert_eq!(at(0), None);
        assert_eq!(at(5), None);
        assert_eq!(line_progress(&view, seconds(2), seconds(2), false), None);
        assert_eq!(line_progress(&view, seconds(2), seconds(10), true), None);
    }

    #[test]
    fn lyric_focus_cannot_seek_another_track_with_the_same_stamp() {
        let stamp = Duration::from_secs(3);
        let focus = Focus::<At>::default().of(1, true);
        let rows = |track: &str| {
            vec![
                vec![(At::Lyric(track.into(), stamp), 0.5)],
                vec![(At::Timeline, 0.5)],
            ]
        };
        let (focus, _) = step(focus, Key::Up, &rows("one"), 1).unwrap();
        assert_eq!(focus.ring.on(&rows("two"), 1), None);
        // Lost focus falls back to the timeline, where Space does nothing.
        assert_eq!(step(focus, Key::Space, &rows("two"), 1), None);
    }

    #[test]
    fn lyrics_seek_only_valid_timestamps_on_seekable_players() {
        let length = Duration::from_secs(60);
        let stamp = Duration::from_millis(12_345);
        assert_eq!(lyric_seek("track", false, length, stamp), None);
        assert_eq!(lyric_seek("track", true, length, length), None);
        assert_eq!(lyric_seek("track", true, Duration::ZERO, stamp), None);
        let target = lyric_seek("track", true, length, stamp).unwrap();
        let rows = vec![vec![(target, 0.5)], vec![(At::Timeline, 0.5)]];
        let focus = Focus::<At>::default().of(1, true);
        let (focus, _) = step(focus, Key::Up, &rows, 1).unwrap();
        let (_, act) = step(focus, Key::Enter, &rows, 1).unwrap();
        assert_eq!(act, Some(Act::Press(At::Lyric("track".into(), stamp))));
    }

    #[test]
    fn a_press_beyond_the_bar_lands_on_the_track_s_ends() {
        let length = Duration::from_secs(200);

        assert_eq!(place(length, -0.3), Duration::ZERO);
        assert_eq!(place(length, 0.5), Duration::from_secs(100));
        assert_eq!(place(length, 1.4), length);
    }
}
