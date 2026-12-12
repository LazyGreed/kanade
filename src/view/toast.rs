//! The notification toast forms.

use kanade_runtime::{
    Center, Column, Padding, Parent, Rectangle, Row, Stack, Start, Text, Widget, children,
};

use crate::island::activity::{Priority, Toast};
use crate::island::presentation::{Content, Presentation};
use crate::theme::{self, ThemeRoles};

use super::forms::sized;
use super::media::tile;
use super::shape::{shape, upright};
use super::standing::{stacked, stacked_tile};

// the sender's initial letter, uppercased, falling back to the summary when app is empty
fn toast_initial(toast: &Toast) -> String {
    let sender = if toast.app.is_empty() {
        &toast.summary
    } else {
        &toast.app
    };
    sender
        .chars()
        .next()
        .map_or_else(String::new, |initial| initial.to_uppercase().collect())
}

// the sender's picture, or its initial on the quiet tile
pub(crate) fn toast_tile(toast: &Toast, side: f32, radius: f32, roles: &ThemeRoles) -> Stack {
    let initial = toast_initial(toast);

    tile(toast.image.as_deref(), &initial, side, radius, roles)
}

pub(super) fn critical(content: &Content) -> bool {
    content
        .activity
        .as_ref()
        .is_some_and(|activity| activity.priority() == Priority::Critical)
}

// compact high-contrast Critical pill badge so urgency is conveyed by both label and tone
fn critical_badge(size: f32) -> Rectangle {
    let critical = theme::signals().critical;
    let badge_text = (size - 2.0).max(theme::text::LABEL_SMALL - 1.0);

    let width = ("Critical".len() as f32 * badge_text * 0.62 + 12.0).ceil();

    Rectangle::new()
        .width(width)
        .height(badge_text + 6.0)
        .radius((badge_text + 6.0) / 2.0)
        .continuous()
        .padding(Padding {
            top: 0.0,
            right: 6.0,
            bottom: 0.0,
            left: 6.0,
        })
        .fill(theme::faded(critical, 0.18))
        .border(1.0, theme::faded(critical, 0.42))
        .align_child(Center, Center)
        .child(
            Text::new("Critical")
                .size(badge_text)
                .color(critical)
                .weight(theme::text::SEMIBOLD),
        )
}

// the summary, said Critical in words first as the Notifications Surface does, never color alone
fn summary(toast: &Toast, critical: bool, size: f32, weight: u16) -> Box<dyn Widget> {
    let summary = Text::new(&toast.summary)
        .size(size)
        .color(theme::island().on_surface)
        .weight(weight)
        .elide();

    if critical {
        Box::new(
            Row::new(children![critical_badge(size), summary])
                .width(Parent)
                .gap(6.0)
                .align(Center),
        )
    } else {
        Box::new(summary)
    }
}

// picture, then the summary, laid out like the media Compact
pub(super) fn toast_compact(toast: &Toast, critical: bool) -> Rectangle {
    if upright() {
        let mut parts = children![toast_tile(
            toast,
            stacked_tile(),
            theme::radius::ART_COMPACT,
            &theme::island(),
        )];

        // Critical as a mark under the picture, which its Peek says in words
        if critical {
            parts.push(Box::new(
                Text::new("!")
                    .size(theme::text::LABEL)
                    .color(theme::signals().critical)
                    .weight(theme::text::SEMIBOLD),
            ));
        }

        return stacked(parts);
    }

    let shape = shape(Presentation::Compact);
    let inset = 6.0;
    let lead = 10.0;

    sized(Presentation::Compact)
        .padding(Padding {
            top: 0.0,
            right: 15.0,
            bottom: 0.0,
            left: lead,
        })
        .align_child(Start, Center)
        .child(
            Row::new(vec![
                Box::new(toast_tile(
                    toast,
                    shape.height - 2.0 * inset,
                    theme::radius::ART_COMPACT,
                    &theme::island(),
                )),
                summary(toast, critical, theme::text::LABEL, theme::text::SEMIBOLD),
            ])
            .width(Parent)
            .gap(9.0)
            .align(Center),
        )
}

// secondary line under the summary: body text, or sender name when body is empty and distinct
fn toast_secondary(toast: &Toast) -> &str {
    if toast.body.is_empty() && toast.app != toast.summary {
        &toast.app
    } else {
        &toast.body
    }
}

// the Compact with the body under the summary, or the sender when the summary is not its name
pub(super) fn toast_peek(toast: &Toast, critical: bool) -> Rectangle {
    let shape = shape(Presentation::Peek);
    let inset = 7.0;
    let lead = 12.0;

    let mut lines = vec![summary(
        toast,
        critical,
        theme::text::BODY,
        theme::text::SEMIBOLD,
    )];

    let second = toast_secondary(toast);

    // with nothing more to say the summary centers alone
    if !second.is_empty() {
        lines.push(Box::new(
            Text::new(second)
                .size(theme::text::LABEL_SMALL)
                .color(theme::island().on_surface_variant)
                .weight(theme::text::MEDIUM)
                .elide(),
        ));
    }

    sized(Presentation::Peek)
        .padding(Padding {
            top: 0.0,
            right: 20.0,
            bottom: 0.0,
            left: lead,
        })
        .align_child(Start, Center)
        .child(
            Row::new(children![
                toast_tile(
                    toast,
                    shape.height - 2.0 * inset,
                    theme::radius::ART_PEEK,
                    &theme::island(),
                ),
                Column::new(lines).width(Parent).gap(2.0),
            ])
            .width(Parent)
            .gap(11.0)
            .align(Center),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(app: &str, summary: &str, body: &str) -> Toast {
        Toast {
            app: app.into(),
            summary: summary.into(),
            body: body.into(),
            image: None,
        }
    }

    #[test]
    fn toast_initial_prefers_app_and_uppercases() {
        assert_eq!(toast_initial(&sample("signal", "Alice", "Hi")), "S");
        assert_eq!(toast_initial(&sample("", "calendar", "Standup")), "C");
        assert_eq!(toast_initial(&sample("", "", "")), "");
    }

    #[test]
    fn toast_secondary_falls_back_to_distinct_app_name() {
        assert_eq!(toast_secondary(&sample("Mail", "Invoice", "Paid")), "Paid");
        assert_eq!(toast_secondary(&sample("Mail", "New message", "")), "Mail");
        assert_eq!(toast_secondary(&sample("Mail", "Mail", "")), "");
    }
}
