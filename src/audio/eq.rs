use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

pub const EQ_BANDS: usize = 10;
pub const EQ_FREQS: [f32; EQ_BANDS] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
pub const EQ_LABELS: [&str; EQ_BANDS] = [
    "31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqPreset {
    Flat,
    Ps2BassBoost,
    WarmVinyl,
    VocalClarity,
    Electronic,
}

impl EqPreset {
    pub const ALL: [EqPreset; 5] = [
        EqPreset::Flat,
        EqPreset::Ps2BassBoost,
        EqPreset::WarmVinyl,
        EqPreset::VocalClarity,
        EqPreset::Electronic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EqPreset::Flat => "Flat (Bit-Accurate)",
            EqPreset::Ps2BassBoost => "PS2 Bass",
            EqPreset::WarmVinyl => "Warm Vinyl",
            EqPreset::VocalClarity => "Vocal",
            EqPreset::Electronic => "Electronic",
        }
    }

    pub fn gains_db(self) -> [f32; EQ_BANDS] {
        match self {
            EqPreset::Flat => [0.0; EQ_BANDS],
            EqPreset::Ps2BassBoost => [5.5, 6.0, 4.0, 1.5, -0.5, 0.0, 1.5, 2.5, 3.0, 2.0],
            EqPreset::WarmVinyl => [3.5, 3.0, 2.0, 1.0, 0.5, 0.0, -1.0, -1.5, -2.0, -2.5],
            EqPreset::VocalClarity => [-2.0, -1.5, -0.5, 1.0, 2.5, 4.0, 4.5, 3.0, 1.0, 0.0],
            EqPreset::Electronic => [4.5, 5.0, 2.5, 0.0, -1.5, 0.5, 2.5, 4.0, 4.5, 3.5],
        }
    }
}

/// Lock-free EQ parameters shared between UI and audio callback.
pub struct SharedEq {
    enabled: AtomicBool,
    gains_db_bits: [AtomicU32; EQ_BANDS],
    version: AtomicU64,
}

impl SharedEq {
    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            gains_db_bits: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            version: AtomicU64::new(1),
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
        self.version.fetch_add(1, Ordering::Release);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn set_band_db(&self, idx: usize, db: f32) {
        if idx < EQ_BANDS {
            let clamped = db.clamp(-12.0, 12.0);
            self.gains_db_bits[idx].store(clamped.to_bits(), Ordering::Relaxed);
            self.version.fetch_add(1, Ordering::Release);
        }
    }

    pub fn set_preset(&self, preset: EqPreset) {
        let gains = preset.gains_db();
        for (i, &g) in gains.iter().enumerate() {
            self.gains_db_bits[i].store(g.to_bits(), Ordering::Relaxed);
        }
        self.enabled.store(preset != EqPreset::Flat, Ordering::Relaxed);
        self.version.fetch_add(1, Ordering::Release);
    }

    pub fn gains_db(&self) -> [f32; EQ_BANDS] {
        std::array::from_fn(|i| f32::from_bits(self.gains_db_bits[i].load(Ordering::Relaxed)))
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }
}

impl Default for SharedEq {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl Biquad {
    fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    /// Audio EQ Cookbook peaking EQ filter.
    fn peaking(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.05 || freq >= sample_rate * 0.48 {
            return Self::identity();
        }
        let a = 10.0f32.powf(gain_db / 40.0);
        let w0 = TAU * freq / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    #[inline]
    fn process_sample(&mut self, ch: usize, x: f32) -> f32 {
        let ch = ch.min(1);
        let y = self.b0 * x + self.z1[ch];
        self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
        self.z2[ch] = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct EqProcessor {
    sample_rate: f32,
    last_version: u64,
    active: bool,
    filters: [Biquad; EQ_BANDS],
}

impl EqProcessor {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000) as f32,
            last_version: 0,
            active: false,
            filters: [Biquad::identity(); EQ_BANDS],
        }
    }

    pub fn sync_if_needed(&mut self, shared: &SharedEq) {
        let ver = shared.version();
        if ver == self.last_version {
            return;
        }
        self.last_version = ver;

        let enabled = shared.is_enabled();
        let gains = shared.gains_db();
        let any_nonzero = gains.iter().any(|&g| g.abs() >= 0.05);
        self.active = enabled && any_nonzero;

        if self.active {
            for (i, &freq) in EQ_FREQS.iter().enumerate() {
                let mut next = Biquad::peaking(self.sample_rate, freq, 1.414, gains[i]);
                next.z1 = self.filters[i].z1;
                next.z2 = self.filters[i].z2;
                self.filters[i] = next;
            }
        }
    }

    /// Processes interleaved samples in place. Zero-cost no-op when flat or bypassed.
    #[inline]
    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        if !self.active || channels == 0 {
            return;
        }
        for frame in samples.chunks_exact_mut(channels) {
            for (ch, sample) in frame.iter_mut().enumerate() {
                let mut x = *sample;
                for f in &mut self.filters {
                    x = f.process_sample(ch, x);
                }
                *sample = x;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_eq_is_bit_accurate_passthrough() {
        let shared = SharedEq::new();
        let mut proc = EqProcessor::new(48_000);
        proc.sync_if_needed(&shared);

        let orig = vec![0.125f32, -0.375, 0.75, -0.9];
        let mut buf = orig.clone();
        proc.process_interleaved(&mut buf, 2);
        assert_eq!(buf, orig);
    }

    #[test]
    fn eq_bass_boost_increases_62hz_energy() {
        let shared = SharedEq::new();
        shared.set_enabled(true);
        shared.set_band_db(1, 9.0); // +9 dB at 62 Hz

        let mut proc = EqProcessor::new(48_000);
        proc.sync_if_needed(&shared);

        let mut buf: Vec<f32> = (0..4096)
            .flat_map(|i| {
                let s = (TAU * 62.0 * i as f32 / 48_000.0).sin() * 0.25;
                [s, s]
            })
            .collect();
        let in_rms = rms(&buf[2048..]);
        proc.process_interleaved(&mut buf, 2);
        let out_rms = rms(&buf[2048..]);
        assert!(out_rms > in_rms * 2.0, "in={in_rms}, out={out_rms}");
    }

    fn rms(slice: &[f32]) -> f32 {
        (slice.iter().map(|&x| x * x).sum::<f32>() / slice.len() as f32).sqrt()
    }
}
