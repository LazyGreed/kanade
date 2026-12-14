use super::*;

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
    let outgoing_width = island
        .content
        .outgoing(phase)
        .and(island.compact_from)
        .unwrap_or_else(|| sizes.compact_width(island.content.target(), holds));
    if island.content.to(content, phase) {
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
 * content as it shows: re-aiming starts a new leg, which must not fade the content again. It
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
        island.content.rebase(spring.progress(now));
        if island.content.outgoing(0.0).is_none() {
            island.compact_from = None;
        }
        spring.to(target, duration, now);
        island.departure_at = island.content.outgoing(0.0).map(|_| now + duration);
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

pub(super) fn rank(presentation: Presentation) -> u8 {
    match presentation {
        Presentation::Rest => 0,
        Presentation::Compact | Presentation::Tray(_) => 1,
        Presentation::Split => 2,
        Presentation::Peek => 3,
        Presentation::Expanded(_) => 4,
    }
}
