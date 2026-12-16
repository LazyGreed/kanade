//! Short shell cues, independent of notification sounds.

use std::f32::consts::{PI, TAU};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use kanade_runtime::service::Service;

use super::wake;
use crate::island::service::IslandService;
use crate::lock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Open,
    Close,
    Toggle,
}

const GAP: Duration = Duration::from_millis(150);
const RATE: usize = 48_000;
const PEAK: f32 = 0.08 * i16::MAX as f32;

// Drop bursts instead of queuing feedback for an interaction that has already passed.
static LAST: Mutex<Option<Instant>> = Mutex::new(None);

fn allowed(volume: u32, dnd: bool, locked: bool) -> bool {
    volume > 0 && !dnd && !locked
}

fn reserve(last: &mut Option<Instant>, now: Instant) -> bool {
    if last.is_some_and(|then| now.duration_since(then) < GAP) {
        return false;
    }
    *last = Some(now);
    true
}

/// Call once per committed shell transition with the current DND state and
/// `shell.interaction_volume` in whole percent. Zero (the default) disables cues.
pub fn play(event: Event, volume: u32, dnd: bool) {
    if volume == 0 || dnd || lock::holds() {
        return;
    }
    let Ok(mut last) = LAST.try_lock() else {
        return;
    };
    let now = Instant::now();
    if !reserve(&mut last, now) {
        return;
    }
    drop(last);

    let _ = thread::Builder::new()
        .name(String::from("kanade-interaction"))
        .spawn(move || {
            static PLAYER: Mutex<()> = Mutex::new(());
            let Ok(_player) = PLAYER.try_lock() else {
                return;
            };
            let samples = pcm(event, volume);
            if !allowed(volume, IslandService::read().dnd(), lock::holds()) || now.elapsed() >= GAP
            {
                return;
            }
            let _ = wake::feed_within(
                "pw-play",
                &[
                    "--raw",
                    "--format=s16",
                    "--rate=48000",
                    "--channels=1",
                    "--media-role=Event",
                    "-",
                ],
                &samples,
                Duration::from_secs(1),
            );
        });
}

// A rising or falling sine sweep, or a shorter fixed pitch for a toggle.
// Even the longest cue fits in one Linux PIPE_BUF write before the helper reads.
fn pcm(event: Event, volume: u32) -> Vec<u8> {
    let (start, end, millis) = match event {
        Event::Open => (520.0, 780.0, 40),
        Event::Close => (780.0, 520.0, 40),
        Event::Toggle => (660.0, 660.0, 24),
    };
    let count = RATE * millis / 1000;
    let gain = PEAK * volume.min(100) as f32 / 100.0;
    (0..count)
        .flat_map(|i| {
            let progress = i as f32 / (count - 1) as f32;
            let phase = TAU * (i as f32 / RATE as f32) * (start + (end - start) * progress / 2.0);
            let envelope = (PI * progress).sin().powi(2);
            ((gain * envelope * phase.sin()) as i16).to_ne_bytes()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_states_suppress_cues() {
        assert!(!allowed(0, false, false));
        assert!(!allowed(100, true, false));
        assert!(!allowed(100, false, true));
        assert!(allowed(1, false, false));
    }

    #[test]
    fn bursts_do_not_extend_the_gap() {
        let mut last = None;
        let now = Instant::now();
        assert!(reserve(&mut last, now));
        assert!(!reserve(&mut last, now + GAP / 2));
        assert!(reserve(&mut last, now + GAP));
    }

    #[test]
    fn cues_are_distinct_short_and_fade_at_both_ends() {
        assert_ne!(pcm(Event::Open, 100), pcm(Event::Close, 100));
        assert!(pcm(Event::Toggle, 100).len() < pcm(Event::Open, 100).len());
        for event in [Event::Open, Event::Close, Event::Toggle] {
            let bytes = pcm(event, 100);
            assert!(bytes.len() <= 4096);
            assert_eq!(&bytes[..2], &[0, 0]);
            assert_eq!(&bytes[bytes.len() - 2..], &[0, 0]);
            assert_eq!(bytes, pcm(event, 101));
            let peak = |volume| {
                pcm(event, volume)
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&s| i16::from_ne_bytes(s).unsigned_abs())
                    .max()
                    .unwrap()
            };
            assert_eq!(peak(0), 0);
            assert!(peak(100) <= PEAK as u16);
            assert!(peak(100) > 0);
            assert!(peak(100).abs_diff(2 * peak(50)) <= 1);
        }
    }
}
