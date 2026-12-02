pub mod output;
pub mod player;
pub mod symphonia_decoder;

use anyhow::Result;

/// Metadata and stream properties for an opened audio track.
#[derive(Debug, Clone)]
pub struct TrackInfo {
    pub path: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: usize,
    pub bits_per_sample: Option<u32>,
    pub duration_secs: Option<f64>,
}

/// Abstract audio decoder backend so Symphonia and future native backends (e.g. AudioToolbox Dolby)
/// share a uniform streaming interface.
pub trait AudioDecoder: Send {
    fn info(&self) -> &TrackInfo;

    /// Decodes the next packet into interleaved `f32` PCM frames in `out`.
    /// Returns `Ok(false)` on end-of-stream.
    fn next_samples(&mut self, out: &mut Vec<f32>) -> Result<bool>;

    /// Seeks to `seconds` from the start of the track. Returns the actual timestamp in seconds.
    fn seek(&mut self, seconds: f64) -> Result<f64>;
}
