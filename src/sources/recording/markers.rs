use std::io::{BufWriter, Write};
use std::os::unix::fs::OpenOptionsExt;

use super::*;

pub fn mark_at(path: &str) -> bool {
    !lock::holds() && RUNTIME.locked().mark(path, Instant::now())
}

impl Runtime {
    pub(super) fn mark(&mut self, path: &str, now: Instant) -> bool {
        let Phase::Running {
            segment,
            pausing: false,
            stopping: false,
            ..
        } = self.machine.phase()
        else {
            return false;
        };
        let Some(take) = &mut self.take else {
            return false;
        };
        if take.path != path || take.segment_started.is_none() {
            return false;
        }
        let time = take.elapsed_at(now);
        take.markers.push((segment, time));
        true
    }
}

fn timestamp(time: Duration) -> String {
    let seconds = time.as_secs();
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        time.subsec_millis()
    )
}

pub(super) fn export(video: &Path, segments: u32, markers: &[(u32, Duration)]) -> io::Result<()> {
    let retained = &markers[..markers.partition_point(|(segment, _)| *segment <= segments)];
    if retained.is_empty() {
        return Ok(());
    }
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(video.with_extension("vtt"))?;
    let mut track = BufWriter::new(file);
    writeln!(track, "WEBVTT\n")?;
    for (index, &(_, start)) in retained.iter().enumerate() {
        writeln!(
            track,
            "{} --> {}\nMarker {}\n",
            timestamp(start),
            timestamp(start + Duration::from_secs(2)),
            index + 1
        )?;
    }
    track.flush()
}
