use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
#[cfg(target_os = "macos")]
use winit::platform::macos::WindowAttributesExtMacOS;
use winit::window::{Window, WindowId};

use crate::audio::eq::SharedEq;
use crate::audio::output::VizTapConsumer;
use crate::audio::player::HiFiPlayer;
use crate::audio::symphonia_decoder::is_supported_extension;
use crate::ui::liquid_glass::{LiquidGlassUi, UiAction};

use super::fft::SpectrumAnalyzer;
use super::renderer::ParticleRenderer;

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
    egui_ctx: egui::Context,
    egui_state: Option<egui_winit::State>,
    egui_renderer: Option<egui_wgpu::Renderer>,
    ui: LiquidGlassUi,
    shared_eq: Arc<SharedEq>,
    player: Option<HiFiPlayer>,
    viz_tap: Option<VizTapConsumer>,
    analyzer: SpectrumAnalyzer,
    volume: f32,
    start_time: Instant,
    last_frame: Instant,
    occluded: bool,
    mouse_dragging: bool,
    last_cursor: Option<(f64, f64)>,
}

impl VisualizerApp {
    fn new(initial_track: Option<PathBuf>) -> Self {
        let now = Instant::now();
        Self {
            initial_track,
            window: None,
            renderer: None,
            egui_ctx: egui::Context::default(),
            egui_state: None,
            egui_renderer: None,
            ui: LiquidGlassUi::new(),
            shared_eq: Arc::new(SharedEq::new()),
            player: None,
            viz_tap: None,
            analyzer: SpectrumAnalyzer::new(48_000),
            volume: 0.85,
            start_time: now,
            last_frame: now,
            occluded: false,
            mouse_dragging: false,
            last_cursor: None,
        }
    }

    fn enqueue_paths(&mut self, paths: Vec<PathBuf>, play_first_added: bool) {
        let mut added = Vec::new();
        for p in paths {
            if p.is_dir() {
                collect_audio_files(&p, &mut added);
            } else if p.is_file() {
                added.push(p);
            }
        }

        if added.is_empty() {
            return;
        }

        let first_new_idx = self.ui.queue.len();
        self.ui.queue.extend(added);

        if play_first_added || self.player.is_none() {
            self.play_queue_index(first_new_idx);
        }
    }

    fn play_queue_index(&mut self, idx: usize) {
        let Some(path) = self.ui.queue.get(idx).cloned() else {
            return;
        };

        if let Some(mut old) = self.player.take() {
            old.stop();
        }
        self.viz_tap = None;

        match HiFiPlayer::play_file(&path, self.volume, Arc::clone(&self.shared_eq)) {
            Ok((player, tap)) => {
                let snap = player.snapshot();
                self.analyzer.set_sample_rate(snap.output_sample_rate);
                self.ui
                    .set_artwork(&self.egui_ctx, snap.track.artwork.as_deref());
                self.player = Some(player);
                self.viz_tap = Some(tap);
                self.ui.current_index = Some(idx);
                self.ui.notify_interaction();
            }
            Err(err) => {
                eprintln!("[Audio] Error al abrir '{}': {err:#}", path.display());
                self.ui.set_artwork(&self.egui_ctx, None);
                self.ui.set_notice(format!("Error al abrir pista: {err}"));
            }
        }
    }

    fn play_next(&mut self) {
        if self.ui.queue.is_empty() {
            return;
        }
        let next = match self.ui.current_index {
            Some(i) if i + 1 < self.ui.queue.len() => i + 1,
            _ => 0,
        };
        self.play_queue_index(next);
    }

    fn play_prev(&mut self) {
        if self.ui.queue.is_empty() {
            return;
        }
        let prev = match self.ui.current_index {
            Some(i) if i > 0 => i - 1,
            _ => self.ui.queue.len().saturating_sub(1),
        };
        self.play_queue_index(prev);
    }

    fn handle_ui_actions(&mut self, actions: Vec<UiAction>) {
        for action in actions {
            match action {
                UiAction::OpenFiles => {
                    if let Some(files) = rfd::FileDialog::new()
                        .add_filter(
                            "Audio Hi-Fi & Dolby",
                            &[
                                "flac", "alac", "m4a", "mp4", "aac", "mp3", "wav", "ogg", "oga",
                                "aiff", "ac3", "eac3",
                            ],
                        )
                        .pick_files()
                    {
                        self.enqueue_paths(files, self.player.is_none());
                    }
                }
                UiAction::PlayIndex(idx) => self.play_queue_index(idx),
                UiAction::TogglePause => {
                    if let Some(p) = &self.player {
                        p.toggle_pause();
                    } else if !self.ui.queue.is_empty() {
                        self.play_queue_index(0);
                    }
                }
                UiAction::NextTrack => self.play_next(),
                UiAction::PrevTrack => self.play_prev(),
                UiAction::Seek(secs) => {
                    if let Some(p) = &self.player {
                        p.seek(secs);
                    }
                }
                UiAction::SetVolume(vol) => {
                    self.volume = vol.clamp(0.0, 1.0);
                    if let Some(p) = &self.player {
                        p.set_volume(self.volume);
                    }
                }
                UiAction::SetPreset(preset) => {
                    if let Some(r) = &mut self.renderer {
                        r.preset = preset.min(3);
                    }
                }
                UiAction::RemoveQueueIndex(idx) => {
                    if idx < self.ui.queue.len() {
                        self.ui.queue.remove(idx);
                        if let Some(cur) = self.ui.current_index {
                            if cur == idx {
                                if let Some(mut old) = self.player.take() {
                                    old.stop();
                                }
                                self.viz_tap = None;
                                self.ui.current_index = None;
                                self.ui.set_artwork(&self.egui_ctx, None);
                                if idx < self.ui.queue.len() {
                                    self.play_queue_index(idx);
                                }
                            } else if cur > idx {
                                self.ui.current_index = Some(cur - 1);
                            }
                        }
                    }
                }
                UiAction::ClearQueue => {
                    self.ui.queue.clear();
                    self.ui.current_index = None;
                    if let Some(mut old) = self.player.take() {
                        old.stop();
                    }
                    self.viz_tap = None;
                    self.ui.set_artwork(&self.egui_ctx, None);
                }
            }
        }
    }
}

impl ApplicationHandler for VisualizerApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let mut attrs = Window::default_attributes()
            .with_title("PS2 Visualizer Hi-Fi")
            .with_inner_size(LogicalSize::new(1220.0, 760.0))
            .with_min_inner_size(LogicalSize::new(720.0, 480.0));

        #[cfg(target_os = "macos")]
        {
            attrs = attrs
                .with_titlebar_transparent(true)
                .with_fullsize_content_view(true)
                .with_title_hidden(true);
        }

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

        let egui_state = egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        let egui_renderer = egui_wgpu::Renderer::new(
            renderer.device(),
            renderer.surface_format(),
            None,
            1,
            false,
        );

        self.window = Some(Arc::clone(&window));
        self.renderer = Some(renderer);
        self.egui_state = Some(egui_state);
        self.egui_renderer = Some(egui_renderer);

        if let Some(track) = self.initial_track.take() {
            self.enqueue_paths(vec![track], true);
        }

        window.request_redraw();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.occluded {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }

        let is_playing = self
            .player
            .as_ref()
            .is_some_and(|p| !p.snapshot().paused);

        // Thermal power saver: full 60fps while playing or animating HUD fade,
        // gentle 15fps breathing when paused/idle.
        if is_playing || self.ui.hud_alpha > 0.02 && self.ui.hud_alpha < 0.98 {
            event_loop.set_control_flow(ControlFlow::Wait);
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        } else {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(66),
            ));
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        if matches!(
            event,
            WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::KeyboardInput { .. }
        ) {
            self.ui.notify_interaction();
        }

        let mut consumed_by_ui = false;
        if let (Some(window), Some(egui_state)) = (&self.window, &mut self.egui_state) {
            let response = egui_state.on_window_event(window, &event);
            consumed_by_ui = response.consumed;
        }

        match event {
            WindowEvent::CloseRequested => {
                if let Some(mut p) = self.player.take() {
                    p.stop();
                }
                event_loop.exit();
            }
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                if !occluded && let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::Resized(new_size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(new_size.width, new_size.height);
                }
            }
            WindowEvent::DroppedFile(path) => {
                self.enqueue_paths(vec![path], self.player.is_none());
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if state == ElementState::Pressed && !consumed_by_ui {
                    self.mouse_dragging = true;
                } else if state == ElementState::Released {
                    self.mouse_dragging = false;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if self.mouse_dragging
                    && !consumed_by_ui
                    && let (Some((lx, ly)), Some(r)) = (self.last_cursor, &mut self.renderer)
                {
                    let dx = (position.x - lx) as f32;
                    let dy = (position.y - ly) as f32;
                    r.cam_yaw_offset += dx * 0.0065;
                    r.cam_pitch = (r.cam_pitch + dy * 0.0055).clamp(-1.3, 1.3);
                }
                self.last_cursor = Some((position.x, position.y));
            }
            WindowEvent::MouseWheel { delta, .. } if !consumed_by_ui => {
                if let Some(r) = &mut self.renderer {
                    let scroll = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y * 0.45,
                        MouseScrollDelta::PixelDelta(pos) => pos.y as f32 * 0.015,
                    };
                    r.cam_distance = (r.cam_distance - scroll).clamp(3.0, 12.0);
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if !consumed_by_ui && event.state == ElementState::Pressed =>
            {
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
                            }
                        }
                        "2" => {
                            if let Some(r) = &mut self.renderer {
                                r.preset = 1;
                            }
                        }
                        "3" => {
                            if let Some(r) = &mut self.renderer {
                                r.preset = 2;
                            }
                        }
                        "4" => {
                            if let Some(r) = &mut self.renderer {
                                r.preset = 3;
                            }
                        }
                        "r" | "R" | "0" => {
                            if let Some(r) = &mut self.renderer {
                                r.reset_camera();
                            }
                        }
                        "q" | "Q" => {
                            self.ui.show_queue = !self.ui.show_queue;
                            if self.ui.show_queue {
                                self.ui.show_eq = false;
                            }
                        }
                        "e" | "E" => {
                            self.ui.show_eq = !self.ui.show_eq;
                            if self.ui.show_eq {
                                self.ui.show_queue = false;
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
                if self.occluded {
                    return;
                }

                let now = Instant::now();
                let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.1);
                self.last_frame = now;
                let elapsed = (now - self.start_time).as_secs_f32();

                // Auto-advance playlist when current track finishes
                let mut advance_next = false;
                let mut error_msg = None;
                let snapshot = self.player.as_ref().map(|p| {
                    let s = p.snapshot();
                    if let Some(err) = &s.last_error {
                        error_msg = Some(err.clone());
                    } else if s.finished {
                        advance_next = true;
                    }
                    s
                });

                if let Some(err) = error_msg {
                    self.ui.set_notice(format!("Error de reproducción: {err}"));
                    if let Some(mut old) = self.player.take() {
                        old.stop();
                    }
                } else if advance_next {
                    if self.ui.queue.len() > 1 {
                        self.play_next();
                    } else if let Some(mut old) = self.player.take() {
                        old.stop();
                        self.ui.notify_interaction();
                    }
                }

                let features = self.analyzer.update_from_tap(self.viz_tap.as_mut(), dt);
                let preset = self.renderer.as_ref().map(|r| r.preset).unwrap_or(0);

                // Run Liquid Glass egui layout
                let mut pending_actions = Vec::new();
                let mut full_output = None;
                if let (Some(window), Some(egui_state)) = (&self.window, &mut self.egui_state) {
                    let raw_input = egui_state.take_egui_input(window);
                    let output = self.egui_ctx.run(raw_input, |ctx| {
                        pending_actions = self.ui.render(
                            ctx,
                            dt,
                            snapshot.as_ref(),
                            &features,
                            &self.shared_eq,
                            preset,
                            self.volume,
                        );
                    });
                    egui_state.handle_platform_output(window, output.platform_output.clone());
                    full_output = Some(output);
                }

                if !pending_actions.is_empty() {
                    self.handle_ui_actions(pending_actions);
                }

                if let (Some(renderer), Some(egui_renderer), Some(output), Some(window)) = (
                    &mut self.renderer,
                    &mut self.egui_renderer,
                    full_output,
                    &self.window,
                ) {
                    let (width, height) = renderer.surface_size();
                    let ppp = output.pixels_per_point;
                    let paint_jobs = self.egui_ctx.tessellate(output.shapes, ppp);
                    let screen_desc = egui_wgpu::ScreenDescriptor {
                        size_in_pixels: [width, height],
                        pixels_per_point: ppp,
                    };

                    match renderer.render_with_overlay(
                        elapsed,
                        &features,
                        egui_renderer,
                        &paint_jobs,
                        &output.textures_delta,
                        &screen_desc,
                    ) {
                        Ok(()) => {}
                        Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                            let size = window.inner_size();
                            renderer.resize(size.width, size.height);
                        }
                        Err(wgpu::SurfaceError::OutOfMemory) => {
                            event_loop.exit();
                            return;
                        }
                        Err(wgpu::SurfaceError::Timeout) => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_audio_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_audio_files(&path, out);
        } else if path.is_file() && is_supported_extension(&path) {
            out.push(path);
        }
    }
}
