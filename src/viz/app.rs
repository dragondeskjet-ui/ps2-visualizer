use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

use crate::audio::output::VizTapConsumer;
use crate::audio::player::HiFiPlayer;

use super::fft::SpectrumAnalyzer;
use super::renderer::ParticleRenderer;

const PRESET_NAMES: [&str; 3] = ["PS2 Nebula Core", "Cyber Vortex", "Aurora Ribbon"];

pub fn run_visualizer_app(initial_track: Option<PathBuf>) -> Result<()> {
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = VisualizerApp::new(initial_track);
    event_loop.run_app(&mut app)?;
    Ok(())
}

struct VisualizerApp {
    initial_track: Option<PathBuf>,
    window: Option<Arc<Window>>,
    renderer: Option<ParticleRenderer>,
    player: Option<HiFiPlayer>,
    viz_tap: Option<VizTapConsumer>,
    analyzer: SpectrumAnalyzer,
    volume: f32,
    start_time: Instant,
    last_frame: Instant,
    last_title_update: Instant,
}

impl VisualizerApp {
    fn new(initial_track: Option<PathBuf>) -> Self {
        let now = Instant::now();
        Self {
            initial_track,
            window: None,
            renderer: None,
            player: None,
            viz_tap: None,
            analyzer: SpectrumAnalyzer::new(48_000),
            volume: 0.85,
            start_time: now,
            last_frame: now,
            last_title_update: now,
        }
    }

    fn load_track(&mut self, path: &Path) {
        if let Some(mut old) = self.player.take() {
            old.stop();
        }
        self.viz_tap = None;

        match HiFiPlayer::play_file(path, self.volume) {
            Ok((player, tap)) => {
                let snap = player.snapshot();
                self.analyzer.set_sample_rate(snap.output_sample_rate);
                self.player = Some(player);
                self.viz_tap = Some(tap);
                self.update_window_title();
            }
            Err(err) => {
                eprintln!("[Audio] Error al abrir '{}': {err:#}", path.display());
                if let Some(w) = &self.window {
                    w.set_title(&format!("PS2 Visualizer — Error: {err}"));
                }
            }
        }
    }

    fn update_window_title(&self) {
        let Some(window) = &self.window else {
            return;
        };
        let preset_idx = self
            .renderer
            .as_ref()
            .map(|r| r.preset as usize)
            .unwrap_or(0);
        let preset_name = PRESET_NAMES.get(preset_idx).copied().unwrap_or("PS2");

        if let Some(player) = &self.player {
            let snap = player.snapshot();
            let title = snap.track.title.as_deref().unwrap_or(&snap.track.path);
            let status = if snap.paused { "PAUSA" } else { "▶" };
            let pos = format_mmss(snap.position_secs);
            let dur = snap
                .track
                .duration_secs
                .map(format_mmss)
                .unwrap_or_else(|| "--:--".to_string());
            window.set_title(&format!(
                "{status} {title} [{pos}/{dur}] • {} {}Hz • {preset_name} (1-3)",
                snap.track.codec, snap.output_sample_rate
            ));
        } else {
            window.set_title(&format!(
                "PS2 Visualizer Hi-Fi • Arrastra FLAC/ALAC/MP3/M4A/WAV aquí • {preset_name} (1-3)"
            ));
        }
    }
}

impl ApplicationHandler for VisualizerApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let attrs = Window::default_attributes()
            .with_title("PS2 Visualizer Hi-Fi • Arrastra una canción aquí")
            .with_inner_size(LogicalSize::new(1180.0, 740.0))
            .with_min_inner_size(LogicalSize::new(640.0, 420.0));

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                eprintln!("No se pudo crear la ventana: {err}");
                event_loop.exit();
                return;
            }
        };

        let renderer = match ParticleRenderer::new(Arc::clone(&window)) {
            Ok(r) => r,
            Err(err) => {
                eprintln!("No se pudo inicializar Metal/wgpu: {err:#}");
                event_loop.exit();
                return;
            }
        };

        self.window = Some(Arc::clone(&window));
        self.renderer = Some(renderer);

        if let Some(track) = self.initial_track.take() {
            self.load_track(&track);
        } else {
            self.update_window_title();
        }

        window.request_redraw();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                if let Some(mut p) = self.player.take() {
                    p.stop();
                }
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(new_size.width, new_size.height);
                }
            }
            WindowEvent::DroppedFile(path) => {
                self.load_track(&path);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match &event.logical_key {
                    Key::Named(NamedKey::Escape) => {
                        if let Some(mut p) = self.player.take() {
                            p.stop();
                        }
                        event_loop.exit();
                    }
                    Key::Named(NamedKey::Space) => {
                        if let Some(p) = &self.player {
                            p.toggle_pause();
                            self.update_window_title();
                        }
                    }
                    Key::Named(NamedKey::ArrowUp) => {
                        self.volume = (self.volume + 0.08).min(1.0);
                        if let Some(p) = &self.player {
                            p.set_volume(self.volume);
                        }
                    }
                    Key::Named(NamedKey::ArrowDown) => {
                        self.volume = (self.volume - 0.08).max(0.0);
                        if let Some(p) = &self.player {
                            p.set_volume(self.volume);
                        }
                    }
                    Key::Named(NamedKey::ArrowRight) => {
                        if let Some(p) = &self.player {
                            let pos = p.snapshot().position_secs;
                            p.seek(pos + 5.0);
                        }
                    }
                    Key::Named(NamedKey::ArrowLeft) => {
                        if let Some(p) = &self.player {
                            let pos = p.snapshot().position_secs;
                            p.seek((pos - 5.0).max(0.0));
                        }
                    }
                    Key::Character(ch) => match ch.as_str() {
                        "1" => {
                            if let Some(r) = &mut self.renderer {
                                r.preset = 0;
                                self.update_window_title();
                            }
                        }
                        "2" => {
                            if let Some(r) = &mut self.renderer {
                                r.preset = 1;
                                self.update_window_title();
                            }
                        }
                        "3" => {
                            if let Some(r) = &mut self.renderer {
                                r.preset = 2;
                                self.update_window_title();
                            }
                        }
                        "+" | "=" => {
                            self.volume = (self.volume + 0.08).min(1.0);
                            if let Some(p) = &self.player {
                                p.set_volume(self.volume);
                            }
                        }
                        "-" => {
                            self.volume = (self.volume - 0.08).max(0.0);
                            if let Some(p) = &self.player {
                                p.set_volume(self.volume);
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.1);
                self.last_frame = now;
                let elapsed = (now - self.start_time).as_secs_f32();

                let features = self.analyzer.update_from_tap(self.viz_tap.as_mut(), dt);

                if let Some(renderer) = &mut self.renderer {
                    match renderer.render(elapsed, &features) {
                        Ok(()) => {}
                        Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                            if let Some(w) = &self.window {
                                let size = w.inner_size();
                                renderer.resize(size.width, size.height);
                            }
                        }
                        Err(wgpu::SurfaceError::OutOfMemory) => {
                            event_loop.exit();
                            return;
                        }
                        Err(wgpu::SurfaceError::Timeout) => {}
                    }
                }

                if (now - self.last_title_update).as_secs_f32() >= 0.35 {
                    self.last_title_update = now;
                    self.update_window_title();
                }

                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            _ => {}
        }
    }
}

fn format_mmss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}
