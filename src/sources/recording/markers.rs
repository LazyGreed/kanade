use std::io::{BufWriter, Write};
use std::os::unix::fs::OpenOptionsExt;

use super::*;

pub fn mark_at(path: &str) -> bool {
    !lock::holds() && RUNTIME.locked().mark(path, Instant::now())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Marker {
    pub(super) segment: u32,
    pub(super) time: Duration,
    pub(crate) label: String,
    number: usize,
}

impl Marker {
    pub(super) fn new(segment: u32, time: Duration, number: usize) -> Self {
        Self {
            segment,
            time,
            label: format!("Marker {number}"),
            number,
        }
    }

    pub(crate) fn timestamp(&self) -> String {
        timestamp(self.time)
    }
}

pub(crate) const LABEL_LIMIT: usize = 32;

pub(crate) enum Edit<'a> {
    View,
    Rename(&'a Marker, &'a str),
    Remove(&'a Marker),
}

// Only called by input handlers. Rendering can already hold the island lock.
pub(crate) fn review(path: &str, index: usize, edit: Edit<'_>) -> Option<(Option<Marker>, usize)> {
    if lock::holds() {
        return None;
    }
    RUNTIME.locked().review(path, index, edit)
}

impl Runtime {
    pub(super) fn review(
        &mut self,
        path: &str,
        index: usize,
        edit: Edit<'_>,
    ) -> Option<(Option<Marker>, usize)> {
        if !matches!(
            self.machine.phase(),
            Phase::Running {
                stopping: false,
                pausing: false,
                ..
            } | Phase::Paused { .. }
        ) {
            return None;
        }
        let take = self.take.as_mut().filter(|take| take.path == path)?;
        let markers = &mut take.markers;
        match edit {
            Edit::View => (),
            Edit::Rename(expected, _) | Edit::Remove(expected)
                if markers.get(index) != Some(expected) =>
            {
                return None;
            }
            Edit::Rename(_, label) => {
                if label.chars().any(char::is_control)
                    || label.trim().is_empty()
                    || label.chars().count() > LABEL_LIMIT
                {
                    return None;
                }
                markers[index].label = label.trim().to_owned();
            }
            Edit::Remove(_) => {
                markers.remove(index);
            }
        }
        let selected = index.min(markers.len().saturating_sub(1));
        Some((markers.get(selected).cloned(), markers.len()))
    }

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
        take.marker_count += 1;
        take.markers
            .push(Marker::new(segment, time, take.marker_count));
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

pub(super) fn export(video: &Path, segments: u32, markers: &[Marker]) -> io::Result<()> {
    let retained = &markers[..markers.partition_point(|marker| marker.segment <= segments)];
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
    for marker in retained {
        let start = marker.time;
        writeln!(
            track,
            "{} --> {}\n{}\n",
            timestamp(start),
            timestamp(start + Duration::from_secs(2)),
            marker
                .label
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        )?;
    }
    track.flush()
}
