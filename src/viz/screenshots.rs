use std::f32::consts::TAU;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use image::{ImageFormat, Rgba, RgbaImage};

use crate::audio::TrackInfo;
use crate::audio::eq::{EqPreset, SharedEq};
use crate::audio::player::PlaybackSnapshot;
use crate::ui::liquid_glass::LiquidGlassUi;

use super::fft::{AudioFeatures, FFT_SIZE, SpectrumAnalyzer};
use super::renderer::ParticleRenderer;

/// Renders 4 high-resolution showcase screenshots of the 3D Metal particle modes
/// and Liquid Glass HUD into `out_dir`.
pub fn capture_all(out_dir: &Path) -> Result<()> {
    let width = 1440u32;
    let height = 900u32;
    let ppp = 1.25f32;

    let mut renderer = ParticleRenderer::new_headless(width, height)?;
    let mut egui_renderer = egui_wgpu::Renderer::new(
        renderer.device(),
        renderer.surface_format(),
        None,
        1,
        false,
    );
    let egui_ctx = egui::Context::default();
    egui_ctx.style_mut(|s| s.animation_time = 0.0);
    let mut ui = LiquidGlassUi::new();
    let shared_eq = Arc::new(SharedEq::new());

    // Generate vibrant procedural album cover art
    let artwork_bytes = generate_cover_art_png()?;
    ui.set_artwork(&egui_ctx, Some(&artwork_bytes));

    ui.queue = vec![
        PathBuf::from("01 - Midnight Resonance (96kHz).flac"),
        PathBuf::from("02 - Emotion Engine Drift.alac"),
        PathBuf::from("03 - Neon Horizon (Dolby 5.1).ac3"),
        PathBuf::from("04 - Glass Pulse.m4a"),
    ];
    ui.current_index = Some(0);

    let features = synthesize_musical_features();

    let snapshot_flac = PlaybackSnapshot {
        track: TrackInfo {
            path: "Midnight Resonance.flac".into(),
            title: Some("Midnight Resonance".into()),
            artist: Some("Aether Soundlab".into()),
            album: Some("Emotion Engine Sessions".into()),
            codec: "FLAC (Lossless)".into(),
            sample_rate: 96_000,
            channels: 2,
            bits_per_sample: Some(24),
            duration_secs: Some(264.0),
            artwork: None,
        },
        output_device: "MacBook Pro Speakers".into(),
        output_sample_rate: 96_000,
        output_channels: 2,
        position_secs: 87.0,
        paused: false,
        volume: 0.86,
        finished: false,
        last_error: None,
    };

    let snapshot_dolby = PlaybackSnapshot {
        track: TrackInfo {
            path: "Neon Horizon.ac3".into(),
            title: Some("Neon Horizon (Dolby 5.1)".into()),
            artist: Some("Kuroshio".into()),
            album: Some("Deep Space Acoustics".into()),
            codec: "Dolby Digital (AC-3)".into(),
            sample_rate: 48_000,
            channels: 6,
            bits_per_sample: Some(32),
            duration_secs: Some(312.0),
            artwork: None,
        },
        output_device: "MacBook Pro Speakers".into(),
        output_sample_rate: 48_000,
        output_channels: 2,
        position_secs: 142.0,
        paused: false,
        volume: 0.86,
        finished: false,
        last_error: None,
    };

    // Warm up 2 egui layout frames and sync initial font/artwork textures
    for _ in 0..2 {
        let raw_input = make_raw_input(width, height, ppp);
        let out = egui_ctx.run(raw_input, |ctx| {
            let _ = ui.render(
                ctx,
                0.016,
                Some(&snapshot_flac),
                &features,
                &shared_eq,
                0,
                0.86,
            );
        });
        renderer.sync_egui_textures(&mut egui_renderer, &out.textures_delta);
    }

    // 1. PS2 Nebula Core + Liquid Glass HUD + Album Art
    renderer.preset = 0;
    renderer.cam_yaw_offset = 0.45;
    renderer.cam_pitch = 0.24;
    renderer.cam_distance = 5.9;
    ui.show_eq = false;
    ui.show_queue = false;
    render_shot(
        &out_dir.join("01-ps2-nebula-hud.png"),
        &mut renderer,
        &mut egui_renderer,
        &egui_ctx,
        &mut ui,
        &shared_eq,
        Some(&snapshot_flac),
        &features,
        width,
        height,
        ppp,
        2.4,
        true,
    )?;

    // 2. Cyber Vortex + 10-Band Hi-Fi EQ Drawer
    renderer.preset = 1;
    renderer.cam_yaw_offset = 0.15;
    renderer.cam_pitch = 0.08;
    renderer.cam_distance = 5.4;
    shared_eq.set_preset(EqPreset::Ps2BassBoost);
    ui.show_eq = true;
    ui.show_queue = false;
    render_shot(
        &out_dir.join("02-cyber-vortex-eq.png"),
        &mut renderer,
        &mut egui_renderer,
        &egui_ctx,
        &mut ui,
        &shared_eq,
        Some(&snapshot_flac),
        &features,
        width,
        height,
        ppp,
        4.1,
        true,
    )?;

    // 3. Aurora Ribbon + Playlist Queue + Dolby AC-3 Telemetry
    renderer.preset = 2;
    renderer.cam_yaw_offset = 0.72;
    renderer.cam_pitch = 0.22;
    renderer.cam_distance = 6.3;
    shared_eq.set_preset(EqPreset::Flat);
    ui.current_index = Some(2);
    ui.show_eq = false;
    ui.show_queue = true;
    render_shot(
        &out_dir.join("03-aurora-ribbon-queue.png"),
        &mut renderer,
        &mut egui_renderer,
        &egui_ctx,
        &mut ui,
        &shared_eq,
        Some(&snapshot_dolby),
        &features,
        width,
        height,
        ppp,
        6.8,
        true,
    )?;

    // 4. Quantum Galaxy (Pure Immersive 3D Mode, HUD auto-hidden)
    renderer.preset = 3;
    renderer.cam_yaw_offset = 0.25;
    renderer.cam_pitch = 0.58;
    renderer.cam_distance = 5.6;
    render_shot(
        &out_dir.join("04-quantum-galaxy-immersive.png"),
        &mut renderer,
        &mut egui_renderer,
        &egui_ctx,
        &mut ui,
        &shared_eq,
        Some(&snapshot_flac),
        &features,
        width,
        height,
        ppp,
        8.5,
        false,
    )?;

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_shot(
    path: &Path,
    renderer: &mut ParticleRenderer,
    egui_renderer: &mut egui_wgpu::Renderer,
    egui_ctx: &egui::Context,
    ui: &mut LiquidGlassUi,
    shared_eq: &Arc<SharedEq>,
    snapshot: Option<&PlaybackSnapshot>,
    features: &AudioFeatures,
    width: u32,
    height: u32,
    ppp: f32,
    elapsed: f32,
    show_hud: bool,
) -> Result<()> {
    let screen_desc = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [width, height],
        pixels_per_point: ppp,
    };

    if show_hud {
        ui.hud_alpha = 1.0;
        ui.notify_interaction();
        let preset = renderer.preset;
        // Run 2 layout passes when drawer visibility changes so egui settles Area bounds
        let mut last_output = None;
        for _ in 0..2 {
            let raw_input = make_raw_input(width, height, ppp);
            let output = egui_ctx.run(raw_input, |ctx| {
                let _ = ui.render(ctx, 0.016, snapshot, features, shared_eq, preset, 0.86);
            });
            renderer.sync_egui_textures(egui_renderer, &output.textures_delta);
            last_output = Some(output);
        }
        let output = last_output.expect("egui output");
        let paint_jobs = egui_ctx.tessellate(output.shapes, ppp);
        let empty_delta = egui::TexturesDelta::default();
        renderer.render_to_png(
            path,
            elapsed,
            features,
            egui_renderer,
            &paint_jobs,
            &empty_delta,
            &screen_desc,
        )
    } else {
        let empty_delta = egui::TexturesDelta::default();
        renderer.render_to_png(
            path,
            elapsed,
            features,
            egui_renderer,
            &[],
            &empty_delta,
            &screen_desc,
        )
    }
}

fn make_raw_input(width: u32, height: u32, ppp: f32) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width as f32 / ppp, height as f32 / ppp),
        )),
        ..Default::default()
    }
}

fn synthesize_musical_features() -> AudioFeatures {
    let sr = 48_000;
    let mut analyzer = SpectrumAnalyzer::new(sr);
    let freqs = [55.0f32, 110.0, 220.0, 440.0, 880.0, 1760.0, 3520.0, 6800.0];
    let amps = [0.75f32, 0.65, 0.45, 0.40, 0.35, 0.28, 0.25, 0.22];

    let wave: Vec<f32> = (0..FFT_SIZE)
        .map(|i| {
            let t = i as f32 / sr as f32;
            freqs
                .iter()
                .zip(amps.iter())
                .map(|(&f, &a)| (TAU * f * t).sin() * a)
                .sum::<f32>()
                * 0.35
        })
        .collect();

    analyzer.push_samples(&wave);
    for _ in 0..8 {
        analyzer.compute_fft(0.033);
    }
    let mut feat = analyzer.features();
    feat.beat = 0.72;
    feat
}

fn generate_cover_art_png() -> Result<Vec<u8>> {
    let size = 128u32;
    let mut img = RgbaImage::new(size, size);
    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 / size as f32) * 2.0 - 1.0;
            let ny = (y as f32 / size as f32) * 2.0 - 1.0;
            let r = (nx * nx + ny * ny).sqrt();
            let glow = (-r * r * 3.8).exp();
            let ring = (-((r - 0.58) * 14.0).powi(2)).exp();
            let red = (18.0 + ring * 135.0 + glow * 90.0).clamp(0.0, 255.0) as u8;
            let green = (36.0 + glow * 185.0 + ring * 120.0).clamp(0.0, 255.0) as u8;
            let blue = (92.0 + glow * 163.0 + (1.0 - r).max(0.0) * 90.0).clamp(0.0, 255.0) as u8;
            img.put_pixel(x, y, Rgba([red, green, blue, 255]));
        }
    }
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)?;
    Ok(cursor.into_inner())
}
