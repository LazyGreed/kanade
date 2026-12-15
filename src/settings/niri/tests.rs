use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::catalog::ITEMS;
use super::state::{Flushed, unquote};
use super::worker::{Done, Read, Stamp, Watch, needs_read, read_all, stamps, unwatched};
use super::*;
use crate::niri_config::{self, Editor, Reading};

const CONFIG: &str = "layout {\n    gaps 16\n}\n";

struct Dir(PathBuf);

impl Dir {
    fn new(config: &str) -> Dir {
        static COUNT: AtomicU32 = AtomicU32::new(0);

        let dir = std::env::temp_dir().join(format!(
            "kanade-niri-page-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(dir.join("state")).unwrap();
        fs::write(dir.join("config.kdl"), config).unwrap();

        Dir(dir)
    }

    fn editor<'a>(&self, validate: niri_config::Validate<'a>) -> Editor<'a> {
        Editor {
            file: self.0.join("config.kdl"),
            state: self.0.join("state"),
            validate,
            now_ms: || 1,
        }
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// every value the page can send for an option
fn samples(item: &Item) -> Vec<Vec<(&'static str, Option<String>)>> {
    let one = |value: String| vec![vec![(item.path, Some(value))]];

    match &item.control {
        Control::Flag => one(String::from("true")),
        Control::Drawn { .. } => vec![drawn_changes(item, true), drawn_changes(item, false)],
        Control::Number(number) => [number.least, number.most]
            .into_iter()
            .flat_map(|value| one(format_number(value, number.decimals)))
            .collect(),
        Control::Choice { options, .. } => options
            .names
            .iter()
            .flat_map(|name| one(quoted(name)))
            .collect(),
        Control::Text { example } => one(quoted(example)),
    }
}

fn apply(editor: &Editor, changes: &[(&'static str, Option<String>)]) -> Result<String, String> {
    let changes: Vec<(&str, Option<&str>)> = changes
        .iter()
        .map(|(path, value)| (*path, value.as_deref()))
        .collect();

    editor.apply(&changes)
}

#[test]
fn every_option_is_a_path_the_engine_reads_and_writes() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);

    let mut seen = Vec::new();
    for item in ITEMS {
        assert!(!seen.contains(&item.path), "{} is listed twice", item.path);
        seen.push(item.path);

        for path in item.paths() {
            editor
                .read(path)
                .unwrap_or_else(|why| panic!("{path}: {why}"));
        }
        for changes in samples(item) {
            apply(&editor, &changes).unwrap_or_else(|why| panic!("{}: {why}", item.path));
        }
    }
}

// niri 26.04 itself on the default config, where it is installed: every extreme the page can
// send is a value niri takes
#[test]
fn niri_accepts_every_value_the_page_sends() {
    let default = Path::new("/usr/share/doc/niri/default-config.kdl");
    let Ok(base) = fs::read_to_string(default) else {
        return;
    };
    if Command::new("niri").arg("--version").output().is_err() {
        return;
    }

    let dir = Dir::new(&base);
    let editor = dir.editor(&niri_config::niri_validate);

    for item in ITEMS {
        for changes in samples(item) {
            apply(&editor, &changes).unwrap_or_else(|why| panic!("{}: {why}", item.path));
        }
    }
}

// whether niri 26.04 draws the option for the top-level `text`: `on` wins over `off`, and with
// neither a block of its own is a border that is on (`appearance.rs`, `layout.rs` of the tag),
// else niri's default
fn niri_draws(editor: &Editor, text: &str, item: &Item) -> bool {
    let Control::Drawn {
        on,
        off,
        default_on,
        bare_on,
    } = item.control
    else {
        panic!("{} is not drawn", item.path);
    };
    let set = |path| {
        matches!(editor.read(path).unwrap(),
            Reading::Own(shown) | Reading::Included(shown, _) if shown != "false")
    };
    let name = item.path.rsplit('.').next().unwrap();

    if set(on) {
        true
    } else if set(off) {
        false
    } else {
        default_on || (bare_on && text.contains(&format!("{name} {{")))
    }
}

// what the page shows for the option of the config as it stands
fn page_shows(editor: &Editor, item: &Item) -> Current {
    let mut state = State {
        loaded: true,
        ..State::default()
    };
    for path in item.paths() {
        state.values.insert(path, editor.read(path).unwrap());
    }
    if editor.sets_in_config(item.path).unwrap() {
        state.bare.insert(item.path);
    }

    state.current(item)
}

fn rings_turn_on_and_off(validate: niri_config::Validate) {
    for item in ITEMS
        .iter()
        .filter(|item| matches!(item.control, Control::Drawn { .. }))
    {
        let name = item.path.rsplit('.').next().unwrap();
        // a setting of its own, that niri takes there
        let other = if name == "shadow" {
            "softness 30"
        } else {
            "width 1"
        };
        let layout = |inside: &str| format!("layout {{\n    {inside}\n}}\n");
        let starts = [
            String::new(),
            layout("gaps 4"),
            layout(&format!("{name} {{\n        {other}\n    }}")),
            layout(&format!("{name} {{\n    }}")),
            layout(&format!("{name} {{\n        on\n    }}")),
            layout(&format!("{name} {{\n        off\n        {other}\n    }}")),
        ];

        for start in &starts {
            let dir = Dir::new(start);
            let editor = dir.editor(validate);

            // what a user's config already says is what the page shows
            assert_eq!(
                page_shows(&editor, item),
                Current::Flag(niri_draws(&editor, start, item)),
                "{} shown from {start:?}",
                item.path
            );

            // whatever it was, on and off in turn, twice over
            for enable in [true, false, true, false, false] {
                apply(&editor, &drawn_changes(item, enable)).unwrap();

                let text = fs::read_to_string(dir.0.join("config.kdl")).unwrap();
                assert_eq!(
                    niri_draws(&editor, &text, item),
                    enable,
                    "{} {enable} from {start:?} gave niri\n{text}",
                    item.path
                );
                assert_eq!(
                    page_shows(&editor, item),
                    Current::Flag(enable),
                    "{} {enable} from {start:?} showed\n{text}",
                    item.path
                );
            }
        }
    }
}

#[test]
fn a_ring_turns_on_and_off_as_niri_reads_it() {
    rings_turn_on_and_off(&|_: &Path| Ok(()));

    // and niri takes every file that came of it, where it is installed
    if Command::new("niri").arg("--version").output().is_ok() {
        rings_turn_on_and_off(&niri_config::niri_validate);
    }
}

// the field defect: `border { width 1 }` is a border that is on, and off was written as nothing
#[test]
fn a_border_off_is_written_as_off_and_a_bare_block_shows_on() {
    let ok = |_: &Path| Ok(());
    let border = ITEMS
        .iter()
        .find(|item| item.path == "layout.border")
        .unwrap();
    let bare = "layout {\n    border {\n        width 1\n    }\n}\n";
    let dir = Dir::new(bare);
    let editor = dir.editor(&ok);
    let file = dir.0.join("config.kdl");

    assert_eq!(page_shows(&editor, border), Current::Flag(true));

    apply(&editor, &drawn_changes(border, false)).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "layout {\n    border {\n        width 1\n        off\n    }\n}\n"
    );
    assert_eq!(page_shows(&editor, border), Current::Flag(false));

    apply(&editor, &drawn_changes(border, true)).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("on") && !text.contains("off"), "{text}");

    // Reset leaves it off, not on by a block that stays
    apply(&editor, &reset_changes(border)).unwrap();
    assert_eq!(page_shows(&editor, border), Current::Flag(false));

    // an include's bare block is not the config's: it does not turn the border on
    let dir = Dir::new("include \"mine.kdl\"\n");
    fs::write(dir.0.join("mine.kdl"), bare).unwrap();
    let editor = dir.editor(&ok);
    assert!(!editor.sets_in_config("layout.border").unwrap());
    assert_eq!(page_shows(&editor, border), Current::Flag(false));
}

// a text with a backslash and a quote is stored raw by the engine and shown back as it was typed
#[test]
fn a_text_with_a_backslash_and_a_quote_comes_back_as_typed() {
    let ok = |_: &Path| Ok(());
    let item = ITEMS
        .iter()
        .find(|item| matches!(item.control, Control::Text { .. }))
        .unwrap();

    for typed in [
        r#"C:\dir\"name""#,
        r#"say "hi"#,
        "plain",
        r##"a"#b\"##,
        "tab\there",
    ] {
        let dir = Dir::new("");
        let editor = dir.editor(&ok);
        apply(&editor, &[(item.path, Some(quoted(typed)))]).unwrap();

        let mut state = State {
            loaded: true,
            ..State::default()
        };
        state
            .values
            .insert(item.path, editor.read(item.path).unwrap());

        assert_eq!(
            state.current(item),
            Current::Text(typed.to_owned()),
            "{typed}"
        );
    }
}

#[test]
fn strings_are_read_as_kdl_v1_reads_them() {
    for (shown, text) in [
        (r#""a\nb""#, "a\nb"),
        (r#""\\ \" \/ \b \f \r \t""#, "\\ \" / \u{8} \u{c} \r \t"),
        (r#""\u{e9}\u{1F600}""#, "\u{e9}\u{1f600}"),
        (r#"r"a\b""#, "a\\b"),
        (r##"r#"say "hi""#"##, "say \"hi\""),
    ] {
        assert_eq!(unquote(shown).as_deref(), Some(text), "{shown}");
    }

    for bad in [
        r#""\q""#,
        r#""\u{110000}""#,
        r#""\u{}""#,
        r##"r#"x"##,
        "bare",
        "\"open",
    ] {
        assert_eq!(unquote(bad), None, "{bad}");
    }
}

// a node an include sets is read-only whichever of the two files has the last word
#[test]
fn a_path_an_include_sets_is_owned_by_it_even_when_the_config_has_the_last_word() {
    let mut state = State {
        loaded: true,
        ..State::default()
    };
    let item = ITEMS
        .iter()
        .find(|item| matches!(item.control, Control::Number(_)))
        .unwrap();
    state.values.insert(
        item.path,
        Reading::Overridden("4".into(), PathBuf::from("/x/mine.kdl")),
    );

    let shown = state.shown(item);
    assert!(!shown.editable);
    assert!(!shown.set);
    assert_eq!(shown.owner.as_deref(), Some("Set by mine.kdl, an include"));
}

// an include that sets none of the page's options is watched too: one that gains one later
// must be read again
#[test]
fn an_include_that_sets_nothing_is_watched_too() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new("include \"extra.kdl\"\n");
    fs::write(dir.0.join("extra.kdl"), "// nothing the page reads\n").unwrap();
    let editor = dir.editor(&ok);

    let read = read_all(&editor);
    assert!(read.unreadable.is_none(), "{:?}", read.unreadable);
    assert!(
        read.includes
            .iter()
            .any(|file| file.file_name().is_some_and(|name| name == "extra.kdl")),
        "{:?}",
        read.includes
    );

    // stamped before the options are read, so a change made in between is not lost under a
    // fresh stamp
    assert_eq!(read.include_stamps.len(), read.includes.len());

    // and the next read picks up an option the include gains
    fs::write(dir.0.join("extra.kdl"), "layout {\n    gaps 42\n}\n").unwrap();
    let read = read_all(&editor);
    assert!(
        matches!(
            read.values.get("layout.gaps"),
            Some(Reading::Included(_, file)) if file.ends_with("extra.kdl")
        ),
        "{:?}",
        read.values.get("layout.gaps")
    );
}

#[test]
fn only_the_inputs_of_rows_that_changed_are_set_again() {
    let mut state = State {
        loaded: true,
        ..State::default()
    };
    let mut was = HashMap::new();
    let keys = |state: &State| {
        ITEMS
            .iter()
            .map(|item| {
                (
                    item.path,
                    (
                        state.epoch,
                        state.input_text(item),
                        state.resets.get(item.path).copied().unwrap_or(0),
                    ),
                )
            })
            .collect::<HashMap<_, _>>()
    };
    was.extend(keys(&state));

    state.done(Done {
        row: Some("layout.gaps"),
        undo: false,
        save: false,
        outcome: Some(Ok(String::new())),
        written: true,
        after: None,
        stamp: Stamp(None),
        read: Read::default(),
    });
    state.refuse("layout.border.width", String::from("no"));

    let now = keys(&state);
    let moved: Vec<_> = now
        .iter()
        .filter(|(path, key)| was[*path] != **key)
        .map(|(path, _)| *path)
        .collect();
    assert_eq!(moved.len(), 2, "{moved:?}");
    assert!(moved.contains(&"layout.gaps") && moved.contains(&"layout.border.width"));
}

// a worker that panics never posts its Done: without this the row would say Saving... for good
#[test]
fn a_panicked_worker_releases_the_row_it_was_saving() {
    let mut state = State {
        loaded: true,
        ..State::default()
    };

    state.begin(Some("layout.gaps"));
    state.begin(None);
    assert_eq!(state.status().unwrap().0, "Undoing\u{2026}");

    state.panicked();

    assert!(!state.shown(item("layout.gaps").unwrap()).busy);
    assert!(state.status().unwrap().0.contains("stopped"));
    assert!(state.status().unwrap().1, "it warns");

    // nothing waits any more, so the next press is taken at once
    state.begin(Some("layout.gaps"));
    assert_eq!(state.status().unwrap().0, "Saving\u{2026}");
}

// a page opened before the config could be read must notice it appearing: the stamp of a file
// that is not there is none, so no comparison of stamps can tell, and the poll reads instead
#[test]
fn a_config_that_could_not_be_read_is_read_again_at_every_poll() {
    let dir = Dir::new("");
    let file = dir.0.join("config.kdl");
    fs::remove_file(&file).unwrap();

    // the read that found no config: what it watched has no stamp to differ
    let missing = Watch {
        files: unwatched(),
        seen: stamps(&unwatched()),
        unreadable: true,
        opened: true,
        ticks: 0,
    };

    assert!(needs_read(&missing), "an unreadable config is read again");
    assert!(
        !missing.files.contains(&PathBuf::new()),
        "the config's own directory is watched, not an empty path"
    );

    // once it is there and read, an unchanged file is not read again
    fs::write(&file, CONFIG).unwrap();
    let read = Watch {
        files: vec![file.clone()],
        seen: stamps(std::slice::from_ref(&file)),
        unreadable: false,
        opened: true,
        ticks: 0,
    };

    assert!(!needs_read(&read));
}

// a change made after the page's own is not the page's to undo
#[test]
fn a_change_made_after_the_pages_own_takes_its_undo_away() {
    let mut state = State {
        loaded: true,
        ..State::default()
    };

    state.begin(Some("layout.gaps"));
    state.done(Done {
        row: Some("layout.gaps"),
        undo: false,
        save: false,
        outcome: Some(Ok(String::from("layout.gaps = 12 (was 4)"))),
        written: true,
        after: Some(String::from("after")),
        stamp: Stamp(Some((1, 0, 10))),
        read: Read::default(),
    });

    assert!(state.undoable);
    assert_eq!(state.undo_after.as_deref(), Some("after"));

    // a read that finds the file as the change left it keeps the button
    state.done(Done {
        row: None,
        undo: false,
        save: false,
        outcome: None,
        written: false,
        after: None,
        stamp: Stamp(Some((1, 0, 10))),
        read: Read::default(),
    });

    assert!(state.undoable);

    // one that finds it changed, by the command line or by hand, takes it away
    state.done(Done {
        row: None,
        undo: false,
        save: false,
        outcome: None,
        written: false,
        after: None,
        stamp: Stamp(Some((2, 0, 10))),
        read: Read::default(),
    });

    assert!(!state.undoable);
    assert_eq!(state.undo_after, None);
}

#[test]
fn the_reload_niri_makes_is_said_in_the_footers_place() {
    let mut state = State {
        loaded: true,
        ..State::default()
    };

    assert_eq!(state.status(), None);

    state.reloaded(Some(true));
    assert_eq!(
        state.status().unwrap(),
        (String::from("niri reloaded the config"), false)
    );

    state.reloaded(Some(false));
    assert!(state.status().unwrap().1, "a rejection warns");

    state.reloaded(None);
    assert!(state.status().unwrap().0.contains("not reloaded"));

    // a press takes it away, and so does a new window
    state.reloaded(Some(true));
    state.begin(Some("layout.gaps"));
    assert_eq!(state.status().unwrap().0, "Saving\u{2026}");
    assert!(!state.status().unwrap().1);

    state.done(Done {
        row: Some("layout.gaps"),
        undo: false,
        save: false,
        outcome: Some(Ok(String::new())),
        written: false,
        after: None,
        stamp: Stamp(None),
        read: Read::default(),
    });
    state.reloaded(Some(true));
    state.reopen();
    assert_eq!(state.status(), None);
}

// the page as it stands after reading the file
fn loaded_state(editor: &Editor) -> State {
    let mut state = State {
        loaded: true,
        ..State::default()
    };

    for item in ITEMS {
        for path in item.paths() {
            state.values.insert(path, editor.read(path).unwrap());
        }
        if editor.sets_in_config(item.path).unwrap() {
            state.bare.insert(item.path);
        }
    }
    state.rules = editor.rules().unwrap_or_default();
    state.bindings = editor.bindings().unwrap_or_default();

    state
}

// the worker's side of a Save: what `flush` posted, applied and read back
fn save(state: &mut State, editor: &Editor) {
    let Flushed { changes, rebinds } = state.flush().unwrap();
    let wanted: Vec<(&str, Option<&str>)> = changes
        .iter()
        .map(|(path, value)| (*path, value.as_deref()))
        .collect();
    let mut said = Vec::new();

    if !wanted.is_empty() {
        said.push(editor.apply(&wanted).unwrap());
    }

    for (old, new) in rebinds {
        said.push(editor.rebind(&old, &new).unwrap());
    }

    let stamp = Stamp::of(&editor.file);

    state.done(Done {
        row: None,
        undo: false,
        save: true,
        outcome: Some(Ok(said.join("; "))),
        written: true,
        after: editor.last_change_hash().ok(),
        stamp,
        read: read_all(editor),
    });
}

// the defect this batch fixes: a row wrote the file as it was pressed
#[test]
fn a_change_is_kept_in_the_page_until_save() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);
    let file = dir.0.join("config.kdl");
    let before = fs::read(&file).unwrap();
    let mut state = loaded_state(&editor);

    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("24")))],
    );

    // nothing was written, and no backup was taken
    assert_eq!(fs::read(&file).unwrap(), before);
    assert!(
        editor.backups().starts_with("no backups"),
        "{}",
        editor.backups()
    );

    // the row says it is not saved, and shows what Save would write
    let shown = state.shown(item("layout.gaps").unwrap());
    assert!(shown.pending);
    assert_eq!(shown.current, Current::Number(24.0));
    assert!(!shown.default);
    assert_eq!(
        state.status().unwrap(),
        (String::from("1 unsaved change"), true)
    );
}

// the acceptance check: two rows, one write, one backup, one Undo
#[test]
fn save_writes_every_staged_row_in_one_change() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);
    let file = dir.0.join("config.kdl");
    let before = fs::read(&file).unwrap();
    let mut state = loaded_state(&editor);

    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("24")))],
    );
    state.stage(
        "layout.border.width",
        vec![("layout.border.width", Some(String::from("8")))],
    );
    assert_eq!(
        state.status().unwrap(),
        (String::from("2 unsaved changes"), true)
    );

    save(&mut state, &editor);

    // one backup, both values in the file, and nothing left staged
    let backups = editor.backups();
    assert_eq!(
        backups
            .lines()
            .filter(|line| !line.starts_with("orig"))
            .count(),
        1,
        "{backups}"
    );
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("gaps 24") && text.contains("width 8"),
        "{text}"
    );
    assert!(!state.has_staged());
    assert!(!state.is_saving());
    assert!(state.undoable);
    assert!(
        state.status().unwrap().0.starts_with("Saved: "),
        "{:?}",
        state.status()
    );

    // and the one Undo takes the whole change back, byte for byte
    editor
        .undo_only(state.undo_after.as_deref())
        .expect("the save is the ring's newest change");
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn discard_puts_every_row_back_to_the_file() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);
    let file = dir.0.join("config.kdl");
    let before = fs::read(&file).unwrap();
    let mut state = loaded_state(&editor);

    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("24")))],
    );
    state.stage(
        "layout.border.width",
        reset_changes(item("layout.border.width").unwrap()),
    );

    state.discard();

    assert_eq!(fs::read(&file).unwrap(), before);
    assert!(!state.has_staged());
    assert_eq!(state.status(), None);
    assert_eq!(
        state.shown(item("layout.gaps").unwrap()).current,
        Current::Number(16.0)
    );
    assert!(
        state.shown(item("layout.border.width").unwrap()).default,
        "a reset that was discarded leaves the row at niri's default"
    );

    // each row's input is set again from the file
    assert!(state.resets.get("layout.gaps").copied().unwrap_or(0) > 0);
}

#[test]
fn a_failed_save_keeps_the_staged_changes() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);
    let file = dir.0.join("config.kdl");
    let before = fs::read(&file).unwrap();
    let mut state = loaded_state(&editor);

    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("24")))],
    );
    state.flush().unwrap();

    let why =
        String::from("layout.gaps: set by mine.kdl, an include; Kanade edits only config.kdl");
    state.done(Done {
        row: None,
        undo: false,
        save: true,
        outcome: Some(Err(why.clone())),
        written: false,
        after: None,
        stamp: Stamp::of(&file),
        read: read_all(&editor),
    });

    assert!(state.has_staged(), "a failed Save keeps the change");
    assert!(state.shown(item("layout.gaps").unwrap()).pending);
    assert!(!state.is_saving());
    assert_eq!(state.status(), Some((why, true)));
    assert_eq!(fs::read(&file).unwrap(), before);
}

// a change made while the Save before it is being written is not in that write
#[test]
fn a_row_changed_while_save_is_writing_stays_staged() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);
    let file = dir.0.join("config.kdl");
    let mut state = loaded_state(&editor);

    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("24")))],
    );
    state.stage(
        "layout.border.width",
        vec![("layout.border.width", Some(String::from("8")))],
    );
    let posted = state.flush().unwrap();

    // meanwhile the border width is turned to 12; the Save in flight has 8
    state.stage(
        "layout.border.width",
        vec![("layout.border.width", Some(String::from("12")))],
    );

    let changes: Vec<(&str, Option<&str>)> = posted
        .changes
        .iter()
        .map(|(path, value)| (*path, value.as_deref()))
        .collect();
    let said = editor.apply(&changes).unwrap();
    let stamp = Stamp::of(&file);
    state.done(Done {
        row: None,
        undo: false,
        save: true,
        outcome: Some(Ok(said)),
        written: true,
        after: editor.last_change_hash().ok(),
        stamp,
        read: read_all(&editor),
    });

    // what was written is out of the page; the border width's newer change stays
    let gaps = state.shown(item("layout.gaps").unwrap());
    assert!(!gaps.pending && !gaps.writing);
    assert_eq!(gaps.current, Current::Number(24.0));

    let border = state.shown(item("layout.border.width").unwrap());
    assert!(border.pending && !border.writing);
    assert_eq!(border.current, Current::Number(12.0));
    assert!(fs::read_to_string(&file).unwrap().contains("width 8"));

    assert_eq!(
        state.status().unwrap(),
        (String::from("1 unsaved change"), true)
    );
}

// the Save in flight writes what it posted, which the file does not hold yet: a row typed
// back to its pre-Save value keeps that change rather than dropping it and snapping to what
// the Save wrote
#[test]
fn a_row_typed_back_while_save_is_writing_keeps_its_change() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);
    let file = dir.0.join("config.kdl");
    let mut state = loaded_state(&editor);

    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("24")))],
    );
    let posted = state.flush().unwrap();

    // typed back to the file's 16 while the Save of 24 is on its way
    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("16")))],
    );
    assert!(state.has_staged(), "the row is still the Save's to come");
    assert!(state.shown(item("layout.gaps").unwrap()).pending);

    let changes: Vec<(&str, Option<&str>)> = posted
        .changes
        .iter()
        .map(|(path, value)| (*path, value.as_deref()))
        .collect();
    let said = editor.apply(&changes).unwrap();
    let stamp = Stamp::of(&file);
    state.done(Done {
        row: None,
        undo: false,
        save: true,
        outcome: Some(Ok(said)),
        written: true,
        after: editor.last_change_hash().ok(),
        stamp,
        read: read_all(&editor),
    });

    // the file holds 24, the row holds what was typed after it and stays to be saved
    assert!(fs::read_to_string(&file).unwrap().contains("gaps 24"));
    let gaps = state.shown(item("layout.gaps").unwrap());
    assert_eq!(gaps.current, Current::Number(16.0));
    assert!(gaps.pending && !gaps.writing);
}

// the row's set and default follow the staged state, so a staged Reset keeps its link and a
// staged value gains one
#[test]
fn a_staged_row_shows_the_staged_set_and_default() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);
    let mut state = loaded_state(&editor);

    state.stage("layout.gaps", reset_changes(item("layout.gaps").unwrap()));
    let gaps = state.shown(item("layout.gaps").unwrap());
    assert!(!gaps.set, "a staged Reset leaves nothing to reset");
    assert!(gaps.default, "and shows niri's default again");

    state.stage(
        "layout.border.width",
        vec![("layout.border.width", Some(String::from("8")))],
    );
    let width = state.shown(item("layout.border.width").unwrap());
    assert!(width.set, "a staged value is one Reset can take away");
    assert!(!width.default);
}

// toggling a switch back before Save leaves nothing to write
#[test]
fn a_change_back_to_the_files_value_stages_nothing() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);
    let mut state = loaded_state(&editor);

    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("24")))],
    );
    assert!(state.has_staged());

    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("16")))],
    );
    assert!(!state.has_staged());
    assert!(!state.shown(item("layout.gaps").unwrap()).pending);
    assert!(state.flush().is_none());
    assert_eq!(state.status(), None);
}

#[test]
fn a_second_change_to_a_row_replaces_the_first() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);
    let mut state = loaded_state(&editor);

    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("24")))],
    );
    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("32")))],
    );

    assert_eq!(state.staged.len(), 1, "one row, one staged change");
    assert_eq!(
        state.shown(item("layout.gaps").unwrap()).current,
        Current::Number(32.0)
    );
    assert_eq!(state.flush().unwrap().changes.len(), 1);
}

// closing the window does not keep a change it never wrote
#[test]
fn a_closed_page_does_not_keep_staged_changes() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new(CONFIG);
    let editor = dir.editor(&ok);
    let mut state = loaded_state(&editor);

    state.stage(
        "layout.gaps",
        vec![("layout.gaps", Some(String::from("24")))],
    );
    state.reopen();

    assert!(!state.has_staged());
    assert_eq!(state.status(), None);
    assert_eq!(
        state.shown(item("layout.gaps").unwrap()).current,
        Current::Number(16.0)
    );
}

#[test]
fn numbers_are_written_plainly() {
    assert_eq!(format_number(0.30000000000000004, 1), "0.3");
    assert_eq!(format_number(16.0, 0), "16");
    assert_eq!(format_number(-0.04, 1), "0");
    assert_eq!(format_number(-0.5, 1), "-0.5");
    assert_eq!(format_number(0.75, 2), "0.75");
}

// the page's own rebind: staged like a row, written by Save, given back by Undo
#[test]
fn a_staged_rebind_is_written_as_one_rename_and_undo_restores_the_file() {
    let ok = |_: &Path| Ok(());
    let dir = Dir::new("binds {\n    Mod+Return { spawn \"kitty\"; }\n}\n");
    let editor = dir.editor(&ok);
    let file = dir.0.join("config.kdl");
    let before = fs::read(&file).unwrap();
    let mut state = loaded_state(&editor);

    let chords: Vec<&str> = state
        .bindings()
        .iter()
        .map(|bind| bind.chord.as_str())
        .collect();
    assert_eq!(chords, ["Mod+Return"]);

    state.stage_rebind(String::from("Mod+Return"), String::from("Mod+B"));
    assert_eq!(state.rebind_pending("Mod+Return"), Some("Mod+B"));
    assert!(state.has_staged(), "nothing is written before Save");
    assert_eq!(fs::read(&file).unwrap(), before);

    // typing the chord it has takes the staging back
    state.stage_rebind(String::from("Mod+Return"), String::from("Mod+Return"));
    assert!(!state.has_staged());
    state.stage_rebind(String::from("Mod+Return"), String::from("Mod+B"));

    save(&mut state, &editor);
    assert!(!state.has_staged(), "a written rename is no longer staged");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "binds {\n    Mod+B { spawn \"kitty\"; }\n}\n"
    );

    editor.undo_only(None).unwrap();
    assert_eq!(fs::read(&file).unwrap(), before, "byte for byte");
}

// a Save writes its renames in turn: the ones it wrote are no longer staged, the one it
// refused is, so a second Save does not rename a chord that is already gone
#[test]
fn a_failed_save_keeps_only_the_rebinds_it_did_not_write() {
    let ok = |_: &Path| Ok(());
    let dir =
        Dir::new("binds {\n    Mod+Return { spawn \"kitty\"; }\n    Mod+Q { close-window; }\n}\n");
    let editor = dir.editor(&ok);
    let file = dir.0.join("config.kdl");
    let before = fs::read(&file).unwrap();
    let mut state = loaded_state(&editor);

    state.stage_rebind(String::from("Mod+Return"), String::from("Mod+B"));
    state.stage_rebind(String::from("Mod+Q"), String::from("Mod+B"));

    let Flushed { rebinds, .. } = state.flush().unwrap();
    assert_eq!(rebinds.len(), 2);

    // the worker writes the first, then refuses the second, which the file now binds
    let said = editor.rebind(&rebinds[0].0, &rebinds[0].1).unwrap();
    let why = editor.rebind(&rebinds[1].0, &rebinds[1].1).unwrap_err();
    assert!(why.contains("Mod+B"), "{why}");
    let stamp = Stamp::of(&file);

    state.done(Done {
        row: None,
        undo: false,
        save: true,
        outcome: Some(Err(format!("{said}; {why}"))),
        written: true,
        after: editor.last_change_hash().ok(),
        stamp,
        read: read_all(&editor),
    });

    assert_eq!(
        state.staged_rebinds,
        [(String::from("Mod+Q"), String::from("Mod+B"))],
        "the written rename is gone, the refused one waits to be fixed"
    );
    assert!(state.footer.is_some());
    assert!(state.undoable, "the written rename can be undone");

    // and Undo takes that written rename back, leaving the refused one staged
    editor.undo_only(state.undo_after.as_deref()).unwrap();
    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(
        state.staged_rebinds,
        [(String::from("Mod+Q"), String::from("Mod+B"))]
    );
}
