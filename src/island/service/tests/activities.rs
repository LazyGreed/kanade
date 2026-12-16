use super::*;

// the OSD floats over a pinned Peek, and leaves it as it was
#[test]
fn a_pinned_peek_stays_under_an_osd() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    let osd = fixture::shown(Id::new(Kind::Volume, "osd"), Priority::Feedback, OSD);

    island.post(media(), now);
    island.hover(MONITOR, true, true, now);
    island.input(MONITOR, Input::RightClick(Segment::Primary), now + ms(10));
    island.hover(MONITOR, false, true, now + ms(20));
    island.post(osd.clone(), now + ms(100));

    let frame = island.frame(MONITOR, now + ms(100));
    assert_eq!(frame.primary, Some(osd));
    assert!(island.floats(MONITOR, &frame));
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);

    let gone = now + ms(100) + OSD;
    island.expire(gone);

    assert_eq!(shown(&island, MONITOR, gone), Some(media()));
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);
    assert!(island.pinned(MONITOR));
}

// the accept case: shows, expires, and the persistent one returns with no re-post
#[test]
fn a_workspace_switch_over_a_persistent_shows_expires_and_returns() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    island.post(workspace(), now + ms(100));

    let expiry = now + ms(100) + OSD;

    assert_eq!(shown(&island, MONITOR, now + ms(100)), Some(workspace()));
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(island.deadline(), Some(expiry));

    island.expire(expiry - ms(1));
    assert_eq!(
        island.get(MONITOR).content.target().activity,
        Some(workspace())
    );

    island.expire(expiry);
    assert_eq!(shown(&island, MONITOR, expiry), Some(media()));
    assert_eq!(island.get(MONITOR).content.target().activity, Some(media()));
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(island.deadline(), None);
}

// Compact to Compact keeps the shape while the body's phase times the crossfade.
#[test]
fn a_new_activity_in_the_same_form_crossfades() {
    let now = Instant::now();
    let later = now + Duration::from_secs(1);
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    assert!(island.settled(MONITOR, later));

    island.post(workspace(), later);

    assert!(!island.settled(MONITOR, later + ms(1)));
    assert_eq!(island.shape(MONITOR, later + ms(50)), geometry::COMPACT);
    assert_eq!(
        island.content(MONITOR, later)[0]
            .as_ref()
            .map(|(content, _)| content.activity.clone()),
        Some(Some(media()))
    );

    // a repost of the same Activity changes nothing on screen
    let settled = later + Duration::from_secs(1);
    island.post(workspace(), settled);
    assert!(island.settled(MONITOR, settled));
}

// another song in the same Media Activity dissolves in place, no crossfade leg, no morph
#[test]
fn a_new_track_dissolves_where_it_stands() {
    let song = |title: &str, playing| {
        media().with_detail(Detail::Media(Track {
            title: title.into(),
            artist: "Artist".into(),
            art: None,
            accent: None,
            playing,
        }))
    };
    let shown = |island: &IslandService, at| {
        island
            .content(MONITOR, at)
            .map(|shown| shown.map(|(content, opacity)| (content.activity, opacity)))
    };

    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.post(song("a", true), now);

    let later = now + Duration::from_secs(1);
    assert!(island.settled(MONITOR, later));

    island.post(song("b", true), later);

    assert_eq!(
        shown(&island, later),
        [None, Some((Some(song("b", true)), 1.0))]
    );
    assert_eq!(island.shape(MONITOR, later + ms(50)), geometry::COMPACT);

    let dissolve = island.track(MONITOR).unwrap();
    assert_eq!(dissolve.target().title, "b");
    assert_eq!(dissolve.from(later).map(|t| t.title.as_str()), Some("a"));
    assert!(!island.settled(MONITOR, later + ms(1)));

    // played or paused, it redraws where it stands
    let settled = later + Duration::from_secs(1);
    assert!(island.settled(MONITOR, settled));

    island.post(song("b", false), settled);
    assert!(island.settled(MONITOR, settled));
    assert!(!island.track(MONITOR).unwrap().target().playing);
}

#[test]
fn playback_changes_keep_the_split_target_and_do_not_start_a_body_fade() {
    let start = Instant::now();
    let mut island = focused_on(MONITOR, start);
    let song = |playing| {
        media().with_detail(Detail::Media(Track {
            title: "Song".into(),
            playing,
            ..Track::default()
        }))
    };
    island.post(timer("a"), start);
    island.post(song(true), start);
    island.input(MONITOR, Input::Wheel(1.0), start);
    let widths = |width| HashMap::from([(media().id().clone(), width)]);
    island.measure_compact(widths(140), start);
    let at = start + ms(1000);
    assert_eq!(segments(&island).0.as_ref(), Some(media().id()));
    assert_eq!(island.presentation(MONITOR), Presentation::Split);
    let width = island.compact_width(MONITOR, None);
    island.post(song(false), at);
    assert!(!island.measure_compact(widths(125), at));
    assert_eq!(island.compact_width(MONITOR, None), width);
    assert_eq!(presentations(&island, at), [(Presentation::Split, 1.0)]);
    assert!(island.settled(MONITOR, at));
}

// a Satellite coming out keeps the island asking for frames until it is in place
#[test]
fn a_satellite_coming_out_is_not_settled() {
    let timer = |key| fixture::persistent(Id::new(Kind::Timer, key), Priority::Ongoing);

    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.post(timer("a"), now);

    let later = now + Duration::from_secs(1);
    assert!(island.settled(MONITOR, later));

    island.post(timer("b"), later);
    assert_eq!(island.frame(MONITOR, later).satellites.len(), 1);
    assert!(!island.settled(MONITOR, later + ms(1)));
    assert!(island.settled(MONITOR, later + Duration::from_secs(1)));
}

#[test]
fn overflow_skips_visible_entries_on_this_output_even_with_wheel_disabled() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.wheel = false;
    for key in ["a", "b", "c"] {
        island.post(timer(key), now);
    }
    island.reveal_overflow(MONITOR, now);
    assert_eq!(island.frame(MONITOR, now).primary, Some(timer("a")));
    for key in ["d", "e"] {
        island.post(timer(key), now);
    }
    for key in ["c", "b", "d"] {
        let before = island.frame(MONITOR, now);
        assert!(!before.satellites.contains(&timer(key)));
        island.reveal_overflow(MONITOR, now);
        assert_eq!(island.frame(MONITOR, now).primary, Some(timer(key)));
        assert_eq!(island.frame(OTHER, now).primary, Some(timer("a")));
    }
    island.post(battery(), now);
    island.reveal_overflow(MONITOR, now);
    island.withdraw(battery().id(), now);
    assert_eq!(island.frame(MONITOR, now).primary, Some(timer("d")));
}

#[test]
fn wheel_reaches_overflow_and_keeps_the_selection_local_through_interruptions() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    for key in ["a", "b", "c", "d", "e"] {
        island.post(timer(key), now);
    }
    let selected = |service: &IslandService, output| service.frame(output, now).primary;
    island.input(MONITOR, Input::Wheel(-0.5), now);
    assert_eq!(selected(&island, MONITOR), Some(timer("a")));
    island.input(MONITOR, Input::Wheel(-0.5), now);
    assert_eq!(selected(&island, MONITOR), Some(timer("b")));
    assert_eq!(selected(&island, OTHER), Some(timer("a")));
    assert_eq!(island.frame(MONITOR, now).overflow, 2);
    island.post(battery(), now);
    assert_eq!(selected(&island, MONITOR), Some(battery()));
    island.withdraw(battery().id(), now);
    assert_eq!(selected(&island, MONITOR), Some(timer("b")));
    for key in ["a", "e", "d", "c", "b"] {
        island.input(MONITOR, Input::Wheel(1.0), now);
        assert_eq!(selected(&island, MONITOR), Some(timer(key)));
    }
    island.wheel = false;
    island.input(MONITOR, Input::Wheel(1.0), now);
    assert_eq!(selected(&island, MONITOR), Some(timer("b")));
    island.withdraw(timer("b").id(), now);
    assert_eq!(island.get(MONITOR).selected, None);
}

#[test]
fn a_critical_primary_interrupts_and_restores_the_pinned_peek() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.post(media(), now);
    island.post(timer("a"), now);
    island.input(MONITOR, Input::RightClick(Segment::Satellite), now);
    island.input(MONITOR, Input::Wheel(1.0), now);

    let check_peek = |island: &IslandService, at, activity: Activity| {
        assert!(island.pinned(MONITOR));
        assert_eq!(island.get(MONITOR).selected.as_ref(), Some(timer("a").id()));
        let expected = Content {
            presentation: Presentation::Peek,
            activity: Some(activity),
            satellite: None,
        };
        assert_eq!(island.content(MONITOR, at), [None, Some((expected, 1.0))]);
    };
    check_peek(&island, now + ms(1000), timer("a"));
    island.post(battery(), now + ms(1000));
    check_peek(&island, now + ms(2000), battery());
    island.withdraw(battery().id(), now + ms(2000));
    check_peek(&island, now + ms(3000), timer("a"));
}

#[test]
fn stack_scroll_owns_the_wheel_only_while_there_is_a_choice() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.post(media(), now);
    assert_eq!(island.pointed(MONITOR), Some(media().id()));
    island.post(timer("a"), now);
    island.hover(MONITOR, true, true, now);
    island.set_segment(MONITOR, Segment::Satellite);
    assert_eq!(island.pointed(MONITOR), None);
    island.input(MONITOR, Input::Wheel(1.0), now);
    assert_eq!(island.deadline(), Some(now + HOVER_DELAY));
    island.expire(now + HOVER_DELAY);
    assert_eq!(segments(&island).0, Some(media().id().clone()));
    island.withdraw(timer("a").id(), now + HOVER_DELAY);
    assert_eq!(island.pointed(MONITOR), Some(media().id()));
}

#[test]
fn layout_changes_keep_clicks_and_peeks_on_the_visible_activity() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.layout = "compact";
    island.post(timer("a"), now);
    island.post(timer("b"), now);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(
        island.presentations.under(MONITOR, Segment::Satellite),
        Some(timer("a").id())
    );
    island.layout = "expanded";
    island.sync(now);
    for output in [MONITOR, OTHER] {
        assert_eq!(island.presentation(output), Presentation::Peek);
        assert_eq!(
            island.get(output).content.target().activity,
            Some(timer("a"))
        );
        assert!(!island.pinned(output));
    }
    island.input(MONITOR, Input::RightClick(Segment::Primary), now);
    island.input(MONITOR, Input::Wheel(1.0), now);
    assert_eq!(segments(&island).0, Some(timer("b").id().clone()));
    island.layout = "auto";
    island.withdraw(timer("b").id(), now);
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);
    assert!(island.pinned(MONITOR));
    assert_eq!(segments(&island).0, Some(timer("a").id().clone()));
    island.withdraw(timer("a").id(), now);
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
    assert!(!island.pinned(MONITOR));
}

#[test]
fn interrupted_peek_returns_to_the_live_pill_without_a_squeeze() {
    for motion in [Mode::Spring, Mode::Reduced] {
        let start = Instant::now();
        let mut island = compact(start);
        island.retime(Timings {
            motion,
            ..Timings::default()
        });
        let peek = start + HOVER_DELAY;
        island.expire(peek);
        assert_eq!(island.presentation(MONITOR), Presentation::Peek);

        let at = peek + ms(50);
        let pose = island.shape(MONITOR, at);
        let velocity = island.velocity(MONITOR, at);
        island.input(MONITOR, Input::Unhover, at);
        assert_eq!(island.presentation(MONITOR), Presentation::Compact);
        assert_eq!(island.spring(MONITOR).unwrap().next_due(), None);
        assert_eq!(island.velocity(MONITOR, at), velocity);
        if motion == Mode::Spring {
            assert_ne!(velocity, [0.0; 3]);
            assert_eq!(island.shape(MONITOR, at), pose);
        } else {
            assert_eq!(velocity, [0.0; 3]);
            assert_eq!(
                island.shape(MONITOR, at),
                island.shape(MONITOR, at + ms(1000))
            );
        }

        island.withdraw(media().id(), at + ms(20));
        assert_eq!(island.presentation(MONITOR), Presentation::Rest);
        assert_eq!(
            island.spring(MONITOR).unwrap().next_due().is_some(),
            motion == Mode::Spring
        );
    }
}

#[test]
fn stack_handoff_retargets_width_without_a_collapse_or_velocity_reset() {
    let start = Instant::now();
    let mut island = focused_on(MONITOR, start);
    island.post(timer("a"), start);
    island.post(timer("b"), start);
    island.measure_compact(
        HashMap::from([
            (timer("a").id().clone(), 100),
            (timer("b").id().clone(), 160),
        ]),
        start,
    );
    let before = island.heading(MONITOR, start).unwrap();
    let at = start + ms(50);
    let pose = island.shape(MONITOR, at);
    let speed = island.velocity(MONITOR, at);
    island.input(MONITOR, Input::Wheel(1.0), at);
    assert_eq!(island.shape(MONITOR, at), pose);
    assert_eq!(island.velocity(MONITOR, at), speed);
    assert_eq!(
        island.heading(MONITOR, at).unwrap().width,
        before.width + 60.0
    );
    island.withdraw(timer("b").id(), at + ms(20));
    assert_eq!(island.spring(MONITOR).unwrap().next_due(), None);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    island.post(timer("b"), at + ms(30));
    island.retime(Timings {
        motion: Mode::Reduced,
        ..Timings::default()
    });
    island.input(MONITOR, Input::Wheel(1.0), at + ms(40));
    assert_eq!(island.swap(MONITOR, at + ms(40)), 0.0);
    assert_eq!(island.velocity(MONITOR, at + ms(40)), [0.0; 3]);
}

// the top Satellite leaves the dots for the trailing segment, and comes back as one
#[test]
fn split_follows_the_frame_and_takes_the_top_satellite_from_the_dots() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.post(battery(), now);
    island.post(timer("a"), now);
    island.post(timer("b"), now);

    let later = now + Duration::from_secs(1);
    assert_eq!(island.presentation(MONITOR), Presentation::Split);
    assert_eq!(
        segments(&island),
        (Some(battery().id().clone()), Some(timer("b").id().clone()))
    );
    let dots = |island: &IslandService| -> Vec<Mark> {
        island
            .satellites(MONITOR)
            .shown(later)
            .into_iter()
            .map(|shown| shown.mark.clone())
            .collect()
    };
    assert_eq!(dots(&island), vec![Mark::Activity(timer("a"))]);

    island.withdraw(timer("a").id(), later);
    island.withdraw(timer("b").id(), later);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(segments(&island), (Some(battery().id().clone()), None));
}

/*
 * a Peek out of a Split shows one Activity, so the top Satellite is drawn nowhere else: the
 * dots keep it unless it is the one peeked
 */
#[test]
fn a_peek_out_of_a_split_keeps_the_other_satellites_as_dots() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.post(battery(), now);
    island.post(timer("a"), now);
    island.post(timer("b"), now);

    // the pointer over the primary peeks it, and the top Satellite is a dot beside it
    island.hover(MONITOR, true, true, now);
    island.set_segment(MONITOR, Segment::Primary);
    island.expire(now + HOVER_DELAY);
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);

    let later = now + Duration::from_secs(1);
    let dots = |island: &IslandService| -> Vec<Mark> {
        island
            .satellites(MONITOR)
            .shown(later)
            .into_iter()
            .map(|shown| shown.mark.clone())
            .collect()
    };
    assert_eq!(
        dots(&island),
        vec![Mark::Activity(timer("a")), Mark::Activity(timer("b"))]
    );
}

/*
 * along a side edge Peek and Tray are shorter than the pill they grow from, so a pointer still
 * at its end would be left out of the region (niri reports that as a leave) and the island
 * would collapse; on every edge the region holds where the pointer was until it moves on
 */
#[test]
fn a_small_form_growing_under_a_still_pointer_never_leaves_it_out() {
    use geometry::{COMPACT, Canvas, DEFAULT_LARGEST, Edge, Hang, REST, Side, input_area};

    let edges = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];
    let sides = [Side::Start, Side::Middle, Side::End];

    for (edge, side) in edges
        .into_iter()
        .flat_map(|edge| sides.map(|side| (edge, side)))
    {
        let hang = Hang { edge, side };
        let canvas = Canvas::around(DEFAULT_LARGEST, hang);
        let region = |island: &IslandService, at| {
            let shape = island.shape(MONITOR, at);
            let area = input_area(geometry::body(shape, hang, canvas), canvas);

            geometry::holding(area, island.under(MONITOR), hang, canvas)
        };
        let corners = |area: geometry::Rect| {
            let (right, bottom) = (area.right() - 1.0, area.y + area.height - 1.0);

            [
                (area.x, area.y),
                (right, area.y),
                (area.x, bottom),
                (right, bottom),
            ]
        };

        // Compact to Peek, Rest to Tray
        for (small, tray) in [(COMPACT, 0), (REST, 1)] {
            let now = Instant::now();
            let mut island = IslandService::new();
            island.resize((DEFAULT_LARGEST, TimePeek::ALL), HashMap::new(), hang, now);
            island.set_tray(tray, now);
            if small == COMPACT {
                island.post(media(), now);
            }
            let settled = now + Duration::from_secs(1);
            let from = region(&island, settled);

            island.hover(MONITOR, true, true, settled);
            island.expire(settled + HOVER_DELAY);
            assert_ne!(island.presentation(MONITOR), Presentation::Compact);

            // every frame of the morph, the region still holds each corner the pointer may be at
            for step in 0..=60 {
                let at = settled + HOVER_DELAY + ms(step * 16);
                let region = region(&island, at);
                for (x, y) in corners(from) {
                    assert!(
                        region.holds(x, y),
                        "{hang:?} {small:?} left ({x}, {y}) out at {step}"
                    );
                }
            }

            // moved onto the body it grew into, the region is the body's alone again
            let later = settled + Duration::from_secs(2);
            let body = input_area(
                geometry::body(island.shape(MONITOR, later), hang, canvas),
                canvas,
            );
            island.moved(
                MONITOR,
                body.x + body.width / 2.0,
                body.y + body.height / 2.0,
                canvas,
            );
            assert_eq!(island.under(MONITOR), None, "{hang:?} {small:?}");
        }
    }
}

// the segment the pointer is on when the hover delay ends peeks, not the one it came in on
#[test]
fn hover_peeks_the_segment_under_the_pointer_when_the_delay_ends() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.post(battery(), now);
    island.post(timer("a"), now);

    island.hover(MONITOR, true, true, now);
    island.set_segment(MONITOR, Segment::Satellite);
    island.expire(now + HOVER_DELAY);

    assert_eq!(island.presentation(MONITOR), Presentation::Peek);
    assert_eq!(segments(&island), (Some(timer("a").id().clone()), None));

    // a Peek shows one Activity, so the top Satellite is a dot no more there either
    assert!(
        island
            .satellites(MONITOR)
            .shown(now + Duration::from_secs(1))
            .is_empty()
    );

    island.hover(MONITOR, false, true, now + HOVER_DELAY);
    island.expire(now + HOVER_DELAY + GRACE);
    assert_eq!(island.presentation(MONITOR), Presentation::Split);
}

/*
 * a pointer still on the right end of a smaller body acts on the top Satellite once the body
 * becomes Split under it, with no motion to report the move
 */
#[test]
fn a_body_becoming_split_under_a_still_pointer_acts_on_the_segment_there() {
    use geometry::{COMPACT, input_area};

    let right_end = |shape| {
        let hang = geometry::Hang::default();
        let canvas = geometry::Canvas::around(geometry::DEFAULT_LARGEST, geometry::Hang::default());
        let body = geometry::body(shape, hang, canvas);

        geometry::segment(
            input_area(body, canvas).right() - 1.0,
            body.y,
            0.0,
            hang,
            canvas,
            COMPACT.width,
        )
    };

    // in Compact, a Satellite arriving before the hover delay ends is the one that peeks
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.post(battery(), now);
    island.hover(MONITOR, true, true, now);
    island.set_segment(MONITOR, right_end(COMPACT));

    island.post(timer("a"), now + ms(50));
    assert_eq!(island.presentation(MONITOR), Presentation::Split);
    island.expire(now + HOVER_DELAY);
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);
    assert_eq!(segments(&island), (Some(timer("a").id().clone()), None));

    // at Rest, which takes no hover, a right click on the settled Split pins the Satellite
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.hover(MONITOR, true, true, now);
    island.set_segment(MONITOR, right_end(REST));

    island.post(battery(), now);
    island.post(timer("a"), now);
    let settled = now + Duration::from_secs(1);
    assert!(island.settled(MONITOR, settled));
    assert_eq!(island.presentation(MONITOR), Presentation::Split);

    island.input(MONITOR, Input::RightClick(island.segment(MONITOR)), settled);
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);
    assert!(island.pinned(MONITOR));
    assert_eq!(segments(&island), (Some(timer("a").id().clone()), None));
}

// the primary trading places with the top Satellite slides both, with no fade
#[test]
fn segments_trading_places_slide_and_keep_asking_for_frames() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.post(timer("a"), now);
    island.post(timer("b"), now + ms(10));

    let settled = now + Duration::from_secs(1);
    assert_eq!(
        segments(&island),
        (Some(timer("a").id().clone()), Some(timer("b").id().clone()))
    );
    assert!(island.settled(MONITOR, settled));
    assert_eq!(island.swap(MONITOR, settled), 0.0);

    // past the dwell the newer one of the same Priority takes over
    let swapped = now + Duration::from_secs(2);
    island.expire(swapped);
    assert_eq!(
        segments(&island),
        (Some(timer("b").id().clone()), Some(timer("a").id().clone()))
    );
    assert_eq!(island.swap(MONITOR, swapped), 1.0);
    assert_eq!(
        presentations(&island, swapped),
        [(Presentation::Split, 1.0)]
    );
    assert!(!island.settled(MONITOR, swapped + ms(60)));

    let mid = island.swap(MONITOR, swapped + ms(60));
    assert!(0.0 < mid && mid < 1.0, "{mid}");

    let late = swapped + Duration::from_secs(1);
    assert_eq!(island.swap(MONITOR, late), 0.0);
    assert!(island.settled(MONITOR, late));
}
