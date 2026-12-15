use super::*;

#[test]
fn satellite_only_notices_never_take_an_open_surface() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.open(MONITOR, Surface::Media, now);
    island.post(battery().on_output(OTHER), now);
    island.post(auto("7").on_output(MONITOR), now);
    assert_eq!(island.surface(), Some(Surface::Media));
    assert!(!island.auto());
}

#[test]
fn lower_priority_auto_expand_cannot_cover_a_critical_alert_under_feedback() {
    let start = Instant::now();
    let mut island = focused_on(MONITOR, start);
    island.post(battery(), start);
    island.post(
        fixture::shown(Id::new(Kind::Volume, "speaker"), Priority::Feedback, OSD),
        start,
    );
    island.post(auto("7"), start);
    assert!(!island.auto());
    island.expire(start + OSD);
    assert_eq!(shown(&island, MONITOR, start + OSD), Some(battery()));
    assert!(!island.expanded(MONITOR));
    island.withdraw(battery().id(), start + OSD);
    island.post(auto("8"), start + OSD);
    assert!(island.auto());
}

#[test]
fn auto_expand_opens_its_surface_then_restores() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    island.post(auto("7"), now);

    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Notifications)
    );

    // nobody opened it, so it holds no keyboard and nothing but its own time closes it
    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);
    assert_eq!(island.deadline(), Some(now + AUTO));

    island.expire(now + AUTO - ms(1));
    assert!(island.expanded(MONITOR));

    island.expire(now + AUTO);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(island.deadline(), None);
}

// its Module is off: the Notification still shows Compact, and a pending restore stays pending
#[test]
fn a_withheld_surface_neither_auto_expands_nor_opens_on_command() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);
    island.withhold(&[Surface::Notifications, Surface::Launcher]);

    island.post(auto("7"), now);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(island.deadline(), None);

    for command in [
        Command::Open(Surface::Notifications),
        Command::Toggle(Surface::Launcher),
    ] {
        assert_eq!(run(&mut island, command, now), None);
    }
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
}

#[test]
fn auto_expand_gives_back_a_surface_the_user_had_open() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.open(MONITOR, Surface::Controls, now);
    island.post(auto("7"), now + ms(100));
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Notifications)
    );
    assert!(!island.held(MONITOR));

    let until = now + ms(100) + AUTO;
    island.expire(until);

    // as it was: held, and collapsing after a whole hold again
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Controls)
    );
    assert!(island.held(MONITOR));
    assert_eq!(island.deadline(), Some(until + HOLD));
}

#[test]
fn displacing_a_surface_closes_only_it_and_leaves_an_auto_expand_pending() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.open(MONITOR, Surface::Launcher, now);
    island.displace(Surface::Session, now);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Launcher)
    );

    island.open(MONITOR, Surface::Session, now);
    island.input(MONITOR, Input::RightClick(Segment::Primary), now);
    island.displace(Surface::Session, now);
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
    assert!(!island.pinned(MONITOR));

    // one an AutoExpand would give back stays closed
    island.open(MONITOR, Surface::Session, now);
    island.post(auto("7"), now + ms(100));
    island.displace(Surface::Session, now + ms(200));
    assert!(!island.expanded(MONITOR));
    island.expire(now + ms(100) + AUTO);
    assert!(!island.expanded(MONITOR));

    // another's AutoExpand is left pending, so still gives back what it collapsed
    let later = now + AUTO * 2;
    island.open(MONITOR, Surface::Controls, later);
    island.post(auto("8"), later);
    island.displace(Surface::Session, later + ms(100));
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Notifications)
    );
    island.expire(later + AUTO);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Controls)
    );
}

#[test]
fn auto_expand_gives_back_the_island_it_collapsed() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.hover(OTHER, true, true, now);
    island.input(OTHER, Input::Click(Segment::Primary), now);
    island.input(OTHER, Input::RightClick(Segment::Primary), now);
    island.post(auto("7"), now);

    // the Notification is Global, so the collapsed island shows it
    assert_eq!(island.presentation(OTHER), Presentation::Compact);
    assert!(island.expanded(MONITOR));

    island.expire(now + AUTO);

    assert_eq!(
        island.presentation(OTHER),
        Presentation::Expanded(Surface::Controls)
    );
    assert!(island.pinned(OTHER));
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
}

#[test]
fn auto_expand_gives_back_a_peek_only_with_its_primary() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    island.input(MONITOR, Input::RightClick(Segment::Primary), now);
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);

    island.post(auto("7"), now);
    island.expire(now + AUTO);
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);
    assert!(island.pinned(MONITOR));

    island.post(auto("8"), now + AUTO);
    island.withdraw(media().id(), now + AUTO);
    island.withdraw(auto("7").id(), now + AUTO);
    island.withdraw(auto("8").id(), now + AUTO);
    island.expire(now + AUTO * 2);
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
}

// the pointer coming and going is no choice, so the Surface still goes back
#[test]
fn hover_alone_keeps_the_restore() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    island.post(auto("7"), now);
    island.hover(MONITOR, true, true, now + ms(100));
    island.hover(MONITOR, false, true, now + ms(200));

    assert_eq!(island.deadline(), Some(now + AUTO));

    island.expire(now + AUTO);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
}

// the pointer still on it at its end keeps it open, then it waits like one the user opened
#[test]
fn the_pointer_on_it_at_the_deadline_keeps_it_open() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    island.post(auto("7"), now);
    island.hover(MONITOR, true, true, now + ms(100));

    island.expire(now + AUTO);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Notifications)
    );
    assert!(!island.auto());
    assert_eq!(island.deadline(), None);

    let out = now + AUTO + ms(500);
    island.hover(MONITOR, false, true, out);
    assert_eq!(island.deadline(), Some(out + GRACE));

    island.expire(out + GRACE);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
}

// a Preempt is policy, not choice: the islands go back, then it preempts as it would have
#[test]
fn a_preempt_meanwhile_preempts_what_was_there() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.open(MONITOR, Surface::Controls, now);
    island.post(auto("7"), now);
    island.post(battery(), now + ms(100));

    assert!(!island.auto());
    assert!(!island.expanded(MONITOR));
    assert!(!island.held(MONITOR));
    assert_eq!(shown(&island, MONITOR, now + ms(100)), Some(battery()));

    island.expire(now + AUTO);
    assert!(!island.expanded(MONITOR));
}

// one on the focused island gives back an island it does not reach, which then stays
#[test]
fn a_focused_output_preempt_meanwhile_gives_back_the_other_island() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.hover(OTHER, true, true, now);
    island.input(OTHER, Input::Click(Segment::Primary), now);
    island.input(OTHER, Input::RightClick(Segment::Primary), now);
    island.post(auto("7"), now);
    island.post(call(), now + ms(100));

    assert!(!island.auto());
    assert!(!island.expanded(MONITOR));
    assert_eq!(
        island.presentation(OTHER),
        Presentation::Expanded(Surface::Controls)
    );
    assert!(island.pinned(OTHER));

    island.expire(now + AUTO);
    assert_eq!(
        island.presentation(OTHER),
        Presentation::Expanded(Surface::Controls)
    );
}

// DND drops it, so nothing arrived and nothing is preempted
#[test]
fn a_silenced_preempt_preempts_nothing() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.set_dnd(true, now);
    island.open(MONITOR, Surface::Controls, now);
    island.post(silenced(), now + ms(100));

    assert!(!island.arbiter.contains(silenced().id()));
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Controls)
    );
    assert!(island.held(MONITOR));
    assert_eq!(island.deadline(), Some(now + HOLD));
}

// nor does it disturb a pending restore
#[test]
fn a_silenced_preempt_keeps_a_pending_restore() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.open(MONITOR, Surface::Controls, now);
    island.post(auto("7"), now);
    island.set_dnd(true, now + ms(50));
    island.post(silenced(), now + ms(100));

    assert!(island.auto());
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Notifications)
    );

    island.expire(now + AUTO);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Controls)
    );
}

type Act = fn(&mut IslandService, Instant);

// any explicit action takes the islands over: nothing is given back
#[test]
fn a_user_action_meanwhile_keeps_their_choice() {
    let now = Instant::now();
    let later = now + ms(100);
    let actions: [(&str, Act); 6] = [
        ("click", |island, now| {
            island.input(MONITOR, Input::Click(Segment::Primary), now)
        }),
        ("pin", |island, now| {
            island.input(MONITOR, Input::RightClick(Segment::Primary), now)
        }),
        ("collapse", |island, now| {
            island.input(MONITOR, Input::Collapse, now)
        }),
        ("open", |island, now| {
            island.open(MONITOR, Surface::Launcher, now)
        }),
        ("key", |island, now| island.attend(MONITOR, now)),
        ("press", |island, now| island.claim(now)),
    ];

    for (action, act) in actions {
        let mut island = focused_on(MONITOR, now);

        island.post(media(), now);
        island.post(auto("7"), now);
        island.hover(MONITOR, true, true, now);
        act(&mut island, later);

        let chosen = island.presentation(MONITOR);
        assert!(!island.auto(), "{action}");

        // under the pointer, nothing closes what the user chose
        island.expire(now + AUTO);
        assert_eq!(island.presentation(MONITOR), chosen, "{action}");
    }
}

// claimed with the pointer away, it waits like one the user opened and left
#[test]
fn a_claimed_surface_collapses_after_the_grace() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    island.post(auto("7"), now);
    island.claim(now + ms(100));

    assert_eq!(island.deadline(), Some(now + ms(100) + GRACE));

    island.expire(now + ms(100) + GRACE);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
}

// a repost is no new arrival, so a Surface the user closed stays closed
#[test]
fn a_repost_does_not_expand_again() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(auto("7"), now);
    island.input(MONITOR, Input::Collapse, now + ms(100));
    island.post(auto("7"), now + ms(200));

    assert!(!island.expanded(MONITOR));
}

// a second gives back what was there before the first, at its own end
#[test]
fn a_second_auto_expand_keeps_the_first_prior() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.open(MONITOR, Surface::Controls, now);
    island.post(auto("7"), now);

    let media = Activity::new(
        Id::new(Kind::Media, "spotify"),
        Priority::Media,
        Lifetime::Persistent,
        Scope::Global,
        Interrupt::AutoExpand(AUTO),
    )
    .unwrap();
    island.post(media, now + ms(1000));
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Media)
    );

    island.expire(now + AUTO);
    assert!(island.expanded(MONITOR));

    island.expire(now + ms(1000) + AUTO);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Controls)
    );
}

#[test]
fn no_auto_expand_under_the_overview_or_dnd() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.set_niri(Some(MONITOR.to_owned()), true, now);
    island.post(auto("7"), now);
    island.set_niri(Some(MONITOR.to_owned()), false, now);
    assert!(!island.expanded(MONITOR));
    assert_eq!(island.deadline(), None);

    // DND drops the toast, so nothing arrived to open anything
    island.set_dnd(true, now);
    island.post(
        arriving("8", Priority::Passive, Lifetime::Transient(OSD)),
        now,
    );
    assert!(!island.expanded(MONITOR));
}

// the overview opening ends the Surface for good, so nothing comes back after it
#[test]
fn the_overview_ends_a_pending_restore() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.open(MONITOR, Surface::Controls, now);
    island.post(auto("7"), now);
    island.set_niri(Some(MONITOR.to_owned()), true, now + ms(100));
    island.set_niri(Some(MONITOR.to_owned()), false, now + ms(200));
    island.expire(now + AUTO);

    assert!(!island.expanded(MONITOR));
}

#[test]
fn floats_is_true_when_raised_with_transient_feedback() {
    let now = Instant::now();
    let mut island = IslandService::new();
    let feedback = fixture::shown(
        Id::new(Kind::Volume, "default"),
        Priority::Feedback,
        Duration::from_secs(2),
    );
    let frame = Frame {
        primary: Some(feedback),
        satellites: Vec::new(),
        overflow: 0,
    };

    // At rest with no banner, floats is false
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
    assert!(!island.floats(MONITOR, &frame));

    // When expanded (e.g. Controls), floats is true so underlying content is preserved
    island.open(MONITOR, Surface::Controls, now);
    assert!(matches!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Controls)
    ));
    assert!(island.floats(MONITOR, &frame));

    // When collapsed, floats is false again
    island.input(MONITOR, Input::Collapse, now);
    assert!(!island.floats(MONITOR, &frame));
}

#[test]
fn auto_expand_restores_pinned_peek_on_other_monitor() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    island.input(OTHER, Input::RightClick(Segment::Primary), now);
    assert_eq!(island.presentation(OTHER), Presentation::Peek);
    assert!(island.pinned(OTHER));

    island.post(auto("7"), now + ms(50));
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Notifications)
    );
    assert_eq!(island.presentation(OTHER), Presentation::Compact);
    assert!(!island.pinned(OTHER));

    island.expire(now + ms(50) + AUTO);
    assert_eq!(island.presentation(OTHER), Presentation::Peek);
    assert!(island.pinned(OTHER));
}

#[test]
fn peek_up_during_auto_expand_clears_saved_hold_without_claiming() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.post(media(), now);
    let down = island.resolve(Command::PeekDown).unwrap().unwrap();
    island.apply(down, now + ms(10));
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);
    assert!(island.presentations.holding(MONITOR));

    island.post(auto("7"), now + ms(20));
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Notifications)
    );
    assert!(island.auto());

    let up = island.resolve(Command::PeekUp).unwrap().unwrap();
    island.apply(up, now + ms(30));

    // Releasing PeekUp must not prematurely claim AutoExpand, and a duplicate PeekUp is a no-op.
    assert!(island.auto());
    assert_eq!(island.resolve(Command::PeekUp), Ok(None));

    island.expire(now + ms(20) + AUTO);
    assert!(!island.auto());
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert!(!island.presentations.holding(MONITOR));
}
