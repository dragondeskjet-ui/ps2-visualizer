pub mod audiotoolbox_decoder;
pub mod eq;
pub mod output;
pub mod player;
pub mod symphonia_decoder;

use std::path::Path;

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
    pub artwork: Option<Vec<u8>>,
}

/// Abstract audio decoder backend so Symphonia and macOS AudioToolbox (Dolby AC-3/E-AC-3)
/// share a uniform streaming interface.
pub trait AudioDecoder: Send {
    fn info(&self) -> &TrackInfo;

    /// Decodes the next packet into interleaved `f32` PCM frames in `out`.
    /// Returns `Ok(false)` on end-of-stream.
    fn next_samples(&mut self, out: &mut Vec<f32>) -> Result<bool>;

    /// Seeks to `seconds` from the start of the track. Returns the actual timestamp in seconds.
    fn seek(&mut self, seconds: f64) -> Result<f64>;
}

/// Opens an audio track using Symphonia first, falling back to macOS AudioToolbox
/// for Dolby Digital (AC-3 / E-AC-3) or Apple-native formats.
pub fn open_best_decoder(path: &Path) -> Result<Box<dyn AudioDecoder>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if matches!(ext.as_str(), "ac3" | "eac3") {
        return Ok(Box::new(audiotoolbox_decoder::AudioToolboxDecoder::open_path(
            path,
        )?));
    }

    match symphonia_decoder::SymphoniaDecoder::open_path(path) {
        Ok(dec) => Ok(Box::new(dec)),
        Err(symphonia_err) => {
            #[cfg(target_os = "macos")]
            {
                if let Ok(at_dec) = audiotoolbox_decoder::AudioToolboxDecoder::open_path(path) {
                    return Ok(Box::new(at_dec));
                }
            }
            Err(symphonia_err)
        }
    }
}
