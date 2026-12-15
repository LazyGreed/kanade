use super::*;

#[test]
fn collapse_restores_the_toplevel_the_surface_took_unless_the_user_moved_on() {
    assert_eq!(focus_to_restore(true, false, Some(5), None), Some(5));
    assert_eq!(focus_to_restore(true, false, Some(5), Some(5)), Some(5));
    assert_eq!(focus_to_restore(true, false, Some(5), Some(9)), None);
    assert_eq!(focus_to_restore(true, false, None, None), None);
    assert_eq!(focus_to_restore(true, false, None, Some(9)), None);
    assert_eq!(focus_to_restore(false, false, Some(5), None), None);
    assert_eq!(focus_to_restore(true, true, Some(5), None), None);
    assert_eq!(focus_to_restore(true, true, Some(5), Some(5)), None);
}

#[test]
fn untouched_island_takes_no_keyboard() {
    assert_eq!(IslandService::new().keyboard(MONITOR), Keyboard::None);
}

#[test]
fn pointer_expanded_island_waits_for_the_press() {
    let mut island = IslandService::new();

    island.set_armed(MONITOR, true);
    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);

    island.input(MONITOR, Input::Click(Segment::Primary), Instant::now());
    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);
}

#[test]
fn files_waits_for_normal_input_before_taking_the_keyboard() {
    let mut island = IslandService::new();
    let now = Instant::now();
    island.open(MONITOR, Surface::Files, now);
    let visit = island.visit();
    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);
    island.focus_files(MONITOR, visit);
    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);

    island.input(MONITOR, Input::Collapse, now);
    island.open(MONITOR, Surface::Files, now);
    island.focus_files(MONITOR, visit);
    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);
    island.hover(MONITOR, true, true, now);
    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);
}

#[test]
fn opened_island_holds_the_keyboard_through_pointer_input() {
    let mut island = IslandService::new();

    island.open(MONITOR, Surface::Controls, Instant::now());
    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);

    island.set_armed(MONITOR, true);
    island.input(MONITOR, Input::Click(Segment::Primary), Instant::now());
    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);
}

/*
 * the first-start tour: a start has a window focused, so it takes no keyboard and
 * typing still reaches that window, and it stays until the user closes it rather than for the
 * hold an island opened without a press would get
 */
#[test]
fn the_welcome_tour_takes_no_keyboard_and_waits_for_the_user() {
    let now = Instant::now();
    let mut island = IslandService::new();

    island.open(MONITOR, Surface::Welcome, now);

    // OnDemand focuses only on a press, so typing still reaches the focused window
    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);
    assert_eq!(island.deadline(), None);

    // it waits on this visit, so neither the hold nor the grace ends it
    assert!(island.waits(MONITOR));
    island.expire(now + HOLD + GRACE);
    assert!(island.expanded(MONITOR));

    island.hover(MONITOR, true, true, now + HOLD);
    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);
    island.hover(MONITOR, false, true, now + HOLD + ms(100));
    island.expire(now + HOLD + GRACE + HOLD);
    assert!(island.expanded(MONITOR));
    assert_eq!(island.deadline(), None);

    // the press it waits for dismisses it (`welcome::surface` collapses it, since `expand`
    // would only claim the island it already shows), and it leaves no keyboard behind
    island.input(MONITOR, Input::Collapse, now + HOLD + GRACE + HOLD);
    assert!(!island.expanded(MONITOR));
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
    assert_eq!(island.deadline(), None);
}

/*
 * the detached Launcher is its own window, so opening it over an island Surface
 * leaves no Raised::Expanded and no held keyboard behind. Otherwise the island keeps the
 * Exclusive keyboard the detached window needs to confirm focus, and its HOLD expiry
 * collapses the Launcher instead of itself.
 */
#[test]
fn a_detached_launcher_opening_gives_up_the_islands_surface_and_keyboard() {
    let now = Instant::now();
    let mut island = IslandService::new();
    island.set_launcher_style(LauncherStyle::Detached);

    island.open(MONITOR, Surface::Notifications, now);
    assert!(island.expanded(MONITOR));
    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);

    island.open(MONITOR, Surface::Launcher, now);
    assert!(island.detached_on().is_some());
    assert!(!island.expanded(MONITOR));
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);

    // the island's hold expiry ends nothing: the Launcher stays open
    island.expire(now + HOLD + GRACE);
    assert!(island.detached_on().is_some());
}

/*
 * closing the island's Surface to open the detached Launcher schedules a toplevel focus
 * restore; it must not fire under the Launcher and take the keyboard it just confirmed
 */
#[test]
fn a_detached_launcher_opening_drops_a_pending_focus_restore() {
    let now = Instant::now();
    let mut island = IslandService::new();
    island.set_launcher_style(LauncherStyle::Detached);
    island.island(MONITOR).hover_focus = Some(Some(42));

    island.open(MONITOR, Surface::Notifications, now);
    island.open(MONITOR, Surface::Launcher, now);

    assert!(island.island(MONITOR).restore.is_none());
}

#[test]
fn collapse_releases_a_held_keyboard() {
    let mut island = IslandService::new();

    island.open(MONITOR, Surface::Controls, Instant::now());
    island.input(MONITOR, Input::Collapse, Instant::now());
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);

    // a later pointer expand does not bring the hold back
    island.input(MONITOR, Input::Click(Segment::Primary), Instant::now());
    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);
}

// a list Surface's new ask moves its body, never fading what it shows out and back in
#[test]
fn a_surface_keeps_showing_whole_as_its_body_follows_a_new_ask() {
    let now = Instant::now();
    let mut island = IslandService::new();
    island.open(MONITOR, Surface::Launcher, now);

    let settled = now + Duration::from_secs(2);
    island.fit(
        Surface::Launcher,
        600.0,
        Some((island.visit(), 150.0)),
        settled,
    );

    for after in [1, 50, 100, 200] {
        let shown: Vec<_> = island
            .content(MONITOR, settled + Duration::from_millis(after))
            .into_iter()
            .flatten()
            .collect();

        assert_eq!(shown.len(), 1, "{after} ms: {shown:?}");
        assert_eq!(
            shown[0].0.presentation,
            Presentation::Expanded(Surface::Launcher)
        );
        assert_eq!(shown[0].1, 1.0, "{after} ms");
    }
}

// a body shrinks under the pointer, holding the previous bounds in under until the pointer moves inside
#[test]
fn a_body_shrinks_under_the_pointer_and_holds_the_input_region() {
    let now = Instant::now();
    let second = Duration::from_secs(2);
    let mut island = IslandService::new();
    let largest = geometry::largest(520.0, 600.0);
    island.resize(
        (largest, TimePeek::ALL),
        HashMap::new(),
        Hang::default(),
        now,
    );
    island.open(MONITOR, Surface::Launcher, now);
    island.fit(Surface::Launcher, 600.0, None, now);
    let fresh = island.shape(MONITOR, now + second);
    assert_eq!(fresh.height, 600.0);

    island.hover(MONITOR, true, true, now + second);
    island.fit(
        Surface::Launcher,
        600.0,
        Some((island.visit(), 150.0)),
        now + second,
    );
    assert_eq!(island.shape(MONITOR, now + 2 * second).height, 150.0);
    assert_eq!(island.under(MONITOR), Some(fresh));

    let canvas = Canvas::around(largest, Hang::default());
    let body = geometry::input_area(
        geometry::body(
            island.shape(MONITOR, now + 2 * second),
            Hang::default(),
            canvas,
        ),
        canvas,
    );
    island.moved(
        MONITOR,
        body.x + body.width / 2.0,
        body.y + body.height / 2.0,
        canvas,
    );
    assert_eq!(island.under(MONITOR), None);
}

// a small output shrinks only its own body
#[test]
fn a_small_output_shrinks_only_its_own_body() {
    let now = Instant::now();
    let second = Duration::from_secs(2);
    let mut island = IslandService::new();
    let small = Shape {
        height: DEFAULT_LARGEST.height - 100.0,
        ..DEFAULT_LARGEST
    };

    let holds = |largest| Holds {
        largest,
        peek: TimePeek::ALL,
    };

    island.resize(
        (DEFAULT_LARGEST, TimePeek::ALL),
        HashMap::from([
            (OTHER.to_owned(), holds(small)),
            (MONITOR.to_owned(), holds(DEFAULT_LARGEST)),
        ]),
        Hang::default(),
        now,
    );
    island.fit(Surface::Launcher, 5000.0, None, now);

    island.open(MONITOR, Surface::Launcher, now);
    assert_eq!(
        island.shape(MONITOR, now + second).height,
        DEFAULT_LARGEST.height
    );

    let later = now + 2 * second;
    island.open(OTHER, Surface::Launcher, later);
    assert_eq!(island.shape(OTHER, later + second).height, small.height);
}

// opening a Surface again starts a visit, which takes the fresh ask, not the last visit's
#[test]
fn opening_a_surface_again_takes_its_fresh_size() {
    let now = Instant::now();
    let second = Duration::from_secs(2);
    let mut island = IslandService::new();
    island.open(MONITOR, Surface::Launcher, now);
    island.fit(Surface::Launcher, 600.0, None, now);
    let fresh = island.shape(MONITOR, now + second).height;

    let first = island.visit();
    island.fit(Surface::Launcher, 600.0, Some((first, 150.0)), now + second);
    assert!(island.shape(MONITOR, now + 2 * second).height < fresh);

    island.open(MONITOR, Surface::Launcher, now + 2 * second);
    assert_ne!(island.visit(), first);
    assert_eq!(island.shape(MONITOR, now + 3 * second).height, fresh);
}

#[test]
fn finishing_a_visit_collapses_only_that_visit() {
    let now = Instant::now();
    let mut island = IslandService::new();

    island.open(MONITOR, Surface::Launcher, now);
    let first = island.visit();
    island.input(MONITOR, Input::Collapse, now);

    island.open(MONITOR, Surface::Controls, now);
    island.finish(MONITOR, first, Surface::Launcher, now);
    assert!(island.expanded(MONITOR), "another Surface");

    island.input(MONITOR, Input::Collapse, now);
    island.open(MONITOR, Surface::Launcher, now);
    island.finish(MONITOR, first, Surface::Launcher, now);
    assert!(island.expanded(MONITOR), "a later visit");

    island.finish(MONITOR, island.visit(), Surface::Launcher, now);
    assert!(!island.expanded(MONITOR));
}

#[test]
fn ignored_held_island_collapses_after_the_hold() {
    let mut island = IslandService::new();
    let now = Instant::now();

    island.open(MONITOR, Surface::Controls, now);
    assert_eq!(island.deadline(), Some(now + HOLD));

    island.expire(now + HOLD - ms(1));
    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);

    island.expire(now + HOLD);
    assert!(!island.expanded(MONITOR));
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
    assert_eq!(island.deadline(), None);
}

// a dmenu waits for its user: no hold or grace dismisses it, Escape does, and the next
// opening holds again
#[test]
fn a_waiting_island_outlasts_the_hold_and_the_grace() {
    let mut island = IslandService::new();
    let now = Instant::now();

    island.open(MONITOR, Surface::Launcher, now);
    island.wait(MONITOR);
    assert_eq!(island.deadline(), None);

    island.hover(MONITOR, true, true, now + ms(10));
    island.hover(MONITOR, false, true, now + ms(20));
    island.expire(now + HOLD + GRACE);
    assert!(island.expanded(MONITOR));
    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);

    island.input(MONITOR, Input::Collapse, now + HOLD + GRACE);
    assert!(!island.expanded(MONITOR));

    island.open(MONITOR, Surface::Launcher, now + HOLD + GRACE);
    assert_eq!(island.deadline(), Some(now + HOLD + GRACE + HOLD));
}

#[test]
fn escape_within_the_hold_ends_it() {
    let mut island = IslandService::new();
    let now = Instant::now();

    island.open(MONITOR, Surface::Controls, now);
    island.input(MONITOR, Input::Collapse, now + ms(100));

    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
    assert_eq!(island.deadline(), None);
}

#[test]
fn pointer_on_a_held_island_trades_the_hold_for_the_grace() {
    let mut island = IslandService::new();
    let now = Instant::now();

    island.open(MONITOR, Surface::Controls, now);
    island.hover(MONITOR, true, true, now + ms(100));
    assert_eq!(island.deadline(), None);

    // resting on it past the hold keeps it open
    island.expire(now + HOLD);
    assert!(island.expanded(MONITOR));

    let out = now + HOLD + ms(100);
    island.hover(MONITOR, false, true, out);
    assert_eq!(island.deadline(), Some(out + GRACE));
}

#[test]
fn opening_under_the_pointer_sets_no_hold() {
    let mut island = IslandService::new();
    let now = Instant::now();

    island.hover(MONITOR, true, true, now);
    island.open(MONITOR, Surface::Controls, now);

    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);
    assert_eq!(island.deadline(), None);
}

#[test]
fn switching_the_surface_restarts_the_hold() {
    let mut island = IslandService::new();
    let now = Instant::now();
    let later = now + ms(2000);

    island.open(MONITOR, Surface::Media, now);
    island.open(MONITOR, Surface::Controls, later);

    assert_eq!(island.deadline(), Some(later + HOLD));
}

#[test]
fn a_consumed_key_restarts_the_hold() {
    let mut island = IslandService::new();
    let now = Instant::now();
    let later = now + ms(4000);

    island.open(MONITOR, Surface::Notifications, now);
    island.attend(MONITOR, later);
    assert_eq!(island.deadline(), Some(later + HOLD));

    island.expire(now + HOLD);
    assert!(island.expanded(MONITOR));
}

#[test]
fn a_key_holds_nothing_the_pointer_opened_or_rests_on() {
    let mut island = IslandService::new();
    let now = Instant::now();

    island.input(MONITOR, Input::Open(Surface::Notifications), now);
    island.attend(MONITOR, now + ms(100));
    assert_eq!(island.deadline(), None);

    island.open(MONITOR, Surface::Notifications, now);
    island.hover(MONITOR, true, true, now + ms(100));
    island.attend(MONITOR, now + ms(200));
    assert_eq!(island.deadline(), None);

    // and nothing once it collapsed
    island.input(MONITOR, Input::Collapse, now + ms(300));
    island.attend(MONITOR, now + ms(400));
    assert_eq!(island.deadline(), None);
}

#[test]
fn auth_keeps_keyboard_and_blocks_pin_commands_and_preemption_until_displaced() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.open(MONITOR, Surface::Auth, now);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Auth)
    );
    assert!(island.held(MONITOR));
    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);

    // Right-click cannot pin Auth or release the held keyboard.
    island.input(MONITOR, Input::RightClick(Segment::Primary), now);
    assert!(!island.pinned(MONITOR));
    assert!(island.held(MONITOR));
    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);

    // Collapse, Preempt, AutoExpand, and other-monitor expand all leave Auth intact.
    island.input(MONITOR, Input::Collapse, now);
    island.post(battery(), now);
    island.post(auto("auth-blocked"), now);
    island.open(OTHER, Surface::Controls, now);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Auth)
    );
    assert!(!island.expanded(OTHER));
    assert!(island.held(MONITOR));

    // Surface/peek IPC commands are no-ops, while Activity/DND commands still resolve.
    for command in [
        Command::Collapse,
        Command::PeekDown,
        Command::PeekUp,
        Command::Open(Surface::Controls),
        Command::Toggle(Surface::Launcher),
        Command::Close(Surface::Auth),
    ] {
        assert_eq!(island.resolve(command.clone()), Ok(None), "{command:?}");
    }
    assert_eq!(
        island.resolve(Command::ToggleDnd),
        Ok(Some(Effect::Dnd(true)))
    );

    // Overview opening after Auth is visible keeps Auth open; displace closes it.
    island.set_niri(Some(MONITOR.to_owned()), true, now);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Auth)
    );
    assert_eq!(island.keyboard(MONITOR), Keyboard::Exclusive);

    island.displace(Surface::Auth, now);
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
    assert!(!island.held(MONITOR));
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
}
