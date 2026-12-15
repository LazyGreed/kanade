//! The Island at Rest, its time Peek and the Tray strip's lead.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use kanade_runtime::service::Service;
use kanade_runtime::{
    Center, Column, Monitor, Monitors, Padding, Parent, Rectangle, Row, Size, Start, Text, Widget,
    children,
};

use crate::clock::{self, Hours};
use crate::config::{self, Config};
use crate::icon::Icon;
use crate::island::activity::Activity;
use crate::island::geometry::{self, Shape};
use crate::island::motion::Mode;
use crate::island::presentation::{Content, Presentation};
use crate::modules;
use crate::sources::battery::BatteryLevel;
use crate::sources::calendar;
use crate::sources::weather::Weather;
use crate::surfaces;
use crate::theme;

use super::forms::sized;
use super::satellites::abbreviation;
use super::shape::{peek, shape, upright};
use super::standing;
use super::status::battery_icon;

/*
 * the local time, as this monitor's `clock` reads it, if `rest.clock` shows it, then with
 * `rest.battery` the battery's percent; an Activity's small form crossfades over it, and only a
 * window that draws it redraws when the minute turns. With neither it draws nothing, and the
 * Island hides (`bare`)
 */
pub(super) fn rest(monitor: &str, content: &Content) -> Option<Rectangle> {
    if content.presentation != Presentation::Rest {
        return None;
    }

    let config = config::on(monitor);

    // reading the level only when shown keeps the Rest of one without it from waking on a change
    let level = shown(config.rest.battery);

    if upright() {
        return Some(standing::rest(monitor, level));
    }

    // `bar.on`: the time and date leading along a bar, the battery trailing
    if super::bar::on() {
        return Some(super::bar::rest(monitor, level));
    }

    let row = |level: Option<Charge>| {
        let mut items: Vec<Box<dyn Widget>> = Vec::new();
        let island = theme::island();

        if config.rest.clock {
            items.push(Box::new(
                Text::new(clock::now(config.clock))
                    .tabular()
                    .size(theme::text::LABEL)
                    .color(island.on_surface)
                    .weight(theme::text::SEMIBOLD),
            ));
        }

        if config.rest.clock && level.is_some() {
            items.push(Box::new(rest_separator(island.on_surface_variant)));
        }

        if let Some(charge) = level {
            items.push(Box::new(battery_readout(charge)));
        }

        Row::new(items).gap(7.0).align(Center)
    };

    // the dots take room from the form: the battery is the first to go where the rest no longer fits
    let full = row(level);
    let room = shape(Presentation::Rest).width - 2.0 * geometry::REST_MARGIN;
    let row = if level.is_some() && overflows(Widget::width(&full), room) {
        row(None)
    } else {
        full
    };

    Some(
        sized(Presentation::Rest)
            .align_child(Center, Center)
            .child(row),
    )
}

// whether a laid-out length, as the widgets know it, is longer than the `room` it goes in
pub(super) fn overflows(length: Size, room: f32) -> bool {
    matches!(length, Size::Fixed(length) if length > room)
}

// the battery as Rest and its Peek show it
#[derive(Clone, Copy)]
pub(super) struct Charge {
    pub(super) percent: u8,

    // on the mains, so a bolt comes before the percent
    pub(super) charging: bool,
}

// the battery as `enabled` asks and the machine has; reading it only then keeps a Rest without it from waking on a change
pub(super) fn shown(enabled: bool) -> Option<Charge> {
    let level = (enabled && modules::on("battery")).then(|| *BatteryLevel::read())?;

    Some(Charge {
        percent: level.percent?,
        charging: level.charging,
    })
}

// visual state for the Rest battery indicator: charging green, critical red, low amber, or quiet
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RestBatteryState {
    Charging,
    Critical,
    Low,
    Normal,
}

fn rest_battery_state(charge: Charge) -> RestBatteryState {
    if charge.charging {
        RestBatteryState::Charging
    } else if charge.percent <= 10 {
        RestBatteryState::Critical
    } else if charge.percent <= 20 {
        RestBatteryState::Low
    } else {
        RestBatteryState::Normal
    }
}

// subtle 3px dot divider between clock and battery in the Rest pill
fn rest_separator(color: kanade_runtime::Color) -> Rectangle {
    Rectangle::new()
        .width(3.0)
        .height(3.0)
        .radius(1.5)
        .fill(theme::faded(color, 0.35))
}

// the one accent a charge earns, none while it is ordinary: what a bar's dot rhythm marks
pub(super) fn charge_accent(charge: Charge) -> Option<kanade_runtime::Color> {
    match rest_battery_state(charge) {
        RestBatteryState::Charging => Some(theme::signals().privacy),
        RestBatteryState::Critical => Some(theme::signals().critical),
        RestBatteryState::Low => Some(theme::signals().warning),
        RestBatteryState::Normal => None,
    }
}

const PULSE: Duration = Duration::from_millis(600);

#[derive(Default)]
struct BatteryPulse {
    previous: Option<RestBatteryState>,
    started: Option<Instant>,
}

impl BatteryPulse {
    fn sample(&mut self, state: RestBatteryState, motion: Mode, now: Instant) -> Option<f32> {
        let previous = self.previous.replace(state);
        if motion == Mode::Reduced {
            self.started = None;
        } else if previous.is_some_and(|old| old != state) {
            self.started = Some(now);
        }

        let elapsed = now.saturating_duration_since(self.started?);
        if elapsed >= PULSE {
            self.started = None;
            return None;
        }
        let phase = std::f32::consts::PI * elapsed.div_duration_f32(PULSE);
        Some(1.0 - 0.3 * phase.sin().powi(2))
    }
}

thread_local! {
    static PULSES: RefCell<HashMap<String, BatteryPulse>> = RefCell::default();
}

pub(super) fn battery_tones(charge: Charge) -> (kanade_runtime::Color, kanade_runtime::Color) {
    let island = theme::island();
    let icon_tone = charge_accent(charge).unwrap_or(island.on_surface_variant);
    let text_tone = match rest_battery_state(charge) {
        RestBatteryState::Critical | RestBatteryState::Low => icon_tone,
        _ => island.on_surface_variant,
    };
    let opacity = super::shape::drawn_output().and_then(|(output, _)| {
        PULSES.with_borrow_mut(|pulses| {
            pulses.entry(output).or_default().sample(
                rest_battery_state(charge),
                config::get().island.motion,
                Instant::now(),
            )
        })
    });
    if let Some(opacity) = opacity {
        kanade_runtime::request_frame();
        (theme::faded(icon_tone, opacity), text_tone)
    } else {
        (icon_tone, text_tone)
    }
}

pub(super) fn battery_readout(charge: Charge) -> Row {
    let (icon_tone, text_tone) = battery_tones(charge);
    let mut parts: Vec<Box<dyn Widget>> = Vec::new();

    if charge.charging {
        parts.push(Box::new(Icon::Bolt.on(geometry::BOLT, icon_tone)));
    }

    parts.push(Box::new(
        Text::new(format!("{}%", charge.percent))
            .tabular()
            .size(theme::text::LABEL_SMALL)
            .color(text_tone)
            .weight(theme::text::SEMIBOLD),
    ));
    parts.push(Box::new(battery_icon(20.0, charge.percent, icon_tone)));

    Row::new(parts).gap(4.0).align(Center)
}

/*
 * whether Rest on `monitor` has nothing to show, no clock and no battery: the Island then slides
 * past its edge when idle, as `island.autohide` does, and comes back as the pointer touches it
 */
pub(super) fn bare(monitor: &str) -> bool {
    config::on(monitor).rest.bare(has_battery())
}

pub(super) fn has_battery() -> bool {
    modules::on("battery") && BatteryLevel::read().present()
}

/*
 * the Tray-leading Peek shows time, date, configured battery percentage, weather and next event.
 * Sources are read only while shown, so disabled slots do not wake the Island; `slots` sets its room
 */
pub(crate) fn time_peek(monitor: &str, slots: bool) -> Rectangle {
    let config = config::on(monitor);
    let island = theme::island();
    let today = clock::today();

    let mut line = children![
        Text::new(today.format("%a %-d %b").to_string())
            .size(theme::text::LABEL_SMALL)
            .color(island.on_surface_variant)
            .weight(theme::text::MEDIUM),
    ];

    if config.rest.weather && modules::on("weather") {
        let weather = Weather::read();

        if let Some(current) = weather.forecast.as_ref().map(|forecast| &forecast.current) {
            line.push(Box::new(
                Row::new(children![
                    surfaces::weather::icon(current.condition, current.day)
                        .on(12.0, island.on_surface_variant),
                    Text::new(config.units.temperature(current.temperature))
                        .tabular()
                        .size(theme::text::LABEL_SMALL)
                        .color(island.on_surface_variant)
                        .weight(theme::text::MEDIUM),
                ])
                .gap(3.0)
                .align(Center),
            ));
        }
    }

    if config.rest.agenda
        && modules::on("calendar")
        && let Some(next) = next_event(today, clock::unix_seconds(), config.clock)
    {
        line.push(Box::new(agenda_line(next).color(island.on_surface).elide()));
    }

    let mut head = children![
        Text::new(clock::now(config.clock))
            .tabular()
            .size(theme::text::LABEL)
            .color(island.on_surface)
            .weight(theme::text::SEMIBOLD),
    ];

    let level = shown(config.rest.peek_battery);

    if let Some(charge) = level {
        head.push(Box::new(battery_readout(charge)));
    }

    // the room after it holds the slots, or ends the strip as round as it began
    let after = if slots {
        geometry::TIME_GAP
    } else {
        geometry::TIME_INSET
    };

    Rectangle::new()
        .width(geometry::TIME_INSET + peek().width() + after)
        .height(Parent)
        .padding(Padding {
            left: geometry::TIME_INSET,
            right: after,
            ..Padding::default()
        })
        .align_child(Start, Center)
        .child(
            Column::new(children![
                Row::new(head).gap(geometry::HEAD_GAP).align(Center),
                Row::new(line).gap(geometry::LINE_GAP).align(Center),
            ])
            .gap(2.0),
        )
}

// the next of today's timed events not over yet, the one under way included: its start, then its title
fn next_event(today: NaiveDate, now: i64, hours: Hours) -> Option<String> {
    next_event_in(&calendar::upcoming(today), now, hours)
}

fn next_event_in(events: &[calendar::Occurrence], now: i64, hours: Hours) -> Option<String> {
    events
        .iter()
        .find(|event| !event.all_day && event.span.1.max(event.span.0 + 1) > now)
        .map(|next| format!("{} {}", clock::time(next.start.time(), hours), next.title))
}

fn agenda_line(label: String) -> Text {
    Text::new(label)
        .tabular()
        .size(theme::text::LABEL_SMALL)
        .weight(theme::text::MEDIUM)
}

/*
 * the width the time's Peek gives today's next event on each output showing it: its Tray strip is
 * as wide as its lead needs. Written by `measure_agenda`, which the Island's sizes follow, never
 * by a view
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agenda(HashMap<String, u16>);

impl Agenda {
    // the width on this output, none for no event or the setting off
    pub fn on(&self, monitor: &str) -> u16 {
        self.0.get(monitor).copied().unwrap_or(0)
    }
}

impl Service for Agenda {
    fn new() -> Self {
        Agenda::default()
    }

    fn listen() {}
}

/*
 * measures the next event's line on each output that shows it, to the most the strip gives it in
 * the largest body that output holds (`fits`). It arms the clock's minute timer when a connected
 * output shows the agenda, even if no window draws the time, so an ended event stops taking room
 */
pub(crate) fn measure_agenda(fits: &HashMap<String, Shape>) {
    let now = clock::unix_seconds();
    let config = config::get();
    let monitors = Monitors::read();
    let agenda_enabled = wants_agenda_clock(modules::on("calendar"), &config, monitors.all());
    let today = if agenda_enabled {
        // Agenda width depends on time even when no Rest or Tray currently draws the clock.
        let _ = clock::now(config.clock);
        clock::local_time(now).map(|time| time.date())
    } else {
        None
    };
    let events = today.map(calendar::upcoming);
    let widths = events.as_deref().map_or_else(HashMap::new, |events| {
        agenda_widths(monitors.all(), &config, fits, now, events)
    });

    let next = Agenda(widths);

    if *Agenda::read() != next {
        *Agenda::write() = next;
    }
}

fn wants_agenda_clock(calendar: bool, config: &Config, monitors: &[Monitor]) -> bool {
    calendar
        && monitors
            .iter()
            .any(|monitor| config.on(&monitor.name).rest.agenda)
}

fn agenda_widths(
    monitors: &[Monitor],
    config: &Config,
    fits: &HashMap<String, Shape>,
    now: i64,
    events: &[calendar::Occurrence],
) -> HashMap<String, u16> {
    monitors
        .iter()
        .filter_map(|monitor| {
            let on = config.on(&monitor.name);
            let label = next_event_in(events, now, on.clock).filter(|_| on.rest.agenda)?;
            let most = geometry::agenda_most(fits.get(&monitor.name)?.width);

            match agenda_line(label).width() {
                Size::Fixed(width) => Some((monitor.name.clone(), (width.ceil() as u16).min(most))),
                _ => None,
            }
        })
        .collect()
}

/*
 * stand-in content until the sources and the Surfaces draw their own: names the Activity
 * a small form shows, or the open Surface, so the crossfade and the clipping can be seen. Short,
 * so sized to its letters and centered
 */
pub(super) fn placeholder(content: &Content) -> Option<Rectangle> {
    let name = |activity: &Option<Activity>| {
        activity.as_ref().map_or_else(String::new, |activity| {
            format!("{} {}", activity.kind().name(), activity.id().key())
        })
    };

    let (label, size) = match content.presentation {
        Presentation::Rest | Presentation::Tray(_) => return None,
        // an upright Compact has room for the Kind's letters only
        Presentation::Compact if upright() => (
            content
                .activity
                .as_ref()
                .map_or("", |activity| abbreviation(activity.kind()))
                .to_owned(),
            theme::text::LABEL,
        ),
        Presentation::Compact => (name(&content.activity), theme::text::LABEL),
        // `split` draws both segments, each its own form
        Presentation::Split => return None,
        Presentation::Peek => (name(&content.activity), theme::text::BODY_LARGE),
        Presentation::Expanded(surface) => (format!("{surface:?}"), theme::text::TITLE_LARGE),
    };

    Some(
        sized(content.presentation)
            .align_child(Center, Center)
            .child(
                Text::new(label)
                    .size(size)
                    .color(theme::island().on_surface)
                    .weight(theme::text::MEDIUM),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_clock_agenda_width_clears_after_an_event_ends() {
        let monitor = Monitor {
            name: "eDP-1".into(),
            width: 1920,
            height: 1080,
        };
        let mut config = Config::default();
        config.rest.clock = false;
        config.rest.agenda = true;
        let fits = HashMap::from([(
            monitor.name.clone(),
            Shape {
                width: 900.0,
                height: 600.0,
                radius: 28.0,
            },
        )]);
        let start = NaiveDate::from_ymd_opt(2026, 10, 11)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let event = calendar::Occurrence {
            title: "Meeting".into(),
            location: None,
            start,
            end: start + chrono::Duration::minutes(1),
            span: (1_000, 1_060),
            all_day: false,
            added: None,
            repeat: None,
            alarms: Vec::new(),
        };

        let before = agenda_widths(
            std::slice::from_ref(&monitor),
            &config,
            &fits,
            1_000,
            std::slice::from_ref(&event),
        );
        assert!(before.get(&monitor.name).is_some_and(|width| *width > 0));

        let after = agenda_widths(
            std::slice::from_ref(&monitor),
            &config,
            &fits,
            1_060,
            std::slice::from_ref(&event),
        );
        assert!(after.is_empty());
    }

    #[test]
    fn agenda_timer_demand_follows_visible_agenda_outputs_not_clock_visibility() {
        let monitor = Monitor {
            name: "eDP-1".into(),
            width: 1920,
            height: 1080,
        };
        let mut config = Config::default();
        config.rest.clock = false;
        config.rest.agenda = true;

        assert!(wants_agenda_clock(
            true,
            &config,
            std::slice::from_ref(&monitor)
        ));
        assert!(!wants_agenda_clock(true, &config, &[]));
        assert!(!wants_agenda_clock(
            false,
            &config,
            std::slice::from_ref(&monitor)
        ));

        config.rest.agenda = false;
        assert!(!wants_agenda_clock(
            true,
            &config,
            std::slice::from_ref(&monitor)
        ));
    }

    #[test]
    fn rest_battery_state_classifies_charging_and_thresholds() {
        assert_eq!(
            rest_battery_state(Charge {
                percent: 5,
                charging: true,
            }),
            RestBatteryState::Charging
        );
        assert_eq!(
            rest_battery_state(Charge {
                percent: 10,
                charging: false,
            }),
            RestBatteryState::Critical
        );
        assert_eq!(
            rest_battery_state(Charge {
                percent: 18,
                charging: false,
            }),
            RestBatteryState::Low
        );
        assert_eq!(
            rest_battery_state(Charge {
                percent: 72,
                charging: false,
            }),
            RestBatteryState::Normal
        );
    }

    #[test]
    fn battery_pulses_only_on_state_changes_and_settles() {
        use RestBatteryState::*;

        let mut pulse = BatteryPulse::default();
        let now = Instant::now();
        let level = |percent| {
            rest_battery_state(Charge {
                percent,
                charging: false,
            })
        };
        assert_eq!(pulse.sample(level(22), Mode::Spring, now), None);
        assert_eq!(pulse.sample(level(21), Mode::Spring, now), None);
        assert_eq!(pulse.sample(level(20), Mode::Spring, now), Some(1.0));
        let middle = now + PULSE / 2;
        assert_eq!(pulse.sample(level(19), Mode::Spring, middle), Some(0.7));
        let later = now + PULSE;
        assert_eq!(pulse.sample(Low, Mode::Spring, later), None);
        assert!(pulse.sample(Critical, Mode::Spring, later).is_some());
        let end = later + PULSE;
        assert!(pulse.sample(Charging, Mode::Spring, end).is_some());
        assert_eq!(pulse.sample(Charging, Mode::Reduced, end), None);
        assert_eq!(pulse.sample(Normal, Mode::Reduced, end), None);
        assert_eq!(pulse.sample(Normal, Mode::Spring, end), None);
    }

    #[test]
    fn overflows_checks_fixed_size_against_room() {
        assert!(overflows(Size::Fixed(140.0), 120.0));
        assert!(!overflows(Size::Fixed(120.0), 120.0));
        assert!(!overflows(Size::Fixed(90.0), 120.0));
    }
}
