//! Arranging the Controls tiles: the pencil in the header opens a draft of
//! `controls.tiles`. Choose a tile, move or swap it, give it another size, hide it, or bring
//! a hidden one back; Save commits the draft, and Escape or the back chevron drops it. The draft lives
//! in the Surface's focus, so leaving the Surface drops it too. An edit that would not fit the
//! Surface's rows is not offered.

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Rectangle, Row, SpaceBetween, Text, Widget, children,
};
use kanade_runtime::{Point, service::Service};
use toml::Value;

use super::focus::{Act, At, Focus, Subsurface};
use super::{KNOB_INSET, SWITCH, SWITCH_GAP, WIDTH, click, icon, list};
use crate::config;
use crate::icon::Icon;
use crate::reload;
use crate::settings;
use crate::surfaces::{Outline, on_left};
use crate::theme::{self, DISABLED};
use crate::tiles::{self, Layout, Placed, Size, Tile};

// the toolbar's and tray's buttons: round ones, and the words' pills
const BUTTON: f32 = 28.0;
const ROW_GAP: f32 = 4.0;
const SIZE: f32 = 52.0;
const HIDE: f32 = 64.0;
const DONE: f32 = 56.0;
const GAP: f32 = 6.0;

// the tray's label
const HIDDEN: f32 = 52.0;

/*
 * what the toolbar offers for the chosen tile, left to right with each one's width and whether it
 * is the size the tile has: the moves and sizes and hiding that fit
 */
fn toolbar(draft: &[Placed], chosen: usize) -> Vec<(At, f32, bool)> {
    let Some(placed) = draft.get(chosen) else {
        return Vec::new();
    };

    let mut bar = Vec::new();

    if tiles::moved(draft, chosen, -1).is_some() {
        bar.push((At::Earlier, BUTTON, false));
    }

    if tiles::moved(draft, chosen, 1).is_some() {
        bar.push((At::Later, BUTTON, false));
    }

    if Mode::Swap.available(draft, chosen) {
        bar.push((At::Swap, 56.0, false));
    }

    for &size in placed.tile.sizes() {
        if size == placed.size || tiles::resized(draft, chosen, size).is_some() {
            bar.push((At::Resize(size), SIZE, size == placed.size));
        }
    }

    if tiles::removed(draft, chosen).is_some() {
        bar.push((At::Remove, HIDE, false));
    }

    bar
}

// the hidden tiles, each with whether there is room to bring it back
fn tray(draft: &[Placed]) -> Vec<(Tile, bool)> {
    tiles::missing(draft)
        .into_iter()
        .map(|tile| (tile, tiles::added(draft, tile).is_some()))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Edit,
    Swap,
    Pair,
}

impl Mode {
    fn apply(self, draft: &[Placed], from: usize, to: usize) -> Option<(Vec<Placed>, usize)> {
        match self {
            Self::Edit => None,
            Self::Swap => Some((tiles::swapped(draft, from, to)?, to)),
            Self::Pair => {
                if from == to {
                    return None;
                }
                let pair = [draft.get(from)?.tile, draft.get(to)?.tile];
                let mut next: Vec<_> = pair
                    .map(|tile| Placed {
                        tile,
                        size: Size::Half,
                    })
                    .into();
                next.extend(draft.iter().filter(|p| !pair.contains(&p.tile)).copied());
                tiles::fits(&next).then_some((next, 0))
            }
        }
    }

    fn available(self, draft: &[Placed], chosen: usize) -> bool {
        (0..draft.len()).any(|to| self.apply(draft, chosen, to).is_some())
    }
}

fn compact(draft: &[Placed]) -> Option<Vec<Placed>> {
    let mut next = draft.to_vec();
    for placed in &mut next {
        placed.size = if placed.tile.sizes().contains(&Size::Icon) {
            Size::Icon
        } else {
            Size::Half
        };
    }
    (next != draft && tiles::fits(&next)).then_some(next)
}

fn suggested(low: bool, focused: bool, playing: bool) -> Layout {
    if low {
        Layout::Power
    } else if focused {
        Layout::Focus
    } else if playing {
        Layout::Studio
    } else {
        Layout::Default
    }
}

// Sample only on activation. No subscriptions to track metadata or changes to the open draft.
fn suggestion() -> Layout {
    use crate::sources::playback::Remote;
    suggested(
        super::visible(Tile::PowerProfile)
            && super::modules::on("battery")
            && super::BatteryLevel::read()
                .draining_percent()
                .is_some_and(|percent| percent <= 20),
        super::visible(Tile::Focus) && super::quiet::Quiet::read().on,
        super::visible(Tile::Media)
            && Remote::read()
                .keys
                .as_ref()
                .is_some_and(|keys| keys.playing),
    )
}

pub fn header_targets(draft: &[Placed], chosen: usize, mode: Mode) -> Vec<(At, f32)> {
    let mut targets = vec![(At::Back, 0.0)];
    if mode == Mode::Edit {
        if Mode::Pair.available(draft, chosen) {
            targets.push((At::Pair, 0.53));
        }
        if compact(draft).is_some() {
            targets.push((At::Compact, 0.73));
        }
        targets.push((At::Done, 1.0));
    } else {
        targets.push((At::Swap, 1.0));
    }
    targets
}

const CHOICES: usize = Layout::ALL.len() + 2;
const LAYOUT_WIDTH: f32 = (WIDTH + GAP) / CHOICES as f32 - GAP;

fn layouts() -> impl Iterator<Item = (At, &'static str)> {
    [(At::Suggest, "Suggest")]
        .into_iter()
        .chain(Layout::ALL.map(|layout| (At::Layout(layout), layout.label())))
        .chain([(At::Restore, "Restore")])
}

pub fn rows(draft: &[Placed], chosen: usize, mode: Mode) -> Vec<Vec<(At, f32)>> {
    let mut rows = Vec::new();
    let mut index = 0;

    for row in tiles::pack(draft) {
        let widths = tiles::widths(&row, WIDTH, SWITCH_GAP, SWITCH);
        let mut left = 0.0;
        let mut targets = Vec::new();

        for (placed, width) in row.iter().zip(widths) {
            if mode == Mode::Edit || index == chosen || mode.apply(draft, chosen, index).is_some() {
                targets.push((At::Pick(placed.tile), (left + width / 2.0) / WIDTH));
            }
            index += 1;
            left += width + SWITCH_GAP;
        }

        if !targets.is_empty() {
            rows.push(targets);
        }
    }

    if mode != Mode::Edit {
        return rows;
    }

    let mut left = 0.0;
    let mut bar = Vec::new();

    for (at, width, _) in toolbar(draft, chosen) {
        bar.push((at, (left + width / 2.0) / WIDTH));
        left += width + GAP;
    }

    if !bar.is_empty() {
        rows.push(bar);
    }

    let mut left = HIDDEN + GAP;
    let mut back = Vec::new();

    for (tile, fits) in tray(draft) {
        if fits {
            back.push((At::Add(tile), (left + BUTTON / 2.0) / WIDTH));
        }

        left += BUTTON + GAP;
    }

    if !back.is_empty() {
        rows.push(back);
    }

    rows.push(
        layouts()
            .enumerate()
            .map(|(index, (at, _))| {
                let left = index as f32 * (LAYOUT_WIDTH + GAP);
                (at, (left + LAYOUT_WIDTH / 2.0) / WIDTH)
            })
            .collect(),
    );
    rows
}

// Keep the packed rows fixed during a drag. The runtime reports points relative to
// the captured tile, including moves beyond its bounds.
#[derive(Debug, Clone, PartialEq)]
pub struct Drag {
    tile: Tile,
    start: Point,
    resize: bool,
    pub cancelled: bool,
    preview: Option<(Vec<Placed>, usize)>,
}

const GRIP: f32 = 18.0;

fn destination(draft: &[Placed], from: usize, point: Point) -> Option<usize> {
    let mut bounds = Vec::new();
    for (row, tiles) in tiles::pack(draft).iter().enumerate() {
        let mut left = 0.0;
        for width in tiles::widths(tiles, WIDTH, SWITCH_GAP, SWITCH) {
            bounds.push((left, row as f32 * (SWITCH + SWITCH_GAP), width));
            left += width + SWITCH_GAP;
        }
    }
    let (left, top, _) = *bounds.get(from)?;
    let (x, y) = (left + point.x, top + point.y);
    bounds
        .iter()
        .position(|&(l, t, w)| (l..l + w).contains(&x) && (t..t + SWITCH).contains(&y))
}

impl Drag {
    fn update(&self, draft: &[Placed], from: usize, point: Point) -> Option<(Vec<Placed>, usize)> {
        if self.cancelled {
            return None;
        }
        if self.resize {
            let horizontal = point.x - self.start.x;
            let vertical = point.y - self.start.y;
            let dx = if horizontal.abs() >= vertical.abs() {
                horizontal
            } else {
                vertical
            };
            let placed = draft[from];
            let size = match placed.size {
                Size::Icon if dx >= 100.0 => Size::Full,
                Size::Icon if dx >= 20.0 => Size::Half,
                Size::Half if dx >= 20.0 => Size::Full,
                Size::Half if dx <= -20.0 => Size::Icon,
                Size::Full if dx <= -100.0 && placed.tile.sizes().contains(&Size::Icon) => {
                    Size::Icon
                }
                Size::Full if dx <= -20.0 => Size::Half,
                _ => return None,
            };
            Some((tiles::resized(draft, from, size)?, from))
        } else {
            let to = destination(draft, from, point)?;
            Some((tiles::reordered(draft, from, to)?, to))
        }
    }
}

fn motion(tile: Tile, width: f32, point: Point) {
    let visit = super::IslandService::read().visit();
    let mut focus = Focus::read().of(visit, false).hidden();
    let Some(Subsurface::Arrange {
        draft,
        chosen,
        mode: Mode::Edit,
        drag,
        ..
    }) = &mut focus.sub
    else {
        return;
    };
    let Some(from) = draft.iter().position(|p| p.tile == tile) else {
        return;
    };
    *chosen = from;
    let active = drag.get_or_insert(Drag {
        tile,
        start: point,
        resize: point.x >= width - GRIP,
        cancelled: false,
        preview: None,
    });
    active.preview = active.update(draft, from, point);
    super::store(focus);
}

fn finish(mut focus: Focus, tile: Tile, released: bool) -> Focus {
    let Some(Subsurface::Arrange { drag, .. }) = &mut focus.sub else {
        return focus;
    };
    if let Some(active) = drag.take()
        && active.tile == tile
        && released
        && !active.cancelled
        && let Some((draft, chosen)) = active.preview
    {
        return focus.arranged(draft, chosen);
    }
    focus
}

fn drop_tile(tile: Tile, released: bool) {
    let visit = super::IslandService::read().visit();
    let focus = Focus::read().of(visit, false);
    super::store(finish(focus, tile, released));
}

pub fn view(
    draft: &[Placed],
    chosen: usize,
    mode: Mode,
    drag: Option<&Drag>,
    ring: Option<&At>,
) -> Column {
    let active = drag.filter(|d| !d.cancelled);
    let preview = active.and_then(|d| d.preview.as_ref());
    let on = |at: At| ring == Some(&at);

    let picking = mode != Mode::Edit;
    let targets = header_targets(draft, chosen, mode);
    let action = |text, width, at: At| {
        let enabled = targets.iter().any(|(target, _)| *target == at);
        if enabled {
            pill(text, width, false, on(at.clone()), Some(at))
        } else {
            pill(text, width, false, false, None)
                .opacity(DISABLED)
                .semantics(|| {
                    Semantics::new(Role::Button, node(&at))
                        .label(text)
                        .disabled(true)
                })
        }
    };
    let header = Row::new(children![
        Row::new(children![
            if picking {
                list::back(on(At::Back))
            } else {
                pill("Cancel", HIDE, false, on(At::Back), Some(At::Back))
            },
            Text::new(if mode == Mode::Pair {
                "Pair in first row"
            } else if mode == Mode::Swap {
                "Swap with another tile"
            } else {
                match (active, preview) {
                    (Some(d), Some((next, to))) if d.resize => label(next[*to].size),
                    (Some(_), Some(_)) => "Release to move",
                    (Some(d), None) if d.resize => "Drag to resize",
                    (Some(_), None) => "Drop on another tile",
                    _ => "Arrange tiles",
                }
            })
            .size(theme::text::TITLE)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD),
        ])
        .gap(8.0)
        .align(Center),
        if picking || active.is_some() {
            Row::new(children![if picking {
                pill("Cancel", HIDE, false, on(At::Swap), Some(At::Swap))
            } else {
                pill("Save", DONE, true, on(At::Done), Some(At::Done))
            }])
        } else {
            Row::new(children![
                action("Pair", 52.0, At::Pair),
                action("Compact", 76.0, At::Compact),
                pill("Save", DONE, true, on(At::Done), Some(At::Done))
            ])
            .gap(GAP)
        },
    ])
    .width(WIDTH)
    .height(BUTTON)
    .justify(SpaceBetween)
    .align(Center);

    let mut index = 0;
    let mut grid: Vec<Box<dyn Widget>> = Vec::new();

    for row in tiles::pack(draft) {
        let widths = tiles::widths(&row, WIDTH, SWITCH_GAP, SWITCH);
        let mut faces: Vec<Box<dyn Widget>> = Vec::new();

        for (placed, width) in row.iter().zip(widths) {
            let mut tile_face = face(
                placed,
                width,
                index == chosen,
                picking && index != chosen && mode.apply(draft, chosen, index).is_none(),
                on(At::Pick(placed.tile)),
                !picking,
            );
            if !picking {
                let tile = placed.tile;
                tile_face = tile_face
                    .identity(("arrange", tile.name()))
                    .cursor(if active.is_some() {
                        Cursor::Grabbing
                    } else {
                        Cursor::Grab
                    })
                    .on_drag(move |point| motion(tile, width, point))
                    .on_drag_end(move |released| drop_tile(tile, released));
                if preview.is_some_and(|(_, to)| *to == index) {
                    tile_face = tile_face.border(
                        2.0,
                        if index == chosen {
                            theme::island().on_primary
                        } else {
                            theme::island().primary
                        },
                    );
                }
            }
            faces.push(Box::new(tile_face));
            index += 1;
        }

        grid.push(Box::new(Row::new(faces).gap(SWITCH_GAP)));
    }

    if picking {
        return Column::new(children![header, Column::new(grid).gap(SWITCH_GAP)])
            .width(WIDTH)
            .gap(SWITCH_GAP);
    }

    let bar: Vec<Box<dyn Widget>> = toolbar(draft, chosen)
        .into_iter()
        .map(|(at, width, current)| {
            let ring = on(at.clone());

            Box::new(match at {
                At::Swap => pill("Swap", width, false, ring, Some(at)),
                At::Earlier => round(Icon::Back, ring, at),
                At::Later => round(Icon::Forward, ring, at),
                At::Resize(size) => pill(label(size), width, current, ring, Some(at)),
                _ => pill("Hide", width, false, ring, Some(at)),
            }) as Box<dyn Widget>
        })
        .collect();

    let mut hidden: Vec<Box<dyn Widget>> = children![
        Text::new("Hidden")
            .size(theme::text::LABEL_SMALL)
            .color(theme::island().on_surface_variant)
            .weight(theme::text::MEDIUM)
    ];

    for (tile, fits) in tray(draft) {
        let button = round(icon(tile), on(At::Add(tile)), At::Add(tile)).semantics(|| {
            Semantics::new(Role::Button, "new")
                .label(tile.label())
                .disabled(!fits)
        });

        hidden.push(Box::new(if fits {
            button
        } else {
            button.opacity(DISABLED)
        }));
    }

    let choices = layouts()
        .map(|(at, text)| {
            let selected = matches!(at, At::Layout(layout) if draft == layout.tiles());
            Box::new(pill(text, LAYOUT_WIDTH, selected, on(at.clone()), Some(at)))
                as Box<dyn Widget>
        })
        .collect();

    Column::new(children![
        header,
        Column::new(grid).gap(SWITCH_GAP),
        Row::new(bar).gap(GAP).height(BUTTON).align(Center),
        Row::new(hidden).gap(GAP).height(BUTTON).align(Center),
        Row::new(choices).gap(GAP).height(BUTTON).align(Center)
    ])
    .width(WIDTH)
    .gap(ROW_GAP)
}

// what `kanade ui` names a button of the arrangement
fn node(at: &At) -> &'static str {
    match at {
        At::Back => "back",
        At::Swap => "swap",
        At::Pair => "pair",
        At::Compact => "compact",
        At::Suggest => "suggest",
        At::Earlier => "earlier",
        At::Later => "later",
        At::Resize(Size::Half) => "half",
        At::Resize(Size::Full) => "full",
        At::Resize(Size::Icon) => "icon",
        At::Remove => "hide",
        At::Add(_) => "new",
        At::Layout(_) => "layout",
        At::Restore => "restore",
        At::Done => "done",
        _ => "button",
    }
}

fn label(size: Size) -> &'static str {
    match size {
        Size::Half => "Half",
        Size::Full => "Full",
        Size::Icon => "Icon",
    }
}

// a tile as it is: the chosen one filled, the rest as a switch off
fn face(
    placed: &Placed,
    width: f32,
    chosen: bool,
    disabled: bool,
    ring: bool,
    resizable: bool,
) -> Rectangle {
    let (fill, ink) = if chosen {
        (theme::island().primary, theme::island().on_primary)
    } else {
        (
            theme::island().surface_container_high,
            theme::island().on_surface,
        )
    };

    let tile = placed.tile;
    let face = Rectangle::new()
        .width(width)
        .height(SWITCH)
        .radius(theme::panel_radius(SWITCH / 2.0))
        .fill(fill)
        .focus_border(ring, chosen)
        .semantics(|| {
            Semantics::new(Role::Button, "tile")
                .label(tile.label())
                .selected(chosen)
                .disabled(disabled)
        });
    let face = if disabled {
        face.opacity(DISABLED)
    } else {
        face.cursor(Cursor::Pointer)
            .on_click(on_left(move || click(Act::Press(At::Pick(tile)))))
    };

    let grip_width = if resizable { GRIP } else { 0.0 };
    let grip = Rectangle::new()
        .width(GRIP)
        .height(SWITCH)
        .align_child(Center, Center)
        .cursor(Cursor::ResizeHorizontal)
        .child(
            Rectangle::new()
                .width(3.0)
                .height(14.0)
                .radius(1.5)
                .fill(theme::faded(ink, 0.65)),
        );
    let mut parts = children![
        Rectangle::new()
            .width(if placed.size == Size::Icon {
                width - grip_width
            } else {
                KNOB_INSET + 32.0
            })
            .height(SWITCH)
            .align_child(Center, Center)
            .child(icon(tile).on(18.0, ink))
    ];
    if placed.size != Size::Icon {
        parts.push(Box::new(
            Column::new(children![
                Text::new(tile.label())
                    .size(theme::text::LABEL)
                    .color(ink)
                    .weight(theme::text::SEMIBOLD)
                    .elide()
            ])
            .width(width - KNOB_INSET - 32.0 - grip_width),
        ));
    }
    if resizable {
        parts.push(Box::new(grip));
    }
    face.child(Row::new(parts).align(Center))
}

fn round(icon: Icon, ring: bool, at: At) -> Rectangle {
    Rectangle::new()
        .width(BUTTON)
        .height(BUTTON)
        .radius(BUTTON / 2.0)
        .fill(theme::island().surface_container_high)
        .align_child(Center, Center)
        .border_if(ring)
        .cursor(Cursor::Pointer)
        .semantics(|| Semantics::new(Role::Button, node(&at)))
        .on_click(on_left(move || click(Act::Press(at.clone()))))
        .child(icon.draw(16.0))
}

// words in a pill, filled while `current`
fn pill(text: &'static str, width: f32, current: bool, ring: bool, at: Option<At>) -> Rectangle {
    let (fill, ink) = if current {
        (theme::island().primary, theme::island().on_primary)
    } else {
        (
            theme::island().surface_container_high,
            theme::island().on_surface,
        )
    };

    let pill = Rectangle::new()
        .width(width)
        .height(BUTTON)
        .radius(theme::panel_radius(BUTTON / 2.0))
        .fill(fill)
        .align_child(Center, Center)
        .focus_border(ring, current)
        .child(
            Text::new(text)
                .size(theme::text::LABEL_SMALL)
                .color(ink)
                .weight(theme::text::SEMIBOLD),
        );

    match at {
        Some(at) => pill
            .cursor(Cursor::Pointer)
            .semantics(|| {
                Semantics::new(Role::Button, node(&at))
                    .label(text)
                    .selected(current)
            })
            .on_click(on_left(move || click(Act::Press(at.clone())))),
        None => pill,
    }
}

// the draft after `at` was pressed, an edit that does not apply leaving it as it is
pub fn press(focus: Focus, at: At) -> Focus {
    let Some(Subsurface::Arrange {
        draft,
        chosen,
        mode,
        original,
        ..
    }) = focus.sub.clone()
    else {
        return focus;
    };

    if mode != Mode::Edit {
        return match at {
            At::Swap => focus.arrange_mode(Mode::Edit),
            At::Pick(tile) => match draft.iter().position(|placed| placed.tile == tile) {
                Some(to) if to == chosen => focus.arrange_mode(Mode::Edit),
                Some(to) => match mode.apply(&draft, chosen, to) {
                    Some((next, index)) => focus.arranged(next, index).arrange_mode(Mode::Edit),
                    None => focus,
                },
                None => focus,
            },
            _ => focus,
        };
    }

    let last = |list: &[Placed]| list.len().saturating_sub(1);

    match at {
        At::Pick(tile) => match draft.iter().position(|placed| placed.tile == tile) {
            Some(at) => focus.arranged(draft, at),
            None => focus,
        },
        At::Swap if Mode::Swap.available(&draft, chosen) => focus.arrange_mode(Mode::Swap),
        At::Pair if Mode::Pair.available(&draft, chosen) => focus.arrange_mode(Mode::Pair),
        At::Compact => match compact(&draft) {
            Some(next) => focus.arranged(next, chosen),
            None => focus,
        },
        At::Suggest => focus.arranged(suggestion().tiles().to_vec(), 0),
        At::Earlier => match tiles::moved(&draft, chosen, -1) {
            Some(draft) => focus.arranged(draft, chosen - 1),
            None => focus,
        },
        At::Later => match tiles::moved(&draft, chosen, 1) {
            Some(draft) => focus.arranged(draft, chosen + 1),
            None => focus,
        },
        At::Resize(size) => match tiles::resized(&draft, chosen, size) {
            Some(draft) => focus.arranged(draft, chosen),
            None => focus,
        },
        At::Remove => match tiles::removed(&draft, chosen) {
            Some(draft) => {
                let chosen = chosen.min(last(&draft));

                focus.arranged(draft, chosen)
            }
            None => focus,
        },
        At::Add(tile) => match tiles::added(&draft, tile) {
            Some(draft) => {
                let chosen = last(&draft);

                focus.arranged(draft, chosen)
            }
            None => focus,
        },
        At::Layout(layout) => focus.arranged(layout.tiles().to_vec(), 0),
        At::Restore => focus.arranged(original, 0),
        // a draft that did not save stays, so the layout is not left looking saved
        At::Done => match save(&draft) {
            Ok(()) => focus.out(),
            Err(why) => {
                eprintln!("kanade: controls: tiles not saved: {why}");
                focus
            }
        },
        _ => focus,
    }
}

/*
 * the draft into the settings file, or no override when it is what the files below give, which are
 * the layout without it
 */
fn save(draft: &[Placed]) -> Result<(), String> {
    if draft == config::get().tiles {
        return Ok(());
    }

    let (below, _) = config::layers(false);
    let value = (draft != below.tiles).then(|| {
        Value::Array(
            draft
                .iter()
                .map(|placed| Value::String(placed.to_string()))
                .collect(),
        )
    });

    settings::set(&["controls", "tiles"], value).map_err(|why| why.to_string())?;

    match reload::reload() {
        reload::Outcome::Valid(_) => Ok(()),
        reload::Outcome::Invalid(_) => Err(String::from(
            "saved, but the config did not reload, see `kanade status`",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanade_runtime::Key;

    #[test]
    fn layouts_and_the_largest_hidden_tray_fit_the_editor() {
        let grid = tiles::ROWS as f32 * (SWITCH + SWITCH_GAP) - SWITCH_GAP;
        let height = grid + 4.0 * (BUTTON + ROW_GAP);
        assert!(height <= super::super::geometry::CONTROLS.height - 2.0 * theme::space::INSET);
        let hidden = tray(&tiles::DEFAULT[..1]).len() as f32;
        assert!(HIDDEN + hidden * (BUTTON + GAP) <= WIDTH);
    }

    #[test]
    fn keyboard_can_preview_a_layout_then_restore_the_custom_draft() {
        let custom = vec![
            Placed::parse("night-light:full").unwrap(),
            Placed::parse("dnd:icon").unwrap(),
        ];
        let focus = Focus::default().of(1, true).arrange(custom.clone());
        let original = focus.sub.clone();
        let grid = focus.grid(rows(&custom, 0, Mode::Edit), false);
        let (focus, _) = focus.step(Key::End, &grid).unwrap();
        let (focus, _) = focus.step(Key::Left, &grid).unwrap();
        let (focus, action) = focus.step(Key::Enter, &grid).unwrap();
        assert_eq!(action, Some(Act::Press(At::Layout(Layout::Studio))));
        let focus = press(focus, At::Layout(Layout::Studio));
        let studio = Layout::Studio.tiles();
        assert!(
            matches!(&focus.sub, Some(Subsurface::Arrange { draft, chosen: 0, .. }) if draft == &studio)
        );
        let grid = focus.grid(rows(&studio, 0, Mode::Edit), false);
        let (focus, _) = focus.step(Key::Right, &grid).unwrap();
        let (focus, action) = focus.step(Key::Space, &grid).unwrap();
        assert_eq!(action, Some(Act::Press(At::Restore)));
        assert_eq!(press(focus, At::Restore).sub, original);
    }

    #[test]
    fn keyboard_pairs_compact_tiles_without_losing_the_original() {
        let original = Focus::default()
            .of(1, true)
            .arrange(tiles::DEFAULT.to_vec());
        let focus = press(original.clone(), At::Compact);
        let compacted = compact(&tiles::DEFAULT).unwrap();
        assert_eq!(compacted[..2], tiles::DEFAULT[..2]);
        assert!(compacted[2..].iter().all(|p| p.size == Size::Icon));
        assert_eq!(
            focus.sub,
            original.clone().arranged(compacted.clone(), 0).sub
        );
        let focus = press(focus, At::Pick(Tile::Dnd));
        let grid = focus.grid(rows(&compacted, 3, Mode::Edit), false);
        let (focus, _) = focus.step(Key::Home, &grid).unwrap();
        let (focus, _) = focus.step(Key::Right, &grid).unwrap();
        let (focus, action) = focus.step(Key::Enter, &grid).unwrap();
        assert_eq!(action, Some(Act::Press(At::Pair)));
        let pairing = press(focus.clone(), At::Pair);
        let grid = pairing.grid(rows(&compacted, 3, Mode::Pair), false);
        assert_eq!(
            pairing.clone().step(Key::Escape, &grid).unwrap().0.sub,
            focus.sub
        );
        let (pairing, _) = pairing.step(Key::End, &grid).unwrap();
        let (pairing, action) = pairing.step(Key::Space, &grid).unwrap();
        assert_eq!(action, Some(Act::Press(At::Pick(Tile::Focus))));
        let paired = press(pairing, At::Pick(Tile::Focus));
        let Some(Subsurface::Arrange {
            draft,
            chosen: 0,
            mode: Mode::Edit,
            ..
        }) = &paired.sub
        else {
            panic!("pair should select the first tile")
        };
        assert_eq!(
            draft.iter().map(ToString::to_string).collect::<Vec<_>>(),
            [
                "dnd",
                "focus",
                "wifi",
                "bluetooth",
                "caffeine:icon",
                "night-light:icon"
            ]
        );
        assert_eq!(press(paired, At::Restore).sub, original.sub);
    }

    #[test]
    fn pair_excludes_a_target_that_would_require_a_fourth_row() {
        let draft = [
            "wifi",
            "bluetooth",
            "caffeine:full",
            "dnd:icon",
            "focus:full",
        ]
        .map(|s| Placed::parse(s).unwrap());
        assert!(tiles::fits(&draft));
        assert!(Mode::Pair.apply(&draft, 0, 3).is_none());
        assert!(
            !rows(&draft, 0, Mode::Pair)
                .into_iter()
                .flatten()
                .any(|(at, _)| at == At::Pick(Tile::Dnd))
        );
    }

    #[test]
    fn low_battery_takes_priority_over_focus_and_playback() {
        assert_eq!(suggested(true, true, true), Layout::Power);
        assert_eq!(suggested(false, true, true), Layout::Focus);
        assert_eq!(suggested(false, false, true), Layout::Studio);
        assert_eq!(suggested(false, false, false), Layout::Default);
    }

    #[test]
    fn drag_uses_tile_local_coordinates_and_applies_only_on_release() {
        let draft = tiles::DEFAULT;
        let mut active = Drag {
            tile: Tile::Wifi,
            start: Point::default(),
            resize: false,
            cancelled: false,
            preview: None,
        };
        assert_eq!(
            destination(
                &draft,
                3,
                Point {
                    x: -200.0,
                    y: -50.0
                }
            ),
            Some(0)
        );
        assert_eq!(destination(&draft, 0, Point { x: 200.0, y: 10.0 }), None);
        active.preview = active.update(&draft, 0, Point { x: 15.0, y: 65.0 });
        let mut focus = Focus::default().of(1, true).arrange(draft.to_vec());
        let original = focus.clone();
        if let Some(Subsurface::Arrange { drag, .. }) = &mut focus.sub {
            *drag = Some(active);
        }
        assert_eq!(finish(focus.clone(), Tile::Wifi, false), original);
        let (cancelled, _) = focus.clone().step(Key::Escape, &[]).unwrap();
        assert_eq!(finish(cancelled, Tile::Wifi, true), original);
        assert_eq!(
            finish(focus, Tile::Wifi, true),
            original.arranged(tiles::reordered(&draft, 0, 2).unwrap(), 2)
        );
    }

    #[test]
    fn every_tile_can_be_resized_by_dragging_when_there_is_room() {
        for tile in Tile::ALL {
            let draft = [Placed {
                tile,
                size: Size::Half,
            }];
            let active = Drag {
                tile,
                start: Point { x: 185.0, y: 20.0 },
                resize: true,
                cancelled: false,
                preview: None,
            };
            let (grown, _) = active
                .update(&draft, 0, Point { x: 185.0, y: 55.0 })
                .unwrap();
            assert_eq!(grown[0].size, Size::Full);
            let smaller = active.update(&draft, 0, Point { x: 150.0, y: 20.0 });
            assert_eq!(smaller.is_some(), tile.sizes().contains(&Size::Icon));
        }
    }

    #[test]
    fn swap_keeps_selection_and_escape_cancels_before_leaving_the_editor() {
        let focus = Focus::default()
            .of(1, true)
            .arrange(tiles::DEFAULT.to_vec());
        let swapping = press(focus.clone(), At::Swap);
        let grid = swapping.grid(rows(&tiles::DEFAULT, 0, Mode::Swap), false);
        let (cancelled, _) = swapping.clone().step(Key::Escape, &grid).unwrap();
        assert_eq!(cancelled.sub, focus.sub);
        assert!(cancelled.out().sub.is_none());
        let (next, _) = swapping.step(Key::End, &grid).unwrap();
        let (next, action) = next.step(Key::Enter, &grid).unwrap();
        assert_eq!(action, Some(Act::Press(At::Pick(Tile::Focus))));
        let next = press(next, At::Pick(Tile::Focus));
        let mut expected = tiles::DEFAULT.to_vec();
        expected.swap(0, 5);
        assert_eq!(
            next.sub,
            Some(Subsurface::Arrange {
                original: tiles::DEFAULT.to_vec(),
                draft: expected,
                chosen: 5,
                mode: Mode::Edit,
                drag: None
            })
        );
    }
}
