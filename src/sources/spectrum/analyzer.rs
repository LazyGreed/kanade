//! The spectrum behind the audio visualizer: a windowed FFT of the default sink's monitor, turned
//! into four log-spaced bands as heights, smoothed like a level meter. Pure maths: it knows nothing
//! of PipeWire, so a test feeds it samples.

use std::collections::VecDeque;
use std::f32::consts::TAU;

// how many bars the visualizer draws, and the height each tops out at
pub const BARS: usize = 4;
pub const PEAK: u8 = 100;

// samples per analysis frame, a power of two for the FFT: 2048 at 48 kHz is about 23 frames a
// second, one every 43 ms
const N: usize = 2048;

// the band edges in Hz, low to high: bass, low mids, mids, treble. Log-spaced, as hearing is
const EDGES: [f32; BARS + 1] = [20.0, 250.0, 1000.0, 4000.0, 16000.0];

// Keep the absolute level for sustained notes. A 6 dB accent above a band's recent
// level adds half a bar, even when the whole mix is quiet.
// Post-volume monitor samples can fall below -60 dBFS even during playback.
const FLOOR: f32 = 80.0;
const ACCENT_DB: f32 = 12.0;
const ATTACK: f32 = 0.95;
const RELEASE: f32 = 0.55;

/*
 * Turns interleaved samples of any rate and channel count into the latest four bar heights. Every
 * sample is averaged into mono and queued; a full frame of N is windowed, transformed and read into
 * the bands, and the frame's peaks move the smoothed levels. It keeps its buffers across frames.
 */
pub struct Analyzer {
    rate: f32,
    channels: usize,

    window: Vec<f32>,

    // mono samples not yet a full frame
    pending: VecDeque<f32>,

    // the running frame and its channel sum
    sum: f32,
    in_frame: usize,

    // the frame, then its transform
    real: Vec<f32>,
    imag: Vec<f32>,

    // each band's recent dB above the noise floor
    average: [f32; BARS],

    // each band's smoothed height, 0 to 1
    levels: [f32; BARS],
}

impl Analyzer {
    pub fn new(rate: u32, channels: u32) -> Analyzer {
        Analyzer {
            rate: rate.max(1) as f32,
            channels: channels.max(1) as usize,
            window: (0..N)
                .map(|i| 0.5 - 0.5 * (TAU * i as f32 / (N - 1) as f32).cos())
                .collect(),
            pending: VecDeque::with_capacity(N),
            sum: 0.0,
            in_frame: 0,
            real: vec![0.0; N],
            imag: vec![0.0; N],
            average: [0.0; BARS],
            levels: [0.0; BARS],
        }
    }

    // A resumed sink starts a new window, even if the previous buffer ended mid-frame.
    pub(crate) fn reset(&mut self) {
        self.pending.clear();
        self.sum = 0.0;
        self.in_frame = 0;
        self.average = [0.0; BARS];
        self.levels = [0.0; BARS];
    }

    // the height of each bar now, the last frame's smoothed levels
    pub fn bars(&self) -> [u8; BARS] {
        self.levels.map(quantize)
    }

    /*
     * Feeds interleaved samples, a partial frame kept for the next call; gives the bars when a
     * frame completed, the last one if several did
     */
    pub fn push(&mut self, samples: &[f32]) -> Option<[u8; BARS]> {
        let mut latest = None;

        for &sample in samples {
            self.sum += sample;
            self.in_frame += 1;

            if self.in_frame == self.channels {
                let mono = self.sum / self.channels as f32;
                self.sum = 0.0;
                self.in_frame = 0;
                self.pending.push_back(mono);

                if self.pending.len() == N {
                    latest = Some(self.analyze());
                }
            }
        }

        latest
    }

    // one sample, as `push` takes a slice
    pub fn push_sample(&mut self, sample: f32) -> Option<[u8; BARS]> {
        self.push(std::slice::from_ref(&sample))
    }

    // one full frame: window it, transform it, read the bands, smooth
    fn analyze(&mut self) -> [u8; BARS] {
        for (i, sample) in self.pending.drain(..N).enumerate() {
            self.real[i] = sample * self.window[i];
            self.imag[i] = 0.0;
        }

        // a silent frame needs no transform, and silence is what an idle sink gives
        let peaks = if self.real.iter().all(|&sample| sample == 0.0) {
            [0.0; BARS]
        } else {
            fft(&mut self.real, &mut self.imag);
            self.peaks()
        };

        // Keep leakage from a loud tone below the old threshold while extending
        // the range for quiet mixes. The loudest bin sets a relative floor.
        let strongest = peaks.into_iter().fold(0.0_f32, f32::max);
        let leakage = strongest * 0.001; // -60 dB relative to the strongest bin
        for ((level, average), peak) in self.levels.iter_mut().zip(&mut self.average).zip(peaks) {
            let db = (FLOOR + 20.0 * (peak - leakage).max(1e-6).log10()).clamp(0.0, FLOOR);
            // Bound the accent after silence so the first note doesn't pin the bar.
            // At 48 kHz the reference follows the music over about half a second.
            let accent = (db - *average).clamp(-6.0, 6.0);
            *average = db - accent * 0.92;
            // Fade the boost near the noise floor to avoid magnifying leakage.
            let boost = (accent / ACCENT_DB) * (db / ACCENT_DB).min(1.0);
            let target = (0.7 * db / FLOOR + boost).clamp(0.0, 1.0);
            let step = if target > *level { ATTACK } else { RELEASE };

            *level += (target - *level) * step;
        }

        self.bars()
    }

    // each band's strongest bin as an amplitude, the sine it would take to read that high
    fn peaks(&self) -> [f32; BARS] {
        let mut power = [0.0f32; BARS];

        // bin 0 is the frame's average, which no band holds
        for k in 1..N / 2 {
            let frequency = k as f32 * self.rate / N as f32;

            let Some(band) = band_of(frequency) else {
                continue;
            };

            let bin = self.real[k] * self.real[k] + self.imag[k] * self.imag[k];

            power[band] = power[band].max(bin);
        }

        // the Hann window halves a sine's sum, and the transform's magnitude is N/4 of its
        // amplitude, so 4/N of the root power gives the sine's own amplitude back
        power.map(|power| 4.0 * power.sqrt() / N as f32)
    }
}

// the band a frequency falls in, none below the lowest edge or at the top
fn band_of(frequency: f32) -> Option<usize> {
    EDGES
        .windows(2)
        .position(|edge| frequency >= edge[0] && frequency < edge[1])
}

fn quantize(level: f32) -> u8 {
    (level * PEAK as f32).round().clamp(0.0, PEAK as f32) as u8
}

/*
 * In-place iterative radix-2 FFT: bit-reversed order, then butterflies doubling the span. Any
 * power-of-two length, which a test checks against the plain transform.
 */
fn fft(real: &mut [f32], imag: &mut [f32]) {
    let n = real.len();
    debug_assert_eq!(n, imag.len());
    debug_assert!(n.is_power_of_two());

    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;

        if i < j {
            real.swap(i, j);
            imag.swap(i, j);
        }
    }

    let mut span = 2;
    while span <= n {
        let angle = -TAU / span as f32;
        let (twiddle_r, twiddle_i) = (angle.cos(), angle.sin());

        let half = span / 2;
        for start in (0..n).step_by(span) {
            let (mut w_r, mut w_i) = (1.0f32, 0.0f32);

            for k in 0..half {
                let (a_r, a_i) = (real[start + k], imag[start + k]);
                let (b_r, b_i) = (real[start + k + half], imag[start + k + half]);
                let (t_r, t_i) = (b_r * w_r - b_i * w_i, b_r * w_i + b_i * w_r);

                real[start + k] = a_r + t_r;
                imag[start + k] = a_i + t_i;
                real[start + k + half] = a_r - t_r;
                imag[start + k + half] = a_i - t_i;

                let next_r = w_r * twiddle_r - w_i * twiddle_i;
                w_i = w_r * twiddle_i + w_i * twiddle_r;
                w_r = next_r;
            }
        }

        span <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    // a sine of `amplitude` at `frequency`, as interleaved mono samples
    fn sine(frequency: f32, amplitude: f32, count: usize) -> Vec<f32> {
        (0..count)
            .map(|i| amplitude * (TAU * frequency * i as f32 / RATE as f32).sin())
            .collect()
    }

    // feeds whole frames until a frame has been analyzed `frames` times, keeping the last bars
    fn settled(analyzer: &mut Analyzer, samples: &[f32], frames: usize) -> [u8; BARS] {
        let mut bars = analyzer.bars();
        let mut done = 0;
        let mut at = 0;
        while done < frames {
            let chunk = &samples[at..(at + N).min(samples.len())];
            if let Some(next) = analyzer.push(chunk) {
                bars = next;
                done += 1;
            }
            at = (at + N) % samples.len();
        }
        bars
    }

    #[test]
    fn the_transform_matches_the_plain_one() {
        let n = 64;
        let signal: Vec<f32> = (0..n)
            .map(|i| 0.3 * (i as f32 * 0.7).sin() + 0.2 * (i as f32 * 1.9).cos())
            .collect();

        let mut real = signal.clone();
        let mut imag = vec![0.0; n];
        fft(&mut real, &mut imag);

        for k in 0..n {
            let (mut want_r, mut want_i) = (0.0f32, 0.0f32);
            for (i, &sample) in signal.iter().enumerate() {
                let angle = -TAU * k as f32 * i as f32 / n as f32;
                want_r += sample * angle.cos();
                want_i += sample * angle.sin();
            }

            assert!((real[k] - want_r).abs() < 1e-3, "bin {k} real");
            assert!((imag[k] - want_i).abs() < 1e-3, "bin {k} imag");
        }
    }

    #[test]
    fn a_tone_lights_the_band_it_belongs_to() {
        for (frequency, band) in [(100.0, 0), (500.0, 1), (2000.0, 2), (8000.0, 3)] {
            let mut analyzer = Analyzer::new(RATE, 1);
            let bars = settled(&mut analyzer, &sine(frequency, 0.5, N * 4), 4);

            assert!(bars[band] >= 60, "{frequency} Hz gave {bars:?}");
            for (other, &height) in bars.iter().enumerate() {
                if other != band {
                    assert!(height <= 20, "{frequency} Hz leaked into {other}: {bars:?}");
                }
            }
        }
    }

    #[test]
    fn a_louder_tone_reads_higher() {
        let quiet = settled(&mut Analyzer::new(RATE, 1), &sine(500.0, 0.02, N * 4), 4);
        let loud = settled(&mut Analyzer::new(RATE, 1), &sine(500.0, 0.5, N * 4), 4);

        assert!(loud[1] > quiet[1], "{loud:?} vs {quiet:?}");
    }

    #[test]
    fn staggered_beats_move_each_bar_even_at_low_volume() {
        // One band doubles (+6 dB) every three frames over a continuous four-tone bed.
        // The former 60 dB meter with sqrt rendering rose 0.31 px and 0.61 px respectively.
        let tones = [4, 22, 85, 341].map(|bin| sine(bin as f32 * RATE as f32 / N as f32, 1.0, N));
        for gain in [0.1, 0.005, 0.0005] {
            let mut analyzer = Analyzer::new(RATE, 1);
            let mut previous = [0.0; BARS];
            let mut rise = [0.0; BARS];
            for frame in 0..48 {
                let beat = frame / 3 % BARS;
                let samples: Vec<_> = (0..N)
                    .map(|i| {
                        let bed: f32 = tones.iter().map(|tone| tone[i]).sum();
                        gain * if frame % 3 == 0 {
                            bed + tones[beat][i]
                        } else {
                            bed
                        }
                    })
                    .collect();
                let heights = analyzer
                    .push(&samples)
                    .unwrap()
                    .map(|bar| 3.5 + 10.5 * bar as f32 / PEAK as f32);
                if frame >= 36 && frame % 3 == 0 {
                    rise[beat] = heights[beat] - previous[beat];
                    for other in 0..BARS {
                        if other != beat {
                            assert!((heights[other] - previous[other]).abs() < 1.0);
                        }
                    }
                }
                previous = heights;
            }
            eprintln!("gain {gain}, beat rise (px) {rise:?}");
            assert!(rise.iter().all(|&pixels| pixels >= 4.0));
        }
    }

    #[test]
    fn a_quiet_stereo_note_survives_output_attenuation_but_noise_stays_flat() {
        let mut analyzer = Analyzer::new(RATE, 2);
        let stereo = |gain| {
            sine(468.75, gain, N)
                .into_iter()
                .flat_map(|x| [x, x])
                .collect::<Vec<_>>()
        };
        assert_eq!(settled(&mut analyzer, &stereo(0.00001), 12), [0; BARS]);
        let quiet = settled(&mut analyzer, &stereo(0.0005), 60);
        assert!(quiet[1] >= 10, "{quiet:?}");
        assert_eq!(settled(&mut analyzer, &stereo(0.0), 8), [0; BARS]);
    }

    #[test]
    fn a_sustained_note_settles_below_peak_and_releases_quickly() {
        let mut analyzer = Analyzer::new(RATE, 1);
        let tone = sine(500.0, 0.5, N);
        let onset = analyzer.push(&tone).unwrap()[1];
        let held = settled(&mut analyzer, &tone, 60)[1];
        assert!(onset > held + 20 && held >= 50);
        assert!(analyzer.push(&[0.0; N]).unwrap()[1] < held / 2);
        assert_eq!(settled(&mut analyzer, &[0.0; N], 6), [0; BARS]);
    }

    #[test]
    fn silence_settles_to_flat_bars() {
        let mut analyzer = Analyzer::new(RATE, 1);
        settled(&mut analyzer, &sine(500.0, 0.8, N * 4), 4);

        let zeros = vec![0.0; N];
        let mut bars = analyzer.bars();
        for _ in 0..100 {
            bars = analyzer.push(&zeros).unwrap();
        }

        assert_eq!(bars, [0; BARS]);
    }

    #[test]
    fn stereo_is_averaged_to_mono() {
        // left and right in opposition cancel; in phase they keep the tone
        let opposed: Vec<f32> = sine(500.0, 0.5, N * 4)
            .into_iter()
            .flat_map(|sample| [sample, -sample])
            .collect();
        let in_phase: Vec<f32> = sine(500.0, 0.5, N * 4)
            .into_iter()
            .flat_map(|sample| [sample, sample])
            .collect();

        let cancelled = settled(&mut Analyzer::new(RATE, 2), &opposed, 4);
        let kept = settled(&mut Analyzer::new(RATE, 2), &in_phase, 4);

        assert!(cancelled.iter().all(|&height| height == 0), "{cancelled:?}");
        assert!(kept[1] >= 60, "{kept:?}");
    }

    #[test]
    fn a_suspended_sink_discards_partial_frames_and_stale_levels() {
        let mut analyzer = Analyzer::new(RATE, 2);
        assert_ne!(analyzer.push(&sine(250.0, 0.5, 3 * N + 1)), Some([0; BARS]));
        analyzer.reset();
        assert_eq!(analyzer.bars(), [0; BARS]);
        assert_eq!(analyzer.push(&[0.0; 2 * N - 1]), None);
        assert_eq!(analyzer.push_sample(0.0), Some([0; BARS]));
    }

    #[test]
    fn a_split_frame_reads_as_the_whole_one() {
        let samples = sine(500.0, 0.5, N * 4);
        let mut whole = Analyzer::new(RATE, 1);
        let mut split = Analyzer::new(RATE, 1);

        let mut last = None;
        for chunk in samples.chunks(7) {
            if let Some(bars) = split.push(chunk) {
                last = Some(bars);
            }
        }
        let whole = whole.push(&samples);

        assert_eq!(last, whole);
    }

    #[test]
    fn bars_stay_within_the_peak() {
        // a noisy frame, all bands at once
        let noise: Vec<f32> = (0..N * 4)
            .map(|i| ((i as f32 * 12.9898).sin() * 43_758.547).fract() * 2.0 - 1.0)
            .collect();

        let bars = settled(&mut Analyzer::new(RATE, 1), &noise, 4);

        assert!(bars.iter().all(|&height| height <= PEAK));
    }

    #[test]
    fn the_bands_are_log_spaced_and_cover_hearing() {
        assert_eq!(band_of(19.0), None);
        assert_eq!(band_of(20.0), Some(0));
        assert_eq!(band_of(249.0), Some(0));
        assert_eq!(band_of(250.0), Some(1));
        assert_eq!(band_of(1000.0), Some(2));
        assert_eq!(band_of(4000.0), Some(3));
        assert_eq!(band_of(16_000.0), None);
    }
}
