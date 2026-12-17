//! Workspace overview grouped by monitor, focused monitor first. Each strip shows
//! columns, each column its windows stacked, widths and heights from the compositor. A viewport
//! frame marks what the monitor shows of the active workspace's strip; off-screen columns dim.
//! Clicking a tile focuses that window and collapses the island; arrows move a 2D ring across
//! columns and stacked tiles. Type to filter, Enter to focus, or Ctrl+M to choose a destination.

mod drag;
mod reorder;
mod zoom;

use drag::Interaction;
use kanade_runtime::service::{self, Service};
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Image, ImageState, Key, Monitors, Padding, Parent, Rectangle, Reveal, Row,
    ScrollArea, Stack, Start, Text, Widget, children,
};

use super::pad::{self, Focus};
use super::{Outline, on_left};
use crate::icon::Icon;
use crate::island::geometry::DEFAULT_LARGEST;
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::sources::compositor::{self, Compositor};
use crate::sources::icons;
use crate::sources::niri::{self, Niri, StripWindow, WorkspaceInfo};
use crate::sources::umbriel::{self, Umbriel};
use crate::theme::space::INSET;
use crate::theme::{self, radius};
use crate::view;

#[derive(Default)]
struct Seen {
    stream: Option<drag::Stream>,
    focused_output: Option<String>,
    workspaces: Vec<WorkspaceInfo>,
    trailing_empty: Vec<u64>,
    windows: Vec<StripWindow>,
}

fn seen() -> Seen {
    match compositor::active() {
        Compositor::None if compositor::workspace_backend().is_none() => Seen::default(),
        Compositor::Umbriel => {
            let source = Umbriel::read();
            if !source.connected {
                return Seen::default();
            }
            Seen {
                stream: Some(drag::Stream::Umbriel {
                    active: source.drag_window(),
                    close: source.addressed_close,
                }),
                trailing_empty: source.seen.trailing_empty.clone(),
                focused_output: source.seen.focused_output.clone(),
                workspaces: source.seen.workspaces.clone(),
                windows: source.seen.windows.clone(),
            }
        }
        backend @ (Compositor::Niri | Compositor::None) => {
            let source = Niri::read();
            if !source.is_connected() {
                return Seen::default();
            }
            Seen {
                stream: Some(if backend == Compositor::Niri {
                    drag::Stream::Niri(source.stream_id)
                } else {
                    drag::Stream::WorkspaceOnly(source.stream_id)
                }),
                trailing_empty: Vec::new(),
                focused_output: source.seen.focused_output.clone(),
                workspaces: source.seen.workspaces.clone(),
                windows: source.seen.windows.clone(),
            }
        }
    }
}

#[derive(Default, Clone)]
struct Filter {
    visit: u64,
    query: String,
    picker: Option<drag::Source>,
    notice: Option<&'static str>,
    stream: Option<drag::Stream>,
}

fn notice(visit: u64, message: &'static str) {
    if IslandService::read().visit() == visit {
        let mut filter = Filter::write();
        if filter.visit != visit {
            *filter = Filter {
                visit,
                ..Filter::default()
            };
        }
        filter.notice = Some(message);
    }
}

fn finish_pick(source: drag::Source, destination: Option<u64>) {
    let visit = IslandService::read().visit();
    let mut filter = Filter::write();
    if filter.visit != visit || filter.picker != Some(source) {
        return;
    }
    filter.picker = None;
    drop(filter);
    *Focus::<At>::write() = Focus {
        ring: super::ring::Ring::start(visit, true).onto(source.original()),
    };
    if let Some(workspace) = destination {
        source.send_to(workspace);
    }
}

impl Service for Filter {
    fn new() -> Self {
        Self::default()
    }
}

impl Filter {
    fn current(visit: u64) -> Self {
        let filter = Self::read();
        if filter.visit == visit {
            filter.clone()
        } else {
            Self {
                visit,
                ..Self::default()
            }
        }
    }

    fn edit(&mut self, key: Key) -> bool {
        match key {
            Key::Character(c) if !c.is_control() => self.query.push(c),
            Key::Space if !self.query.is_empty() => self.query.push(' '),
            Key::Backspace if !self.query.is_empty() => {
                self.query.pop();
            }
            Key::Escape if !self.query.is_empty() => self.query.clear(),
            _ => return false,
        }
        true
    }

    fn selection(&self, grid: &[Vec<(At, f32)>]) -> Focus<At> {
        let mut ring = super::ring::Ring::start(self.visit, true);
        ring.at = ring.target(grid, 0);
        Focus { ring }
    }

    fn apply(&self, seen: &mut Seen) {
        if self.query.is_empty() {
            return;
        }
        let query = self.query.to_lowercase();
        seen.windows.retain(|window| {
            window.title.to_lowercase().contains(&query)
                || window
                    .app_id
                    .as_ref()
                    .is_some_and(|app| app.to_lowercase().contains(&query))
        });
        seen.workspaces
            .retain(|ws| seen.windows.iter().any(|w| w.workspace_id == Some(ws.id)));
        // A partial layout offers window focus only, never workspace actions or drag targets.
        seen.stream = None;
    }
}

// the body's width, a list Surface's
const WIDTH: f32 = DEFAULT_LARGEST.width - 2.0 * INSET;

// a workspace's header, the strip under it, and the gaps between workspaces and columns
const HEADER: f32 = 22.0;
const STRIP: f32 = 96.0;
const WORKSPACE_GAP: f32 = 14.0;
const COLUMN_GAP: f32 = 6.0;
const TILE_INSET: f32 = 6.0;
const TILE_GAP: f32 = 6.0;

fn columns(workspaces: usize) -> usize {
    if workspaces >= 3 { 2 } else { 1 }
}

fn list_height(workspaces: usize, strip_height: f32) -> f32 {
    let workspaces = workspaces.div_ceil(columns(workspaces));
    workspaces as f32 * (HEADER + strip_height)
        + workspaces.saturating_sub(1) as f32 * WORKSPACE_GAP
}

fn height_for(workspaces: usize, strip_height: f32) -> f32 {
    let room = DEFAULT_LARGEST.height - 2.0 * INSET;
    let content = if workspaces == 0 {
        HEADER
    } else {
        zoom::BAR + COLUMN_GAP + list_height(workspaces, strip_height)
    };
    2.0 * INSET + content.min(room)
}

/*
 * tells the island how tall the Strip asks to be. After each change of the compositor's windows or
 * workspaces, never from a view
 */
pub fn fit() {
    let _ordered = super::fitting();
    let visit = IslandService::read().visit();

    let mut seen = seen();
    let height = zoom::target_height();
    let fresh = height_for(seen.workspaces.len(), height);
    let filter = Filter::current(visit);
    filter.apply(&mut seen);
    let current = if seen.workspaces.is_empty() && !filter.query.is_empty() {
        height_for(0, height) + zoom::BAR + COLUMN_GAP
    } else {
        height_for(seen.workspaces.len(), height)
    };
    super::ask(Surface::Strip, fresh, Some((visit, current)));
}

// at start: the body follows the compositor's layout from now on
pub fn start() {
    service::watch::<Niri>(fit);
    service::watch::<Umbriel>(fit);
    fit();
}

// what a target the ring can be on
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum At {
    Window(u64),
    FocusWorkspace {
        workspace: u64,
        stream: u64,
    },
    MoveHere {
        workspace: u64,
        window: u64,
        from: u64,
    },
    Move {
        workspace: u64,
        target: u64,
        up: bool,
    },
}

impl Service for Focus<At> {
    fn new() -> Self {
        Focus::default()
    }

    fn listen() {}
}

fn strip_workspaces(seen: &Seen) -> Vec<WorkspaceInfo> {
    let mut workspaces = seen.workspaces.clone();
    workspaces.sort_by_key(|ws| {
        (
            ws.output != seen.focused_output,
            ws.output.clone(),
            ws.index,
            ws.id,
        )
    });

    workspaces
}

// the windows of one workspace, floating ones out, each within its column and row
fn windows_of<'a>(windows: &'a [StripWindow], workspace: &WorkspaceInfo) -> Vec<&'a StripWindow> {
    let mut mine: Vec<&StripWindow> = windows
        .iter()
        .filter(|window| window.workspace_id == Some(workspace.id) && !window.is_floating)
        .collect();

    mine.sort_by_key(|window| (window.col, window.row, window.id));

    mine
}

// Neither backend reports reliable floating positions. Give these windows their own row.
fn floating_of(windows: &[StripWindow], workspace: &WorkspaceInfo) -> Vec<u64> {
    windows
        .iter()
        .filter(|w| w.workspace_id == Some(workspace.id) && w.is_floating)
        .map(|w| w.id)
        .collect()
}

// one workspace's strip as the view lays it out: the columns in order, each with its tiles
#[derive(Debug, Clone, PartialEq)]
struct StripColumn {
    windows: Vec<u64>,
    col: Option<u64>,

    // the widest tile in the column, what niri says the column takes
    width: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
struct Strip {
    workspace: u64,
    columns: Vec<StripColumn>,
    floating: Vec<u64>,
}

// the strips of the workspaces given, in their order
fn strips(windows: &[StripWindow], workspaces: &[WorkspaceInfo]) -> Vec<Strip> {
    workspaces
        .iter()
        .map(|workspace| {
            let mut columns: Vec<StripColumn> = Vec::new();

            for window in windows_of(windows, workspace) {
                let open = columns
                    .last()
                    .is_some_and(|column| column.col == window.col);

                if open {
                    let column = columns.last_mut().expect("just checked");
                    column.windows.push(window.id);
                    column.width = match (column.width, window.tile_width) {
                        (Some(was), Some(now)) => Some(was.max(now)),
                        (was, now) => was.or(now),
                    };
                } else {
                    columns.push(StripColumn {
                        windows: vec![window.id],
                        col: window.col,
                        width: window.tile_width,
                    });
                }
            }

            Strip {
                workspace: workspace.id,
                columns,
                floating: floating_of(windows, workspace),
            }
        })
        .collect()
}

/*
 * the strip's viewport the monitor frames, as its left and right edge across the columns, in the
 * columns' own units from the strip's left: the frame is the monitor's width against the strip's
 * whole width, centered on the focused window's column, never past the strip's ends
 */
fn viewport(strip: &Strip, focused: Option<u64>, screen_width: f64) -> Option<(f32, f32)> {
    if strip.columns.is_empty() {
        return None;
    }

    let width_of = |column: &StripColumn| column.width.unwrap_or(1.0).max(1.0);

    let total: f64 = strip.columns.iter().map(width_of).sum();
    let end = total + strip.columns.len().saturating_sub(1) as f64 * COLUMN_GAP as f64;

    let at = strip
        .columns
        .iter()
        .position(|column| focused.is_some_and(|id| column.windows.contains(&id)))
        .unwrap_or(0);

    // the frame covers the monitor's share of the strip, at least the focused column
    let frame = screen_width.min(end).max(width_of(&strip.columns[at]));

    let left_of = |at: usize| -> f64 {
        strip.columns[..at].iter().map(width_of).sum::<f64>() + at as f64 * COLUMN_GAP as f64
    };

    // centered on the focused column, clamped so the frame never runs off either end
    let center = left_of(at) + width_of(&strip.columns[at]) / 2.0;
    let left = (center - frame / 2.0).clamp(0.0, (end - frame).max(0.0));

    Some((left as f32, (left + frame) as f32))
}

// where each column starts across, in pixels, beside the width it draws at
fn laid(strip: &Strip) -> Vec<(f32, f32, &StripColumn)> {
    let width_of = |column: &StripColumn| column.width.unwrap_or(1.0).max(1.0);

    let room = WIDTH - 2.0 * TILE_INSET;
    let total = strip.columns.iter().map(width_of).sum::<f64>()
        + strip.columns.len().saturating_sub(1) as f64 * COLUMN_GAP as f64;
    let scale = f64::from(room) / total.max(1.0);
    let mut across = 0.0;
    strip
        .columns
        .iter()
        .map(|column| {
            let left = across;
            let width = width_of(column);
            across += width + f64::from(COLUMN_GAP);
            ((left * scale) as f32, (width * scale) as f32, column)
        })
        .collect()
}

// the ring's grid: rows across workspaces and stacked tiles in columns
fn ring_grid(strips: &[Strip]) -> Vec<Vec<(At, f32)>> {
    let mut grid = Vec::new();

    for strip in strips {
        let columns = laid(strip);
        let max_depth = strip
            .columns
            .iter()
            .map(|c| c.windows.len())
            .max()
            .unwrap_or(0);

        for depth in 0..max_depth {
            let mut row = Vec::new();

            for &(across, width, column) in &columns {
                if let Some(&id) = column.windows.get(depth) {
                    let middle = (across + width / 2.0) / WIDTH;
                    row.push((At::Window(id), middle));
                }
            }

            if !row.is_empty() {
                grid.push(row);
            }
        }
        if !strip.floating.is_empty() {
            grid.push(
                strip
                    .floating
                    .iter()
                    .enumerate()
                    .map(|(i, &id)| {
                        (
                            At::Window(id),
                            (i as f32 + 0.5) / strip.floating.len() as f32,
                        )
                    })
                    .collect(),
            );
        }
    }

    grid
}

fn workspace_action(seen: &Seen, workspace: u64) -> Option<At> {
    if !seen.workspaces.iter().any(|ws| ws.id == workspace)
        || (!matches!(seen.stream, Some(drag::Stream::WorkspaceOnly(_)))
            && seen
                .windows
                .iter()
                .any(|w| w.workspace_id == Some(workspace)))
    {
        return None;
    }
    match seen.stream? {
        drag::Stream::Niri(stream) | drag::Stream::WorkspaceOnly(stream) => {
            Some(At::FocusWorkspace { workspace, stream })
        }
        drag::Stream::Umbriel { active, .. } => {
            let window = active?;
            let from = seen.windows.iter().find(|w| w.id == window)?.workspace_id?;
            Some(At::MoveHere {
                workspace,
                window,
                from,
            })
        }
    }
}

// Keep the first window selected by default. Header actions are reachable to its right,
// including on empty workspaces where there is no window to select.
fn navigation(seen: &Seen, strips: &[Strip], workspaces: &[WorkspaceInfo]) -> Vec<Vec<(At, f32)>> {
    let mut grid = Vec::new();
    let across = columns(strips.len());
    let mut start = 0;
    for (index, (strip, workspace)) in strips.iter().zip(workspaces).enumerate() {
        let slot = index % across;
        if slot == 0 {
            start = grid.len();
        }
        let mut rows = ring_grid(std::slice::from_ref(strip));
        if let Some(action) = workspace_action(seen, workspace.id) {
            if let Some(row) = rows.first_mut() {
                row.push((action, 1.05));
            } else {
                rows.push(vec![(action, 0.5)]);
            }
        }
        for at in reorder::moves(seen, workspace) {
            if rows.is_empty() {
                rows.push(Vec::new());
            }
            let x = if matches!(at, At::Move { up: true, .. }) {
                1.05
            } else {
                1.15
            };
            rows[0].push((at, x));
        }
        for (depth, row) in rows.into_iter().enumerate() {
            if grid.len() == start + depth {
                grid.push(Vec::new());
            }
            grid[start + depth].extend(
                row.into_iter()
                    .map(|(at, x)| (at, (slot as f32 * 1.2 + x) / across as f32)),
            );
        }
    }
    grid
}

// Reveal the whole workspace, including its header.
fn reveal_workspace(strips: &[Strip], ring: Option<At>, visit: u64) -> Option<(usize, u64)> {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let at = ring?;
    let index = strips.iter().position(|strip| match at {
        At::Move { workspace, .. }
        | At::FocusWorkspace { workspace, .. }
        | At::MoveHere { workspace, .. } => strip.workspace == workspace,
        At::Window(id) => {
            strip.floating.contains(&id)
                || strip
                    .columns
                    .iter()
                    .any(|column| column.windows.contains(&id))
        }
    })?;
    // ScrollArea honors each token once. A reordered workspace needs a new request even
    // when the same window remains selected, while a redraw should allow manual scrolling.
    let mut token = DefaultHasher::new();
    (visit, index, at).hash(&mut token);
    Some((index, token.finish()))
}

// the view's own read of the visit, so this never reads IslandService again
pub fn surface(open: bool, visit: u64, held: bool) -> Rectangle {
    let filter = Filter::current(visit);
    let mut seen = seen();
    let preview = seen.stream.filter(|_| open).map(|stream| (visit, stream));
    filter.apply(&mut seen);
    let workspaces = strip_workspaces(&seen);
    let strips = strips(&seen.windows, &workspaces);
    let grid = if let Some(source) = filter.picker {
        let destinations = source.destinations(&seen, &workspaces);
        seen.stream = None;
        destinations
    } else {
        navigation(&seen, &strips, &workspaces)
    };

    let ring = open
        .then(|| Focus::<At>::read().of(visit, held).ring(&grid))
        .flatten();

    let shape = view::largest();
    let region = || Semantics::new(Role::Region, "strip").label("Workspace overview");

    if strips.is_empty() && filter.query.is_empty() {
        return Rectangle::new()
            .width(shape.width)
            .height(shape.height)
            .padding(INSET)
            .align_child(Start, Start)
            .semantics(region)
            .child(
                Text::new("No workspaces available")
                    .size(theme::text::BODY)
                    .color(theme::island().on_surface_variant),
            );
    }

    let room = (shape.height - 2.0 * INSET - zoom::BAR - COLUMN_GAP).max(0.0);
    let (percent, strip_height) = zoom::sample();
    let reveal_visit = visit.rotate_left(32) ^ u64::from(strip_height.to_bits());
    let natural = list_height(workspaces.len(), strip_height);
    let reveal = if natural > room {
        reveal_workspace(&strips, ring, reveal_visit)
    } else {
        None
    };
    let mut interaction = Interaction::read(seen.stream.filter(|_| open).map(|stream| {
        use std::hash::{DefaultHasher, Hash, Hasher};
        // Changing row positions or revealing a keyboard selection cancels pointer capture.
        let mut layout = DefaultHasher::new();
        (room.to_bits(), strip_height.to_bits(), reveal).hash(&mut layout);
        for window in &seen.windows {
            (
                window.id,
                window.workspace_id,
                window.col,
                window.row,
                window.is_floating,
                window.tile_width.map(f64::to_bits),
                window.tile_height.map(f64::to_bits),
            )
                .hash(&mut layout);
        }
        let monitors = Monitors::read();
        for monitor in monitors.all() {
            (
                &monitor.name,
                monitor.width,
                monitor.height,
                monitors.origin(&monitor.name),
            )
                .hash(&mut layout);
        }
        for workspace in &workspaces {
            workspace.id.hash(&mut layout);
            workspace.output.hash(&mut layout);
        }
        drag::Session {
            visit,
            stream,
            layout: layout.finish(),
        }
    }));
    interaction.preview = preview;
    interaction.picker = filter.picker;
    let hint = if filter.picker.is_some() {
        if grid.is_empty() {
            interaction.preview = None;
        }
        if let Some(At::MoveHere { workspace, .. }) = ring {
            interaction.target = Some(workspace);
        }
        Some(if grid.is_empty() {
            "Move unavailable · Esc to cancel"
        } else {
            "↑ ↓ Workspace · Enter to move · Esc to cancel"
        })
    } else if let (Some(window), Some(drag::Stream::Umbriel { active, .. })) =
        (interaction.window, seen.stream)
        && active != Some(window)
    {
        Some("Close only")
    } else if interaction.window.is_some() {
        None
    } else {
        filter.notice
    };
    let across = columns(strips.len());
    let cell_width = (WIDTH - (across - 1) as f32 * WORKSPACE_GAP) / across as f32;
    let listed = Column::new(
        strips
            .chunks(across)
            .enumerate()
            .map(|(index, group)| -> Box<dyn Widget> {
                let cells = group
                    .iter()
                    .map(|strip| -> Box<dyn Widget> {
                        Box::new(workspace(
                            &seen,
                            strip,
                            ring,
                            interaction,
                            strip_height,
                            cell_width,
                        ))
                    })
                    .collect();
                let row = Row::new(cells).width(WIDTH).gap(WORKSPACE_GAP);
                match reveal {
                    Some((selected, token)) if selected / across == index => {
                        Box::new(Reveal::new(row, token))
                    }
                    _ => Box::new(row),
                }
            })
            .collect(),
    )
    .width(WIDTH)
    .gap(WORKSPACE_GAP);

    // workspaces past the room scroll inside the body
    let body: Box<dyn Widget> = if strips.is_empty() {
        Box::new(
            Text::new("No matching windows")
                .size(theme::text::BODY)
                .color(theme::island().on_surface_variant),
        )
    } else if natural > room {
        Box::new(
            ScrollArea::new(
                "strip workspaces",
                interaction.scroll_content(listed, natural),
            )
            .width(WIDTH)
            .height(room),
        )
    } else {
        Box::new(listed)
    };

    Rectangle::new()
        .width(shape.width)
        .height(shape.height)
        .padding(INSET)
        .align_child(Start, Start)
        .semantics(region)
        .child(
            Column::new(vec![
                Box::new(zoom::bar(percent, interaction, &filter.query, hint)),
                body,
            ])
            .gap(COLUMN_GAP)
            .width(WIDTH),
        )
}

// one workspace's header and strip
fn workspace(
    seen: &Seen,
    strip: &Strip,
    ring: Option<At>,
    interaction: Interaction,
    strip_height: f32,
    cell_width: f32,
) -> Rectangle {
    let roles = theme::island();
    let info = seen
        .workspaces
        .iter()
        .find(|workspace| workspace.id == strip.workspace);

    let targeted = interaction.target == Some(strip.workspace);
    let hint = if targeted {
        "Move here · "
    } else if interaction.destination.is_some_and(|id| {
        strip
            .columns
            .iter()
            .any(|column| column.windows.contains(&id))
    }) {
        interaction.hint.unwrap_or_default()
    } else {
        ""
    };
    let index = info.map_or(strip.workspace, |info| info.index as u64);
    let name = info
        .and_then(|info| info.name.clone())
        .unwrap_or_else(|| format!("Workspace {index}"));

    let output = info
        .and_then(|ws| ws.output.as_deref())
        .unwrap_or("Unassigned");
    let status = match info {
        Some(ws) if ws.is_focused => " · Focused",
        Some(ws) if ws.is_active => " · Active",
        _ => "",
    };
    let mut title_children = children![
        Text::new(format!("{hint}{name}{status} · {output}"))
            .size(theme::text::LABEL_SMALL)
            .color(match info {
                _ if targeted => roles.primary,
                Some(info) if info.is_focused => roles.primary,
                Some(info) if info.is_active => roles.on_surface,
                _ => roles.on_surface_variant,
            },)
            .weight(theme::text::SEMIBOLD)
            .elide(),
    ];

    if cell_width == WIDTH && !strip.floating.is_empty() {
        title_children.push(Box::new(
            Text::new(format!("{} floating", strip.floating.len()))
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface_variant),
        ));
    }

    if let (Some(info), Some((visit, _))) = (info, interaction.preview) {
        for at in reorder::moves(seen, info) {
            title_children.push(Box::new(reorder::button(at, ring, &name, seen, visit)));
        }
    }
    let header = Row::new(title_children)
        .width(cell_width)
        .height(HEADER)
        .align(Center)
        .gap(COLUMN_GAP);

    let header: Box<dyn Widget> = if matches!(seen.stream, Some(drag::Stream::WorkspaceOnly(_)))
        && let Some((visit, stream)) = interaction.preview
        && let Some(at) = workspace_action(seen, strip.workspace)
    {
        Box::new(
            Rectangle::new()
                .width(cell_width)
                .height(HEADER)
                .border_if(ring == Some(at))
                .cursor(kanade_runtime::Cursor::Pointer)
                .identity(("strip workspace", at))
                .semantics(|| {
                    Semantics::new(Role::Button, "strip_workspace").label("Focus workspace")
                })
                .on_click(on_left(move || click(at, visit, stream)))
                .child(header),
        )
    } else {
        Box::new(header)
    };
    let row = Rectangle::new()
        .width(cell_width)
        .height(HEADER + strip_height)
        .child(
            Column::new(vec![
                header,
                Box::new(strip_view(
                    seen,
                    strip,
                    ring,
                    interaction,
                    strip_height,
                    cell_width,
                )),
            ])
            .width(cell_width),
        );
    interaction.row(row, strip.workspace, &format!("{output} · {name}"))
}

fn moving_tiles<'a>(strip: &'a Strip, source: &'a u64, edge: Option<drag::Edge>) -> &'a [u64] {
    if matches!(edge, Some(drag::Edge::Left | drag::Edge::Right)) {
        return strip
            .columns
            .iter()
            .find(|column| column.windows.contains(source))
            .map_or(&[], |column| column.windows.as_slice());
    }
    std::slice::from_ref(source)
}

// the horizontal strip of one workspace: its columns and the viewport frame over the active one
fn strip_view(
    seen: &Seen,
    strip: &Strip,
    ring: Option<At>,
    interaction: Interaction,
    strip_height: f32,
    cell_width: f32,
) -> Stack {
    let roles = theme::island();
    let workspace = seen.workspaces.iter().find(|ws| ws.id == strip.workspace);
    let active = workspace.is_some_and(|ws| ws.is_active);
    let tiled_height = if strip.floating.is_empty() {
        strip_height
    } else {
        strip_height - strip_height / 3.0
    };

    let focused = seen
        .windows
        .iter()
        .find(|window| window.is_focused)
        .map(|window| window.id);

    let monitors = Monitors::read();
    let screen_width = workspace
        .and_then(|ws| ws.output.as_ref())
        .and_then(|output| monitors.all().iter().find(|m| &m.name == output))
        .map(|monitor| monitor.width as f64);

    let frame = screen_width
        .filter(|_| active && seen.stream.is_some())
        .and_then(|width| viewport(strip, focused, width));

    let width_of = |column: &StripColumn| column.width.unwrap_or(1.0).max(1.0);
    let unscaled_end: f64 = strip.columns.iter().map(width_of).sum::<f64>()
        + strip.columns.len().saturating_sub(1) as f64 * COLUMN_GAP as f64;

    // Keep all columns reachable at high zoom. Below 100% shrink both axes together.
    let horizontal = (strip_height / STRIP).min(1.0);
    let inner_width = (cell_width - 2.0 * TILE_INSET) * horizontal;
    let left_edge = (cell_width - inner_width) / 2.0;
    let mut laid_columns = laid(strip);
    let ratio = inner_width / (WIDTH - 2.0 * TILE_INSET);
    for (x, width, _) in &mut laid_columns {
        *x *= ratio;
        *width *= ratio;
    }
    let drawn_end = laid_columns
        .last()
        .map_or(0.0, |&(across, width, _)| across + width);

    let scale = if unscaled_end > 0.0 {
        drawn_end / unscaled_end as f32
    } else {
        1.0
    };

    let windows_by_id: std::collections::HashMap<u64, &StripWindow> =
        seen.windows.iter().map(|w| (w.id, w)).collect();

    let mut layers: Vec<Box<dyn Widget>> = Vec::new();
    let mut unscaled_left = 0.0;
    let mut guide = None;

    // the columns, each as wide as its share of the strip, dimmed where the monitor is not
    for (across, width, column) in laid_columns {
        let col_unscaled_width = width_of(column);
        let col_unscaled_right = unscaled_left + col_unscaled_width;

        let on_screen = frame.is_none_or(|(left, right)| {
            col_unscaled_right > f64::from(left) && unscaled_left < f64::from(right)
        });

        unscaled_left = col_unscaled_right + COLUMN_GAP as f64;

        let col_windows: Vec<&StripWindow> = column
            .windows
            .iter()
            .filter_map(|&id| windows_by_id.get(&id).copied())
            .collect();

        let count = col_windows.len();
        let inset = (width / 4.0).min(TILE_GAP / 2.0);
        let inner_height = tiled_height;
        let tile_gap = 3.0_f32.min(inner_height / (2 * count.max(1)) as f32);
        let mut top = 0.0;
        let total_th: f64 = col_windows
            .iter()
            .map(|w| w.tile_height.unwrap_or(1.0).max(1.0))
            .sum();

        let tiles: Vec<Box<dyn Widget>> = col_windows
            .iter()
            .map(|window| {
                let share = (window.tile_height.unwrap_or(1.0).max(1.0) / total_th.max(1.0)) as f32;
                let tile_h = inner_height * share;
                if interaction.destination == Some(window.id)
                    && let Some(edge) = interaction.edge
                {
                    use drag::Edge;
                    let x = left_edge + across;
                    let line = (2.0 + 2.0 * interaction.progress).min(width).min(tile_h);
                    guide = Some(match edge {
                        Edge::Left => (x, 0.0, line, tiled_height),
                        Edge::Right => (x + width - line, 0.0, line, tiled_height),
                        Edge::Top => (x, top, width, line),
                        Edge::Bottom => (x, top + tile_h - line, width, line),
                    });
                }
                top += tile_h;
                // The painted gap belongs to the nearest tile, so a pointer can
                // settle on a seam without losing its drop target.
                let visual = tile(
                    window,
                    ring == Some(At::Window(window.id)),
                    width - 2.0 * inset,
                    tile_h - tile_gap.min(tile_h / 2.0),
                    interaction,
                    false,
                );
                let hit = Rectangle::new()
                    .width(width)
                    .height(tile_h)
                    .align_child(Center, Center)
                    .child(visual);
                Box::new(interaction.tile(hit, window)) as Box<dyn Widget>
            })
            .collect();

        layers.push(Box::new(
            Rectangle::new()
                .width(width)
                .height(tiled_height)
                .radius(theme::panel_radius(radius::TILE))
                .fill(roles.surface_container)
                .align_child(Start, Start)
                .child(Column::new(tiles).width(Parent).height(Parent))
                .translate(left_edge + across, 0.0)
                .opacity(if on_screen { 1.0 } else { 0.55 }),
        ));
    }

    // the illuminated frame over what the monitor shows, active workspace only
    if let Some((left, right)) = frame {
        let frame_left = left * scale;
        let frame_width = (right - left) * scale;

        layers.push(Box::new(
            Rectangle::new()
                .width(frame_width)
                .height(tiled_height)
                .radius(theme::panel_radius(radius::TILE))
                .border(1.5, roles.primary)
                .fill(theme::faded(roles.primary, 0.06))
                .translate(left_edge + frame_left, 0.0),
        ));
    }

    if strip.columns.is_empty() && strip.floating.is_empty() {
        let action = workspace_action(seen, strip.workspace);
        let label = match action {
            _ if interaction.picker.is_some() => "Empty workspace",
            _ if interaction.target == Some(strip.workspace) => "Release to move here",
            Some(At::FocusWorkspace { .. }) => "Focus empty workspace",
            Some(At::MoveHere { .. }) => "Move focused window here",
            _ if matches!(
                seen.stream,
                Some(drag::Stream::Umbriel { active: None, .. })
            ) =>
            {
                "Focus a window in Umbriel to move it here"
            }
            _ => "Empty workspace",
        };
        let empty = Rectangle::new()
            .width(cell_width)
            .height(strip_height)
            .radius(theme::panel_radius(radius::TILE))
            .fill(roles.surface_container)
            .align_child(Center, Center)
            .child(
                Text::new(label)
                    .size(theme::text::LABEL_SMALL)
                    .color(roles.on_surface_variant),
            );
        let empty = if let (Some(at), Some((visit, stream))) = (action, interaction.preview) {
            empty
                .border_if(ring == Some(at))
                .cursor(kanade_runtime::Cursor::Pointer)
                .identity(("strip empty", at))
                .semantics(|| Semantics::new(Role::Button, "strip_empty").content(label))
                .on_click(on_left(move || click(at, visit, stream)))
        } else {
            empty
        };
        layers.push(Box::new(empty));
    }
    if !strip.floating.is_empty() {
        let slot = inner_width / strip.floating.len() as f32;
        let top = if strip.columns.is_empty() {
            0.0
        } else {
            tiled_height + 4.0
        };
        for (i, id) in strip.floating.iter().enumerate() {
            if let Some(window) = windows_by_id.get(id) {
                let width = slot - COLUMN_GAP.min(slot / 4.0);
                layers.push(Box::new(
                    interaction
                        .tile(
                            tile(
                                window,
                                ring == Some(At::Window(*id)),
                                width,
                                strip_height - top,
                                interaction,
                                false,
                            ),
                            window,
                        )
                        .translate(left_edge + i as f32 * slot, top),
                ));
            }
        }
    }
    if interaction.target == Some(strip.workspace) {
        layers.push(Box::new(
            Rectangle::new()
                .width(cell_width)
                .height(strip_height)
                .radius(theme::panel_radius(radius::TILE))
                .fill(theme::faded(roles.primary, 0.12))
                .border(2.0, roles.primary),
        ));
    }
    let destination = interaction.target == Some(strip.workspace) || guide.is_some();
    let source = match ring {
        Some(At::MoveHere {
            workspace, window, ..
        }) if interaction.picker.is_some() && workspace == strip.workspace => Some(window),
        _ => interaction.window,
    };
    if destination && let Some(source) = source {
        let (cx, cy) = guide.map_or((cell_width / 2.0, strip_height / 2.0), |(x, y, w, h)| {
            (x + w / 2.0, y + h / 2.0)
        });
        let w = cell_width.min(128.0) * (0.85 + 0.15 * interaction.progress);
        let moving = moving_tiles(strip, &source, interaction.edge);
        let h = if moving.len() > 1 {
            tiled_height
        } else {
            (strip_height * 0.8).min(80.0)
        };
        let x = (cx - w / 2.0).clamp(0.0, cell_width - w);
        let y = (cy - h / 2.0).clamp(0.0, strip_height - h);
        // Keep the original hit areas stable while showing the whole moving stack.
        let height = |window: &StripWindow| window.tile_height.unwrap_or(1.0).max(1.0);
        let windows = moving
            .iter()
            .filter_map(|id| windows_by_id.get(id).copied());
        let total: f64 = windows.clone().map(height).sum();
        let mut top = y;
        for window in windows {
            let slot = h * (height(window) / total) as f32;
            let gap = if moving.len() > 1 {
                3.0_f32.min(slot / 2.0)
            } else {
                0.0
            };
            layers.push(Box::new(
                tile(window, false, w, slot - gap, interaction, true)
                    .opacity(0.70 + 0.24 * interaction.progress)
                    .translate(x, top + gap / 2.0),
            ));
            top += slot;
        }
    }
    if let Some((x, y, w, h)) = guide {
        layers.push(Box::new(
            Rectangle::new()
                .width(w)
                .height(h)
                .fill(roles.primary)
                .translate(x, y),
        ));
    }
    Stack::new(layers).width(cell_width).height(strip_height)
}

// a window's tile: its app's icon beside its title, on a card the ring can sit on
fn tile(
    window: &StripWindow,
    ring: bool,
    width: f32,
    height: f32,
    interaction: Interaction,
    ghost: bool,
) -> Rectangle {
    let roles = theme::island();
    let focused = window.is_focused;

    let (icon, label) = match &window.app_id {
        Some(app_id) => (icons::find(app_id, None), app_id.clone()),
        None => (None, String::from("(no app)")),
    };

    let title = if window.title.is_empty() {
        label
    } else {
        window.title.clone()
    };

    let preview = interaction
        .preview
        .map(|(visit, _)| visit)
        .filter(|_| width >= 24.0 && height >= 18.0)
        .and_then(|visit| {
            crate::sources::windows::Windows::overview_preview(
                window.id,
                visit,
                ghost
                    || focused
                    || ring
                    || interaction.window == Some(window.id)
                    || interaction.destination == Some(window.id),
            )
        });
    let inset = TILE_INSET.min(width / 4.0);
    let size = if preview.is_none() && height >= 40.0 && width >= 48.0 {
        28.0
    } else {
        16.0_f32.min(width - 2.0 * inset).min(height)
    };
    let mark = match &icon {
        Some(path) => {
            let picture = Image::contain(path).thumbnail(48, 48);

            match picture.state() {
                ImageState::Ready => Rectangle::new().width(size).height(size).fill(picture),
                _ => Icon::Columns.on(size, roles.on_surface_variant),
            }
        }
        None => Icon::Columns.on(size, roles.on_surface_variant),
    };

    let mut row_children = children![
        mark,
        Text::new(&title)
            .size(theme::text::LABEL_SMALL)
            .color(roles.on_surface)
            .weight(if focused {
                theme::text::SEMIBOLD
            } else {
                theme::text::MEDIUM
            })
            .elide(),
    ];

    if window.is_urgent {
        row_children.push(Box::new(
            Rectangle::new()
                .width(6.0)
                .height(6.0)
                .radius(3.0)
                .fill(theme::signals().warning),
        ));
    }

    // the ring shows over whatever else the tile says of itself, fill kept under it
    let card = Rectangle::new()
        .width(width)
        .height(height)
        .radius(theme::panel_radius(radius::TILE))
        .fill(if focused {
            theme::mix(roles.surface_container_high, roles.primary, 0.10)
        } else {
            roles.surface_container_high
        })
        .padding(Padding {
            top: 0.0,
            right: inset,
            bottom: 0.0,
            left: inset,
        })
        .align_child(Start, Center);
    let card = if ghost {
        card
    } else {
        card.semantics(|| {
            Semantics::new(
                if interaction.picker.is_some() {
                    Role::Region
                } else {
                    Role::Button
                },
                "strip_tile",
            )
            .content(&title)
            .focused(ring)
        })
    };
    let card = if size >= 10.0 {
        if width < 70.0 || height < 16.0 {
            row_children.truncate(1);
        }
        let caption = Row::new(row_children).gap(TILE_GAP).align(Center);
        if let Some(image) = preview {
            let caption_height = if height >= 48.0 && width >= 70.0 {
                20.0
            } else {
                0.0
            };
            let picture = Rectangle::new()
                .width(Parent)
                .height(height - caption_height - 4.0)
                .fill(image);
            if caption_height > 0.0 {
                card.child(
                    Column::new(children![picture, caption.height(caption_height)]).width(Parent),
                )
            } else {
                card.child(picture)
            }
        } else {
            card.child(caption)
        }
    } else {
        card
    };

    if ghost {
        card.border(2.0, roles.primary)
    } else if interaction.window == Some(window.id) {
        card.border(2.0, roles.primary).opacity(0.65)
    } else if interaction.destination == Some(window.id) {
        card.border(2.0, roles.primary)
    } else if ring {
        card.border_if(true)
    } else if focused {
        card.border(1.0, roles.primary)
    } else if window.is_urgent {
        card.border(1.0, theme::signals().warning)
    } else {
        card
    }
}

fn activate_workspace(action: At, monitor: Option<&str>) {
    let workspace = match action {
        At::FocusWorkspace { workspace, .. } | At::MoveHere { workspace, .. } => workspace,
        _ => return,
    };
    if crate::lock::holds() || workspace_action(&seen(), workspace) != Some(action) {
        return;
    }
    let visit = IslandService::read().visit();
    if matches!(action, At::FocusWorkspace { .. }) {
        close_unpinned(monitor);
    }
    let _ = std::thread::Builder::new().name("strip-workspace".into()).spawn(move || {
        let snapshot = seen();
        if crate::lock::holds() || IslandService::read().visit() != visit || workspace_action(&snapshot, workspace) != Some(action) {
            return;
        }
        match action {
            At::FocusWorkspace { .. } => {
                let result = if matches!(snapshot.stream, Some(drag::Stream::WorkspaceOnly(_))) {
                    compositor::focus_workspace(workspace)
                } else {
                    let request = serde_json::json!({"Action": {"FocusWorkspace": {"reference": {"Id": workspace}}}});
                    niri::act(&request.to_string())
                };
                if !matches!(result, Ok(niri::Acted::Done)) {
                    notice(visit, "Workspace focus unconfirmed");
                }
            }
            At::MoveHere { window, from, .. } => {
                let current = || {
                    let island = IslandService::read();
                    island.visit() == visit && island.surface() == Some(Surface::Strip)
                };
                if let Err(error) = umbriel::drop_window(window, from, umbriel::DropTarget::Workspace(workspace), current) {
                    notice(visit, "Umbriel could not move the focused window");
                    eprintln!("strip: {error}");
                }
            }
            _ => {}
        }
    });
}

fn close_unpinned(monitor: Option<&str>) {
    let is_pinned = {
        let island = IslandService::read();
        let target = monitor.or_else(|| island.expanded_on());
        target.is_some_and(|m| island.pinned(m))
    };

    if !is_pinned {
        pad::close();
    }
}

fn focus_and_close(id: u64, monitor: Option<&str>, visit: u64, stream: Option<drag::Stream>) {
    let current = move || {
        let snapshot = seen();
        !crate::lock::holds()
            && IslandService::read().visit() == visit
            && stream.is_some()
            && snapshot.stream == stream
            && snapshot.windows.iter().any(|window| window.id == id)
    };
    if !current() {
        return;
    }
    let hex = if matches!(stream, Some(drag::Stream::Umbriel { .. })) {
        let Some(hex) = umbriel::window_hex(id) else {
            return;
        };
        Some(hex)
    } else {
        None
    };
    close_unpinned(monitor);

    // IPC answers may block, so focus off the view thread.
    let _ = std::thread::Builder::new()
        .name("strip-focus".into())
        .spawn(move || {
            if !current() {
                return;
            }
            if let Some(hex) = hex {
                if let Err(error) = umbriel::focus_window(&hex) {
                    eprintln!("strip: focus {id}: {error}");
                }
            } else {
                match niri::focus_window(id) {
                    Ok(niri::Acted::Done) => {}
                    Ok(niri::Acted::Unknown(why)) => {
                        eprintln!("strip: focus {id}: no clear answer: {why}")
                    }
                    Err(error) => eprintln!("strip: focus {id}: {error}"),
                }
            }
        });
}

/*
 * a key while this island shows the Strip; false for one it does not use, as Escape, which the
 * window's own keys then get to close it. A key while the ring hides only shows it, so nothing is
 * pressed that the ring was not seen on
 */
pub fn key(monitor: &str, key: Key) -> bool {
    let visit = {
        let island = IslandService::read();
        if island.presentation(monitor) != Presentation::Expanded(Surface::Strip) {
            return false;
        }
        island.visit()
    };
    if zoom::key(key) {
        return true;
    }
    let mut filter = Filter::current(visit);
    let mut seen = seen();
    let stream = seen.stream;
    if let Some(source) = filter.picker {
        if matches!(key, Key::Escape | Key::Shortcut('m')) {
            finish_pick(source, None);
        } else {
            let grid = source.destinations(&seen, &strip_workspaces(&seen));
            let focus = Focus::<At>::read().of(visit, true);
            if let Some((next, action)) = focus.step(key, &grid) {
                if let Some(At::MoveHere { workspace, .. }) = action {
                    finish_pick(source, Some(workspace));
                } else {
                    *Focus::<At>::write() = next;
                }
            }
        }
        IslandService::write().attend(monitor, std::time::Instant::now());
        return true;
    }
    let edited = filter.edit(key);
    filter.apply(&mut seen);
    let workspaces = strip_workspaces(&seen);
    let grid = navigation(&seen, &strips(&seen.windows, &workspaces), &workspaces);
    let replaced = filter.stream.is_some() && filter.stream != stream;
    filter.stream = stream.or(filter.stream);
    filter.notice = None;
    if edited || (replaced && key != Key::Escape) {
        drag::cancel();
        *Focus::<At>::write() = filter.selection(&grid);
        *Filter::write() = filter;
        IslandService::write().attend(monitor, std::time::Instant::now());
        fit();
        return true;
    }

    if key == Key::Shortcut('m') {
        drag::cancel();
        let held = IslandService::read().held(monitor);
        let focus = Focus::<At>::read().of(visit, held);
        if let Some(ring) = focus.ring.revealed(&grid, 0) {
            *Focus::<At>::write() = Focus { ring };
        } else {
            match drag::Source::pick(visit, &seen, focus.ring(&grid)) {
                Ok(source) => {
                    filter.picker = Some(source);
                    *Focus::<At>::write() =
                        filter.selection(&source.destinations(&seen, &workspaces));
                }
                Err(reason) => filter.notice = Some(reason),
            }
        }
        *Filter::write() = filter;
        IslandService::write().attend(monitor, std::time::Instant::now());
        return true;
    }
    *Filter::write() = filter;
    pad::key(
        monitor,
        Surface::Strip,
        key,
        || grid.clone(),
        |focus, at| {
            match at {
                At::Window(id) => focus_and_close(id, Some(monitor), visit, stream),
                At::FocusWorkspace { .. } | At::MoveHere { .. } => {
                    activate_workspace(at, Some(monitor))
                }
                At::Move { .. } => {
                    if let Some(action) = reorder::plan(&seen, at) {
                        action.send(visit);
                    }
                }
            }
            focus
        },
    )
}

// the ring moved by a click lands hidden, as the pointer is what moves now
fn click(at: At, visit: u64, stream: drag::Stream) {
    if IslandService::read().visit() != visit
        || seen().stream != Some(stream)
        || Filter::current(visit).picker.is_some()
    {
        return;
    }
    pad::click(Surface::Strip, at, |focus, at| {
        match at {
            At::Window(id) => focus_and_close(id, None, visit, Some(stream)),
            At::FocusWorkspace { .. } | At::MoveHere { .. } => activate_workspace(at, None),
            At::Move { .. } => {}
        }
        focus
    });
}

#[cfg(test)]
mod tests {
    use super::super::grid;
    use super::*;

    pub(super) fn window(id: u64, workspace: u64, col: u64, row: u64, width: f64) -> StripWindow {
        StripWindow {
            id,
            title: String::new(),
            app_id: None,
            workspace_id: Some(workspace),
            is_floating: false,
            is_focused: false,
            is_urgent: false,
            col: Some(col),
            row: Some(row),
            tile_width: Some(width),
            tile_height: Some(900.0),
        }
    }

    pub(super) fn info(id: u64, index: u32) -> WorkspaceInfo {
        WorkspaceInfo {
            id,
            index,
            name: None,
            output: Some("eDP-1".into()),
            is_active: index == 1,
            is_focused: index == 1,
        }
    }

    #[test]
    fn preview_tracks_column_order_but_stack_and_workspace_moves_take_one_window() {
        use drag::Edge;
        let windows = [
            window(1, 7, 1, 2, 400.0),
            window(2, 7, 1, 1, 400.0),
            window(3, 7, 2, 1, 500.0),
        ];
        let rows = strips(&windows, &[info(7, 1), info(8, 2)]);
        for edge in [Edge::Left, Edge::Right] {
            assert_eq!(moving_tiles(&rows[0], &1, Some(edge)), &[2, 1]);
            assert!(moving_tiles(&rows[1], &1, Some(edge)).is_empty());
        }
        assert_eq!(moving_tiles(&rows[0], &1, Some(Edge::Top)), &[1]);
        assert_eq!(moving_tiles(&rows[1], &1, None), &[1]);
    }

    #[test]
    fn adapter_headers_focus_occupied_and_empty_workspaces_until_reconnect() {
        let mut seen = Seen {
            stream: Some(drag::Stream::WorkspaceOnly(5)),
            workspaces: vec![info(10, 1), info(22, 2)],
            windows: vec![window(7, 10, 1, 1, 400.0)],
            ..Seen::default()
        };
        let layout = strips(&seen.windows, &seen.workspaces);
        let grid = navigation(&seen, &layout, &seen.workspaces);
        let focus = |workspace| At::FocusWorkspace {
            workspace,
            stream: 5,
        };
        assert_eq!(
            grid[0].iter().map(|entry| entry.0).collect::<Vec<_>>(),
            [At::Window(7), focus(10)]
        );
        assert_eq!(grid[1], [(focus(22), 0.5)]);
        assert_eq!(workspace_action(&seen, 99), None);
        seen.stream = Some(drag::Stream::WorkspaceOnly(6));
        assert_ne!(workspace_action(&seen, 10), Some(focus(10)));
    }

    #[test]
    fn empty_actions_follow_the_visit_stream_and_disappear_when_occupied() {
        let mut seen = Seen {
            stream: Some(drag::Stream::Niri(5)),
            workspaces: vec![info(10, 1), info(22, 2)],
            windows: vec![window(7, 10, 1, 1, 400.0)],
            ..Seen::default()
        };
        let layout = strips(&seen.windows, &seen.workspaces);
        let grid = navigation(&seen, &layout, &seen.workspaces);
        let action = At::FocusWorkspace {
            workspace: 22,
            stream: 5,
        };
        assert_eq!(grid[1][0].0, action);
        assert_eq!(reveal_workspace(&layout, Some(action), 4).unwrap().0, 1);
        seen.stream = Some(drag::Stream::Niri(6));
        assert_ne!(workspace_action(&seen, 22), Some(action));
        seen.stream = Some(drag::Stream::Umbriel {
            active: None,
            close: true,
        });
        assert_eq!(workspace_action(&seen, 22), None);
        seen.stream = Some(drag::Stream::Umbriel {
            active: Some(7),
            close: true,
        });
        assert_eq!(
            workspace_action(&seen, 22),
            Some(At::MoveHere {
                workspace: 22,
                window: 7,
                from: 10
            })
        );
        seen.windows.push(window(9, 22, 1, 1, 400.0));
        assert_eq!(workspace_action(&seen, 22), None);
    }

    #[test]
    fn keyboard_reaches_reorder_controls_including_empty_workspaces() {
        let seen = Seen {
            stream: Some(drag::Stream::Niri(8)),
            workspaces: vec![info(103, 1), info(301, 2)],
            windows: vec![window(10, 103, 1, 1, 400.0)],
            ..Seen::default()
        };
        let layout = strips(&seen.windows, &seen.workspaces);
        let grid = navigation(&seen, &layout, &seen.workspaces);
        let focus = Focus::<At>::default().of(7, true);
        assert_eq!(focus.ring(&grid), Some(At::Window(10)));
        let (down, _) = focus.step(Key::Right, &grid).unwrap();
        assert_eq!(
            down.ring(&grid),
            Some(At::Move {
                workspace: 103,
                target: 301,
                up: false
            })
        );
        let (up, _) = down.step(Key::Down, &grid).unwrap();
        assert_eq!(reveal_workspace(&layout, up.ring(&grid), 7).unwrap().0, 1);
        assert_eq!(
            up.step(Key::Enter, &grid).unwrap().1,
            Some(At::Move {
                workspace: 301,
                target: 103,
                up: true
            })
        );
    }

    #[test]
    fn paired_workspaces_share_rows_and_keep_stacks_navigable() {
        let seen = Seen {
            windows: vec![
                window(1, 1, 0, 0, 400.0),
                window(2, 2, 0, 0, 400.0),
                window(3, 2, 0, 1, 400.0),
                window(4, 3, 0, 0, 400.0),
            ],
            workspaces: vec![info(1, 1), info(2, 2), info(3, 3)],
            ..Seen::default()
        };
        let layout = strips(&seen.windows, &seen.workspaces);
        let grid = navigation(&seen, &layout, &seen.workspaces);
        assert_eq!(grid[0][0].0, At::Window(1));
        assert_eq!(grid[0][1].0, At::Window(2));
        assert!(grid[0][0].1 < grid[0][1].1);
        assert_eq!(grid[1][0].0, At::Window(3));
        assert_eq!(grid[2][0].0, At::Window(4));
        assert_eq!(list_height(3, STRIP), list_height(4, STRIP));
        assert_eq!(
            list_height(5, STRIP),
            list_height(4, STRIP) + HEADER + STRIP + WORKSPACE_GAP
        );
    }

    #[test]
    fn workspace_geometry_fits_dense_columns_and_tracks_resize() {
        let mut windows: Vec<_> = (0..24).map(|id| window(id, 1, id, 0, 400.0)).collect();
        windows[1].tile_width = Some(800.0);
        let layout = strips(&windows, &[info(1, 1)]);
        let columns = laid(&layout[0]);
        assert_eq!(columns[1].1, 2.0 * columns[0].1);
        let (x, w, _) = columns.last().unwrap();
        assert!((x + w - (WIDTH - 2.0 * TILE_INSET)).abs() < 0.001);
        windows[1].tile_width = Some(200.0);
        let resized = strips(&windows, &[info(1, 1)]);
        assert!(laid(&resized[0])[1].1 < columns[0].1);
        assert!(height_for(0, STRIP) > 2.0 * INSET);
    }

    #[test]
    fn columns_hold_their_stacked_tiles_in_order() {
        let windows = vec![
            window(1, 1, 0, 1, 600.0),
            window(2, 1, 0, 0, 600.0),
            window(3, 1, 1, 0, 900.0),
        ];
        let workspaces = vec![info(1, 1)];

        let strips = strips(&windows, &workspaces);

        assert_eq!(strips.len(), 1);
        assert_eq!(strips[0].columns.len(), 2);
        assert_eq!(strips[0].columns[0].windows, vec![2, 1]);
        assert_eq!(strips[0].columns[0].width, Some(600.0));
        assert_eq!(strips[0].columns[1].windows, vec![3]);
        assert_eq!(strips[0].columns[1].width, Some(900.0));
    }

    #[test]
    fn workspace_floating_windows_have_a_separate_focus_row() {
        let mut floating = window(9, 1, 0, 0, 600.0);
        floating.is_floating = true;

        let windows = vec![window(1, 1, 0, 0, 600.0), floating];
        let workspaces = vec![info(1, 1)];

        let strips = strips(&windows, &workspaces);

        assert_eq!(strips[0].columns.len(), 1);
        assert_eq!(strips[0].columns[0].windows, vec![1]);
        assert_eq!(strips[0].floating, vec![9]);
        assert_eq!(ring_grid(&strips)[1], vec![(At::Window(9), 0.5)]);
    }

    #[test]
    fn the_ring_steps_across_columns_and_workspaces() {
        let windows = vec![
            window(1, 1, 0, 0, 600.0),
            window(2, 1, 0, 1, 600.0),
            window(3, 1, 1, 0, 900.0),
            window(4, 2, 0, 0, 600.0),
        ];
        let workspaces = vec![info(1, 1), info(2, 2)];

        let grid = ring_grid(&strips(&windows, &workspaces));

        // workspace 1: row 0 has win 1, win 3; row 1 has stacked win 2
        // workspace 2: row 2 has win 4
        assert_eq!(grid.len(), 3);
        assert_eq!(grid[0].len(), 2);
        assert_eq!(grid[1].len(), 1);
        assert_eq!(grid[2].len(), 1);

        // Left from the second column (win 3) lands on the first's (win 1)
        let place = grid::Place { row: 0, column: 1 };
        let moved = grid::moved(place, Key::Left, &grid).unwrap();
        assert_eq!(grid[moved.row][moved.column].0, At::Window(1));

        // Right comes back to win 3
        let moved = grid::moved(moved, Key::Right, &grid).unwrap();
        assert_eq!(grid[moved.row][moved.column].0, At::Window(3));

        // Down from win 1 steps to stacked win 2 in the same column
        let place_win1 = grid::Place { row: 0, column: 0 };
        let moved = grid::moved(place_win1, Key::Down, &grid).unwrap();
        assert_eq!(grid[moved.row][moved.column].0, At::Window(2));

        // Down from win 2 steps to win 4 in the next workspace
        let moved = grid::moved(moved, Key::Down, &grid).unwrap();
        assert_eq!(grid[moved.row][moved.column].0, At::Window(4));
    }

    #[test]
    fn workspace_navigation_reveals_the_selected_monitor_beyond_the_viewport() {
        let mut other = info(5, 1);
        other.output = Some("HDMI-A-1".into());
        let seen = Seen {
            focused_output: Some("eDP-1".into()),
            workspaces: vec![other, info(1, 1), info(2, 2), info(3, 3), info(4, 4)],
            ..Seen::default()
        };
        let mut floating = window(9, 5, 0, 0, 500.0);
        floating.is_floating = true;
        let windows = [
            window(1, 1, 0, 0, 600.0),
            window(2, 1, 0, 1, 600.0),
            floating,
        ];
        let mut layout = strips(&windows, &strip_workspaces(&seen));
        let grid = ring_grid(&layout);
        let focus = Focus::<At>::default().of(7, true);
        let (stacked, _) = focus.step(Key::Down, &grid).unwrap();
        assert_eq!(
            reveal_workspace(&layout, stacked.ring(&grid), 7).unwrap().0,
            0
        );
        let (last, _) = stacked.step(Key::Down, &grid).unwrap();
        let ring = last.ring(&grid);
        let (row, token) = reveal_workspace(&layout, ring, 7).unwrap();
        assert_eq!(row, 4);
        assert!(row as f32 * (HEADER + STRIP + WORKSPACE_GAP) > DEFAULT_LARGEST.height);
        assert_eq!(
            last.clone().step(Key::Enter, &grid).unwrap().1,
            Some(At::Window(9))
        );
        assert_ne!(reveal_workspace(&layout, ring, 8).unwrap().1, token);
        let (back, _) = last.step(Key::Up, &grid).unwrap();
        assert_eq!(reveal_workspace(&layout, back.ring(&grid), 7).unwrap().0, 0);
        layout.swap(0, 4);
        let moved = reveal_workspace(&layout, ring, 7).unwrap();
        assert_eq!(moved.0, 0);
        assert_ne!(moved.1, token);
        assert_eq!(reveal_workspace(&layout, None, 7), None);
    }

    #[test]
    fn workspaces_group_by_output_with_focused_first() {
        let mut other = info(3, 1);
        other.output = Some("HDMI-A-1".into());

        let seen = Seen {
            focused_output: Some("eDP-1".into()),
            workspaces: vec![other, info(2, 2), info(1, 1)],
            ..Seen::default()
        };

        let workspaces = strip_workspaces(&seen);

        assert_eq!(
            workspaces.iter().map(|w| w.id).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn filtering_selects_only_matching_windows_and_reveals_a_replacement_before_enter() {
        let results = |filter: &Filter| {
            let mut app = window(2, 2, 1, 1, 600.0);
            app.app_id = Some("org.Editor".into());
            let mut title = window(3, 3, 1, 1, 600.0);
            title.title = "EDIT notes".into();
            title.is_floating = true;
            let mut seen = Seen {
                stream: Some(drag::Stream::Niri(1)),
                windows: vec![window(1, 1, 1, 1, 600.0), app, title],
                workspaces: vec![info(1, 1), info(2, 2), info(3, 3)],
                ..Seen::default()
            };
            filter.apply(&mut seen);
            let workspaces = strip_workspaces(&seen);
            navigation(&seen, &strips(&seen.windows, &workspaces), &workspaces)
        };
        let mut filter = Filter::default();
        for c in "Edit".chars() {
            assert!(filter.edit(Key::Character(c)));
        }
        let grid = results(&filter);
        assert_eq!(
            grid.iter()
                .flatten()
                .map(|entry| entry.0)
                .collect::<Vec<_>>(),
            [At::Window(2), At::Window(3)]
        );
        let selection = filter.selection(&grid);
        assert_eq!(
            selection.clone().step(Key::Enter, &grid).unwrap().1,
            Some(At::Window(2))
        );
        let (replacement, action) = selection.step(Key::Enter, &grid[1..]).unwrap();
        assert_eq!(action, None);
        assert_eq!(replacement.ring(&grid[1..]), Some(At::Window(3)));
        assert!(filter.edit(Key::Character('x')));
        let empty = results(&filter);
        assert!(filter.selection(&empty).step(Key::Enter, &empty).is_none());
        assert!(filter.edit(Key::Backspace));
        assert_eq!(results(&filter), grid);
        assert!(filter.edit(Key::Space));
        for c in "notes".chars() {
            assert!(filter.edit(Key::Character(c)));
        }
        assert_eq!(filter.query, "Edit notes");
        assert_eq!(results(&filter), grid[1..]);
        assert!(filter.edit(Key::Escape));
        assert!(!filter.edit(Key::Space));
        let all = results(&filter);
        assert_eq!(
            filter.selection(&all).step(Key::Space, &all).unwrap().1,
            Some(At::Window(1))
        );
        assert!(!filter.edit(Key::Escape));
    }

    #[test]
    fn a_hidden_ring_is_shown_by_a_key_before_any_key_presses() {
        let windows = vec![window(1, 1, 0, 0, 600.0)];
        let workspaces = vec![info(1, 1)];

        let grid = ring_grid(&strips(&windows, &workspaces));
        let hidden = Focus::<At>::default().of(1, false);

        let (shown, act) = hidden.step(Key::Enter, &grid).unwrap();

        assert_eq!(act, None);
        assert_eq!(shown.ring(&grid), Some(At::Window(1)));
        assert_eq!(
            shown.step(Key::Enter, &grid).unwrap().1,
            Some(At::Window(1))
        );
    }

    #[test]
    fn selecting_a_window_releases_the_island_read_before_closing() {
        use std::process::Command;
        use std::time::{Duration, Instant};

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "surfaces::strip::tests::selecting_a_window_child",
            ])
            .env("KANADE_TEST_STRIP_CLOSE", "1")
            .env_remove("NIRI_SOCKET")
            .env_remove("UMBRIEL_SOCKET")
            .env_remove("XDG_RUNTIME_DIR")
            .spawn()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if Instant::now() >= until {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("Strip selection blocked while closing the Island");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn selecting_a_window_child() {
        if std::env::var_os("KANADE_TEST_STRIP_CLOSE").is_none() {
            return;
        }
        use crate::island::presentation::{Input, Presentation, Segment};
        use std::time::Instant;

        let monitor = "strip-test";
        IslandService::write().open(monitor, Surface::Strip, Instant::now());
        assert_eq!(
            IslandService::read().presentation(monitor),
            Presentation::Expanded(Surface::Strip)
        );
        let visit = IslandService::read().visit();
        focus_and_close(u64::MAX, Some(monitor), visit, None);
        assert_eq!(
            IslandService::read().presentation(monitor),
            Presentation::Expanded(Surface::Strip)
        );
        close_unpinned(Some(monitor));
        assert_ne!(
            IslandService::read().presentation(monitor),
            Presentation::Expanded(Surface::Strip)
        );

        IslandService::write().open(monitor, Surface::Strip, Instant::now());
        IslandService::write().input(monitor, Input::RightClick(Segment::Primary), Instant::now());
        assert!(IslandService::read().pinned(monitor));
        close_unpinned(None);
        assert_eq!(
            IslandService::read().presentation(monitor),
            Presentation::Expanded(Surface::Strip)
        );
    }
}
