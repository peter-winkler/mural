//! Audio analysis shared by mural-runtime (desktop wallpapers) and the Mural
//! app (creator preview), so both expose identical `MuralAudio` levels.
//!
//! [`Analyzer::process`] turns a window of mono samples into [`Analysis`]:
//! `raw` levels at a fixed analysis gain (they follow the system volume) and
//! `normalized` levels after automatic gain (they don't). See the "Audio gain"
//! section of docs/mural-format.md for the wallpaper-facing contract.

use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::f32::consts::PI;
use std::sync::Arc;
use std::time::Instant;

/// Samples per analysis window. 1024 @ 48 kHz = 21 ms.
pub const FFT_SIZE: usize = 1024;
/// Logarithmic bands between [`F_MIN`] and [`F_MAX`].
pub const N_BANDS: usize = 32;
const F_MIN: f32 = 20.0;
const F_MAX: f32 = 20_000.0;
/// Fixed gain for the raw levels. 1.5 keeps them proportional to the signal:
/// a full-scale loud track approaches 1.0, normal audio stays well below.
const ANALYSIS_GAIN: f32 = 1.5;

/// One set of audio levels, each 0.0–1.0.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Levels {
    /// 20–250 Hz.
    pub bass: f32,
    /// 250–4000 Hz.
    pub mid: f32,
    /// 4000–20000 Hz.
    pub high: f32,
    /// Overall RMS.
    pub amplitude: f32,
    /// 32 log-spaced bands, index 0 = lowest frequency.
    pub bands: [f32; N_BANDS],
}

/// Result of analysing one window.
#[derive(Debug, Clone, Copy, Default)]
pub struct Analysis {
    /// Fixed-gain levels (`MuralAudio.raw`, `audio_gain: "fixed"`).
    pub raw: Levels,
    /// Auto-gain levels (`audio_gain: "auto"`, the default).
    pub normalized: Levels,
}

/// Stateful analyser: owns the FFT plan and the auto-gain trackers.
pub struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    sample_rate: f32,
    last: Option<Instant>,
    bass: AutoGain,
    mid: AutoGain,
    high: AutoGain,
    amplitude: AutoGain,
    bands: AutoGain,
}

impl Analyzer {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            fft: FftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE),
            sample_rate,
            last: None,
            // Floors cap the gain (0.9 / (20 * floor), ~450x for bass) so digital
            // silence stays near zero. Quiet passages measured on a real sink
            // monitor sit around 0.0003 raw bass, so the cap must be this high.
            bass: AutoGain::new(0.0001),
            mid: AutoGain::new(0.00005),
            high: AutoGain::new(0.00003),
            amplitude: AutoGain::new(0.0002),
            bands: AutoGain::new(0.0001),
        }
    }

    /// Analyse one window of exactly [`FFT_SIZE`] mono samples.
    pub fn process(&mut self, samples: &[f32]) -> Analysis {
        let now = Instant::now();
        let dt = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        self.last = Some(now);
        self.process_dt(samples, dt)
    }

    fn process_dt(&mut self, samples: &[f32], dt: f32) -> Analysis {
        let raw = analyze_frame(samples, &*self.fft, self.sample_rate);
        let band_gain = self.bands.gain(raw.bands.iter().cloned().fold(0.0, f32::max), dt);
        let mut normalized = Levels {
            bass: self.bass.apply(raw.bass, dt),
            mid: self.mid.apply(raw.mid, dt),
            high: self.high.apply(raw.high, dt),
            amplitude: self.amplitude.apply(raw.amplitude, dt),
            bands: [0.0; N_BANDS],
        };
        for (o, b) in normalized.bands.iter_mut().zip(raw.bands) {
            *o = (b * band_gain).min(1.0);
        }
        Analysis { raw, normalized }
    }
}

// ── Automatic gain ───────────────────────────────────────────────────────────

/// Normalises a level against its own recent peak, so the output reflects the
/// music's dynamics rather than the system volume. Capture reads the sink
/// monitor at the digital (software-volume) level, which is often ~10% of full
/// scale when the user turns an amplifier up instead; with a fixed gain the
/// bass then stayed around 0.02 and visualizers looked dead.
///
/// The tracked peak rises instantly and decays with a few-second half-life.
/// `floor` is the quietest raw level treated as signal.
struct AutoGain {
    peak: f32,
    floor: f32,
}

/// Output level the tracked peak maps to (headroom so peaks don't pin at 1.0).
const AGC_TARGET: f32 = 0.9;
const AGC_HALF_LIFE_S: f32 = 4.0;

impl AutoGain {
    fn new(floor: f32) -> Self {
        Self { peak: 0.0, floor }
    }

    fn gain(&mut self, raw: f32, dt: f32) -> f32 {
        let decay = 0.5f32.powf(dt.clamp(0.0, 1.0) / AGC_HALF_LIFE_S);
        self.peak = (self.peak * decay).max(raw);
        AGC_TARGET / self.peak.max(self.floor * 20.0)
    }

    fn apply(&mut self, raw: f32, dt: f32) -> f32 {
        (raw * self.gain(raw, dt)).min(1.0)
    }
}

// ── FFT analysis ─────────────────────────────────────────────────────────────

/// Fixed-gain analysis of one window (no state).
pub fn analyze_frame(samples: &[f32], fft: &dyn Fft<f32>, sample_rate: f32) -> Levels {
    debug_assert_eq!(samples.len(), FFT_SIZE);
    let amplitude = {
        let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
        (sum_sq / samples.len() as f32).sqrt()
    };

    let mut buffer: Vec<Complex<f32>> = samples
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let w = 0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos());
            Complex { re: s * w, im: 0.0 }
        })
        .collect();
    fft.process(&mut buffer);

    let scale = ANALYSIS_GAIN * 2.0 / FFT_SIZE as f32;
    let magnitudes: Vec<f32> = buffer[..FFT_SIZE / 2]
        .iter()
        .map(|c| (c.norm() * scale).min(1.0))
        .collect();

    let freq_resolution = sample_rate / FFT_SIZE as f32;
    let mut bands = [0.0f32; N_BANDS];
    let (mut bass, mut mid, mut high) = ((0.0f32, 0u32), (0.0f32, 0u32), (0.0f32, 0u32));
    for (i, band) in bands.iter_mut().enumerate() {
        let f_low = F_MIN * (F_MAX / F_MIN).powf(i as f32 / N_BANDS as f32);
        let f_high = F_MIN * (F_MAX / F_MIN).powf((i + 1) as f32 / N_BANDS as f32);
        let bin_low = (f_low / freq_resolution) as usize;
        let bin_high = ((f_high / freq_resolution) as usize + 1).min(FFT_SIZE / 2);
        if bin_low < bin_high {
            *band = magnitudes[bin_low..bin_high].iter().sum::<f32>() / (bin_high - bin_low) as f32;
        }
        let acc = if f_high <= 250.0 {
            &mut bass
        } else if f_high <= 4000.0 {
            &mut mid
        } else {
            &mut high
        };
        acc.0 += *band;
        acc.1 += 1;
    }
    let avg = |(sum, n): (f32, u32)| if n > 0 { sum / n as f32 } else { 0.0 };

    Levels {
        bass: avg(bass),
        mid: avg(mid),
        high: avg(high),
        amplitude: (amplitude * ANALYSIS_GAIN).min(1.0),
        bands,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, amp: f32) -> Vec<f32> {
        (0..FFT_SIZE)
            .map(|i| amp * (2.0 * PI * freq * i as f32 / 48_000.0).sin())
            .collect()
    }

    #[test]
    fn silence_is_zero_in_both_modes() {
        let mut a = Analyzer::new(48_000.0);
        for _ in 0..100 {
            let r = a.process_dt(&vec![0.0; FFT_SIZE], 1.0 / 60.0);
            assert_eq!(r.raw.bass, 0.0);
            assert!(r.normalized.bass < 0.01 && r.normalized.amplitude < 0.01);
        }
    }

    #[test]
    fn bass_tone_lands_in_bass() {
        let mut a = Analyzer::new(48_000.0);
        let r = a.process_dt(&tone(100.0, 0.8), 0.0);
        assert!(r.raw.bass > r.raw.mid && r.raw.bass > r.raw.high);
    }

    #[test]
    fn quiet_music_reaches_full_range() {
        let mut g = AutoGain::new(0.0001);
        // Quiet beat: peaks at 0.003 with 0.0006 between hits.
        let out: Vec<f32> = (0..600)
            .map(|i| g.apply(if i % 30 == 0 { 0.003 } else { 0.0006 }, 1.0 / 60.0))
            .collect();
        let tail = &out[300..];
        assert!(tail.iter().cloned().fold(0.0, f32::max) > 0.8);
        assert!(tail.iter().cloned().fold(1.0, f32::min) < 0.3);
    }

    #[test]
    fn noise_floor_is_not_amplified() {
        let mut g = AutoGain::new(0.0001);
        for _ in 0..1000 {
            assert!(g.apply(0.00001, 1.0 / 60.0) < 0.01);
        }
    }

    #[test]
    fn loud_input_does_not_exceed_one() {
        let mut g = AutoGain::new(0.0001);
        assert!(g.apply(0.9, 0.016) <= 1.0);
        assert!(g.apply(0.2, 0.016) < 0.3);
    }

    #[test]
    fn quiet_tone_normalizes_but_raw_stays_quiet() {
        let mut a = Analyzer::new(48_000.0);
        let mut last = Analysis::default();
        for _ in 0..60 {
            last = a.process_dt(&tone(100.0, 0.02), 1.0 / 60.0);
        }
        assert!(last.raw.bass < 0.1);
        assert!(last.normalized.bass > 0.8);
    }
}
