//! A single read of the last layout, current island trajectories and recent redraw costs.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use kanade_runtime::Monitors;
use kanade_runtime::diagnostics::{self, FrameTimes};
use kanade_runtime::service::Service;
use kanade_runtime::ui::Window;
use serde_json::{Value, json};

use crate::cli::Reply;
use crate::island::service::IslandService;
use crate::{lock, motion_inspect};

pub(super) fn sample(windows: &[Window]) -> Reply {
    // The runtime can answer on a later turn than the original lock check.
    if lock::holds() {
        return Reply::Refused("the session is locked".into());
    }
    static START: OnceLock<Instant> = OnceLock::new();
    let now = Instant::now();
    let elapsed = now.duration_since(*START.get_or_init(|| now));
    let monitors = Monitors::read().all().to_vec();
    let motion = {
        let island = IslandService::read();
        monitors
            .iter()
            .map(|monitor| {
                let mut pose = motion_inspect::live_pose(&island, &monitor.name, now);
                pose["focused"] = json!(island.focused(&monitor.name));
                pose["size"] = json!([monitor.width, monitor.height]);
                pose
            })
            .collect::<Vec<_>>()
    };
    let snapshot = json!({
        "version": 1,
        "t_ns": elapsed.as_nanos() as u64,
        "windows": windows.iter().map(layout).collect::<Vec<_>>(),
        "motion": motion,
        "cpu_submission": diagnostics::snapshot().frames.map(frame_times),
    });
    Reply::Done(snapshot.to_string())
}

fn layout(window: &Window) -> Value {
    // Whitelist geometry even in content mode. A node's index is local to this sample.
    let nodes = window
        .nodes
        .iter()
        .map(|node| {
            json!({
                "parent": node.parent,
                "role": node.role.name(),
                "bounds": node.bounds,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "name": window.name,
        "size": [window.width, window.height],
        "scale": window.scale,
        "nodes": nodes,
    })
}

fn frame_times(frames: FrameTimes) -> Value {
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    json!({
        "samples": frames.samples,
        "p50_ms": ms(frames.p50),
        "p95_ms": ms(frames.p95),
        "p99_ms": ms(frames.p99),
        "max_ms": ms(frames.max),
        "over_budget": frames.misses.map(|(hz, count)| json!({"hz": hz, "count": count})),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Call;
    use crate::island::presentation::Surface;
    use crate::ui::{Request, parse};

    #[test]
    fn inspection_only_accepts_a_window_filter() {
        assert_eq!(
            parse(&["inspect", "--window", "dock"]).unwrap(),
            Call::Ui(Request::Inspect {
                window: Some("dock".into())
            })
        );
        for args in [
            &["inspect", "--timeout", "1"][..],
            &["inspect", "--window"],
            &["inspect", "press", "app"],
        ] {
            assert!(parse(args).is_err());
        }
    }

    #[test]
    fn layout_reflects_a_resize_and_scale_change() {
        let mut window = Window {
            name: "kanade".into(),
            width: 800.0,
            height: 500.0,
            scale: 1.0,
            nodes: vec![],
        };
        let before = layout(&window);
        window.width = 600.0;
        window.scale = 1.5;
        assert_eq!(before["size"], json!([800.0, 500.0]));
        assert_eq!(
            layout(&window),
            json!({"name":"kanade", "size":[600.0,500.0], "scale":1.5, "nodes":[]})
        );
    }

    #[test]
    fn live_pose_tracks_an_in_progress_expansion_without_replay_content() {
        let now = Instant::now();
        let mut island = IslandService::for_inspection(Default::default(), Default::default(), now);
        island.open("inspection", Surface::Controls, now);
        let pose =
            |ms| motion_inspect::live_pose(&island, "inspection", now + Duration::from_millis(ms));
        let moving = pose(40);
        assert_eq!(moving["presentation"], "expanded:controls");
        assert_eq!(moving["settled"], false);
        assert_ne!(moving["shape"], moving["target"]);
        assert_eq!(pose(2000)["shape"], moving["target"]);
        assert!(moving.get("content").is_none());
        assert!(moving.get("satellites").is_none());
    }

    #[test]
    fn reports_cpu_cost_in_milliseconds_and_budget_counts() {
        let times = frame_times(FrameTimes {
            samples: 100,
            p50: Duration::from_micros(1250),
            p95: Duration::from_millis(7),
            p99: Duration::from_millis(9),
            max: Duration::from_millis(20),
            misses: [(60, 1), (120, 2), (144, 6)],
        });
        assert_eq!(times["p50_ms"], 1.25);
        assert_eq!(times["max_ms"], 20.0);
        assert_eq!(times["over_budget"][1], json!({"hz":120, "count":2}));
    }
}
