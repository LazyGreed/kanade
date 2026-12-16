//! The Satellites beside the body.

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Button, Center, Color, Column, Cursor, MutexExt, Rectangle, Row, Text, Widget, children,
    request_frame,
};

use crate::config;
use crate::icon::Icon;
use crate::island::activity::{Activity, Class, Clip, Detail, Frame, Id, Kind, Leaving};
use crate::island::geometry::{self, Canvas, Hang, Rect, Shape};
use crate::island::motion::Mode;
use crate::island::satellites::{Mark, Satellites, Shown};
use crate::island::service::IslandService;
use crate::pane;
use crate::sources::{media, session, timer};
use crate::theme;

use super::status::{charge_tone, timer_tone};

// reference origin for live indicator breathing on Satellite pills
static PULSE_START: OnceLock<Instant> = OnceLock::new();

// smooth breathing opacity in [0.62, 1.0] for active recording/dictation indicators
fn pulse_wave(elapsed_secs: f32) -> f32 {
    let phase = (elapsed_secs * 2.8).sin() * 0.5 + 0.5;
    0.62 + 0.38 * phase
}

fn live_pulse(now: Instant) -> f32 {
    if config::get().island.motion == Mode::Reduced {
        return 1.0;
    }
    request_frame();
    let elapsed = now
        .saturating_duration_since(*PULSE_START.get_or_init(|| now))
        .as_secs_f32();
    pulse_wave(elapsed)
}

fn mark_opacity(content: f32, shape: f32) -> f32 {
    if shape > 0.0 && shape.is_finite() && content.is_finite() {
        content.clamp(0.0, shape) / shape
    } else {
        0.0
    }
}

fn badge_visible(shown: &Shown<'_>, at: Rect, body: Rect) -> bool {
    !shown.leaving
        && shown.content_opacity > 0.0
        && (at.x >= body.right() || at.right() <= body.x || at.y >= body.bottom())
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Target {
    output: String,
    id: Option<Id>,
}

static HOVERED: Mutex<Option<Target>> = Mutex::new(None);

struct CardDrag {
    target: Target,
    current: usize,
    cards: Vec<(Id, Option<u32>)>,
    dragged: bool,
    preview: Option<usize>,
}

static DRAG: Mutex<Option<CardDrag>> = Mutex::new(None);

impl CardDrag {
    fn update(&mut self, dx: f32, dy: f32) {
        self.dragged |= dx.hypot(dy) >= 6.0;
        let count = self.cards.len();
        self.preview = if count >= 2 && dx.abs() >= 32.0 && dx.abs() > dy.abs() {
            let step = if dx < 0.0 { 1 } else { count - 1 };
            Some((self.current + step) % count)
        } else {
            None
        };
    }

    fn hint(&self) -> Option<(String, &'static str)> {
        if !self.dragged {
            return None;
        }
        Some(match self.preview {
            Some(i) => (
                format!(
                    "{} · {} of {}",
                    self.cards[i].0.kind().name(),
                    i + 1,
                    self.cards.len()
                ),
                "Release to show activity",
            ),
            None => ("Drag left or right".into(), "Release to cancel"),
        })
    }
}

pub(super) fn cancel_drag(output: &str) -> bool {
    let mut drag = DRAG.locked();
    if drag.as_ref().is_some_and(|d| d.target.output == output) {
        *drag = None;
        request_frame();
        return true;
    }
    false
}

impl Target {
    fn hover(&self, inside: bool) {
        let mut hovered = HOVERED.locked();
        if inside {
            *hovered = Some(self.clone());
        } else if hovered.as_ref() == Some(self) {
            *hovered = None;
        } else {
            return;
        }
        drop(hovered);
        request_frame();
    }

    fn button(self, at: Rect) -> Rectangle {
        let hover = self.clone();
        let start = self.clone();
        let motion = self.clone();
        let end = self.clone();
        Rectangle::new()
            .width(at.width)
            .height(at.height)
            .translate(at.x, at.y)
            .identity(("satellite", &self))
            .cursor(Cursor::Pointer)
            .semantics(|| match &self.id {
                Some(id) => {
                    Semantics::new(Role::Button, format!("Show {} activity", id.kind().name()))
                }
                None => Semantics::new(Role::Button, "Show next hidden activity"),
            })
            .on_hover(move |inside| hover.hover(inside))
            .on_click_drag(
                move || {
                    let (current, cards) =
                        IslandService::read().card_order(&start.output, Instant::now());
                    *DRAG.locked() = Some(CardDrag {
                        target: start.clone(),
                        current,
                        cards,
                        dragged: false,
                        preview: None,
                    });
                },
                move |dx, dy| {
                    if let Some(drag) = DRAG.locked().as_mut().filter(|d| d.target == motion) {
                        drag.update(dx, dy);
                        request_frame();
                    }
                },
                move |released| {
                    let Some(drag) = DRAG.locked().take_if(|d| d.target == end) else {
                        return true;
                    };
                    request_frame();
                    if released && let Some(index) = drag.preview {
                        let now = Instant::now();
                        let mut island = IslandService::write();
                        if island.frame(&end.output, now).can_reveal(end.id.as_ref()) {
                            island.release_card(
                                &end.output,
                                &(drag.current, drag.cards),
                                index,
                                now,
                            );
                        }
                    }
                    drag.dragged
                },
            )
            .on_click(move |button| {
                if button == Button::Left {
                    let now = Instant::now();
                    match &self.id {
                        Some(id) => IslandService::write().reveal_satellite(&self.output, id, now),
                        None => IslandService::write().reveal_overflow(&self.output, now),
                    }
                }
            })
    }
}

fn media_hint(playing: bool, toggle: Option<&media::Control>) -> &'static str {
    match (playing, toggle) {
        (true, Some(media::Control::Pause(_))) => "Show media to pause",
        (false, Some(media::Control::Play(_))) => "Show media to play",
        _ => "Show media",
    }
}

// Only numeric status and fixed copy belong here. Titles, paths and action labels can be private.
fn suggestion(mark: &Mark, now: Instant) -> (String, &'static str) {
    let activity = match mark {
        Mark::Overflow(count) => return (format!("{count} hidden"), "Show next activity"),
        Mark::Activity(activity) => activity,
    };
    match activity.detail() {
        Detail::Timer(timer, _) => {
            let left = timer::clock(timer, now);
            let (state, key, hint) = if timer.paused.is_some() {
                ("Paused", "resume", "Show timer to resume")
            } else {
                ("Timer", "pause", "Show timer to pause")
            };
            let available = activity.actions().iter().any(|action| action.key == key);
            (
                format!("{state} · {left}"),
                if available { hint } else { "Show timer" },
            )
        }
        Detail::Media(track) => {
            let status = if track.playing { "Playing" } else { "Paused" };
            let controls = media::peek(track);
            let toggle = controls.as_ref().and_then(|peek| peek.buttons[1].as_ref());
            (status.into(), media_hint(track.playing, toggle))
        }
        Detail::Recording(Clip::Recording {
            paused,
            elapsed_secs,
            ..
        }) => {
            let state = if *paused { "Paused" } else { "Recording" };
            (
                format!("{state} · {}:{:02}", elapsed_secs / 60, elapsed_secs % 60),
                "Show recording controls",
            )
        }
        Detail::Battery(charge) => (
            format!("Battery · {}%", charge.percent),
            "Show power status",
        ),
        Detail::Live(job) => {
            let status = super::live::percent(job)
                .map_or_else(|| "Live activity".into(), |p| format!("Progress · {p}"));
            (
                status,
                if activity.actions().is_empty() {
                    "Show details"
                } else {
                    "Show activity controls"
                },
            )
        }
        _ => (activity.kind().name().replace('-', " "), "Show activity"),
    }
}

fn hint_bounds(at: Rect, hang: Hang, canvas: Canvas) -> Rect {
    use geometry::Edge;
    let width = 202.0_f32.min(canvas.width);
    let height = 52.0_f32.min(canvas.height);
    // Clear the thicker Peek behind the dot, including on vertical edges.
    let gap = geometry::SATELLITE_GAP + (geometry::PEEK.height - geometry::SATELLITE) / 2.0;
    let x = match hang.edge {
        Edge::Left => at.right() + gap,
        Edge::Right => at.x - gap - width,
        _ => at.x + (at.width - width) / 2.0,
    };
    let y = match hang.edge {
        Edge::Top => at.bottom() + gap,
        Edge::Bottom => at.y - gap - height,
        _ => at.y + (at.height - height) / 2.0,
    };
    Rect {
        x: x.clamp(0.0, canvas.width - width),
        y: y.clamp(0.0, canvas.height - height),
        width,
        height,
    }
}

fn hint(at: Rect, hang: Hang, canvas: Canvas, status: String, action: &str) -> Rectangle {
    let bounds = hint_bounds(at, hang, canvas);
    let colors = theme::island();
    Rectangle::new()
        .width(bounds.width)
        .height(bounds.height)
        .translate(bounds.x, bounds.y)
        .radius(14.0)
        .fill(colors.surface_container_high)
        .border(1.0, theme::pane_rim())
        .clip()
        .align_child(Center, Center)
        .child(
            Column::new(children![
                Text::new(status)
                    .size(theme::text::LABEL)
                    .weight(theme::text::SEMIBOLD)
                    .color(colors.on_surface)
                    .elide(),
                Text::new(action)
                    .size(theme::text::LABEL_SMALL)
                    .color(colors.on_surface_variant)
                    .elide(),
            ])
            .gap(3.0)
            .align(Center),
        )
}

// the Satellites, then the ones past the cap as one "+N"
pub(super) fn satellites(
    (satellites, frame): (&Satellites, &Frame),
    output: &str,
    body: Rect,
    hang: Hang,
    canvas: Canvas,
    shape: Shape,
    now: Instant,
) -> (Vec<Box<dyn Widget>>, Vec<Rect>) {
    let mut areas = Vec::new();
    let mut controls = Vec::<Box<dyn Widget>>::new();
    let mut preview = DRAG
        .locked()
        .as_ref()
        .filter(|d| d.target.output == output)
        .and_then(|d| Some((d.target.clone(), d.hint()?)));
    let dragging = preview.is_some();
    let placed: Vec<_> = satellites
        .shown(now)
        .into_iter()
        .map(|shown| {
            let mark = match shown.mark {
                Mark::Activity(activity) => activity_mark(activity, output, now, shown.presence),
                Mark::Overflow(count) => label(format!("+{count}"), theme::island().on_surface),
            };
            // The surrounding shape keeps its own fade while its mark clears the joining neck.
            let mark = Box::new(
                Rectangle::new()
                    .width(mark.width())
                    .height(mark.height())
                    .child(mark)
                    .opacity(mark_opacity(shown.content_opacity, shown.opacity)),
            ) as Box<dyn Widget>;
            let at = shown.placement(body, hang, canvas);

            if badge_visible(&shown, at, body) && frame.can_reveal(shown.mark.key()) {
                let hit = Rect {
                    x: at.x.round(),
                    y: at.y.round(),
                    ..at
                };
                let target = Target {
                    output: output.to_owned(),
                    id: shown.mark.key().cloned(),
                };
                if let Some((_, (status, action))) =
                    preview.take_if(|(source, _)| source == &target)
                {
                    controls.push(Box::new(hint(hit, hang, canvas, status, action)));
                } else if !dragging && HOVERED.locked().as_ref() == Some(&target) {
                    let (status, action) = suggestion(shown.mark, now);
                    controls.push(Box::new(hint(hit, hang, canvas, status, action)));
                }
                controls.push(Box::new(target.button(hit)));
                areas.push(hit);
            }
            (shown.slot, at, mark, shown.opacity)
        })
        .collect();

    /*
     * one liquid shape with the body, whose neck stretches and snaps as a dot comes out, where the
     * finish and motion allow it; else each dot its own fill
     */
    let mut by_slot: Vec<_> = placed
        .iter()
        .map(|(slot, at, _, opacity)| (*slot, *at, *opacity))
        .collect();

    by_slot.sort_by(|a, b| a.0.total_cmp(&b.0));

    let blob = pane::blob(
        pane::Body {
            x: body.x,
            y: body.y,
            width: body.width,
            height: body.height,
            radius: shape.radius,
            join: None,
        },
        geometry::SATELLITE_GAP,
        &by_slot
            .into_iter()
            .map(|(_, at, opacity)| pane::Dot {
                x: at.x,
                y: at.y,
                diameter: at.width,
                opacity,
            })
            .collect::<Vec<_>>(),
    );
    let joined = blob.is_some();

    let layers = blob
        .map(|blob| Box::new(blob) as Box<dyn Widget>)
        .into_iter()
        .chain(placed.into_iter().map(|(_, at, mark, opacity)| {
            let dot = dot(at, mark, !joined);

            Box::new(dot.opacity(opacity)) as Box<dyn Widget>
        }))
        .chain(controls)
        .collect();
    (layers, areas)
}

/*
 * a battery shows its number in its tone, a timer, countdown or reminder what is left, a
 * recording that it records in the capture tone, caffeine its cup, media its cover as a disc, turning while it plays, a live Activity how far along
 * or its mark, the night light its sunset, a refusal or no answer a mark in the critical tone, the
 * rest their Kind
 */
pub(super) fn satellite_mark(activity: &Activity, output: &str, now: Instant) -> Box<dyn Widget> {
    activity_mark(activity, output, now, 1.0)
}

// A device glyph swells briefly in transit. Reduced motion snaps to either endpoint.
fn device_size(presence: f32) -> f32 {
    14.0 + 8.0 * presence * (1.0 - presence)
}

fn activity_mark(
    activity: &Activity,
    output: &str,
    now: Instant,
    presence: f32,
) -> Box<dyn Widget> {
    match activity.detail() {
        // the mark of a paused recording is the pause, as a label that long would not fit
        Detail::Recording(Clip::Recording { paused: true, .. }) => {
            Box::new(Icon::Pause.on(14.0, theme::signals().capture))
        }
        Detail::Recording(_) => Box::new(
            Icon::Capture
                .on(device_size(presence), theme::signals().capture)
                .opacity(live_pulse(now)),
        ),
        Detail::Caffeine(_) => Box::new(Icon::Cup.on(14.0, theme::signals().warning)),
        Detail::Dictation(_) => Box::new(
            Icon::Microphone
                .on(device_size(presence), theme::signals().privacy)
                .opacity(live_pulse(now)),
        ),
        Detail::Media(track) => Box::new(super::media::disc(track, output, 20.0, now)),
        Detail::Live(job) => super::live::satellite(job),
        Detail::NightLight(_) => Box::new(Icon::Sunset.on(14.0, theme::signals().warning)),
        Detail::ScreenTime(_) => Box::new(Icon::Stopwatch.draw(14.0)),
        Detail::Hardware(event) => Box::new(mark(event.class).draw(device_size(presence))),
        Detail::Reminder(reminder) => label(reminder.short.clone(), theme::island().on_surface),
        Detail::Battery(charge) => label(charge.percent.to_string(), charge_tone(charge)),
        Detail::Workspace(workspace) => {
            label(workspace.index.to_string(), theme::signals().critical)
        }
        Detail::Timer(countdown, _) => label(timer::short(countdown, now), timer_tone(countdown)),
        Detail::Session(Leaving::Counting { countdown, .. }) => label(
            format!("{}s", session::left(countdown, now)),
            theme::island().on_surface,
        ),
        Detail::Session(Leaving::Failed { .. } | Leaving::Unanswered { .. }) => {
            label(String::from("!"), theme::signals().critical)
        }
        _ => label(
            abbreviation(activity.kind()).to_owned(),
            theme::island().on_surface,
        ),
    }
}

// the mark of a device event's class
pub(super) fn mark(class: Class) -> Icon {
    match class {
        Class::Bluetooth => Icon::Bluetooth,
        Class::Charger => Icon::Bolt,
        Class::Output => Icon::Speaker(1),
        Class::Wifi => Icon::Wifi,
    }
}

pub(super) fn label(text: String, tone: Color) -> Box<dyn Widget> {
    Box::new(
        Text::new(text)
            .tabular()
            .size(theme::text::LABEL_SMALL)
            .color(tone)
            .weight(theme::text::SEMIBOLD),
    )
}

// a Satellite's dot; without its own fill when the liquid shape under it draws that
pub(super) fn dot(at: Rect, mark: Box<dyn Widget>, filled: bool) -> Rectangle {
    let dot = Rectangle::new()
        .width(at.width)
        .height(at.height)
        .radius(at.width / 2.0)
        .continuous();

    let dot = if filled {
        // the body's own fill and rim, so a dot standing apart is the same pane
        dot.fill(crate::pane::body_fill())
            .border(1.0, theme::pane_rim())
    } else {
        dot
    };

    dot.align_child(Center, Center)
        .translate(at.x, at.y)
        .child(Row::new(vec![mark]))
}

// stand-in for each Kind's glyph, distinct per Kind
pub(super) fn abbreviation(kind: Kind) -> &'static str {
    match kind {
        Kind::Media => "M",
        Kind::Notification => "N",
        Kind::Volume => "V",
        Kind::Brightness => "Br",
        Kind::Workspace => "W",
        Kind::Battery => "Ba",
        Kind::Network => "Nw",
        Kind::Bluetooth => "Bt",
        Kind::Timer => "T",
        Kind::Recording => "Rec",
        Kind::Caffeine => "Cf",
        Kind::Dictation => "Dc",
        Kind::ScreenTime => "St",
        Kind::Session => "Ss",
        Kind::Mode => "Md",
        Kind::Live => "Lv",
        Kind::NightLight => "Nl",
        Kind::Reminder => "Rm",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn card_drag_wraps_and_returning_cancels_without_clicking() {
        let mut drag = CardDrag {
            target: Target {
                output: "test".into(),
                id: None,
            },
            current: 0,
            cards: ["one", "two", "three"]
                .map(|key| (Id::new(Kind::Timer, key), None))
                .to_vec(),
            dragged: false,
            preview: None,
        };
        drag.update(3.0, 2.0);
        assert!(!drag.dragged);
        drag.update(40.0, 2.0);
        assert_eq!(drag.preview, Some(2));
        drag.update(-40.0, 2.0);
        assert_eq!(drag.preview, Some(1));
        assert!(!drag.hint().unwrap().0.contains("two"));
        drag.update(-40.0, 50.0);
        assert_eq!(drag.preview, None);
        drag.update(0.0, 0.0);
        assert!(drag.dragged && drag.preview.is_none());
    }

    #[test]
    fn hints_exclude_private_metadata_and_follow_playback() {
        use crate::island::activity::{Priority, Track, fixture::persistent};
        let now = Instant::now();
        for (playing, status) in [(true, "Playing"), (false, "Paused")] {
            let media = persistent(Id::new(Kind::Media, "private player"), Priority::Media)
                .with_detail(Detail::Media(Track {
                    title: "private title".into(),
                    artist: "private artist".into(),
                    art: Some("/private/cover".into()),
                    playing,
                    ..Track::default()
                }));
            assert_eq!(
                suggestion(&Mark::Activity(media), now),
                (status.to_owned(), "Show media")
            );
        }
        assert_eq!(
            suggestion(&Mark::Overflow(5), now),
            ("5 hidden".into(), "Show next activity")
        );
    }

    #[test]
    fn media_hints_require_the_matching_peek_control() {
        let play = media::Control::Play("private".into());
        let pause = media::Control::Pause("private".into());
        assert_eq!(media_hint(true, Some(&pause)), "Show media to pause");
        assert_eq!(media_hint(false, Some(&play)), "Show media to play");
        assert_eq!(media_hint(true, Some(&play)), "Show media");
        assert_eq!(media_hint(false, Some(&pause)), "Show media");
    }

    #[test]
    fn actionless_focus_timer_keeps_the_countdown_without_promising_controls() {
        use crate::island::activity::{Action, Countdown, Priority, fixture::persistent};
        use std::time::Duration;
        let now = Instant::now();
        let running = Countdown::new(Duration::from_secs(300), now);
        for (timer, status, key, hint) in [
            (running, "Timer · 05:00", "pause", "Show timer to pause"),
            (
                running.pause(now),
                "Paused · 05:00",
                "resume",
                "Show timer to resume",
            ),
        ] {
            let focus = persistent(Id::new(Kind::Timer, "focus"), Priority::Ongoing)
                .with_detail(Detail::Timer(timer, None));
            assert_eq!(
                suggestion(&Mark::Activity(focus.clone()), now),
                (status.to_owned(), "Show timer")
            );
            let actionable = focus.with_actions(vec![Action {
                key: key.into(),
                label: "private".into(),
            }]);
            assert_eq!(
                suggestion(&Mark::Activity(actionable), now),
                (status.to_owned(), hint)
            );
        }
    }

    #[test]
    fn detached_activity_targets_and_hints_fit_each_edge() {
        use crate::island::activity::{Priority, fixture::persistent};
        use geometry::Edge;
        let mark = Mark::Activity(persistent(Id::new(Kind::Timer, "timer"), Priority::Ongoing));
        let mut shown = Shown {
            mark: &mark,
            slot: 0.0,
            leaving: false,
            presence: 1.0,
            opacity: 1.0,
            content_opacity: 1.0,
        };
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            let hang = Hang {
                edge,
                ..Hang::default()
            };
            let canvas = Canvas::around(geometry::DEFAULT_LARGEST, hang);
            let shape = if hang.sideways() {
                geometry::Shape {
                    width: geometry::PEEK.height,
                    height: geometry::PEEK.width,
                    ..geometry::PEEK
                }
            } else {
                geometry::PEEK
            };
            let body = geometry::body(shape, hang, canvas);
            let at = shown.placement(body, hang, canvas);
            assert!(badge_visible(&shown, at, body));
            let hint = hint_bounds(at, hang, canvas);
            assert!(hint.x >= 0.0 && hint.y >= 0.0);
            assert!(
                hint.right() <= body.x
                    || hint.x >= body.right()
                    || hint.bottom() <= body.y
                    || hint.y >= body.bottom()
            );
            assert!(hint.right() <= canvas.width && hint.bottom() <= canvas.height);
            assert!(
                hint.right() <= at.x
                    || hint.x >= at.right()
                    || hint.bottom() <= at.y
                    || hint.y >= at.bottom()
            );
            shown.leaving = true;
            assert!(!badge_visible(&shown, at, body));
            shown.leaving = false;
        }
    }

    #[test]
    fn split_to_peek_keeps_overflow_clickable_on_the_same_side() {
        let hang = Hang::default();
        let canvas = Canvas::around(geometry::DEFAULT_LARGEST, hang).within(500.0, 800.0);
        for slot in [1.0, 1.25, 1.5, 1.9, 2.0] {
            let shown = Shown {
                mark: &Mark::Overflow(2),
                slot,
                leaving: false,
                presence: 1.0,
                opacity: 1.0,
                content_opacity: 1.0,
            };
            let mut shape = geometry::SPLIT;
            shape.height += (geometry::PEEK.height - shape.height) * (slot - 1.0);
            let body = geometry::body(shape, hang, canvas);
            let at = shown.placement(body, hang, canvas);
            assert_eq!((at.x, at.right()), (60.0, 92.0));
            assert!(badge_visible(&shown, at, body));
        }
    }

    #[test]
    fn only_a_visible_detached_badge_takes_clicks() {
        let mut shown = Shown {
            mark: &Mark::Overflow(2),
            leaving: false,
            slot: 2.0,
            presence: 1.0,
            opacity: 1.0,
            content_opacity: 1.0,
        };
        for side in [
            geometry::Side::Start,
            geometry::Side::Middle,
            geometry::Side::End,
        ] {
            let hang = Hang {
                side,
                ..Hang::default()
            };
            let canvas = Canvas::around(geometry::DEFAULT_LARGEST, hang);
            let body = geometry::body(geometry::PEEK, hang, canvas);
            let dot = |slot, presence| geometry::satellite(body, hang, canvas, slot, presence);
            let at = dot(2.0, 1.0);
            assert!(badge_visible(&shown, dot(0.0, 1.0), body));
            assert!(badge_visible(&shown, at, body));
            assert!(!badge_visible(&shown, dot(2.0, 0.0), body));
            shown.leaving = true;
            assert!(!badge_visible(&shown, at, body));
            shown.leaving = false;
            shown.content_opacity = 0.0;
            assert!(!badge_visible(&shown, at, body));
            shown.content_opacity = 1.0;
        }
    }

    #[test]
    fn device_glyph_only_grows_between_snapped_positions() {
        assert_eq!(device_size(0.0), 14.0);
        assert_eq!(device_size(0.5), 16.0);
        assert_eq!(device_size(1.0), 14.0);
    }

    #[test]
    fn mark_fade_is_relative_to_the_shape_and_always_finite() {
        assert_eq!(mark_opacity(0.25, 0.5), 0.5);
        assert_eq!(mark_opacity(1.0, f32::MIN_POSITIVE), 1.0);
        for invalid in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(mark_opacity(0.0, invalid), 0.0);
            assert_eq!(mark_opacity(invalid, 0.5), 0.0);
        }
    }

    #[test]
    fn pulse_wave_stays_within_subtle_breathing_bounds() {
        for step in 0..=40 {
            let opacity = pulse_wave(step as f32 * 0.1);
            assert!(
                (0.619..=1.001).contains(&opacity),
                "unexpected opacity {opacity}"
            );
        }
    }

    #[test]
    fn abbreviations_are_unique_across_all_kinds() {
        let unique: HashSet<_> = Kind::ALL.into_iter().map(abbreviation).collect();
        assert_eq!(unique.len(), Kind::ALL.len());
    }
}
