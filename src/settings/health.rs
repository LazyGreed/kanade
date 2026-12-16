//! Settings' Health page and the first-start notice: `kanade doctor`'s checks, run
//! inside the shell off the draw thread and shown read-only. Nothing here fixes anything; each
//! check says what is missing and doctor's detail lines say what to run.

use std::thread;
use std::time::Duration;

use kanade_runtime::diagnostics::{self, Snapshot};
use kanade_runtime::service::Service;

use crate::atomic::{self, Mode};
use crate::config;
use crate::doctor::{self, Check, Verdict};
use crate::sources::live;

use super::Settings;

// the page's name
pub const PAGE: &str = "health";

// how long after the start the notice waits, so the shell has taken its names and the session its
// services, and the checks do not compete with the start for the disk and the buses
const SETTLE: Duration = Duration::from_secs(30);

// the checks that warn or fail
pub fn needing(checks: &[Check]) -> usize {
    checks
        .iter()
        .filter(|check| matches!(check.verdict, Verdict::Warn | Verdict::Fail))
        .count()
}

/*
 * runs the checks on a worker, if none runs, and puts them in the Service. A failure to start one
 * is shown as a failed check rather than an empty page
 */
pub fn load() {
    let Some(generation) = Settings::write().start_health() else {
        return;
    };

    let worker = thread::Builder::new()
        .name(String::from("kanade-health"))
        .spawn(move || finish(generation, doctor::in_shell()));

    if let Err(error) = worker {
        finish(
            generation,
            vec![Check {
                verdict: Verdict::Fail,
                text: format!("could not start the checks: {error}"),
                detail: Vec::new(),
            }],
        );
    }
}

pub(crate) fn runtime_metrics() -> Vec<String> {
    metrics(diagnostics::snapshot())
}

fn metrics(snapshot: Snapshot) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(frames) = snapshot.frames {
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        lines.push(format!(
            "CPU submission time ({} redraws): p50 {:.2} ms, p95 {:.2} ms, p99 {:.2} ms, max {:.2} ms",
            frames.samples, ms(frames.p50), ms(frames.p95), ms(frames.p99), ms(frames.max)
        ));
        let budgets = frames.misses.map(|(hz, count)| format!("{hz} Hz: {count}"));
        lines.push(format!(
            "CPU submission budget misses: {}",
            budgets.join(", ")
        ));
    } else {
        lines.push(String::from("CPU submission time: no redraw samples yet"));
    }
    lines.push(format!(
        "Estimated GPU texture bytes: {} (glyph atlas: {})",
        snapshot.estimated_gpu_bytes(),
        snapshot.glyph_atlas_bytes
    ));
    for (name, cache) in [
        ("Picture cache", snapshot.pictures),
        ("Spare texture pool", snapshot.spares),
    ] {
        lines.push(format!(
            "{name}: {} entries, {} bytes, {} hits, {} misses",
            cache.entries, cache.bytes, cache.hits, cache.misses
        ));
    }
    lines
}

impl Settings {
    fn start_health(&mut self) -> Option<u64> {
        if self.health_loading {
            return None;
        }
        self.health_loading = true;
        Some(self.visit_generation)
    }

    fn finish_health(&mut self, generation: u64, mut checks: Vec<Check>) -> bool {
        if generation != self.visit_generation {
            return false;
        }
        checks.sort_by_key(|check| match check.verdict {
            Verdict::Fail => 0,
            Verdict::Warn => 1,
            Verdict::Ok => 2,
            Verdict::Info => 3,
        });
        self.health = checks;
        self.health_loading = false;
        self.health_loaded = true;
        true
    }
}

fn finish(generation: u64, mut checks: Vec<Check>) {
    checks.push(Check {
        verdict: Verdict::Info,
        text: String::from("Shell rendering statistics"),
        detail: runtime_metrics(),
    });
    let mut settings = Settings::write();
    if !settings.finish_health(generation, checks) {
        settings.quiet();
    }
}

/*
 * the first start: once the session settles, runs the checks and, if any needs attention, tells so
 * on the island. Recorded before the checks run, so it is told once however they end, and a state
 * directory that cannot be written tells nothing rather than at every start
 */
pub fn spawn_notice() {
    if !config::get().health_notice {
        return;
    }

    let _ = thread::Builder::new()
        .name(String::from("kanade-health-notice"))
        .spawn(|| {
            thread::sleep(SETTLE);
            notice();
        });
}

fn notice() {
    let Some(marker) = marker() else {
        return;
    };
    if marker.exists() {
        return;
    }

    let recorded = atomic::write(&marker, env!("CARGO_PKG_VERSION").as_bytes(), Mode::Private);
    if recorded.is_err() {
        return;
    }

    let waiting = needing(&doctor::in_shell());
    if waiting > 0 {
        live::health_attention(waiting);
    }
}

fn marker() -> Option<std::path::PathBuf> {
    let home = std::env::var("HOME").ok();

    config::base("XDG_STATE_HOME", ".local/state", home.as_deref())
        .map(|dir| dir.join("kanade").join("health-notice"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use diagnostics::{FrameTimes, TextureCache};

    #[test]
    fn close_and_reopen_before_trim_starts_fresh_workers() {
        let window = super::super::track_visit(kanade_runtime::Window::new());
        let (old_fonts, old_health) = {
            let mut settings = Settings::write();
            settings.visit_active = true;
            (
                settings.start_fonts().unwrap(),
                settings.start_health().unwrap(),
            )
        };
        drop(window);

        let reopened = super::super::track_visit(kanade_runtime::Window::new());
        {
            let mut settings = Settings::write();
            assert!(!settings.visit_active);
            settings.visit_active = true;
            assert!(settings.start_fonts().is_some());
            assert!(settings.start_health().is_some());
        }
        super::super::release_closed();
        {
            let mut settings = Settings::write();
            assert!(!settings.finish_fonts(old_fonts, Ok(vec!["old".into()])));
            assert!(!settings.finish_health(old_health, Vec::new()));
            assert!(settings.fonts_loading && settings.health_loading);
        }
        drop(reopened);
    }

    #[test]
    fn attention_and_refresh_ignore_information() {
        use Verdict::*;
        let mut settings = Settings::default();
        let checks = [Info, Ok, Warn, Fail].map(|verdict| Check {
            verdict,
            text: String::new(),
            detail: vec![],
        });
        assert_eq!(needing(&checks), 2);
        assert_eq!(needing(&checks[..2]), 0);
        let generation = settings.start_health().unwrap();
        assert!(settings.finish_health(generation, checks.to_vec()));
        assert_eq!(
            settings
                .health
                .iter()
                .map(|check| check.verdict)
                .collect::<Vec<_>>(),
            [Fail, Warn, Ok, Info]
        );
        let generation = settings.start_health().unwrap();
        assert!(settings.finish_health(generation, checks[..2].to_vec()));
        assert_eq!(needing(&settings.health), 0);
    }

    #[test]
    fn released_health_worker_cannot_replace_reopened_checks() {
        let mut settings = Settings::default();
        let old = settings.start_health().unwrap();
        assert!(settings.start_health().is_none());
        settings.release_fonts_and_health();
        assert!(!settings.finish_health(old, Vec::new()));
        assert!(!settings.health_loaded);

        let current = settings.start_health().unwrap();
        assert!(!settings.finish_health(old, Vec::new()));
        assert!(settings.health_loading);
        let check = Check {
            verdict: Verdict::Ok,
            text: "current".into(),
            detail: Vec::new(),
        };
        assert!(settings.finish_health(current, vec![check]));
        assert!(!settings.finish_health(old, Vec::new()));
        assert_eq!(settings.health[0].text, "current");
        assert!(settings.health_loaded);
        assert!(settings.start_health().is_some());
    }

    #[test]
    fn rendering_metrics_include_caches_even_before_the_first_redraw() {
        let pictures = TextureCache {
            entries: 2,
            bytes: 128,
            hits: 3,
            misses: 4,
        };
        let mut snapshot = Snapshot {
            frames: None,
            pictures,
            spares: TextureCache {
                bytes: 64,
                ..pictures
            },
            glyph_atlas_bytes: 32,
        };
        let cold = metrics(snapshot);
        assert!(cold[0].contains("no redraw samples"));
        assert!(cold[1].contains("Estimated GPU texture bytes: 224 (glyph atlas: 32)"));
        assert_eq!(
            cold[2],
            "Picture cache: 2 entries, 128 bytes, 3 hits, 4 misses"
        );
        assert_eq!(
            cold[3],
            "Spare texture pool: 2 entries, 64 bytes, 3 hits, 4 misses"
        );

        snapshot.frames = Some(FrameTimes {
            samples: 100,
            p50: Duration::from_micros(1250),
            p95: Duration::from_millis(7),
            p99: Duration::from_millis(9),
            max: Duration::from_millis(20),
            misses: [(60, 1), (120, 2), (144, 6)],
        });
        let warm = metrics(snapshot);
        assert_eq!(
            warm[0],
            "CPU submission time (100 redraws): p50 1.25 ms, p95 7.00 ms, p99 9.00 ms, max 20.00 ms"
        );
        assert_eq!(
            warm[1],
            "CPU submission budget misses: 60 Hz: 1, 120 Hz: 2, 144 Hz: 6"
        );
    }
}
