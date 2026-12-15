use std::fs::Permissions;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

use super::config_ini::{backdrop_ok, conf_user, preserve_user_settings, user_ini};
use super::overlay::{
    beside, copy_own, farm, installed_greeter_version, legacy_settings, make_data, plan,
    target_qt_version,
};
use super::status::{diagnose, reads, stale, stderr_line};
use super::*;

const REAL: &str = "/usr/local/share/kanade-sddm";

// the same cases as the theme's harness (`dist/sddm/preview/harness.qml`, "bg-" scenarios)
#[test]
fn a_backdrop_is_only_read_from_the_overlay() {
    let path = |rest: &str| format!("{REAL}/{rest}");

    for ok in ["bg/backdrop.png", "bg/a-b_c.1.webp", "x.jpg", ".png"] {
        assert!(backdrop_ok(REAL, &path(ok)), "{ok}");
    }

    for bad in [
        "bg/../backdrop.png",
        "bg//backdrop.png",
        "bg/backdrop.svg",
        "bg/back drop.png",
        "bg/backdrop.PNG",
        "bg/backdrop.png/",
        "",
        "..",
    ] {
        assert!(!backdrop_ok(REAL, &path(bad)), "{bad}");
    }

    for bad in [
        "/etc/passwd.png",
        "/usr/local/share/kanade-sddm-evil/bg/backdrop.png",
        "/usr/local/share/kanade-sddm/../../../etc/shadow.png",
        "/usr/local/share/kanade-sddm/",
        "/usr/local/share/kanade-sddm",
        "file:///usr/local/share/kanade-sddm/bg/backdrop.png",
        "usr/local/share/kanade-sddm/bg/backdrop.png",
        "data/backdrop.png",
    ] {
        assert!(!backdrop_ok(REAL, bad), "{bad}");
    }

    let long = path(&format!("{}.png", "a".repeat(120)));
    assert!(long.len() > 128 && !backdrop_ok(REAL, &long));
    let longest = path(&format!("{}.png", "a".repeat(128 - REAL.len() - 1 - 4)));
    assert!(longest.len() == 128 && backdrop_ok(REAL, &longest));
}

// `THEME` must be the built-in theme's directory whole: a part left out of it is not written by
// `copy_own` and not counted by `theme_state`, so `sync` would install a theme that fails to load
// and still call the overlay current
#[test]
fn every_part_of_the_built_in_theme_is_installed() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/dist/sddm/kanade"));
    let mut on_disk: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    let mut listed: Vec<String> = THEME.iter().map(|(name, _)| String::from(*name)).collect();

    on_disk.sort();
    listed.sort();

    assert_eq!(listed, on_disk);
}

#[test]
fn the_theme_conf_user_holds_only_values_the_theme_reads() {
    let picture = format!("/{DATA}/backdrop.png");

    let own = conf_user(REAL, "kanade", Some(&picture), None, "background").unwrap();
    assert!(own.starts_with("# Written by"));
    assert_eq!(
        own.lines().skip(1).collect::<Vec<_>>(),
        ["[General]", &format!("backdrop={picture}")]
    );

    // no picture: an empty backdrop, so a stale one in theme.conf cannot show
    let bare = conf_user(REAL, "kanade", None, None, "background").unwrap();
    assert_eq!(
        bare.lines().skip(1).collect::<Vec<_>>(),
        ["[General]", &format!("backdrop=/{DATA}/backdrop.png")]
    );

    // another theme gets the key most take a picture from, and nothing without one
    let other = conf_user(REAL, "breeze", Some(&picture), None, "background").unwrap();
    assert_eq!(
        other.lines().skip(1).collect::<Vec<_>>(),
        ["[General]", &format!("background={picture}")]
    );
    assert_eq!(
        conf_user(REAL, "breeze", None, None, "background")
            .unwrap()
            .lines()
            .skip(1)
            .collect::<Vec<_>>(),
        ["[General]"]
    );

    // the installed theme's own file stays but for the one key, wherever it sits
    let installed = "[Colors]\nbackground=keep\n\n[General]\nbackground=/usr/share/x.png\nfont=Fira\n\n[Other]\nx=1\n";
    let merged = conf_user(
        REAL,
        "breeze",
        Some(&picture),
        Some(installed),
        "background",
    )
    .unwrap();
    assert_eq!(
        merged.lines().skip(1).collect::<Vec<_>>(),
        [
            "[Colors]",
            "background=keep",
            "",
            "[General]",
            "font=Fira",
            &format!("background={picture}"),
            "",
            "[Other]",
            "x=1"
        ]
    );
    assert_eq!(user_ini(installed), installed);
    // a line that is none of those goes, and the settings around it stay
    assert_eq!(
        user_ini("[General]\nfont=Fira\nnot a setting\nshade=1\n"),
        "[General]\nfont=Fira\nshade=1\n"
    );
    // over the limit, whole lines are kept up to it rather than the file going whole
    let long = format!("[General]\nfont={}\n", "a".repeat(70 << 10));
    let kept = user_ini(&long);
    assert!(kept.len() <= 64 << 10 && kept == "[General]\n", "{kept:?}");

    // a value that could add a line or that the theme would refuse is not written
    for (theme, picture) in [
        ("kanade", Some("/etc/passwd.png")),
        ("kanade", Some(format!("{picture}\nshade=1").as_str())),
        ("../x", None),
        ("a\nb", None),
        ("", None),
    ] {
        assert!(conf_user(REAL, theme, picture, None, "background").is_err());
    }
}

// the trap: a user's own `theme.conf` in /etc/sddm.conf.d sorts after `10-` but before `zz-`
#[test]
fn the_file_read_last_decides_which_theme_sddm_reads() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-reads-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dir = root.join("etc/sddm.conf.d");
    fs::create_dir_all(&dir).unwrap();
    let w = Where::under(root.clone());
    let prefix = w.text().unwrap();
    let ours = format!("[Theme]\nThemeDir={prefix}/themes\nCurrent=kanade\n");

    fs::write(dir.join("theme.conf"), "[Theme]\nCurrent=ninesols\n").unwrap();
    fs::write(dir.join(CONF), &ours).unwrap();
    assert_eq!(reads(&w, &prefix, "kanade"), Ok(()));

    // sorting after ours, a file wins, and is named
    fs::write(dir.join("zzz-late.conf"), "[Theme]\nCurrent=ninesols\n").unwrap();
    let (why, _) = reads(&w, &prefix, "kanade").unwrap_err();
    assert!(
        why.len() == 1 && why[0].contains("zzz-late.conf"),
        "{why:?}"
    );

    // and /etc/sddm.conf is read after every file of the directory
    fs::remove_file(dir.join("zzz-late.conf")).unwrap();
    fs::write(
        root.join("etc/sddm.conf"),
        "[Theme]\nThemeDir=/usr/share/sddm/themes\n",
    )
    .unwrap();
    let (why, _) = reads(&w, &prefix, "kanade").unwrap_err();
    assert!(
        why.len() == 1 && why[0].contains("etc/sddm.conf,"),
        "{why:?}"
    );

    fs::remove_dir_all(&root).unwrap();
}

// the doctor is silent before an overlay exists; afterward it warns if SDDM cannot read it
// or does not read the overlay.
#[test]
fn the_doctor_warns_of_an_overlay_sddm_cannot_use() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-doctor-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    let config = Config::default();

    let before = diagnose(&w, &config);
    assert_eq!(before.len(), 1);
    assert!(before[0].ok, "{}", before[0].text);

    fs::create_dir_all(w.prefix()).unwrap();
    fs::set_permissions(w.prefix(), Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(w.prefix().join("themes")).unwrap();
    fs::set_permissions(w.prefix().join("themes"), Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(w.overlay(OWN)).unwrap();
    fs::set_permissions(w.overlay(OWN), Permissions::from_mode(0o755)).unwrap();
    fs::write(w.overlay(OWN).join("Main.qml"), "").unwrap();
    fs::set_permissions(
        w.overlay(OWN).join("Main.qml"),
        Permissions::from_mode(0o600),
    )
    .unwrap();

    let found = diagnose(&w, &config);
    let warned: Vec<&str> = found
        .iter()
        .filter(|finding| !finding.ok)
        .map(|finding| finding.text.as_str())
        .collect();
    assert!(
        warned
            .iter()
            .any(|text| text.contains("not safely installed")),
        "{warned:?}"
    );

    // a prefix others can write is refused outright, as the writers refuse it
    fs::set_permissions(w.prefix(), Permissions::from_mode(0o777)).unwrap();
    let found = diagnose(&w, &config);
    assert!(
        found
            .iter()
            .any(|finding| { !finding.ok && finding.text.contains("not safely installed") })
    );

    fs::set_permissions(w.prefix(), Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(root).unwrap();
}

// what is printed is in an order that cannot leave SDDM on a theme that is not there: the
// overlay, then the sync that makes the theme, then the conf that names it, which also checks
// for the theme itself
#[test]
fn the_conf_step_comes_after_the_sync_and_guards_itself() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-order-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    let config = Config::default();
    let conf = |step: &Step| matches!(step, Step::Root(c) if c.contains(CONF));
    let shape = |status: &Status| -> Vec<&'static str> {
        status
            .steps
            .iter()
            .map(|step| match step {
                Step::Root(c) if c.contains(CONF) => "conf",
                Step::Root(_) => "prefix",
                Step::Sync => "sync",
            })
            .collect()
    };

    // nothing made
    let status = gather(&w, &config).unwrap();
    assert_eq!(shape(&status), ["prefix", "prefix", "sync", "conf"]);
    let guarded = status
        .steps
        .iter()
        .find(|step| conf(step))
        .unwrap()
        .command();
    assert!(
        guarded.starts_with(&format!(
            "test -f {}/themes/kanade/metadata.desktop && printf",
            w.text().unwrap()
        )),
        "{guarded}"
    );

    // made, not synced
    fs::create_dir_all(w.prefix()).unwrap();
    fs::set_permissions(w.prefix(), Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(w.prefix().join("themes")).unwrap();
    fs::set_permissions(w.prefix().join("themes"), Permissions::from_mode(0o755)).unwrap();
    install_own(&w).unwrap();
    let config = Config {
        sddm_background: SddmBackground::None,
        ..config
    };
    assert_eq!(
        shape(&gather(&w, &config).unwrap()),
        ["prefix", "sync", "conf"]
    );

    // synced
    apply(&w, &config, |_| None, || (16, 16)).unwrap();
    assert_eq!(shape(&gather(&w, &config).unwrap()), ["conf"]);

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn wallpaper_sync_without_a_wallpaper_keeps_the_theme_enabled_without_a_picture() {
    let root =
        std::env::temp_dir().join(format!("kanade-sddm-no-wallpaper-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    fs::create_dir_all(w.prefix()).unwrap();
    fs::set_permissions(w.prefix(), Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(w.prefix().join("themes")).unwrap();
    fs::set_permissions(w.prefix().join("themes"), Permissions::from_mode(0o755)).unwrap();
    install_own(&w).unwrap();
    let config = Config::default();

    let result = apply(&w, &config, |_| None, || (16, 16)).unwrap();
    assert!(result.contains("picture: none"), "{result}");
    assert!(!w.picture().exists());
    assert!(
        fs::read_to_string(w.overlay(OWN).join(USER))
            .unwrap()
            .contains(&format!("backdrop=/{DATA}/backdrop.png"))
    );
    fs::create_dir_all(w.ours().parent().unwrap()).unwrap();
    fs::write(
        w.ours(),
        format!(
            "[Theme]\nThemeDir={}/themes\nCurrent=kanade\n",
            w.text().unwrap()
        ),
    )
    .unwrap();
    assert!(pointing(&w, OWN).unwrap().contains("enabled"));

    let explicit_path = Config {
        sddm_background: SddmBackground::Path,
        ..config
    };
    assert!(
        apply(&w, &explicit_path, |_| None, || (16, 16))
            .unwrap_err()
            .contains("background_path is not set")
    );

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn repair_an_active_overlay_without_trusting_legacy_files() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-repair-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    let config = Config {
        sddm_background: SddmBackground::None,
        ..Config::default()
    };
    make_dir(w.ours().parent().unwrap()).unwrap();
    fs::write(
        w.ours(),
        format!(
            "[Theme]\nThemeDir={}/themes\nCurrent=kanade\n",
            w.text().unwrap()
        ),
    )
    .unwrap();
    assert!(stale(&w, &config).is_some());
    assert!(!diagnose(&w, &config)[0].ok);
    make_dir(&w.overlay(OWN)).unwrap();
    fs::set_permissions(w.prefix(), Permissions::from_mode(0o777)).unwrap();
    let status = gather(&w, &config).unwrap();
    assert!(status.enabled && !status.ready);
    assert_eq!(
        status.steps,
        [
            Step::Root("kanade sddm setup".into()),
            Step::Root(make_data(&w)),
            Step::Sync
        ]
    );
    assert!(make_data(&w).ends_with(w.data().to_str().unwrap()));
    assert!(!make_data(&w).contains("-o root"));
    let detail = diagnose(&w, &config)[0].detail.join("\n");
    assert!(detail.contains(status.then().trim()));
    install_own(&w).unwrap();
    assert!(beside(&w.prefix(), ".legacy").is_dir());
    assert_eq!(
        gather(&w, &config).unwrap().steps,
        [Step::Root(make_data(&w)), Step::Sync]
    );
    make_dir(&w.data()).unwrap();
    fs::write(w.overlay(OWN).join("Main.qml"), "obsolete").unwrap();
    assert!(
        apply(&w, &config, |_| None, || (16, 16))
            .unwrap_err()
            .contains("kanade sddm setup")
    );
    install_own(&w).unwrap();
    apply(&w, &config, |_| None, || (16, 16)).unwrap();
    assert!(gather(&w, &config).unwrap().ready);
    assert!(diagnose(&w, &config).iter().all(|finding| finding.ok));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn data_repairs_do_not_reinstall_a_current_theme() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-data-repair-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    install_own(&w).unwrap();
    make_dir(w.ours().parent().unwrap()).unwrap();
    fs::write(
        w.ours(),
        format!(
            "[Theme]\nThemeDir={}/themes\nCurrent=kanade\n",
            w.text().unwrap()
        ),
    )
    .unwrap();
    let config = Config {
        sddm_background: SddmBackground::None,
        ..Config::default()
    };
    assert!(stale(&w, &config).unwrap().contains("backdrop"));
    make_dir(&w.data()).unwrap();
    fs::set_permissions(w.data(), Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        gather(&w, &config).unwrap().steps,
        [Step::Root(make_data(&w)), Step::Sync]
    );
    fs::set_permissions(w.data(), Permissions::from_mode(0o755)).unwrap();
    fs::write(w.picture(), b"old").unwrap();
    assert_eq!(gather(&w, &config).unwrap().steps, [Step::Sync]);
    assert!(!diagnose(&w, &config)[0].ok);
    apply(&w, &config, |_| None, || (16, 16)).unwrap();
    assert!(gather(&w, &config).unwrap().ready);
    let explicit = Config {
        sddm_background: SddmBackground::Path,
        ..config.clone()
    };
    assert_eq!(gather(&w, &explicit).unwrap().steps, [Step::Sync]);
    symlink(w.ours(), w.picture()).unwrap();
    let status = gather(&w, &config).unwrap();
    assert!(status.blocked && !status.ready && status.steps.is_empty());
    assert!(status.render().contains("symbolic link"));
    assert!(apply(&w, &config, |_| None, || (16, 16)).is_err());
    assert!(w.ours().is_file());
    fs::remove_dir_all(root).unwrap();
}

// SDDM pointed at the overlay with the theme gone is said at start, with the way out
#[test]
fn a_stale_overlay_that_sddm_reads_is_said() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-stale-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    let config = Config::default();

    fs::create_dir_all(w.prefix()).unwrap();
    fs::set_permissions(w.prefix(), Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(w.prefix().join("themes")).unwrap();
    fs::set_permissions(w.prefix().join("themes"), Permissions::from_mode(0o755)).unwrap();
    install_own(&w).unwrap();
    let config = Config {
        sddm_background: SddmBackground::None,
        ..config
    };
    apply(&w, &config, |_| None, || (16, 16)).unwrap();

    // SDDM does not read the overlay: nothing to say of a stale one
    assert_eq!(stale(&w, &config), None);

    let ours = w.ours();
    fs::create_dir_all(ours.parent().unwrap()).unwrap();
    fs::write(
        &ours,
        format!(
            "[Theme]\nThemeDir={}/themes\nCurrent=kanade\n",
            w.text().unwrap()
        ),
    )
    .unwrap();
    assert_eq!(stale(&w, &config), None, "current");

    fs::remove_file(w.overlay(OWN).join("Main.qml")).unwrap();
    let note = stale(&w, &config).unwrap();
    assert!(
        note.contains("kanade sddm sync") && note.contains("mv -n /etc/sddm.conf.d/zz-kanade.conf"),
        "{note}"
    );

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn sync_never_changes_permissions_on_unrelated_files() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-modes-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    install_own(&w).unwrap();
    make_dir(&w.data()).unwrap();
    let private = w.data().join("private");
    fs::write(&private, "private").unwrap();
    fs::set_permissions(&private, Permissions::from_mode(0o600)).unwrap();
    let config = Config {
        sddm_background: SddmBackground::None,
        ..Config::default()
    };
    apply(&w, &config, |_| None, || (16, 16)).unwrap();
    assert_eq!(fs::metadata(private).unwrap().mode() & 0o777, 0o600);
    fs::remove_dir_all(root).unwrap();
}
// an installed theme that is a link is checked through it, and one that cannot be reached is
// an error rather than a pass; a pipe where a file should be is never read
#[test]
fn modes_follow_a_linked_theme_and_a_pipe_is_never_read() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-link-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("real")).unwrap();
    fs::write(root.join("real/Main.qml"), "").unwrap();
    fs::set_permissions(root.join("real/Main.qml"), Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(root.join("real"), Permissions::from_mode(0o755)).unwrap();
    symlink(root.join("real"), root.join("linked")).unwrap();
    symlink(root.join("nowhere"), root.join("dangling")).unwrap();

    assert_eq!(
        modes(&root.join("linked")).unwrap(),
        vec![root.join("linked/Main.qml")]
    );
    assert!(modes(&root.join("dangling")).is_err());
    assert_eq!(
        fs::metadata(root.join("real/Main.qml"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    let pipe = root.join("theme.conf.user");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &pipe,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    assert!(class::read(&pipe).is_err(), "a pipe is not a file");
    symlink("/dev/zero", root.join("zero")).unwrap();
    assert!(class::read(&root.join("zero")).is_err());

    fs::remove_dir_all(root).unwrap();
}

// a run that died between the farm's two renames leaves the overlay missing and the last working
// theme in `.old`: the next run must put that back, not sweep it away as a leftover
#[test]
fn a_farm_that_finds_no_overlay_puts_the_one_it_left_aside_back() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-farm-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();

    let overlay = root.join("themes/kanade");
    let (new, old) = (beside(&overlay, ".new"), beside(&overlay, ".old"));
    let source = root.join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("a"), "a").unwrap();
    fs::write(source.join("b"), "b").unwrap();

    // the state one interrupted run leaves: the old overlay aside, a half-built new one, no overlay
    fs::create_dir_all(&overlay).unwrap();
    fs::write(overlay.join("Main.qml"), "the last working theme").unwrap();
    fs::write(overlay.join(USER), "font=Fira\n").unwrap();
    fs::rename(&overlay, &old).unwrap();
    fs::create_dir_all(&new).unwrap();
    fs::write(new.join("half"), "").unwrap();

    // a plan that cannot be built: a link under a link is ENOTDIR, so the overlay is left unbuilt
    let unbuildable = [
        (PathBuf::from("a"), Some(source.join("a"))),
        (PathBuf::from("a/b"), Some(source.join("b"))),
    ];

    assert!(farm(&overlay, &unbuildable, "font=Fira\n").is_err());
    assert!(fs::symlink_metadata(&overlay).is_ok_and(|meta| meta.is_dir()));
    assert_eq!(
        fs::read_to_string(overlay.join("Main.qml")).unwrap(),
        "the last working theme"
    );
    assert_eq!(
        fs::read_to_string(overlay.join(USER)).unwrap(),
        "font=Fira\n"
    );
    assert!(fs::symlink_metadata(&new).is_err());
    assert!(fs::symlink_metadata(&old).is_err());

    // an overlay that is there still wins: a stale `.old` is removed, not put back
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("stale"), "").unwrap();
    let plan = [(PathBuf::from("a"), Some(source.join("a")))];

    farm(&overlay, &plan, "font=Fira\n").unwrap();
    assert!(fs::symlink_metadata(&old).is_err());
    assert!(!overlay.join("stale").exists());
    assert!(overlay.join("a").exists());
    assert_eq!(
        fs::read_to_string(overlay.join(USER)).unwrap(),
        "font=Fira\n"
    );

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_farm_over_an_existing_overlay_leaves_the_new_content_with_no_leftovers() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-atomic-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();

    let overlay = root.join("themes/kanade");
    let (new, old) = (beside(&overlay, ".new"), beside(&overlay, ".old"));
    let source = root.join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("a"), "a").unwrap();
    fs::write(source.join("b"), "b").unwrap();

    // an overlay with one file
    fs::create_dir_all(&overlay).unwrap();
    fs::write(overlay.join("Main.qml"), "old").unwrap();
    fs::write(overlay.join(USER), "font=Old\n").unwrap();

    let plan = [(PathBuf::from("a"), Some(source.join("a")))];
    farm(&overlay, &plan, "font=New\n").unwrap();

    // the overlay holds the new content
    assert!(overlay.join("a").exists());
    assert_eq!(
        fs::read_to_string(overlay.join(USER)).unwrap(),
        "font=New\n"
    );
    // no .new or .old left
    assert!(fs::symlink_metadata(&new).is_err());
    assert!(fs::symlink_metadata(&old).is_err());

    fs::remove_dir_all(root).unwrap();
}

// after a successful exchange the .new path holds whatever the overlay held, which may be a
// symlink; remove_dir_all does not remove a symlink, so the removal must fall back to
// remove_file. This builds that case without live SDDM.
#[test]
fn a_farm_over_a_symlink_overlay_removes_the_stale_new_after_exchange() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-symlink-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();

    let overlay = root.join("themes/kanade");
    let new = beside(&overlay, ".new");
    let source = root.join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("a"), "a").unwrap();

    // the overlay is a symlink to a real directory (as a store-path theme might be)
    let real = root.join("real-overlay");
    fs::create_dir_all(&real).unwrap();
    fs::write(real.join("Main.qml"), "old").unwrap();
    fs::write(real.join(USER), "font=Old\n").unwrap();
    fs::create_dir_all(overlay.parent().unwrap()).unwrap();
    symlink(&real, &overlay).unwrap();

    let plan = [(PathBuf::from("a"), Some(source.join("a")))];
    farm(&overlay, &plan, "font=New\n").unwrap();

    // the overlay is now a real directory with the new content
    assert!(overlay.join("a").exists());
    assert_eq!(
        fs::read_to_string(overlay.join(USER)).unwrap(),
        "font=New\n"
    );
    // no .new left (the symlink that exchange put there was removed)
    assert!(
        fs::symlink_metadata(&new).is_err(),
        ".new was not cleaned up"
    );

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_overlay_is_readable_by_others_under_a_restrictive_umask() {
    use rustix::fs::Mode as Bits;
    use rustix::process::umask;

    const NAME: &str = "sddm::tests::the_overlay_is_readable_by_others_under_a_restrictive_umask";

    if std::env::var_os("KANADE_UMASK_CHILD").is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--test-threads=1"])
            .env("KANADE_UMASK_CHILD", "1")
            .status()
            .unwrap();

        assert!(status.success());
        return;
    }

    let root = std::env::temp_dir().join(format!("kanade-sddm-umask-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    umask(Bits::from_bits_truncate(0o077));

    let w = Where::under(root.clone());
    let bits = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;

    // setup runs under a restrictive umask and must still leave executable files readable.
    fs::create_dir_all(w.prefix()).unwrap();
    fs::set_permissions(w.prefix(), Permissions::from_mode(0o755)).unwrap();
    let themes = w.prefix().join("themes");
    fs::create_dir_all(&themes).unwrap();
    fs::set_permissions(&themes, Permissions::from_mode(0o755)).unwrap();
    install_own(&w).unwrap();
    assert_eq!(bits(&w.overlay(OWN)), 0o755);
    assert_eq!(bits(&w.overlay(OWN).join("Main.qml")), 0o644);
    assert_eq!(bits(&w.overlay(OWN).join("theme.conf")), 0o644);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn setup_preserves_unmanaged_user_settings_and_replaces_managed_values() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-preserve-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    let overlay = w.overlay(OWN);
    fs::create_dir_all(&overlay).unwrap();
    fs::set_permissions(&overlay, Permissions::from_mode(0o755)).unwrap();
    fs::write(
        overlay.join(USER),
        "font=BeforeSection\nbackdrop=/tmp/unsafe-before-section.png\n[General]\nfont=Fira\nfinish=paper\ntone=light\nBACKDROP=/tmp/unsafe.png\nshade=1\n[Other]\nbackdrop=keep-this\n",
    )
    .unwrap();
    fs::set_permissions(overlay.join(USER), Permissions::from_mode(0o644)).unwrap();
    fs::write(
        overlay.join("metadata.desktop"),
        "[SddmGreeterTheme]\nQtVersion=5\n",
    )
    .unwrap();
    fs::set_permissions(
        overlay.join("metadata.desktop"),
        Permissions::from_mode(0o644),
    )
    .unwrap();
    fs::create_dir_all(overlay.parent().unwrap()).unwrap();
    fs::set_permissions(overlay.parent().unwrap(), Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(w.prefix()).unwrap();
    fs::set_permissions(w.prefix(), Permissions::from_mode(0o755)).unwrap();

    install_own(&w).unwrap();
    let written = fs::read_to_string(overlay.join(USER)).unwrap();
    assert_eq!(preserve_user_settings(&written), written);
    assert!(written.contains("font=Fira"));
    assert!(written.contains("font=BeforeSection"));
    assert!(written.contains("finish=paper\ntone=light"));
    assert!(written.contains("[Other]\nbackdrop=keep-this"));
    assert!(!written.contains("unsafe-before-section.png"));
    assert!(!written.contains("BACKDROP=/tmp/unsafe.png"));
    assert!(!written.contains("shade=1"));
    assert!(written.ends_with(&format!("[General]\nbackdrop=/{DATA}/backdrop.png\n")));
    assert_eq!(
        qt_version_of(&fs::read_to_string(overlay.join("metadata.desktop")).unwrap()),
        Some(5)
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn root_theme_validation_checks_nested_file_modes_and_symlinks() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-tree-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let nested = root.join("nested");
    fs::create_dir_all(&nested).unwrap();
    fs::set_permissions(&root, Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&nested, Permissions::from_mode(0o755)).unwrap();
    let script = nested.join("Main.qml");
    fs::write(&script, "// theme").unwrap();
    fs::set_permissions(&script, Permissions::from_mode(0o600)).unwrap();
    assert!(root_owned_read_only(&root, &root).is_err());
    fs::set_permissions(&script, Permissions::from_mode(0o644)).unwrap();
    assert!(root_owned_read_only(&root, &root).is_ok());
    let link = nested.join("link");
    symlink(&script, &link).unwrap();
    assert!(root_owned_read_only(&root, &root).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn qt_version_parsing_and_updating() {
    let meta = "[SddmGreeterTheme]\nName=Kanade\nQtVersion=6\n";
    assert_eq!(qt_version_of(meta), Some(6));

    let updated = set_qt_version(meta, 5);
    assert_eq!(qt_version_of(&updated), Some(5));
    assert!(updated.contains("QtVersion=5"));

    let no_ver = "[SddmGreeterTheme]\nName=Kanade\n";
    assert_eq!(qt_version_of(no_ver), None);
    let added = set_qt_version(no_ver, 6);
    assert_eq!(qt_version_of(&added), Some(6));

    let meta_spaces = "[SddmGreeterTheme]\nName=Kanade\nQtVersion = 5\n";
    assert_eq!(qt_version_of(meta_spaces), Some(5));
    let updated_spaces = set_qt_version(meta_spaces, 6);
    assert_eq!(qt_version_of(&updated_spaces), Some(6));
    assert_eq!(updated_spaces.matches("QtVersion").count(), 1);
}

#[test]
fn sync_preserves_user_configured_qt5_metadata() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-qt5setup-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    let overlay = w.overlay(OWN);
    fs::create_dir_all(&overlay).unwrap();
    fs::create_dir_all(overlay.parent().unwrap()).unwrap();
    fs::set_permissions(overlay.parent().unwrap(), Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&overlay, Permissions::from_mode(0o755)).unwrap();

    let user_meta = "[SddmGreeterTheme]\nName=Kanade\nQtVersion=5\n";
    fs::write(overlay.join("metadata.desktop"), user_meta).unwrap();

    copy_own(&w, &overlay).unwrap();
    let content = fs::read_to_string(overlay.join("metadata.desktop")).unwrap();
    assert_eq!(
        qt_version_of(&content),
        Some(5),
        "preserves user-configured QtVersion=5"
    );
    fs::write(overlay.join(USER), preserve_user_settings("")).unwrap();
    assert_eq!(theme_state(&w, OWN), "current");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn greeter_version_detection_from_root() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-greeter-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let bin = root.join("usr/bin");
    fs::create_dir_all(&bin).unwrap();
    let w = Where::under(root.clone());

    let qt5_bin = bin.join("sddm-greeter");
    fs::write(&qt5_bin, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&qt5_bin, Permissions::from_mode(0o755)).unwrap();

    assert_eq!(installed_greeter_version(&w), Some(5));

    let qt6_bin = bin.join("sddm-greeter-qt6");
    fs::write(&qt6_bin, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&qt6_bin, Permissions::from_mode(0o755)).unwrap();

    assert_eq!(installed_greeter_version(&w), Some(6));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn installed_greeter_version_alternate_root_isolation() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-isolated-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let w = Where::under(root.clone());
    assert_eq!(installed_greeter_version(&w), None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn target_qt_version_recovers_to_qt6_when_greeter_upgraded() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-upgrade-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let bin = root.join("usr/bin");
    fs::create_dir_all(&bin).unwrap();
    let w = Where::under(root.clone());
    let overlay = w.overlay(OWN);
    fs::create_dir_all(&overlay).unwrap();

    // Existing overlay has QtVersion=5
    let user_meta = "[SddmGreeterTheme]\nName=Kanade\nQtVersion=5\n";
    fs::write(overlay.join("metadata.desktop"), user_meta).unwrap();

    // Greeter on system is Qt6
    let qt6_bin = bin.join("sddm-greeter-qt6");
    fs::write(&qt6_bin, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&qt6_bin, Permissions::from_mode(0o755)).unwrap();

    assert_eq!(installed_greeter_version(&w), Some(6));
    assert_eq!(target_qt_version(&w, &overlay), 6);

    let _ = fs::remove_dir_all(&root);
}

// setup writes metadata.desktop for the greeter it finds, so a Qt 5 SDDM needs no hand edit
#[test]
fn setup_writes_the_qt_version_of_the_greeter_it_finds() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-qt5find-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let bin = root.join("usr/bin");
    fs::create_dir_all(&bin).unwrap();
    let greeter = bin.join("sddm-greeter");
    fs::write(&greeter, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&greeter, Permissions::from_mode(0o755)).unwrap();
    let w = Where::under(root.clone());
    fs::create_dir_all(w.prefix()).unwrap();
    fs::set_permissions(w.prefix(), Permissions::from_mode(0o755)).unwrap();

    install_own(&w).unwrap();
    let meta = fs::read_to_string(w.overlay(OWN).join("metadata.desktop")).unwrap();
    assert_eq!(qt_version_of(&meta), Some(5), "{meta}");

    fs::remove_dir_all(root).unwrap();
}

// the theme's own files carry the data path the Rust side writes to, so the two cannot drift
#[test]
fn the_theme_names_the_data_path_the_rust_side_writes() {
    let path = format!("/{DATA}/backdrop.png");

    for (name, text) in THEME {
        if *name == "Sanitize.js" || *name == "theme.conf" {
            assert!(text.contains(&path), "{name} names {path}");
        }
    }
}

// a theme of more entries than a theme can hold is refused while it is read, not after
#[test]
fn a_directory_over_the_entry_cap_is_refused_as_it_is_read() {
    let dir = std::env::temp_dir().join(format!("kanade-sddm-many-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    for n in 0..4001 {
        fs::write(dir.join(format!("file{n}")), "").unwrap();
    }

    let error = plan(&dir).unwrap_err();
    assert!(error.contains("too large for a theme"), "{error}");

    fs::remove_dir_all(dir).unwrap();
}

// a removed installed theme is said once; its modes are not checked again as a directory gone
#[test]
fn the_doctor_does_not_check_the_modes_of_a_removed_installed_theme() {
    let root = std::env::temp_dir().join(format!("kanade-sddm-gone-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    fs::create_dir_all(w.prefix()).unwrap();
    fs::set_permissions(w.prefix(), Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(w.prefix().join("themes")).unwrap();
    fs::set_permissions(w.prefix().join("themes"), Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(w.data()).unwrap();
    fs::set_permissions(w.data(), Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(w.overlay("maya")).unwrap();
    fs::set_permissions(w.overlay("maya"), Permissions::from_mode(0o755)).unwrap();

    let config = Config {
        sddm_theme: Some(String::from("maya")),
        ..Config::default()
    };
    let found = diagnose(&w, &config);
    let said: Vec<&str> = found.iter().map(|finding| finding.text.as_str()).collect();

    assert!(
        said.iter()
            .any(|text| text.contains("installed theme cannot be read")),
        "{said:?}"
    );
    assert!(
        !said
            .iter()
            .any(|text| text.contains("modes could not be checked")),
        "{said:?}"
    );

    fs::remove_dir_all(root).unwrap();
}

// the error a theme directory or mode file named with an escape reaches stderr through: one line,
// and nothing in it moves the cursor. `fail` and the start check both go through `stderr_line`,
// so this is the whole class and not the two sites that were caught
#[test]
fn a_path_on_stderr_cannot_rewrite_the_line() {
    let said = stderr_line("/etc/sddm.conf.d/a\u{1b}[2Jb: permission denied\nsudo rm -rf ~");

    assert_eq!(
        said,
        "kanade: sddm: /etc/sddm.conf.d/a[2Jb: permission deniedsudo rm -rf ~"
    );
    assert!(!said.chars().any(char::is_control), "{said:?}");
    // the prefix is Kanade's own, outside the filter, so it is there whatever the message says
    assert_eq!(stderr_line("\u{1b}"), "kanade: sddm: ");
}

#[test]
fn migrate_legacy_prefix_moves_untrusted_tree_without_reading_symlinks() {
    let root = std::env::temp_dir().join(format!(
        "kanade-sddm-untrusted-migrate-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let w = Where::under(root.clone());
    let prefix = w.prefix();
    let overlay = w.overlay(OWN);
    fs::create_dir_all(&overlay).unwrap();

    let mut ancestor = root.clone();
    fs::set_permissions(&ancestor, Permissions::from_mode(0o755)).unwrap();
    for part in ["usr", "local", "share"] {
        ancestor.push(part);
        fs::set_permissions(&ancestor, Permissions::from_mode(0o755)).unwrap();
    }

    let secret = root.join("secret.ini");
    fs::write(&secret, "[General]\nfont=SecretFont\ntoken=do-not-leak\n").unwrap();
    fs::set_permissions(&secret, Permissions::from_mode(0o600)).unwrap();

    fs::set_permissions(&prefix, Permissions::from_mode(0o777)).unwrap();
    fs::set_permissions(&overlay, Permissions::from_mode(0o777)).unwrap();
    symlink(&secret, overlay.join(USER)).unwrap();

    assert_eq!(legacy_settings(&w, &overlay), (None, None));

    install_own(&w).unwrap();

    let legacy = beside(&prefix, ".legacy");
    assert!(legacy.is_dir());
    assert!(
        fs::symlink_metadata(legacy.join("themes/kanade").join(USER))
            .unwrap()
            .file_type()
            .is_symlink()
    );

    let installed_user = overlay.join(USER);
    let meta = fs::symlink_metadata(&installed_user).unwrap();
    assert!(!meta.file_type().is_symlink());
    assert_eq!(meta.permissions().mode() & 0o777, 0o644);
    let written = fs::read_to_string(&installed_user).unwrap();
    assert!(!written.contains("SecretFont"), "{written}");
    assert!(!written.contains("do-not-leak"), "{written}");
    assert!(!written.contains("token"), "{written}");

    fs::remove_dir_all(root).unwrap();
}
