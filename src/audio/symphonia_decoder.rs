use std::fs::File;
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, CodecType, Decoder, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::{MetadataOptions, StandardTagKey};
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

use super::{AudioDecoder, TrackInfo};

pub struct SymphoniaDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    sample_buf: Option<SampleBuffer<f32>>,
    info: TrackInfo,
}

impl SymphoniaDecoder {
    /// Opens an audio file from disk using Symphonia (FLAC, ALAC, AAC, MP3, MP4/M4A, WAV, OGG).
    pub fn open_path(path: &Path) -> Result<Self> {
        let file = File::open(path)
            .with_context(|| format!("No se pudo abrir el archivo de audio: {}", path.display()))?;
        let ext = path.extension().and_then(|e| e.to_str());
        Self::open_source(Box::new(file), ext, path.display().to_string())
    }

    /// Opens an arbitrary `MediaSource` (useful for files or in-memory streams in tests).
    pub fn open_source(
        source: Box<dyn MediaSource>,
        extension_hint: Option<&str>,
        label: String,
    ) -> Result<Self> {
        let mss = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = extension_hint {
            hint.with_extension(ext);
        }

        let format_opts = FormatOptions {
            enable_gapless: true,
            ..Default::default()
        };
        let meta_opts = MetadataOptions::default();

        let mut probed = symphonia::default::get_probe()
            .format(&hint, mss, &format_opts, &meta_opts)
            .with_context(|| format!("Formato no reconocido o corrupto: {label}"))?;

        let (mut title, mut artist, mut album, mut artwork) = (None, None, None, None);
        if let Some(md) = probed.metadata.get()
            && let Some(rev) = md.current()
        {
            extract_tags(rev.tags(), &mut title, &mut artist, &mut album);
            if artwork.is_none()
                && let Some(vis) = rev.visuals().first()
            {
                artwork = Some(vis.data.to_vec());
            }
        }
        if let Some(rev) = probed.format.metadata().current() {
            extract_tags(rev.tags(), &mut title, &mut artist, &mut album);
            if artwork.is_none()
                && let Some(vis) = rev.visuals().first()
            {
                artwork = Some(vis.data.to_vec());
            }
        }

        let track = probed
            .format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| anyhow!("No se encontró ninguna pista de audio decodificable en {label}"))?;

        let track_id = track.id;
        let params = track.codec_params.clone();
        let codec_name = codec_label(params.codec);

        let sample_rate = params
            .sample_rate
            .ok_or_else(|| anyhow!("La pista no especifica frecuencia de muestreo"))?;
        let channels = params.channels.map(|c| c.count()).unwrap_or(2);
        let bits_per_sample = params.bits_per_sample;
        let duration_secs = params.n_frames.and_then(|frames| {
            params
                .time_base
                .map(|tb| tb.calc_time(frames))
                .map(|t| t.seconds as f64 + t.frac)
                .or_else(|| Some(frames as f64 / sample_rate as f64))
        });

        let decoder = symphonia::default::get_codecs()
            .make(&params, &DecoderOptions::default())
            .with_context(|| {
                format!(
                    "Códec '{codec_name}' no soportado aún por Symphonia (pistas Dolby AC-3/E-AC-3 se integrarán vía AudioToolbox en Fase 4)"
                )
            })?;

        let info = TrackInfo {
            path: label,
            title,
            artist,
            album,
            codec: codec_name,
            sample_rate,
            channels,
            bits_per_sample,
            duration_secs,
            artwork,
        };

        Ok(Self {
            format: probed.format,
            decoder,
            track_id,
            sample_buf: None,
            info,
        })
    }
}

impl AudioDecoder for SymphoniaDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }

    fn next_samples(&mut self, out: &mut Vec<f32>) -> Result<bool> {
        out.clear();

        loop {
            let packet = match self.format.next_packet() {
                Ok(packet) => packet,
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(false);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(err) => return Err(err.into()),
            };

            if packet.track_id() != self.track_id {
                continue;
            }

            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    let spec = *decoded.spec();
                    let needed_capacity = decoded.capacity() as u64;

                    let buf = self.sample_buf.get_or_insert_with(|| {
                        SampleBuffer::<f32>::new(needed_capacity, spec)
                    });

                    if buf.capacity() < decoded.frames() * spec.channels.count() {
                        *buf = SampleBuffer::<f32>::new(needed_capacity, spec);
                    }

                    buf.copy_interleaved_ref(decoded);
                    out.extend_from_slice(buf.samples());
                    return Ok(true);
                }
                Err(SymphoniaError::DecodeError(_)) => {
                    // Skip minor corrupt frames without aborting playback.
                    continue;
                }
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(false);
                }
                Err(err) => return Err(err.into()),
            }
        }
    }

    fn seek(&mut self, seconds: f64) -> Result<f64> {
        let clamped = seconds.max(0.0);
        let seeked = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: Time::from(clamped),
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|e| anyhow!("Error al hacer seek a {clamped:.2}s: {e}"))?;

        self.decoder.reset();
        self.sample_buf = None;

        if let Some(tb) = self
            .format
            .tracks()
            .iter()
            .find(|t| t.id == self.track_id)
            .and_then(|t| t.codec_params.time_base)
        {
            let t = tb.calc_time(seeked.actual_ts);
            Ok(t.seconds as f64 + t.frac)
        } else {
            Ok(clamped)
        }
    }
}

fn extract_tags(
    tags: &[symphonia::core::meta::Tag],
    title: &mut Option<String>,
    artist: &mut Option<String>,
    album: &mut Option<String>,
) {
    for tag in tags {
        match tag.std_key {
            Some(StandardTagKey::TrackTitle) if title.is_none() => {
                *title = Some(tag.value.to_string());
            }
            Some(StandardTagKey::Artist) if artist.is_none() => {
                *artist = Some(tag.value.to_string());
            }
            Some(StandardTagKey::Album) if album.is_none() => {
                *album = Some(tag.value.to_string());
            }
            _ => {}
        }
    }
}

fn codec_label(codec: CodecType) -> String {
    use symphonia::core::codecs::*;
    match codec {
        CODEC_TYPE_FLAC => "FLAC (Lossless)".to_string(),
        CODEC_TYPE_ALAC => "ALAC (Apple Lossless)".to_string(),
        CODEC_TYPE_AAC => "AAC".to_string(),
        CODEC_TYPE_MP3 => "MP3".to_string(),
        CODEC_TYPE_VORBIS => "Vorbis".to_string(),
        CODEC_TYPE_PCM_S16LE
        | CODEC_TYPE_PCM_S24LE
        | CODEC_TYPE_PCM_S32LE
        | CODEC_TYPE_PCM_F32LE
        | CODEC_TYPE_PCM_F64LE => "PCM (Lossless)".to_string(),
        other => format!("Codec({other:?})"),
    }
}

/// Validates that a file extension is recognized before probing if needed.
pub fn is_supported_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "flac" | "alac" | "m4a" | "mp4" | "aac" | "mp3" | "wav" | "ogg" | "oga" | "aiff" | "ac3"
            | "eac3"
    )
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn build_test_wav(sample_rate: u32, channels: u16, frames: usize) -> Vec<u8> {
        let bits_per_sample: u16 = 16;
        let byte_rate = sample_rate * (channels as u32) * (bits_per_sample as u32 / 8);
        let block_align = channels * (bits_per_sample / 8);
        let data_size = (frames * channels as usize * 2) as u32;
        let riff_size = 36 + data_size;

        let mut buf = Vec::with_capacity(44 + data_size as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&riff_size.to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&channels.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&bits_per_sample.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_size.to_le_bytes());

        for i in 0..frames {
            let t = i as f32 / sample_rate as f32;
            let sample = ((t * 440.0 * std::f32::consts::TAU).sin() * 16000.0) as i16;
            for _ in 0..channels {
                buf.extend_from_slice(&sample.to_le_bytes());
            }
        }
        buf
    }

    #[test]
    fn decodes_wav_and_seeks_accurately() {
        let wav = build_test_wav(48_000, 2, 48_000);
        let mut decoder =
            SymphoniaDecoder::open_source(Box::new(Cursor::new(wav)), Some("wav"), "test.wav".into())
                .expect("WAV debería abrirse");

        assert_eq!(decoder.info().sample_rate, 48_000);
        assert_eq!(decoder.info().channels, 2);

        let mut total_samples = 0usize;
        let mut packet_buf = Vec::new();
        while decoder.next_samples(&mut packet_buf).expect("decode ok") {
            total_samples += packet_buf.len();
        }
        assert_eq!(total_samples, 48_000 * 2);

        let seeked = decoder.seek(0.5).expect("seek ok");
        assert!((seeked - 0.5).abs() < 0.05);

        let mut after_seek = 0usize;
        while decoder.next_samples(&mut packet_buf).expect("decode ok") {
            after_seek += packet_buf.len();
        }
        assert!(after_seek > 40_000 && after_seek <= 52_000);
    }
}

