use std::path::Path;
use std::sync::Arc;

use kanade_runtime::{Key, MutexExt, TextLine};

use crate::island::geometry;
use crate::sources::apps::App;
use crate::sources::{self, launch, launch::Launch};
use crate::surfaces::visit::Visited;
use crate::theme;
use crate::theme::space::INSET;

use super::super::store;
use super::actions::{self, Act};
use super::apps::Apps as AppsProvider;
use super::choose::Choosing;
use super::commands;
use super::commands::{Commands, Rec};
use super::destinations::{Destination, Destinations};
use super::input::hands_off;
use super::layout::{
    HEADER, HEADER_CHROME, LEAST_LIST, Layout, Line, QUERY, ROW, ROW_GAP, ROWS, room, snapped_room,
};
use super::local;
use super::provider::{self, Action, Answer, Fit, LauncherProvider, Mark};
use super::quicklinks::{self, Quicklink, Quicklinks};
use super::rank::{Found, forget, found_at, gathered, grouped, learned_first, offered};
use super::state::{Highlight, Intent, Pressing, Search};
use super::windows;

#[test]
fn chain_scope_and_intents_stay_with_their_providers() {
    assert_eq!(
        local::Scope::parse("Ask: quiet time"),
        Some(local::Scope::Assistant("quiet time"))
    );
    assert_eq!(
        local::Scope::parse("Chain: dnd + dimmer"),
        Some(local::Scope::Chain("dnd + dimmer"))
    );
    let apps = [named("Firefox", "Browser"), named("Go Online", "")];
    let rows = provider::ranked(&[&AppsProvider(&apps)], "go online");
    assert_eq!(rows[0].title, "Go Online");
    assert_eq!(rows[1].title, "Firefox");
    assert_eq!(rows[1].fit, Fit::Intent(0));
    assert!(
        super::destinations::settings_matches("second screen")
            .iter()
            .any(|row| row.title == "Displays")
    );
    let commands = Commands {
        notifications: true,
        session: true,
        ..Commands::default()
    };
    let rows = commands.find_any("quiet time");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].action,
        Action::Run(&["notifications", "dnd", "toggle"])
    );
    assert!(Commands::default().find_any("quiet time").is_empty());
}

// a list of one answer, as the search tests step over
fn one() -> Layout {
    Layout::plain(1)
}

// an app that starts `command`, as the desktop scan reads one
fn app(id: &str) -> App {
    let id = format!("{id}.desktop");

    let launch = Launch::of(&launch::Fields {
        id: &id,
        name: id.as_str(),
        icon: None,
        file: Path::new(""),
        exec: Some(id.as_str()),
        path: None,
        terminal: false,
        dbus_activatable: false,
    })
    .expect("an Exec starts");

    App {
        name: id.clone(),
        id,
        description: None,
        icon: None,
        icon_file: None,
        wm_class: None,
        launch,
        actions: Vec::new(),
    }
}

// an app with the name it shows and the description its desktop entry gives
fn named(name: &str, description: &str) -> App {
    let id = format!("{name}.desktop");

    let launch = Launch::of(&launch::Fields {
        id: &id,
        name,
        icon: None,
        file: Path::new(""),
        exec: Some("run"),
        path: None,
        terminal: false,
        dbus_activatable: false,
    })
    .expect("an Exec starts");

    App {
        name: name.into(),
        id,
        description: Some(description.into()),
        icon: None,
        icon_file: None,
        wm_class: None,
        launch,
        actions: Vec::new(),
    }
}

/*
 * the ranked search end to end: a query's separators are spacing when the name runs its words
 * together, a real fit always leads a typo, and a typo is an answer, so the web's rows do not
 * follow it
 */
#[test]
fn separated_queries_and_typos_rank_after_real_fits() {
    let apps = [
        named("Firefox", "Web Browser"),
        named("LibreOffice", "Office Suite"),
        named("MyApp", "Notes"),
        named("Visual Studio Code", "Code Editor"),
        named("Fier Fox", "Fiction"),
    ];
    let provider = AppsProvider(&apps);
    let ranked = |query: &str| provider::ranked(&[&provider], query);
    let titles = |answers: &[Answer]| {
        answers
            .iter()
            .map(|answer| answer.title.clone())
            .collect::<Vec<_>>()
    };

    // a separator the name does not spell is spacing between the words it runs together
    let answers = ranked("libre office");
    assert_eq!(titles(&answers), ["LibreOffice"]);
    assert!(
        matches!(answers[0].fit, Fit::Exact | Fit::Prefix),
        "{:?}",
        answers[0].fit
    );

    let answers = ranked("my app");
    assert_eq!(titles(&answers), ["MyApp"]);
    assert!(
        matches!(answers[0].fit, Fit::Exact | Fit::Prefix),
        "{:?}",
        answers[0].fit
    );

    // Firefox's own entry says what the second term belongs to; LibreOffice's name says both
    // letters too, and it follows
    let answers = ranked("f b");
    assert_eq!(answers[0].title, "Firefox");
    assert_eq!(answers[0].fit, Fit::Anywhere);

    // an abbreviation keeps the tier the score gives it
    let answers = ranked("vsc");
    assert_eq!(titles(&answers), ["Visual Studio Code"]);

    // a real fit always leads a typo, and an exact name leads both
    let answers = ranked("firefox");
    assert_eq!(answers[0].title, "Firefox");
    assert_eq!(answers[0].fit, Fit::Exact);

    let answers = ranked("fierfox");
    assert_eq!(answers[0].title, "Fier Fox");
    assert_eq!(answers[0].fit, Fit::Terms);
    let typo = answers
        .iter()
        .find(|answer| answer.title == "Firefox")
        .expect("a typo answers the query");
    assert_eq!(typo.fit, Fit::Typo);
    assert!(!typo.filler);

    // a typo is a real answer, so the web's rows do not follow it
    let web = offered("fierfox", answers.clone(), true, || true);
    assert_eq!(web.len(), answers.len());
    assert!(
        web.iter()
            .all(|answer| !matches!(answer.action, Action::Browse(_)))
    );
}

/*
 * cached rankings follow their inputs: unchanged inputs reuse the answer; app changes rerank.
 * Window titles come from shared Services, so the test holds their write turn across reads.
 * The second is an input too, so the test holds it: a ranking is made again when the clock turns
 * over, and a test that straddled that would see it as a cache that forgot
 */
#[test]
fn the_ranking_follows_its_inputs() {
    let _turn = windows::TITLES_TURN.locked();

    let now = crate::clock::unix_seconds();
    let found = |visit, apps: &[App], query: &str, recording, read| {
        found_at(now, visit, apps, query, recording, read)
    };

    let (visit, rec) = (7, Rec::Idle);
    let one_app = [app("alpha")];

    let first = found(visit, &one_app, "al", rec, true);
    let again = found(visit, &one_app, "al", rec, true);

    assert_eq!(first, again);
    assert!(Arc::ptr_eq(&first, &again), "the frame after ranked again");

    // a typed query is another ranking, and the one after it is kept in turn
    let typed = found(visit, &one_app, "alpha", rec, true);
    assert!(!Arc::ptr_eq(&first, &typed));
    assert!(Arc::ptr_eq(
        &typed,
        &found(visit, &one_app, "alpha", rec, true)
    ));

    // an app that arrives is ranked, and answers beside the one before it
    let two = [app("alpha"), app("alpine")];
    let more = found(visit, &two, "al", rec, true);

    assert!(more.answers.len() > first.answers.len(), "{more:?}");

    // and one that leaves is ranked again, so its answer goes with it
    let fewer = found(visit, &one_app, "al", rec, true);

    assert_eq!(first, fewer);
    assert!(!Arc::ptr_eq(&first, &fewer), "a leaving app was not ranked");

    // a watcher's write drops what was ranked even when the inputs look the same, which is
    // what a Service written with what the ranking already read needs
    forget();
    let after = found(visit, &one_app, "al", rec, true);

    assert_eq!(first, after);
    assert!(
        !Arc::ptr_eq(&first, &after),
        "a dropped ranking was not ranked"
    );

    // and the next second ranks again, because a score decays with the clock
    let later = found_at(now + 1, visit, &one_app, "al", rec, true);

    assert_eq!(first, later);
    assert!(
        !Arc::ptr_eq(&after, &later),
        "a later second was not ranked"
    );
}

/*
 * ranking puts the query that started an answer ahead of the match score inside a Fit: the
 * score reads the title while `fit` may read an alias, so a class is observed intent where an
 * in-tier score is positional noise. Fit stays outer, and the match score still orders what no
 * class lifts
 */
#[test]
fn a_learned_query_leads_the_match_score_within_a_fit() {
    let now = crate::clock::unix_seconds();
    let apps = [app("Firefox"), app("Fable X")];
    let titles = |answers: &[Answer]| {
        answers
            .iter()
            .map(|answer| answer.title.clone())
            .collect::<Vec<_>>()
    };

    // both fit `fx` alike, and `Fable X` answers it better by the score alone
    let mut ranked = provider::ranked(&[&AppsProvider(&apps)], "fx");

    assert!(ranked.iter().all(|answer| answer.fit == Fit::Terms));
    assert_eq!(titles(&ranked), ["Fable X.desktop", "Firefox.desktop"]);

    // `Firefox` was started by `fx`, so it leads the better score, as the ranking orders it
    let mut usage = sources::recents::Usage::default();
    usage.start(&sources::recents::app("Firefox.desktop"), "fx", now);
    learned_first(&mut ranked, "fx", now, &usage);

    assert_eq!(titles(&ranked), ["Firefox.desktop", "Fable X.desktop"]);

    // the same class never lifts an answer over a better Fit
    usage.start(&sources::recents::app("Fable X.desktop"), "fx", now);
    let nearer = [app("fx"), app("Fable X")];
    let mut ranked = provider::ranked(&[&AppsProvider(&nearer)], "fx");
    learned_first(&mut ranked, "fx", now, &usage);

    assert_eq!(titles(&ranked), ["fx.desktop", "Fable X.desktop"]);
}

#[test]
fn palette_abbreviations_respect_gates_and_enter_selects_the_ranked_action() {
    let apps = [named("New Leaf", ""), named("NL", "")];
    let commands = Commands {
        night_light: true,
        ..Default::default()
    };
    let found = Found::ranked(provider::ranked(&[&commands, &AppsProvider(&apps)], "nl"));
    assert_eq!(found.answers[0].title, "NL");
    assert_eq!(found.answers[0].fit, Fit::Exact);
    assert!(
        found
            .answers
            .iter()
            .any(|answer| answer.title == "New Leaf" && answer.fit == Fit::Terms)
    );

    let action = Action::Run(&["night-light", "toggle"]);
    let layout = found.layout();
    let mut search = Search::default().pasted("nl").unwrap();
    let at = found
        .answers
        .iter()
        .position(|answer| answer.action == action)
        .unwrap();
    for _ in 0..at {
        search = search.step(Key::Down, &layout).unwrap().0;
    }
    let (search, intent) = search.step(Key::Enter, &layout).unwrap();
    assert_eq!(intent, Intent::Selected);
    assert_eq!(found.get(search.selected).unwrap().action, action);
    assert_eq!(commands.find_any("nl")[0].action, action);
    assert!(Commands::default().find("nl").is_empty());

    let settings = Destinations {
        settings: true,
        ..Default::default()
    };
    assert!(settings.find("hc").iter().any(|answer| answer.action
        == Action::Open(Destination::Settings("health"))
        && answer.title == "Health Checks"));
    assert!(Destinations::default().find("hc").is_empty());
}

#[test]
fn search_typing_and_caret_navigation() {
    let mut search = Search::default();

    for c in "hello".chars() {
        let (next, intent) = search.step(Key::Character(c), &one()).unwrap();
        assert_eq!(intent, Intent::Idle);
        search = next;
    }
    assert_eq!(search.query, "hello");
    assert_eq!(search.caret, 5);

    // Left arrow moves caret backwards
    let (next, _) = search.step(Key::Left, &one()).unwrap();
    search = next;
    assert_eq!(search.caret, 4);

    let (next, _) = search.step(Key::Left, &one()).unwrap();
    search = next;
    assert_eq!(search.caret, 3);

    // Home moves to start
    let (next, _) = search.step(Key::Home, &one()).unwrap();
    search = next;
    assert_eq!(search.caret, 0);

    // Left at 0 stays at 0
    let (next, _) = search.step(Key::Left, &one()).unwrap();
    search = next;
    assert_eq!(search.caret, 0);

    // Right moves forward
    let (next, _) = search.step(Key::Right, &one()).unwrap();
    search = next;
    assert_eq!(search.caret, 1);

    // End moves to query end
    let (next, _) = search.step(Key::End, &one()).unwrap();
    search = next;
    assert_eq!(search.caret, 5);

    // Right at query end stays at end
    let (next, _) = search.step(Key::Right, &one()).unwrap();
    search = next;
    assert_eq!(search.caret, 5);
}

#[test]
fn enter_waits_for_a_refreshed_default_to_draw() {
    let search = Search::begin(7).pasted("file").unwrap();
    let original = Found::ranked(vec![answer("file-old")]);
    let shown = Highlight::shown(&search, &original);
    assert_eq!(
        search.guarded_intent(Intent::Selected, &original, shown.as_ref()),
        Intent::Selected
    );

    let refreshed = Found::ranked(vec![answer("file-new"), answer("file-old")]);
    let layout = refreshed.layout();
    let (search, intent) = search
        .follow_selection(&refreshed, &layout)
        .step(Key::Enter, &layout)
        .unwrap();
    assert_eq!(intent, Intent::Selected);
    assert_eq!(
        search.guarded_intent(Intent::Selected, &refreshed, shown.as_ref()),
        Intent::Idle
    );
    let redrawn = Highlight::shown(&search, &refreshed);
    assert_eq!(
        search.guarded_intent(Intent::Selected, &refreshed, redrawn.as_ref()),
        Intent::Selected
    );
}

#[test]
fn ctrl_one_waits_for_a_refreshed_first_row_to_draw() {
    let search = Search::begin(7).pasted("file").unwrap();
    let original = Found::ranked(vec![answer("file-old")]);
    let shown = Highlight::shown(&search, &original);
    let refreshed = Found::ranked(vec![answer("file-new"), answer("file-old")]);
    let layout = refreshed.layout();
    let (search, intent) = search.step(Key::Shortcut('1'), &layout).unwrap();
    assert_eq!(intent, Intent::At(0));
    assert_eq!(
        search.guarded_intent(intent, &refreshed, shown.as_ref()),
        Intent::Idle
    );

    let redrawn = Highlight::shown(&search, &refreshed);
    let (search, intent) = search.step(Key::Shortcut('1'), &layout).unwrap();
    assert_eq!(
        search.guarded_intent(intent, &refreshed, redrawn.as_ref()),
        Intent::At(0)
    );
}

#[test]
fn default_highlight_is_scoped_to_the_visit_and_query() {
    let search = Search::begin(7).pasted("file").unwrap();
    let found = Found::ranked(vec![answer("files")]);
    let shown = Highlight::shown(&search, &found);
    assert_eq!(
        Search::begin(8).pasted("file").unwrap().guarded_intent(
            Intent::Selected,
            &found,
            shown.as_ref()
        ),
        Intent::Idle
    );
    assert_eq!(
        search
            .pasted("s")
            .unwrap()
            .guarded_intent(Intent::Selected, &found, shown.as_ref()),
        Intent::Idle
    );
}

#[test]
fn navigation_follows_the_chosen_action_after_files_arrive() {
    let search = Search {
        selected: 1,
        selected_action: Some(Action::Copy("target".into())),
        ..Default::default()
    };
    let found = Found::ranked(vec![answer("new"), answer("first"), answer("target")]);
    let search = search.follow_selection(&found, &found.layout());
    assert_eq!(search.selected, 2);
    assert!(
        search
            .pasted("new query")
            .unwrap()
            .selected_action
            .is_none()
    );
}

#[test]
fn scopes_isolate_apps_calculation_and_settings() {
    let apps = [named("Wi-Fi", "")];
    let scoped = |query: &str| {
        local::Scope::parse(query)
            .unwrap()
            .answers(&apps, Rec::Idle)
    };
    assert!(matches!(
        scoped(" APPS: wi-fi ")[0].action,
        Action::Launch(..)
    ));
    assert!(scoped("apps:2+2").is_empty());
    assert_eq!(scoped("= 2+2")[0].action, Action::Copy("4".into()));
    assert!(scoped("= 1/0").is_empty());
    assert_eq!(
        local::Scope::parse("Settings: wifi"),
        Some(local::Scope::Settings("wifi"))
    );
    assert_eq!(
        local::Scope::parse("recent: a:b"),
        Some(local::Scope::Recent("a:b"))
    );
    assert!(local::Scope::parse("https://example.org").is_none());
}

#[test]
fn scope_shortcut_keeps_the_term_and_resets_the_selection() {
    let mut search = Search {
        query: "Résumé:a".into(),
        selected_action: Some(Action::Focus("42".into())),
        selected: 2,
        anchor: Some(0),
        offset: ROW,
        ..Default::default()
    };
    for scope in [
        "apps", "files", "windows", "actions", "calc", "units", "apps",
    ] {
        let (next, intent) = search.step(Key::Shortcut('s'), &one()).unwrap();
        assert_eq!(intent, Intent::Idle);
        assert_eq!(next.query, format!("{scope}: Résumé:a"));
        assert_eq!(next.caret, next.query.len());
        assert_eq!((next.selected, next.offset), (0, 0.0));
        assert!(next.anchor.is_none() && next.selected_action.is_none());
        search = next;
    }
}

#[test]
fn scoped_misses_never_offer_web_or_quicklinks() {
    let _turn = windows::TITLES_TURN.locked();
    for prefix in ["apps", "files", "windows", "actions", "calc", "units"] {
        let query = format!("{prefix}: $(invalid-123456789)");
        assert!(found_at(1, 91, &[], &query, Rec::Idle, true).is_empty());
    }
}

#[test]
fn scoped_actions_include_short_queries_only_when_enabled() {
    let mut app = named("Notes", "");
    app.actions.push(sources::desktop::Action {
        id: "compose".into(),
        name: "New note".into(),
        launch: app.launch.clone(),
    });
    let apps = [app];
    let actions = super::apps::Actions(&apps, true);
    assert!(actions.find("n").is_empty());
    assert!(super::apps::Actions(&apps, false).scoped("").is_empty());
    assert!(matches!(&actions.scoped("n")[0].action, Action::Perform(_, _, id) if id == "compose"));
}

#[test]
fn scoped_units_offer_compatible_copyable_results_only() {
    let scoped = |query: &str| local::Scope::parse(query).unwrap().answers(&[], Rec::Idle);
    assert_eq!(scoped("calc: 6*7")[0].title, "42");
    assert_eq!(scoped("UNITS: 2*3 kWh to kJ")[0].title, "21600 kJ");
    for query in [
        "units: 2+2",
        "units: 1 kW to kWh",
        "units: 255 to hex",
        "units: 1/0 km",
    ] {
        assert!(scoped(query).is_empty());
    }
    let results = scoped("units: 32 °F");
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].action, Action::Copy("0 °C".into()));
    assert_eq!(results[1].action, Action::Copy("273.15 K".into()));
}

#[test]
fn confirmation_waits_for_each_panel_opening_to_draw() {
    let mut run = answer("Sleep");
    run.action = Action::Run(&["session", "suspend"]);
    let found = Found::ranked(vec![run.clone()]);
    let panel = actions::of(&run, &[], &[]);
    let mut search = Search::begin(7);
    let list = Highlight::shown(&search, &found);
    search.open_panel(panel.clone());
    let generation = search.panel_generation;
    let shown = Highlight::shown(&search, &found);
    for key in [Key::Enter, Key::Space, Key::Shortcut('1')] {
        let (next, intent) = search.clone().step(key, &found.layout()).unwrap();
        assert_eq!(intent, Intent::Offer);
        assert_eq!(
            next.guarded_intent(intent, &found, list.as_ref()),
            Intent::Idle
        );
        assert_eq!(
            next.guarded_intent(intent, &found, shown.as_ref()),
            Intent::Offer
        );
    }
    search.closed();
    search.open_panel(panel);
    assert_eq!(
        search.guarded_intent(Intent::Offer, &found, shown.as_ref()),
        Intent::Idle
    );
    let redrawn = Highlight::shown(&search, &found);
    assert!(
        search
            .displayed_offer(redrawn.as_ref(), generation, 0)
            .is_none()
    );
    assert_eq!(
        search.displayed_offer(redrawn.as_ref(), search.panel_generation, 0),
        Some(&Act::Press(run.action))
    );
    search.query.push('x');
    assert_eq!(
        search.guarded_intent(Intent::Offer, &found, redrawn.as_ref()),
        Intent::Idle
    );
}

#[test]
fn tab_moves_without_running_and_escape_cancels_command_review() {
    let mut run = answer("Sleep");
    run.action = Action::Run(&["session", "suspend"]);
    let mut rows = [run.clone(), answer("Sleep timer")];
    learned_first(&mut rows, "sleep", 0, &sources::recents::Usage::default());
    assert!(!rows[0].action.needs_review());
    assert!(rows[1].action.needs_review());
    assert!(Action::Browse("https://example.org".into()).needs_review());
    assert!(Action::Quicklink(vec!["example".into()]).needs_review());
    let layout = Layout::plain(2);
    let (mut search, intent) = Search::default().step(Key::Tab, &layout).unwrap();
    assert_eq!((search.selected, intent), (1, Intent::Idle));
    let panel = actions::of(&run, &[], &[]);
    assert_eq!(panel.offers[0].label, "Confirm · Sleep");
    assert_eq!(panel.offers[0].act, Some(Act::Press(run.action)));
    search.panel = Some(panel);
    let (search, intent) = search.step(Key::Escape, &layout).unwrap();
    assert!(search.panel.is_none());
    assert_eq!(intent, Intent::Idle);
    let (search, intent) = search.step(Key::BackTab, &layout).unwrap();
    assert_eq!((search.selected, intent), (0, Intent::Idle));
}

#[test]
fn local_query_edits_reset_selection_and_empty_rows_cannot_activate() {
    let rows = Layout::plain(2);
    let search = Search::default().pasted("clip:no").unwrap();
    let (search, intent) = search.step(Key::Shortcut('2'), &rows).unwrap();
    assert_eq!(intent, Intent::At(1));
    assert_eq!(search.selected, 1);
    let (search, _) = search.step(Key::Character('t'), &rows).unwrap();
    assert_eq!(search.selected, 0);
    let empty = Layout::plain(0);
    let (search, intent) = search.step(Key::Enter, &empty).unwrap();
    assert_eq!(intent, Intent::Idle);
    assert!(search.step(Key::Shortcut('1'), &empty).is_none());
}

#[test]
fn search_insert_at_caret() {
    let mut search = Search::default();
    for c in "hllo".chars() {
        search = search.step(Key::Character(c), &one()).unwrap().0;
    }
    // Move caret to between 'h' and 'l'
    search = search.step(Key::Left, &one()).unwrap().0;
    search = search.step(Key::Left, &one()).unwrap().0;
    search = search.step(Key::Left, &one()).unwrap().0;
    assert_eq!(search.caret, 1);

    // Insert 'e'
    search = search.step(Key::Character('e'), &one()).unwrap().0;
    assert_eq!(search.query, "hello");
    assert_eq!(search.caret, 2);
}

#[test]
fn search_backspace_and_delete_at_caret() {
    let mut search = Search::default();
    for c in "world".chars() {
        search = search.step(Key::Character(c), &one()).unwrap().0;
    }

    // Backspace at end
    search = search.step(Key::Backspace, &one()).unwrap().0;
    assert_eq!(search.query, "worl");
    assert_eq!(search.caret, 4);

    // Move to position 2 (after "wo")
    search = search.step(Key::Left, &one()).unwrap().0;
    search = search.step(Key::Left, &one()).unwrap().0;
    assert_eq!(search.caret, 2);

    // Delete deletes character after caret ('r')
    search = search.step(Key::Delete, &one()).unwrap().0;
    assert_eq!(search.query, "wol");
    assert_eq!(search.caret, 2);

    // Backspace deletes character before caret ('o')
    search = search.step(Key::Backspace, &one()).unwrap().0;
    assert_eq!(search.query, "wl");
    assert_eq!(search.caret, 1);

    // Home then Backspace does nothing
    search = search.step(Key::Home, &one()).unwrap().0;
    assert_eq!(search.caret, 0);
    search = search.step(Key::Backspace, &one()).unwrap().0;
    assert_eq!(search.query, "wl");
    assert_eq!(search.caret, 0);

    // End then Delete does nothing
    search = search.step(Key::End, &one()).unwrap().0;
    assert_eq!(search.caret, 2);
    search = search.step(Key::Delete, &one()).unwrap().0;
    assert_eq!(search.query, "wl");
    assert_eq!(search.caret, 2);
}

#[test]
fn search_multibyte_utf8_caret() {
    let mut search = Search::default();
    for c in "café".chars() {
        search = search.step(Key::Character(c), &one()).unwrap().0;
    }
    assert_eq!(search.query, "café");
    assert_eq!(search.caret, 5); // 'é' is 2 bytes

    // Left moves across 'é' (2 bytes)
    search = search.step(Key::Left, &one()).unwrap().0;
    assert_eq!(search.caret, 3);

    // Backspace deletes 'f'
    search = search.step(Key::Backspace, &one()).unwrap().0;
    assert_eq!(search.query, "caé");
    assert_eq!(search.caret, 2);

    // Delete deletes 'é'
    search = search.step(Key::Delete, &one()).unwrap().0;
    assert_eq!(search.query, "ca");
    assert_eq!(search.caret, 2);
}

#[test]
fn dragged_query_copies_and_replaces_just_the_highlight() {
    let query = "abéfg";
    let line = TextLine::weighted(query, QUERY, theme::text::MEDIUM);
    for (from, to) in [(1, 5), (5, 1)] {
        let mut search = Search::default().pasted(query).unwrap();
        search.drag_query(line.hit(line.caret(from)), 0.0);
        assert!(search.selection().is_none());
        search.drag_query(line.hit(line.caret(to)), 0.0);
        let (search, intent) = search.step(Key::Shortcut('c'), &one()).unwrap();
        assert_eq!(intent, Intent::Copy);
        let range = search.selection().unwrap();
        assert_eq!(&search.query[range.clone()], "béf");
        assert_eq!(
            line.selection(range.start, range.end),
            vec![(line.caret(1), line.caret(5))]
        );
        assert_eq!(search.clone().pasted("xy").unwrap().query, "axyg");
        for (key, result) in [
            (Key::Character('ç'), "açg"),
            (Key::Space, "a g"),
            (Key::Backspace, "ag"),
            (Key::Delete, "ag"),
        ] {
            let edited = search.clone().step(key, &one()).unwrap().0;
            assert_eq!(edited.query, result);
            assert!(edited.selection().is_none());
        }
        assert_eq!(search.clone().step(Key::Left, &one()).unwrap().0.caret, 1);
        assert_eq!(search.step(Key::Right, &one()).unwrap().0.caret, 5);
    }
}

#[test]
fn search_select_all_and_replacement() {
    let mut search = Search::default();
    for c in "abc".chars() {
        search = search.step(Key::Character(c), &one()).unwrap().0;
    }
    assert_eq!(search.query, "abc");

    // Select all
    search = search.step(Key::SelectAll, &one()).unwrap().0;
    assert!(search.selection().is_some());

    // Typing replacement character replaces entire query
    search = search.step(Key::Character('z'), &one()).unwrap().0;
    assert_eq!(search.query, "z");
    assert_eq!(search.caret, 1);
    assert!(search.selection().is_none());

    // Select all then Backspace clears
    search = search.step(Key::SelectAll, &one()).unwrap().0;
    search = search.step(Key::Backspace, &one()).unwrap().0;
    assert_eq!(search.query, "");
    assert_eq!(search.caret, 0);
    assert!(search.selection().is_none());

    // Select all then Delete clears
    for c in "test".chars() {
        search = search.step(Key::Character(c), &one()).unwrap().0;
    }
    search = search.step(Key::SelectAll, &one()).unwrap().0;
    search = search.step(Key::Delete, &one()).unwrap().0;
    assert_eq!(search.query, "");
    assert_eq!(search.caret, 0);
    assert!(search.selection().is_none());

    // Select all then Left arrow cancels selection, caret at 0
    for c in "word".chars() {
        search = search.step(Key::Character(c), &one()).unwrap().0;
    }
    search = search.step(Key::SelectAll, &one()).unwrap().0;
    search = search.step(Key::Left, &one()).unwrap().0;
    assert!(search.selection().is_none());
    assert_eq!(search.caret, 0);

    // Select all then Right arrow cancels selection, caret at end
    search = search.step(Key::SelectAll, &one()).unwrap().0;
    search = search.step(Key::Right, &one()).unwrap().0;
    assert!(search.selection().is_none());
    assert_eq!(search.caret, 4);
}

#[test]
fn late_press_failure_only_changes_the_matching_waiting_action() {
    let mut search = Search {
        visit: 42,
        pressing: Pressing::Waiting(Action::Copy(String::from("current"))),
        ..Search::default()
    };
    let pending = Action::Copy(String::from("current"));
    let late = Action::Copy(String::from("old"));

    search.press_failed(42, late, String::from("late error"));
    assert_eq!(search.pressing, Pressing::Waiting(pending.clone()));

    search.press_failed(42, pending.clone(), String::from("current error"));
    assert_eq!(
        search.pressing,
        Pressing::Failed(pending, String::from("current error"))
    );
}

#[test]
fn launch_failure_formats_as_not_launched() {
    let mut search = Search {
        visit: 42,
        ..Search::default()
    };
    let action = Action::Launch(
        sources::launch::Launch::of(&sources::launch::Fields {
            id: "bad.desktop",
            name: "Bad",
            icon: None,
            file: std::path::Path::new("/usr/share/applications/bad.desktop"),
            exec: Some("bad-cmd"),
            path: Some("/nonexistent/directory/bad"),
            terminal: false,
            dbus_activatable: false,
        })
        .unwrap(),
        String::from("bad.desktop"),
    );

    assert!(search.press_waiting(42, action.clone()));
    search.press_failed(
        42,
        action.clone(),
        String::from("its Path /nonexistent/directory/bad is no directory"),
    );

    assert_eq!(
        search.failed(&action),
        Some(String::from(
            "Not launched: its Path /nonexistent/directory/bad is no directory"
        ))
    );
}

fn answer(title: &str) -> Answer {
    Answer {
        fit: Fit::Prefix,
        filler: false,
        title: title.to_owned(),
        detail: String::new(),
        mark: Mark::Tile(title.to_owned()),
        action: Action::Copy(title.to_owned()),
    }
}

// the empty query lists the five sections in order, a heading over each, and a
// section that found nothing shows none
#[test]
fn sections_list_in_order_under_a_heading_each() {
    let found = gathered([
        ("Recents", vec![answer("Files")]),
        ("Commands", vec![answer("Toggle Caffeine")]),
        ("Windows", vec![answer("kanade")]),
        ("Apps", vec![answer("Blender"), answer("Zed")]),
    ]);

    let titles: Vec<&str> = found.sections.iter().map(|section| section.title).collect();
    assert_eq!(titles, ["Recents", "Commands", "Windows", "Apps"]);
    assert_eq!(found.answers.len(), 5);

    let headings: Vec<&str> = found
        .layout()
        .rows
        .iter()
        .filter_map(|(line, ..)| match line {
            Line::Heading(title) => Some(*title),
            Line::Answer(_) => None,
        })
        .collect();
    assert_eq!(headings, ["Recents", "Commands", "Windows", "Apps"]);

    // a section with nothing to list leaves no heading behind
    let empty = gathered([
        ("Recents", Vec::new()),
        ("Commands", vec![answer("Toggle Caffeine")]),
        ("Windows", Vec::new()),
        ("Apps", vec![answer("Blender")]),
    ]);

    let titles: Vec<&str> = empty.sections.iter().map(|section| section.title).collect();
    assert_eq!(titles, ["Commands", "Apps"]);
    assert_eq!(empty.sections[1].at, 1);
}

// a heading takes its own place above the answers it names, so the rows below keep their place
// and the answers' rows are the ones the selection moves over
#[test]
fn a_heading_offsets_the_rows_below_it() {
    let found = gathered([
        ("Recents", vec![answer("Files")]),
        ("Commands", vec![answer("Toggle Caffeine")]),
        ("Windows", Vec::new()),
        ("Apps", vec![answer("Blender")]),
    ]);
    let layout = found.layout();

    // heading, Recents' answer, heading, Commands' answer, heading, Apps' answer
    assert_eq!(layout.rows.len(), 6);
    assert_eq!(layout.answers.len(), 3);
    assert!(layout.answers[0] < layout.answers[1]);
    assert!(layout.answers[1] < layout.answers[2]);
    assert_eq!(
        layout.answers[1] - layout.answers[0],
        ROW + ROW_GAP + HEADER + ROW_GAP
    );
    assert_eq!(
        layout.answers[0],
        layout.rows[0].1 + HEADER + ROW_GAP,
        "the first answer sits under its heading"
    );

    // a ranked query, with no headings, keeps its rows in single steps
    let ranked = Layout::plain(3);
    assert_eq!(ranked.rows.len(), 3);
    assert_eq!(ranked.answers[1] - ranked.answers[0], ROW + ROW_GAP);
}

// scrolling moves the selection over answers only, never onto a heading
#[test]
fn the_selection_moves_over_answers_only() {
    let found = gathered([
        ("Recents", vec![answer("Files")]),
        ("Commands", vec![answer("Toggle Caffeine")]),
        ("Windows", Vec::new()),
        ("Apps", vec![answer("Blender")]),
    ]);
    let layout = found.layout();

    let mut search = Search::default();
    for _ in 0..10 {
        search = search.step(Key::Down, &layout).unwrap().0;
    }
    assert_eq!(search.selected, 2, "the last answer, not a heading");

    for _ in 0..10 {
        search = search.step(Key::Up, &layout).unwrap().0;
    }
    assert_eq!(search.selected, 0);
}

// a typed query goes back to the ranking, and only then asks the providers for one: the
// sections' closure panics if it is reached
#[test]
fn typing_a_character_lists_the_ranking_again() {
    let sections = || panic!("a typed query must not build the empty query's sections");
    let ranked = || Found::ranked(vec![answer("Files")]);

    assert_eq!(grouped("f", sections, ranked).sections, []);
    assert_eq!(
        grouped("    ", Found::default, ranked).answers,
        Vec::new(),
        "a query of spaces is nothing typed"
    );
}

// the web stands in for the ranking only when the ranking found nothing, so it never outranks
// an answer and a provider never offers it
#[test]
fn the_web_is_offered_only_when_nothing_answers() {
    let files = vec![answer("Files")];

    assert_eq!(
        offered("nothing matches this", files.clone(), true, || true),
        files
    );

    let web = offered("nothing matches this", Vec::new(), true, || true);
    assert_eq!(web.len(), 2, "the search and the address");
    assert!(
        web.iter()
            .all(|answer| matches!(answer.action, Action::Browse(_)))
    );

    // a query no web row is offered for is still nothing at all
    assert_eq!(offered("x", Vec::new(), true, || true), Vec::new());

    // without the opener there is no row to press, and the state under the field says why
    assert_eq!(
        offered("nothing matches this", Vec::new(), true, || false),
        Vec::new()
    );

    // an app may still be the answer until the apps are read, so nothing is sent meanwhile
    assert_eq!(
        offered("nothing matches this", Vec::new(), false, || true),
        Vec::new(),
        "the web waits for the desktop scan"
    );
}

// a filler is offered for any text but fits none of it, so it does not stand in for an answer:
// the web's rows still follow it, while a real fit keeps them away as before
#[test]
fn a_filler_row_does_not_keep_the_web_away() {
    let quicklinks = [Quicklink {
        title: String::from("Look up"),
        target: quicklinks::Target::Argv(vec![String::from("lookup")]),
        passes_query: true,
    }];
    let provider = Quicklinks(&quicklinks);
    let ranked = provider::ranked(&[&provider], "https://example.com");

    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].fit, Fit::Anywhere);
    assert!(ranked[0].filler);

    let web = offered("https://example.com", ranked, true, || true);
    assert_eq!(web.len(), 3, "the passing row and the web's two");
    assert!(matches!(web[0].action, Action::Quicklink(_)));
    assert!(
        web[1..]
            .iter()
            .all(|answer| matches!(answer.action, Action::Browse(_)))
    );

    // a prefix app match is a real answer, so no web row joins it
    let apps = [app("files")];
    let provider = AppsProvider(&apps);
    let ranked = provider::ranked(&[&provider], "files");

    assert!(ranked.iter().all(|answer| answer.fit == Fit::Prefix));
    assert!(!ranked.iter().any(|answer| answer.filler));
    assert_eq!(
        offered("files", ranked.clone(), true, || true),
        ranked,
        "a fit keeps the web away"
    );
}

#[test]
fn a_typo_app_match_ranks_before_a_filler_quicklink() {
    let apps = [App {
        name: String::from("Firefox"),
        ..app("firefox")
    }];
    let quicklinks = [Quicklink {
        title: String::from("Look up"),
        target: quicklinks::Target::Argv(vec![String::from("lookup")]),
        passes_query: true,
    }];
    let apps_provider = AppsProvider(&apps);
    let quicklinks_provider = Quicklinks(&quicklinks);

    let mut ranked = provider::ranked(&[&apps_provider, &quicklinks_provider], "fierfox");
    assert_eq!(ranked.len(), 2);
    assert_eq!(ranked[0].fit, Fit::Typo);
    assert!(!ranked[0].filler);
    assert!(ranked[1].filler);
    assert!(matches!(ranked[0].action, Action::Launch(_, _)));
    assert!(matches!(ranked[1].action, Action::Quicklink(_)));

    let usage = sources::recents::Usage::default();
    learned_first(&mut ranked, "fierfox", crate::clock::unix_seconds(), &usage);
    assert_eq!(ranked[0].fit, Fit::Typo);
    assert!(!ranked[0].filler);
    assert!(ranked[1].filler);
}

// only the key that typed a lone prefix hands off, and only while its Module is on: a pasted
// prefix, or one a deletion leaves as the whole query, stays an ordinary search, and a dmenu's
// visit keeps its stdin lines the only provider
#[test]
fn only_a_typed_lone_prefix_hands_off() {
    let on = Destinations {
        wallpapers: true,
        emoji: true,
        clipboard: true,
        files: true,
        ..Destinations::default()
    };
    let off = Destinations::default();

    assert_eq!(
        hands_off(0, Key::Character('@'), "@", &on),
        Some(Destination::Wallpapers)
    );
    assert_eq!(
        hands_off(0, Key::Character(':'), ":", &on),
        Some(Destination::Emoji)
    );
    assert_eq!(
        hands_off(0, Key::Character('>'), ">", &on),
        Some(Destination::Clipboard)
    );
    assert_eq!(
        hands_off(0, Key::Character('~'), "~", &on),
        Some(Destination::Files)
    );

    // a key that types nothing leaves the same query without handing off
    assert_eq!(hands_off(0, Key::Backspace, "@", &on), None);
    assert_eq!(hands_off(0, Key::Home, ":", &on), None);
    assert_eq!(hands_off(0, Key::Delete, ">", &on), None);
    assert_eq!(hands_off(0, Key::Delete, "~", &on), None);

    // a longer query, or one the prefix was typed into, is an ordinary search
    assert_eq!(hands_off(0, Key::Character('f'), "@f", &on), None);
    assert_eq!(hands_off(0, Key::Character('@'), "@bar", &on), None);
    assert_eq!(hands_off(0, Key::Character('~'), "~/", &on), None);

    // with the Module off the character stays an ordinary search
    assert_eq!(hands_off(0, Key::Character('@'), "@", &off), None);
    assert_eq!(hands_off(0, Key::Character(':'), ":", &off), None);
    assert_eq!(hands_off(0, Key::Character('~'), "~", &off), None);

    // a dmenu's visit answers from its stdin lines alone. This test writes the global
    // `Choosing`, and `found` branches on `choose::of(visit)`, so the visit must not collide
    // with any other test's `found`/`surface` visit (`the_ranking_follows_its_inputs` uses 7);
    // `u64::MAX` is taken by nothing, so a leftover global cannot rerank another test's visit.
    store(Choosing::showing(u64::MAX, &["one"]));
    assert_eq!(hands_off(u64::MAX, Key::Character('@'), "@", &on), None);
    assert!(
        Search::begin(u64::MAX)
            .step(Key::Shortcut('s'), &one())
            .is_none()
    );
    store(Choosing::default());
}

#[test]
fn exact_session_actions_lead_apps_and_the_menu() {
    use crate::cli::{self, Call};
    use crate::sources::session::Request;

    let menu = Destinations {
        session: true,
        ..Default::default()
    };
    let actions = Commands {
        session: true,
        lock: true,
        ..Default::default()
    };
    for (names, expected) in [
        (
            &["reboot", "restart", "REBOOT"][..],
            Call::Session(Request::Reboot { now: false }),
        ),
        (
            &["shutdown", "poweroff", "power off", "shut down"],
            Call::Session(Request::PowerOff { now: false }),
        ),
        (
            &["logout", "log out", "sign out"],
            Call::Session(Request::LogOut { now: false }),
        ),
        (&["sleep", "suspend"], Call::Session(Request::Sleep)),
        (&["lock"], Call::Lock),
    ] {
        for &name in names {
            let apps = [named(name, "")];
            let ranked = provider::ranked(&[&AppsProvider(&apps), &menu, &actions], name);
            let Action::Run(verb) = ranked[0].action else {
                panic!("{name}: {ranked:?}")
            };
            assert!(
                ranked
                    .iter()
                    .any(|row| matches!(row.action, Action::Launch(..)))
            );
            assert_eq!(actions.find_any(name)[0].action, Action::Run(verb));
            assert!(!commands::denied(verb));
            assert_eq!(cli::parse(verb).unwrap().1, expected, "{name}");
        }
    }
    for query in ["session", "power"] {
        let ranked = provider::ranked(&[&menu, &actions], query);
        assert_eq!(ranked[0].action, Action::Open(Destination::Session));
    }
    assert!(commands(false, Rec::Idle).find("reboot").is_empty());
}

// `?` lists commands from one letter, which an ordinary query never does
#[test]
fn question_mark_lists_commands_from_one_letter() {
    let commands = Commands {
        caffeine: true,
        ..Commands::default()
    };

    assert!(
        commands
            .find_any("c")
            .iter()
            .any(|answer| answer.title == "Toggle Caffeine"),
        "{:?}",
        commands.find_any("c")
    );

    // the same one-letter query finds nothing through `find`, which keeps FROM = 2
    assert!(commands.find("c").is_empty());

    // a command whose Module is off is never listed
    assert!(commands.find_any("w").is_empty());
}

#[test]
fn snapped_room_fits_exact_integer_rows_and_keeps_reveal_aligned() {
    let step = ROW + ROW_GAP;

    // default largest body (400px) leaves 297px raw room, snapping cleanly to 6 full rows
    let default_avail = geometry::DEFAULT_LARGEST.height - 2.0 * INSET - HEADER_CHROME;
    let default_room = snapped_room(default_avail, ROW);
    assert!(default_room <= default_avail);
    assert_eq!(default_room, 6.0 * ROW + 5.0 * ROW_GAP);
    // 7th row starts strictly past the snapped viewport so it is never clipped mid-row
    assert!(6.0 * step >= default_room);

    // minimum largest body (CALENDAR = 330px) fits exactly `ROWS` (5) full rows
    let least_room = snapped_room(LEAST_LIST, ROW);
    assert!(least_room <= LEAST_LIST);
    assert_eq!(least_room, ROWS as f32 * ROW + (ROWS - 1) as f32 * ROW_GAP);

    // keyboard reveal stays aligned to whole-row steps with `room()`
    let view_room = room();
    let visible = ((view_room + ROW_GAP + 1e-3) / step).floor() as usize;
    assert_eq!(
        view_room,
        visible as f32 * ROW + (visible - 1) as f32 * ROW_GAP
    );
    let layout = Layout::plain(visible + 3);
    let scrolled = layout.reveal(0.0, visible);
    assert!((scrolled - step).abs() < 1e-4);
    assert_eq!(layout.whole(scrolled), (1, visible));
}
