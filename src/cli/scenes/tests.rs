use super::*;

fn niri_desktop() -> Desktop {
    Desktop {
        backend: Compositor::Niri,
        workspaces: vec![
            json!({"id":9,"idx":1,"output":"DP-1"}),
            json!({"id":8,"idx":1,"output":"DP-2"}),
        ],
        windows: vec![
            json!({"id":1,"workspace_id":9,"app_id":"foot","title":"private"}),
            json!({"id":2,"workspace_id":8,"app_id":"foot"}),
            json!({"id":3,"workspace_id":9,"app_id":null}),
        ],
    }
}

#[test]
fn same_app_windows_keep_distinct_targets_without_titles() {
    let mut desktop = niri_desktop();
    let session = json!([1]);
    let scene = desktop.capture(&session).unwrap();
    assert!(!scene.to_string().contains("private"));
    desktop.windows.reverse();
    desktop.windows[1]["workspace_id"] = json!(9);
    desktop.workspaces[1]["idx"] = json!(2);
    let plan = desktop.plan(&scene, &session).unwrap();
    assert_eq!(plan.len(), 2);
    assert!(!plan[0].needed());
    assert!(plan[1].needed());
    assert_eq!(plan[1].placement["workspace"], 8);
    assert_eq!(plan[1].placement["output"], "DP-2");
}

#[test]
fn reject_stale_or_ambiguous_targets_before_any_move() {
    let session = json!([1]);
    let scene = niri_desktop().capture(&session).unwrap();
    assert!(niri_desktop().plan(&scene, &json!([2])).is_err());
    for change in [
        |d: &mut Desktop| d.windows[1]["app_id"] = json!("other"),
        |d: &mut Desktop| d.windows[1]["id"] = json!(42),
        |d: &mut Desktop| d.windows.push(d.windows[0].clone()),
        |d: &mut Desktop| d.workspaces[1]["output"] = json!("other"),
        |d: &mut Desktop| d.workspaces[1]["id"] = json!(99),
        |d: &mut Desktop| d.workspaces.push(json!({"id":10,"idx":1,"output":"DP-2"})),
    ] {
        let mut desktop = niri_desktop();
        change(&mut desktop);
        assert!(desktop.plan(&scene, &session).is_err());
    }
    let mut bad = scene.clone();
    bad["placements"][1] = scene["placements"][0].clone();
    assert!(niri_desktop().plan(&bad, &session).is_err());
    let mut bad = scene.clone();
    bad["placements"][0]["command"] = json!("forbidden");
    assert!(niri_desktop().plan(&bad, &session).is_err());
}

#[test]
fn preview_is_read_only_and_restore_skips_unchanged_windows() {
    let mut desktop = niri_desktop();
    let session = json!([1]);
    let scene = desktop.capture(&session).unwrap();
    desktop.windows[1]["workspace_id"] = json!(9);
    desktop
        .windows
        .push(json!({"id":4,"workspace_id":9,"app_id":"new"}));
    let steps = desktop.plan(&scene, &session).unwrap();
    let preview = apply(&steps, true, |_| panic!("preview attempted a move")).unwrap();
    assert_eq!(
        preview,
        "keep \"foot\" (1) to \"DP-1\" workspace 9\nmove \"foot\" (2) to \"DP-2\" workspace 8\n"
    );
    let mut moved = Vec::new();
    let report = apply(&steps, false, |step| {
        moved.push(step.placement["window"].clone());
        Ok(())
    })
    .unwrap();
    assert_eq!(moved, vec![json!(2)]);
    assert_eq!(report, preview.replace("move ", "moved "));
}

#[test]
fn organize_only_adds_exact_matches_with_one_destination() {
    let mut desktop = niri_desktop();
    let session = json!([1]);
    let split = desktop.capture(&session).unwrap();
    desktop.windows[1]["workspace_id"] = json!(9);
    let together = desktop.capture(&session).unwrap();
    desktop.windows.extend([
        json!({"id":4,"workspace_id":8,"app_id":"foot","title":"private"}),
        json!({"id":5,"workspace_id":8,"app_id":"Foot"}),
    ]);
    let mut steps = desktop.plan(&split, &session).unwrap();
    desktop.organize(&mut steps).unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[1].placement["workspace"], 8);

    let mut steps = desktop.plan(&together, &session).unwrap();
    desktop.organize(&mut steps).unwrap();
    assert_eq!(steps.len(), 3);
    let report = apply(&steps, true, |_| panic!("preview moved a window")).unwrap();
    assert!(report.ends_with("move \"foot\" (4) to \"DP-1\" workspace 9\n"));
    assert!(!report.contains("private"));
    let mut moved = Vec::new();
    apply(&steps, false, |step| {
        moved.push(step.placement["window"].clone());
        Ok(())
    })
    .unwrap();
    assert_eq!(moved, vec![json!(4)]);

    desktop.windows[3]["workspace_id"] = json!(99);
    let mut steps = desktop.plan(&together, &session).unwrap();
    assert!(desktop.organize(&mut steps).is_err());
}

#[test]
fn failed_restore_reports_prior_moves_and_stops() {
    let mut desktop = niri_desktop();
    desktop.windows[2]["app_id"] = json!("editor");
    let session = json!([1]);
    let scene = desktop.capture(&session).unwrap();
    for (window, workspace) in desktop.windows.iter_mut().zip([8, 9, 8]) {
        window["workspace_id"] = json!(workspace);
    }
    let steps = desktop.plan(&scene, &session).unwrap();
    let error = apply(&steps, false, |step| {
        match step.placement["window"].as_u64() {
            Some(1) => Ok(()),
            Some(2) => Err("focus changed".into()),
            _ => panic!("restore continued after failure"),
        }
    })
    .unwrap_err();
    assert!(error.starts_with("moved \"foot\" (1)"));
    assert!(error.ends_with("restore stopped at \"foot\": focus changed"));
}

#[test]
fn umbriel_checks_focus_and_destination_selector_again() {
    let mut desktop = Desktop {
        backend: Compositor::Umbriel,
        workspaces: vec![
            json!({"id":"left","index":1,"output":"A","focused":true,"focused_window":"abc"}),
            json!({"id":"right","index":1,"output":"B","focused":false}),
        ],
        windows: vec![json!({"id":"abc","app_id":"foot","workspace":"right","active":true})],
    };
    let session = json!([3]);
    let scene = desktop.capture(&session).unwrap();
    desktop.windows[0]["workspace"] = json!("left");
    let step = desktop.plan(&scene, &session).unwrap().remove(0);
    assert!(step.needed());
    desktop.confirm_focus(&step).unwrap();
    desktop.windows[0]["active"] = json!(false);
    assert!(desktop.confirm_focus(&step).is_err());
    desktop.windows[0]["active"] = json!(true);
    desktop.workspaces[0]["focused_window"] = json!("another");
    assert!(desktop.confirm_focus(&step).is_err());
    desktop.workspaces[0]["focused_window"] = json!("abc");
    desktop.workspaces[1]["index"] = json!(2);
    assert!(desktop.confirm_focus(&step).is_err());
}

#[test]
fn refuse_unsafe_names_and_bad_replies() {
    for bad in ["", "..", "x/y", "/tmp/scene", "bad\nname"] {
        assert!(path(bad).is_err());
    }
    for reply in [json!(false), json!({"err":"failed","ok":[]}), json!({})] {
        assert!(rows(reply, "ok").is_err());
    }
}
