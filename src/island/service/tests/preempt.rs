use super::*;

// switching on through workspaces: each step moves the pager's mark where it stands, mid-morph
// or settled
#[test]
fn a_moved_level_redraws_in_place() {
    let level = |index| {
        workspace().with_detail(Detail::Workspace(Workspace {
            index,
            count: 9,
            name: None,
        }))
    };
    let showing = |island: &IslandService, at| {
        island.content(MONITOR, at).map(|shown| {
            shown.map(|(content, opacity)| (content.activity.map(|a| a.detail().clone()), opacity))
        })
    };

    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    island.post(level(2), now + ms(500));

    // mid-morph, the step only changes what fades in
    let mid = now + ms(560);
    let before = showing(&island, mid);
    island.post(level(3), mid);
    let after = showing(&island, mid);

    assert_eq!(before[0], after[0]);
    assert_eq!(
        before[1].as_ref().map(|(_, o)| *o),
        after[1].as_ref().map(|(_, o)| *o)
    );
    assert_eq!(
        island.get(MONITOR).content.target().activity,
        Some(level(3))
    );

    let settled = now + Duration::from_secs(1);
    assert!(island.settled(MONITOR, settled));

    island.post(level(4), settled);
    assert!(island.settled(MONITOR, settled));
    assert_eq!(
        showing(&island, settled),
        [None, Some((Some(level(4).detail().clone()), 1.0))]
    );
}

#[test]
fn a_workspace_switch_shows_only_on_the_focused_island() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(workspace(), now);

    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(island.presentation(OTHER), Presentation::Rest);

    // focus moves it, an untouched island included
    island.set_niri(Some(OTHER.to_owned()), false, now + ms(100));

    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
    assert_eq!(island.presentation(OTHER), Presentation::Compact);
    assert_eq!(island.presentation("DP-1"), Presentation::Rest);
}

// Scope::Output never reaches the shared untouched frame, so the output has to be named
// before sync or the satellite is missing until something touches that output
#[test]
fn an_urgent_workspace_shows_on_an_output_the_island_has_not_touched() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    let urgent = Activity::new(
        Id::new(Kind::Workspace, "urgent-3"),
        Priority::Ongoing,
        Lifetime::Persistent,
        Scope::Global,
        Interrupt::None,
    )
    .unwrap()
    .on_output(OTHER);

    island.post(urgent.clone(), now);

    let showing = |island: &IslandService, monitor, at| {
        island
            .satellites(monitor)
            .shown(at)
            .into_iter()
            .filter_map(|shown| match shown.mark {
                Mark::Activity(activity) => Some(activity.id().clone()),
                Mark::Overflow(_) => None,
            })
            .collect::<Vec<_>>()
    };

    let later = now + Duration::from_secs(1);
    assert_eq!(showing(&island, OTHER, later), [urgent.id().clone()]);
    assert!(showing(&island, MONITOR, later).is_empty());
    assert!(showing(&island, "DP-1", later).is_empty());
    assert!(island.frame(OTHER, later).primary.is_none());
    assert_eq!(
        island.frame(OTHER, later).satellites.as_slice(),
        std::slice::from_ref(&urgent)
    );
    assert!(island.frame(MONITOR, later).satellites.is_empty());

    // a later hover must not replace this island with the shared empty state
    island.hover(OTHER, true, false, later);
    assert_eq!(showing(&island, OTHER, later), [urgent.id().clone()]);

    island.withdraw(urgent.id(), later);
    let gone = later + Duration::from_secs(1);
    assert!(showing(&island, OTHER, gone).is_empty());
    assert!(island.frame(OTHER, gone).satellites.is_empty());
}

#[test]
fn global_post_morphs_every_island_touched_or_not() {
    let now = Instant::now();
    let later = now + Duration::from_secs(1);
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);

    for monitor in [MONITOR, OTHER, "DP-1"] {
        assert_eq!(island.presentation(monitor), Presentation::Compact);
        assert!(!island.settled(monitor, now + ms(1)), "{monitor}");
        assert_eq!(island.shape(monitor, later), geometry::COMPACT, "{monitor}");
    }

    // touching one mid-morph keeps its motion
    let mid = now + ms(60);
    let shape = island.shape(OTHER, mid);

    island.hover(OTHER, true, true, mid);
    assert_eq!(island.shape(OTHER, mid), shape);

    island.withdraw(media().id(), later);

    for monitor in [MONITOR, OTHER, "DP-1"] {
        assert_eq!(
            island.presentation(monitor),
            Presentation::Rest,
            "{monitor}"
        );
    }
}

#[test]
fn click_opens_the_surface_of_what_shows() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    let toast = fixture::shown(
        Id::new(Kind::Notification, "7"),
        Priority::Actionable,
        Duration::from_secs(5),
    );

    island.post(media(), now);
    island.post(toast, now);
    island.input(MONITOR, Input::Click(Segment::Primary), now);

    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Notifications)
    );
}

// listen() wakes when the primary's dwell ends, and the island moves on to the newer one
#[test]
fn the_island_follows_the_primary_once_its_dwell_ends() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    let history = fixture::persistent(Id::new(Kind::Notification, "7"), Priority::Media);

    island.post(media(), now);
    island.post(history, now + ms(100));
    assert_eq!(island.deadline(), Some(now + arbiter::DWELL));

    island.input(MONITOR, Input::Click(Segment::Primary), now + ms(200));
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Media)
    );
    island.input(MONITOR, Input::Collapse, now + ms(300));

    island.expire(now + arbiter::DWELL);
    island.input(
        MONITOR,
        Input::Click(Segment::Primary),
        now + arbiter::DWELL,
    );
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Notifications)
    );
}

#[test]
fn critical_arriving_collapses_the_open_surface_once() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    island.open(MONITOR, Surface::Media, now);
    island.post(battery(), now + ms(100));

    // the song is beside the battery now
    assert_eq!(island.presentation(MONITOR), Presentation::Split);
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
    assert_eq!(shown(&island, MONITOR, now + ms(100)), Some(battery()));

    // reopened over it, a repost of the same Activity leaves it open
    island.input(MONITOR, Input::Click(Segment::Primary), now + ms(200));
    island.post(battery(), now + ms(300));

    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Controls)
    );
}

// the same Id escalated to Critical arrives, though it was registered all along
#[test]
fn ongoing_activity_becoming_critical_preempts_open_surface() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    let low = fixture::persistent(Id::new(Kind::Battery, "BAT0"), Priority::Ongoing);

    island.post(low, now);
    island.open(MONITOR, Surface::Controls, now + ms(100));
    island.post(battery(), now + ms(200));

    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
    assert_eq!(shown(&island, MONITOR, now + ms(200)), Some(battery()));
}

// past its expiry it is gone, even before expire() sweeps it, so a repost arrives again
#[test]
fn expired_critical_reposted_preempts_again() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    let call = call();

    island.post(call.clone(), now);

    let expiry = now + OSD;

    island.open(MONITOR, Surface::Controls, expiry);
    island.post(call.clone(), expiry);

    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(shown(&island, MONITOR, expiry), Some(call));
}

#[test]
fn a_focused_output_preempt_preempts_only_the_focused_island() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    let call = call();

    island.input(OTHER, Input::Click(Segment::Primary), now);
    island.post(call.clone(), now);
    assert!(island.expanded(OTHER));

    island.withdraw(call.id(), now);
    island.set_niri(Some(OTHER.to_owned()), false, now);
    island.post(call, now);
    assert!(!island.expanded(OTHER));
}

// its own Surface already shows it, so stays open; any other collapses
#[test]
fn a_preempt_leaves_its_own_surface_open() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    let countdown = Activity::new(
        Id::new(Kind::Session, "countdown"),
        Priority::Critical,
        Lifetime::Persistent,
        Scope::Global,
        Interrupt::Preempt,
    )
    .unwrap();

    island.open(MONITOR, Surface::Session, now);
    island.input(MONITOR, Input::RightClick(Segment::Primary), now);
    island.post(countdown.clone(), now + ms(100));
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Session)
    );
    assert!(island.pinned(MONITOR));

    island.withdraw(countdown.id(), now + ms(200));
    island.open(MONITOR, Surface::Launcher, now + ms(200));
    island.post(countdown.clone(), now + ms(300));
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(shown(&island, MONITOR, now + ms(300)), Some(countdown));

    // any Kind with a Surface of its own
    let urgent = Activity::new(
        Id::new(Kind::Notification, "urgent"),
        Priority::Critical,
        Lifetime::Persistent,
        Scope::Global,
        Interrupt::Preempt,
    )
    .unwrap();

    island.open(MONITOR, Surface::Notifications, now + ms(400));
    island.post(urgent, now + ms(500));
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Notifications)
    );
}

#[test]
fn critical_never_preempts_under_the_overview() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.set_niri(Some(MONITOR.to_owned()), true, now);
    island.post(battery(), now);
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);

    island.set_niri(Some(MONITOR.to_owned()), false, now);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
}

#[test]
fn debug_commands_post_withdraw_and_toggle_dnd() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    assert_eq!(
        island.resolve(Command::Withdraw(media().id().clone())),
        Ok(None)
    );

    run(&mut island, Command::Post(media()), now);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);

    run(&mut island, Command::Withdraw(media().id().clone()), now);
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);

    assert_eq!(
        run(&mut island, Command::ToggleDnd, now),
        Some(Effect::Dnd(true))
    );
    assert!(island.dnd());
    assert_eq!(
        run(&mut island, Command::ToggleDnd, now),
        Some(Effect::Dnd(false))
    );
    assert!(!island.dnd());

    // setting it as it is writes nothing
    assert_eq!(island.resolve(Command::SetDnd(false)), Ok(None));
    assert_eq!(
        run(&mut island, Command::SetDnd(true), now),
        Some(Effect::Dnd(true))
    );
    assert_eq!(island.resolve(Command::SetDnd(true)), Ok(None));
    assert_eq!(
        run(&mut island, Command::SetDnd(false), now),
        Some(Effect::Dnd(false))
    );

    // the overview hides what they post, it does not refuse them
    island.set_niri(Some(MONITOR.to_owned()), true, now);
    assert_eq!(
        island.resolve(Command::Post(media())),
        Ok(Some(Effect::Post(media())))
    );
}

#[test]
fn dnd_hides_a_toast_and_brings_it_back() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    let toast = fixture::shown(
        Id::new(Kind::Notification, "7"),
        Priority::Passive,
        Duration::from_secs(5),
    );

    island.post(toast.clone(), now);
    island.set_dnd(true, now + ms(100));
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);

    island.set_dnd(false, now + ms(200));
    assert_eq!(shown(&island, MONITOR, now + ms(200)), Some(toast));
}
