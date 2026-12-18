//! The spectrum for the playing cover and visualizer: the bars of what
//! the default sink plays, captured in process from PipeWire. The stream asks to capture the sink's
//! monitor (`stream.capture.sink`), never a source, so it is no microphone: the privacy indicator,
//! which counts a stream linked from a microphone or camera, never lights for it (`privacy.rs`).
//!
//! The capture lives only on demand. The visualizer asks for it (`want`) each time it draws; the
//! first ask starts the thread, and a run connects a stream while the asks keep coming. A run that
//! finds the last ask older than `LAPSE` ends its stream and its loop, so a paused track, a
//! collapsed island, a covered one or another setting stops it, a still island draws no frame and
//! no stream wakes. Without a first ask there is no thread, and the thread waits with no wakeup
//! between runs. A run that gives no audio for `STALL` is ended too, and one that could not run is
//! not tried again for `RETRY`. Without a stream the view shows a still mark.
//!
//! The samples are the sink's own, converted to f32 by PipeWire; `analyzer` turns them into bars.

mod analyzer;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Condvar, LazyLock, Mutex, Once};
use std::time::{Duration, Instant};

use kanade_runtime::MutexExt;
use kanade_runtime::service::Service;
use pipewire as pw;
use pw::properties::properties;
use pw::spa;

use analyzer::Analyzer;
pub use analyzer::{BARS, PEAK};

use crate::supervise;

// how often a running stream looks at the asks
const WATCH: Duration = Duration::from_millis(500);

// how long without an ask before the stream ends
const LAPSE: Duration = Duration::from_millis(1500);

// how long a connected stream that gives no audio is kept, as when the sink is idle, suspended or
// gone: then nothing would come until it moves, so it is let go and tried again later
const STALL: Duration = Duration::from_secs(5);

// how long a capture that could not run is left alone before the next ask tries again
const RETRY: Duration = Duration::from_secs(3);

// a bar that moves by less than this, out of `PEAK`, does not redraw
const DELTA: u8 = 2;

// the latest bars, as far as the stream gave them
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spectrum {
    bars: Option<[u8; BARS]>,
    from: Option<([u8; BARS], Instant)>,
}

impl Service for Spectrum {
    fn new() -> Self {
        Spectrum::default()
    }

    fn listen() {}
}

#[derive(Default)]
struct Demand {
    // when the visualizer last drew and asked for a stream
    asked: Option<Instant>,

    // the worker has a stream running, so an ask need not wake it
    running: bool,
}

static DEMAND: Mutex<Demand> = Mutex::new(Demand {
    asked: None,
    running: false,
});
static ASKED: Condvar = Condvar::new();
static STARTED: Once = Once::new();

/*
 * The visualizer draws and wants a stream running: starts its thread the first time, then wakes it
 * if no stream runs. Call it from the view; it never waits on the capture
 */
fn want() {
    STARTED.call_once(|| supervise::spawn("spectrum", follow));

    let now = Instant::now();
    let mut demand = DEMAND.locked();

    demand.asked = Some(now);

    if !demand.running {
        ASKED.notify_one();
    }
}

// Interpolate only until the next analysis frame is due. A steady signal needs no animation.
const BLEND: Duration = Duration::from_millis(36);

// Cap interpolation redraws to ~30 Hz instead of spinning at the display's refresh rate.
const CADENCE: Duration = Duration::from_millis(33);

static REDRAW_NEXT: Mutex<Option<Instant>> = Mutex::new(None);
static REDRAW_WAKE: LazyLock<crate::reactor::WakeHandle> = LazyLock::new(|| {
    crate::reactor::schedule("spectrum-redraw", crate::reactor::Next::Wait, || {
        *REDRAW_NEXT.locked() = None;
        drop(Spectrum::write());
        crate::reactor::Next::Wait
    })
});

fn next_redraw_wake(scheduled: &mut Option<Instant>, now: Instant) -> Option<Instant> {
    if scheduled.is_some_and(|at| at > now) {
        return None;
    }
    let next = now + CADENCE;
    *scheduled = Some(next);
    Some(next)
}

fn schedule_redraw(now: Instant) -> bool {
    let next = {
        let mut scheduled = REDRAW_NEXT.locked();
        next_redraw_wake(&mut scheduled, now)
    };
    if let Some(at) = next {
        REDRAW_WAKE.wake_at(at);
        true
    } else {
        false
    }
}

impl Spectrum {
    fn at(&self, now: Instant) -> Option<([u8; BARS], bool)> {
        let target = self.bars?;
        let Some((from, start)) = self.from else {
            return Some((target, false));
        };
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= BLEND || from == target {
            return Some((target, false));
        }
        let t = elapsed.as_secs_f32() / BLEND.as_secs_f32();
        let bars = std::array::from_fn(|i| {
            let a = f32::from(from[i]);
            (a + (f32::from(target[i]) - a) * t).round() as u8
        });
        Some((bars, bars != target))
    }
}

pub fn sample(now: Instant) -> Option<[u8; BARS]> {
    want();
    let (bars, moving) = Spectrum::read().at(now)?;
    if moving {
        schedule_redraw(now);
    }
    Some(bars)
}

// whether the last ask is recent
fn wanted(demand: &Demand) -> bool {
    demand.asked.is_some_and(|asked| asked.elapsed() < LAPSE)
}

// whether a stream should run now and does not
fn startable(demand: &Demand) -> bool {
    wanted(demand) && !demand.running
}

/*
 * The worker's body, for good: waits for an ask, captures while they keep coming, then waits
 * again. It lives as long as Kanade, as the program dies with its thread (`supervise`)
 */
fn follow() {
    loop {
        {
            let mut demand = ASKED
                .wait_while(DEMAND.locked(), |demand| !startable(demand))
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            demand.running = true;
        }

        let outcome = run();

        // If setup outlasted the first request, even an empty spectrum needs
        // one invalidation so a still-visible reader can ask again.
        clear_bars(outcome.is_ok());
        if let Err(why) = outcome {
            eprintln!("kanade: spectrum: {why}, holding the visualizer still");
            // A still view may have no other reason to renew its request.
            std::thread::sleep(RETRY);
            drop(Spectrum::write());
        }
        DEMAND.locked().running = false;
    }
}

fn clear_bars(renew: bool) {
    let mut spectrum = Spectrum::write();
    spectrum.from = None;
    if spectrum.bars.take().is_none() && !renew {
        spectrum.quiet();
    }
}

// what the stream shares with its callbacks
#[derive(Default)]
struct Feed {
    // built when the format is known, then keeps its buffers
    analyzer: Option<Analyzer>,

    // last redraw, including the occasional refresh that renews demand during silence
    published: Option<([u8; BARS], Instant)>,

    // when the stream last completed a frame
    last: Option<Instant>,

    // why the stream ended, as PipeWire said
    error: Option<String>,
}

/*
 * Connects the monitor capture, runs it while the visualizer asks, and says why it ended. Every
 * object is this run's: dropping them disconnects the stream and quits the loop, so no stream
 * outlives an ask by more than `WATCH` past `LAPSE`
 */
fn run() -> Result<(), String> {
    pw::init();

    let mainloop = pw::main_loop::MainLoopRc::new(None)
        .map_err(|error| format!("cannot make a PipeWire loop ({error})"))?;
    let context = pw::context::ContextRc::new(&mainloop, None)
        .map_err(|error| format!("cannot make a PipeWire context ({error})"))?;
    let core = context
        .connect_rc(None)
        .map_err(|error| format!("cannot connect to PipeWire ({error})"))?;

    let stream = pw::stream::StreamRc::new(core, "kanade spectrum", properties())
        .map_err(|error| format!("cannot make a PipeWire stream ({error})"))?;

    let feed = Rc::new(RefCell::new(Feed {
        last: Some(Instant::now()),
        ..Feed::default()
    }));

    let listener = stream
        .add_local_listener_with_user_data(Rc::clone(&feed))
        .param_changed(on_param)
        .process(on_process)
        .state_changed(on_state)
        .register()
        .map_err(|error| format!("cannot watch the PipeWire stream ({error})"))?;

    let values = audio_format();
    let mut params = [spa::pod::Pod::from_bytes(&values).expect("the format is a pod")];
    stream
        .connect(
            spa::utils::Direction::Input,
            None,
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(|error| format!("cannot connect the PipeWire stream ({error})"))?;

    let mut failure = None;
    let mut refreshed = Instant::now();
    loop {
        if !wanted(&DEMAND.locked()) {
            break;
        }

        let mut feed = feed.borrow_mut();

        if let Some(error) = feed.error.clone() {
            failure = Some(error);
            break;
        }

        if feed.last.is_some_and(|last| last.elapsed() > STALL) {
            failure = Some(format!(
                "no audio from the default sink for {} s",
                STALL.as_secs()
            ));
            break;
        }

        let starved = feed.last.is_some_and(|last| last.elapsed() >= WATCH);

        // A suspended sink may stop delivering buffers altogether. Retire stale levels
        // and renew demand at the same low rate as a silent stream until STALL.
        if starved && (feed.published.is_some() || refreshed.elapsed() >= LAPSE / 2) {
            refreshed = Instant::now();
            clear_bars(true);
            feed.published = None;
            if let Some(analyzer) = &mut feed.analyzer {
                analyzer.reset();
            }
        }
        drop(feed);

        let dispatched = mainloop.loop_().iterate(pw::loop_::Timeout::Finite(WATCH));
        if dispatched < 0 {
            failure = Some(format!("the PipeWire loop failed ({dispatched})"));
            break;
        }
    }

    let _ = stream.disconnect();
    drop(listener);
    drop(stream);

    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

// the stream that captures the default sink's monitor: a capture of Audio, asking for the sink,
// and naming no source, so no microphone is ever its target
fn properties() -> pw::properties::PropertiesBox {
    properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::STREAM_CAPTURE_SINK => "true",
        *pw::keys::NODE_NAME => "kanade-spectrum",
        *pw::keys::APP_NAME => "kanade",
    }
}

// the one format it takes: f32 samples, the sink's own rate and channels, read by the analyzer
fn audio_format() -> Vec<u8> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);

    let object = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };

    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(object),
    )
    .expect("the format serializes")
    .0
    .into_inner()
}

// the negotiated format: the analyzer is built for its rate and channels, and a format this cannot
// read ends the stream rather than guessing at the samples
fn on_param(
    _stream: &pw::stream::Stream,
    feed: &mut Rc<RefCell<Feed>>,
    id: u32,
    param: Option<&spa::pod::Pod>,
) {
    let Some(param) = param else {
        return;
    };

    if id != spa::param::ParamType::Format.as_raw() {
        return;
    }

    let Ok((media_type, media_subtype)) = spa::param::format_utils::parse_format(param) else {
        return;
    };

    if media_type != spa::param::format::MediaType::Audio
        || media_subtype != spa::param::format::MediaSubtype::Raw
    {
        return;
    }

    let mut info = spa::param::audio::AudioInfoRaw::new();

    if info.parse(param).is_err() {
        feed.borrow_mut().error =
            Some(String::from("PipeWire gave an audio format it cannot read"));
        return;
    }

    let format = info.format();
    if format != spa::param::audio::AudioFormat::F32LE {
        feed.borrow_mut().error = Some(format!("PipeWire gave {format:?} samples, not f32"));
        return;
    }

    feed.borrow_mut().analyzer = Some(Analyzer::new(info.rate(), info.channels()));
}

// a buffer of the monitor's samples: each completed frame's bars are posted when they changed
fn on_process(stream: &pw::stream::Stream, feed: &mut Rc<RefCell<Feed>>) {
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return;
    };
    let Some(data) = buffer.datas_mut().first_mut() else {
        return;
    };

    let (offset, size) = {
        let chunk = data.chunk();
        (chunk.offset() as usize, chunk.size() as usize)
    };

    let Some(bytes) = data.data() else {
        return;
    };

    let end = offset.saturating_add(size).min(bytes.len());
    let samples = &bytes[offset.min(end)..end];

    let now = Instant::now();
    let publish = feed.borrow_mut().analyze(samples, now);

    if let Some(bars) = publish {
        let mut spectrum = Spectrum::write();
        spectrum.from = spectrum.at(now).map(|(current, _)| (current, now));
        spectrum.bars = Some(bars);
    }
}

impl Feed {
    fn analyze(&mut self, samples: &[u8], now: Instant) -> Option<[u8; BARS]> {
        let analyzer = self.analyzer.as_mut()?;
        // Keep short beats even when a large buffer ends with a quieter FFT window.
        let mut peaks = None;
        for sample in samples.as_chunks::<4>().0 {
            if let Some(bars) = analyzer.push_sample(f32::from_le_bytes(*sample)) {
                peaks = Some(buffer_peaks(peaks, bars));
            }
        }
        let bars = peaks?;
        self.last = Some(now);
        if !should_publish(self.published, bars, now) {
            return None;
        }
        self.published = Some((bars, now));
        Some(bars)
    }
}

fn buffer_peaks(previous: Option<[u8; BARS]>, next: [u8; BARS]) -> [u8; BARS] {
    previous.map_or(next, |last| std::array::from_fn(|i| last[i].max(next[i])))
}

// whether `next` differs visibly from `previous` (always settles cleanly to silence)
fn should_publish(previous: Option<([u8; BARS], Instant)>, next: [u8; BARS], now: Instant) -> bool {
    let Some((previous, last)) = previous else {
        return true;
    };
    // Only a visible playing view calls want() on redraw. Without this refresh a
    // steady signal would time out, briefly switching the view to a still mark.
    if now.duration_since(last) >= LAPSE / 2 {
        return true;
    }
    if next == [0; BARS] {
        return previous != [0; BARS];
    }
    previous
        .iter()
        .zip(next)
        .any(|(&a, b)| a.abs_diff(b) >= DELTA)
}

fn on_state(
    _stream: &pw::stream::Stream,
    feed: &mut Rc<RefCell<Feed>>,
    _old: pw::stream::StreamState,
    new: pw::stream::StreamState,
) {
    // a stream that closes without an error is caught by the stall check; an error says why
    if let pw::stream::StreamState::Error(why) = new {
        feed.borrow_mut().error = Some(why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_stops_at_the_target_and_skips_steady_audio() {
        let now = Instant::now();
        let mut spectrum = Spectrum::default();
        assert_eq!(spectrum.at(now), None);
        let target = [100, 80, 20, 0];
        spectrum.bars = Some(target);
        spectrum.from = Some(([0, 20, 80, 100], now));
        assert_eq!(spectrum.at(now + BLEND / 2), Some(([50; BARS], true)));
        assert_eq!(spectrum.at(now + BLEND), Some((target, false)));
        spectrum.from = Some((target, now));
        assert_eq!(spectrum.at(now), Some((target, false)));
    }

    #[test]
    fn a_beat_in_the_first_window_survives_only_its_own_buffer() {
        let beat = buffer_peaks(None, [100, 10, 15, 0]);
        assert_eq!(
            buffer_peaks(Some(beat), [45, 10, 20, 50]),
            [100, 10, 20, 50]
        );
        assert_eq!(buffer_peaks(None, [0; BARS]), [0; BARS]);
    }

    #[test]
    fn a_rounded_level_already_at_target_requests_no_more_frames() {
        let now = Instant::now();
        let spectrum = Spectrum {
            bars: Some([2; BARS]),
            from: Some(([0; BARS], now)),
        };
        assert_eq!(
            spectrum.at(now + BLEND - Duration::from_millis(1)),
            Some(([2; BARS], false))
        );
    }

    #[test]
    fn losing_the_stream_notifies_once() {
        use kanade_runtime::service;
        use std::sync::atomic::{AtomicUsize, Ordering};

        const TEST: &str = "sources::spectrum::tests::losing_the_stream_notifies_once";
        const CHILD: &str = "KANADE_SPECTRUM_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed;"),
                "{output:?}"
            );
            return;
        }

        static CHANGES: AtomicUsize = AtomicUsize::new(0);
        service::watch::<Spectrum>(|| {
            CHANGES.fetch_add(1, Ordering::SeqCst);
        });
        Spectrum::write().bars = Some([0; BARS]);
        service::derive();
        assert_eq!(CHANGES.load(Ordering::SeqCst), 1);

        clear_bars(false);
        service::derive();
        assert_eq!(Spectrum::read().bars, None);
        assert_eq!(CHANGES.load(Ordering::SeqCst), 2);
        clear_bars(false);
        service::derive();
        assert_eq!(CHANGES.load(Ordering::SeqCst), 2);
        clear_bars(true);
        service::derive();
        assert_eq!(CHANGES.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn quiet_interleaved_buffers_publish_a_beat_then_settle() {
        let mut feed = Feed::default();
        let now = Instant::now();
        let bytes: Vec<_> = (0..2048)
            .flat_map(|i| {
                let sample = 0.0005 * (std::f32::consts::TAU * i as f32 / 128.0).sin();
                [sample, sample].into_iter().flat_map(f32::to_le_bytes)
            })
            .collect();
        assert_eq!(feed.analyze(&bytes, now), None);
        feed.analyzer = Some(Analyzer::new(48000, 2));
        assert_eq!(feed.analyze(&bytes[..4096], now), None);
        let beat = feed.analyze(&bytes[4096..], now).unwrap();
        assert!(beat[1] > 40, "{beat:?}");
        let silence = vec![0; bytes.len()];
        for _ in 0..10 {
            feed.analyze(&silence, now);
        }
        assert_eq!(feed.published, Some(([0; BARS], now)));
        assert_eq!(feed.analyze(&silence, now), None);
        assert_eq!(feed.analyze(&silence, now + LAPSE / 2), Some([0; BARS]));
    }

    #[test]
    fn unchanged_or_subpixel_frames_are_skipped_while_silence_settles() {
        let now = Instant::now();
        let silent = Some(([0; BARS], now));
        let playing = Some(([10, 20, 30, 40], now));
        assert!(should_publish(None, [0; BARS], now));
        assert!(!should_publish(silent, [0; BARS], now));
        assert!(!should_publish(playing, [10, 21, 29, 40], now));
        assert!(should_publish(playing, [10, 22, 30, 40], now));
        assert!(should_publish(Some(([1, 0, 0, 0], now)), [0; BARS], now));
        assert!(should_publish(silent, [0; BARS], now + LAPSE / 2));
        assert!(should_publish(playing, [10, 20, 30, 40], now + LAPSE / 2));
    }

    // the stream is a capture of the default sink, never of a source
    #[test]
    fn the_stream_asks_for_the_sink_and_no_source() {
        let props = properties();

        assert_eq!(props.get("stream.capture.sink"), Some("true"));
        assert_eq!(props.get("stream.capture.source"), None);
        assert_eq!(props.get("media.type"), Some("Audio"));
        assert_eq!(props.get("media.category"), Some("Capture"));
    }

    // the format offered is raw f32 audio, which the analyzer reads
    #[test]
    fn the_offered_format_is_f32_audio() {
        let values = audio_format();
        let pod = spa::pod::Pod::from_bytes(&values).expect("a pod");

        assert_eq!(
            spa::param::format_utils::parse_format(pod).ok(),
            Some((
                spa::param::format::MediaType::Audio,
                spa::param::format::MediaSubtype::Raw
            ))
        );

        let mut info = spa::param::audio::AudioInfoRaw::new();
        assert!(info.parse(pod).is_ok());
        assert_eq!(info.format(), spa::param::audio::AudioFormat::F32LE);
    }

    #[test]
    fn redraw_cadence_throttles_to_thirty_hertz() {
        let t0 = Instant::now();
        let mut scheduled = None;

        // First moving sample arms a single wake at CADENCE (~30Hz).
        assert_eq!(next_redraw_wake(&mut scheduled, t0), Some(t0 + CADENCE));

        // High-refresh redraws (e.g. 144Hz = ~7ms apart) within CADENCE do not re-arm.
        for ms in [7, 14, 21, 28, 32] {
            assert_eq!(
                next_redraw_wake(&mut scheduled, t0 + Duration::from_millis(ms)),
                None
            );
        }

        // Once CADENCE elapses, the next wake is armed.
        let t1 = t0 + CADENCE;
        assert_eq!(next_redraw_wake(&mut scheduled, t1), Some(t1 + CADENCE));
    }
}
