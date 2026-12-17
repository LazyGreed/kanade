use super::*;

#[test]
fn departing_content_keeps_its_measured_width_and_progress_until_cleanup() {
    use crate::island::activity::Job;
    let start = Instant::now();
    let mut service = IslandService::for_inspection(Timings::default(), Hang::default(), start);
    let live = |serial, progress| {
        fixture::persistent(Id::new(Kind::Live, "departing"), Priority::Ongoing).with_detail(
            Detail::Live(Job {
                serial,
                title: if serial == 1 {
                    "Short"
                } else {
                    "A longer replacement job"
                }
                .into(),
                progress: Some(progress),
                ..Job::default()
            }),
        )
    };
    let original = live(1, 0);
    service.post(original.clone(), start);
    service.measure_compact(HashMap::from([(original.id().clone(), 137)]), start);
    let changed = start + Duration::from_secs(2);
    let moving = live(1, 1000);
    service.post(moving.clone(), changed);
    let at = changed + ms(30);
    let fraction = service.progress(&moving, at).unwrap();
    assert!(fraction.0 > 0.0 && fraction.0 < 1.0);
    service.withdraw(original.id(), at);
    service.measure_compact(HashMap::new(), at);
    let displayed = service
        .content("inspection", at)
        .into_iter()
        .flatten()
        .next()
        .unwrap()
        .0;
    assert_eq!(service.compact_width("inspection", Some(&displayed)), 137.0);
    assert_eq!(service.progress(&moving, at), Some(fraction));
    service.post(live(2, 500), at);
    service.measure_compact(HashMap::from([(original.id().clone(), 207)]), at);
    assert_eq!(service.compact_width("inspection", Some(&displayed)), 137.0);
    assert_eq!(service.compact_width("inspection", None), 207.0);
    assert!(
        service
            .content("inspection", at)
            .into_iter()
            .flatten()
            .any(|(content, _)| content.activity.as_ref().is_some_and(
                |activity| matches!(activity.detail(), Detail::Live(job) if job.serial == 1)
            ))
    );
    assert_eq!(service.progress(&moving, at), Some(fraction));
    assert_eq!(service.progress(&live(2, 500), at), Some((0.5, false)));
    service.withdraw(original.id(), at);
    service.measure_compact(HashMap::new(), at);
    assert_eq!(service.compact_width("inspection", Some(&displayed)), 137.0);
    assert_eq!(service.progress(&moving, at), Some(fraction));
    assert!(service.next_wake().is_some());
    service.advance_inspection(at + Duration::from_secs(2));
    assert!(service.sizes.compact.is_empty());
    assert!(service.progress.is_empty());
    assert_eq!(service.get("inspection").compact_from, None);
    assert_eq!(service.next_wake(), None);
}

#[test]
fn closing_settle_runs_at_the_same_deadline_in_coarse_and_fine_replays() {
    let start = Instant::now();
    let closing = start + Duration::from_secs(2);
    let setup = || {
        let mut service = IslandService::for_inspection(Timings::default(), Hang::default(), start);
        service.open("inspection", Surface::Controls, start);
        service.input("inspection", Input::Collapse, closing);
        service
    };
    let mut coarse = setup();
    let mut fine = setup();
    let due = coarse.spring("inspection").unwrap().next_due().unwrap();
    assert_eq!(coarse.next_wake(), Some(due));
    let target = coarse.heading("inspection", closing).unwrap();
    for elapsed in 0..2000 {
        let now = closing + ms(elapsed);
        fine.advance_inspection(now);
        if now >= due {
            coarse.advance_inspection(now);
            assert_eq!(
                coarse.shape("inspection", now),
                fine.shape("inspection", now)
            );
            assert_eq!(
                coarse.velocity("inspection", now),
                fine.velocity("inspection", now)
            );
        }
    }
    let end = closing + Duration::from_secs(2);
    assert_eq!(coarse.shape("inspection", end), target);
    assert!(coarse.settled("inspection", end));
    assert_eq!(coarse.next_wake(), None);
}

#[test]
fn progress_retargets_then_quiets_and_ends_with_its_identity() {
    use crate::island::activity::Job;
    let start = Instant::now();
    let mut service = IslandService::for_inspection(Timings::default(), Hang::default(), start);
    let live = |serial, progress| {
        fixture::persistent(Id::new(Kind::Live, "fraction"), Priority::Ongoing).with_detail(
            Detail::Live(Job {
                serial,
                progress,
                ..Job::default()
            }),
        )
    };
    service.post(live(1, Some(0)), start);
    let moving = live(1, Some(1000));
    let changed = start + Duration::from_millis(20);
    service.post(moving.clone(), changed);
    assert_eq!(service.progress(&moving, changed), Some((0.0, true)));
    let middle = changed + Duration::from_millis(50);
    let fraction = service.progress(&moving, middle).unwrap().0;
    assert!(fraction > 0.0 && fraction < 1.0);
    let reversed = live(1, Some(0));
    service.post(reversed.clone(), middle);
    assert!((service.progress(&reversed, middle).unwrap().0 - fraction).abs() < 1e-6);
    let end = middle + Duration::from_secs(2);
    assert_eq!(service.progress(&reversed, end), Some((0.0, false)));
    let restarted = live(2, Some(500));
    service.post(restarted.clone(), end);
    assert_eq!(service.progress(&restarted, end), Some((0.5, false)));
    service.post(live(2, None), end);
    service.advance_inspection(end + Duration::from_secs(2));
    assert!(service.progress.is_empty());
    let end = end + Duration::from_secs(2);
    service.post(restarted.clone(), end);
    service.withdraw(restarted.id(), end);
    service.advance_inspection(end + Duration::from_secs(2));
    assert!(service.progress.is_empty());
    let end = end + Duration::from_secs(2);
    let level = |percent| {
        fixture::persistent(Id::new(Kind::Brightness, "display"), Priority::Ongoing)
            .with_detail(Detail::Brightness(percent))
    };
    service.post(level(0), end);
    service.post(level(100), end);
    assert_eq!(service.progress(&level(100), end), Some((0.0, true)));
    service.retime(Timings {
        motion: Mode::Reduced,
        ..Timings::default()
    });
    assert_eq!(
        service.progress(&level(100), end + Duration::from_secs(1)),
        Some((1.0, false))
    );
}

// a configured timing replaces its default everywhere it applies
#[test]
fn configured_timings_time_the_island() {
    let now = Instant::now();
    let mut island = IslandService::new();
    island.timings = Timings {
        expand: ms(400),
        hover: ms(300),
        grace: ms(600),
        ..Timings::default()
    };

    island.post(media(), now);
    island.hover(MONITOR, true, true, now);
    assert_eq!(island.deadline(), Some(now + ms(300)));

    island.expire(now + ms(300));
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);

    island.hover(MONITOR, false, true, now + ms(300));
    assert_eq!(island.deadline(), Some(now + ms(900)));

    island.open(MONITOR, Surface::Controls, now + ms(1_000));
    assert!(!island.settled(MONITOR, now + ms(1_000) + EXPAND));
}

#[test]
fn level_peek_uses_the_selected_segment_and_returns_to_the_interrupted_form() {
    use crate::island::activity::{Device, Volume};
    let start = Instant::now();
    let level = fixture::persistent(Id::new(Kind::Volume, "speaker"), Priority::Ongoing)
        .with_detail(Detail::Volume(Volume {
            device: Device::Speaker,
            percent: 70,
            muted: false,
        }));
    for (segment, small) in [
        (Segment::Primary, geometry::COMPACT),
        (Segment::Satellite, geometry::SPLIT),
    ] {
        let mut island = IslandService::new();
        island.post(level.clone(), start);
        if segment == Segment::Satellite {
            island.post(battery(), start);
        }
        let now = start + ms(1000);
        assert_eq!(island.shape(MONITOR, now), small);
        island.hover(MONITOR, true, true, now);
        island.input(MONITOR, Input::Hover(segment), now);
        let target = island.heading(MONITOR, now).unwrap();
        assert_eq!(target.width, 268.0);
        let content = island.get(MONITOR).content.target();
        assert_eq!(island.compact_width(MONITOR, Some(content)), target.width);
        assert_eq!(island.compact_width(MONITOR, None), geometry::COMPACT.width);
        assert_eq!(island.under(MONITOR), Some(small));
        let at = now + ms(40);
        let moving = island.shape(MONITOR, at);
        island.input(MONITOR, Input::Unhover, at);
        assert_eq!(island.shape(MONITOR, at), moving);
        assert_eq!(island.shape(MONITOR, at + ms(1000)), small);
    }

    let mut island = IslandService::new();
    island.timings.motion = Mode::Reduced;
    island.post(level, start);
    island.input(MONITOR, Input::Hover(Segment::Primary), start);
    assert_eq!(island.shape(MONITOR, start).width, 268.0);
    let mut island = compact(start);
    island.input(MONITOR, Input::Hover(Segment::Primary), start);
    assert_eq!(island.heading(MONITOR, start), Some(geometry::PEEK));
}

#[test]
fn display_motion_is_independent_before_input_and_after_override_removal() {
    let now = Instant::now();
    let mut island = IslandService::new();
    let holds = island.sizes.holds("");
    island.sizes.fits.insert(MONITOR.into(), holds);
    island.sizes.fits.insert("DP-1".into(), holds);
    let reduced = Timings {
        motion: Mode::Reduced,
        reduced_fade: ms(40),
        ..Timings::default()
    };
    let fast = Timings {
        expand: ms(75),
        damping: 1.0,
        ..Timings::default()
    };
    let overrides = HashMap::from([(MONITOR.to_owned(), reduced), ("DP-1".into(), fast)]);
    assert!(island.set_output_timings(overrides.clone(), now));
    assert!(!island.set_output_timings(overrides, now));
    island.post(media(), now);
    assert_eq!(island.shape(MONITOR, now), geometry::COMPACT);
    assert_ne!(island.shape("DP-1", now), geometry::COMPACT);
    assert!(island.settled(MONITOR, now + ms(40)));
    assert!(!island.settled("DP-1", now + ms(40)));
    assert_ne!(
        island.shape("DP-1", now + ms(40)),
        island.shape("DP-2", now + ms(40))
    );
    island.set_pressed(MONITOR, true, now);
    assert_eq!(island.press_scale(MONITOR, now + ms(40)), 1.0);

    let later = now + ms(1000);
    assert!(island.set_output_timings(HashMap::new(), later));
    island.open(MONITOR, Surface::Controls, later);
    assert_ne!(island.shape(MONITOR, later), geometry::CONTROLS);
    assert_eq!(island.timings_on("DP-1"), island.timings());
}

// geometry is there at once, the content crossfades for the configured reduced-motion duration
#[test]
fn reduced_motion_snaps_the_shape_and_fades_the_content() {
    let now = Instant::now();
    let mut island = IslandService::new();
    island.timings.motion = Mode::Reduced;
    island.timings.reduced_fade = ms(40);

    island.open(MONITOR, Surface::Controls, now);

    assert_eq!(island.shape(MONITOR, now), geometry::CONTROLS);
    assert!(!island.settled(MONITOR, now + ms(20)));
    assert!(island.settled(MONITOR, now + ms(40)));

    let content = |at| -> Vec<_> {
        island
            .content(MONITOR, at)
            .into_iter()
            .flatten()
            .map(|(content, _)| content.presentation)
            .collect()
    };

    assert_eq!(content(now + ms(10)), [Presentation::Rest]);
    assert_eq!(
        content(now + ms(70)),
        [Presentation::Expanded(Surface::Controls)]
    );
}

#[test]
fn resizing_an_existing_body_morphs_between_edge_orientations_without_a_jump() {
    use geometry::{Canvas, DEFAULT_LARGEST, Edge, Hang};

    for edge in [Edge::Left, Edge::Right] {
        for battery in [false, true] {
            let start = Instant::now();
            let top = Hang::default();
            let side = Hang { edge, ..top };
            let peek = TimePeek {
                battery,
                ..TimePeek::default()
            };
            let mut island = IslandService::new();
            island.resize((DEFAULT_LARGEST, peek), HashMap::new(), top, start);

            // An Activity returning to Rest leaves a real spring on the untouched Island.
            let activity = timer("existing");
            let id = activity.id().clone();
            island.post(activity, start);
            island.withdraw(&id, start + ms(1000));
            let mut now = start + ms(2000);
            assert!(island.spring(MONITOR).is_some());
            assert_eq!(island.presentation(MONITOR), Presentation::Rest);
            assert_eq!(island.shape(MONITOR, now), geometry::REST);

            for hang in [side, top] {
                let pose = island.shape(MONITOR, now);
                let velocity = island.velocity(MONITOR, now);
                assert!(island.resize((DEFAULT_LARGEST, peek), HashMap::new(), hang, now));
                assert_eq!(island.presentation(MONITOR), Presentation::Rest);
                assert_eq!(island.shape(MONITOR, now), pose);
                assert_eq!(island.velocity(MONITOR, now), velocity);
                let target = geometry::rest(hang, battery);
                assert_eq!(island.heading(MONITOR, now), Some(target));
                let canvas = Canvas::around(DEFAULT_LARGEST, hang);
                assert_eq!(island.canvas(MONITOR), canvas);

                now += ms(2000);
                assert!(island.settled(MONITOR, now));
                assert_eq!(island.shape(MONITOR, now), target);
                assert_eq!(island.canvas(MONITOR), canvas);
            }
        }
    }
}

#[test]
fn side_morphs_preserve_the_displayed_pose_from_the_first_leg() {
    use geometry::{Canvas, DEFAULT_LARGEST, Edge, Hang};

    for edge in [Edge::Left, Edge::Right] {
        for battery in [false, true] {
            let now = Instant::now();
            let hang = Hang {
                edge,
                ..Hang::default()
            };
            let peek = TimePeek {
                battery,
                ..TimePeek::default()
            };
            let mut island = IslandService::for_inspection(Timings::default(), hang, now);
            let monitor = "inspection";
            island.resize((DEFAULT_LARGEST, peek), HashMap::new(), hang, now);
            let canvas = Canvas::around(DEFAULT_LARGEST, hang);
            let rest = geometry::rest(hang, battery);
            assert_eq!(island.shape(monitor, now), rest);

            island.open(monitor, Surface::Controls, now);
            assert_eq!(island.shape(monitor, now), rest);
            assert_eq!(island.velocity(monitor, now), [0.0; 3]);
            assert_eq!(island.heading(monitor, now), Some(geometry::CONTROLS));

            for (elapsed, surface) in [
                (40, None),
                (75, Some(Surface::Media)),
                (110, Some(Surface::Controls)),
            ] {
                let at = now + ms(elapsed);
                let pose = island.shape(monitor, at);
                let velocity = island.velocity(monitor, at);
                match surface {
                    Some(surface) => island.open(monitor, surface, at),
                    None => island.input(monitor, Input::Collapse, at),
                }
                assert_eq!(island.shape(monitor, at), pose);
                assert_eq!(island.velocity(monitor, at), velocity);
                assert_eq!(island.canvas(monitor), canvas);
            }

            let settled = now + ms(2000);
            assert_eq!(island.shape(monitor, settled), geometry::CONTROLS);
            island.input(monitor, Input::Collapse, settled);
            assert_eq!(island.shape(monitor, settled + ms(2000)), rest);
            assert_eq!(island.canvas(monitor), canvas);
        }
    }
}

#[test]
fn a_size_reaim_uses_the_reloaded_motion_mode() {
    let start = Instant::now();
    let mut island = IslandService::new();
    island.open(MONITOR, Surface::Launcher, start);
    let now = start + ms(1000);
    island.retime(Timings {
        motion: Mode::Reduced,
        ..Timings::default()
    });
    assert!(island.fit(Surface::Launcher, 300.0, None, now));
    assert_eq!(island.heading(MONITOR, now).unwrap().height, 300.0);
    assert_eq!(island.shape(MONITOR, now).height, 300.0);
    assert!(island.settled(MONITOR, now + ms(100)));
    let now = now + ms(1000);
    island.retime(Timings {
        motion: Mode::Spring,
        ..Timings::default()
    });
    assert!(island.fit(Surface::Launcher, 350.0, None, now));
    assert_eq!(island.heading(MONITOR, now).unwrap().height, 350.0);
    assert_eq!(island.shape(MONITOR, now).height, 300.0);
    assert_ne!(island.shape(MONITOR, now + ms(20)).height, 300.0);
    assert_eq!(island.shape(MONITOR, now + ms(2000)).height, 350.0);
}

fn during_fade_in(island: &IslandService, start: Instant, target: Presentation) -> Instant {
    (0..400)
        .map(|step| start + ms(step))
        .find(|at| {
            matches!(presentations(island, *at)[..], [(shown, opacity)]
                if shown == target && (0.1..0.9).contains(&opacity))
        })
        .expect("target should be partially visible during the handoff")
}

#[test]
fn playback_update_during_collapse_keeps_only_the_same_cover() {
    let now = Instant::now();
    let mut island = IslandService::new();
    island.layout = "expanded";
    let mut track = Track {
        art: Some("cover".into()),
        playing: true,
        ..Track::default()
    };
    island.post(media().with_detail(Detail::Media(track.clone())), now);
    island.input(MONITOR, Input::Open(Surface::Media), now);
    let start = now + ms(1000);
    island.input(MONITOR, Input::Collapse, start);
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);
    let at = during_fade_in(&island, start, Presentation::Peek);
    let before = presentations(&island, at);
    track.playing = false;
    island.post(media().with_detail(Detail::Media(track.clone())), at);
    assert_eq!(presentations(&island, at), before);
    assert_eq!(
        island.media_peek(MONITOR, at),
        Some(&(media().id().clone(), track.clone()))
    );
    track.art = Some("replacement".into());
    island.post(media().with_detail(Detail::Media(track)), at);
    assert!(island.media_peek(MONITOR, at).is_none());
}

#[test]
fn media_cover_survives_the_handoff_and_stops_on_interruption() {
    let now = Instant::now();
    let mut island = IslandService::new();
    let track = Track {
        art: Some("cover".into()),
        ..Track::default()
    };
    island.post(media().with_detail(Detail::Media(track.clone())), now);
    island.input(MONITOR, Input::Hover(Segment::Primary), now);
    let start = now + ms(1000);
    assert_eq!(island.shape(MONITOR, start).width, geometry::PEEK.width);
    island.input(MONITOR, Input::Click(Segment::Primary), start);
    let at = during_fade_in(&island, start, Presentation::Expanded(Surface::Media));
    assert_eq!(
        island.media_peek(MONITOR, at),
        Some(&(media().id().clone(), track))
    );
    assert!(island.media_peek(MONITOR, start + ms(2000)).is_none());
    island.input(MONITOR, Input::Open(Surface::Notifications), at);
    assert!(island.media_peek(MONITOR, at).is_none());
}

// the old content fades out with the start of the morph, the new one in toward its end
#[test]
fn content_crossfades_with_the_morph() {
    let now = Instant::now();
    let mut island = compact(now);

    let settled = now + Duration::from_secs(1);
    assert_eq!(
        island.content(MONITOR, settled),
        [
            None,
            Some((
                Content::new(Presentation::Compact, Some(media()), None, None),
                1.0
            ))
        ]
    );

    island.input(MONITOR, Input::Click(Segment::Primary), settled);

    let media = Presentation::Expanded(Surface::Media);
    let shown = |at| presentations(&island, at);

    assert_eq!(shown(settled), [(Presentation::Compact, 1.0)]);

    let mut seen_media = false;

    for step in 0..400 {
        let at = settled + ms(step);
        let content = shown(at);

        assert!(content.len() <= 1, "{content:?}");

        if let [(presentation, _)] = content[..] {
            assert!(
                !seen_media || presentation == media,
                "{content:?} at {step}"
            );
            seen_media |= presentation == media;
        }
    }

    assert_eq!(shown(settled + ms(1_000)), [(media, 1.0)]);
}

// Notifications and Launcher share one shape, so the body's phase still runs in place.
#[test]
fn same_shape_surface_switch_still_crossfades() {
    let now = Instant::now();
    let mut island = compact(now);

    island.input(MONITOR, Input::Click(Segment::Primary), now);
    island.input(MONITOR, Input::Open(Surface::Notifications), now);

    let notifications = Presentation::Expanded(Surface::Notifications);
    let launcher = Presentation::Expanded(Surface::Launcher);
    let switch = now + Duration::from_secs(1);

    assert_eq!(island.presentation(MONITOR), notifications);
    assert!(island.settled(MONITOR, switch));

    let shape = island.shape(MONITOR, switch);

    island.input(MONITOR, Input::Open(Surface::Launcher), switch);

    assert_eq!(island.presentation(MONITOR), launcher);
    assert_eq!(
        geometry::shape(
            notifications,
            geometry::DEFAULT_LARGEST,
            Hang::default(),
            TimePeek::ALL
        ),
        geometry::shape(
            launcher,
            geometry::DEFAULT_LARGEST,
            Hang::default(),
            TimePeek::ALL
        )
    );
    assert!(!island.settled(MONITOR, switch));

    let shown = |at| presentations(&island, at);

    assert_eq!(shown(switch), [(notifications, 1.0)]);

    /*
     * Notifications fades out to nothing, then Launcher fades in from nothing; never back, never
     * both. Nothing shows only at the instant of the handover, so each side of it is near empty
     */
    let mut last = (notifications, 1.0);
    let mut handover = None;
    let mut step = 0;

    while !island.settled(MONITOR, switch + ms(step)) {
        let at = switch + ms(step);

        assert_eq!(island.shape(MONITOR, at), shape);

        if let [now] = shown(at)[..] {
            match (last.0 == notifications, now.0 == notifications) {
                (true, true) => assert!(now.1 <= last.1, "Notifications grew at {step} ms"),
                (false, false) => assert!(now.1 >= last.1, "Launcher dipped at {step} ms"),
                (true, false) => handover = Some((last.1, now.1)),
                (false, true) => panic!("Notifications came back at {step} ms"),
            }

            last = now;
        } else {
            assert_eq!(shown(at), [], "both at {step} ms");
        }

        step += 1;

        assert!(step < 1_000, "never settled");
    }

    let (out, into) = handover.expect("never handed over to Launcher");

    assert!(out < 0.1 && into < 0.1, "handed over at {out} -> {into}");
    assert_eq!(shown(switch + ms(step)), [(launcher, 1.0)]);
}

// input that changes no Presentation starts no motion
#[test]
fn unchanged_presentation_stays_settled() {
    let now = Instant::now();
    let mut island = expanded(now);
    let later = now + Duration::from_secs(1);

    island.input(MONITOR, Input::Click(Segment::Primary), later);
    island.post(
        fixture::persistent(Id::new(Kind::Notification, "7"), Priority::Actionable),
        later,
    );

    assert!(island.settled(MONITOR, later));
}

#[test]
fn body_pull_survives_hover_and_release_outside() {
    let now = Instant::now();
    for activity in [None, Some(timer("pull")), Some(media())] {
        let mut island = IslandService::new();
        let expected = if activity == Some(media()) {
            Surface::Media
        } else {
            Surface::Controls
        };
        if let Some(activity) = activity {
            island.post(activity, now);
        }
        let start = now + ms(1000);
        island.hover(MONITOR, true, true, start);
        island.begin_pull(MONITOR);
        let height = island.shape(MONITOR, start).height;
        island.pull(MONITOR, 0.0, 12.0);
        assert!(island.shape(MONITOR, start).height > height);
        island.expire(start + HOVER_DELAY);
        let outside = start + HOVER_DELAY + ms(1);
        island.hover(MONITOR, false, true, outside);
        island.pull(MONITOR, 0.0, 72.0);
        assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);
        let release = outside + ms(350);
        island.expire(release);
        assert!(island.end_pull(MONITOR, true, release));
        assert_eq!(
            island.presentation(MONITOR),
            Presentation::Expanded(expected)
        );
    }
}

#[test]
fn short_or_reversed_pulls_cancel_and_only_taps_keep_the_click() {
    let now = Instant::now();
    let mut island = IslandService::new();
    let height = island.shape(MONITOR, now).height;
    island.begin_pull(MONITOR);
    island.pull(MONITOR, 1.0, 2.0);
    assert!(!island.end_pull(MONITOR, true, now));
    for (x, y) in [(0.0, 0.0), (0.0, 26.0), (80.0, 72.0), (0.0, -60.0)] {
        island.begin_pull(MONITOR);
        island.pull(MONITOR, 0.0, 72.0);
        island.pull(MONITOR, x, y);
        let before = island.shape(MONITOR, now);
        assert!(island.end_pull(MONITOR, true, now));
        assert_eq!(island.shape(MONITOR, now), before);
        assert_eq!(island.shape(MONITOR, now + ms(1000)).height, height);
        assert!(island.settled(MONITOR, now + ms(1000)));
        assert!(!island.expanded(MONITOR));
    }
    island.begin_pull(MONITOR);
    island.pull(MONITOR, 0.0, 72.0);
    island.end_pull(MONITOR, false, now);
    let settled = now + ms(600);
    assert!(island.settled(MONITOR, settled));
    assert_eq!(island.shape(MONITOR, settled).height, height);
    assert!(island.end_pull(MONITOR, true, now));
    assert!(!island.expanded(MONITOR));
}

#[test]
fn reduced_motion_still_accepts_a_pull_without_stretch() {
    let now = Instant::now();
    let mut island = IslandService::new();
    island.retime(Timings {
        motion: Mode::Reduced,
        ..Timings::default()
    });
    let before = island.shape(MONITOR, now);
    island.begin_pull(MONITOR);
    island.pull(MONITOR, 0.0, 72.0);
    assert_eq!(island.shape(MONITOR, now), before);
    assert!(island.end_pull(MONITOR, true, now));
    assert!(island.expanded(MONITOR));
}

#[test]
fn a_press_swells_on_a_short_spring_and_the_release_returns_it() {
    let now = Instant::now();
    let mut island = IslandService::new();

    assert_eq!(island.press_scale(MONITOR, now), 1.0);
    assert!(island.press_settled(MONITOR, now));

    island.set_pressed(MONITOR, true, now);
    assert_eq!(island.press_scale(MONITOR, now), 1.0);
    assert!(island.press_scale(MONITOR, now + ms(45)) > 1.0);
    assert!(!island.press_settled(MONITOR, now + ms(45)));

    // Another monitor stays completely unscaled while MONITOR swells and settles.
    assert_eq!(island.press_scale("DP-1", now + ms(45)), 1.0);
    assert!(island.press_settled("DP-1", now + ms(45)));

    let held = now + Duration::from_secs(1);
    assert_eq!(island.press_scale(MONITOR, held), PRESS_SCALE);
    assert!(island.press_settled(MONITOR, held));

    island.set_pressed(MONITOR, false, held);
    let falling = island.press_scale(MONITOR, held + ms(45));
    assert!(falling < PRESS_SCALE && falling > 1.0);
    assert!(!island.press_settled(MONITOR, held + ms(45)));
    assert_eq!(island.press_scale("DP-1", held + ms(45)), 1.0);
    assert!(island.press_settled("DP-1", held + ms(45)));
    assert_eq!(
        island.press_scale(MONITOR, held + Duration::from_secs(1)),
        1.0
    );
    assert!(island.press_settled(MONITOR, held + Duration::from_secs(1)));
}

#[test]
fn a_press_already_held_is_not_written_again() {
    let now = Instant::now();
    let (mut once, mut twice) = (IslandService::new(), IslandService::new());

    once.set_pressed(MONITOR, true, now);
    twice.set_pressed(MONITOR, true, now);
    twice.set_pressed(MONITOR, true, now + ms(30));

    // a second write would restart the leg, and the two would part after it
    for at in [10, 30, 45, 60, 90] {
        assert_eq!(
            once.press_scale(MONITOR, now + ms(at)),
            twice.press_scale(MONITOR, now + ms(at))
        );
    }
}

#[test]
fn reduced_motion_never_swells() {
    let now = Instant::now();
    let mut island = IslandService::new();
    island.retime(Timings {
        motion: Mode::Reduced,
        ..Timings::default()
    });

    island.set_pressed(MONITOR, true, now);
    assert_eq!(island.press_scale(MONITOR, now), 1.0);
    assert_eq!(island.press_scale(MONITOR, now + ms(45)), 1.0);
    assert_eq!(
        island.press_scale(MONITOR, now + Duration::from_secs(1)),
        1.0
    );
    assert!(island.press_settled(MONITOR, now));

    // turning motion back on under the same held press does not jump to the old target
    island.retime(Timings::default());
    assert_eq!(
        island.press_scale(MONITOR, now + Duration::from_secs(1)),
        1.0
    );
}
