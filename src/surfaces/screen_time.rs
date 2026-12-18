//! Daily focused time. The list is the `ScreenTime` Service, which the worker posts.
//! This view never writes that Service and never writes the state file.

use std::time::Instant;

use chrono::NaiveDate;
use kanade_runtime::service::Service;
use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Column, Cursor, Key, Padding, Parent, Rectangle, Row, Scroll, Stack, Start, Text,
    Widget, children,
};

use crate::clock;
use crate::icon::Icon;
use crate::island::presentation::{Presentation, Surface};
use crate::island::service::IslandService;
use crate::sources::screen_time::{self, Control, Row as App, ScreenTime};
use crate::theme::space::{INSET, TARGET};
use crate::theme::{self, radius};
use crate::view;

use super::visit::Visited;
use super::{Outline, store};

const HEADER: f32 = 36.0;
const FOOTER: f32 = 36.0;
const GAP: f32 = 12.0;
const ROW: f32 = 36.0;
const ITEM_GAP: f32 = 2.0;
const ROW_INSET: f32 = 10.0;
const WHEEL: f32 = 40.0;

fn width() -> f32 {
    view::largest().width - 2.0 * INSET
}

fn room() -> f32 {
    view::largest().height - 2.0 * INSET - HEADER - FOOTER - 2.0 * GAP
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Period {
    #[default]
    Today,
    Day(NaiveDate),
    All,
    Excluded,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lookup {
    query: String,
    period: Period,
    pending: Option<String>,
    button: usize,
    confirm: bool,
    visit: u64,
    selected: usize,
    offset: f32,
}

impl Service for Lookup {
    fn new() -> Self {
        Self::default()
    }

    fn listen() {}
}

impl Visited for Lookup {
    fn visit(&self) -> u64 {
        self.visit
    }

    fn begin(visit: u64) -> Self {
        Lookup {
            visit,
            ..Self::default()
        }
    }
}

impl Lookup {
    fn rows(&self, snap: &ScreenTime, now: i64) -> Vec<App> {
        let mut rows = match self.period {
            Period::Today => shown(snap, now),
            Period::Excluded => snap
                .excluded
                .iter()
                .map(|id| App {
                    id: id.clone(),
                    seconds: 0,
                    title: None,
                })
                .collect(),
            Period::All => {
                let mut totals = std::collections::BTreeMap::<String, u64>::new();
                for row in shown(snap, now)
                    .iter()
                    .chain(snap.history.iter().flat_map(|(_, apps)| apps))
                {
                    let total = totals.entry(row.id.clone()).or_default();
                    *total = total.saturating_add(row.seconds);
                }
                totals
                    .into_iter()
                    .map(|(id, seconds)| App {
                        id,
                        seconds,
                        title: None,
                    })
                    .collect()
            }
            Period::Day(date) => snap
                .history
                .iter()
                .find(|(day, _)| *day == date)
                .map(|(_, apps)| apps.clone())
                .unwrap_or_default(),
        };
        if !self.query.is_empty() {
            let query = self.query.to_lowercase();
            rows.retain(|row| {
                let id = row.id.to_lowercase();
                query.split_whitespace().all(|term| id.contains(term))
            });
            for row in &mut rows {
                row.title = None;
            }
        }
        rows.sort_by(|a, b| b.seconds.cmp(&a.seconds).then(a.id.cmp(&b.id)));
        rows
    }

    fn filter(&mut self, key: Key, snap: &ScreenTime) -> bool {
        match key {
            Key::Left | Key::Right => {
                let periods: Vec<_> = std::iter::once(Period::Today)
                    .chain(snap.history.iter().map(|(day, _)| Period::Day(*day)))
                    .chain([Period::All, Period::Excluded])
                    .collect();
                let current = periods
                    .iter()
                    .position(|period| *period == self.period)
                    .unwrap_or(0);
                let step = if key == Key::Left {
                    1
                } else {
                    periods.len() - 1
                };
                self.period = periods[(current + step) % periods.len()];
            }
            Key::Character(c) if !c.is_control() && self.query.chars().count() < 128 => {
                self.query.push(c)
            }
            Key::Space if self.query.chars().count() < 128 => self.query.push(' '),
            Key::Backspace => {
                self.query.pop();
            }
            Key::Delete => self.query.clear(),
            _ => return false,
        }
        self.button = 0;
        self.confirm = false;
        self.pending = None;
        self.selected = 0;
        self.offset = 0.0;
        true
    }

    fn select_app(&mut self, id: String, snap: &ScreenTime) {
        self.button = 0;
        self.confirm = false;
        let exclude = self.period != Period::Excluded;
        if exclude && snap.excluded.len() >= screen_time::MAX_EXCLUDED {
            self.pending = None;
        } else if self.pending.as_ref() == Some(&id) {
            self.pending = None;
            screen_time::exclude(id, exclude);
        } else {
            self.pending = Some(id);
        }
    }

    fn activate(&mut self, button: usize, snap: &ScreenTime) {
        if button == 0 {
            let rows = self.rows(snap, clock::unix_seconds());
            if let Some(row) = rows.get(self.selected.min(rows.len().saturating_sub(1))) {
                self.select_app(row.id.clone(), snap);
            }
            return;
        }
        self.pending = None;
        let confirmed = self.confirm;
        self.confirm = false;
        self.button = button;
        match button {
            1 => {
                self.filter(Key::Left, snap);
            }
            2 => screen_time::control(Control::Pause(!snap.paused)),
            3 if confirmed => {
                self.period = Period::Today;
                self.query.clear();
                screen_time::control(Control::Clear);
            }
            3 => self.confirm = true,
            _ => (),
        }
    }

    fn bounded(mut self, count: usize, content: f32) -> Lookup {
        self.selected = self.selected.min(count.saturating_sub(1));
        self.offset = self.offset.clamp(0.0, most(content));

        self
    }

    fn step(mut self, key: Key, count: usize, content: f32) -> Option<Lookup> {
        self.pending = None;
        let last = count.saturating_sub(1);

        match key {
            Key::Tab | Key::BackTab => {
                self.button = (self.button + if key == Key::Tab { 1 } else { 3 }) % 4;
                return Some(self);
            }
            Key::Up => self.selected = self.selected.saturating_sub(1),
            Key::Down => self.selected = (self.selected + 1).min(last),
            Key::Home => self.selected = 0,
            Key::End => self.selected = last,
            _ => return None,
        }

        self.button = 0;
        self.offset = reveal(self.offset, self.selected, content);

        Some(self)
    }

    fn wheel(mut self, lines: f32, count: usize, content: f32) -> Lookup {
        self.button = 0;
        self.confirm = false;
        self.pending = None;
        self.offset = (self.offset + lines * WHEEL).clamp(0.0, most(content));

        if count > 0 {
            let first = (self.offset / (ROW + ITEM_GAP)).floor() as usize;
            let last = ((self.offset + room()) / (ROW + ITEM_GAP) - 1.0)
                .ceil()
                .max(0.0) as usize;

            let max = last.min(count - 1);
            let min = first.min(max);
            self.selected = self.selected.clamp(min, max);
        }

        self
    }
}

fn most(content: f32) -> f32 {
    (content - room()).max(0.0)
}

fn reveal(offset: f32, selected: usize, content: f32) -> f32 {
    let top = selected as f32 * (ROW + ITEM_GAP);

    offset
        .max(top + ROW - room())
        .min(top)
        .clamp(0.0, most(content))
}

pub fn surface(_monitor: &str, visit: u64) -> Rectangle {
    let now = clock::unix_seconds();
    let snap = ScreenTime::read();
    let lookup = Lookup::read().of(visit);
    let rows = lookup.rows(&snap, now);
    let lookup = lookup.bounded(rows.len(), content(rows.len()));
    let shape = view::largest();
    let total = rows.iter().map(|row| row.seconds).sum();

    Rectangle::new()
        .width(shape.width)
        .height(shape.height)
        .padding(INSET)
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::Region, "screen time"))
        .child(
            Column::new(vec![
                Box::new(view::rise(0, header(total, &lookup, &snap))) as Box<dyn Widget>,
                Box::new(view::rise(1, list(&rows, &lookup))),
                Box::new(view::rise(2, footer(&lookup, &snap))),
            ])
            .width(width())
            .gap(GAP),
        )
}

pub fn key(monitor: &str, key: Key) -> bool {
    let visit = {
        let island = IslandService::read();

        if island.presentation(monitor) != Presentation::Expanded(Surface::ScreenTime) {
            return false;
        }

        island.visit()
    };

    let snap = ScreenTime::read();
    let mut lookup = Lookup::read().of(visit);
    if key == Key::Enter || (key == Key::Space && lookup.button != 0) {
        lookup.activate(lookup.button, &snap);
    } else if !lookup.filter(key, &snap) {
        lookup.confirm = false;
        let count = lookup.rows(&snap, clock::unix_seconds()).len();
        let content = content(count);
        let Some(next) = lookup.bounded(count, content).step(key, count, content) else {
            return false;
        };
        lookup = next;
    }
    drop(snap);
    store(lookup);
    IslandService::write().attend(monitor, Instant::now());

    true
}

fn wheel(lines: f32) {
    let visit = IslandService::read().visit();
    let lookup = Lookup::read().of(visit);
    let count = lookup
        .rows(&ScreenTime::read(), clock::unix_seconds())
        .len();
    let content = content(count);
    store(lookup.bounded(count, content).wheel(lines, count, content));
}

fn content(count: usize) -> f32 {
    if count == 0 {
        0.0
    } else {
        count as f32 * ROW + (count - 1) as f32 * ITEM_GAP
    }
}

fn shown(snap: &ScreenTime, now: i64) -> Vec<App> {
    let mut rows = snap.rows.clone();
    let extra = snap
        .open_since
        .filter(|since| now > *since)
        .map(|since| (now - since) as u64)
        .unwrap_or(0);

    if let Some(id) = &snap.open_id {
        if let Some(row) = rows.iter_mut().find(|row| row.id == *id) {
            row.seconds = row.seconds.saturating_add(extra);
            if row.title.is_none() {
                row.title = snap.open_title.clone();
            }
        } else {
            rows.push(App {
                id: id.clone(),
                seconds: extra,
                title: snap.open_title.clone(),
            });
        }
    }

    rows
}

fn header(total: u64, lookup: &Lookup, snap: &ScreenTime) -> Rectangle {
    let action;
    let hint: &str = if let Some(id) = &lookup.pending {
        action = if lookup.period == Period::Excluded {
            format!("Resume tracking {id}?")
        } else {
            format!("Exclude and erase all days for {id}?")
        };
        &action
    } else if lookup.confirm {
        "Clear all days?"
    } else if lookup.query.is_empty() {
        if lookup.period == Period::Excluded {
            "Enter to resume tracking"
        } else if snap.excluded.len() >= screen_time::MAX_EXCLUDED {
            "Right from Today to manage"
        } else {
            "Type to filter · Enter to exclude"
        }
    } else {
        &lookup.query
    };
    let status = if snap.unsaved {
        String::from("Changes not saved")
    } else if lookup.period == Period::Excluded {
        format!("{} excluded", snap.excluded.len())
    } else if snap.excluded.len() >= screen_time::MAX_EXCLUDED {
        String::from("Exclusions full")
    } else {
        spent(total)
    };
    Rectangle::new()
        .width(width())
        .height(HEADER)
        .align_child(Start, Center)
        .child(
            Row::new(vec![
                Box::new(Icon::Stopwatch.draw(18.0)) as Box<dyn Widget>,
                Box::new(
                    Text::new(format!("{status}  ·  {hint}"))
                        .elide()
                        .size(theme::text::TITLE)
                        .color(theme::island().on_surface)
                        .weight(theme::text::MEDIUM),
                ),
            ])
            .width(Parent)
            .gap(8.0)
            .align(Center),
        )
}

fn footer(lookup: &Lookup, snap: &ScreenTime) -> Row {
    let date = match lookup.period {
        Period::Today => String::from("Today"),
        Period::Day(date) => date.to_string(),
        Period::All => String::from("All days"),
        Period::Excluded => String::from("Excluded"),
    };
    let visit = lookup.visit;
    let button = |index: usize, label: &str| {
        let focused = lookup.button == index;
        Rectangle::new()
            .width((width() - 2.0 * GAP) / 3.0)
            .height(FOOTER)
            .radius(theme::panel_radius(radius::ROW))
            .fill(theme::island().surface_container_high)
            .cursor(Cursor::Pointer)
            .border_if(focused)
            .align_child(Center, Center)
            .semantics(|| {
                Semantics::new(Role::Button, ["list", "date", "recording", "clear"][index])
                    .label(label)
                    .focused(focused)
            })
            .on_click(super::on_left(move || {
                if IslandService::read().visit() != visit {
                    return;
                }
                let mut lookup = Lookup::read().of(visit);
                lookup.activate(index, &ScreenTime::read());
                store(lookup);
            }))
            .child(
                Text::new(label)
                    .size(theme::text::LABEL)
                    .color(theme::island().on_surface)
                    .elide(),
            )
    };
    Row::new(children![
        button(1, &format!("‹ {date} ›")),
        button(2, if snap.paused { "Resume" } else { "Pause" }),
        button(
            3,
            if lookup.confirm {
                "Confirm clear"
            } else {
                "Clear all"
            }
        )
    ])
    .gap(GAP)
}

fn list(rows: &[App], lookup: &Lookup) -> Stack {
    if rows.is_empty() {
        return Stack::new(children![
            Rectangle::new()
                .width(width())
                .height(room())
                .align_child(Center, Center)
                .child(
                    Text::new(if !lookup.query.is_empty() {
                        "No matching apps"
                    } else if lookup.period == Period::Excluded {
                        "No excluded apps"
                    } else {
                        "No focused time"
                    })
                    .size(theme::text::BODY)
                    .color(theme::island().on_surface_variant),
                )
        ]);
    }

    let content = content(rows.len());
    let from = lookup.offset;
    let to = lookup.offset + room();
    let shown: Vec<Box<dyn Widget>> = rows
        .iter()
        .enumerate()
        .map(|(at, row)| (at, row, at as f32 * (ROW + ITEM_GAP)))
        .filter(|(_, _, top)| top + ROW > from && *top < to)
        .map(|(at, row, top)| {
            let fade = super::edge_fade(top, ROW, lookup.offset, room());

            Box::new(
                line(row, lookup, at)
                    .opacity(fade)
                    .translate(0.0, top - lookup.offset),
            ) as Box<dyn Widget>
        })
        .collect();

    let listed = content.min(room());
    let viewport = Rectangle::new()
        .width(width())
        .height(listed)
        .clip()
        .align_child(Start, Start)
        .semantics(|| Semantics::new(Role::List, "apps"))
        .on_scroll(|Scroll { y, .. }| wheel(y))
        .child(Stack::new(shown).width(width()).height(listed));

    let mut layers = children![viewport];
    let most = most(content);

    if most > 0.0 {
        let length = (room() * room() / content).max(TARGET);
        let at = (room() - length) * lookup.offset / most;

        layers.push(Box::new(
            Rectangle::new()
                .width(3.0)
                .height(length)
                .radius(radius::HAIRLINE)
                .fill(theme::island().surface_container_high)
                .translate(width() + 7.0, at),
        ));
    }

    Stack::new(layers).width(width()).height(room())
}

fn line(row: &App, lookup: &Lookup, at: usize) -> Rectangle {
    let pending = lookup.pending.as_ref() == Some(&row.id);
    let name = if pending {
        &row.id
    } else {
        row.title.as_deref().unwrap_or(&row.id)
    };
    let label = if pending {
        String::from("Confirm")
    } else if lookup.period == Period::Excluded {
        String::from("Resume")
    } else {
        spent(row.seconds)
    };
    let visit = lookup.visit;
    let period = lookup.period;
    let id = row.id.clone();

    Rectangle::new()
        .width(width())
        .height(ROW)
        .radius(theme::panel_radius(radius::ROW))
        .identity(&row.id)
        .padding(Padding {
            top: 0.0,
            right: ROW_INSET,
            bottom: 0.0,
            left: ROW_INSET,
        })
        .align_child(Start, Center)
        .border_if(lookup.button == 0 && at == lookup.selected)
        .semantics(|| {
            Semantics::new(Role::Button, "app")
                .label(&row.id)
                .focused(lookup.button == 0 && at == lookup.selected)
        })
        .cursor(Cursor::Pointer)
        .on_click(super::on_left(move || {
            if IslandService::read().visit() != visit {
                return;
            }
            let mut lookup = Lookup::read().of(visit);
            if lookup.period == period {
                lookup.selected = at;
                lookup.select_app(id.clone(), &ScreenTime::read());
                store(lookup);
            }
        }))
        .child(
            Row::new(vec![
                Box::new(
                    Text::new(name)
                        .size(theme::text::BODY)
                        .color(theme::island().on_surface)
                        .elide(),
                ) as Box<dyn Widget>,
                Box::new(
                    Text::new(label)
                        .size(theme::text::LABEL)
                        .color(theme::island().on_surface_variant)
                        .weight(theme::text::MEDIUM),
                ),
            ])
            .width(Parent)
            .gap(12.0)
            .align(Center),
        )
}

fn spent(seconds: u64) -> String {
    let minutes = seconds / 60;
    let hours = minutes / 60;

    if hours > 0 {
        format!("{hours}h {:02}m", minutes % 60)
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        format!("{seconds}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_days_combines_live_time_and_filters_without_titles() {
        let app = App {
            id: "org.Terminal".into(),
            seconds: 30,
            title: Some("secret".into()),
        };
        let snap = ScreenTime {
            open_id: Some(app.id.clone()),
            open_since: Some(10),
            rows: vec![app.clone()],
            history: vec![(NaiveDate::default(), vec![app])],
            excluded: [String::from("private")].into(),
            ..ScreenTime::default()
        };
        let mut lookup = Lookup::begin(1);
        lookup.filter(Key::Right, &snap);
        assert_eq!(lookup.rows(&snap, 15)[0].id, "private");
        lookup.filter(Key::Right, &snap);
        lookup.query = "TERM  org".into();
        let rows = lookup.rows(&snap, 15);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].seconds, 65);
        assert_eq!(rows[0].title, None);
        lookup.query = "secret".into();
        assert!(lookup.rows(&snap, 15).is_empty());
    }

    #[test]
    fn exclusion_confirmation_follows_id_and_cancels_on_filter_change() {
        let snap = ScreenTime::default();
        let mut lookup = Lookup::begin(1);
        lookup.select_app("first".into(), &snap);
        lookup.select_app("second".into(), &snap);
        assert_eq!(lookup.pending.as_deref(), Some("second"));
        lookup.filter(Key::Right, &snap);
        assert!(lookup.pending.is_none());
    }

    #[test]
    fn date_and_app_filters_compose_and_wrap() {
        let date = NaiveDate::from_ymd_opt(2026, 8, 14).unwrap();
        let snap = ScreenTime {
            open_id: Some("browser".into()),
            open_since: Some(10),
            history: vec![(
                date,
                vec![App {
                    id: "Terminal".into(),
                    seconds: 42,
                    title: None,
                }],
            )],
            ..ScreenTime::default()
        };
        let mut lookup = Lookup::begin(1);
        assert_eq!(lookup.rows(&snap, 15)[0].seconds, 5);
        for c in "ter".chars() {
            assert!(lookup.filter(Key::Character(c), &snap));
        }
        assert!(lookup.rows(&snap, 15).is_empty());
        lookup.filter(Key::Left, &snap);
        assert_eq!(lookup.rows(&snap, 15)[0].seconds, 42);
        lookup.filter(Key::Right, &snap);
        assert_eq!(lookup.period, Period::Today);
        assert!(lookup.of(2).query.is_empty());
    }

    #[test]
    fn wheel_clamps_safely_when_offset_exceeds_single_row() {
        let lookup = Lookup::begin(1).wheel(10.0, 1, room() + 4.0 * (ROW + ITEM_GAP));
        assert_eq!(lookup.selected, 0);
    }
}
