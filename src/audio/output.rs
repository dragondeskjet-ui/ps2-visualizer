use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use anyhow::{Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SampleRate, Stream, StreamConfig};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

use super::eq::{EqProcessor, SharedEq};

/// Lock-free PCM tap for Phase 2 real-time FFT visualization.
pub type VizTapProducer = HeapProd<f32>;
pub type VizTapConsumer = HeapCons<f32>;

pub fn create_viz_tap(capacity_samples: usize) -> (VizTapProducer, VizTapConsumer) {
    HeapRb::<f32>::new(capacity_samples).split()
}

/// Shared atomic telemetry read by the UI and decoder without locks.
pub struct OutputTelemetry {
    pub paused: AtomicBool,
    /// Volume stored as f32 bits (linear 0.0..=1.0, mapped perceptually in callback).
    volume_bits: AtomicU32,
    /// Frames actually consumed by the audio hardware callback.
    pub played_frames: AtomicU64,
}

impl OutputTelemetry {
    pub fn new(initial_volume: f32) -> Self {
        Self {
            paused: AtomicBool::new(false),
            volume_bits: AtomicU32::new(initial_volume.clamp(0.0, 1.0).to_bits()),
            played_frames: AtomicU64::new(0),
        }
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume_bits
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }
}

/// CoreAudio output stream handle (kept on creator thread since `cpal::Stream` is `!Send`).
pub struct AudioOutput {
    _stream: Stream,
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: usize,
    pub telemetry: Arc<OutputTelemetry>,
}

/// Lock-free `Send` producer half passed to the background decoder thread.
pub struct AudioRingSink {
    producer: HeapProd<f32>,
    pub sample_rate: u32,
    pub channels: usize,
}

impl AudioOutput {
    pub fn open(
        preferred_sample_rate: u32,
        preferred_channels: usize,
        initial_volume: f32,
        shared_eq: Arc<SharedEq>,
        mut viz_tap: Option<VizTapProducer>,
    ) -> Result<(Self, AudioRingSink)> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| anyhow!("No se encontró ningún dispositivo de salida de audio"))?;

        let device_name = device
            .name()
            .unwrap_or_else(|_| "Dispositivo CoreAudio".to_string());

        let supported = device
            .supported_output_configs()
            .map_err(|e| anyhow!("No se pudieron consultar los formatos de salida: {e}"))?;

        let mut best_config: Option<(StreamConfig, u32)> = None;
        let target_channels = (preferred_channels.clamp(1, 2)) as u16;

        for range in supported {
            if range.sample_format() != SampleFormat::F32 {
                continue;
            }
            let min_r = range.min_sample_rate().0;
            let max_r = range.max_sample_rate().0;
            let chosen_rate = preferred_sample_rate.clamp(min_r, max_r);
            let rate_diff = chosen_rate.abs_diff(preferred_sample_rate);
            let ch_match = if range.channels() == target_channels { 0 } else { 1 };
            let score = rate_diff.saturating_mul(10) + ch_match;

            let cfg = range.with_sample_rate(SampleRate(chosen_rate)).config();
            match &best_config {
                Some((_, best_score)) if score >= *best_score => {}
                _ => best_config = Some((cfg, score)),
            }
        }

        let config = match best_config {
            Some((cfg, _)) => cfg,
            None => device
                .default_output_config()
                .map_err(|e| anyhow!("Sin configuración de salida por defecto: {e}"))?
                .config(),
        };

        let sample_rate = config.sample_rate.0;
        let channels = config.channels as usize;

        // ~250 ms lock-free ring buffer to absorb disk/decode spikes with low latency.
        let rb_capacity = ((sample_rate as usize) * channels) / 4;
        let (producer, mut consumer) = HeapRb::<f32>::new(rb_capacity.max(8192)).split();
        let telemetry = Arc::new(OutputTelemetry::new(initial_volume));
        let cb_telemetry = Arc::clone(&telemetry);
        let mut eq_proc = EqProcessor::new(sample_rate);

        let stream = device.build_output_stream(
            &config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                if cb_telemetry.paused.load(Ordering::Relaxed) {
                    data.fill(0.0);
                    return;
                }

                let gain = perceptual_gain(cb_telemetry.volume());
                let available = consumer.occupied_len();
                let to_read = available.min(data.len());

                if to_read > 0 {
                    let read = consumer.pop_slice(&mut data[..to_read]);
                    eq_proc.sync_if_needed(&shared_eq);
                    eq_proc.process_interleaved(&mut data[..read], channels);
                    for sample in &mut data[..read] {
                        *sample = soft_limit(*sample * gain);
                    }
                    if read < data.len() {
                        data[read..].fill(0.0);
                    }

                    // Push mono-mixed samples into the lock-free visualizer tap (drop if full).
                    if let Some(tap) = viz_tap.as_mut() {
                        for frame in data[..read].chunks_exact(channels) {
                            let mono = frame.iter().sum::<f32>() / channels as f32;
                            let _ = tap.try_push(mono);
                        }
                    }

                    let frames_played = (read / channels) as u64;
                    cb_telemetry
                        .played_frames
                        .fetch_add(frames_played, Ordering::Relaxed);
                } else {
                    data.fill(0.0);
                }
            },
            |err| {
                eprintln!("[CoreAudio] Error de stream: {err}");
            },
            None,
        )?;

        stream.play()?;

        let output = Self {
            _stream: stream,
            device_name,
            sample_rate,
            channels,
            telemetry,
        };
        let sink = AudioRingSink {
            producer,
            sample_rate,
            channels,
        };
        Ok((output, sink))
    }
}

impl AudioRingSink {
    pub fn free_samples(&self) -> usize {
        self.producer.vacant_len()
    }

    pub fn push_interleaved(&mut self, samples: &[f32]) -> usize {
        self.producer.push_slice(samples)
    }

    pub fn queued_frames(&self) -> usize {
        self.producer.occupied_len() / self.channels
    }
}

/// Maps linear slider `[0.0, 1.0]` to a natural perceptual curve (`v^2`).
#[inline]
pub fn perceptual_gain(linear: f32) -> f32 {
    let clamped = linear.clamp(0.0, 1.0);
    clamped * clamped
}

/// Transparent soft-limiter above 0.96 FS to avoid harsh digital clipping.
#[inline]
pub fn soft_limit(sample: f32) -> f32 {
    let abs = sample.abs();
    if abs <= 0.96 {
        sample
    } else {
        let sign = sample.signum();
        let excess = (abs - 0.96) / 0.04;
        sign * (0.96 + 0.04 * excess.tanh())
    }
}

/// Converts interleaved `src` (`src_channels`) into `dst_channels` (stereo/mono fold-down).
pub fn adapt_channels(src: &[f32], src_channels: usize, dst_channels: usize, out: &mut Vec<f32>) {
    out.clear();
    if src_channels == 0 || dst_channels == 0 {
        return;
    }
    if src_channels == dst_channels {
        out.extend_from_slice(src);
        return;
    }

    let frames = src.len() / src_channels;
    out.reserve(frames * dst_channels);

    for frame in src.chunks_exact(src_channels) {
        match (src_channels, dst_channels) {
            (1, 2) => {
                out.push(frame[0]);
                out.push(frame[0]);
            }
            (6, 2) => {
                // ITU-R BS.775 5.1 -> Stereo fold-down (FL, FR, FC, LFE, SL, SR)
                let c = frame[2] * 0.7071;
                let l = (frame[0] + c + frame[4] * 0.7071 + frame[3] * 0.5) * 0.7071;
                let r = (frame[1] + c + frame[5] * 0.7071 + frame[3] * 0.5) * 0.7071;
                out.push(l);
                out.push(r);
            }
            (8, 2) => {
                // 7.1 -> Stereo fold-down
                let c = frame[2] * 0.7071;
                let l = (frame[0] + c + frame[4] * 0.5 + frame[6] * 0.5 + frame[3] * 0.5) * 0.65;
                let r = (frame[1] + c + frame[5] * 0.5 + frame[7] * 0.5 + frame[3] * 0.5) * 0.65;
                out.push(l);
                out.push(r);
            }
            (_, 1) => {
                let mono = frame.iter().sum::<f32>() / src_channels as f32;
                out.push(mono);
            }
            (_, 2) => {
                out.push(frame[0]);
                out.push(frame[1]);
            }
            _ => {
                for ch in 0..dst_channels {
                    out.push(frame[ch % src_channels]);
                }
            }
        }
    }
}

/// Linear resampler used only when hardware does not support the file's native sample rate.
pub fn resample_linear(
    src: &[f32],
    channels: usize,
    src_rate: u32,
    dst_rate: u32,
    out: &mut Vec<f32>,
) {
    out.clear();
    if src_rate == dst_rate || src.is_empty() || channels == 0 {
        out.extend_from_slice(src);
        return;
    }

    let src_frames = src.len() / channels;
    if src_frames < 2 {
        out.extend_from_slice(src);
        return;
    }

    let ratio = src_rate as f64 / dst_rate as f64;
    let dst_frames = ((src_frames as f64) / ratio).round() as usize;
    out.reserve(dst_frames * channels);

    for i in 0..dst_frames {
        let pos = (i as f64) * ratio;
        let idx = (pos.floor() as usize).min(src_frames - 1);
        let next = (idx + 1).min(src_frames - 1);
        let frac = (pos - idx as f64) as f32;

        for ch in 0..channels {
            let a = src[idx * channels + ch];
            let b = src[next * channels + ch];
            out.push(a + (b - a) * frac);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perceptual_gain_and_soft_limiter_behave_safely() {
        assert_eq!(perceptual_gain(0.0), 0.0);
        assert!((perceptual_gain(0.5) - 0.25).abs() < 1e-6);
        assert_eq!(perceptual_gain(1.5), 1.0);

        assert!((soft_limit(0.5) - 0.5).abs() < 1e-6);
        assert!(soft_limit(3.0) <= 1.0);
        assert!(soft_limit(-3.0) >= -1.0);
    }

    #[test]
    fn adapts_mono_and_surround_to_stereo() {
        let mut out = Vec::new();
        adapt_channels(&[0.25, -0.5], 1, 2, &mut out);
        assert_eq!(out, vec![0.25, 0.25, -0.5, -0.5]);

        let surround = [0.4, -0.4, 0.2, 0.1, 0.1, -0.1];
        adapt_channels(&surround, 6, 2, &mut out);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn linear_resampler_preserves_duration_ratio() {
        let src: Vec<f32> = (0..4410).flat_map(|i| [i as f32, i as f32]).collect();
        let mut out = Vec::new();
        resample_linear(&src, 2, 44_100, 48_000, &mut out);
        assert_eq!(out.len(), 4800 * 2);
    }
}

