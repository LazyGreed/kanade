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
