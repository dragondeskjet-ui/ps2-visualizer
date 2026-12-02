use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use egui::{
    Align, Align2, Color32, ColorImage, Context, FontId, Frame, Id, Layout, Margin, Pos2, Rect,
    RichText, Rounding, ScrollArea, Sense, Slider, Stroke, TextureHandle, TextureOptions, Vec2,
};

use crate::audio::eq::{EQ_BANDS, EQ_LABELS, EqPreset, SharedEq};
use crate::audio::player::PlaybackSnapshot;
use crate::viz::fft::AudioFeatures;

pub const PRESET_LABELS: [&str; 4] = [
    "PS2 Nebula",
    "Cyber Vortex",
    "Aurora Ribbon",
    "Quantum Galaxy",
];

#[derive(Debug, Clone)]
pub enum UiAction {
    OpenFiles,
    PlayIndex(usize),
    TogglePause,
    NextTrack,
    PrevTrack,
    Seek(f64),
    SetVolume(f32),
    SetPreset(u8),
    RemoveQueueIndex(usize),
    ClearQueue,
}

pub struct LiquidGlassUi {
    pub queue: Vec<PathBuf>,
    pub current_index: Option<usize>,
    pub show_queue: bool,
    pub show_eq: bool,
    pub hud_alpha: f32,
    pub last_interaction: Instant,
    seeking_preview: Option<f64>,
    status_notice: Option<(String, Instant)>,
    artwork_tex: Option<TextureHandle>,
    theme_initialized: bool,
}

impl LiquidGlassUi {
    pub fn new() -> Self {
        Self {
            queue: Vec::new(),
            current_index: None,
            show_queue: false,
            show_eq: false,
            hud_alpha: 1.0,
            last_interaction: Instant::now(),
            seeking_preview: None,
            status_notice: None,
            artwork_tex: None,
            theme_initialized: false,
        }
    }

    pub fn notify_interaction(&mut self) {
        self.last_interaction = Instant::now();
    }

    pub fn set_notice(&mut self, msg: impl Into<String>) {
        self.status_notice = Some((msg.into(), Instant::now()));
        self.notify_interaction();
    }

    /// Decodes embedded JPEG/PNG album artwork into a crisp GPU texture.
    pub fn set_artwork(&mut self, ctx: &Context, raw_bytes: Option<&[u8]>) {
        self.artwork_tex = None;
        let Some(bytes) = raw_bytes else {
            return;
        };
        if let Ok(img) = image::load_from_memory(bytes) {
            let thumb = img.resize_to_fill(128, 128, image::imageops::FilterType::Triangle);
            let rgba = thumb.to_rgba8();
            let color_img = ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            let tex = ctx.load_texture("album_cover_art", color_img, TextureOptions::LINEAR);
            self.artwork_tex = Some(tex);
        }
    }

    /// Updates the smooth auto-hide fade alpha and draws all Liquid Glass HUD panels.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        ctx: &Context,
        dt: f32,
        snapshot: Option<&PlaybackSnapshot>,
        features: &AudioFeatures,
        shared_eq: &Arc<SharedEq>,
        preset: u8,
        volume: f32,
    ) -> Vec<UiAction> {
        if !self.theme_initialized {
            apply_liquid_glass_theme(ctx);
            self.theme_initialized = true;
        }

        let mut actions = Vec::new();

        // Keep HUD visible if paused, no track loaded, drawer open, or pointer interacting.
        let idle_secs = self.last_interaction.elapsed().as_secs_f32();
        let keep_visible = snapshot.is_none()
            || snapshot.is_some_and(|s| s.paused)
            || self.show_queue
            || self.show_eq
            || self.seeking_preview.is_some()
            || ctx.is_pointer_over_area()
            || idle_secs < 4.0;

        let target_alpha = if keep_visible { 1.0 } else { 0.0 };
        let speed = if target_alpha > self.hud_alpha { 10.0 } else { 2.8 };
        self.hud_alpha += (target_alpha - self.hud_alpha) * (1.0 - (-dt * speed).exp());

        if self.hud_alpha < 0.02 {
            return actions;
        }

        let alpha = self.hud_alpha;
        let glass_fill = rgba(8, 12, 24, 228, alpha);
        let glass_elevated = rgba(10, 15, 30, 242, alpha);
        let rim_stroke = Stroke::new(1.0_f32, rgba(220, 238, 255, 86, alpha));
        let inner_pill_fill = rgba(255, 255, 255, 18, alpha);
        let accent = rgba(96, 218, 255, 240, alpha);
        let text_primary = rgba(242, 247, 255, 245, alpha);
        let text_muted = rgba(178, 198, 228, 200, alpha);

        // ------------------------------------------------------------------
        // 1. TOP FLOATING LIQUID GLASS PILL (Telemetry + Preset Selector)
        // ------------------------------------------------------------------
        egui::Area::new(Id::new("liquid_top_pill"))
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 18.0))
            .show(ctx, |ui| {
                Frame::none()
                    .fill(glass_fill)
                    .stroke(rim_stroke)
                    .rounding(Rounding::same(22.0))
                    .inner_margin(Margin::symmetric(16.0, 9.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;

                            // Hi-Fi Telemetry Badge
                            let badge_text = if let Some(s) = snapshot {
                                let eq_tag = if shared_eq.is_enabled() { " • EQ" } else { "" };
                                let bit_mode = if s.track.sample_rate == s.output_sample_rate {
                                    "Bit-Accurate"
                                } else {
                                    "Resampled"
                                };
                                format!(
                                    "{} • {:.1} kHz • {}{}",
                                    s.track.codec,
                                    s.output_sample_rate as f32 / 1000.0,
                                    bit_mode,
                                    eq_tag
                                )
                            } else {
                                "Hi-Fi Engine Ready • FLAC / ALAC / AAC / MP3 / Dolby".to_string()
                            };

                            Frame::none()
                                .fill(inner_pill_fill)
                                .stroke(Stroke::new(0.8_f32, rgba(160, 225, 255, 50, alpha)))
                                .rounding(Rounding::same(14.0))
                                .inner_margin(Margin::symmetric(10.0, 4.0))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(badge_text).size(11.5).color(accent));
                                });

                            // Mini live FFT spectrum bars
                            draw_mini_spectrum(ui, features, alpha);

                            ui.separator();

                            // Visual Preset Pills (1..4)
                            for (idx, label) in PRESET_LABELS.iter().enumerate() {
                                let selected = preset as usize == idx;
                                let btn_fill = if selected {
                                    rgba(82, 196, 255, 72, alpha)
                                } else {
                                    rgba(255, 255, 255, 14, alpha)
                                };
                                let btn_stroke = if selected {
                                    Stroke::new(1.0_f32, rgba(120, 230, 255, 165, alpha))
                                } else {
                                    Stroke::new(0.8_f32, rgba(255, 255, 255, 26, alpha))
                                };
                                let btn = egui::Button::new(
                                    RichText::new(*label)
                                        .size(11.5)
                                        .color(if selected { text_primary } else { text_muted }),
                                )
                                .fill(btn_fill)
                                .stroke(btn_stroke)
                                .rounding(Rounding::same(14.0));

                                if ui.add(btn).clicked() {
                                    actions.push(UiAction::SetPreset(idx as u8));
                                    self.notify_interaction();
                                }
                            }
                        });
                    });
            });

        // Optional transient notice toast
        if let Some((msg, when)) = &self.status_notice {
            if when.elapsed().as_secs_f32() < 4.5 {
                egui::Area::new(Id::new("liquid_toast"))
                    .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 68.0))
                    .show(ctx, |ui| {
                        Frame::none()
                            .fill(rgba(48, 22, 34, 190, alpha))
                            .stroke(Stroke::new(1.0_f32, rgba(255, 145, 165, 120, alpha)))
                            .rounding(Rounding::same(14.0))
                            .inner_margin(Margin::symmetric(14.0, 6.0))
                            .show(ui, |ui| {
                                ui.label(RichText::new(msg).size(12.0).color(text_primary));
                            });
                    });
            } else {
                self.status_notice = None;
            }
        }

        // ------------------------------------------------------------------
        // 2. FLOATING 10-BAND HI-FI EQ DRAWER (when toggled)
        // ------------------------------------------------------------------
        if self.show_eq {
            egui::Area::new(Id::new("liquid_eq_drawer"))
                .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -166.0))
                .show(ctx, |ui| {
                    Frame::none()
                        .fill(glass_elevated)
                        .stroke(rim_stroke)
                        .rounding(Rounding::same(22.0))
                        .inner_margin(Margin::symmetric(20.0, 14.0))
                        .show(ui, |ui| {
                            ui.set_width(660.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Ecualizador Hi-Fi 10 Bandas (f32)")
                                        .size(13.5)
                                        .strong()
                                        .color(text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let eq_on = shared_eq.is_enabled();
                                    let toggle_label = if eq_on { "EQ: Activo" } else { "EQ: Bypass" };
                                    if glass_button(ui, toggle_label, eq_on, alpha).clicked() {
                                        shared_eq.set_enabled(!eq_on);
                                        self.notify_interaction();
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for p in EqPreset::ALL {
                                    if glass_button(ui, p.label(), false, alpha).clicked() {
                                        shared_eq.set_preset(p);
                                        self.notify_interaction();
                                    }
                                }
                            });
                            ui.add_space(10.0);

                            let mut gains = shared_eq.gains_db();
                            ui.columns(EQ_BANDS, |cols| {
                                for (i, col) in cols.iter_mut().enumerate() {
                                    col.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new(format!("{:+.1}", gains[i]))
                                                .font(FontId::monospace(10.0))
                                                .color(accent),
                                        );
                                        let resp = ui.add(
                                            Slider::new(&mut gains[i], -12.0..=12.0)
                                                .vertical()
                                                .show_value(false),
                                        );
                                        if resp.changed() {
                                            shared_eq.set_band_db(i, gains[i]);
                                            if !shared_eq.is_enabled() && gains[i].abs() > 0.05 {
                                                shared_eq.set_enabled(true);
                                            }
                                            self.notify_interaction();
                                        }
                                        ui.label(
                                            RichText::new(EQ_LABELS[i])
                                                .size(10.5)
                                                .color(text_muted),
                                        );
                                    });
                                }
                            });
                        });
                });
        }

        // ------------------------------------------------------------------
        // 3. FLOATING PLAYLIST DRAWER (when toggled)
        // ------------------------------------------------------------------
        if self.show_queue && !self.show_eq {
            egui::Area::new(Id::new("liquid_queue_drawer"))
                .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -166.0))
                .show(ctx, |ui| {
                    Frame::none()
                        .fill(glass_elevated)
                        .stroke(rim_stroke)
                        .rounding(Rounding::same(22.0))
                        .inner_margin(Margin::symmetric(20.0, 14.0))
                        .show(ui, |ui| {
                            ui.set_width(660.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "Cola de reproducción ({})",
                                        self.queue.len()
                                    ))
                                    .size(13.0)
                                    .strong()
                                    .color(text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if !self.queue.is_empty()
                                        && glass_button(ui, "Limpiar", false, alpha).clicked()
                                    {
                                        actions.push(UiAction::ClearQueue);
                                        self.notify_interaction();
                                    }
                                    if glass_button(ui, "+ Agregar", true, alpha).clicked() {
                                        actions.push(UiAction::OpenFiles);
                                        self.notify_interaction();
                                    }
                                });
                            });
                            ui.add_space(6.0);

                            if self.queue.is_empty() {
                                ui.label(
                                    RichText::new(
                                        "Arrastra archivos aquí o pulsa '+ Agregar' para armar tu lista.",
                                    )
                                    .size(12.0)
                                    .color(text_muted),
                                );
                            } else {
                                let mut queue_interacted = false;
                                let current_idx = self.current_index;
                                ScrollArea::vertical().max_height(170.0).show(ui, |ui| {
                                    for i in 0..self.queue.len() {
                                        let is_current = current_idx == Some(i);
                                        let name = self.queue[i]
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("Pista")
                                            .to_string();
                                        let row_fill = if is_current {
                                            rgba(96, 218, 255, 42, alpha)
                                        } else {
                                            rgba(255, 255, 255, 8, alpha)
                                        };
                                        Frame::none()
                                            .fill(row_fill)
                                            .rounding(Rounding::same(10.0))
                                            .inner_margin(Margin::symmetric(10.0, 5.0))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    let prefix = if is_current { "▶ " } else { "   " };
                                                    let resp = ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!(
                                                                "{prefix}{}. {name}",
                                                                i + 1
                                                            ))
                                                            .size(12.0)
                                                            .color(if is_current {
                                                                accent
                                                            } else {
                                                                text_primary
                                                            }),
                                                        )
                                                        .sense(Sense::click()),
                                                    );
                                                    if resp.clicked() {
                                                        actions.push(UiAction::PlayIndex(i));
                                                        queue_interacted = true;
                                                    }
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            if ui
                                                                .small_button(
                                                                    RichText::new("✕")
                                                                        .size(10.5)
                                                                        .color(text_muted),
                                                                )
                                                                .clicked()
                                                            {
                                                                actions.push(
                                                                    UiAction::RemoveQueueIndex(i),
                                                                );
                                                                queue_interacted = true;
                                                            }
                                                        },
                                                    );
                                                });
                                            });
                                        ui.add_space(3.0);
                                    }
                                });
                                if queue_interacted {
                                    self.notify_interaction();
                                }
                            }
                        });
                });
        }

        // ------------------------------------------------------------------
        // 4. BOTTOM LIQUID GLASS PLAYER DOCK (with Album Cover Art)
        // ------------------------------------------------------------------
        egui::Area::new(Id::new("liquid_bottom_dock"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -20.0))
            .show(ctx, |ui| {
                Frame::none()
                    .fill(glass_fill)
                    .stroke(rim_stroke)
                    .rounding(Rounding::same(26.0))
                    .inner_margin(Margin::symmetric(20.0, 14.0))
                    .show(ui, |ui| {
                        ui.set_width(660.0);

                        // Top row: Artwork + Track Info + Open / EQ / Queue buttons
                        ui.horizontal(|ui| {
                            // Liquid Glass Album Cover Art Thumbnail (or glowing disc fallback)
                            if let Some(tex) = &self.artwork_tex {
                                Frame::none()
                                    .stroke(Stroke::new(1.0_f32, rgba(160, 230, 255, 110, alpha)))
                                    .rounding(Rounding::same(12.0))
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Image::new(tex)
                                                .fit_to_exact_size(Vec2::splat(46.0))
                                                .rounding(Rounding::same(11.0))
                                                .tint(rgba(255, 255, 255, 255, alpha)),
                                        );
                                    });
                            } else {
                                Frame::none()
                                    .fill(rgba(74, 168, 255, 36, alpha))
                                    .stroke(Stroke::new(1.0_f32, rgba(140, 220, 255, 78, alpha)))
                                    .rounding(Rounding::same(12.0))
                                    .inner_margin(Margin::same(12.0))
                                    .show(ui, |ui| {
                                        ui.label(RichText::new("♫").size(20.0).color(accent));
                                    });
                            }
                            ui.add_space(6.0);

                            ui.vertical(|ui| {
                                let (title, subtitle) = if let Some(s) = snapshot {
                                    let t = s
                                        .track
                                        .title
                                        .clone()
                                        .unwrap_or_else(|| file_stem_name(&s.track.path));
                                    let artist =
                                        s.track.artist.as_deref().unwrap_or("Audio Hi-Fi");
                                    let sub = match &s.track.album {
                                        Some(alb) => format!("{artist} — {alb}"),
                                        None => format!("{artist} • {}", s.output_device),
                                    };
                                    (t, sub)
                                } else {
                                    (
                                        "Sin pista activa".to_string(),
                                        "Pulsa '+ Abrir' o arrastra FLAC / ALAC / MP3 / AC-3 aquí"
                                            .to_string(),
                                    )
                                };
                                ui.label(
                                    RichText::new(title)
                                        .size(15.0)
                                        .strong()
                                        .color(text_primary),
                                );
                                ui.label(RichText::new(subtitle).size(11.5).color(text_muted));
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if glass_button(
                                    ui,
                                    &format!("Cola ({})", self.queue.len()),
                                    self.show_queue,
                                    alpha,
                                )
                                .clicked()
                                {
                                    self.show_queue = !self.show_queue;
                                    if self.show_queue {
                                        self.show_eq = false;
                                    }
                                    self.notify_interaction();
                                }
                                if glass_button(
                                    ui,
                                    "EQ",
                                    self.show_eq || shared_eq.is_enabled(),
                                    alpha,
                                )
                                .clicked()
                                {
                                    self.show_eq = !self.show_eq;
                                    if self.show_eq {
                                        self.show_queue = false;
                                    }
                                    self.notify_interaction();
                                }
                                if glass_button(ui, "+ Abrir", true, alpha).clicked() {
                                    actions.push(UiAction::OpenFiles);
                                    self.notify_interaction();
                                }
                            });
                        });

                        ui.add_space(10.0);

                        // Middle row: Interactive Seek Scrubber
                        let duration = snapshot
                            .and_then(|s| s.track.duration_secs)
                            .unwrap_or(0.0)
                            .max(0.0);
                        let live_pos = snapshot.map(|s| s.position_secs).unwrap_or(0.0);
                        let mut slider_pos = self.seeking_preview.unwrap_or(live_pos);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format_mmss(slider_pos))
                                    .font(FontId::monospace(11.5))
                                    .color(text_muted),
                            );

                            let max_dur = duration.max(1.0);
                            let slider_width = (ui.available_width() - 48.0).max(120.0);
                            ui.spacing_mut().slider_width = slider_width;
                            let resp = ui.add_enabled(
                                snapshot.is_some() && duration > 0.0,
                                Slider::new(&mut slider_pos, 0.0..=max_dur).show_value(false),
                            );
                            if resp.dragged() {
                                self.seeking_preview = Some(slider_pos);
                                self.notify_interaction();
                            } else if resp.drag_stopped() || resp.changed() {
                                let target = self.seeking_preview.take().unwrap_or(slider_pos);
                                actions.push(UiAction::Seek(target));
                                self.notify_interaction();
                            }

                            ui.label(
                                RichText::new(if duration > 0.0 {
                                    format_mmss(duration)
                                } else {
                                    "--:--".to_string()
                                })
                                .font(FontId::monospace(11.5))
                                .color(text_muted),
                            );
                        });

                        ui.add_space(8.0);

                        // Bottom row: Transport controls + Volume
                        ui.horizontal(|ui| {
                            if glass_button(ui, "⏮", false, alpha).clicked() {
                                actions.push(UiAction::PrevTrack);
                                self.notify_interaction();
                            }

                            let play_label = match snapshot {
                                Some(s) if !s.paused => "⏸  Pausa",
                                _ => "▶  Play",
                            };
                            if glass_button(ui, play_label, true, alpha).clicked() {
                                actions.push(UiAction::TogglePause);
                                self.notify_interaction();
                            }

                            if glass_button(ui, "⏭", false, alpha).clicked() {
                                actions.push(UiAction::NextTrack);
                                self.notify_interaction();
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let mut vol = volume;
                                ui.label(
                                    RichText::new(format!("{:.0}%", vol * 100.0))
                                        .font(FontId::monospace(11.5))
                                        .color(text_muted),
                                );
                                ui.spacing_mut().slider_width = 110.0;
                                if ui
                                    .add(Slider::new(&mut vol, 0.0..=1.0).show_value(false))
                                    .changed()
                                {
                                    actions.push(UiAction::SetVolume(vol));
                                    self.notify_interaction();
                                }
                                ui.label(RichText::new("🔊").size(13.0).color(text_muted));
                            });
                        });
                    });
            });

        actions
    }
}

impl Default for LiquidGlassUi {
    fn default() -> Self {
        Self::new()
    }
}

fn glass_button(ui: &mut egui::Ui, text: &str, primary: bool, alpha: f32) -> egui::Response {
    let fill = if primary {
        rgba(84, 198, 255, 62, alpha)
    } else {
        rgba(255, 255, 255, 18, alpha)
    };
    let stroke = if primary {
        Stroke::new(1.0_f32, rgba(130, 232, 255, 150, alpha))
    } else {
        Stroke::new(0.8_f32, rgba(255, 255, 255, 38, alpha))
    };

    ui.add(
        egui::Button::new(
            RichText::new(text)
                .size(12.5)
                .color(rgba(244, 248, 255, 245, alpha)),
        )
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(16.0))
        .min_size(Vec2::new(34.0, 28.0)),
    )
}

fn draw_mini_spectrum(ui: &mut egui::Ui, features: &AudioFeatures, alpha: f32) {
    let width = 76.0;
    let height = 18.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter_at(rect);

    let bar_count = 16usize;
    let step = width / bar_count as f32;
    for i in 0..bar_count {
        let band_val = ((features.bands[i * 2] + features.bands[i * 2 + 1]) * 0.5).clamp(0.05, 1.0);
        let h = band_val * height;
        let x = rect.min.x + i as f32 * step + 1.0;
        let bar_rect = Rect::from_min_max(
            Pos2::new(x, rect.max.y - h),
            Pos2::new(x + step - 2.0, rect.max.y),
        );
        let t = i as f32 / bar_count as f32;
        let r = (80.0 + t * 130.0) as u8;
        let g = (220.0 - t * 60.0) as u8;
        let b = 255u8;
        painter.rect_filled(bar_rect, Rounding::same(1.5), rgba(r, g, b, 210, alpha));
    }
}

fn apply_liquid_glass_theme(ctx: &Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals.dark_mode = true;
    style.visuals.window_fill = Color32::TRANSPARENT;
    style.visuals.panel_fill = Color32::TRANSPARENT;
    style.visuals.widgets.noninteractive.bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 16);
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 28);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgba_unmultiplied(110, 220, 255, 76);
    style.visuals.widgets.active.bg_fill = Color32::from_rgba_unmultiplied(110, 220, 255, 118);
    style.visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(90, 215, 255, 170);
    style.visuals.widgets.inactive.fg_stroke =
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(230, 242, 255, 210));
    ctx.set_style(style);
}

#[inline]
fn rgba(r: u8, g: u8, b: u8, a: u8, alpha_mul: f32) -> Color32 {
    let scaled_a = ((a as f32) * alpha_mul).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(r, g, b, scaled_a)
}

fn file_stem_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_string()
}

fn format_mmss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}
