use super::*;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};

fn desktop(label: &str) -> (PathBuf, Desktop) {
    let root = std::env::temp_dir().join(format!("kanade-snapshot-{label}-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let desktop = Desktop {
        state: root.join("state"),
        rules: root.join("config/automation"),
    };
    for dir in [&desktop.rules, &desktop.state] {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(dir)
            .unwrap();
    }
    (root, desktop)
}

#[test]
fn preview_is_read_only_and_undo_restores_missing_files_and_preserves_local_hooks() {
    let (root, d) = desktop("roundtrip");
    let settings = d.state.join(FILES[0]);
    let canvas = d.state.join(FILES[1]);
    let workflow = d.rules.join(FILES[5]);
    transfer::create(&settings, "appearance.scale=110\nhooks.lock=['secret']\ncalendar.subscriptions=['https://example.org/secret']").unwrap();
    transfer::create(&canvas, r#"{"DP-1":[true,["clock"]]}"#).unwrap();
    let rules = r#"
        # secret
        [[rule]]
        when = 'charging'
        value = ''
        action = 'saver'
        [[rule]]
        when = 'app'
        value = 'editor'
        action = ['glass', 'square', 'adaptive']
        priority = 'high' # secret
    "#;
    transfer::create(&workflow, rules).unwrap();
    d.execute("save", "work", false).unwrap();
    let dir = d.state.join("snapshots");
    let archive = dir.join("work.json");
    assert!(!fs::read_to_string(&archive).unwrap().contains("secret"));
    assert_eq!(fs::metadata(&archive).unwrap().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
    assert!(d.execute("save", "work", false).is_err());
    fs::remove_file(&canvas).unwrap();
    fs::remove_file(&workflow).unwrap();
    let old = "appearance.scale=100\nhooks.lock=['local']";
    fs::write(&settings, old).unwrap();
    let preview = d.execute("preview", "work", false).unwrap();
    assert!(preview.contains("Create desk-canvas.json") && !preview.contains("DP-1"));
    assert_eq!(fs::read_to_string(&settings).unwrap(), old);
    assert!(!canvas.exists() && !dir.join("undo-0.json").exists());
    d.execute("restore", "work", false).unwrap();
    let text = fs::read_to_string(&settings).unwrap();
    assert!(text.contains("110") && text.contains("local") && !text.contains("secret"));
    assert!(canvas.exists());
    let restored = fs::read_to_string(&workflow).unwrap();
    assert!(!restored.contains("secret"));
    assert_eq!(
        restored.parse::<toml::Table>().unwrap(),
        rules.parse::<toml::Table>().unwrap()
    );
    assert!(
        !fs::read_to_string(dir.join("undo-0.json"))
            .unwrap()
            .contains("local")
    );
    d.execute("restore", "undo-0", false).unwrap();
    assert!(!canvas.exists() && !workflow.exists());
    assert!(fs::read_to_string(settings).unwrap().contains("100"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn profile_import_only_saves_then_preview_restore_and_rollback_are_explicit() {
    let (root, d) = desktop("profile");
    let settings = d.state.join(FILES[0]);
    let dock = d.state.join(FILES[3]);
    transfer::create(&settings, "appearance.scale=110\nhooks.lock=['private']").unwrap();
    transfer::create(&dock, r#"{"icons":"circle"}"#).unwrap();
    d.execute("save", "work", false).unwrap();
    let profile = root.join("work.json");
    let file = profile.to_str().unwrap();
    d.run(&["export", "work", file]).unwrap();
    assert_eq!(fs::metadata(&profile).unwrap().mode() & 0o777, 0o600);
    assert!(!fs::read_to_string(&profile).unwrap().contains("private"));
    assert!(d.run(&["export", "work", file]).is_err());

    let local = "appearance.scale=100\nhooks.lock=['local']";
    fs::write(&settings, local).unwrap();
    fs::remove_file(&dock).unwrap();
    let imported = d.run(&["import", file, "travel"]).unwrap();
    assert!(imported.contains("snapshot preview travel"));
    assert!(d.run(&["import", file, "travel"]).is_err());
    let preview = d.run(&["preview", "travel"]).unwrap();
    assert!(
        preview.contains("Replace settings.toml") && preview.contains("Create dock-design.json")
    );
    assert!(!preview.contains("circle") && !preview.contains("local"));
    assert_eq!(fs::read_to_string(&settings).unwrap(), local);
    assert!(!dock.exists() && !d.state.join("snapshots/undo-0.json").exists());
    d.run(&["restore", "travel"]).unwrap();
    assert!(fs::read_to_string(&settings).unwrap().contains("110"));
    assert!(dock.exists());
    d.run(&["rollback", "undo-0"]).unwrap();
    let restored = fs::read_to_string(&settings).unwrap();
    assert!(restored.contains("100") && restored.contains("local"));
    assert!(!dock.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn profile_rejects_unsafe_paths_and_payloads_before_publication() {
    let (root, d) = desktop("profile-errors");
    let profile = root.join("profile.json");
    let file = profile.to_str().unwrap();
    let archive = d.state.join("snapshots/work.json");
    let mut files = Contents::default();
    files[0] = Some("hooks.lock=['secret']".into());
    save(&profile, files).unwrap();
    let error = d.run(&["import", file, "work"]).unwrap_err();
    assert!(!error.contains("secret"));
    assert!(!archive.exists());
    fs::remove_file(&profile).unwrap();
    let mut oversized = Contents::default();
    oversized[0] = Some(" ".repeat(1024 * 1024 + 1));
    save(&profile, oversized).unwrap();
    assert!(
        d.run(&["import", file, "work"])
            .unwrap_err()
            .contains("file size")
    );
    fs::remove_file(&profile).unwrap();
    save(&profile, Contents::default()).unwrap();
    assert!(d.run(&["import", file, "../work"]).is_err());
    assert!(d.run(&["import", file, "work", "--apply"]).is_err());
    let link = root.join("link.json");
    symlink(&profile, &link).unwrap();
    assert!(d.run(&["import", link.to_str().unwrap(), "work"]).is_err());
    assert!(d.profile_path("../profile.json").is_err());
    assert!(
        d.profile_path(d.state.join(FILES[0]).to_str().unwrap())
            .is_err()
    );
    fs::set_permissions(&profile, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(d.run(&["import", file, "work"]).is_err());
    fs::set_permissions(&profile, fs::Permissions::from_mode(0o600)).unwrap();
    File::options()
        .write(true)
        .open(&profile)
        .unwrap()
        .set_len(LIMIT + 1)
        .unwrap();
    assert!(
        d.run(&["import", file, "work"])
            .unwrap_err()
            .contains("too large")
    );
    assert!(!archive.exists() && !d.state.join(FILES[0]).exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn invalid_last_file_and_untrusted_inputs_never_start_restore() {
    let (root, d) = desktop("invalid");
    let dir = d.state.join("snapshots");
    let archive = dir.join("bad.json");
    let mut files = Contents::default();
    files[0] = Some("appearance.scale=110".into());
    files[5] = Some("[[rule]]\nwhen='app'\nvalue='a'\naction='secret'".into());
    save(&archive, files).unwrap();
    assert!(
        d.execute("restore", "bad", false)
            .unwrap_err()
            .contains("workflows.toml")
    );
    assert!(!d.state.join(FILES[0]).exists() && !dir.join("undo-0.json").exists());
    assert!(d.execute("save", "../bad", false).is_err());
    symlink(&archive, dir.join("link.json")).unwrap();
    assert!(open(&dir.join("link.json"), true).is_err());
    fs::set_permissions(&archive, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(open(&archive, true).is_err());
    assert!(transfer::replace_settings(None, Some("hooks.lock=['secret']")).is_err());
    assert!(
        validate::normalize(
            "contexts.toml",
            "[battery]\nprofile='work'\nat_or_below=101"
        )
        .is_none()
    );
    assert!(validate::normalize("dock-design.json", r#"{"icons":"shell"}"#).is_none());
    fs::remove_dir_all(root).unwrap();
}
