use super::*;
use crate::sources::{compositor::Compositor, desktop::fixture};

fn entries(name: &str) -> Vec<desktop::Entry> {
    let dir = fixture::temp(name);
    fixture::write(
        &dir,
        "foot.desktop",
        &format!("{}Terminal\nExec=foot\n", fixture::APP),
    );
    let entries = desktop::scan(std::slice::from_ref(&dir));
    std::fs::remove_dir_all(dir).unwrap();
    entries
}

fn desktop() -> Desktop {
    Desktop {
        backend: Compositor::Niri,
        workspaces: vec![
            json!({"id":9,"idx":1,"output":"DP-1"}),
            json!({"id":8,"idx":2,"output":"DP-1"}),
        ],
        windows: vec![json!({"id":1,"workspace_id":9,"app_id":"foot","title":"private"})],
    }
}

#[test]
fn template_previews_then_launches_and_places_a_new_window_in_another_session() {
    let entries = entries("template-restore");
    let template = capture_with(&desktop(), &["foot.desktop"], &entries).unwrap();
    assert_eq!(
        template,
        json!({"version":1,"apps":[{"desktop":"foot.desktop","output":"DP-1","index":1}]})
    );
    let live = || {
        let mut d = desktop();
        d.workspaces[0]["id"] = json!(30);
        d.windows.clear();
        d
    };
    let empty = live();
    let preview = execute(
        plan(&empty, &template, &entries).unwrap(),
        true,
        || panic!(),
        |_| panic!(),
        |_| panic!(),
    )
    .unwrap();
    assert_eq!(preview, "launch foot.desktop to \"DP-1\" workspace 30\n");
    let mut after = live();
    after
        .windows
        .push(json!({"id":42,"workspace_id":8,"app_id":"foot"}));
    let mut replies = [live(), after].into_iter();
    let mut launches = 0;
    let mut moved = Vec::new();
    execute(
        plan(&empty, &template, &entries).unwrap(),
        false,
        || Ok(replies.next().unwrap()),
        |_| {
            launches += 1;
            Ok(())
        },
        |s| {
            moved.push((
                s.placement["window"].clone(),
                s.placement["workspace"].clone(),
            ));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(launches, 1);
    assert_eq!(moved, [(json!(42), json!(30))]);
    let error = execute(
        plan(&empty, &template, &entries).unwrap(),
        false,
        || Ok(live()),
        |_| Err("denied".into()),
        |_| panic!(),
    )
    .unwrap_err();
    assert!(error.contains("foot.desktop: denied"));
}

#[test]
fn template_reuses_one_window_and_rejects_ambiguous_or_unsafe_input() {
    let entries = entries("template-validation");
    let mut live = desktop();
    let template = capture_with(&live, &["foot.desktop"], &entries).unwrap();
    let report = execute(
        plan(&live, &template, &entries).unwrap(),
        false,
        || panic!(),
        |_| panic!(),
        |_| panic!(),
    )
    .unwrap();
    assert!(report.starts_with("keep "));
    for bad in [
        "foot",
        "../foot.desktop",
        "-x.desktop",
        "foot;id.desktop",
        "a b.desktop",
        ".desktop",
    ] {
        assert!(app_id(bad).is_err());
    }
    assert!(plan(&live, &template, &[]).is_err());
    assert!(capture_with(&live, &["foot.desktop", "foot.desktop"], &entries).is_err());
    for (key, value) in [
        ("command", json!("forbidden")),
        ("output", json!("missing")),
        ("index", json!(0)),
    ] {
        let mut bad = template.clone();
        bad["apps"][0][key] = value;
        assert!(plan(&live, &bad, &entries).is_err());
    }
    live.windows
        .push(json!({"id":2,"workspace_id":8,"app_id":"foot"}));
    assert!(plan(&live, &template, &entries).is_err());
}
