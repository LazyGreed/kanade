//! The Dock's row as it draws: the icons' spans and scales under the pointer, the plate they sit
//! on, and the slot each icon is drawn in.

use super::pointer::*;
use super::*;

pub(super) fn running_length(item: &Item) -> f32 {
    let base = if item.windows.iter().any(|w| w.focused) {
        FOCUSED_DOT
    } else {
        DOT
    };
    base + if item.windows.len() > 1 { DOT } else { 0.0 }
}

/*
 * a running app's dot, `DOT` across and wider while one of its windows has the focus, the warning
 * colour while one asks for attention; none for an app with no window. The unmerged row places it
 * under its icon, a Fold at rest in the Island's body, both by this one rule
 */
pub(super) fn dot(
    item: &Item,
    axes: Axes,
    roles: &ThemeRoles,
    indicator: design::Indicator,
    length: f32,
) -> Option<(f32, f32, Color)> {
    if item.windows.is_empty() {
        return None;
    }

    let focused = item.windows.iter().any(|window| window.focused);
    let urgent = item.windows.iter().any(|window| window.urgent);

    let color = if urgent {
        theme::signals().warning
    } else if focused {
        roles.on_surface
    } else {
        roles.on_surface_variant
    };

    let length = match indicator {
        design::Indicator::Adaptive => length,
        design::Indicator::Dot => DOT,
        design::Indicator::Bar => length + DOT * 2.0,
    };
    let (width, height) = axes.size(length, DOT);

    Some((width, height, color))
}

// a pinned slot's place in the row, and the drag moving one along it
#[derive(Clone, Copy)]
pub(super) struct Pins<'a> {
    // where the pin stands among the pins, and how many there are
    pub(super) from: usize,
    pub(super) pinned: usize,

    // the distance between two pinned slots at rest, which a moved one parts by
    pub(super) pitch: f32,

    // the drag in progress, if one is
    pub(super) drag: Option<&'a Drag>,
    pub(super) motion: Mode,
}

// how a slot draws where the Dock is: its theme, whether it takes input, and icon lift/bounce
#[derive(Clone, Copy)]
pub(super) struct Look<'a> {
    pub(super) roles: &'a ThemeRoles,
    pub(super) live: bool,
    pub(super) takes_drops: bool,
    pub(super) appearance: feedback::Appearance,
    pub(super) design: design::Design,
    pub(super) lift: f32,
    pub(super) bounce: f32,
}

// The separator owns the gaps on either side, never the neighboring icons.
fn shelf_area(line: Rect, gap: f32) -> Rect {
    Rect {
        x: line.x - gap,
        width: line.width + 2.0 * gap,
        ..line
    }
}

pub(super) fn divider(
    axes: Axes,
    size: Size,
    bounds: Rect,
    separator: design::Separator,
    monitor: Option<&str>,
    roles: &ThemeRoles,
) -> Option<Rectangle> {
    let height = separator.height(size.icon)?;
    let (w, h) = axes.size(DIVIDER, height);
    let line = Rectangle::new()
        .width(w)
        .height(h)
        .radius(DIVIDER / 2.0)
        .fill(theme::faded(roles.outline, 0.65));
    let Some(monitor) = monitor else {
        let (x, y) = axes.size(bounds.x, bounds.y + ((size.icon - height) / 2.0).round());
        return Some(line.translate(x, y));
    };
    let area = axes.rect(shelf_area(bounds, size.gap));
    let monitor = monitor.to_owned();
    Some(
        Rectangle::new()
            .width(area.width)
            .height(area.height)
            .translate(area.x, area.y)
            .align_child(Center, Center)
            .identity("dock-files-separator")
            .on_drop(move |paths| crate::surfaces::files::stage_from_dock(&monitor, paths))
            .child(line),
    )
}

// an item's icon, `side` across, its dot between it and the edge while it runs, and its click
pub(super) fn slot(
    item: &Item,
    side: f32,
    far: bool,
    axes: Axes,
    look: Look<'_>,
    target: ContextTarget,
    pins: Option<Pins<'_>>,
) -> Rectangle {
    let Look {
        roles,
        live,
        takes_drops,
        appearance,
        design,
        lift,
        bounce,
    } = look;
    let lift = lift + bounce;
    let styled = design.icons != design::Treatment::Original;
    let icon: Box<dyn Widget> =
        if lift > 0.0 || styled || appearance.scale != 1.0 || appearance.opacity != 1.0 {
            let delta = if far { -lift } else { lift };
            let (dx, dy) = if axes.sideways {
                (delta, 0.0)
            } else {
                (0.0, delta)
            };
            let face = side * appearance.scale * (1.0 - 0.08 * bounce / LAUNCH_BOUNCE_HEIGHT);
            let mut image = mark(&item.app, if styled { face * 0.76 } else { face }, roles);
            if styled {
                let radius = if design.icons == design::Treatment::Circle {
                    face / 2.0
                } else {
                    face * 0.24
                };
                image = Box::new(
                    Rectangle::new()
                        .width(face)
                        .height(face)
                        .radius(radius)
                        .fill(roles.surface_container_high)
                        .align_child(Center, Center)
                        .child(image),
                );
            }
            Box::new(
                Rectangle::new()
                    .width(side)
                    .height(side)
                    .align_child(Center, Center)
                    .translate(dx, dy)
                    .opacity(appearance.opacity)
                    .child(image),
            )
        } else {
            mark(&item.app, side, roles)
        };
    let mut column: Vec<Box<dyn Widget>> = vec![icon];

    if !appearance.leaving
        && let Some((width, height, color)) =
            dot(item, axes, roles, design.indicator, appearance.length)
    {
        let dot = Rectangle::new()
            .width(width)
            .height(height)
            .radius(DOT / 2.0)
            .fill(color);

        if far {
            column.push(Box::new(dot));
        } else {
            column.insert(0, Box::new(dot));
        }
    }

    let press = press(item);
    let fresh = new_instance(item);

    let (width, height) = axes.size(side, side + DOT_ROOM);
    let (hit_width, hit_height) = axes.size(side, side + DOT_ROOM + look.lift);
    // by the app, as the icons before it come and go with the apps that open and close
    let identity = match (&item.app, item.windows.first()) {
        _ if item.missing() => (3, item.pin.as_deref(), None),
        (App::Desktop(entry), _) => (0, Some(entry.id.as_str()), None),
        (App::Unmatched(app_id), _) if app_id.is_some() => (1, app_id.as_deref(), None),
        // a window with no app id is an item of its own
        (App::Unmatched(_), window) => (2, None, window.map(|window| window.id)),
    };

    // A changed Exec invalidates a pending drop even when the desktop ID stays the same.
    let slot = Rectangle::new()
        .width(hit_width)
        .height(hit_height)
        .identity((
            identity,
            desktop(&item.app).and_then(|entry| entry.launch.as_ref()),
        ));

    // the dot `BELOW` off the edge, the icon past it
    let (near, away) = if far { (BELOW, 0.0) } else { (0.0, BELOW) };
    let slot = match (axes.sideways, far) {
        (false, true) => slot.align_child(Center, Start),
        (false, false) => slot.align_child(Center, End),
        (true, true) => slot.align_child(Start, Center),
        (true, false) => slot.align_child(End, Center),
    };
    let padding = if axes.sideways {
        Padding {
            left: away,
            right: near,
            ..Padding::default()
        }
    } else {
        Padding {
            top: away,
            bottom: near,
            ..Padding::default()
        }
    };
    let pieces: Box<dyn Widget> = if axes.sideways {
        Box::new(Line::new(column).gap(BELOW).align(Center))
    } else {
        Box::new(Column::new(column).gap(BELOW).align(Center))
    };

    /*
     * dragged along the row, the icon and its dot move with the pointer while the slot that takes
     * the press stays where it is, so its hit area never follows the icon and the press is kept
     */
    let moved = pins
        .and_then(|pins| pins.drag.map(|drag| offset(pins.from, drag, pins.motion)))
        .unwrap_or(0.0);
    let step = axes.size(moved, if far { look.lift } else { 0.0 });

    let visual = Rectangle::new().width(width).height(height);
    let visual = match (axes.sideways, far) {
        (false, true) => visual.align_child(Center, Start),
        (false, false) => visual.align_child(Center, End),
        (true, true) => visual.align_child(Start, Center),
        (true, false) => visual.align_child(End, Center),
    };

    let visual = visual
        .translate(step.0, step.1)
        .padding(padding)
        .child(Stack::new(vec![pieces]));

    let slot = slot.align_child(Start, Start).child(visual);

    // one faded into the Island takes no click, which is the Island's
    if !live || appearance.leaving {
        return slot;
    }

    let context = item.clone();
    let hover_item = context.clone();
    let hover_target = target.clone();
    let monitor = target.monitor.clone();
    // a drag that moved ends in a click on the slot it started on, which launches nothing
    let movable = item.pin.is_some() && pins.is_some();

    let slot = slot
        .cursor(Cursor::Pointer)
        .semantics(|| {
            let app = Semantics::new(Role::Item, "app")
                .selected(context.windows.iter().any(|window| window.focused));

            match &context.app {
                App::Desktop(entry) => app.label(entry.name.as_str()),
                App::Unmatched(Some(app_id)) => app.label(app_id.as_str()),
                App::Unmatched(None) => app,
            }
        })
        .on_click(move |button| {
            if button == Button::Left && movable && took_drag() {
                return;
            }

            match button {
                Button::Left => {
                    if let Some(press) = press.clone() {
                        if matches!(press, Press::Launch(_)) {
                            trigger_bounce(&context);
                        }
                        carry_out(press);
                    }
                }
                Button::Right => {
                    context_menu::open(&target.monitor, &context, target.at, target.edge)
                }
                Button::Middle => {
                    if let Some(press) = fresh.clone() {
                        trigger_bounce(&context);
                        carry_out(press);
                    }
                }
            }
        })
        .on_hover(move |inside| {
            if inside {
                context_menu::show_tooltip(
                    &hover_target.monitor,
                    &hover_item,
                    hover_target.at,
                    hover_target.edge,
                );
                context_menu::preview(
                    &hover_target.monitor,
                    &hover_item,
                    hover_target.at,
                    hover_target.edge,
                );
            } else {
                context_menu::hide_tooltip(&hover_target.monitor);
                context_menu::leave_icon();
            }
        });

    /*
     * only a pinned icon drags along the row: a running app that is not pinned stays where it is,
     * as its place is not in `dock.pinned`
     */
    let slot = match (item.pin.clone(), pins) {
        (Some(pin), Some(pins)) => {
            let (from, pinned, pitch) = (pins.from, pins.pinned, pins.pitch);
            let end_monitor = monitor.clone();
            let end_pin = pin.clone();

            slot.on_drag(move |point| {
                dragged(
                    &monitor,
                    &pin,
                    from,
                    pinned,
                    pitch,
                    axes.along(point.x, point.y),
                );
            })
            .on_drag_end(move |released| drag_end(&end_monitor, &end_pin, released))
        }
        _ => slot,
    };

    // A partly folded icon can overlap another target while the file offer is in flight.
    if !takes_drops {
        return slot;
    }

    match desktop(&item.app)
        .and_then(|entry| entry.launch.clone())
        .filter(Launch::takes_files)
    {
        Some(launch) => {
            let drop_item = item.clone();
            slot.on_drop(move |files| {
                trigger_bounce(&drop_item);
                carry_out(Press::Open {
                    launch: launch.clone(),
                    files,
                })
            })
        }
        None => slot,
    }
}

// the app's icon, `side` across (Kanade's own windows, with no entry, show Kanade's), or its initial
// on the quiet tile; `?` with no name, as of a pin no entry has
pub(super) fn mark(app: &App, side: f32, roles: &ThemeRoles) -> Box<dyn Widget> {
    let own = match app {
        App::Unmatched(Some(app_id)) if app_id == "kanade" => icons::own_icon(),
        _ => None,
    };

    if let Some(path) = desktop(app)
        .and_then(|entry| entry.icon_file.clone())
        .or(own)
    {
        /*
         * decoded once, at twice the largest any icon grows to, crisp at scale 2, rather than anew
         * at each size it passes through
         */
        let pixels = (DockSize::Large.icon() * Magnify::Large.most() * 2.0) as u32;

        return Box::new(
            Rectangle::new()
                .width(side)
                .height(side)
                .fill(kanade_runtime::Image::contain(path).thumbnail(pixels, pixels)),
        );
    }

    let name = match app {
        App::Desktop(entry) => Some(entry.name.as_str()),
        App::Unmatched(app_id) => app_id.as_deref(),
    };

    let initial = name
        .and_then(|name| name.chars().next())
        .map_or_else(|| String::from("?"), |char| char.to_uppercase().collect());

    // in half pixels, so a growing tile sets its letter at few sizes rather than one per frame
    let side = (side * 2.0).round() / 2.0;

    Box::new(view::tile(
        None,
        &initial,
        side,
        radius::TILE * side / TILE_SIDE,
        roles,
    ))
}

// what the Dock's row holds, left to right
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Piece {
    Icon,

    // between the pinned and the other running apps; it never grows
    Divider,
}

// where a piece sits, from the strip's left edge
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Span {
    piece: Piece,
    pub(super) x: f32,
    pub(super) width: f32,
}

// the pieces laid out at their scales, and the strip around them
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Row {
    pub(super) spans: Vec<Span>,
    pub(super) width: f32,
}

pub(super) fn resting(pieces: &[Piece], size: Size) -> Row {
    let mut x = size.inset();
    let mut spans = Vec::with_capacity(pieces.len());
    for piece in pieces {
        if !spans.is_empty() {
            x += size.gap;
        }
        let width = match piece {
            Piece::Icon => size.icon,
            Piece::Divider => DIVIDER,
        };
        spans.push(Span {
            piece: *piece,
            x,
            width,
        });
        x += width;
    }
    Row {
        spans,
        width: x + size.inset(),
    }
}

impl Row {
    // Reuse the same spans for every sample and settling pass. Each pass reads a
    // piece's old center before moving it to make room for its grown neighbors.
    pub(super) fn magnify(&mut self, rest: &Row, size: Size, along: Along, at: f32, extra: f32) {
        self.spans.clone_from(&rest.spans);
        self.width = rest.width;
        if extra == 0.0 || self.spans.is_empty() {
            return;
        }

        // Integrate across one icon, normalized to peak at one.
        let rise = |offset: f32| {
            let u = (offset / size.reach).clamp(-1.0, 1.0);
            size.curve.integral(u)
        };
        let half = size.icon / 2.0;
        let peak = 2.0 * rise(half);
        let width_at = |center: f32| {
            let near = (rise(center + half) - rise(center - half)) / peak;
            size.icon * (1.0 + extra * near.clamp(0.0, 1.0))
        };

        if along != Along::Center {
            // From a fixed edge the near side of each icon is already known.
            // Only its own half-width feeds back into its distance to the cursor.
            let reverse = along == Along::Right;
            let pointer = if reverse { rest.width - at } else { at };
            let mut x = size.inset();
            for i in 0..self.spans.len() {
                let index = if reverse { self.spans.len() - 1 - i } else { i };
                let span = &mut self.spans[index];
                span.x = x;
                if span.piece == Piece::Icon {
                    for _ in 0..SETTLE_ROUNDS {
                        let width = width_at(x + span.width / 2.0 - pointer);
                        if width == span.width {
                            break;
                        }
                        span.width = width;
                    }
                }
                x += span.width + size.gap;
            }
            self.width = x - size.gap + size.inset();
            if reverse {
                for span in &mut self.spans {
                    span.x = self.width - span.x - span.width;
                }
            }
            return;
        }

        for _ in 0..SETTLE_ROUNDS {
            let pointer = follow(rest, self, at);
            let mut x = size.inset();
            for span in &mut self.spans {
                if span.piece == Piece::Icon {
                    span.width = width_at(span.x + span.width / 2.0 - pointer);
                }
                span.x = x;
                x += span.width + size.gap;
            }
            self.width = x - size.gap + size.inset();
        }
    }

    pub(super) fn grown(&self, size: Size, along: Along, at: f32, extra: f32) -> Row {
        let mut row = Row {
            spans: Vec::new(),
            width: 0.0,
        };
        row.magnify(self, size, along, at, extra);
        row
    }

    pub(super) fn tallest(&self, size: Size) -> f32 {
        self.spans
            .iter()
            .map(|span| span.width / size.icon)
            .fold(1.0, f32::max)
    }
}

/*
 * where `at`, a point along the row at rest, lands in the grown row: as far through the same piece,
 * or the same gap or inset, so what was under the pointer still is
 */
pub(super) fn follow(rest: &Row, grown: &Row, at: f32) -> f32 {
    let at = at.clamp(0.0, rest.width);
    for (from, to) in rest.spans.iter().zip(&grown.spans) {
        // Gaps and insets translate without stretching.
        if at <= from.x {
            return to.x + (at - from.x);
        }
        if at <= from.x + from.width {
            return to.x + (at - from.x) / from.width * to.width;
        }
    }
    grown.width + (at - rest.width)
}

pub(super) fn hold_cursor(rest: &Row, grown: &Row, left: f32, target: f32) -> (f32, f32) {
    let anchor = (target - left).clamp(0.0, rest.width);
    (left + anchor, follow(rest, grown, anchor))
}

/*
 * the Dock laid out along its edge as `x` and off it as `y`, as on the top or bottom; on a side
 * edge each turned a quarter, so its row runs down the edge
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Axes {
    pub(super) sideways: bool,
}

impl Axes {
    pub(super) fn of(anchor: Anchor) -> Self {
        Self {
            sideways: anchor.sideways(),
        }
    }

    // a size `along` its edge and `across` it, as a width and a height
    pub(super) fn size(self, along: f32, across: f32) -> (f32, f32) {
        if self.sideways {
            (across, along)
        } else {
            (along, across)
        }
    }

    // a rect laid out along the edge as `x`, as it stands in the window
    pub(super) fn rect(self, rect: Rect) -> Rect {
        if self.sideways {
            Rect {
                x: rect.y,
                y: rect.x,
                width: rect.height,
                height: rect.width,
            }
        } else {
            rect
        }
    }

    // of a point or size in the window, the part along the edge
    pub(super) fn along(self, x: f32, y: f32) -> f32 {
        if self.sideways { y } else { x }
    }
}

// how wide the row is at its widest, with the pointer on a piece's middle or between two
pub(super) fn widest(row: &Row, size: Size, most: f32) -> f32 {
    if most == 1.0 {
        return row.width;
    }
    let mut grown = row.clone();
    let middles = row.spans.iter().map(|span| span.x + span.width / 2.0);
    let gaps = row.spans.iter().map(|span| span.x - size.gap / 2.0);
    middles
        .chain(gaps)
        .chain([row.width - size.inset() + size.gap / 2.0])
        .map(|at| {
            grown.magnify(row, size, Along::Center, at, most - 1.0);
            grown.width
        })
        .fold(row.width, f32::max)
}

#[test]
fn shelf_drop_fits_between_icons_even_when_magnified() {
    let size = Size::of(DockSize::Medium);
    let rest = resting(&[Piece::Icon, Piece::Divider, Piece::Icon], size);
    for row in [
        &rest,
        &rest.grown(size, Along::Center, rest.width / 2.0, 1.0),
    ] {
        let line = row.spans[1];
        let area = shelf_area(
            Rect {
                x: line.x,
                y: 0.0,
                width: line.width,
                height: size.icon,
            },
            size.gap,
        );
        assert!((area.x - row.spans[0].x - row.spans[0].width).abs() < 0.001);
        assert!((area.right() - row.spans[2].x).abs() < 0.001);
    }
}

#[test]
fn edge_wave_displaces_neighbors_continuously_and_reuses_storage() {
    use Piece::{Divider, Icon};
    let size = Size::of(DockSize::Medium);
    let rest = resting(&[Icon, Icon, Divider, Icon, Icon], size);
    let mut row = rest.clone();
    let storage = row.spans.as_ptr();
    let center = size.inset() + size.icon;
    row.magnify(&rest, size, Along::Left, center, 1.0);
    assert!((row.spans[0].width - 2.0 * size.icon).abs() < 0.001);
    assert!((row.spans[1].x - rest.spans[1].x - size.icon).abs() < 0.001);
    let mut previous = row.clone();
    for step in 1..=400 {
        let at = center + step as f32 * 0.25;
        row.magnify(&rest, size, Along::Left, at, 1.0);
        assert_eq!(storage, row.spans.as_ptr());
        assert_eq!(row.spans[2].width, DIVIDER);
        for pair in row.spans.windows(2) {
            assert!((pair[1].x - pair[0].x - pair[0].width - size.gap).abs() < 0.001);
        }
        let right = rest.grown(size, Along::Right, rest.width - at, 1.0);
        for ((span, last), mirror) in row
            .spans
            .iter()
            .zip(&previous.spans)
            .zip(right.spans.iter().rev())
        {
            assert!((span.x - last.x).abs() < 0.5);
            assert!((span.width - mirror.width).abs() < 0.001);
            assert!((span.x + mirror.x + mirror.width - row.width).abs() < 0.001);
        }
        previous.spans.clone_from(&row.spans);
    }
}

// the Dock's window: as wide as the row at its widest, as tall as its icons at their largest
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Canvas {
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) widest: f32,
}

impl Canvas {
    pub(super) fn of(row: &Row, size: Size, most: f32) -> Self {
        let rest = row.width;
        let widest = widest(row, size, most);

        Self {
            widest,
            // room for it to grow to either side while centered under the pointer
            width: (rest + 2.0 * (widest - rest)).ceil(),
            height: (EDGE_GAP + size.body() + size.icon * (most - 1.0) + BOUNCE).ceil(),
        }
    }

    /*
     * where a row `width` wide starts: against the window's side, or centered; while `held`, the
     * pointer's x and the point of the row it is on, which then stays under it
     */
    pub(super) fn left(self, along: Along, width: f32, held: Option<(f32, f32)>) -> f32 {
        match along {
            Along::Left => 0.0,
            Along::Right => self.width - width,
            Along::Center => held
                .map_or((self.width - width) / 2.0, |(x, on)| x - on)
                .clamp(0.0, (self.width - width).max(0.0)),
        }
    }
}
