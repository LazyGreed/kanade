//! Banners: each notification as it arrives, on the focused output, hanging from
//! the Island on its edge and side: each comes out of the Island's body, as its twin stretching
//! into a card, and goes back into it. UI over `notifications`, which keeps the bus, the history
//! and DND; closing a Banner leaves the notification in the history. Plain text only, and an
//! action runs only on a click, never from the keyboard. The one place a Banner takes the keyboard
//! is its reply field, when the sender asked for one: a click on the field gives the
//! window the keyboard, Enter sends.

mod motion;
mod stack;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::sources::notifications::{Notification, Notifications, Urgency};
use kanade_runtime::idle::{Idle, PRESENCE};
use kanade_runtime::queue::Nudge;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Button, Center, Column, Cursor, Horizontal, InputArea, Keyboard, Layer, LayerWindow, Monitor,
    Monitors, Padding, Rectangle, Row, Size, SpaceBetween, Stack as Layers, Start, Text, TextInput,
    Vertical, Widget, Zone, children, request_frame,
};
use kanade_runtime::{MutexExt, service::Service};

use motion::Motion;
pub use stack::Banner;
use stack::{MOST, Stack};

use crate::icon::Icon;
use crate::island::geometry::{self, Canvas, Edge, Hang, Rect, Shape, Side};
use crate::island::service::IslandService;
use crate::look::{Anchor, Entrance};
use crate::merge;
use crate::scene::Stand;
use crate::shadow::{self, ShadowStyle};
use crate::sources::notifications;
use crate::theme::space::TARGET;
use crate::theme::{self, ThemeRoles, radius};
use crate::{autohide, config, dock, modules, pane, view};

pub(crate) const WIDTH: f32 = 360.0;
pub(crate) const GAP: f32 = 8.0;
const INSET: f32 = 12.0;

const TILE: f32 = 36.0;
const TILE_GAP: f32 = 10.0;

// past this many a Banner shows only the first ones; the sender's own window has the rest
const MOST_ACTIONS: usize = 3;
const ACTION_WIDTH: f32 = 120.0;
const PILL_PADDING: f32 = 10.0;

// the body wraps to at most this many lines, elided past them
const BODY_LINES: usize = 2;
const EXPANDED_LINES: usize = 8;

/*
 * how far out of the Island a morphing Banner is when it has parted from the body and shows whole,
 * and when it takes the pointer and what it says starts to show
 */
const PARTS: f32 = 0.3;
const TAKES: f32 = 0.6;
const DRAG_LIMIT: f32 = WIDTH * 0.7;

// how small a fading Banner starts
const FADE_SCALE: f32 = 0.92;

// how each output's Banners move, kept between draws
static MOTIONS: LazyLock<Mutex<HashMap<String, Motion>>> = LazyLock::new(Mutex::default);

// monitor-independent reply field slot per Banner id, kept until the Banner leaves Banners
static PANES: LazyLock<Mutex<Panes>> = LazyLock::new(Mutex::default);

// when each Banner arrived, for relative timestamps ("now", "1m") on the card header
static ARRIVED: LazyLock<Mutex<HashMap<u32, Instant>>> = LazyLock::new(Mutex::default);

// the tallest a Banner gets, as its text lays out the same for good
static TALLEST: OnceLock<f32> = OnceLock::new();

// the quiet pill under the cards, as tall as it lays out for good
static MORE_HEIGHT: LazyLock<f32> = LazyLock::new(|| {
    tall(
        &Text::new("N more")
            .size(theme::text::LABEL_SMALL)
            .weight(theme::text::MEDIUM),
    ) + 8.0
});

/*
 * a deadline change nudges listen(), which otherwise sleeps until the next deadline; one pending
 * nudge is enough, since listen() reads the deadline again when it wakes
 */
static NUDGE: LazyLock<Nudge> = LazyLock::new(Nudge::new);

/*
 * written by the notifications and niri sources, and by a Banner's own pointer input; a write
 * wakes every Banners window even when nothing changed, so every writer checks first
 */
pub struct Banners {
    stack: Stack,

    // from niri; none while unknown or without niri, which counts every monitor as focused
    focused_output: Option<String>,

    // what FITTED was when it last held the timers of the Banners the column left out
    fitted: HashMap<String, Vec<u32>>,
}

/*
 * per output, the Banners its column had room for when it last drew, the nearest the Island
 * first. A view may not write a Service, so it leaves this here and nudges; the thread that holds
 * the Stack reads it, and a Banner the stack shows but this leaves out holds its time until there
 * is room for it again
 */
static FITTED: LazyLock<Mutex<HashMap<String, Vec<u32>>>> = LazyLock::new(Mutex::default);

impl Service for Banners {
    fn new() -> Self {
        Self {
            stack: Stack::default(),
            focused_output: None,
            fitted: HashMap::new(),
        }
    }

    const LISTENS: bool = true;

    // sleeps until a Banner's time runs out or a nudge, so no Banner showing never wakes
    fn listen() {
        let receiver = NUDGE.receiver();

        loop {
            // away, every time waits for the user to come back
            let present = Idle::read().idled(PRESENCE).is_none();

            if Self::read().stack.present() != present {
                Self::write().stack.presence(present, Instant::now());
                nudge();
                continue;
            }

            /*
             * every change to the stack nudges, so a Banner gone whose notification stays out of the
             * history closes it here, past the Banners' lock
             */
            let left = if Self::read().stack.has_left() {
                Self::write().stack.take_left()
            } else {
                Vec::new()
            };

            for (id, version) in left {
                Notifications::expire(id, version);
            }

            // an output drew other Banners than it had: the ones it left out hold their time
            if Self::read().fitted != *FITTED.locked() {
                let mut banners = Self::write();

                if !banners.fit() {
                    banners.quiet();
                }
            }

            // no deadline waits forever, recv_timeout falls back to recv on overflow
            let wait = Self::read()
                .stack
                .deadline()
                .map_or(Duration::MAX, |deadline| {
                    deadline.saturating_duration_since(Instant::now())
                });

            if receiver.recv_timeout(wait) != Err(RecvTimeoutError::Timeout) {
                continue;
            }

            let now = Instant::now();

            if Self::read()
                .stack
                .deadline()
                .is_some_and(|deadline| deadline <= now)
            {
                Self::write().stack.expire(now);
                nudge();
            }
        }
    }
}

impl Banners {
    pub fn arrive(&mut self, banner: Banner, dnd: bool, now: Instant) {
        ARRIVED.locked().insert(banner.id, now);
        self.stack.arrive(banner, dnd, now);
        nudge();
    }

    // fullscreen silence: quiet Banners wait; false when it already was
    pub fn hold(&mut self, held: bool, now: Instant) -> bool {
        self.stack.set_held(held, now)
    }

    /*
     * what the column has room for, as it last drew it: the Banners the stack shows but that leaves
     * out hold their time until there is room for them again. False when none changed
     */
    fn fit(&mut self) -> bool {
        let drawn = self.drawn();

        self.fitted = FITTED.locked().clone();
        self.stack.place(&drawn, Instant::now())
    }

    /*
     * what the Banners show: only the focused output draws them, so only its column says; with no
     * niri every monitor does, and each one's counts. An output that has not drawn yet pushes
     * nothing out, as nothing knows its room
     */
    fn drawn(&self) -> Vec<u32> {
        let fitted = FITTED.locked();

        match &self.focused_output {
            Some(focused) => fitted
                .get(focused)
                .cloned()
                .unwrap_or_else(|| self.stack.shown().map(|banner| banner.id).collect()),
            None => fitted
                .values()
                .flat_map(|ids| ids.iter().copied())
                .collect(),
        }
    }

    fn current(&self, key: (u32, u64)) -> bool {
        self.stack.shown().any(|b| (b.id, b.version) == key)
    }

    pub fn contains(&self, id: u32) -> bool {
        self.stack.contains(id)
    }

    pub fn ids(&self) -> Vec<u32> {
        self.stack.ids()
    }

    pub fn close(&mut self, id: u32, now: Instant) {
        ARRIVED.locked().remove(&id);
        self.stack.close(id, now);
        nudge();
    }

    // Banners follow the focus to its output; the pointer is not on the new one yet
    pub fn focus(&mut self, output: Option<String>, now: Instant) {
        self.focused_output = output;
        self.stack.hover(false, now);
        nudge();
    }

    // newest first, and only on the focused output
    fn shown_on(&self, monitor: &str) -> Vec<Banner> {
        let focused = self
            .focused_output
            .as_deref()
            .is_none_or(|focused| focused == monitor);

        if focused {
            self.stack.shown().cloned().collect()
        } else {
            Vec::new()
        }
    }

    // how many wait behind the Banners shown
    pub fn queued(&self) -> usize {
        self.stack.queued()
    }

    #[cfg(test)]
    pub fn focused_output(&self) -> Option<&str> {
        self.focused_output.as_deref()
    }

    #[cfg(test)]
    pub fn is_held(&self) -> bool {
        self.stack.is_held()
    }
}

/*
 * whether any Banner shows on `monitor`, so the Island it hangs from stays out under autohide
 * rather than sliding them from under the pointer; reading subscribes to them
 */
pub fn showing(monitor: &str) -> bool {
    modules::on("banners") && !Banners::read().shown_on(monitor).is_empty()
}

pub fn active(monitor: &str) -> bool {
    showing(monitor)
}

// a watcher of the selected compositor: the Banners follow the focus to its output; the same again changes nothing
pub fn follow_focus() {
    let focused = crate::sources::compositor::focused_output();
    let mut banners = Banners::write();

    if banners.focused_output == focused {
        banners.quiet();
    } else {
        banners.focus(focused, Instant::now());
    }
}

// a watcher of niri, toplevels and config: quiet Banners wait while a fullscreen window covers
// the focused output, and show when it no longer does
pub fn follow_cover() {
    let held = crate::sources::notifications::fullscreen_quiet();
    let mut banners = Banners::write();

    if banners.hold(held, Instant::now()) {
        nudge();
    } else {
        banners.quiet();
    }
}

// forgets the outputs that left, with their Banners' places
pub fn forget_gone() {
    let monitors = Monitors::read();

    MOTIONS.locked().retain(|monitor, _| monitors.has(monitor));

    // the Banners those outputs left out have room again
    let left = {
        let mut fitted = FITTED.locked();
        let known = fitted.len();

        fitted.retain(|monitor, _| monitors.has(monitor));
        known - fitted.len()
    };

    let mut banners = Banners::write();

    if left == 0 || !banners.fit() {
        banners.quiet();
        return;
    }

    drop(banners);
    nudge();
}

fn nudge() {
    NUDGE.nudge();
}

// a watcher of `Idle`: the user went away or came back, so the Banners' thread pauses or restarts
// the timers. A nudge now, never a poll
pub fn presence_changed() {
    nudge();
}

/*
 * what an output's column had room for, as it drew it, `nearest` the Island first. A view may not
 * write a Service, so it leaves them here and nudges the Banners' thread, which holds or releases
 * the times of the ones left out
 */
fn fit(monitor: &str, nearest: Vec<u32>) {
    let mut fitted = FITTED.locked();

    if fitted.get(monitor) == Some(&nearest) {
        return;
    }

    fitted.insert(monitor.to_owned(), nearest);
    drop(fitted);

    nudge();
}

impl Banner {
    pub fn of(notification: &Notification) -> Banner {
        Banner {
            id: notification.id(),
            version: notification.version(),
            toast: notifications::toast(notification),
            urgency: notification.urgency(),
            default: notification.has_default_action(),
            actions: notification
                .actions()
                .iter()
                .take(MOST_ACTIONS)
                .map(|action| (action.key().to_owned(), action.label().to_owned()))
                .collect(),
            reply: notification.reply().map(str::to_owned),
            history: notification.effects().history,
            bypass_dnd: notification.effects().bypass_dnd,
            timeout: notification.effects().timeout,
        }
    }
}

// DND came on: only Critical Banners stay, and those whose rule bypasses DND
pub fn silence(now: Instant) {
    if modules::on("banners") && Banners::read().stack.silences() {
        Banners::write().stack.silence(now);
        nudge();
    }
}

/*
 * one window per monitor, over the Island's and laid out as it, and taller by room for the
 * Banners hanging from it, or on a side edge wider by room for them beside it; shown on the focused one while any Banner shows or goes back in, so it
 * draws nothing else
 */
pub fn window(monitor: &Monitor) -> LayerWindow {
    let _output = crate::theme::Output::enter(&monitor.name);
    crate::umbriel_config::rules::with_surface("kanade-banners", || build_window(monitor))
}

fn build_window(monitor: &Monitor) -> LayerWindow {
    // reading subscribes this window to the Banners
    let (shown, queued, hovered, mut keep) = {
        let banners = Banners::read();
        let shown = banners.shown_on(&monitor.name);
        // the ones waiting behind them, which the column counts under the cards
        let queued = if shown.is_empty() {
            0
        } else {
            banners.queued()
        };
        (shown, queued, banners.stack.hovered(), banners.ids())
    };

    let now = Instant::now();
    let config = config::get();
    let anchor = config.island_placement().anchor;
    let hang = anchor.hang();

    let canvas = view::canvas(monitor);
    let stand = Stand {
        canvas,
        hang,
        edge_offset: 0.0,
    };
    let tallest = *TALLEST.get_or_init(tallest);
    let reach = ShadowStyle::AMBIENT.reach() as f32;

    // the quiet line under the cards, out of the layout when nothing waits
    let more = if queued == 0 { 0.0 } else { *MORE_HEIGHT };
    let extra = if more > 0.0 { more + GAP } else { 0.0 };

    let drawing = !shown.is_empty() || MOTIONS.locked().contains_key(&monitor.name);

    // merged with the Dock, the Island's body stands further from its edge, past the Dock's plate;
    // reading subscribes this window to the apps, so only while it draws
    let apart = if drawing { merge::apart() } else { 0.0 };
    let full = canvas.height + apart + MOST as f32 * (tallest + GAP) + reach + extra;

    // beside an Island on a side edge, past its largest body
    let width = if hang.sideways() {
        let wide = canvas.width + GAP + WIDTH + reach;

        if monitor.width > 0 {
            wide.min(monitor.width as f32).max(canvas.width)
        } else {
            wide
        }
    } else {
        canvas.width
    }
    .round();

    /*
     * never past the output, nor so short a window cannot be made, when its size is unknown; whole
     * pixels, as the runtime rounds the window's, so the Island's body lies where `shift` says.
     * Beside an Island on a side edge, as tall as the output, the two centered on it
     */
    let height = if monitor.height > 0 && hang.sideways() {
        monitor.height as f32
    } else if monitor.height > 0 {
        full.min(monitor.height as f32).max(canvas.height)
    } else {
        full
    }
    .round();

    // the Island's window is at the edge, or in the middle of a side, so its body lies this far into this one
    let shift = Shift {
        x: if hang.edge == Edge::Right {
            width - canvas.width
        } else {
            0.0
        },
        y: match hang.edge {
            Edge::Top => apart,
            Edge::Bottom => height - canvas.height - apart,
            Edge::Left | Edge::Right => ((height - canvas.height) / 2.0).round(),
        },
    };

    // reading subscribes this window to the apps, so only while it draws
    let dock = if drawing {
        dock::strip(monitor)
            .map(|(edge, strip)| (edge, within(strip, monitor, anchor, (width, height))))
    } else {
        None
    };
    let mut lane = Lane::of(hang, (width, height), rest_body(hang, canvas, shift), dock);

    // the count sits past the cards, so they fit short of it
    if extra > 0.0 {
        match hang.edge {
            Edge::Bottom => lane.end += extra,
            _ => lane.end -= extra,
        }
    }

    /*
     * those that would hang past the column's end wait in the stack: past the Island's body as far
     * as it reaches now or where it heads, so they go before a Surface opening pushes them off the
     * output and come back once it closes. Reading subscribes this window to the Island
     */
    let from = if shown.is_empty() {
        lane.from(rest_body(hang, canvas, shift), hang).1
    } else {
        let island = IslandService::read();
        let from = |shape: Shape| {
            let body = stand.body(stand.pose(shape, 1.0));

            lane.from(shift.of(body), hang).1
        };
        let now_from = from(island.shape(&monitor.name, now));
        let heading_from = island.heading(&monitor.name, now).map_or(now_from, from);

        if hang.edge == Edge::Bottom {
            now_from.min(heading_from)
        } else {
            now_from.max(heading_from)
        }
    };
    let room = if hang.edge == Edge::Bottom {
        from - lane.end
    } else {
        lane.end - from
    };
    let (shown, layouts) = {
        let motions = MOTIONS.locked();
        let motion = motions.get(&monitor.name);
        fitting(shown, room.max(0.0), |banner| {
            motion.is_some_and(|motion| motion.expanded(banner))
        })
    };

    // the ones the column had no room for hold their time until there is room again
    fit(
        &monitor.name,
        shown.iter().map(|banner| banner.id).collect(),
    );

    let (placed, moving) = {
        let mut motions = MOTIONS.locked();
        let motion = motions.entry(monitor.name.clone()).or_default();

        motion.follow(
            &shown,
            |banner| layouts[&banner.id].height,
            GAP,
            &config,
            now,
        );

        let mut placed = motion.placed(now);

        let moving = motion.moving(now);

        if motion.is_empty() {
            motions.remove(&monitor.name);
        }
        keep.extend(motions.values().flat_map(Motion::ids));

        /*
         * oldest first, so a new one comes out over the others, and one gone is let go from among
         * them rather than from the start, as fewer of the others' targets move
         */
        placed.reverse();
        placed.sort_by_key(|placed| !placed.leaving);

        (placed, moving)
    };

    // each Banner's reply field slot, kept across focus moves until it leaves Banners and fades out
    let (panes, freed) = {
        let mut panes = PANES.locked();
        let ids: Vec<u32> = placed.iter().map(|placed| placed.banner.id).collect();
        let freed = panes.follow(&ids, &keep);

        (panes.by.clone(), freed)
    };

    for pane in freed {
        // what was typed there is not for the Banner that takes the pane next
        let field = reply_field(pane);
        TextInput::blur_if_focused(field);
        TextInput::set_text(field, "");
    }

    // A reply field becomes keyboard interactive only after its own click focuses it. Reply
    // capability alone must not let an arriving layer window take application focus.
    let keyboard = banner_keyboard(&placed, &panes, TextInput::is_focused);

    let mut cards: Vec<Box<dyn Widget>> = Vec::new();
    let mut areas = Vec::new();

    // the outlines of the cards the compositor blurs behind, each while it shows whole: the blur
    // cannot fade, so it goes at a fade's ends, under a card opaque enough to hide the switch
    let mut outlines = Vec::new();

    if !placed.is_empty() {
        // reading subscribes this window to the Island, which the Banners hang from, and its slide
        let island = IslandService::read();
        drop(autohide::Wakes::read());

        // under a fullscreen window the cards are not seen, so capture nothing
        let covered = view::covered(monitor, || island.overview());

        // the body moving, they follow it
        if moving || !island.settled(&monitor.name, now) || autohide::moving(&monitor.name, now) {
            request_frame();
        }

        // how a Banner draws `at` a time, as far as it is heading now
        let look = |placed: &motion::Placed, at: Instant| {
            let pose = stand.pose(
                island.shape(&monitor.name, at),
                autohide::at(&monitor.name, at),
            );
            let body = shift.of(stand.body(pose));
            let (x, base) = lane.from(body, hang);
            let card_height = placed.height;
            let card = Rect {
                x,
                y: if hang.edge == Edge::Bottom {
                    base - placed.slot - card_height
                } else {
                    base + placed.slot
                },
                width: WIDTH,
                height: card_height,
            };

            let depth = stack::stack_depth_interpolated(placed.depth);
            let look = entering(
                config.entrance,
                body,
                pose.shape.radius,
                card,
                hang,
                (width, height),
                placed.out,
            );
            let mut look = apply_depth(look, depth, hang);
            look.at.x += placed.slide;
            let opacity = (1.0 - (placed.slide / WIDTH).powi(2)).clamp(0.0, 1.0);
            look.seen *= opacity;
            look.shadow *= opacity;
            look.whole &= opacity > 0.5;
            look
        };

        let arrived: HashMap<u32, Instant> = {
            let mut map = ARRIVED.locked();
            map.retain(|id, _| keep.contains(id));
            map.clone()
        };

        let shadows = pane::banner_shadows();
        for placed in &placed {
            let layout = layouts
                .get(&placed.banner.id)
                .copied()
                .unwrap_or_else(|| measured(&placed.banner, placed.expanded));
            let now_look = look(placed, now);
            let at = now_look.at;
            let body = pane_body(at, now_look.radius);

            if now_look.whole && !covered {
                outlines.push(body);
            }

            let roles = theme::island();
            let age = relative_age(arrived.get(&placed.banner.id).copied(), now);

            let mut shadow = Vec::new();
            if !shadows {
                shadow::none(&mut shadow);
            } else {
                shadow::draw(&mut shadow, at, now_look.radius);
            }

            cards.push(Box::new(
                Layers::new(children![
                    Rectangle::new()
                        .width(width)
                        .height(height)
                        .align_child(Start, Start)
                        .opacity(now_look.shadow)
                        .child(Layers::new(shadow)),
                    drawn(
                        placed,
                        &now_look,
                        CardView {
                            monitor: &monitor.name,
                            layout,
                            field: reply_field(panes[&placed.banner.id]),
                            age: &age,
                            hovered,
                            roles: &roles
                        },
                    ),
                ])
                .width(width)
                .height(height),
            ));

            // nearly in place, it takes the pointer; going, it takes none
            if takes_input(placed) {
                areas.push(outward(at));
            }
        }

        // how many wait behind the cards, one quiet line past the last of them
        if more > 0.0 {
            let roles = theme::island();
            let pose = stand.pose(
                island.shape(&monitor.name, now),
                autohide::at(&monitor.name, now),
            );
            let body = shift.of(stand.body(pose));
            let (x, base) = lane.from(body, hang);

            let extent = placed
                .iter()
                .map(|placed| placed.slot + placed.height)
                .fold(0.0, f32::max);
            let at = if hang.edge == Edge::Bottom {
                (base - extent - GAP - more).max(0.0)
            } else {
                (base + extent + GAP).min(height - more).max(0.0)
            };

            cards.push(Box::new(
                Rectangle::new()
                    .width(width)
                    .height(height)
                    .align_child(Start, Start)
                    .child(
                        Rectangle::new()
                            .width(WIDTH)
                            .height(more)
                            .align_child(Start, Start)
                            .translate(x + INSET, at)
                            .child(more_count(queued, &roles)),
                    ),
            ));
        }
    }

    LayerWindow::new()
        .width(width)
        .height(height)
        .anchor_vertical(anchor.vertical())
        .anchor_horizontal(anchor.horizontal())
        .layer(Layer::Top)
        .space(Zone::Ignore)
        .namespace("kanade-banners")
        .keyboard(keyboard)
        .visible(!placed.is_empty())
        .blur(pane::blurred(outlines, (0.0, 0.0)))
        .input_region(areas)
        .child(
            // the input region is the Banners, so this is on while the pointer is on any of them
            Rectangle::new()
                .width(width)
                .height(height)
                .align_child(Start, Start)
                .on_hover(hover)
                .child(Layers::new(cards).width(width).height(height)),
        )
}

fn reply_keyboard(focused: bool) -> Keyboard {
    if focused {
        Keyboard::OnDemand
    } else {
        Keyboard::None
    }
}

fn banner_keyboard(
    placed: &[motion::Placed],
    panes: &HashMap<u32, usize>,
    is_focused: impl Fn(&'static str) -> bool,
) -> Keyboard {
    reply_keyboard(placed.iter().any(|placed| {
        let Some(pane) = panes.get(&placed.banner.id) else {
            return false;
        };
        !placed.leaving && placed.banner.reply.is_some() && is_focused(reply_field(*pane))
    }))
}

fn reply_field(pane: usize) -> &'static str {
    static NAMES: LazyLock<Mutex<HashMap<usize, &'static str>>> = LazyLock::new(Mutex::default);

    // the runtime keeps a field's text under its name, keyed by Banner slot across outputs;
    // a name lives as long as the shell, and there are few panes
    NAMES
        .locked()
        .entry(pane)
        .or_insert_with(|| Box::leak(format!("banner-reply-{pane}").into_boxed_str()))
}

/*
 * which reply field slot each Banner uses: stable across monitor focus moves while it remains in
 * Banners or fading out, with the lowest free slot assigned to a new Banner
 */
#[derive(Debug, Default)]
struct Panes {
    by: HashMap<u32, usize>,
}

impl Panes {
    // follows the Banners `assign` placed on this output while retaining `keep` (shown, queued,
    // or still fading out across outputs); says the panes let go, even one another Banner took
    fn follow(&mut self, assign: &[u32], keep: &[u32]) -> Vec<usize> {
        let mut freed: Vec<usize> = self
            .by
            .iter()
            .filter(|(id, _)| !keep.contains(id) && !assign.contains(id))
            .map(|(_, pane)| *pane)
            .collect();

        self.by
            .retain(|id, _| keep.contains(id) || assign.contains(id));

        for id in assign {
            if !self.by.contains_key(id) {
                let free = (0..)
                    .find(|pane| !self.by.values().any(|taken| taken == pane))
                    .unwrap_or_default();

                self.by.insert(*id, free);
            }
        }

        freed.sort_unstable();
        freed
    }
}

/*
 * how tall a Banner lays out, kept while it shows as it was, so a frame lays out none of the text
 * again
 */
#[derive(Clone, Copy)]
struct Layout {
    height: f32,
    body: f32,
    expandable: bool,
    lines: usize,
}

fn measured(banner: &Banner, expanded: bool) -> Layout {
    thread_local! {
        static MEASURED: RefCell<HashMap<(u32, bool), (Banner, Layout)>> = RefCell::new(HashMap::new());
    }

    MEASURED.with_borrow_mut(|measured| {
        if let Some((known, height)) = measured.get(&(banner.id, expanded))
            && known == banner
        {
            return *height;
        }

        // the most a stack shows, and those going, so this stays small
        if measured.len() > 4 * MOST {
            measured.clear();
        }

        let height = layout(banner, expanded);
        measured.insert((banner.id, expanded), (banner.clone(), height));

        height
    })
}

fn pane_body(at: Rect, radius: f32) -> pane::Body {
    pane::Body {
        x: at.x,
        y: at.y,
        width: at.width,
        height: at.height,
        radius,
        join: None,
    }
}

// what takes the pointer for a card mid-way: whole pixels out to its edge, as it draws
fn outward(at: Rect) -> InputArea {
    let (left, top) = (at.x.floor(), at.y.floor());

    InputArea {
        x: left as i32,
        y: top as i32,
        width: ((at.x + at.width).ceil() - left) as i32,
        height: ((at.y + at.height).ceil() - top) as i32,
    }
}

// how far into this window the Island's canvas lies
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shift {
    x: f32,
    y: f32,
}

impl Shift {
    // a rect in the Island's canvas, in this window
    fn of(self, rect: Rect) -> Rect {
        Rect {
            x: rect.x + self.x,
            y: rect.y + self.y,
            ..rect
        }
    }
}

// the Island's body at rest, in this window
fn rest_body(hang: Hang, canvas: Canvas, shift: Shift) -> Rect {
    shift.of(geometry::body(
        geometry::upright(geometry::REST, hang),
        hang,
        canvas,
    ))
}

// Reserve the compact cards and their controls first. Expanding one must never
// push a visible card out of the column, including the card being expanded.
fn fitting(
    mut shown: Vec<Banner>,
    mut room: f32,
    expanded: impl Fn(&Banner) -> bool,
) -> (Vec<Banner>, HashMap<u32, Layout>) {
    let mut layouts = HashMap::new();
    for (index, banner) in shown.iter().enumerate() {
        let mut compact = measured(banner, false);
        if compact.expandable {
            compact.height -= TARGET + 1.0;
            compact.expandable = false;
        }
        let needed = compact.height + if index == 0 { 0.0 } else { GAP };
        if index > 0 && needed > room {
            break;
        }
        room -= needed;
        layouts.insert(banner.id, compact);
    }
    shown.truncate(layouts.len());

    for banner in &shown {
        let compact = measured(banner, false);
        if !compact.expandable {
            continue;
        }
        let full = measured(banner, true);
        let available = room - TARGET - 1.0;
        let Some((lines, body)) = ((BODY_LINES + 1)..=EXPANDED_LINES).rev().find_map(|lines| {
            let height = full.body.min(BODY_HEIGHTS[lines - 1]);
            (height - compact.body <= available).then_some((lines, height))
        }) else {
            continue;
        };
        let mut layout = compact;
        if expanded(banner) {
            layout.height += body - compact.body;
            layout.body = body;
            layout.lines = lines;
        }
        room -= layout.height - layouts[&banner.id].height;
        layouts.insert(banner.id, layout);
    }
    (shown, layouts)
}

/*
 * banner lane bounds are `x`, `clear` and `end`; top and bottom Islands hang banners inward.
 * Side lanes start level with the Island, and avoid the Dock strip across the Island's full travel
 */
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lane {
    x: f32,
    clear: f32,
    end: f32,
}

impl Lane {
    fn of(hang: Hang, size: (f32, f32), rest: Rect, dock: Option<(Edge, Rect)>) -> Self {
        if hang.sideways() {
            return Self::beside(hang, size, rest, dock);
        }

        let (width, height) = size;
        let up = hang.edge == Edge::Bottom;
        let mut lane = Lane {
            x: column_x(hang, width),
            clear: if up { height - GAP } else { GAP },
            end: if up { 0.0 } else { height },
        };

        let Some((edge, strip)) = dock else {
            return lane;
        };

        let across = lane.x < strip.right() && strip.x < lane.x + WIDTH;
        let (top, bottom) = if up {
            (lane.end, rest.y)
        } else {
            (rest.y + rest.height, lane.end)
        };
        let along = top < strip.y + strip.height && strip.y < bottom;

        match (edge, up) {
            (Edge::Top, false) if across => {
                lane.clear = lane.clear.max(strip.y + strip.height + GAP)
            }
            (Edge::Top, true) if across => lane.end = lane.end.max(strip.y + strip.height + GAP),
            (Edge::Bottom, false) if across => lane.end = lane.end.min(strip.y - GAP),
            (Edge::Bottom, true) if across => lane.clear = lane.clear.min(strip.y - GAP),
            (Edge::Left, _) if across && along => lane.x = strip.right() + GAP,
            (Edge::Right, _) if across && along => lane.x = strip.x - GAP - WIDTH,
            _ => {}
        }

        lane.x = lane.x.clamp(0.0, (width - WIDTH).max(0.0));
        lane
    }

    // beside an Island on a side edge, the column at rest past its body
    fn beside(
        hang: Hang,
        (width, height): (f32, f32),
        rest: Rect,
        dock: Option<(Edge, Rect)>,
    ) -> Self {
        let left = hang.edge == Edge::Left;
        let mut lane = Lane {
            x: if left { 0.0 } else { width - WIDTH },
            clear: GAP,
            end: height,
        };

        let Some((edge, strip)) = dock else {
            return lane;
        };

        let (top, bottom) = (rest.y, lane.end);
        let along = top < strip.y + strip.height && strip.y < bottom;

        match edge {
            Edge::Left if left && along => lane.x = strip.right() + GAP,
            Edge::Right if !left && along => lane.x = strip.x - GAP - WIDTH,
            _ => {}
        }

        let (x, _) = lane.from(rest, hang);
        let across = x < strip.right() && strip.x < x + WIDTH;

        match edge {
            Edge::Top if across => lane.clear = lane.clear.max(strip.y + strip.height + GAP),
            Edge::Bottom if across => lane.end = lane.end.min(strip.y - GAP),
            _ => {}
        }

        lane
    }

    /*
     * where the first Banner hangs from, its `x` and the `y` the column starts at: past the
     * Island's `body` as it is now, so they follow it as it grows
     */
    fn from(self, body: Rect, hang: Hang) -> (f32, f32) {
        match hang.edge {
            Edge::Top => (self.x, (body.y + body.height + GAP).max(self.clear)),
            Edge::Bottom => (self.x, (body.y - GAP).min(self.clear)),
            Edge::Left => ((body.right() + GAP).max(self.x), body.y.max(self.clear)),
            Edge::Right => ((body.x - GAP - WIDTH).min(self.x), body.y.max(self.clear)),
        }
    }
}

// lined up with the Island's side, or centered on it, under a top Island and over a bottom one
fn column_x(hang: Hang, width: f32) -> f32 {
    match hang.across() {
        Side::Start => geometry::TOP,
        Side::Middle => (width - WIDTH) / 2.0,
        Side::End => width - geometry::TOP - WIDTH,
    }
}

// a rect on the output as it lies in this window, `size` and laid out as the Island's on `anchor`
fn within(rect: Rect, monitor: &Monitor, anchor: Anchor, (width, height): (f32, f32)) -> Rect {
    let x = match anchor.horizontal() {
        Horizontal::Left => 0.0,
        Horizontal::Middle => ((monitor.width as f32 - width) / 2.0).round(),
        Horizontal::Right => monitor.width as f32 - width,
    };
    let y = match anchor.vertical() {
        Vertical::Top => 0.0,
        Vertical::Middle => ((monitor.height as f32 - height) / 2.0).round(),
        Vertical::Bottom => monitor.height as f32 - height,
    };

    Rect {
        x: rect.x - x,
        y: rect.y - y,
        ..rect
    }
}

// how a Banner draws `out` of the way in
#[derive(Clone, Copy)]
struct Look {
    at: Rect,
    radius: f32,

    // how much what it says shows, the whole of it, and its shadow
    says: f32,
    seen: f32,
    shadow: f32,

    // whether it has faded all the way in, before depth dims it: the compositor's blur cannot
    // fade, so it is asked for only under a card shown whole, where switching it is not seen
    whole: bool,
}

/*
 * a Banner `out` of the way to its `card`, as `banners.entrance` says: out of the Island's `body`,
 * in from the edge, or fading in place; past its card as the spring swings
 */
fn entering(
    entrance: Entrance,
    body: Rect,
    body_radius: f32,
    card: Rect,
    hang: Hang,
    size: (f32, f32),
    out: f32,
) -> Look {
    let shown = out.clamp(0.0, 1.0);
    let card_radius = theme::panel_radius(radius::CARD);

    match entrance {
        /*
         * the body's twin, showing as it parts from the body so it never covers
         * what the body shows, and what it says, laid out at its full size, once it is nearly out
         */
        Entrance::Morph => Look {
            at: morph(from_body(body, card, hang), card, out),
            radius: mix(body_radius, card_radius, shown),
            says: ((out - TAKES) / (1.0 - TAKES)).clamp(0.0, 1.0),
            seen: (out / PARTS).clamp(0.0, 1.0),
            shadow: shown,
            whole: out >= PARTS,
        },

        // from just past the edge, behind which it hides, the window `size` wide and tall
        Entrance::Drop => {
            let (width, height) = size;
            let at = match hang.edge {
                Edge::Top => Rect {
                    y: card.y - (card.y + card.height) * (1.0 - out),
                    ..card
                },
                Edge::Bottom => Rect {
                    y: card.y + (height - card.y) * (1.0 - out),
                    ..card
                },
                Edge::Left => Rect {
                    x: card.x - card.right() * (1.0 - out),
                    ..card
                },
                Edge::Right => Rect {
                    x: card.x + (width - card.x) * (1.0 - out),
                    ..card
                },
            };

            Look {
                at,
                radius: card_radius,
                says: 1.0,
                seen: 1.0,

                // none past the edge, where it would show as a sliver
                shadow: shown,
                whole: true,
            }
        }

        // a little small, growing to its card as it shows
        Entrance::Fade => {
            let scale = mix(FADE_SCALE, 1.0, out);
            let width = card.width * scale;
            let tall = card.height * scale;

            Look {
                at: Rect {
                    x: card.x + (card.width - width) / 2.0,
                    y: card.y + (card.height - tall) / 2.0,
                    width,
                    height: tall,
                },
                radius: card_radius,
                says: 1.0,
                seen: shown,
                shadow: shown,
                whole: shown >= 1.0,
            }
        }
    }
}

/*
 * where a Banner's card starts morphing out of the Island's `body`: all of it, and beside an upright
 * body on a side edge, which is taller than a card, its middle, as tall as the card
 */
fn from_body(body: Rect, card: Rect, hang: Hang) -> Rect {
    if !hang.sideways() {
        return body;
    }

    let height = body.height.min(card.height);

    Rect {
        y: body.y + (body.height - height) / 2.0,
        height,
        ..body
    }
}

// a Banner's card as it morphs between the body's twin and its card
fn morph(body: Rect, card: Rect, out: f32) -> Rect {
    Rect {
        x: mix(body.x, card.x, out),
        y: mix(body.y, card.y, out),
        width: mix(body.width, card.width, out).max(0.0),
        height: mix(body.height, card.height, out).max(0.0),
    }
}

fn mix(from: f32, to: f32, amount: f32) -> f32 {
    from + (to - from) * amount
}

// applies macOS stacked-card depth: progressive scale-down, peek toward the Island, and opacity dimming
fn apply_depth(look: Look, depth: stack::StackDepth, hang: Hang) -> Look {
    let width = (look.at.width * depth.scale).max(0.0);
    // Content keeps its natural height so the reply and action targets stay inside the pane.
    let height = look.at.height;
    let dx = (look.at.width - width) / 2.0;

    let (x, y) = match hang.edge {
        Edge::Top => (look.at.x + dx, look.at.y - depth.peek_offset),
        Edge::Bottom => (look.at.x + dx, look.at.y + depth.peek_offset),
        Edge::Left => (look.at.x - depth.peek_offset, look.at.y),
        Edge::Right => (look.at.x + 2.0 * dx + depth.peek_offset, look.at.y),
    };

    Look {
        at: Rect {
            x,
            y,
            width,
            height,
        },
        radius: look.radius,
        says: look.says,
        seen: (look.seen * depth.opacity).clamp(0.0, 1.0),
        shadow: (look.shadow * depth.opacity).clamp(0.0, 1.0),
        whole: look.whole,
    }
}

// macOS-style relative timestamp for banner headers ("now", "2m", "1h", "1d")
fn relative_age(arrived: Option<Instant>, now: Instant) -> String {
    let Some(arrived) = arrived else {
        return String::from("now");
    };
    let secs = now.saturating_duration_since(arrived).as_secs();

    if secs < 45 {
        String::from("now")
    } else if secs < 3600 {
        format!("{}m", (secs / 60).max(1))
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

/*
 * the card as `look` says, clipped to where it is
 */
struct CardView<'a> {
    monitor: &'a str,
    layout: Layout,
    field: &'static str,
    age: &'a str,
    hovered: bool,
    roles: &'a ThemeRoles,
}

fn takes_input(placed: &motion::Placed) -> bool {
    !placed.leaving && placed.out >= TAKES && placed.slide.abs() <= DRAG_LIMIT
}

fn drawn(placed: &motion::Placed, look: &Look, view: CardView<'_>) -> Rectangle {
    let at = look.at;

    let layers: Vec<Box<dyn Widget>> = vec![
        Box::new(pane::layer(pane::Pane {
            width: at.width,
            height: at.height,
            radius: look.radius,
            united: None,
        })),
        // The pane shader cuts its own outline. Only the content needs a clip.
        Box::new(
            Rectangle::new()
                .width(at.width)
                .height(at.height)
                .radius(look.radius)
                .continuous()
                .clip()
                .align_child(Start, Start)
                .child(
                    card(placed, view)
                        .opacity(look.says)
                        .inert(!takes_input(placed)),
                ),
        ),
    ];

    Rectangle::new()
        .width(at.width)
        .height(at.height)
        .align_child(Start, Start)
        .translate(at.x, at.y)
        .opacity(look.seen)
        .child(Layers::new(layers))
}

fn hover(inside: bool) {
    let now = Instant::now();

    // its own statement, so the read is released before the write
    let changes = Banners::read().stack.hovered() != inside;

    if changes && Banners::write().stack.hover(inside, now) {
        nudge();
    }
}

fn close(key: (u32, u64)) {
    let mut banners = Banners::write();
    if banners.current(key) {
        banners.close(key.0, Instant::now());
    }
}

// Updating motion from a pointer event wakes subscribed banner windows.
fn interact<T>(monitor: &str, update: impl FnOnce(&mut Motion) -> T) -> Option<T> {
    let _wake = Banners::write();
    on_output(&mut MOTIONS.locked(), monitor, update)
}

fn on_output<T>(
    motions: &mut HashMap<String, Motion>,
    monitor: &str,
    update: impl FnOnce(&mut Motion) -> T,
) -> Option<T> {
    motions.get_mut(monitor).map(update)
}

fn finish_drag(monitor: &str, key: (u32, u64), released: bool) -> bool {
    if !Banners::read().current(key) {
        return true;
    }
    let config = config::get();
    let outcome = interact(monitor, |motion| {
        motion.finish(key, released, &config, Instant::now())
    });
    match outcome {
        Some(Some(true)) => {
            close(key);
            true
        }
        Some(None) => false,
        _ => true,
    }
}

// the Banners waiting behind the ones shown, as a frosted pill; it takes no pointer
fn more_count(queued: usize, roles: &ThemeRoles) -> Rectangle {
    let label = format!("{queued} more");
    let width = (label.chars().count() as f32 * theme::text::LABEL_SMALL * 0.62
        + PILL_PADDING * 2.0)
        .ceil();
    Rectangle::new()
        .width(width)
        .height(*MORE_HEIGHT)
        .radius(*MORE_HEIGHT / 2.0)
        .fill(pane::body_fill())
        .border(1.0, theme::pane_rim())
        .padding(Padding {
            top: 0.0,
            right: PILL_PADDING,
            bottom: 0.0,
            left: PILL_PADDING,
        })
        .align_child(Center, Center)
        .child(
            Text::new(label)
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface_variant)
                .weight(theme::text::MEDIUM),
        )
}

// what a Banner says: the sender's picture, who sent it + timestamp, the summary, the body and a
// hover dismiss pill, then the actions
fn card(placed: &motion::Placed, view: CardView<'_>) -> Rectangle {
    let CardView {
        monitor,
        layout,
        field,
        age,
        hovered,
        roles,
    } = view;
    let card_width = (WIDTH * stack::stack_depth_interpolated(placed.depth).scale).round();
    let banner = &placed.banner;
    let key = (banner.id, banner.version);
    let words = words_in(card_width);

    let sender = Text::new(&banner.toast.app)
        .size(theme::text::LABEL_SMALL)
        .color(roles.on_surface_variant)
        .weight(theme::text::MEDIUM)
        .elide();

    // said in words before the sender, so it never rests on color alone or elides away
    let from: Box<dyn Widget> = if banner.critical() {
        Box::new(
            Row::new(children![
                Text::new("Critical")
                    .size(theme::text::LABEL_SMALL)
                    .color(theme::signals().critical)
                    .weight(theme::text::SEMIBOLD),
                sender,
            ])
            .gap(6.0),
        )
    } else {
        Box::new(sender)
    };

    let header = Row::new(vec![
        from,
        Box::new(
            Text::new(age)
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface_variant)
                .weight(theme::text::MEDIUM),
        ),
    ])
    .width(words)
    .gap(6.0)
    .justify(SpaceBetween)
    .align(Center);

    let mut lines: Vec<Box<dyn Widget>> = vec![Box::new(header), Box::new(summary(banner, roles))];

    if !banner.toast.body.is_empty() {
        lines.push(Box::new(
            Rectangle::new()
                .width(body_width())
                .height(layout.body)
                .align_child(Start, Start)
                .child(body(banner, roles, layout.lines)),
        ));
    }
    if layout.expandable {
        let output = monitor.to_owned();
        let (label, name) = if placed.expanded {
            ("Show less", "collapse")
        } else {
            ("Show more", "expand")
        };
        lines.push(Box::new(
            Rectangle::new()
                .width(words)
                .height(TARGET)
                .align_child(Start, Center)
                .cursor(Cursor::Pointer)
                .semantics(|| Semantics::new(Role::Button, name))
                .on_click(on_left(move || {
                    interact(&output, |motion| motion.toggle(key));
                }))
                .child(
                    Text::new(label)
                        .size(theme::text::LABEL_SMALL)
                        .weight(theme::text::SEMIBOLD)
                        .color(roles.primary),
                ),
        ));
    }

    let top = Row::new(children![
        view::toast_tile(&banner.toast, TILE, radius::TILE, roles),
        Column::new(lines).width(words).gap(1.0),
        dismiss(key, hovered, roles),
    ])
    .gap(TILE_GAP)
    .align(Start);

    let mut parts = children![top];

    if !banner.actions.is_empty() {
        parts.push(Box::new(actions(banner, words + TARGET, roles)));
    }

    if let Some(placeholder) = &banner.reply {
        parts.push(Box::new(reply(
            key,
            placeholder,
            field,
            words + TARGET,
            roles,
        )));
    }

    let start_output = monitor.to_owned();
    let drag_output = monitor.to_owned();
    let release_output = monitor.to_owned();
    let default = banner.default;

    Rectangle::new()
        .width(card_width)
        .height(placed.height)
        .padding(INSET)
        .align_child(Start, Start)
        .identity(key)
        .on_click_drag(
            move || {
                interact(&start_output, |motion| {
                    motion.begin_drag(key, Instant::now())
                });
            },
            move |dx, dy| {
                interact(&drag_output, |motion| motion.drag(key, dx, dy));
            },
            move |released| finish_drag(&release_output, key, released),
        )
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Item, "banner").content(banner.toast.summary.as_str()))
        .on_click(on_left(move || {
            // the daemon runs the default action; without one the click focuses any open window
            // of the sending app and puts the Banner away while keeping the notification in history
            if default {
                Notifications::click_version(key.0, key.1);
            } else {
                Notifications::focus_app_version(key.0, key.1);
            }

            close(key);
        }))
        .child(Column::new(parts).gap(GAP))
}

fn summary(banner: &Banner, roles: &ThemeRoles) -> Text {
    Text::new(&banner.toast.summary)
        .size(theme::text::BODY)
        .color(roles.on_surface)
        .weight(theme::text::SEMIBOLD)
        .elide()
}

static BODY_HEIGHTS: LazyLock<[f32; EXPANDED_LINES]> =
    LazyLock::new(|| std::array::from_fn(|i| tall(&body_text("").max_lines(i + 1))));

fn body_text(text: &str) -> Text {
    Text::new(text)
        .size(theme::text::LABEL)
        .weight(theme::text::MEDIUM)
        .elide()
        .wrap()
}

fn body(banner: &Banner, roles: &ThemeRoles, lines: usize) -> Text {
    body_text(&banner.toast.body)
        .color(roles.on_surface_variant)
        .max_lines(lines)
}

// what the text column takes, between the picture and the close, in a card `card_width` wide
fn words_in(card_width: f32) -> f32 {
    (card_width - 2.0 * INSET - TILE - TARGET - 2.0 * TILE_GAP).max(80.0)
}

// Keep wrapping stable as the card narrows toward the back of the stack.
fn body_width() -> f32 {
    words_in((WIDTH * stack::stack_depth(MOST - 1).scale).round())
}

fn layout(banner: &Banner, expanded: bool) -> Layout {
    let roles = theme::island();

    // the sender line is as tall whether it says Critical or not
    let sender = Text::new(&banner.toast.app)
        .size(theme::text::LABEL_SMALL)
        .weight(theme::text::MEDIUM);

    let mut text = tall(&sender) + 1.0 + tall(&summary(banner, &roles));

    let full = if banner.toast.body.is_empty() {
        0.0
    } else {
        body(banner, &roles, EXPANDED_LINES).height_in(body_width())
    };
    let compact = BODY_HEIGHTS[BODY_LINES - 1];
    let expandable = full > compact;
    let body = if expanded { full } else { full.min(compact) };
    if body > 0.0 {
        text += 1.0 + body;
    }
    if expandable {
        text += 1.0 + TARGET;
    }

    let actions = if banner.actions.is_empty() {
        0.0
    } else {
        GAP + TARGET
    };

    let reply = if banner.reply.is_some() {
        GAP + TARGET
    } else {
        0.0
    };

    Layout {
        height: 2.0 * INSET + text.max(TILE) + actions + reply,
        body,
        expandable,
        lines: if expanded { EXPANDED_LINES } else { BODY_LINES },
    }
}

// how tall a Text lays out in the text column
fn tall(text: &Text) -> f32 {
    match text.height() {
        Size::Fixed(height) => height,
        _ => text.height_in(body_width()),
    }
}

// the tallest a Banner gets: a body of every line, and actions
fn tallest() -> f32 {
    let mut banner = Banner {
        id: 0,
        version: 0,
        toast: Default::default(),
        urgency: Urgency::Normal,
        default: false,
        actions: vec![(String::new(), String::new())],
        reply: Some(String::new()),
        history: true,
        bypass_dnd: false,
        timeout: None,
    };
    banner.toast.body = "Ag ".repeat(400);

    layout(&banner, true).height
}

// a pill per action, as wide as fits, under the text
fn actions(banner: &Banner, width: f32, roles: &ThemeRoles) -> Row {
    let count = banner.actions.len() as f32;
    let each = ((width - 6.0 * (count - 1.0)) / count).min(ACTION_WIDTH);
    let version = (banner.id, banner.version);

    let pills = banner
        .actions
        .iter()
        .map(|(key, label)| {
            let key = key.clone();

            Box::new(
                Rectangle::new()
                    .width(each)
                    .height(TARGET)
                    .radius(TARGET / 2.0)
                    .fill(theme::faded(roles.surface_container_high, 0.72))
                    .padding(Padding {
                        top: 0.0,
                        right: PILL_PADDING,
                        bottom: 0.0,
                        left: PILL_PADDING,
                    })
                    .align_child(Center, Center)
                    .cursor(Cursor::Pointer)
                    .semantics(|| Semantics::new(Role::Button, "action").content(label.as_str()))
                    .on_click(on_left(move || {
                        // the daemon closes the notification unless its sender keeps it
                        Notifications::invoke_version(version.0, version.1, &key);
                        close(version);
                    }))
                    .child(label_in(label, each - 2.0 * PILL_PADDING, roles)),
            ) as Box<dyn Widget>
        })
        .collect();

    // under the text, not the picture
    Row::new(children![
        Rectangle::new().width(TILE).height(TARGET),
        Row::new(pills).gap(6.0),
    ])
    .gap(TILE_GAP)
}

/*
 * the reply field under the text: a click on it, or on the pill around it, gives it the keyboard,
 * and Enter sends. Sending closes the Banner; what is typed is held while it is not empty
 */
fn reply(
    key: (u32, u64),
    placeholder: &str,
    field: &'static str,
    width: f32,
    roles: &ThemeRoles,
) -> Row {
    let placeholder = if placeholder.is_empty() {
        "Reply"
    } else {
        placeholder
    };

    let input = TextInput::new(field)
        .width(width - 2.0 * PILL_PADDING - 2.0)
        .size(theme::text::LABEL_SMALL)
        .color(roles.on_surface)
        .placeholder(placeholder)
        .on_change(move |text| draft(key, !text.is_empty()))
        .on_submit(move |text| send(key, field, &text));

    Row::new(children![
        Rectangle::new().width(TILE).height(TARGET),
        Rectangle::new()
            .width(width)
            .height(TARGET)
            .radius(TARGET / 2.0)
            .fill(theme::faded(roles.surface_container_high, 0.55))
            .padding(Padding {
                top: 0.0,
                right: PILL_PADDING,
                bottom: 0.0,
                left: PILL_PADDING,
            })
            .border(1.0, theme::faded(roles.outline, 0.30))
            .align_child(Start, Center)
            .cursor(Cursor::Text)
            .on_click(on_left(move || TextInput::focus(field)))
            .child(input),
    ])
    .gap(TILE_GAP)
}

// the reply typed on a Banner goes to the sender, and the Banner is done
fn send(key: (u32, u64), field: &'static str, text: &str) {
    // A replacement can retain this pane and its draft while the old submit is in flight.
    let sent = Notifications::reply_version(key.0, key.1, text);
    finish_reply(&mut Banners::write(), key, field, sent);
}

fn finish_reply(banners: &mut Banners, key: (u32, u64), field: &'static str, sent: bool) {
    if sent && banners.current(key) {
        TextInput::set_text(field, "");
        TextInput::blur_if_focused(field);
        banners.close(key.0, Instant::now());
    }
}

fn draft(key: (u32, u64), drafting: bool) {
    if Banners::read().stack.drafting(key.0) == drafting {
        return;
    }
    let mut banners = Banners::write();
    if banners.current(key) && banners.stack.draft(key.0, drafting, Instant::now()) {
        nudge();
    } else {
        banners.quiet();
    }
}

// centered while it fits, elided only when it does not, since elided text fills its width
fn label_in(label: &str, width: f32, roles: &ThemeRoles) -> Text {
    let text = Text::new(label)
        .size(theme::text::LABEL_SMALL)
        .color(roles.on_surface)
        .weight(theme::text::SEMIBOLD);

    match text.width() {
        Size::Fixed(natural) if natural <= width => text,
        _ => text.elide(),
    }
}

// a frosted hover dismiss pill; subtle at rest, elevated on hover
fn dismiss(key: (u32, u64), hovered: bool, roles: &ThemeRoles) -> Rectangle {
    let pill = Rectangle::new()
        .width(TARGET)
        .height(TARGET)
        .radius(TARGET / 2.0)
        .align_child(Center, Center)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, "dismiss"))
        .on_click(on_left(move || close(key)));

    if hovered {
        pill.fill(roles.surface_container_high)
            .child(Icon::Dismiss.on(16.0, roles.on_surface))
    } else {
        pill.opacity(0.45)
            .child(Icon::Dismiss.on(16.0, roles.on_surface_variant))
    }
}

// only the left button acts, so a stray press of another never runs an action
fn on_left(press: impl Fn() + 'static) -> impl Fn(Button) + 'static {
    move |button| {
        if button == Button::Left {
            press();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::{Banner, Banners, Keyboard, Panes, Urgency, banner_keyboard, reply_field};

    fn reply_banner(id: u32) -> Banner {
        Banner {
            id,
            version: 0,
            toast: Default::default(),
            urgency: Urgency::Normal,
            default: false,
            actions: Vec::new(),
            reply: Some(String::new()),
            history: false,
            bypass_dnd: false,
            timeout: None,
        }
    }

    #[test]
    fn expansion_reserves_other_cards_gaps_reply_and_actions() {
        let mut long = reply_banner(3);
        long.actions.push(("view".into(), "View".into()));
        long.toast.body = "A long message. ".repeat(100);
        let mut first = reply_banner(1);
        first.reply = None;
        first.toast.body = "Short".into();
        let mut second = first.clone();
        second.id = 2;
        let compact = super::measured(&long, false);
        let extra_line = super::BODY_HEIGHTS[2] - compact.body;
        for banners in [vec![long.clone()], vec![first, second, long]] {
            let count = banners.len();
            let used = banners
                .iter()
                .map(|b| super::measured(b, false).height)
                .sum::<f32>()
                + (count - 1) as f32 * super::GAP;
            let room = used + extra_line + 0.5;
            let (shown, layouts) = super::fitting(banners.clone(), room, |_| true);
            assert_eq!(shown.len(), count);
            assert_eq!(layouts[&3].lines, 3);
            assert!(layouts[&3].expandable);
            assert!((layouts[&3].height - compact.height - extra_line).abs() < 0.001);
            let (shown, layouts) = super::fitting(banners, used + extra_line - 0.5, |_| false);
            assert_eq!(shown.len(), count);
            assert!(!layouts[&3].expandable);
            assert!(layouts[&3].height < compact.height);
        }
    }

    #[test]
    fn gestures_only_update_the_originating_output() {
        let now = Instant::now();
        let banner = reply_banner(8);
        let mut motion = super::Motion::default();
        motion.follow(
            std::slice::from_ref(&banner),
            |_| 80.0,
            super::GAP,
            &crate::config::Config::default(),
            now,
        );
        let mut outputs = [
            ("left".to_owned(), motion.clone()),
            ("right".to_owned(), motion),
        ]
        .into_iter()
        .collect();
        super::on_output(&mut outputs, "right", |motion| {
            motion.toggle((8, 0));
            motion.drag((8, 0), 40.0, 0.0);
        });
        assert!(outputs["right"].expanded(&banner));
        assert_eq!(outputs["right"].placed(now)[0].slide, 40.0);
        assert!(!outputs["left"].expanded(&banner));
        assert_eq!(outputs["left"].placed(now)[0].slide, 0.0);
    }

    #[test]
    fn stale_reply_completion_preserves_the_replacement_draft() {
        use super::{Service, TextInput};
        let now = Instant::now();
        let mut banners = Banners::new();
        let mut banner = reply_banner(9);
        banners.stack.arrive(banner.clone(), false, now);
        banners.stack.draft(9, true, now);
        banner.version = 1;
        banners.stack.arrive(banner, false, now);
        let field = "test replacement draft";
        TextInput::set_text(field, "Keep this");
        for (version, sent) in [(0, false), (0, true), (1, false)] {
            super::finish_reply(&mut banners, (9, version), field, sent);
            assert_eq!(TextInput::text(field), "Keep this");
            assert!(banners.stack.drafting(9));
        }
        super::finish_reply(&mut banners, (9, 1), field, true);
        assert!(TextInput::text(field).is_empty());
        assert!(!banners.contains(9));
    }

    #[test]
    fn only_truncated_bodies_offer_expansion_and_measurement_tracks_each_state() {
        let mut banner = reply_banner(9);
        banner.toast.body = "Short message".into();
        let short = super::measured(&banner, false);
        assert!(!short.expandable);
        banner.toast.body = "A line of text. ".repeat(100);
        let compact = super::measured(&banner, false);
        let full = super::measured(&banner, true);
        assert!(compact.expandable && full.expandable);
        assert!(compact.height > short.height && full.height > compact.height);
        assert!(((full.height - compact.height) - (full.body - compact.body)).abs() < 0.001);
        assert_eq!(super::measured(&banner, false).height, compact.height);
        banner.toast.body.clear();
        assert!(!super::measured(&banner, true).expandable);
    }

    // the runtime keeps a field's text under its name, matched to the focused reply slot
    #[test]
    fn reply_keyboard_uses_the_focused_reply_identity() {
        let panes = [(7, 0)].into_iter().collect();
        let banner = reply_banner(7);
        let placed = [super::motion::Placed {
            banner: banner.clone(),
            out: 1.0,
            slot: 0.0,
            depth: 0.0,
            height: 80.0,
            slide: 0.0,
            expanded: false,
            leaving: false,
        }];
        let field = reply_field(0);

        assert_eq!(banner_keyboard(&placed, &panes, |_| false), Keyboard::None);
        assert_eq!(
            banner_keyboard(&placed, &panes, |id| id == field),
            Keyboard::OnDemand
        );
    }

    #[test]
    fn a_reply_field_keeps_its_identity_across_monitor_focus_moves_until_banner_leaves() {
        let now = Instant::now();
        let mut banners = Banners {
            stack: Default::default(),
            focused_output: Some(String::from("eDP-1")),
            fitted: Default::default(),
        };
        banners.arrive(reply_banner(7), false, now);

        let mut panes = Panes::default();
        let shown_edp: Vec<u32> = banners.shown_on("eDP-1").iter().map(|b| b.id).collect();
        assert_eq!(shown_edp, [7]);
        assert!(panes.follow(&shown_edp, &banners.ids()).is_empty());

        let slot = panes.by[&7];
        let field = reply_field(slot);

        // Moving focus to HDMI-A-1 drops the banner from eDP-1's shown list, while Banners still
        // keeps it: neither eDP-1's empty draw nor HDMI-A-1's draw frees or changes the field.
        banners.focus(Some(String::from("HDMI-A-1")), now);
        let shown_edp: Vec<u32> = banners.shown_on("eDP-1").iter().map(|b| b.id).collect();
        assert!(shown_edp.is_empty());
        assert!(panes.follow(&shown_edp, &banners.ids()).is_empty());

        let shown_hdmi: Vec<u32> = banners.shown_on("HDMI-A-1").iter().map(|b| b.id).collect();
        assert_eq!(shown_hdmi, [7]);
        assert!(panes.follow(&shown_hdmi, &banners.ids()).is_empty());
        assert_eq!(panes.by[&7], slot);
        assert!(std::ptr::eq(reply_field(panes.by[&7]), field));

        // Only once the banner leaves Banners completely is the slot freed.
        banners.close(7, now);
        assert!(!banners.contains(7));
        assert_eq!(panes.follow(&[], &banners.ids()), [slot]);
        assert!(!panes.by.contains_key(&7));
    }

    #[test]
    fn apply_depth_scales_dims_and_peeks_stacked_cards() {
        use super::{Edge, Hang, Look, Rect, Side, apply_depth, stack};

        let base = Look {
            at: Rect {
                x: 100.0,
                y: 40.0,
                width: 360.0,
                height: 80.0,
            },
            radius: 16.0,
            says: 1.0,
            seen: 1.0,
            shadow: 1.0,
            whole: true,
        };
        let hang = Hang {
            edge: Edge::Top,
            side: Side::End,
        };

        let front = apply_depth(base, stack::stack_depth(0), hang);
        assert!((front.at.width - 360.0).abs() < 1e-4);
        assert!((front.at.x - 100.0).abs() < 1e-4);
        assert!((front.at.y - 40.0).abs() < 1e-4);
        assert!((front.seen - 1.0).abs() < 1e-4);

        let second = apply_depth(base, stack::stack_depth(1), hang);
        assert!(second.at.width < front.at.width);
        assert!(second.at.x > front.at.x);
        assert!(second.at.y < front.at.y);
        assert!(second.seen < front.seen);
        assert!(second.shadow < front.shadow);
    }

    #[test]
    fn relative_age_formats_macos_timestamps() {
        use super::relative_age;
        use std::time::Duration;

        let now = Instant::now();
        assert_eq!(relative_age(None, now), "now");
        assert_eq!(relative_age(Some(now), now), "now");
        assert_eq!(
            relative_age(now.checked_sub(Duration::from_secs(120)), now),
            "2m"
        );
        assert_eq!(
            relative_age(now.checked_sub(Duration::from_secs(7200)), now),
            "2h"
        );
    }
}
