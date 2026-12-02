use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::Result;

use super::eq::SharedEq;
use super::output::{
    AudioOutput, AudioRingSink, OutputTelemetry, VizTapConsumer, VizTapProducer, adapt_channels,
    create_viz_tap, resample_linear,
};
use super::{AudioDecoder, TrackInfo, open_best_decoder};

enum DecoderCommand {
    Seek(f64),
    Stop,
}

#[derive(Debug, Clone)]
pub struct PlaybackSnapshot {
    pub track: TrackInfo,
    pub output_device: String,
    pub output_sample_rate: u32,
    pub output_channels: usize,
    pub position_secs: f64,
    pub paused: bool,
    pub volume: f32,
    pub finished: bool,
    pub last_error: Option<String>,
}

pub struct HiFiPlayer {
    _output: AudioOutput,
    track: TrackInfo,
    output_device: String,
    output_sample_rate: u32,
    output_channels: usize,
    telemetry: Arc<OutputTelemetry>,
    seek_base_ms: Arc<AtomicU64>,
    finished: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
    cmd_tx: mpsc::Sender<DecoderCommand>,
    worker: Option<JoinHandle<()>>,
}

impl HiFiPlayer {
    /// Opens an audio file (Symphonia or macOS AudioToolbox for Dolby AC-3/E-AC-3)
    /// and immediately starts Hi-Fi playback.
    pub fn play_file(
        path: &Path,
        initial_volume: f32,
        shared_eq: Arc<SharedEq>,
    ) -> Result<(Self, VizTapConsumer)> {
        let mut decoder = open_best_decoder(path)?;
        let info = decoder.info().clone();

        let (viz_prod, viz_cons) = create_viz_tap(16_384);
        let (output, sink) = AudioOutput::open(
            info.sample_rate,
            info.channels,
            initial_volume,
            shared_eq,
            Some(viz_prod),
        )?;

        let output_device = output.device_name.clone();
        let output_sample_rate = output.sample_rate;
        let output_channels = output.channels;
        let telemetry = Arc::clone(&output.telemetry);
        let seek_base_ms = Arc::new(AtomicU64::new(0));
        let finished = Arc::new(AtomicBool::new(false));
        let last_error = Arc::new(Mutex::new(None));

        let (cmd_tx, cmd_rx) = mpsc::channel::<DecoderCommand>();

        let worker_telemetry = Arc::clone(&telemetry);
        let worker_seek_base = Arc::clone(&seek_base_ms);
        let worker_finished = Arc::clone(&finished);
        let worker_error = Arc::clone(&last_error);
        let track_clone = info.clone();

        let worker = thread::Builder::new()
            .name("hifi-decoder".to_string())
            .spawn(move || {
                decoder_loop(
                    decoder.as_mut(),
                    sink,
                    &track_clone,
                    worker_telemetry,
                    worker_seek_base,
                    worker_finished,
                    worker_error,
                    cmd_rx,
                );
            })?;

        Ok((
            Self {
                _output: output,
                track: info,
                output_device,
                output_sample_rate,
                output_channels,
                telemetry,
                seek_base_ms,
                finished,
                last_error,
                cmd_tx,
                worker: Some(worker),
            },
            viz_cons,
        ))
    }

    pub fn toggle_pause(&self) -> bool {
        let prev = self.telemetry.paused.load(Ordering::Relaxed);
        let next = !prev;
        self.telemetry.paused.store(next, Ordering::Relaxed);
        next
    }

    pub fn set_paused(&self, paused: bool) {
        self.telemetry.paused.store(paused, Ordering::Relaxed);
    }

    pub fn set_volume(&self, volume: f32) {
        self.telemetry.set_volume(volume);
    }

    pub fn volume(&self) -> f32 {
        self.telemetry.volume()
    }

    pub fn seek(&self, seconds: f64) {
        let _ = self.cmd_tx.send(DecoderCommand::Seek(seconds));
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        let base_secs = self.seek_base_ms.load(Ordering::Relaxed) as f64 / 1000.0;
        let played_frames = self.telemetry.played_frames.load(Ordering::Relaxed);
        let played_secs = played_frames as f64 / self.output_sample_rate as f64;

        PlaybackSnapshot {
            track: self.track.clone(),
            output_device: self.output_device.clone(),
            output_sample_rate: self.output_sample_rate,
            output_channels: self.output_channels,
            position_secs: base_secs + played_secs,
            paused: self.telemetry.paused.load(Ordering::Relaxed),
            volume: self.telemetry.volume(),
            finished: self.finished.load(Ordering::Relaxed),
            last_error: self.last_error.lock().ok().and_then(|e| e.clone()),
        }
    }

    pub fn stop(&mut self) {
        let _ = self.cmd_tx.send(DecoderCommand::Stop);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for HiFiPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(clippy::too_many_arguments)]
fn decoder_loop(
    decoder: &mut dyn AudioDecoder,
    mut sink: AudioRingSink,
    info: &TrackInfo,
    telemetry: Arc<OutputTelemetry>,
    seek_base_ms: Arc<AtomicU64>,
    finished: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
    cmd_rx: mpsc::Receiver<DecoderCommand>,
) {
    let mut raw_buf = Vec::<f32>::with_capacity(8192);
    let mut ch_buf = Vec::<f32>::with_capacity(8192);
    let mut resampled_buf = Vec::<f32>::with_capacity(8192);
    let mut pending = Vec::<f32>::new();
    let mut pending_offset = 0usize;
    let mut eof = false;

    loop {
        // Process any pending control commands without blocking.
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                DecoderCommand::Stop => return,
                DecoderCommand::Seek(target_secs) => {
                    match decoder.seek(target_secs) {
                        Ok(actual_secs) => {
                            seek_base_ms.store((actual_secs * 1000.0) as u64, Ordering::Relaxed);
                            telemetry.played_frames.store(0, Ordering::Relaxed);
                            pending.clear();
                            pending_offset = 0;
                            eof = false;
                            finished.store(false, Ordering::Relaxed);
                        }
                        Err(err) => {
                            if let Ok(mut guard) = last_error.lock() {
                                *guard = Some(err.to_string());
                            }
                        }
                    }
                }
            }
        }

        if telemetry.paused.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(10));
            continue;
        }

        // Flush pending audio into the lock-free ring buffer first.
        if pending_offset < pending.len() {
            let free = sink.free_samples();
            if free > 0 {
                let to_push = (pending.len() - pending_offset).min(free);
                let pushed =
                    sink.push_interleaved(&pending[pending_offset..pending_offset + to_push]);
                pending_offset += pushed;
                if pending_offset >= pending.len() {
                    pending.clear();
                    pending_offset = 0;
                }
            } else {
                thread::sleep(Duration::from_millis(5));
            }
            continue;
        }

        if eof {
            if sink.queued_frames() == 0 {
                finished.store(true, Ordering::Relaxed);
                thread::sleep(Duration::from_millis(20));
            } else {
                thread::sleep(Duration::from_millis(10));
            }
            continue;
        }

        // Decode next packet and adapt channels / sample rate only if needed.
        match decoder.next_samples(&mut raw_buf) {
            Ok(true) => {
                if raw_buf.is_empty() {
                    continue;
                }

                adapt_channels(&raw_buf, info.channels, sink.channels, &mut ch_buf);
                if info.sample_rate != sink.sample_rate {
                    resample_linear(
                        &ch_buf,
                        sink.channels,
                        info.sample_rate,
                        sink.sample_rate,
                        &mut resampled_buf,
                    );
                    std::mem::swap(&mut pending, &mut resampled_buf);
                } else {
                    std::mem::swap(&mut pending, &mut ch_buf);
                }
                pending_offset = 0;
            }
            Ok(false) => {
                eof = true;
            }
            Err(err) => {
                if let Ok(mut guard) = last_error.lock() {
                    *guard = Some(err.to_string());
                }
                eof = true;
            }
        }
    }
}

/// Kept public for Phase 2 wiring tests.
#[allow(dead_code)]
fn _tap_type_check(_p: VizTapProducer, _c: VizTapConsumer) {}
