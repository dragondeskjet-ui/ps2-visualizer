use std::f32::consts::TAU;
use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};
use ringbuf::traits::Consumer;

use crate::audio::output::VizTapConsumer;

pub const FFT_SIZE: usize = 2048;
pub const NUM_BANDS: usize = 32;

/// Normalized real-time audio features fed to the 3D particle GPU shader.
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioFeatures {
    pub sub_bass: f32,
    pub bass: f32,
    pub mids: f32,
    pub highs: f32,
    pub beat: f32,
    pub energy: f32,
    pub bands: [f32; NUM_BANDS],
}

pub struct SpectrumAnalyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    ring: Vec<f32>,
    ring_pos: usize,
    scratch_in: Vec<f32>,
    scratch_out: Vec<realfft::num_complex::Complex<f32>>,
    sample_rate: f32,
    band_ranges: Vec<(usize, usize)>,
    features: AudioFeatures,
    bass_avg: f32,
    has_recent_audio: bool,
}

impl SpectrumAnalyzer {
    pub fn new(sample_rate: u32) -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let scratch_out = fft.make_output_vec();

        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (TAU * i as f32 / (FFT_SIZE - 1) as f32).cos()))
            .collect();

        let sr = sample_rate.max(8_000) as f32;
        let band_ranges = compute_log_bands(sr, FFT_SIZE, NUM_BANDS);

        Self {
            fft,
            window,
            ring: vec![0.0; FFT_SIZE],
            ring_pos: 0,
            scratch_in: vec![0.0; FFT_SIZE],
            scratch_out,
            sample_rate: sr,
            band_ranges,
            features: AudioFeatures::default(),
            bass_avg: 0.01,
            has_recent_audio: false,
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(8_000) as f32;
        if (sr - self.sample_rate).abs() > 1.0 {
            self.sample_rate = sr;
            self.band_ranges = compute_log_bands(sr, FFT_SIZE, NUM_BANDS);
        }
    }

    /// Drains any newly played PCM samples from the lock-free tap and updates the FFT spectrum.
    pub fn update_from_tap(&mut self, tap: Option<&mut VizTapConsumer>, dt: f32) -> AudioFeatures {
        let mut received = 0usize;
        if let Some(consumer) = tap {
            let mut chunk = [0.0f32; 512];
            loop {
                let n = consumer.pop_slice(&mut chunk);
                if n == 0 {
                    break;
                }
                self.push_samples(&chunk[..n]);
                received += n;
            }
        }

        if received > 0 {
            self.has_recent_audio = true;
            self.compute_fft(dt);
        } else {
            self.has_recent_audio = false;
            self.decay_towards_zero(dt);
        }

        self.features
    }

    /// Pushes mono PCM samples directly into the rolling FFT window.
    pub fn push_samples(&mut self, samples: &[f32]) {
        for &s in samples {
            self.ring[self.ring_pos] = s;
            self.ring_pos = (self.ring_pos + 1) % FFT_SIZE;
        }
    }

    /// Runs the FFT on the current window and updates smoothed bands & beat detection.
    pub fn compute_fft(&mut self, dt: f32) {
        for i in 0..FFT_SIZE {
            let idx = (self.ring_pos + i) % FFT_SIZE;
            self.scratch_in[i] = self.ring[idx] * self.window[i];
        }

        if self
            .fft
            .process(&mut self.scratch_in, &mut self.scratch_out)
            .is_err()
        {
            return;
        }

        let norm = 2.0 / (FFT_SIZE as f32 * 0.5); // Compensate Hann window coherent gain

        // Compute 32 logarithmic bands (RMS + peak blend so narrow highs don't get diluted)
        let mut raw_bands = [0.0f32; NUM_BANDS];
        for (b_idx, &(start_bin, end_bin)) in self.band_ranges.iter().enumerate() {
            let mut sum_sq = 0.0f32;
            let mut peak = 0.0f32;
            let count = (end_bin - start_bin).max(1) as f32;
            for bin in start_bin..end_bin {
                let mag = self.scratch_out[bin].norm() * norm;
                sum_sq += mag * mag;
                if mag > peak {
                    peak = mag;
                }
            }
            let rms = (sum_sq / count).sqrt();
            let level = rms * 0.55 + peak * 0.45;
            // Perceptual dB compression (-58 dB .. -6 dB mapped to 0.0 .. 1.0)
            let db = 20.0 * (level + 1e-6).log10();
            let normalized = ((db + 58.0) / 52.0).clamp(0.0, 1.0);
            raw_bands[b_idx] = normalized.powf(1.2);
        }

        // Smooth bands (fast attack, smooth exponential decay)
        let attack = 1.0 - (-dt * 34.0).exp();
        let decay = 1.0 - (-dt * 11.0).exp();
        for i in 0..NUM_BANDS {
            let target = raw_bands[i];
            let alpha = if target > self.features.bands[i] {
                attack
            } else {
                decay
            };
            self.features.bands[i] += (target - self.features.bands[i]) * alpha;
        }

        // Macro perceptual bands weighted across logarithmic octaves (with peak sensitivity)
        let sub_bass = macro_band(&raw_bands[0..4]);
        let bass = macro_band(&raw_bands[4..11]);
        let mids = macro_band(&raw_bands[11..22]);
        let highs = macro_band(&raw_bands[22..32]);

        self.features.sub_bass = smooth_val(self.features.sub_bass, sub_bass, dt, 30.0, 10.0);
        self.features.bass = smooth_val(self.features.bass, bass, dt, 32.0, 11.0);
        self.features.mids = smooth_val(self.features.mids, mids, dt, 26.0, 12.0);
        self.features.highs = smooth_val(self.features.highs, highs, dt, 28.0, 14.0);

        // Adaptive transient/beat detector on bass + sub-bass
        let low_energy = sub_bass * 0.55 + bass * 0.45;
        self.bass_avg = self.bass_avg * 0.94 + low_energy * 0.06;
        let beat_hit = if low_energy > self.bass_avg * 1.28 && low_energy > 0.14 {
            ((low_energy - self.bass_avg) * 2.4).clamp(0.25, 1.0)
        } else {
            0.0
        };

        if beat_hit > self.features.beat {
            self.features.beat = beat_hit;
        } else {
            self.features.beat *= (-dt * 7.5).exp();
        }

        self.features.energy = (self.features.sub_bass * 0.30
            + self.features.bass * 0.35
            + self.features.mids * 0.20
            + self.features.highs * 0.15)
            .clamp(0.0, 1.0);
    }

    pub fn features(&self) -> AudioFeatures {
        self.features
    }

    fn decay_towards_zero(&mut self, dt: f32) {
        let k = (-dt * 6.0).exp();
        self.features.sub_bass *= k;
        self.features.bass *= k;
        self.features.mids *= k;
        self.features.highs *= k;
        self.features.beat *= k;
        self.features.energy *= k;
        for b in &mut self.features.bands {
            *b *= k;
        }
    }
}

fn smooth_val(current: f32, target: f32, dt: f32, attack_hz: f32, decay_hz: f32) -> f32 {
    let rate = if target > current { attack_hz } else { decay_hz };
    let alpha = 1.0 - (-dt * rate).exp();
    current + (target - current) * alpha
}

fn macro_band(slice: &[f32]) -> f32 {
    if slice.is_empty() {
        return 0.0;
    }
    let avg = slice.iter().sum::<f32>() / slice.len() as f32;
    let peak = slice.iter().copied().fold(0.0f32, f32::max);
    (avg * 0.45 + peak * 0.55).clamp(0.0, 1.0)
}

fn compute_log_bands(sample_rate: f32, fft_size: usize, num_bands: usize) -> Vec<(usize, usize)> {
    let max_bin = fft_size / 2;
    let bin_hz = sample_rate / fft_size as f32;
    let min_freq = 24.0f32;
    let max_freq = (sample_rate * 0.45).min(16_000.0);

    (0..num_bands)
        .map(|i| {
            let t0 = i as f32 / num_bands as f32;
            let t1 = (i + 1) as f32 / num_bands as f32;
            let f0 = min_freq * (max_freq / min_freq).powf(t0);
            let f1 = min_freq * (max_freq / min_freq).powf(t1);
            let b0 = ((f0 / bin_hz).floor() as usize).clamp(1, max_bin - 1);
            let b1 = ((f1 / bin_hz).ceil() as usize).clamp(b0 + 1, max_bin);
            (b0, b1)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_distinguishes_bass_from_highs() {
        let sr = 48_000;
        let mut analyzer = SpectrumAnalyzer::new(sr);

        // Feed a pure 90 Hz bass sine wave over a few frames so attack smoothing settles
        let bass_wave: Vec<f32> = (0..FFT_SIZE)
            .map(|i| (TAU * 90.0 * i as f32 / sr as f32).sin() * 0.8)
            .collect();
        analyzer.push_samples(&bass_wave);
        for _ in 0..5 {
            analyzer.compute_fft(0.033);
        }
        assert!(analyzer.features.bass > 0.5, "bass={}", analyzer.features.bass);
        assert!(analyzer.features.highs < 0.05, "highs={}", analyzer.features.highs);

        // Feed a pure 7000 Hz treble sine wave
        let mut treble_analyzer = SpectrumAnalyzer::new(sr);
        let treble_wave: Vec<f32> = (0..FFT_SIZE)
            .map(|i| (TAU * 7000.0 * i as f32 / sr as f32).sin() * 0.8)
            .collect();
        treble_analyzer.push_samples(&treble_wave);
        for _ in 0..5 {
            treble_analyzer.compute_fft(0.033);
        }
        assert!(
            treble_analyzer.features.highs > 0.5,
            "highs={}",
            treble_analyzer.features.highs
        );
        assert!(
            treble_analyzer.features.bass < 0.05,
            "bass={}",
            treble_analyzer.features.bass
        );
    }

    #[test]
    fn silence_decays_smoothly() {
        let mut analyzer = SpectrumAnalyzer::new(48_000);
        analyzer.features.bass = 0.9;
        for _ in 0..30 {
            analyzer.update_from_tap(None, 0.033);
        }
        assert!(analyzer.features.bass < 0.05);
    }
}
