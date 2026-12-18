//! Where each Desk face stands on its output, and the drag that moves it. A face the
//! config gives no place stands in the corner stack, one under the other from the corner
//! `desk.clock_corner` names, exactly as the Desk has always stood. A face given one stands there,
//! kept on the output.
//!
//! A face moves by the handle at its inner edge, never by its text or the media buttons: a press on
//! the handle takes hold of the face's box, every move after it carries the box with the pointer,
//! and the release keeps the place in the settings file, on a worker, since the draw thread waits on
//! no disk. Escape, or the keyboard leaving the window, puts the face back where it stood. Nothing
//! is written while the pointer is still down.
//!
//! The state is the `Places` Service, read by the Desk's windows and written by the handles' pointer
//! handlers; the worker that keeps a place clears it when the file refused it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::thread;

use kanade_runtime::service::Service;
use kanade_runtime::{Monitors, Point};

use crate::config::{Corner, Spot};
use crate::island::geometry::Rect;
use crate::settings;

// from an output's edges to a face's box
pub const MARGIN: f32 = 48.0;

// the handle's room at a face's inner edge, and the bar drawn in it
pub const HANDLE: f32 = 24.0;
pub const BAR: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Member {
    pub face: &'static str,
    pub stored: Option<Spot>,
    pub from: Rect,
}

// what a drag is kept within: the output, and the Island's area on it while it shows there
#[derive(Debug, Clone, Copy)]
pub struct Room<'a> {
    pub(super) members: &'a [Member],
    pub(super) grid: bool,
    pub peers: &'a [Rect],
    pub output: (f32, f32),
    pub island: Option<Rect>,
    // The fixed corner and natural height when pulling the opposite corner.
    pub resize: Option<(Corner, f32)>,
}

// one face being moved, or moved and just let go
#[derive(Debug, Clone, PartialEq)]
struct Moving {
    face: &'static str,

    // what the config held for the face when the press began, and the box it was drawn in then: a
    // place the config no longer gives is one no drag is about to keep
    stored: Option<Spot>,
    from: Rect,

    // Pointer held or keyboard preview awaiting confirmation.
    held: bool,

    // Pointer position on the output at press time, independent of subsequent redraws.
    press: Option<Point>,
    to: Rect,
    guides: Guides,
    followers: Vec<Member>,
}

impl Moving {
    fn rect(&self, face: &str, stored: Option<Spot>) -> Option<Rect> {
        if self.face == face && self.stored == stored {
            return Some(self.to);
        }
        self.followers
            .iter()
            .find(|m| m.face == face && m.stored == stored)
            .map(|m| self.translate(m.from))
    }

    fn translate(&self, rect: Rect) -> Rect {
        Rect {
            x: rect.x + (self.to.x - self.from.x),
            y: rect.y + (self.to.y - self.from.y),
            ..rect
        }
    }

    fn bounds(&self) -> Rect {
        self.followers.iter().fold(self.from, |r, m| {
            let x = r.x.min(m.from.x);
            let y = r.y.min(m.from.y);
            Rect {
                x,
                y,
                width: r.right().max(m.from.right()) - x,
                height: r.bottom().max(m.from.bottom()) - y,
            }
        })
    }

    fn edits(&self, monitor: &str) -> Vec<settings::file::Entry> {
        let edit = |face: &str, rect: Rect| {
            let path = ["output", monitor, "desk", "place", face]
                .map(str::to_owned)
                .to_vec();
            (path, Some(kept(rect).value()))
        };
        std::iter::once(edit(self.face, self.to))
            .chain(
                self.followers
                    .iter()
                    .map(|m| edit(m.face, self.translate(m.from))),
            )
            .collect()
    }
}

// the faces a pointer is moving, one per output; a Service, so a move on the wayland thread draws
// the window that shows it, and a place the file refused puts the face back
#[derive(Debug, Default, PartialEq)]
pub struct Places {
    moving: BTreeMap<String, Moving>,
    pending: BTreeSet<String>,
    history: BTreeMap<String, VecDeque<Undo>>,

    // the outputs whose pointer is on a handle, so the window asks for the keyboard before the press
    // that takes hold, as the notes card does
    over: BTreeSet<String>,
    // Escape cancels the whole gesture, including motion before the button comes up.
    cancelled: BTreeSet<String>,
}

#[derive(Debug, PartialEq)]
struct Undo {
    restore: Vec<settings::file::Entry>,
    expected: Vec<settings::file::Entry>,
}

impl Service for Places {
    fn new() -> Self {
        Places::default()
    }

    fn listen() {}
}

impl Places {
    fn saved(&mut self, monitor: &str, replaced: Vec<settings::file::Replaced>) {
        self.pending.remove(monitor);
        let (restore, expected): (Vec<_>, Vec<_>) = replaced
            .into_iter()
            .filter(|entry| entry.was != entry.now)
            .map(|entry| ((entry.path.clone(), entry.was), (entry.path, entry.now)))
            .unzip();
        if !restore.is_empty() {
            let history = self.history.entry(monitor.to_owned()).or_default();
            if history.len() == 32 {
                history.pop_front();
            }
            history.push_back(Undo { restore, expected });
        }
    }

    fn can_undo(&self, monitor: &str) -> bool {
        !self.pending.contains(monitor)
            && !self.moving(monitor).is_some_and(|at| at.held)
            && self.history.get(monitor).is_some_and(|h| !h.is_empty())
    }

    fn begin_undo(&mut self, monitor: &str) -> Option<Undo> {
        if !self.can_undo(monitor) {
            return None;
        }
        let undo = self.history.get_mut(monitor)?.pop_back()?;
        self.pending.insert(monitor.to_owned());
        Some(undo)
    }

    fn finish_undo(
        &mut self,
        monitor: &str,
        undo: Undo,
        result: Result<Vec<settings::file::Replaced>, settings::file::Refusal>,
    ) {
        self.pending.remove(monitor);
        match result {
            Ok(_) => self.back(monitor),
            Err(error) => {
                eprintln!(
                    "kanade: cannot undo Desk placement on {monitor}: {}",
                    error.why
                );
                if !error.stale {
                    self.history
                        .entry(monitor.to_owned())
                        .or_default()
                        .push_back(undo);
                }
            }
        }
    }

    fn moving(&self, monitor: &str) -> Option<&Moving> {
        self.moving.get(monitor)
    }

    /*
     * a press on a face's handle, and every move after it: the first call takes hold of the box the
     * face is drawn in, and each move after carries the box by how far the handle reports the
     * pointer has moved, kept on its output and out of the Island. A face let go is no drag to go
     * on with: the next press takes hold of the box the face is drawn in now
     */
    fn drag(
        &mut self,
        monitor: &str,
        face: &'static str,
        drawn: Rect,
        stored: Option<Spot>,
        room: Room<'_>,
        point: Point,
    ) {
        if self.pending.contains(monitor)
            || self.cancelled.contains(monitor)
            || self.key_preview(monitor)
        {
            return;
        }
        let held = self
            .moving(monitor)
            .filter(|at| at.face == face && at.held)
            .cloned();

        let Some(at) = held else {
            self.moving.insert(
                monitor.to_owned(),
                Moving {
                    face,
                    stored,
                    from: drawn,
                    held: true,
                    press: Some(point),
                    to: drawn,
                    guides: Guides::default(),
                    followers: room.members.to_vec(),
                },
            );

            return;
        };

        let Some(press) = at.press else {
            return;
        };
        let delta = (point.x - press.x, point.y - press.y);
        let bounds = at.bounds();
        let (target, guides) = if at.followers.is_empty() {
            room.align(bounds, delta)
        } else {
            let members = std::iter::once(at.from).chain(at.followers.iter().map(|m| m.from));
            room.align_group(bounds, delta, members)
        };
        let to = if at.followers.is_empty() {
            target
        } else {
            Rect {
                x: at.from.x + (target.x - bounds.x),
                y: at.from.y + (target.y - bounds.y),
                ..at.from
            }
        };
        self.moving
            .insert(monitor.to_owned(), Moving { to, guides, ..at });
    }

    fn key_preview(&self, monitor: &str) -> bool {
        self.moving(monitor)
            .is_some_and(|at| at.held && at.press.is_none())
    }

    fn step(&mut self, monitor: &str, member: Member, room: Room<'_>, delta: (f32, f32)) {
        if self.pending.contains(monitor) || self.cancelled.contains(monitor) {
            return;
        }
        if let Some(at) = self.moving.get_mut(monitor).filter(|at| at.held) {
            if at.press.is_none() && at.face == member.face && at.stored == member.stored {
                (at.to, at.guides) = room.align(at.to, delta);
            }
            return;
        }
        let (to, guides) = room.align(member.from, delta);
        if to != member.from {
            self.moving.insert(
                monitor.to_owned(),
                Moving {
                    face: member.face,
                    stored: member.stored,
                    from: member.from,
                    held: true,
                    press: None,
                    to,
                    guides,
                    followers: Vec::new(),
                },
            );
        }
    }

    pub(super) fn positioned(&self, monitor: &str, face: &str, stored: Option<Spot>) -> bool {
        self.moving(monitor)
            .is_some_and(|at| at.rect(face, stored).is_some())
    }

    pub(super) fn guides(&self, monitor: &str, face: &str, stored: Option<Spot>) -> Option<Guides> {
        self.moving(monitor)
            .filter(|at| at.held && at.face == face && at.stored == stored)
            .map(|at| at.guides)
    }

    // the pointer let go: the face stays where it is, and a drag it started is over
    fn let_go(&mut self, monitor: &str) -> Option<(&'static str, Spot, Spot)> {
        self.cancelled.remove(monitor);
        let at = self.moving.get_mut(monitor)?;
        if !at.held {
            return None;
        }

        at.held = false;

        Some((at.face, kept(at.from), kept(at.to)))
    }

    // the face goes back to where it stood before the drag
    fn back(&mut self, monitor: &str) {
        self.moving.remove(monitor);
    }

    fn cancel(&mut self, monitor: &str) {
        if self.moving(monitor).is_some_and(|at| at.held) {
            if !self.key_preview(monitor) {
                self.cancelled.insert(monitor.to_owned());
            }
            self.back(monitor);
        }
    }

    // the Desk window went away: its face goes with it, and no handle of it is hovered
    fn clear(&mut self, monitor: &str) {
        self.moving.remove(monitor);
        self.over.remove(monitor);
        self.cancelled.remove(monitor);
    }
}

/*
 * the corner stack: one box per face, in the order they are drawn, one under the other from the
 * corner's top. The whole stands `MARGIN` from the output's edges, as it always has
 */
pub fn stack(corner: Corner, heights: &[f32], output: (f32, f32), width: f32) -> Vec<Rect> {
    let total: f32 = heights.iter().sum();
    let x = edge(corner, output, width);
    let mut y = if corner.top() {
        MARGIN
    } else {
        output.1 - MARGIN - total
    };

    heights
        .iter()
        .map(|height| {
            let rect = Rect {
                x,
                y,
                width,
                height: *height,
            };

            y += height;

            rect
        })
        .collect()
}

// where a box of the Desk's width stands against the corner's side of the output
fn edge(corner: Corner, output: (f32, f32), width: f32) -> f32 {
    if corner.left() {
        MARGIN
    } else {
        (output.0 - MARGIN - width).max(MARGIN)
    }
}

/*
 * a box moved in until all of it lies on the output, a margin from its edges: what a drag may reach,
 * and what a place the config gives is kept to
 */
pub fn on_output(rect: Rect, output: (f32, f32)) -> Rect {
    let width = rect.width.min(available(output.0));
    let height = rect.height.min(available(output.1));
    let keep = |at: f32, size: f32, room: f32| {
        let end = room - size;
        let margin = inset(room);
        at.clamp(margin, (end - margin).max(margin))
    };
    Rect {
        x: keep(rect.x, width, output.0),
        y: keep(rect.y, height, output.1),
        width,
        height,
    }
}

fn inset(length: f32) -> f32 {
    MARGIN.min((length / 4.0).floor())
}

fn available(length: f32) -> f32 {
    (length - 2.0 * inset(length)).max(1.0)
}

const SNAP: f32 = 8.0;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct Guides {
    pub x: Option<f32>,
    pub y: Option<f32>,
}

// Compare the moving edges with each other face's edges, and centers with centers.
// During resize only the edge under the pointer can move.
fn alignment(
    (start, end): (f32, f32),
    members: impl Iterator<Item = (f32, f32)> + Clone,
    change: f32,
    fixed_start: Option<bool>,
    length: f32,
    grid: bool,
    peers: impl Iterator<Item = (f32, f32)>,
) -> (f32, Option<f32>) {
    let mut best = None;
    let mut distance = if change == 0.0 { 0.0 } else { SNAP };
    let mut consider = |source: f32, target: f32| {
        let correction = target - (source + change);
        if correction.abs() <= distance && (best.is_none() || correction.abs() < distance) {
            distance = correction.abs();
            best = Some((target - source, Some(target)));
        }
    };
    let bounds = (inset(length), length - inset(length));
    for (low, high) in std::iter::once(bounds).chain(peers) {
        let middle = (low + high) / 2.0;
        for (start, end) in std::iter::once((start, end)).chain(members.clone()) {
            if fixed_start.is_none() {
                consider((start + end) / 2.0, middle);
            }
            for target in [low, high, middle] {
                if fixed_start != Some(true) {
                    consider(start, target);
                }
                if fixed_start != Some(false) {
                    consider(end, target);
                }
            }
        }
    }
    if best.is_none() && grid && change != 0.0 {
        let source = if fixed_start == Some(true) {
            end
        } else {
            start
        };
        let target = ((source + change) / 16.0).round() * 16.0;
        return (target - source, Some(target));
    }
    best.unwrap_or((change, None))
}

impl Room<'_> {
    fn align(self, from: Rect, delta: (f32, f32)) -> (Rect, Guides) {
        self.align_group(from, delta, std::iter::empty())
    }

    fn align_group(
        self,
        from: Rect,
        delta: (f32, f32),
        members: impl Iterator<Item = Rect> + Clone,
    ) -> (Rect, Guides) {
        let (dx, x) = alignment(
            (from.x, from.right()),
            members.clone().map(|r| (r.x, r.right())),
            delta.0,
            self.resize.map(|(corner, _)| corner.left()),
            self.output.0,
            self.grid,
            self.peers.iter().map(|r| (r.x, r.right())),
        );
        let (dy, y) = alignment(
            (from.y, from.bottom()),
            members.map(|r| (r.y, r.bottom())),
            delta.1,
            self.resize.map(|(corner, _)| corner.top()),
            self.output.1,
            self.grid,
            self.peers.iter().map(|r| (r.y, r.bottom())),
        );
        let candidate = match self.resize {
            None => shifted(from, (dx, dy), self.output),
            Some((corner, height)) => resized(from, (dx, dy), corner, height, self.output),
        };
        let to = clear(candidate, self.island, self.output);
        // Size limits and Island avoidance take priority. Never draw a missed guide.
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;
        let (aligned_x, aligned_y) = match self.resize {
            None => (close(to.x, from.x + dx), close(to.y, from.y + dy)),
            Some((fixed, _)) => (
                if fixed.left() {
                    close(to.right(), from.right() + dx)
                } else {
                    close(to.x, from.x + dx)
                },
                if fixed.top() {
                    close(to.bottom(), from.bottom() + dy)
                } else {
                    close(to.y, from.y + dy)
                },
            ),
        };
        (
            to,
            Guides {
                x: x.filter(|_| aligned_x),
                y: y.filter(|_| aligned_y),
            },
        )
    }
}

pub fn shifted(from: Rect, delta: (f32, f32), output: (f32, f32)) -> Rect {
    on_output(
        Rect {
            x: from.x + delta.0,
            y: from.y + delta.1,
            ..from
        },
        output,
    )
}

fn bounded(size: f32, natural: f32, room: f32) -> f32 {
    let max = (natural * 3.0).min(room).max(1.0);
    size.clamp((natural * 0.65).ceil().max(HANDLE).min(max), max)
}

fn resized(
    from: Rect,
    delta: (f32, f32),
    corner: Corner,
    natural_height: f32,
    output: (f32, f32),
) -> Rect {
    let dimension =
        |size: f32, change: f32, natural: f32, room: f32| bounded(size + change, natural, room);
    let width = if corner.left() {
        dimension(
            from.width,
            delta.0,
            super::WIDTH,
            output.0 - inset(output.0) - from.x,
        )
    } else {
        dimension(
            from.width,
            -delta.0,
            super::WIDTH,
            from.right() - inset(output.0),
        )
    };
    let height = if corner.top() {
        dimension(
            from.height,
            delta.1,
            natural_height,
            output.1 - inset(output.1) - from.y,
        )
    } else {
        dimension(
            from.height,
            -delta.1,
            natural_height,
            from.bottom() - inset(output.1),
        )
    };
    Rect {
        x: if corner.left() {
            from.x
        } else {
            from.right() - width
        },
        y: if corner.top() {
            from.y
        } else {
            from.bottom() - height
        },
        width,
        height,
    }
}

/*
 * `rect` kept out of the Island's `area`, when it would lie over it: the box moves the shortest way
 * to one of the Island's sides, and stays on the output. With no side free, as an Island grown past
 * the whole output, it stays where the pointer carries it
 */
fn clear(rect: Rect, area: Option<Rect>, output: (f32, f32)) -> Rect {
    let Some(area) = area.filter(|area| over(rect, *area)) else {
        return rect;
    };

    let ways = [
        Rect {
            x: area.x - rect.width,
            ..rect
        },
        Rect {
            x: area.right(),
            ..rect
        },
        Rect {
            y: area.y - rect.height,
            ..rect
        },
        Rect {
            y: area.bottom(),
            ..rect
        },
    ];

    let mut best: Option<(f32, Rect)> = None;

    for way in ways {
        let distance = (way.x - rect.x).abs() + (way.y - rect.y).abs();
        let kept = on_output(way, output);

        if over(kept, area) || best.is_some_and(|(least, _)| least <= distance) {
            continue;
        }

        best = Some((distance, kept));
    }

    best.map_or(rect, |(_, kept)| kept)
}

// whether two boxes share any part of the output
pub(super) fn over(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/*
 * where one face is drawn: where a drag carries it, else where the config puts it, else the corner
 * stack's place. A drag's own place is drawn until the config gives another, so a face the file kept
 * stays where it was let go
 */
pub fn at(
    places: &Places,
    monitor: &str,
    face: &str,
    stored: Option<Spot>,
    stack: Rect,
    output: (f32, f32),
) -> Rect {
    match places.moving(monitor).and_then(|at| at.rect(face, stored)) {
        Some(rect) => on_output(rect, output),
        _ => match stored {
            Some(spot) => on_output(
                Rect {
                    x: spot.x as f32,
                    y: spot.y as f32,
                    width: spot.size.map_or(stack.width, |(w, _)| {
                        bounded(w as f32, stack.width, available(output.0))
                    }),
                    height: spot.size.map_or(stack.height, |(_, h)| {
                        bounded(h as f32, stack.height, available(output.1))
                    }),
                },
                output,
            ),
            None => on_output(stack, output),
        },
    }
}

// the handle at a face's inner edge, in the window's own space: the side away from the corner, where
// the face draws nothing
pub fn handle(rect: Rect, corner: Corner) -> Rect {
    let width = HANDLE.min(if rect.height < 3.0 * HANDLE {
        rect.width / 2.0
    } else {
        rect.width
    });
    let height = HANDLE.min(rect.height);

    Rect {
        x: match corner.left() {
            true => rect.x + rect.width - width,
            false => rect.x,
        },
        y: rect.y + (rect.height - height) / 2.0,
        width,
        height,
    }
}

// The resize grip shares the inner edge, beside the move bar on single-line faces.
pub fn resize_handle(rect: Rect, corner: Corner) -> Rect {
    let mut grip = handle(rect, corner);
    if rect.height < 3.0 * HANDLE {
        grip.x += if corner.left() {
            -grip.width
        } else {
            grip.width
        };
    }
    grip.y = if corner.top() {
        rect.bottom() - grip.height
    } else {
        rect.y
    };
    grip
}

// a press on a handle, and every move after it, on this output
pub fn drag(
    monitor: &str,
    face: &'static str,
    drawn: Rect,
    stored: Option<Spot>,
    room: Room<'_>,
    point: Point,
) {
    Places::write().drag(monitor, face, drawn, stored, room, point);
}

/*
 * the pointer let go: the face stays where it was let go, and its place is kept in the config on a
 * worker. A face the pointer left where it stood writes nothing, and a write that fails puts the
 * face back and says why once. A drag that ended otherwise, as the pointer left the window or the
 * target went away, and one on an output that is gone, writes nothing: the face goes back
 */
pub fn release(monitor: &str, released: bool) {
    if !Places::read().key_preview(monitor) {
        finish(monitor, released);
    }
}

pub(super) fn resize_key(monitor: &str, member: Member, room: Room<'_>, key: super::Key) -> bool {
    use super::Key;
    let delta = match key {
        Key::Left => (-16.0, 0.0),
        Key::Right => (16.0, 0.0),
        Key::Up => (0.0, -16.0),
        Key::Down => (0.0, 16.0),
        Key::Enter if Places::read().key_preview(monitor) => {
            finish(monitor, true);
            return true;
        }
        _ => return false,
    };
    Places::write().step(monitor, member, room, delta);
    true
}

fn finish(monitor: &str, released: bool) {
    if !released || !Monitors::read().has(monitor) {
        let mut places = Places::write();
        places.cancelled.remove(monitor);
        places.back(monitor);

        return;
    }

    let (snapshot, edits) = {
        let mut places = Places::write();
        let Some((_, stood, spot)) = places.let_go(monitor) else {
            return;
        };
        if stood == spot {
            places.back(monitor);
            return;
        }
        let Some(at) = places.moving(monitor).cloned() else {
            return;
        };
        places.pending.insert(monitor.to_owned());
        let edits = at.edits(monitor);
        (at, edits)
    };
    let name = monitor.to_owned();
    thread::spawn(move || match settings::file::set_all(edits, &[]) {
        Ok(replaced) => Places::write().saved(&name, replaced),
        Err(error) => {
            eprintln!("kanade: cannot move Desk faces on {name}: {}", error.why);
            let mut places = Places::write();
            places.pending.remove(&name);
            if places.moving(&name) == Some(&snapshot) {
                places.back(&name);
            }
        }
    });
}

pub(super) fn can_undo(monitor: &str) -> bool {
    Places::read().can_undo(monitor)
}

pub(super) fn undo(monitor: &str) {
    if !Monitors::read().has(monitor) {
        return;
    }
    let Some(undo) = Places::write().begin_undo(monitor) else {
        return;
    };
    let name = monitor.to_owned();
    thread::spawn(move || {
        let result = settings::file::set_all(undo.restore.clone(), &undo.expected);
        Places::write().finish_undo(&name, undo, result);
    });
}

/*
 * the Desk window went away, hidden or off: a face being moved goes with it and a hovered handle is
 * no longer hovered. The write runs on a worker, since a view writes no Service, and only when
 * there is something to clear
 */
pub fn hide(monitor: &str) {
    {
        let places = Places::read();

        if places.moving(monitor).is_none()
            && !places.over.contains(monitor)
            && !places.cancelled.contains(monitor)
        {
            return;
        }
    }

    let name = monitor.to_owned();

    thread::spawn(move || Places::write().clear(&name));
}

// Commit all four dimensions in whole logical pixels on release.
fn kept(rect: Rect) -> Spot {
    Spot {
        x: rect.x.round() as i32,
        y: rect.y.round() as i32,
        size: Some((rect.width.round() as u32, rect.height.round() as u32)),
    }
}

// the face goes back to where it stood before the drag: Escape, or the keyboard leaving the window
pub fn back(monitor: &str) {
    Places::write().cancel(monitor);
}

// Ask for the keyboard before pressing a grip or an edit control.
pub fn keyboard(monitor: &str) -> bool {
    let places = Places::read();

    places.over.contains(monitor) || places.moving(monitor).is_some_and(|at| at.held)
}

// whether a face of this output is under the pointer's hold, which is the only drag Escape cancels
pub fn dragging(monitor: &str) -> bool {
    Places::read().moving(monitor).is_some_and(|at| at.held)
}

// the pointer came on a handle of this output, or left it
pub fn hover(monitor: &str, inside: bool) {
    let mut places = Places::write();
    let changed = match inside {
        true => places.over.insert(monitor.to_owned()),
        false => places.over.remove(monitor),
    };

    if !changed {
        places.quiet();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: (f32, f32) = (1920.0, 1080.0);
    const WIDTH: f32 = 420.0;
    const MONITOR: &str = "eDP-1";
    const OTHER: &str = "HDMI-A-1";

    #[test]
    fn undo_guards_the_whole_group_and_retries_only_transient_errors() {
        let mut places = Places::default();
        let from = boxes(Corner::TopLeft)[0];
        let now = Some(kept(Rect { x: 230.0, ..from }).value());
        let old = Some(kept(from).value());
        let change = |monitor: &str, face: &str, was| settings::file::Replaced {
            path: ["output", monitor, "desk", "place", face]
                .map(str::to_owned)
                .to_vec(),
            was,
            now: now.clone(),
        };
        places.saved(MONITOR, vec![change(MONITOR, "clock", now.clone())]);
        assert!(!places.can_undo(MONITOR));
        places.saved(
            MONITOR,
            vec![
                change(MONITOR, "clock", None),
                change(MONITOR, "notes", old.clone()),
            ],
        );
        places.saved(OTHER, vec![change(OTHER, "clock", None)]);
        for stale in [false, true] {
            let undo = places.begin_undo(MONITOR).unwrap();
            assert!(!places.can_undo(MONITOR));
            assert!(places.can_undo(OTHER));
            assert_eq!(undo.restore.len(), 2);
            assert_eq!(undo.restore[0].1, None);
            assert_eq!(undo.restore[1].1, old);
            assert_eq!(undo.expected.len(), 2);
            assert!(
                undo.expected
                    .iter()
                    .all(|(path, value)| path[1] == MONITOR && *value == now)
            );
            places.finish_undo(
                MONITOR,
                undo,
                Err(settings::file::Refusal {
                    stale,
                    why: "test".into(),
                }),
            );
            assert_eq!(places.can_undo(MONITOR), !stale);
        }
        let undo = places.begin_undo(OTHER).unwrap();
        places.finish_undo(OTHER, undo, Ok(Vec::new()));
        assert!(!places.can_undo(OTHER));
        assert!(places.pending.is_empty());
    }

    #[test]
    fn group_snaps_an_interior_edge_without_drifting_after_redraw() {
        let mut places = Places::default();
        let from = Rect {
            x: 100.0,
            y: 100.0,
            width: WIDTH,
            height: 150.0,
        };
        let peer = Rect { x: 650.0, ..from };
        let members = [Member {
            face: "notes",
            from: peer,
            stored: None,
        }];
        let targets = [Rect {
            x: 700.0,
            y: 500.0,
            width: 300.0,
            ..from
        }];
        let room = Room {
            members: &members,
            peers: &targets,
            ..room(None)
        };
        for x in [0.0, 45.0, 47.0] {
            let drawn = at(&places, MONITOR, "clock", None, from, OUTPUT);
            places.drag(MONITOR, "clock", drawn, None, room, Point { x, y: 0.0 });
        }
        assert_eq!(
            places.guides(MONITOR, "clock", None).unwrap().x,
            Some(700.0)
        );
        assert_eq!(at(&places, MONITOR, "clock", None, from, OUTPUT).x, 150.0);
        assert_eq!(at(&places, MONITOR, "notes", None, peer, OUTPUT).x, 700.0);
    }

    #[test]
    fn keyboard_resize_snaps_cancels_and_commits_the_next_preview() {
        let mut places = Places::default();
        let from = Rect {
            x: 100.0,
            y: 100.0,
            width: WIDTH,
            height: 150.0,
        };
        let member = Member {
            face: "clock",
            stored: None,
            from,
        };
        let peers = [Rect { x: 540.0, ..from }];
        let room = Room {
            resize: Some((Corner::TopLeft, 150.0)),
            peers: &peers,
            ..room(None)
        };
        places.step(MONITOR, member, room, (16.0, 0.0));
        assert_eq!(
            places.guides(MONITOR, "clock", None).unwrap().x,
            Some(540.0)
        );
        assert_eq!(places.moving(MONITOR).unwrap().to.right(), 540.0);
        places.cancel(MONITOR);
        assert!(places.moving(MONITOR).is_none());
        for _ in 0..2 {
            places.step(MONITOR, member, room, (0.0, 16.0));
        }
        let (_, initial, saved) = places.let_go(MONITOR).unwrap();
        assert_eq!(initial, kept(from));
        assert_eq!(
            saved,
            kept(Rect {
                height: 182.0,
                ..from
            })
        );
        assert_eq!(places.moving(MONITOR).unwrap().edits(MONITOR).len(), 1);
    }

    #[test]
    fn group_stops_at_the_last_face_and_cancel_restores_both() {
        let mut places = Places::default();
        let from = Rect {
            x: 100.0,
            y: 100.0,
            width: 420.0,
            height: 150.0,
        };
        let peer = Rect {
            x: 700.0,
            y: 400.0,
            ..from
        };
        let members = [Member {
            face: "notes",
            stored: None,
            from: peer,
        }];
        let room = Room {
            members: &members,
            ..room(None)
        };
        for p in [0.0, 3000.0] {
            places.drag(MONITOR, "clock", from, None, room, Point { x: p, y: p });
        }
        let moved = at(&places, MONITOR, "notes", None, peer, OUTPUT);
        assert_eq!(
            (moved.right(), moved.bottom()),
            (OUTPUT.0 - MARGIN, OUTPUT.1 - MARGIN)
        );
        let leader = at(&places, MONITOR, "clock", None, from, OUTPUT);
        assert_eq!((moved.x - leader.x, moved.y - leader.y), (600.0, 300.0));
        assert_eq!(at(&places, OTHER, "notes", None, peer, OUTPUT), peer);
        let edits = places.moving(MONITOR).unwrap().edits(MONITOR);
        assert_eq!(edits.len(), 2);
        assert_eq!(edits[1].0, ["output", MONITOR, "desk", "place", "notes"]);
        assert_eq!(edits[1].1, Some(kept(moved).value()));
        places.cancel(MONITOR);
        places.drag(MONITOR, "clock", from, None, room, Point { x: 1.0, y: 1.0 });
        assert!(places.let_go(MONITOR).is_none());
        assert_eq!(at(&places, MONITOR, "notes", None, peer, OUTPUT), peer);
        assert_eq!(at(&places, MONITOR, "clock", None, from, OUTPUT), from);
    }

    #[test]
    fn grid_is_optional_and_leaves_stationary_axes_and_peer_guides_alone() {
        let from = Rect {
            x: 100.0,
            y: 100.0,
            width: 420.0,
            height: 150.0,
        };
        let delta = (23.0, 0.0);
        assert_eq!(room(None).align(from, delta).0.x, 123.0);
        let grid = Room {
            grid: true,
            ..room(None)
        };
        let (to, guides) = grid.align(from, delta);
        assert_eq!((to.x, to.y, guides.x), (128.0, 100.0, Some(128.0)));
        let peers = [Rect { x: 125.0, ..from }];
        let aligned = Room {
            peers: &peers,
            ..grid
        };
        assert_eq!(aligned.align(from, delta).0.x, 125.0);
    }

    fn room(island: Option<Rect>) -> Room<'static> {
        Room {
            members: &[],
            grid: false,
            peers: &[],
            output: OUTPUT,
            island,
            resize: None,
        }
    }

    fn boxes(corner: Corner) -> Vec<Rect> {
        stack(corner, &[150.0, 28.0, 28.0, 140.0, 56.0], OUTPUT, WIDTH)
    }

    // a press on the clock's handle, then a move to `point`
    fn drag_to(places: &mut Places, stored: Option<Spot>, point: (f32, f32)) {
        let drawn = at(
            places,
            MONITOR,
            "clock",
            stored,
            boxes(Corner::BottomRight)[0],
            OUTPUT,
        );
        let hold = Point {
            x: drawn.x + 10.0,
            y: drawn.y + 10.0,
        };

        places.drag(MONITOR, "clock", drawn, stored, room(None), hold);
        places.drag(
            MONITOR,
            "clock",
            drawn,
            stored,
            room(None),
            Point {
                x: point.0,
                y: point.1,
            },
        );
    }

    #[test]
    fn a_plugin_resize_reserves_space_only_on_its_output_until_config_catches_up() {
        let mut places = Places::default();
        let name = super::super::PLUGINS[0];
        let height = super::super::WIDGET_HEIGHT;
        let from = stack(Corner::TopLeft, &[height], OUTPUT, WIDTH)[0];
        let room = Room {
            resize: Some((Corner::TopLeft, height)),
            ..room(None)
        };
        for delta in [0.0, 50.0] {
            let point = Point {
                x: from.right() + delta,
                y: from.bottom() + delta,
            };
            places.drag(MONITOR, name, from, None, room, point);
        }
        assert!(places.positioned(MONITOR, name, None));
        assert!(!places.positioned(OTHER, name, None));
        let (face, _, saved) = places.let_go(MONITOR).unwrap();
        assert_eq!(face, name);
        assert_eq!(saved.size, Some((470, 134)));
        assert!(places.positioned(MONITOR, name, None));
        assert!(!places.positioned(MONITOR, name, Some(saved)));
    }

    #[test]
    fn move_snaps_to_centers_and_peer_edges_only_on_the_held_output() {
        let mut places = Places::default();
        let from = boxes(Corner::TopLeft)[0];
        let peers = [Rect {
            x: 1200.0,
            y: 400.0,
            ..from
        }];
        let room = Room {
            peers: &peers,
            ..room(None)
        };
        let mut drag = |point| places.drag(MONITOR, "clock", from, None, room, point);
        drag(Point {
            x: from.x,
            y: from.y,
        });
        drag(Point { x: 755.0, y: 253.0 });
        let to = places.moving(MONITOR).unwrap().to;
        assert_eq!((to.x, to.bottom()), (750.0, 400.0));
        assert_eq!(
            places.guides(MONITOR, "clock", None),
            Some(Guides {
                x: Some(960.0),
                y: Some(400.0)
            })
        );
        assert_eq!(places.guides(OTHER, "clock", None), None);
        assert_eq!(places.guides(MONITOR, "notes", None), None);
        assert_eq!(places.let_go(MONITOR).unwrap().2, kept(to));
        assert_eq!(places.guides(MONITOR, "clock", None), None);
    }

    #[test]
    fn resize_snaps_the_pulled_edge_and_hides_unreachable_guides() {
        let from = boxes(Corner::TopLeft)[0];
        let peers = [Rect {
            x: 570.0,
            y: 140.0,
            ..from
        }];
        let room = Room {
            peers: &peers,
            resize: Some((Corner::TopLeft, from.height)),
            ..room(None)
        };
        let (to, guides) = room.align(from, (98.0, -55.0));
        assert_eq!((to.x, to.y), (from.x, from.y));
        assert_eq!(to.right(), 570.0);
        assert_eq!(guides.x, Some(to.right()));
        assert_eq!(to.height, 98.0);
        assert_eq!(guides.y, None);
        let (free, guides) = room.align(from, (111.0, 0.0));
        assert_eq!(free.right(), 579.0);
        assert_eq!(guides.x, None);
    }

    #[test]
    fn island_clearance_removes_a_displaced_guide() {
        let from = boxes(Corner::TopLeft)[0];
        let island = Rect {
            x: 700.0,
            y: 0.0,
            width: 520.0,
            height: 80.0,
        };
        let (to, guides) = room(Some(island)).align(from, (700.0, 2.0));
        assert_eq!((to.x, to.y), (750.0, 80.0));
        assert_eq!(
            guides,
            Guides {
                x: Some(960.0),
                y: None
            }
        );
    }

    #[test]
    fn snapping_does_not_trap_small_moves_or_accumulate_after_redraw() {
        let mut places = Places::default();
        let from = boxes(Corner::TopLeft)[0];
        for shift in [0.0, 4.0, 7.0, 10.0] {
            let drawn = at(&places, MONITOR, "clock", None, from, OUTPUT);
            let point = Point {
                x: 450.0 + shift,
                y: 120.0 + shift,
            };
            places.drag(MONITOR, "clock", drawn, None, room(None), point);
            let to = places.moving(MONITOR).unwrap().to;
            let expected = if shift <= SNAP {
                MARGIN
            } else {
                MARGIN + shift
            };
            assert_eq!((to.x, to.y), (expected, expected));
        }
    }

    #[test]
    fn resize_keeps_the_opposite_corner_and_restores_on_restart() {
        for corner in [
            Corner::TopLeft,
            Corner::TopRight,
            Corner::BottomLeft,
            Corner::BottomRight,
        ] {
            let from = Rect {
                x: 500.0,
                y: 400.0,
                width: WIDTH,
                height: 150.0,
            };
            let dx: f32 = if corner.left() { 1.0 } else { -1.0 };
            let dy: f32 = if corner.top() { 1.0 } else { -1.0 };
            let resize = |d: f32| resized(from, (dx * d, dy * d), corner, from.height, OUTPUT);
            let large = resize(5000.0);
            assert_eq!(large, on_output(large, OUTPUT));
            assert!(large.width <= WIDTH * 3.0 && large.height <= 450.0);
            let small = resize(-5000.0);
            assert_eq!((small.width, small.height), (273.0, 98.0));
            let to = resize(60.0);
            assert_eq!((to.width, to.height), (480.0, 210.0));
            assert_eq!(to.x, if corner.left() { from.x } else { from.x - 60.0 });
            assert_eq!(to.y, if corner.top() { from.y } else { from.y - 60.0 });
            assert_eq!(
                at(
                    &Places::default(),
                    MONITOR,
                    "clock",
                    Some(kept(to)),
                    from,
                    OUTPUT
                ),
                to
            );
        }
    }

    #[test]
    fn resize_clears_the_island_and_escape_ignores_motion_until_release() {
        let mut places = Places::default();
        let from = boxes(Corner::TopLeft)[0];
        let island = Rect {
            x: 500.0,
            y: 8.0,
            width: 300.0,
            height: 70.0,
        };
        let room = Room {
            resize: Some((Corner::TopLeft, from.height)),
            ..room(Some(island))
        };
        let pull = |places: &mut Places, x| {
            places.drag(MONITOR, "clock", from, None, room, Point { x, y: 190.0 })
        };
        pull(&mut places, 460.0);
        pull(&mut places, 550.0);
        let to = places.moving(MONITOR).unwrap().to;
        assert_eq!(to.width, WIDTH + 90.0);
        assert!(!over(to, island));
        places.cancel(MONITOR);
        pull(&mut places, 610.0);
        assert!(places.let_go(MONITOR).is_none());
        assert_eq!(at(&places, MONITOR, "clock", None, from, OUTPUT), from);
        pull(&mut places, 460.0);
        pull(&mut places, 550.0);
        assert_eq!(places.let_go(MONITOR).unwrap().2, kept(to));
    }

    // the Desk as it has always stood: the faces one under the other from the corner's top, the
    // whole the margin from the edges
    #[test]
    fn the_stack_is_where_it_has_always_been() {
        let down = boxes(Corner::BottomRight);

        assert_eq!(down[0].x, OUTPUT.0 - MARGIN - WIDTH);
        assert_eq!(down[0].y, OUTPUT.1 - MARGIN - 402.0);
        assert_eq!(down[1].y, down[0].y + 150.0);
        assert_eq!(down[4].y + down[4].height, OUTPUT.1 - MARGIN);

        let up = boxes(Corner::TopLeft);

        assert_eq!(up[0].x, MARGIN);
        assert_eq!(up[0].y, MARGIN);
        assert_eq!(up[4].y + up[4].height, MARGIN + 402.0);

        // an output too narrow for the margin keeps the box at it rather than off its edge
        assert_eq!(
            stack(Corner::BottomRight, &[1.0], (WIDTH, 800.0), WIDTH)[0].x,
            MARGIN
        );
    }

    // a face with no place stands in the stack; one with a place stands there, moved in only when it
    // would hang over an edge
    #[test]
    fn a_place_from_the_config_stands_where_it_says_and_no_further() {
        let places = Places::default();
        let stack = boxes(Corner::BottomRight)[0];

        assert_eq!(at(&places, MONITOR, "clock", None, stack, OUTPUT), stack);

        let placed = at(
            &places,
            MONITOR,
            "clock",
            Some(Spot::new(100, 200)),
            stack,
            OUTPUT,
        );

        assert_eq!((placed.x, placed.y), (100.0, 200.0));

        // the far corner of the output, part of it over the edge
        let kept = at(
            &places,
            MONITOR,
            "clock",
            Some(Spot::new(3000, 3000)),
            stack,
            OUTPUT,
        );

        assert_eq!(
            (kept.x, kept.y),
            (OUTPUT.0 - MARGIN - WIDTH, OUTPUT.1 - MARGIN - 150.0)
        );

        // and never nearer an edge than the margin
        let near = at(
            &places,
            MONITOR,
            "clock",
            Some(Spot::new(-40, -40)),
            stack,
            OUTPUT,
        );

        assert_eq!((near.x, near.y), (MARGIN, MARGIN));
    }

    // a box carried by the pointer's own move, kept whole on the output
    #[test]
    fn a_drag_carries_the_box_with_the_pointer_and_keeps_it_on_the_output() {
        let from = boxes(Corner::BottomRight)[0];

        let there = shifted(from, (-40.0, -30.0), OUTPUT);

        assert_eq!((there.x, there.y), (from.x - 40.0, from.y - 30.0));

        // past the output's own edges, the box stops with the margin still clear
        for (delta, at) in [
            ((-5000.0, -5000.0), (MARGIN, MARGIN)),
            (
                (5000.0, 5000.0),
                (OUTPUT.0 - MARGIN - WIDTH, OUTPUT.1 - MARGIN - 150.0),
            ),
        ] {
            let held = shifted(from, delta, OUTPUT);

            assert_eq!((held.x, held.y), at);
        }
    }

    // a drag draws its own place, and only its own: the other faces, the other outputs and a place
    // the config gives all stand where they say
    #[test]
    fn a_drags_place_is_drawn_until_the_config_gives_another() {
        let mut places = Places::default();
        let stack = boxes(Corner::BottomRight)[0];

        drag_to(&mut places, None, (700.0, 400.0));

        let dragged = at(&places, MONITOR, "clock", None, stack, OUTPUT);

        assert_eq!((dragged.x, dragged.y), (690.0, 390.0));

        assert_eq!(at(&places, OTHER, "clock", None, stack, OUTPUT), stack);
        assert_eq!(at(&places, MONITOR, "agenda", None, stack, OUTPUT), stack);

        // the config keeps another place, as the worker writing it does: the drag is no longer about
        // this face, and the config's place is drawn
        assert_eq!(
            at(
                &places,
                MONITOR,
                "clock",
                Some(Spot::new(60, 60)),
                stack,
                OUTPUT
            )
            .y,
            60.0
        );

        // Escape, or the window losing the keyboard, puts the face back
        places.back(MONITOR);

        assert_eq!(places.moving(MONITOR), None);
        assert_eq!(at(&places, MONITOR, "clock", None, stack, OUTPUT), stack);
    }

    // a drag that would end over the Island stops against its nearest side; one that starts and
    // stays clear of it is not touched, and a place the config already gives stays where it says
    #[test]
    fn a_drag_keeps_out_of_the_islands_area() {
        let mut places = Places::default();
        let stack = boxes(Corner::BottomRight)[0];
        let island = Rect {
            x: 700.0,
            y: 8.0,
            width: 520.0,
            height: 60.0,
        };
        let hold = Point {
            x: stack.x + 10.0,
            y: stack.y + 10.0,
        };
        // the pointer carries the box's top left to here, which lies over the Island
        let under = Point { x: 800.0, y: 40.0 };

        places.drag(MONITOR, "clock", stack, None, room(Some(island)), hold);
        places.drag(MONITOR, "clock", stack, None, room(Some(island)), under);

        let dragged = at(&places, MONITOR, "clock", None, stack, OUTPUT);

        // the shortest way out is under the Island, its top against the Island's bottom
        assert_eq!((dragged.x, dragged.y), (790.0, island.bottom()));
        assert!(!over(dragged, island));

        // carried clear of it, the box stands where the pointer is
        places.drag(
            MONITOR,
            "clock",
            stack,
            None,
            room(Some(island)),
            Point { x: 400.0, y: 500.0 },
        );

        let free = at(&places, MONITOR, "clock", None, stack, OUTPUT);

        assert_eq!((free.x, free.y), (390.0, 490.0));

        // with no Island there, nor is there a side to keep out of
        assert_eq!(clear(dragged, None, OUTPUT), dragged);

        // a place the config gives is drawn as it is, even under the Island
        let placed = at(
            &Places::default(),
            MONITOR,
            "clock",
            Some(Spot::new(800, 50)),
            stack,
            OUTPUT,
        );

        assert_eq!((placed.x, placed.y), (800.0, 50.0));
    }

    // a release is only a place to keep when the pointer carried the face somewhere else
    #[test]
    fn a_place_is_kept_only_once_the_face_has_moved() {
        let mut places = Places::default();
        let stack = boxes(Corner::BottomRight)[0];

        // a press on the handle that moves nothing, as a click on it does
        places.drag(
            MONITOR,
            "clock",
            stack,
            None,
            room(None),
            Point {
                x: stack.x + 10.0,
                y: stack.y + 10.0,
            },
        );

        assert_eq!(
            kept(at(&places, MONITOR, "clock", None, stack, OUTPUT)),
            kept(stack)
        );

        drag_to(&mut places, None, (700.0, 400.0));

        let spot = kept(at(&places, MONITOR, "clock", None, stack, OUTPUT));

        assert_eq!(
            spot,
            Spot {
                x: 690,
                y: 390,
                size: Some((420, 150))
            }
        );
        assert_ne!(spot, kept(stack));
    }

    // each report carries the box by how far the handle says the pointer moved, never by where the
    // pointer stands in the box, and a press after a release takes hold where the face now stands
    #[test]
    fn a_move_carries_the_box_by_the_pointers_own_move() {
        let mut places = Places::default();
        let stack = boxes(Corner::BottomRight)[0];

        places.drag(
            MONITOR,
            "clock",
            stack,
            None,
            room(None),
            Point { x: 34.0, y: 10.0 },
        );
        places.drag(
            MONITOR,
            "clock",
            stack,
            None,
            room(None),
            Point { x: 22.0, y: 10.0 },
        );

        let first = at(&places, MONITOR, "clock", None, stack, OUTPUT);

        places.drag(
            MONITOR,
            "clock",
            stack,
            None,
            room(None),
            Point { x: 10.0, y: 10.0 },
        );

        let second = at(&places, MONITOR, "clock", None, stack, OUTPUT);

        assert_eq!((first.x, first.y), (stack.x - 12.0, stack.y));
        assert_eq!((second.x, second.y), (stack.x - 24.0, stack.y));

        // the face is let go where it stands; the next press takes hold of that box, not the press
        // before it, so nothing jumps back
        places.let_go(MONITOR);

        let drawn = at(&places, MONITOR, "clock", None, stack, OUTPUT);

        places.drag(
            MONITOR,
            "clock",
            drawn,
            None,
            room(None),
            Point { x: 5.0, y: 5.0 },
        );

        assert_eq!(at(&places, MONITOR, "clock", None, stack, OUTPUT), drawn);
    }

    // a handle sits at the face's inner edge, inside its box, on the side the face draws nothing
    #[test]
    fn the_handle_is_inside_the_box_away_from_the_corner() {
        let down = boxes(Corner::BottomRight)[0];
        let at = handle(down, Corner::BottomRight);

        assert_eq!((at.x, at.width), (down.x, HANDLE));
        assert!(at.y > down.y && at.y + at.height < down.y + down.height);

        let up = handle(down, Corner::TopLeft);

        assert_eq!(up.x + up.width, down.x + WIDTH);
        assert_eq!(up.width, HANDLE);
    }
}
