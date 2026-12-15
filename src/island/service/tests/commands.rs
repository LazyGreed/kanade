use super::*;

#[test]
fn every_monitor_is_focused_until_niri_says_which() {
    let now = Instant::now();
    let mut island = IslandService::new();

    assert!(island.focused(MONITOR) && island.focused("HDMI-A-1"));

    island.set_niri(Some(String::from("HDMI-A-1")), false, now);
    assert!(!island.focused(MONITOR) && island.focused("HDMI-A-1"));

    island.set_niri(None, false, now);
    assert!(island.focused(MONITOR) && island.focused("HDMI-A-1"));
}

// an open island under the pointer, with its grace running, morphs to rest and lets go of all
#[test]
fn overview_collapses_to_rest_and_drops_the_hold_and_the_timers() {
    let now = Instant::now();
    let later = now + Duration::from_secs(1);
    let mut island = compact(now);

    island.open(MONITOR, Surface::Controls, now);
    island.hover(MONITOR, false, true, now);
    assert_eq!(island.deadline(), Some(now + GRACE));

    island.set_niri(None, true, later);

    assert!(island.overview());
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
    assert_eq!(island.deadline(), None);
    assert!(!island.settled(MONITOR, later + ms(1)));
    assert_eq!(island.shape(MONITOR, later + Duration::from_secs(1)), REST);

    // IPC cannot open it meanwhile, nor take the keyboard
    island.open(MONITOR, Surface::Controls, later);
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);

    // the primary comes back, the open Surface does not
    let closed = later + Duration::from_secs(1);
    island.set_niri(None, false, closed);

    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert!(!island.settled(MONITOR, closed + ms(1)));
    assert_eq!(
        island.shape(MONITOR, closed + Duration::from_secs(1)),
        geometry::COMPACT
    );
}

#[test]
fn opening_another_island_collapses_this_one() {
    let mut island = IslandService::new();
    let now = Instant::now();

    island.open(MONITOR, Surface::Controls, now);
    island.hover(MONITOR, true, true, now);
    island.hover(MONITOR, false, true, now);
    let later = now + ms(100);
    island.input("HDMI-A-1", Input::Click(Segment::Primary), later);

    assert!(island.expanded("HDMI-A-1"));
    assert!(!island.expanded(MONITOR));

    // its hold and its grace go with it, and it morphs back to rest
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
    assert_eq!(island.deadline(), None);
    assert!(!island.settled(MONITOR, later + ms(1)));
    assert_eq!(island.shape(MONITOR, later + Duration::from_secs(1)), REST);
}

#[test]
fn open_goes_to_the_focused_output_and_holds_the_keyboard() {
    let now = Instant::now();
    let mut island = focused_on(OTHER, now);

    assert_eq!(
        run(&mut island, Command::Open(Surface::Media), now),
        Some(Effect::Open(OTHER.to_owned(), Surface::Media))
    );
    assert_eq!(
        island.presentation(OTHER),
        Presentation::Expanded(Surface::Media)
    );
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
    assert_eq!(island.keyboard(OTHER), Keyboard::Exclusive);
}

#[test]
fn open_switches_the_surface() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    run(&mut island, Command::Open(Surface::Media), now);

    assert_eq!(
        run(&mut island, Command::Open(Surface::Launcher), now),
        Some(Effect::Open(MONITOR.to_owned(), Surface::Launcher))
    );
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Launcher)
    );
}

#[test]
fn opening_the_surface_showing_restarts_the_hold() {
    let now = Instant::now();
    let later = now + ms(4000);
    let mut island = focused_on(MONITOR, now);

    run(&mut island, Command::Open(Surface::Media), now);

    assert_eq!(
        run(&mut island, Command::Open(Surface::Media), later),
        Some(Effect::Open(MONITOR.to_owned(), Surface::Media))
    );
    assert_eq!(island.deadline(), Some(later + HOLD));

    island.expire(now + HOLD);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Media)
    );
}

// under the pointer there is no hold to restart, so a repeat changes nothing and never writes
#[test]
fn opening_the_surface_showing_under_the_pointer_is_skipped() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.hover(MONITOR, true, true, now);
    run(&mut island, Command::Open(Surface::Media), now);

    assert_eq!(island.resolve(Command::Open(Surface::Media)), Ok(None));
}

#[test]
fn open_on_the_focused_output_moves_the_open_island_there() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    run(&mut island, Command::Open(Surface::Controls), now);
    island.set_niri(Some(OTHER.to_owned()), false, now);

    // the same Surface open elsewhere is not showing on the focused output
    run(&mut island, Command::Toggle(Surface::Controls), now);

    assert_eq!(
        island.presentation(OTHER),
        Presentation::Expanded(Surface::Controls)
    );
    assert!(!island.expanded(MONITOR));
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
}

#[test]
fn toggle_opens_switches_and_closes() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    run(&mut island, Command::Toggle(Surface::Media), now);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Media)
    );

    run(&mut island, Command::Toggle(Surface::Controls), now);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Controls)
    );

    assert_eq!(
        run(&mut island, Command::Toggle(Surface::Controls), now),
        Some(Effect::Collapse(MONITOR.to_owned()))
    );
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
}

#[test]
fn close_collapses_only_the_surface_it_names() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    assert_eq!(island.resolve(Command::Close(Surface::Launcher)), Ok(None));

    run(&mut island, Command::Open(Surface::Controls), now);
    assert_eq!(island.resolve(Command::Close(Surface::Launcher)), Ok(None));

    assert_eq!(
        run(&mut island, Command::Close(Surface::Controls), now),
        Some(Effect::Collapse(MONITOR.to_owned()))
    );
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);

    // open on another output, it is not the focused island's to close
    island.input(OTHER, Input::Click(Segment::Primary), now);
    assert_eq!(island.resolve(Command::Close(Surface::Controls)), Ok(None));
}

#[test]
fn toggle_closes_a_pointer_opened_surface() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    island.input(MONITOR, Input::Click(Segment::Primary), now);
    run(&mut island, Command::Toggle(Surface::Controls), now);

    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
}

#[test]
fn collapse_closes_only_the_focused_island() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    assert_eq!(run(&mut island, Command::Collapse, now), None);

    island.input(OTHER, Input::Click(Segment::Primary), now);
    assert_eq!(run(&mut island, Command::Collapse, now), None);
    assert!(island.expanded(OTHER));

    island.set_niri(Some(OTHER.to_owned()), false, now);
    assert_eq!(
        run(&mut island, Command::Collapse, now),
        Some(Effect::Collapse(OTHER.to_owned()))
    );
    assert!(!island.expanded(OTHER));
}

#[test]
fn without_niri_commands_go_to_the_open_island() {
    let now = Instant::now();
    let mut island = IslandService::new();

    assert_eq!(island.resolve(Command::Open(Surface::Media)), Err(NoFocus));
    assert_eq!(
        island.resolve(Command::Toggle(Surface::Media)),
        Err(NoFocus)
    );
    assert_eq!(island.resolve(Command::Collapse), Ok(None));

    island.input(OTHER, Input::Click(Segment::Primary), now);

    assert_eq!(
        run(&mut island, Command::Open(Surface::Media), now),
        Some(Effect::Open(OTHER.to_owned(), Surface::Media))
    );
    assert_eq!(
        run(&mut island, Command::Toggle(Surface::Media), now),
        Some(Effect::Collapse(OTHER.to_owned()))
    );
    assert_eq!(island.resolve(Command::Open(Surface::Media)), Err(NoFocus));

    island.input(OTHER, Input::Click(Segment::Primary), now);
    assert_eq!(
        run(&mut island, Command::Collapse, now),
        Some(Effect::Collapse(OTHER.to_owned()))
    );
}

#[test]
fn overview_takes_no_command() {
    let now = Instant::now();
    let mut island = focused_on(MONITOR, now);

    run(&mut island, Command::Open(Surface::Media), now);
    island.set_niri(Some(MONITOR.to_owned()), true, now);

    for command in [
        Command::Open(Surface::Launcher),
        Command::Toggle(Surface::Media),
        Command::Close(Surface::Media),
        Command::Collapse,
    ] {
        assert_eq!(island.resolve(command.clone()), Ok(None), "{command:?}");
    }

    // the overview collapsed the island for good, so without niri nothing stands in for focus
    island.set_niri(None, false, now);
    assert_eq!(island.resolve(Command::Open(Surface::Media)), Err(NoFocus));
}
