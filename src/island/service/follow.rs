use super::*;
use crate::island::fade::InPlace;

// the island morphs to `content` and its Satellites to `marks`, unless already headed there
pub(super) fn follow(
    island: &mut Island,
    content: Content,
    marks: Vec<Mark>,
    timings: Timings,
    (sizes, visit, holds): (&Sizes, u64, Holds),
    now: Instant,
) {
    let presentation = content.presentation;
    let expanded = matches!(presentation, Presentation::Expanded(_));
    let motion = timings.motion;
    if let Some(body) = &mut island.shape {
        body.configure(timings.damping, motion);
    }

    island.satellites.follow(
        marks,
        timings.expand,
        timings.collapse,
        timings.reduced_fade,
        motion,
        now,
    );

    island.held &= expanded;

    if island.due.is_some_and(|due| !due.applies(presentation)) {
        island.due = None;
        nudge();
    }

    if motion == Mode::Reduced {
        island.stretch = None;
        island.swap = None;
    }
    if let Some(track) = &mut island.track {
        track.set_mode(motion);
    }

    // the same content in a new visit may be sized otherwise
    if content == *island.content.target() {
        reaim(
            island,
            (sizes, visit, holds),
            timings,
            timings.for_motion(timings.expand),
            now,
        );
        return;
    }

    /*
     * A swap carries the segments in place. Trading back mid-slide
     * reverses the same spring without restarting the content fade.
     */
    if motion == Mode::Spring && island.content.target().swapped(&content) {
        let swap = island
            .swap
            .get_or_insert_with(|| Spring::new([0.0], motion));
        swap.complement();
        swap.aim([0.0], timings.for_motion(timings.expand), motion, now);
    }

    /*
     * content and shape start the leg together, the same shape too, so a new Activity in the same
     * form still crossfades; a level that moved starts none. An island that never changed has no
     * spring
     */
    let spring = island.shape.get_or_insert_with(|| {
        Body::new(
            sizes.target(Presentation::Rest, visit, holds).into(),
            motion,
        )
    });
    let from = island.content.target().presentation;
    // Returning from a Peek keeps the live stack, even when its primary
    // activity stays the same. Reserve the squeeze for a real dismissal.
    let handoff = match (&island.content.target().activity, &content.activity) {
        (Some(before), Some(after)) => {
            before.id() != after.id()
                || matches!(
                    (from, presentation),
                    (
                        Presentation::Split | Presentation::Peek,
                        Presentation::Compact
                    ) | (Presentation::Peek, Presentation::Split)
                )
        }
        _ => false,
    };
    let closing = rank(presentation) < rank(from) && !handoff;
    spring.configure(
        if handoff {
            timings.handoff_damping()
        } else if closing {
            timings.closing_damping()
        } else {
            timings.damping
        },
        motion,
    );

    let track = match content.activity.as_ref().map(Activity::detail) {
        Some(Detail::Media(track)) => Some(track.clone()),
        _ => None,
    };

    let phase = spring.progress(now);
    // A fast second click can still be showing an unrelated outgoing form.
    island.media_peek = match (from, presentation) {
        (Presentation::Peek, Presentation::Expanded(Surface::Media)) => {
            island.content.target().activity.as_ref()
        }
        (Presentation::Expanded(Surface::Media), Presentation::Peek) => content.activity.as_ref(),
        (Presentation::Peek, Presentation::Peek) => content.activity.as_ref().filter(|activity| {
            island.media_peek.as_ref().is_some_and(|(id, previous)| {
                activity.id() == id && track.as_ref().is_some_and(|next| previous.in_place(next))
            })
        }),
        _ => None,
    }
    .filter(|_| island.content.outgoing(phase).is_none() || island.media_peek.is_some())
    .and_then(|activity| match activity.detail() {
        Detail::Media(track) if track.art.is_some() => Some((activity.id().clone(), track.clone())),
        _ => None,
    });

    let outgoing_width = island
        .content
        .outgoing(phase)
        .and(island.compact_from)
        .unwrap_or_else(|| sizes.compact_width(island.content.target(), holds));
    let slide = surface_slide(from, presentation);
    if island.content.to(content, phase, slide) {
        island.compact_from = island.content.outgoing(0.0).map(|_| outgoing_width);
        if island.inside && island.under.is_none() && !matches!(from, Presentation::Expanded(_)) {
            island.under = Some(Shape::from(spring.target()));
        }

        let duration = timings.for_motion(if handoff {
            timings.expand
        } else {
            response(from, presentation, timings)
        });
        island.departure_at = island.content.outgoing(0.0).map(|_| now + duration);
        if island.departure_at.is_some() {
            nudge();
        }

        // the Surface still draws for the first half of the fade; trim once it is gone
        if presentation == Presentation::Rest && from != Presentation::Rest {
            island.release_at = Some(now + duration);
            nudge();
        } else if presentation != Presentation::Rest && island.release_at.take().is_some() {
            nudge();
        }

        let target = sizes
            .content_target(island.content.target(), visit, holds)
            .into();
        if closing {
            spring.collapse(target, duration, now);
        } else {
            spring.to(target, duration, now);
        }
        nudge();

        // new content fades in whole, its track with it
        island.track = track.map(|track| Dissolve::new(track, motion));
    } else {
        match (&mut island.track, track) {
            (Some(dissolve), Some(track)) => {
                dissolve.to(track, timings.for_motion(timings.track_change()), now);
            }
            (_, next) => island.track = next.map(|track| Dissolve::new(track, motion)),
        }
        // A segment swap keeps its content but may change the measured width.
        let mut timings = timings;
        if handoff {
            timings.damping = timings.handoff_damping();
        }
        reaim(
            island,
            (sizes, visit, holds),
            timings,
            timings.for_motion(timings.expand),
            now,
        );
    }
}

/*
 * a body headed for a size no longer asked for heads for the new one from where it stands, its
 * content still following its original fade and cleanup deadline. It
 * shrinks under the pointer while holding the previous bounds in `under` so a still pointer is
 * never left outside the input region
 */
pub(super) fn reaim(
    island: &mut Island,
    (sizes, visit, holds): (&Sizes, u64, Holds),
    timings: Timings,
    duration: Duration,
    now: Instant,
) {
    let target: [f32; 3] = sizes
        .content_target(island.content.target(), visit, holds)
        .into();

    if let Some(spring) = &mut island.shape
        && spring.target() != target
    {
        let stands = spring.target();
        if island.inside && (target[0] < stands[0] || target[1] < stands[1]) {
            island.under.get_or_insert_with(|| Shape::from(stands));
        }

        spring.configure(timings.damping, timings.motion);
        spring.resize(target, duration, now);
        nudge();
    }
}

/*
 * a Surface replacing another changes the most at once, so it takes longest; down to a smaller
 * form collapses, anything else expands, a new Activity in the same form included
 */
pub(super) fn response(from: Presentation, to: Presentation, timings: Timings) -> Duration {
    match (from, to) {
        (Presentation::Expanded(from), Presentation::Expanded(to)) if from != to => {
            timings.surface_change
        }
        _ if rank(to) < rank(from) => timings.collapse,
        _ => timings.expand,
    }
}

// Keep navigation direction stable even when variants are rearranged or modules disabled.
fn surface_slide(from: Presentation, to: Presentation) -> f32 {
    let order = |surface| match surface {
        Surface::Media => 0,
        Surface::Notifications => 1,
        Surface::Controls => 2,
        Surface::Launcher => 3,
        Surface::Tray => 4,
        Surface::Clipboard => 5,
        Surface::Calendar => 6,
        Surface::Weather => 7,
        Surface::Session => 8,
        Surface::Wallpapers => 9,
        Surface::Keys => 10,
        Surface::Timer => 11,
        Surface::Capture => 12,
        Surface::Window => 13,
        Surface::Welcome => 14,
        Surface::Strip => 15,
        Surface::Emoji => 16,
        Surface::ScreenTime => 17,
        Surface::Files => 18,
        Surface::Auth => 19,
    };
    match (from, to) {
        (Presentation::Expanded(a), Presentation::Expanded(b)) if a != b => {
            if order(a) < order(b) {
                20.0
            } else {
                -20.0
            }
        }
        _ => 0.0,
    }
}

#[test]
fn only_distinct_expanded_surfaces_slide_in_navigation_order() {
    let media = Presentation::Expanded(Surface::Media);
    let controls = Presentation::Expanded(Surface::Controls);
    assert_eq!(surface_slide(media, controls), 20.0);
    assert_eq!(surface_slide(controls, media), -20.0);
    assert_eq!(surface_slide(controls, controls), 0.0);
    assert_eq!(surface_slide(Presentation::Rest, controls), 0.0);
    assert_eq!(surface_slide(media, Presentation::Compact), 0.0);
}

pub(super) fn rank(presentation: Presentation) -> u8 {
    match presentation {
        Presentation::Rest => 0,
        Presentation::Compact | Presentation::Tray(_) => 1,
        Presentation::Split => 2,
        Presentation::Peek => 3,
        Presentation::Expanded(_) => 4,
    }
}
