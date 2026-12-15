use super::*;

#[test]
fn hover_peeks_after_the_delay() {
    let now = Instant::now();
    let mut island = compact(now);

    assert_eq!(island.deadline(), Some(now + HOVER_DELAY));

    island.expire(now + HOVER_DELAY - ms(1));
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);

    island.expire(now + HOVER_DELAY);
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);
    assert_eq!(island.deadline(), None);
}

// a Peek grows under a still pointer, which must already have the keyboard for the press
#[test]
fn pointer_in_arms_the_keyboard_through_the_peek() {
    let now = Instant::now();
    let mut island = compact(now);

    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);

    island.expire(now + HOVER_DELAY);
    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);

    island.hover(MONITOR, false, true, now + ms(500));
    assert_eq!(island.keyboard(MONITOR), Keyboard::None);
}

#[test]
fn pointer_out_before_the_delay_never_peeks() {
    let now = Instant::now();
    let mut island = compact(now);

    island.hover(MONITOR, false, true, now + ms(60));
    assert_eq!(island.deadline(), None);

    island.expire(now + HOVER_DELAY);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
}

#[test]
fn pointer_out_ends_a_peek_after_the_grace() {
    let now = Instant::now();
    let mut island = compact(now);

    island.expire(now + HOVER_DELAY);

    let out = now + ms(500);
    island.hover(MONITOR, false, true, out);
    assert_eq!(island.deadline(), Some(out + GRACE));

    island.expire(out + GRACE - ms(1));
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);

    island.expire(out + GRACE);
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
}

#[test]
fn pointer_back_in_keeps_the_peek() {
    let now = Instant::now();
    let mut island = compact(now);

    island.expire(now + HOVER_DELAY);
    island.hover(MONITOR, false, true, now + ms(500));
    island.hover(MONITOR, true, true, now + ms(600));

    // back on a Peek, there is nothing left to wait for
    assert_eq!(island.deadline(), None);

    island.expire(now + ms(2_000));
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);
}

// at Rest the hover delay shows the time's form with the tray items, and leaving it waits out the grace
#[test]
fn hover_at_rest_shows_the_tray_after_the_delay() {
    let now = Instant::now();
    let mut island = IslandService::new();

    island.hover(MONITOR, true, true, now);
    island.expire(now + HOVER_DELAY);
    assert_eq!(island.presentation(MONITOR), Presentation::Tray(0));
    island.hover(MONITOR, false, true, now + HOVER_DELAY);
    island.expire(now + HOVER_DELAY + GRACE);

    let now = now + ms(5_000);
    island.set_tray(2, now);

    island.hover(MONITOR, true, true, now);
    assert_eq!(island.deadline(), Some(now + HOVER_DELAY));

    island.expire(now + HOVER_DELAY);
    assert_eq!(island.presentation(MONITOR), Presentation::Tray(2));

    let out = now + ms(1_000);
    island.hover(MONITOR, false, true, out);
    assert_eq!(island.deadline(), Some(out + GRACE));

    island.expire(out + GRACE);
    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
}

#[test]
fn click_during_the_delay_expands_and_cancels_it() {
    let now = Instant::now();
    let mut island = compact(now);

    island.input(MONITOR, Input::Click(Segment::Primary), now + ms(60));
    assert_eq!(island.deadline(), None);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Media)
    );
}

#[test]
fn withdrawal_hands_the_delay_to_rest_and_cancels_the_grace() {
    let now = Instant::now();
    let mut island = compact(now);

    // the pointer still on it, the delay goes on to Rest's own form
    island.withdraw(media().id(), now + ms(60));
    island.expire(now + HOVER_DELAY);
    assert_eq!(island.presentation(MONITOR), Presentation::Tray(0));

    // a Peek the pointer left rests at once, its grace has nothing to return to
    let mut island = compact(now);

    island.expire(now + HOVER_DELAY);
    island.hover(MONITOR, false, true, now + ms(500));
    island.withdraw(media().id(), now + ms(600));

    assert_eq!(island.presentation(MONITOR), Presentation::Rest);
    assert_eq!(island.deadline(), None);
}

#[test]
fn pointer_out_collapses_when_the_grace_runs_out() {
    let now = Instant::now();
    let mut island = expanded(now);

    island.hover(MONITOR, false, true, now);

    assert!(!island.armed(MONITOR));
    assert_eq!(island.deadline(), Some(now + GRACE));

    island.expire(now + GRACE - ms(1));
    assert!(island.expanded(MONITOR));

    island.expire(now + GRACE);
    assert!(!island.expanded(MONITOR));
    assert_eq!(island.deadline(), None);
}

#[test]
fn pointer_back_in_keeps_the_island_open() {
    let now = Instant::now();
    let mut island = expanded(now);

    island.hover(MONITOR, false, true, now);
    island.hover(MONITOR, true, true, now + ms(100));

    assert_eq!(island.deadline(), None);

    island.expire(now + GRACE);
    assert!(island.expanded(MONITOR));
}

#[test]
fn repeated_leave_keeps_the_first_deadline() {
    let now = Instant::now();
    let mut island = expanded(now);

    island.hover(MONITOR, false, true, now);
    island.hover(MONITOR, false, true, now + ms(100));

    assert_eq!(island.deadline(), Some(now + GRACE));
}

#[test]
fn leaving_a_resting_island_sets_no_deadline() {
    let mut island = IslandService::new();

    island.hover(MONITOR, true, true, Instant::now());
    island.hover(MONITOR, false, true, Instant::now());
    assert_eq!(island.deadline(), None);
}

#[test]
fn explicit_collapse_cancels_the_grace() {
    let now = Instant::now();
    let mut island = expanded(now);

    island.hover(MONITOR, false, true, now);
    island.input(MONITOR, Input::Collapse, now);

    assert_eq!(island.deadline(), None);
}

#[test]
fn collapsing_under_the_pointer_does_not_peek() {
    let now = Instant::now();
    let mut island = compact(now);

    island.input(MONITOR, Input::Click(Segment::Primary), now);
    island.input(MONITOR, Input::Collapse, now + ms(500));

    // Escape with the pointer still on the body; it has to leave and come back to peek
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert_eq!(island.deadline(), None);
}

#[test]
fn wheel_leaves_the_timers_and_the_motion_alone() {
    let now = Instant::now();
    let later = now + Duration::from_secs(1);

    let mut island = compact(now);

    island.input(MONITOR, Input::Wheel(3.0), now + ms(60));
    assert_eq!(island.deadline(), Some(now + HOVER_DELAY));

    let mut island = expanded(now);

    island.hover(MONITOR, false, true, later);
    island.input(MONITOR, Input::Wheel(3.0), later);

    assert_eq!(island.deadline(), Some(later + GRACE));
    assert!(island.settled(MONITOR, later));
}

#[test]
fn a_pinned_surface_outlasts_the_pointer() {
    let now = Instant::now();
    let mut island = expanded(now);

    island.input(MONITOR, Input::RightClick(Segment::Primary), now);
    island.hover(MONITOR, false, true, now + ms(10));

    assert_eq!(island.deadline(), None);
    assert!(island.pinned(MONITOR));
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Controls)
    );

    // unpinned, leaving collapses after the grace again
    let back = now + ms(20);
    island.hover(MONITOR, true, true, back);
    island.input(MONITOR, Input::RightClick(Segment::Primary), back);
    island.hover(MONITOR, false, true, back);

    assert_eq!(island.deadline(), Some(back + GRACE));
}

#[test]
fn right_click_during_the_hover_delay_peeks_pinned_at_once() {
    let now = Instant::now();
    let mut island = compact(now);

    island.input(MONITOR, Input::RightClick(Segment::Primary), now + ms(60));
    assert_eq!(island.deadline(), None);
    assert_eq!(island.presentation(MONITOR), Presentation::Peek);

    island.hover(MONITOR, false, true, now + ms(80));
    island.expire(now + Duration::from_secs(10));

    assert_eq!(island.presentation(MONITOR), Presentation::Peek);

    // Escape ends it
    island.input(MONITOR, Input::Collapse, now + Duration::from_secs(10));
    assert_eq!(island.presentation(MONITOR), Presentation::Compact);
    assert!(!island.pinned(MONITOR));
}

// a pinned island stays open by itself, so a held keyboard would never come back to anyone
#[test]
fn pinning_a_held_island_gives_the_keyboard_back() {
    let now = Instant::now();
    let mut island = IslandService::new();

    island.open(MONITOR, Surface::Launcher, now);
    island.hover(MONITOR, true, true, now + ms(10));
    island.input(MONITOR, Input::RightClick(Segment::Primary), now + ms(20));

    assert!(!island.held(MONITOR));
    assert_eq!(island.keyboard(MONITOR), Keyboard::OnDemand);

    island.hover(MONITOR, false, true, now + ms(30));
    island.expire(now + HOLD + GRACE);

    assert_eq!(island.deadline(), None);
    assert_eq!(
        island.presentation(MONITOR),
        Presentation::Expanded(Surface::Launcher)
    );

    // unpinning does not bring the hold back
    island.input(
        MONITOR,
        Input::RightClick(Segment::Primary),
        now + HOLD + GRACE,
    );
    assert!(!island.held(MONITOR));
}
