//! The form of a live Activity from `kanade activity`: its mark, its title, how far along
//! it is, and on Peek its detail with a bar. One with no amount shows no bar, as it cannot say.

use kanade_runtime::ui::{Role, Semantics};
use kanade_runtime::{
    Center, Color, Column, End, Padding, Parent, Rectangle, Row, Start, Text, Widget, children,
};

use crate::icon::Icon;
use crate::island::activity::{Action, Ended, Job};
use crate::island::presentation::Presentation;
use crate::sources::live;
use crate::theme;

use super::forms::{Pills, capped_pill, pill_width, sized};
use super::satellites::label;
use super::shape::{shape, upright};
use super::standing::stacked;
use super::status::bar;

// the mark: primary pulse while it runs, green check once done, critical cross once failed
pub(super) fn mark(job: &Job) -> (Icon, Color) {
    match job.ended {
        None => (Icon::Pulse, theme::island().primary),
        Some(Ended::Done) => (Icon::Check, theme::signals().privacy),
        Some(Ended::Failed) => (Icon::Dismiss, theme::signals().critical),
    }
}

// how far along, while it runs and says
pub(super) fn percent(job: &Job) -> Option<String> {
    match (job.ended, job.progress) {
        (None, Some(thousandths)) => Some(format!("{}%", thousandths / 10)),
        _ => None,
    }
}

// a Satellite's mark: how far along, or its pulse
pub(super) fn satellite(job: &Job) -> Box<dyn Widget> {
    match percent(job) {
        Some(percent) => label(percent, theme::island().on_surface),
        None => {
            let (icon, ink) = mark(job);
            Box::new(icon.on(14.0, ink))
        }
    }
}

// the line under the title: its detail, or how it ended
fn line(job: &Job) -> String {
    match (job.ended, job.detail.is_empty()) {
        (None, _) => job.detail.clone(),
        (Some(Ended::Done), true) => String::from("Done"),
        (Some(Ended::Failed), true) => String::from("Failed"),
        (Some(Ended::Done), false) => format!("Done · {}", job.detail),
        (Some(Ended::Failed), false) => format!("Failed · {}", job.detail),
    }
}

// tinted circular Dynamic Island badge framing a Live Activity icon
fn live_badge(icon: Icon, ink: Color, side: f32) -> Rectangle {
    Rectangle::new()
        .width(side)
        .height(side)
        .radius(side / 2.0)
        .continuous()
        .fill(theme::faded(ink, 0.16))
        .border(1.0, theme::faded(ink, 0.30))
        .align_child(Center, Center)
        .child(icon.on((side * 0.56).round(), ink))
}

// the least the title keeps when pills share its Peek
const TITLE: f32 = 72.0;

/*
 * Peek replaces progress with action pills, truncating the first to preserve `TITLE` width; progress
 * keeps fixed width to avoid shifting. Presses are queued for the Activity's posting program.
 */
pub(super) fn live(
    presentation: Presentation,
    job: &Job,
    actions: &[Action],
    id: &str,
    progress: Option<(f32, bool)>,
) -> Option<Rectangle> {
    let (icon, ink) = mark(job);
    let percent = percent(job);

    if presentation == Presentation::Compact && upright() {
        let mut parts = children![live_badge(icon, ink, 24.0)];
        if let (None, Some(amount)) = (job.ended, job.progress) {
            parts.push(Box::new(
                Column::new(children![
                    Text::new((amount / 10).to_string())
                        .tabular()
                        .size(theme::text::BODY_LARGE)
                        .color(theme::island().on_surface)
                        .weight(theme::text::SEMIBOLD),
                    Text::new("%")
                        .size(theme::text::LABEL_SMALL)
                        .color(theme::island().on_surface_variant),
                ])
                .gap(1.0)
                .align(Center),
            ));
        }

        return Some(noted(stacked(parts), job));
    }

    let (side, size, inset, number) = match presentation {
        Presentation::Compact => (24.0, theme::text::BODY_LARGE, 10.0, 44.0),
        Presentation::Peek => (32.0, theme::text::TITLE_LARGE, 12.0, 48.0),
        _ => return None,
    };

    let right = match presentation {
        Presentation::Compact => 15.0,
        Presentation::Peek => 18.0,
        _ => inset,
    };

    let gap = 10.0;
    let room = shape(presentation).width - inset - right - side - gap;

    // the most a pill takes, so the title keeps `TITLE` beside even the first
    let cap = (room - gap - TITLE).max(0.0);

    let (pills, percent) = if presentation == Presentation::Peek && !actions.is_empty() {
        let mut taken = 0.0;
        let shown = actions
            .iter()
            .take_while(|action| {
                let next = taken + pill_width(action).min(cap) + gap;
                let fits = room - next >= TITLE;

                if fits {
                    taken = next;
                }

                fits
            })
            .count();

        (&actions[..shown], None)
    } else {
        (&actions[..0], percent)
    };

    let amount = if percent.is_some() { number + gap } else { 0.0 };
    let beside: f32 = pills
        .iter()
        .map(|action| pill_width(action).min(cap) + gap)
        .sum();
    let width = room - amount - beside;

    let mut words = children![
        Text::new(&job.title)
            .size(theme::text::LABEL)
            .color(theme::island().on_surface)
            .weight(theme::text::SEMIBOLD)
            .elide()
    ];

    if presentation == Presentation::Peek {
        let line = line(job);

        if !line.is_empty() {
            words.push(Box::new(
                Text::new(line)
                    .size(theme::text::LABEL_SMALL)
                    .color(theme::island().on_surface_variant)
                    .weight(theme::text::MEDIUM)
                    .elide(),
            ));
        }

        if let Some((fraction, moving)) = progress {
            if moving {
                kanade_runtime::request_frame();
            }
            words.push(Box::new(bar(width, fraction, ink)));
        }
    }

    let mut row = children![
        live_badge(icon, ink, side),
        Column::new(words).width(width).gap(4.0)
    ];

    let subject = format!("{id}#{}", job.serial);
    let held = Pills {
        actions: pills,
        subject: &subject,
        act: live::act,
    };

    // Neutral pill for client actions; critical pill only for the shell-owned `--stop` control.
    row.extend(pills.iter().map(|action| {
        if live::is_stop_action(action) {
            Box::new(stop_pill(action, &held, cap)) as Box<dyn Widget>
        } else {
            Box::new(capped_pill(action, &held, cap)) as Box<dyn Widget>
        }
    }));

    if let Some(percent) = percent {
        row.push(Box::new(
            Rectangle::new()
                .width(number)
                .height(size)
                .align_child(End, Center)
                .child(
                    Text::new(percent)
                        .tabular()
                        .size(size)
                        .color(theme::island().on_surface)
                        .weight(theme::text::SEMIBOLD),
                ),
        ));
    }

    Some(noted(
        sized(presentation)
            .padding(Padding {
                top: 0.0,
                right,
                bottom: 0.0,
                left: inset,
            })
            .align_child(Start, Center)
            .child(Row::new(row).width(Parent).gap(gap).align(Center)),
        job,
    ))
}

// the detail is what a program sent, so `ui.describe` redacts it unless content mode
fn noted(node: Rectangle, job: &Job) -> Rectangle {
    let line = line(job);

    if line.is_empty() {
        node
    } else {
        node.semantics(|| Semantics::new(Role::Item, "detail").content(line))
    }
}

fn stop_pill(action: &Action, held: &Pills<'_>, cap: f32) -> Rectangle {
    let critical = theme::signals().critical;
    let width = pill_width(action).min(cap);
    let subject = held.subject.to_owned();
    let key = action.key.clone();
    let label = action.label.clone();
    let act = held.act;
    Rectangle::new()
        .width(width)
        .height(26.0)
        .radius(13.0)
        .continuous()
        .fill(theme::faded(critical, 0.22))
        .border(1.0, theme::faded(critical, 0.55))
        .align_child(Center, Center)
        .child(
            Text::new(&action.label)
                .size(theme::text::LABEL_SMALL)
                .color(critical)
                .weight(theme::text::SEMIBOLD),
        )
        .semantics(move || Semantics::new(Role::Button, "activity.stop").label(label.clone()))
        .on_click(move |_| act(&subject, &key))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(detail: &str, progress: Option<u16>, ended: Option<Ended>) -> Job {
        Job {
            title: "Build".into(),
            detail: detail.into(),
            progress,
            ended,
            serial: 1,
        }
    }

    #[test]
    fn percent_formats_running_thousandths_only() {
        assert_eq!(percent(&job("", Some(425), None)).as_deref(), Some("42%"));
        assert_eq!(percent(&job("", Some(1000), None)).as_deref(), Some("100%"));
        assert_eq!(percent(&job("", None, None)), None);
        assert_eq!(percent(&job("", Some(500), Some(Ended::Done))), None);
    }

    #[test]
    fn line_joins_status_and_detail_with_middle_dot() {
        assert_eq!(line(&job("Compiling", None, None)), "Compiling");
        assert_eq!(line(&job("", None, Some(Ended::Done))), "Done");
        assert_eq!(line(&job("4.2s", None, Some(Ended::Done))), "Done · 4.2s");
        assert_eq!(
            line(&job("exit 1", None, Some(Ended::Failed))),
            "Failed · exit 1"
        );
    }
}
