//! The forms of the status Activities: timer, battery, workspace, level and mode.

use std::time::Instant;

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Color, Column, End, Padding, Parent, Rectangle, Row, Size, Stack, Start, Text, Widget,
    children,
};

use crate::icon::Icon;
use crate::island::activity::{
    Action, Charge, Countdown, Device, Layout, Mode, Round, Volume, Workspace,
};
use crate::island::presentation::Presentation;
use crate::sources::timer;
use crate::theme::{self, ThemeRoles};

use super::forms::{Pills, action_pill, pill_button, sized};
use super::shape::{shape, upright};
use super::standing;

// active timer reads in Apple Dynamic Island warm amber; muted while paused
pub(super) fn timer_tone(countdown: &Countdown) -> Color {
    match countdown.paused {
        Some(_) => theme::island().on_surface_variant,
        None => theme::signals().warning,
    }
}

// A fixed clock width keeps the words in place as the timer ticks.
pub(super) fn compact_timer_width(countdown: &Countdown, round: Option<&Round>) -> f32 {
    let (icon, _, inset, clock) =
        timer_dimensions(Presentation::Compact, countdown.length.as_secs() >= 3600).unwrap();
    let title = timer_title(countdown, round, Presentation::Compact);
    let Size::Fixed(words) = Text::new(title)
        .size(theme::text::LABEL)
        .weight(theme::text::SEMIBOLD)
        .width()
    else {
        unreachable!("text measures a fixed width")
    };
    2.0 * inset + icon + clock + 2.0 * TIMER_GAP + words
}

fn timer_title(countdown: &Countdown, round: Option<&Round>, presentation: Presentation) -> String {
    match (countdown.paused, round, presentation) {
        (Some(_), Some(round), Presentation::Compact) => {
            format!("{} paused", timer::phase(round.phase))
        }
        (Some(_), None, Presentation::Compact) => String::from("Paused"),
        (_, Some(round), _) => String::from(timer::phase(round.phase)),
        (_, None, _) => String::from("Timer"),
    }
}

const TIMER_GAP: f32 = 6.0;

fn timer_dimensions(presentation: Presentation, hours: bool) -> Option<(f32, f32, f32, f32)> {
    Some(match (presentation, hours) {
        (Presentation::Compact, false) => (18.0, theme::text::BODY_LARGE, 15.0, 44.0),
        (Presentation::Compact, true) => (18.0, theme::text::BODY_LARGE, 15.0, 64.0),
        (Presentation::Peek, false) => (24.0, theme::text::TITLE_LARGE, 16.0, 52.0),
        (Presentation::Peek, true) => (24.0, theme::text::BODY_LARGE, 12.0, 74.0),
        _ => return None,
    })
}

pub(super) fn timer(
    presentation: Presentation,
    countdown: &Countdown,
    round: Option<&Round>,
    actions: &[Action],
    now: Instant,
) -> Option<Rectangle> {
    if presentation == Presentation::Compact && upright() {
        return Some(standing::timer(countdown, now));
    }

    // hh:mm:ss once the timer was started for an hour or more, mm:ss below
    let hours = countdown.length.as_secs() >= 3600;

    let (icon, size, inset, clock) = timer_dimensions(presentation, hours)?;

    let gap = if presentation == Presentation::Peek && hours {
        4.0
    } else {
        TIMER_GAP
    };
    let pills: Vec<Rectangle> = match presentation {
        Presentation::Peek => actions
            .iter()
            .map(|action| {
                let pills = Pills {
                    actions,
                    subject: "",
                    act: timer::act,
                };

                let island = theme::island();
                let target = theme::space::TARGET;
                if timer::is_main(&action.key) {
                    let icon = if countdown.paused.is_some() {
                        Icon::Play
                    } else {
                        Icon::Pause
                    };
                    pill_button(action, &pills, target, island.primary)
                        .child(icon.on(14.0, island.on_primary))
                } else if action.key == "stop" {
                    let stop = Rectangle::new()
                        .width(10.0)
                        .height(10.0)
                        .radius(2.0)
                        .fill(island.on_surface);
                    pill_button(action, &pills, target, island.surface_container_high).child(stop)
                } else {
                    action_pill(action, &pills)
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    let taken: f32 = pills
        .iter()
        .map(|pill| match Widget::width(pill) {
            Size::Fixed(width) => width + gap,
            _ => 0.0,
        })
        .sum();

    // Leave room for the duration or round when Extend or Skip is available.
    let (icon, gaps) = if pills.len() > 2 {
        (0.0, 1.0)
    } else {
        (icon, 2.0)
    };
    let width = shape(presentation).width - 2.0 * inset - icon - clock - gaps * gap - taken;

    let title = timer_title(countdown, round, presentation);
    let mut words = children![
        Text::new(title)
            .size(theme::text::LABEL)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide()
    ];

    if presentation == Presentation::Peek {
        let line = match (countdown.paused, round) {
            (Some(_), _) => String::from("Paused"),
            (None, Some(round)) => format!("{} of {}", round.round, round.rounds),
            (None, None) => format!("of {}", timer::length(countdown)),
        };

        words.push(Box::new(
            Text::new(line)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::MEDIUM)
                .elide(),
        ));
    }

    let mut row: Vec<Box<dyn Widget>> = Vec::new();

    if icon > 0.0 {
        row.push(Box::new(Icon::Stopwatch.on(icon, timer_tone(countdown))));
    }

    row.push(Box::new(Column::new(words).width(width).gap(3.0)));
    row.extend(
        pills
            .into_iter()
            .map(|pill| Box::new(pill) as Box<dyn Widget>),
    );
    row.push(Box::new(
        Rectangle::new()
            .width(clock)
            .height(size)
            .align_child(End, Center)
            .child(
                Text::new(timer::clock(countdown, now))
                    .tabular()
                    .size(size)
                    .color(timer_tone(countdown))
                    .weight(theme::text::SEMIBOLD),
            ),
    ));

    Some(
        sized(presentation)
            .padding(Padding {
                top: 0.0,
                right: inset,
                bottom: 0.0,
                left: inset,
            })
            .align_child(Start, Center)
            .child(Row::new(row).gap(gap).align(Center)),
    )
}

// amber while low, red once critical, and never color alone: the number and the words say it too
pub(super) fn charge_tone(charge: &Charge) -> Color {
    if charge.critical {
        theme::signals().critical
    } else {
        theme::signals().warning
    }
}

/*
 * battery, what it means, the number; Peek says what to do about it. Fixed widths, so a number
 * that ticks down redraws in place
 */
pub(super) fn battery(presentation: Presentation, charge: &Charge) -> Option<Rectangle> {
    if presentation == Presentation::Compact && upright() {
        return Some(standing::battery(charge));
    }

    let (icon, number, size, inset) = match presentation {
        Presentation::Compact => (22.0, 40.0, theme::text::LABEL, 15.0),
        Presentation::Peek => (26.0, 48.0, theme::text::TITLE_LARGE, 20.0),
        _ => return None,
    };

    let gap = 11.0;
    let width = shape(presentation).width - 2.0 * inset - icon - number - 2.0 * gap;
    let tone = charge_tone(charge);

    let title = if charge.critical {
        "Battery critical"
    } else {
        "Low battery"
    };

    let mut words = children![
        Text::new(title)
            .size(theme::text::LABEL)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD)
    ];

    if presentation == Presentation::Peek {
        words.push(Box::new(
            Text::new("Plug in to charge")
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::MEDIUM),
        ));
    }

    Some(
        sized(presentation)
            .padding(Padding {
                top: 0.0,
                right: inset,
                bottom: 0.0,
                left: inset,
            })
            .align_child(Start, Center)
            .child(
                Row::new(vec![
                    Box::new(battery_icon(icon, charge.percent, tone)) as Box<dyn Widget>,
                    Box::new(Column::new(words).width(width).gap(3.0)),
                    Box::new(
                        Rectangle::new()
                            .width(number)
                            .height(size)
                            .align_child(End, Center)
                            .child(
                                Text::new(format!("{}%", charge.percent))
                                    .tabular()
                                    .size(size)
                                    .color(tone)
                                    .weight(theme::text::SEMIBOLD),
                            ),
                    ),
                ])
                .gap(gap)
                .align(Center),
            ),
    )
}

// a battery on its side, filled as far as it is charged, a sliver at least so empty still reads
pub(super) fn battery_icon(width: f32, percent: u8, tone: Color) -> Row {
    let nub = width / 11.0;
    let shell = width - nub - 1.0;
    let height = width / 2.0;
    let border = 1.5;
    let inner = shell - 2.0 * border - 2.0;
    let filled = (inner * f32::from(percent.min(100)) / 100.0).max(2.0);

    let inner_height = height - 2.0 * border - 2.0;

    let body = Rectangle::new()
        .width(shell)
        .height(height)
        .radius(height / 3.5)
        .continuous()
        .border(border, tone)
        .padding(border + 1.0)
        .align_child(Start, Center)
        .child(
            Rectangle::new()
                .width(filled)
                .height(inner_height)
                .radius((inner_height / 3.0).max(theme::radius::HAIRLINE))
                .continuous()
                .fill(tone),
        );

    let tip = Rectangle::new()
        .width(nub)
        .height(height / 2.5)
        .radius(nub / 2.0)
        .fill(tone);

    Row::new(children![body, tip])
        .width(width)
        .gap(1.0)
        .align(Center)
}

// past this many workspaces on an output the pager would not fit, so the numbers say it instead
const PAGER: u32 = 10;

/*
 * the workspace's name, then where it is among its output's workspaces; Peek says its number
 * under a name. The pager has a fixed width, so a switch moves its mark and nothing else
 */
pub(super) fn workspace(presentation: Presentation, workspace: &Workspace) -> Option<Rectangle> {
    if presentation == Presentation::Compact && upright() {
        return Some(standing::workspace(workspace));
    }

    let (size, dot, inset) = match presentation {
        Presentation::Compact => (theme::text::LABEL, 6.0, 17.0),
        Presentation::Peek => (theme::text::BODY_LARGE, 7.0, 22.0),
        _ => return None,
    };

    let number = format!("Workspace {}", workspace.index);

    let mut words = children![
        Text::new(workspace.name.as_deref().unwrap_or(&number))
            .size(size)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide()
    ];

    if presentation == Presentation::Peek && workspace.name.is_some() {
        words.push(Box::new(
            Text::new(number)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::MEDIUM),
        ));
    }

    Some(
        sized(presentation)
            .padding(Padding {
                top: 0.0,
                right: inset,
                bottom: 0.0,
                left: inset,
            })
            .align_child(Start, Center)
            .child(
                Row::new(vec![
                    Box::new(Column::new(words).width(Parent).gap(1.0)) as Box<dyn Widget>,
                    pager(workspace, dot),
                ])
                .width(Parent)
                .gap(12.0)
                .align(Center),
            ),
    )
}

/*
 * a dot per workspace and a longer mark for the focused one, or its number past `PAGER`
 */
fn pager(workspace: &Workspace, dot: f32) -> Box<dyn Widget> {
    let (mark, gap) = (dot * 8.0 / 3.0, dot * 5.0 / 6.0);

    if workspace.count > PAGER {
        return Box::new(
            Text::new(format!("{} / {}", workspace.index, workspace.count))
                .tabular()
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::SEMIBOLD),
        );
    }

    let island = theme::island();
    let inactive = theme::faded(island.on_surface_variant, 0.45);
    let dots = (1..=workspace.count)
        .map(|index| {
            let focused = index == workspace.index;
            let long = if focused { mark } else { dot };

            Box::new(
                Rectangle::new()
                    .width(long)
                    .height(dot)
                    .radius(dot / 2.0)
                    .fill(if focused { island.on_surface } else { inactive }),
            ) as Box<dyn Widget>
        })
        .collect();

    Box::new(Row::new(dots).gap(gap).align(Center))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LevelAccent {
    Standard,
    Warm,
    Primary,
}

// a Volume or Brightness as one bar, the same layout for both
pub(super) struct Level {
    icon: Icon,
    label: &'static str,
    percent: u8,
    accent: LevelAccent,

    // Keep the saved level visible while muted.
    quiet: bool,
}

impl Level {
    pub(super) fn volume(volume: &Volume) -> Level {
        let (icon, label) = match volume.device {
            Device::Speaker => (Icon::Speaker(volume.percent), "Volume"),
            Device::Microphone => (Icon::Microphone, "Microphone"),
        };

        Level {
            icon: if volume.muted { icon.muted() } else { icon },
            label,
            percent: volume.percent,
            accent: LevelAccent::Standard,
            quiet: volume.muted,
        }
    }

    pub(super) fn brightness(percent: u8) -> Level {
        Level {
            icon: Icon::Sun,
            label: "Brightness",
            percent,
            accent: LevelAccent::Warm,
            quiet: false,
        }
    }

    pub(super) fn keyboard(percent: u8) -> Level {
        Level {
            icon: Icon::Keyboard,
            label: "Keyboard",
            percent,
            accent: LevelAccent::Primary,
            quiet: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LevelForm {
    Compact,
    Peek,
    Floating,
}

impl Level {
    fn description(&self) -> String {
        let state = if self.quiet { " muted" } else { "" };
        format!("{}{state} {}%", self.label, self.percent)
    }

    // The number reports the target immediately. Only the fill follows the Island spring.
    pub(super) fn render(
        self,
        shell: Rectangle,
        width: f32,
        form: LevelForm,
        progress: Option<(f32, bool)>,
    ) -> Rectangle {
        let (icon, size, inset, number, gap) = match form {
            LevelForm::Compact => (20.0, theme::text::BODY_LARGE, 15.0, 46.0, 10.0),
            LevelForm::Peek => (24.0, theme::text::TITLE_LARGE, 20.0, 54.0, 11.0),
            LevelForm::Floating => (16.0, theme::text::LABEL, 10.0, 42.0, 7.0),
        };
        let roles = theme::island();
        let tone = if self.quiet {
            roles.on_surface_variant
        } else {
            match self.accent {
                LevelAccent::Standard => roles.on_surface,
                LevelAccent::Warm => theme::signals().warning,
                LevelAccent::Primary => roles.primary,
            }
        };
        let (fraction, moving) =
            progress.unwrap_or((f32::from(self.percent.min(100)) / 100.0, false));
        if moving {
            kanade_runtime::request_frame();
        }
        let describe = || Semantics::new(Role::Item, "level").label(self.description());
        if form == LevelForm::Compact && upright() {
            return standing::level(self.icon, self.percent, fraction, tone).semantics(describe);
        }

        let ink = if !self.quiet && self.accent == LevelAccent::Standard {
            theme::paper().map_or(tone, |p| p.cobalt)
        } else {
            tone
        };
        let available = (width - 2.0 * inset - icon - number - 2.0 * gap).max(0.0);
        let track = bar(available, fraction, ink);
        let middle: Box<dyn Widget> = if form == LevelForm::Peek {
            let title = if self.quiet {
                format!("{} muted", self.label)
            } else {
                self.label.to_owned()
            };
            Box::new(
                Column::new(children![
                    Text::new(title)
                        .size(theme::text::LABEL_SMALL)
                        .color(roles.on_surface_variant)
                        .weight(theme::text::MEDIUM)
                        .elide(),
                    track,
                ])
                .width(available)
                .gap(6.0),
            )
        } else if self.quiet {
            Box::new(
                Rectangle::new()
                    .width(available)
                    .height(20.0)
                    .align_child(Start, Center)
                    .child(
                        Text::new("Muted")
                            .size(theme::text::LABEL_SMALL)
                            .color(roles.on_surface)
                            .weight(theme::text::SEMIBOLD)
                            .elide(),
                    ),
            )
        } else {
            Box::new(track)
        };
        let percent = Rectangle::new()
            .width(number)
            .height(22.0)
            .align_child(End, Center)
            .child(
                Text::new(format!("{}%", self.percent))
                    .tabular()
                    .size(size)
                    .color(roles.on_surface)
                    .weight(theme::text::SEMIBOLD),
            );
        shell
            .padding(Padding {
                left: inset,
                right: inset,
                ..Padding::default()
            })
            .align_child(Start, Center)
            .semantics(describe)
            .child(
                Row::new(vec![
                    Box::new(match self.icon {
                        Icon::Speaker(_) | Icon::SpeakerMuted => {
                            self.icon.changing(crate::icon::Slot::Level, icon, tone)
                        }
                        _ => self.icon.on(icon, tone),
                    }),
                    middle,
                    Box::new(percent),
                ])
                .gap(gap)
                .align(Center),
            )
    }
}

pub(super) fn level(
    presentation: Presentation,
    level: Level,
    progress: Option<(f32, bool)>,
) -> Option<Rectangle> {
    let form = match presentation {
        Presentation::Compact => LevelForm::Compact,
        Presentation::Peek => LevelForm::Peek,
        _ => return None,
    };
    Some(level.render(
        sized(presentation),
        shape(presentation).width,
        form,
        progress,
    ))
}

pub(super) fn layout_semantics(layout: &Layout) -> Semantics {
    Semantics::new(Role::Item, "layout")
        .label("Keyboard layout")
        .content(layout.name.as_str())
}

pub(super) fn mode_semantics(mode: Mode) -> Semantics {
    let (_, name) = mode_spec(mode);
    let state = if mode.on() { "on" } else { "off" };
    Semantics::new(Role::Item, "mode").label(format!("{name} {state}"))
}

pub(super) fn mode_spec(mode: Mode) -> (Icon, &'static str) {
    match mode {
        Mode::CapsLock(_) => (Icon::CapsLock, "Caps Lock"),
        Mode::NumLock(_) => (Icon::Keypad, "Num Lock"),
        Mode::Airplane(_) => (Icon::Airplane, "Airplane Mode"),
        Mode::Touchpad(_) => (Icon::Touchpad, "Touchpad"),
    }
}

/*
 * a lamp, lit in the primary color while the mode is on, then its name and the word for which way
 * it went; Peek names it larger, the word under it. Every part has a fixed width, so a mode turned
 * back only relights the lamp and flips the word
 */
pub(super) fn mode(presentation: Presentation, mode: Mode) -> Option<Rectangle> {
    let (lamp, size, inset) = match presentation {
        Presentation::Compact => (26.0, theme::text::LABEL, 8.0),
        Presentation::Peek => (34.0, theme::text::BODY_LARGE, 12.0),
        _ => return None,
    };

    let (icon, name) = mode_spec(mode);
    let roles = theme::island();
    let on = mode.on();
    let word = if on { "On" } else { "Off" };
    let glyph = lamp * 0.6;

    let lit = Rectangle::new()
        .width(lamp)
        .height(lamp)
        .semantics(|| mode_semantics(mode))
        .radius(lamp / 2.0)
        .continuous()
        .fill(if on {
            roles.primary
        } else {
            roles.surface_container_high
        })
        .align_child(Center, Center)
        .child(if on {
            icon.on(glyph, roles.on_primary)
        } else {
            icon.on(glyph, roles.on_surface_variant)
        });

    let title = Text::new(name)
        .size(size)
        .color(roles.on_surface)
        .weight(theme::text::SEMIBOLD);

    let state = Text::new(word)
        .size(theme::text::LABEL_SMALL)
        .color(if on {
            roles.primary
        } else {
            roles.on_surface_variant
        })
        .weight(if on {
            theme::text::SEMIBOLD
        } else {
            theme::text::MEDIUM
        });

    if presentation == Presentation::Compact && upright() {
        return Some(standing::stacked(children![lit, state]));
    }

    let right = match presentation {
        Presentation::Peek => 20.0,
        _ => 15.0,
    };
    let gap = 10.0;
    let word_width = 28.0;
    let width = shape(presentation).width - inset - right - lamp - gap;

    let words: Box<dyn Widget> = match presentation {
        Presentation::Peek => Box::new(Column::new(children![title, state]).gap(3.0)),
        _ => Box::new(
            Row::new(children![
                Rectangle::new()
                    .width(width - word_width)
                    .height(size)
                    .align_child(Start, Center)
                    .child(title),
                Rectangle::new()
                    .width(word_width)
                    .height(size)
                    .align_child(End, Center)
                    .child(state),
            ])
            .align(Center),
        ),
    };

    Some(
        sized(presentation)
            .padding(Padding {
                top: 0.0,
                right,
                bottom: 0.0,
                left: inset,
            })
            .align_child(Start, Center)
            .child(
                Row::new(vec![Box::new(lit) as Box<dyn Widget>, words])
                    .gap(gap)
                    .align(Center),
            ),
    )
}

/*
 * a lit lamp with the layout's short label, then its full name; Peek says what it is under the
 * name. Standing along a side edge, only the lamp. A switch back and forth relabels the lamp and
 * renames, nothing moves
 */
pub(super) fn layout(presentation: Presentation, layout: &Layout) -> Option<Rectangle> {
    let (lamp, size, label, inset, right) = match presentation {
        Presentation::Compact => (
            26.0,
            theme::text::LABEL,
            theme::text::LABEL_SMALL,
            8.0,
            15.0,
        ),
        Presentation::Peek => (
            34.0,
            theme::text::BODY_LARGE,
            theme::text::LABEL,
            12.0,
            20.0,
        ),
        _ => return None,
    };

    let roles = theme::island();

    let lit = Rectangle::new()
        .width(lamp)
        .height(lamp)
        .semantics(|| layout_semantics(layout))
        .radius(lamp / 2.0)
        .continuous()
        .fill(roles.primary)
        .align_child(Center, Center)
        .child(
            Text::new(layout.short.as_str())
                .size(label)
                .color(roles.on_primary)
                .weight(theme::text::SEMIBOLD)
                .tight(),
        );

    if presentation == Presentation::Compact && upright() {
        return Some(standing::stacked(children![lit]));
    }

    let mut words = children![
        Text::new(layout.name.as_str())
            .size(size)
            .color(roles.on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide()
    ];

    if presentation == Presentation::Peek {
        words.push(Box::new(
            Text::new("Keyboard layout")
                .size(theme::text::LABEL_SMALL)
                .color(roles.on_surface_variant)
                .weight(theme::text::MEDIUM),
        ));
    }

    Some(
        sized(presentation)
            .padding(Padding {
                top: 0.0,
                right,
                bottom: 0.0,
                left: inset,
            })
            .align_child(Start, Center)
            .child(
                Row::new(vec![
                    Box::new(lit) as Box<dyn Widget>,
                    Box::new(Column::new(words).width(Parent).gap(3.0)),
                ])
                .width(Parent)
                .gap(10.0)
                .align(Center),
            ),
    )
}

// `fraction` of it filled, 0 to 1
pub(crate) fn bar(width: f32, fraction: f32, tone: Color) -> Stack {
    bar_on(width, fraction, tone, &theme::island())
}

// filled capsule length in pixels, preserving a crisp minimum cap for small positive fractions
fn bar_fill_width(width: f32, height: f32, fraction: f32) -> f32 {
    let clamped = fraction.clamp(0.0, 1.0);
    if clamped > 0.0 {
        (width * clamped).max(height * 0.6).min(width)
    } else {
        0.0
    }
}

// `bar`, its track in `roles`, for what draws beside the island
pub(crate) fn bar_on(width: f32, fraction: f32, tone: Color, roles: &ThemeRoles) -> Stack {
    let height = 7.0;
    let filled = bar_fill_width(width, height, fraction);

    let track = Rectangle::new()
        .width(width)
        .height(height)
        .radius(height / 2.0)
        .continuous()
        .fill(roles.surface_container_high)
        .border(1.0, theme::faded(roles.on_surface_variant, 0.22));

    let mut layers = children![track];

    // Even a small positive fraction has a visible, correctly sized fill.
    if filled > 0.0 {
        layers.push(Box::new(
            Rectangle::new()
                .width(filled)
                .height(height)
                .radius((filled / 2.0).min(height / 2.0))
                .continuous()
                .fill(tone),
        ));
    }

    Stack::new(layers).width(width).height(height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_fill_width_clamps_and_preserves_positive_cap() {
        assert_eq!(bar_fill_width(100.0, 7.0, 0.0), 0.0);
        assert_eq!(bar_fill_width(100.0, 7.0, -0.5), 0.0);
        assert!((bar_fill_width(100.0, 7.0, 0.01) - 4.2).abs() < 1e-5);
        assert_eq!(bar_fill_width(100.0, 7.0, 0.5), 50.0);
        assert_eq!(bar_fill_width(100.0, 7.0, 1.5), 100.0);
    }

    #[test]
    fn level_constructors_assign_semantic_accents_and_mute_state() {
        let vol = Level::volume(&Volume {
            device: Device::Speaker,
            percent: 65,
            muted: true,
        });
        assert_eq!(vol.label, "Volume");
        assert_eq!(vol.accent, LevelAccent::Standard);
        assert!(vol.quiet);
        assert_eq!(vol.description(), "Volume muted 65%");
        let mic = Level::volume(&Volume {
            device: Device::Microphone,
            percent: 80,
            muted: true,
        });
        assert_eq!(mic.description(), "Microphone muted 80%");

        let bright = Level::brightness(80);
        assert_eq!(bright.label, "Brightness");
        assert_eq!(bright.accent, LevelAccent::Warm);
        assert!(!bright.quiet);

        let kb = Level::keyboard(50);
        assert_eq!(kb.label, "Keyboard");
        assert_eq!(kb.accent, LevelAccent::Primary);
        assert!(!kb.quiet);
        assert_eq!(kb.description(), "Keyboard 50%");
    }
}
