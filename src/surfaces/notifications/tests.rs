use std::time::{Duration, SystemTime};

use kanade_runtime::{Key, Point, Size, TextInput, Widget};

use crate::island::activity::Toast;
use crate::island::motion::Mode;
use crate::island::presentation::Surface;
use crate::island::service::IslandService;
use crate::sources::notifications::Daemon;
use crate::theme;
use crate::theme::space::INSET;
use crate::view;

use super::super::ring::Ring;
use super::card::relative_timestamp;
use super::chrome::{CLEAR, CRITICAL, Controls, DND, PRIORITIES, RESET, centered_in, pill_label};
use super::focus::{
    At, Focus, Item, Look, Part, Place, Shape, asks, footer_columns, key, listed, most, top, wheel,
};
use super::model::{Card, CardKey, Entry, Filter, Press, cards, count, group, rows_of, shapes};
use super::reply::{Field, Fields, SLOTS};
use super::swipe::{SWIPE_DISTANCE, Source, Swipe};
use super::{CONTROL_GAP, DND_EXTRA, FOOTER, HEADER, PILL_PADDING, STATE, room, start};

#[test]
fn controls_reserve_padding_and_switch_space_for_wide_fonts() {
    for width in [520.0, 800.0].map(|body| body - 2.0 * INSET) {
        for advance in [7.25, 10.0, 12.0] {
            let measure = |label: &str| label.chars().count() as f32 * advance;
            let controls = Controls::measured(width, measure);
            for label in [PRIORITIES, CRITICAL, RESET, CLEAR] {
                assert!(controls.action >= measure(label) + 2.0 * PILL_PADDING);
            }
            assert!(controls.dnd >= measure(DND) + DND_EXTRA + 2.0 * PILL_PADDING);
            assert!(controls.dnd <= controls.search);
            assert_eq!(controls.search + CONTROL_GAP + controls.action, width);
        }
    }
}

#[test]
fn oversized_labels_elide_without_displacing_the_switch_or_search() {
    let controls = Controls::measured(280.0, |_| 600.0);
    let room = controls.dnd - DND_EXTRA - 2.0 * PILL_PADDING;
    assert!(room > 0.0 && controls.dnd <= controls.search);
    let long = pill_label(&"W".repeat(100));
    assert_eq!(centered_in(long, room).width(), Size::Parent);
    let short = pill_label("OK");
    let natural = short.width();
    assert_eq!(centered_in(short, room).width(), natural);
}

fn message(id: u32, critical: bool) -> Card {
    Card {
        id,
        version: 1,
        app: "Mail".into(),
        critical,
        default: false,
        desktop: String::new(),
        toast: Toast {
            app: "Mail".into(),
            summary: "Résumé".into(),
            body: "Invoice due".into(),
            image: None,
        },
        progress: None,
        actions: vec![("pay".into(), "Pay".into())],
        reply: None,
        received: SystemTime::UNIX_EPOCH,
        heading: None,
    }
}

pub(super) static HISTORY: std::sync::OnceLock<Vec<Card>> = std::sync::OnceLock::new();

#[test]
fn output_spacing_follows_open_reload_and_input() {
    use crate::config;
    use kanade_runtime::service::{self, Service};
    use std::time::Instant;

    // Isolate the installed config and notification history from other tests.
    const CHILD: &str = "KANADE_TEST_NOTIFICATION_SPACING";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "surfaces::notifications::tests::output_spacing_follows_open_reload_and_input",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }

    let configure = |spacing| {
        let mut cfg = config::Config::default();
        let table = format!("[output.panel.appearance]\nspacing={spacing}")
            .parse()
            .unwrap();
        assert!(config::apply_table(&mut cfg, &table).is_empty());
        config::install(cfg);
        config::announce();
        service::derive();
    };
    configure(80);
    crate::modules::resolve_fixture(&config::get());
    HISTORY.get_or_init(|| {
        (1..=16)
            .map(|id| {
                let mut card = message(id, id <= 2);
                card.app = format!("Mail {id}");
                card
            })
            .collect()
    });
    start();
    service::derive();
    IslandService::write().open("panel", Surface::Notifications, Instant::now());
    service::derive();
    let height = || {
        IslandService::read()
            .shape("panel", Instant::now() + Duration::from_secs(5))
            .height
    };
    assert_eq!(height(), asks(&[]) - 4.0);

    *Daemon::write() = Daemon::Running;
    assert!(key("panel", Key::Shortcut('k')));
    service::derive();
    let shapes = shapes(&cards(), &[], false);
    let short = asks(&shapes[..2]);
    assert_eq!(height(), short - 6.0);
    configure(120);
    assert_eq!(height(), short + 6.0);
    assert!(key("panel", Key::Shortcut('t')));
    service::derive();
    assert!(Focus::read().timeline);
    assert!(Focus::read().filter.critical);
    assert_eq!(height(), short + 6.0 + super::DATE_HEIGHT);
    assert!(key("panel", Key::Shortcut('t')));

    assert!(key("panel", Key::Shortcut('k')));
    service::derive();
    let global = most(&shapes);
    wheel("panel", 1000.0);
    assert_eq!(Focus::read().offset, global + 28.0);
    wheel("panel", -1000.0);
    for _ in 0..16 {
        assert!(key("panel", Key::Down));
    }
    assert_eq!(Focus::read().offset, global + 28.0);
}

#[test]
fn spacing_keeps_keyboard_reveal_aligned_with_the_scroll_limits() {
    let rows: Vec<_> = (1..=16).map(|id| Entry::Card(message(id, false))).collect();
    let cards: Vec<_> = rows.iter().map(Entry::shape).collect();
    for (spacing, section, gap) in [(80, 8.0, 6.4), (100, 10.0, 8.0), (120, 12.0, 9.6)] {
        let mut config = crate::config::Config::default();
        config.appearance.spacing = spacing;
        let _output = theme::Output::for_test(config);
        let height = cards[0].height();
        let fixed = 2.0 * INSET + HEADER + FOOTER + 2.0 * section;
        assert_eq!(asks(&[]), fixed + STATE);
        assert_eq!(listed(&cards[..2]), 2.0 * height + gap);
        assert_eq!(listed(&cards), view::largest().height - fixed);
        assert_eq!(top(&cards, 15), 15.0 * height + 15.0 * gap);
        assert_eq!(most(&cards), asks(&cards) - view::largest().height);

        let mut focus = Focus {
            ring: Ring::start(1, true).onto(At::on(Place { row: 0, column: 0 }, &cards)),
            ..Focus::default()
        };
        for _ in 1..cards.len() {
            focus = focus.step(Key::Down, &rows, &cards).unwrap().0;
        }
        assert_eq!(focus.offset, most(&cards));
        assert_eq!(focus.offset + room(), top(&cards, 15) + height);
        for _ in 1..cards.len() {
            focus = focus.step(Key::Up, &rows, &cards).unwrap().0;
        }
        assert_eq!(focus.offset, 0.0);
    }
}

#[test]
fn swipe_dismisses_only_on_horizontal_release_and_never_opens_after_a_drag() {
    let source = Source {
        visit: 2,
        id: 3,
        version: 4,
    };
    let mut swipe = Swipe::default();
    let config = crate::config::Config::default();
    let now = std::time::Instant::now();
    for (x, y, released, ready, suppress) in [
        (70.0, 4.0, true, true, true),
        (-64.0, 0.0, true, true, true),
        (90.0, 0.0, false, true, true),
        (90.0, 80.0, true, false, true),
        (40.0, 0.0, true, false, true),
        (2.0, 1.0, true, false, false),
    ] {
        swipe.motion(
            source,
            Point::default(),
            now - std::time::Duration::from_millis(200),
        );
        swipe.motion(source, Point { x, y }, now);
        assert_eq!(swipe.ready(now), ready);
        let shift = swipe.shift(source);
        assert_eq!(shift.abs() >= SWIPE_DISTANCE, ready);
        if y == 80.0 || !suppress {
            assert_eq!(shift, 0.0);
        }
        assert_eq!(
            swipe.shift(Source {
                version: 5,
                ..source
            }),
            0.0
        );
        assert_eq!(
            swipe.finish(source, released, &config, now),
            released && ready
        );
        assert_eq!(swipe.suppress == Some(source), suppress);
        assert_eq!(swipe.shift(source), 0.0);
        let returning = !(released && ready) && shift != 0.0;
        assert_eq!(
            swipe.returning(source, now, Mode::Spring),
            returning.then_some(shift)
        );
        assert_eq!(swipe.returning(source, now, Mode::Reduced), None);
        assert_eq!(
            swipe.returning(
                source,
                now + std::time::Duration::from_secs(2),
                Mode::Spring
            ),
            None
        );
    }
    swipe.motion(source, Point::default(), now);
    swipe.motion(source, Point { x: 100.0, y: 0.0 }, now);
    assert!(!swipe.finish(
        Source {
            version: 5,
            ..source
        },
        true,
        &config,
        now
    ));
    swipe.motion(source, Point::default(), now);
    assert!(!swipe.finish(source, true, &config, now));
    assert!(swipe.suppress.is_some());
}

#[test]
fn pointer_and_keyboard_dismiss_only_the_version_they_showed() {
    let mut card = message(7, false);
    let pointer = card.press(Part::Dismiss);
    assert_eq!(pointer, Press::Dismiss(card.key()));
    assert_eq!(card.press(Part::Body), pointer);
    let shapes = [card.shape()];
    let place = Place {
        row: 0,
        column: shapes[0].columns() - 1,
    };
    let focus = Focus {
        ring: Ring::start(1, true).onto(At::on(place, &shapes)),
        ..Focus::default()
    };
    let rows = [Entry::Card(card.clone())];
    for key in [Key::Enter, Key::Space, Key::Backspace] {
        assert_eq!(
            focus.clone().step(key, &rows, &shapes).unwrap().1,
            Some(pointer.clone())
        );
    }

    card.version += 1;
    let replacement = card.press(Part::Dismiss);
    assert_ne!(pointer, replacement);
    let shapes = [card.shape()];
    let rows = [Entry::Card(card)];
    let (focus, stale) = focus.step(Key::Backspace, &rows, &shapes).unwrap();
    assert_eq!(stale, None);
    assert_eq!(
        focus.step(Key::Enter, &rows, &shapes).unwrap().1,
        Some(replacement)
    );
}

#[test]
fn snooze_is_reachable_between_silence_and_dismiss_without_displacing_reply() {
    let mut card = message(7, false);
    card.reply = Some("Reply".into());
    let shapes = [card.shape()];
    let parts = [
        Part::Body,
        Part::Action(0),
        Part::Reply,
        Part::Silence,
        Part::Snooze,
        Part::Dismiss,
    ];
    assert_eq!(shapes[0].columns(), parts.len());
    for (column, part) in parts.into_iter().enumerate() {
        let place = Place { row: 0, column };
        let at = At::on(place, &shapes);
        assert_eq!(
            at,
            At::Card {
                item: Item::Card(card.key()),
                row: 0,
                part
            }
        );
        assert_eq!(At::place(Some(at), &shapes, false), place);
    }
    assert_eq!(card.press(Part::Snooze), Press::Snooze(card.key()));
}

#[test]
fn history_matches_displayed_fields_and_groups_only_matches() {
    for query in ["mAiL", " RÉSUMÉ ", "voice DUE"] {
        let mut cards = vec![message(3, false), message(2, true), message(1, true)];
        Filter {
            query: query.into(),
            critical: true,
        }
        .apply(&mut cards);
        let closed = rows_of(&cards, &[]);
        assert_eq!(count(&closed), 2);
        assert_eq!(
            closed[0].press(Part::Dismiss),
            Press::DismissAll(vec![cards[0].key(), cards[1].key()])
        );
        let open = rows_of(&cards, &[group("Mail")]);
        assert_eq!(
            open[0].press(Part::Dismiss),
            Press::DismissAll(vec![cards[0].key(), cards[1].key()])
        );
        assert_eq!(
            open[1].press(Part::Action(0)),
            Press::Action {
                card: cards[0].key(),
                key: "pay".into()
            }
        );
    }
}

#[test]
fn progress_reserves_space_without_taking_focus_from_actions_or_reply() {
    let mut card = message(1, false);
    card.reply = Some("Reply".into());
    let plain = card.shape();
    for percent in [0, 42, 100] {
        card.progress = Some(percent);
        let shape = card.shape();
        assert_eq!(
            shape.height(),
            plain.height() + super::PROGRESS_HEIGHT + 8.0
        );
        assert_eq!(shape.columns(), plain.columns());
        for column in 0..plain.columns() {
            let place = Place { row: 0, column };
            assert_eq!(
                At::on(place, std::slice::from_ref(&shape)),
                At::on(place, std::slice::from_ref(&plain))
            );
        }
    }
    let rows = rows_of(&[card.clone(), message(2, false)], &[]);
    let Entry::Stack(group) = &rows[0] else {
        panic!()
    };
    assert_eq!(group.front.toast.body, "Expand 2");
    card.progress = None;
    assert_eq!(card.shape(), plain);
}

#[test]
fn transport_uses_the_original_version_and_action_key() {
    use super::card::transport;
    use crate::icon::Icon;
    assert_eq!(transport("Previous track"), Some(Icon::Previous));
    assert_eq!(transport(" PLAY "), Some(Icon::Play));
    assert_eq!(transport("Pause"), Some(Icon::Pause));
    assert_eq!(transport("Next"), Some(Icon::Next));
    assert_eq!(transport("Play later"), None);
    assert_eq!(transport(""), None);

    let mut card = message(1, false);
    card.actions = vec![("opaque-42".into(), "Pause".into())];
    card.progress = Some(35);
    let rows = rows_of(std::slice::from_ref(&card), &[]);
    let shapes = [card.shape()];
    let at = At::on(Place { row: 0, column: 1 }, &shapes);
    let focus = Focus {
        ring: Ring::start(1, true).onto(at),
        ..Focus::default()
    };
    let (focus, press) = focus.step(Key::Enter, &rows, &shapes).unwrap();
    assert_eq!(
        press,
        Some(Press::Action {
            card: card.key(),
            key: "opaque-42".into()
        })
    );
    card.version += 1;
    card.actions.clear();
    let rows = rows_of(&[card], &[]);
    assert_eq!(
        focus.step(Key::Enter, &rows, &[rows[0].shape()]).unwrap().1,
        None
    );
}

#[test]
fn collapsed_summary_snoozes_only_matches_and_keeps_all_original_actions() {
    let cards = [message(3, false), message(2, false), message(1, true)];
    let rows = rows_of(&cards, &[]);
    let Entry::Stack(stack) = &rows[0] else {
        panic!()
    };
    assert_eq!(
        stack.front.toast.body,
        "Expand 3 · 2 matching latest · 1 critical"
    );
    let shapes = [rows[0].shape()];
    let place = Place { row: 0, column: 2 };
    let at = At::on(place, &shapes);
    assert_eq!(At::place(Some(at), &shapes, false), place);
    let focus = Focus {
        ring: Ring::start(1, true).onto(at),
        ..Focus::default()
    };
    assert_eq!(
        focus.step(Key::Enter, &rows, &shapes).unwrap().1,
        Some(Press::SnoozeGroup(cards.iter().map(Card::key).collect()))
    );
    let filtered = rows_of(&cards[..2], &[]);
    assert_eq!(
        filtered[0].press(Part::Snooze),
        Press::SnoozeGroup(vec![cards[0].key(), cards[1].key()])
    );
    let open = rows_of(&cards, &[group("Mail")]);
    for (row, card) in open[1..].iter().zip(&cards) {
        let Entry::Card(original) = row else { panic!() };
        assert_eq!(original.toast.body, "Invoice due");
        assert_eq!(row.press(Part::Action(0)), card.press(Part::Action(0)));
    }
}

#[test]
fn timeline_dates_follow_visible_cards_and_keep_versioned_controls() {
    use super::model::history_rows;
    let mut cards = [message(3, false), message(2, true), message(1, true)];
    cards[0].received += Duration::from_secs(172_800);
    cards[1].received = cards[0].received;
    cards[1].app = "Chat".into();
    cards[1].reply = Some("Reply".into());
    let rows = history_rows(&cards, &[], true);
    assert_eq!(count(&rows), 3);
    assert_eq!(
        rows.iter()
            .map(|row| row.shape().heading)
            .collect::<Vec<_>>(),
        [true, false, true]
    );
    for (card, row) in cards.iter().zip(&rows) {
        assert_eq!(row.press(Part::Snooze), Press::Snooze(card.key()));
    }
    assert!(matches!(
        history_rows(&cards, &[], false)[0],
        Entry::Stack(_)
    ));
    let filtered = &cards[1..];
    let rows = history_rows(filtered, &[], true);
    let old = shapes(filtered, &[], true);
    assert!(old[0].heading);
    assert_eq!(
        old[0].height(),
        cards[1].shape().height() + super::DATE_HEIGHT
    );
    assert_eq!(rows[0].press(Part::Reply), Press::Reply(cards[1].key()));
    let focus = Focus {
        timeline: true,
        ring: Ring::start(1, true).onto(At::on(Place { row: 0, column: 1 }, &old)),
        ..Focus::default()
    };
    assert!(focus.of(2, true).timeline);
    cards[1].version += 1;
    cards[1].actions[0].0 = "updated".into();
    let rows = history_rows(&cards[1..], &[], true);
    let updated = shapes(&cards[1..], &[], true);
    assert_eq!(focus.step(Key::Enter, &rows, &updated).unwrap().1, None);
    assert_eq!(
        rows[0].press(Part::Action(0)),
        Press::Action {
            card: cards[1].key(),
            key: "updated".into()
        }
    );
}

#[test]
fn changed_group_keeps_focus_but_requires_a_fresh_dismissal() {
    for open in [vec![], vec![group("Mail")]] {
        let mut cards = [message(2, false), message(1, false)];
        let old = shapes(&cards, &open, false);
        let column = old[0].columns() - 1;
        let place = Place { row: 0, column };
        let focus = Focus {
            ring: Ring::start(1, true).onto(At::on(place, &old)),
            ..Focus::default()
        };
        cards[1].version += 1;
        let mut updated: Vec<_> = (3..19)
            .map(|id| {
                let mut other = message(id, false);
                other.app = format!("Chat {id}");
                other
            })
            .collect();
        let row = updated.len();
        updated.extend(cards.iter().cloned());
        let rows = rows_of(&updated, &open);
        let shapes: Vec<_> = rows.iter().map(Entry::shape).collect();
        let (focus, press) = focus.step(Key::Enter, &rows, &shapes).unwrap();
        assert_eq!(press, None);
        assert_eq!(
            At::place(focus.ring.at, &shapes, false),
            Place { row, column }
        );
        let top = top(&shapes, row);
        assert!(top > room());
        assert!(focus.offset <= top);
        assert!(focus.offset + room() >= top + shapes[row].height());
        assert_eq!(
            focus.step(Key::Backspace, &rows, &shapes).unwrap().1,
            Some(Press::DismissAll(vec![cards[0].key(), cards[1].key()]))
        );
    }
}

#[test]
fn left_from_a_child_collapses_only_its_stack_and_keeps_focus_on_it() {
    let mut cards = vec![
        message(4, false),
        message(3, false),
        message(2, true),
        message(1, true),
    ];
    for card in &mut cards[..2] {
        card.app = "Chat".into();
    }
    let open = vec![group("Chat"), group("Mail")];
    let rows = rows_of(&cards, &open);
    let shapes: Vec<_> = rows.iter().map(Entry::shape).collect();
    let focus = Focus {
        ring: Ring::start(1, true).onto(At::on(Place { row: 5, column: 1 }, &shapes)),
        open,
        ..Focus::default()
    };
    let (focus, press) = focus.step(Key::Left, &rows, &shapes).unwrap();
    assert_eq!(press, None);
    let (focus, press) = focus.step(Key::Left, &rows, &shapes).unwrap();
    assert_eq!(press, Some(Press::Toggle(group("Mail"))));
    let collapsed = super::model::shapes(&cards, &[group("Chat")], false);
    assert_eq!(
        At::place(focus.ring.at, &collapsed, false),
        Place { row: 3, column: 0 }
    );
}

#[test]
fn no_matches_still_allows_keyboard_reset_and_visits_start_fresh() {
    let mut focus = Focus {
        ring: Ring::start(1, true),
        filter: Filter {
            query: "absent".into(),
            critical: false,
        },
        offset: 95.0,
        ..Focus::default()
    };
    let mut cards = vec![message(1, true)];
    focus.filter.apply(&mut cards);
    assert!(cards.is_empty());
    focus.restart(true);
    assert_eq!(focus.offset, 0.0);
    let (focus, _) = focus.step(Key::Right, &[], &[]).unwrap();
    assert!(!focus.of(2, true).filter.active());
    assert_eq!(
        focus.step(Key::Enter, &[], &[]).unwrap().1,
        Some(Press::Reset)
    );
}

#[test]
fn a_live_activity_rings_its_body_and_pills() {
    let live = Shape {
        item: Item::Live(7),
        look: Look::Live,
        heading: false,
        progress: false,
        actions: 3,
        reply: false,
    };
    let card = Shape {
        item: Item::Card(message(1, false).key()),
        look: Look::Card,
        progress: false,
        heading: false,
        actions: 1,
        reply: false,
    };
    let cards = [live, card];

    assert_eq!(cards[0].columns(), 4);

    let place = At::place(
        Some(At::Card {
            item: Item::Live(7),
            row: 0,
            part: Part::Action(2),
        }),
        &cards,
        false,
    );

    assert_eq!(place, Place { row: 0, column: 3 });
    assert_eq!(
        At::on(place, &cards),
        At::Card {
            item: Item::Live(7),
            row: 0,
            part: Part::Action(2)
        }
    );
    assert_eq!(
        At::on(Place { row: 0, column: 0 }, &cards),
        At::Card {
            item: Item::Live(7),
            row: 0,
            part: Part::Body
        }
    );

    // the body and the pills are the row, so left and right stay on them
    assert_eq!(place.moved(Key::Right, &cards, false), Some(place));
    assert_eq!(
        place.moved(Key::Left, &cards, false),
        Some(Place { row: 0, column: 2 })
    );
}

#[test]
fn a_live_activity_alone_leaves_clear_all_off_the_footer() {
    let live = Shape {
        item: Item::Live(7),
        look: Look::Live,
        progress: false,
        heading: false,
        actions: 1,
        reply: false,
    };

    assert_eq!(footer_columns(&[live], false), 1);
}

#[test]
fn relative_timestamp_formats_macos_intervals() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    assert_eq!(relative_timestamp(now, now), "now");
    assert_eq!(
        relative_timestamp(now - Duration::from_secs(30), now),
        "now"
    );
    assert_eq!(
        relative_timestamp(now - Duration::from_secs(180), now),
        "3m"
    );
    assert_eq!(
        relative_timestamp(now - Duration::from_secs(7200), now),
        "2h"
    );
    assert_eq!(
        relative_timestamp(now - Duration::from_secs(172_800), now),
        "2d"
    );
}

#[test]
fn a_reply_slot_is_never_another_cards() {
    let mut fields = Fields::default();
    let monitor = "m";
    let [one, two, three] = [1, 2, 3].map(|id| message(id, false).key());

    let first = fields.fill(monitor, 1, &[one, two], &[one, two]);

    assert_eq!(first.get(&one), Some(&Field(0)));
    assert_eq!(first.get(&two), Some(&Field(1)));

    TextInput::set_text(Field(0).name(), "draft");

    // reordered, each keeps its own slot and what was typed in it
    let again = fields.fill(monitor, 1, &[two, one], &[two, one]);

    assert_eq!(again.get(&one), Some(&Field(0)));
    assert_eq!(again.get(&two), Some(&Field(1)));
    assert_eq!(TextInput::text(Field(0).name()), "draft");

    let updated = CardKey { version: 2, ..one };
    let replaced = fields.fill(monitor, 1, &[updated, two], &[updated, two]);
    assert!(!replaced.contains_key(&one));
    assert_eq!(replaced.get(&updated), Some(&Field(0)));
    assert_eq!(TextInput::text(Field(0).name()), "");
    TextInput::set_text(Field(0).name(), "new draft");

    // gone, its text goes with it, and a new card takes the slot empty
    let left = fields.fill(monitor, 1, &[two, three], &[two, three]);

    assert_eq!(TextInput::text(Field(0).name()), "");
    assert_eq!(left.get(&three), Some(&Field(0)));

    // a new visit starts every slot of the output empty
    TextInput::set_text(Field(0).name(), "draft");

    let visit = fields.fill(monitor, 2, &[three], &[three]);

    assert_eq!(TextInput::text(Field(0).name()), "");
    assert_eq!(visit.get(&three), Some(&Field(0)));
}

#[test]
fn keyboard_allocation_spares_the_focused_draft_and_visible_cards() {
    let mut fields = Fields::default();
    let ids: Vec<_> = (0..=SLOTS as u32)
        .map(|id| message(id, false).key())
        .collect();
    fields.fill("m", 1, &ids, &ids[..SLOTS]);
    fields.fill("m", 1, &ids, &[ids[1]]);
    TextInput::set_text(Field(0).name(), "draft");

    let field = fields.give("m", ids[SLOTS], 1, &[], |name| name == Field(0).name());
    assert_eq!(TextInput::text(Field(0).name()), "draft");
    assert_eq!(field, Some(Field(2)));
}

#[test]
fn reply_slots_are_bounded_and_never_shared() {
    let mut fields = Fields::default();
    let ids: Vec<_> = (0..SLOTS as u32 + 5)
        .map(|id| message(id, false).key())
        .collect();
    let filled = fields.fill("m", 1, &ids, &ids);

    assert!(filled.len() <= SLOTS);

    let mut slots: Vec<usize> = filled.values().map(|field| field.0).collect();

    slots.sort_unstable();
    slots.dedup();

    assert_eq!(slots.len(), filled.len());
}
