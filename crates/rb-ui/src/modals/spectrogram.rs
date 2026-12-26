use crate::file_dialogs::spawn_save_spectrogram_png;
use crate::i18n::{t, tf};
use crate::jobs::BgJobMsg;
use crate::theme::ThemeTokens;
use crossbeam_channel::Sender;
use eframe::egui;
use egui::{Color32, ColorImage, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Vec2};
use rb_audio::{SpectrogramData, TranscodeVerdict};
use rb_core::format_duration_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpectrogramPalette {
    #[default]
    SpekClassic,
    Inferno,
    Viridis,
    Kassette,
}

impl SpectrogramPalette {
    const ALL: [Self; 4] = [Self::SpekClassic, Self::Inferno, Self::Viridis, Self::Kassette];

    fn label(self) -> &'static str {
        match self {
            Self::SpekClassic => "Spek",
            Self::Inferno => "Inferno",
            Self::Viridis => "Viridis",
            Self::Kassette => "Kassette",
        }
    }

    pub(crate) fn map_norm(self, t: f32, accent: Color32) -> Color32 {
        let stops: &[(f32, [u8; 3])] = match self {
            Self::SpekClassic => &[
                (0.00, [4, 4, 12]),
                (0.20, [26, 20, 96]),
                (0.42, [120, 22, 130]),
                (0.64, [215, 68, 32]),
                (0.84, [248, 198, 42]),
                (1.00, [255, 255, 255]),
            ],
            Self::Inferno => &[
                (0.00, [0, 0, 4]),
                (0.25, [87, 16, 110]),
                (0.50, [187, 55, 84]),
                (0.75, [249, 142, 9]),
                (1.00, [252, 255, 164]),
            ],
            Self::Viridis => &[
                (0.00, [68, 1, 84]),
                (0.25, [59, 82, 139]),
                (0.50, [33, 145, 140]),
                (0.75, [94, 201, 98]),
                (1.00, [253, 231, 37]),
            ],
            Self::Kassette => {
                let mid = [
                    accent.r().saturating_add(25),
                    accent.g().saturating_add(25),
                    accent.b().saturating_add(25),
                ];
                let dim = [
                    (accent.r() / 3).max(8),
                    (accent.g() / 3).max(8),
                    (accent.b() / 3).max(16),
                ];
                let hi = [
                    accent.r().saturating_add(160),
                    accent.g().saturating_add(160),
                    accent.b().saturating_add(160),
                ];
                return interpolate_stops(
                    t,
                    &[
                        (0.00, [6, 8, 12]),
                        (0.25, dim),
                        (0.55, [accent.r(), accent.g(), accent.b()]),
                        (0.82, mid),
                        (1.00, hi),
                    ],
                );
            }
        };
        interpolate_stops(t, stops)
    }
}

fn interpolate_stops(t: f32, stops: &[(f32, [u8; 3])]) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            let f = ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0);
            let r = (c0[0] as f32 + (c1[0] as f32 - c0[0] as f32) * f).round() as u8;
            let g = (c0[1] as f32 + (c1[1] as f32 - c0[1] as f32) * f).round() as u8;
            let b = (c0[2] as f32 + (c1[2] as f32 - c0[2] as f32) * f).round() as u8;
            return Color32::from_rgb(r, g, b);
        }
    }
    let last = stops.last().map(|s| s.1).unwrap_or([255, 255, 255]);
    Color32::from_rgb(last[0], last[1], last[2])
}

pub struct SpectrogramDialog {
    pub open: bool,
    pub palette: SpectrogramPalette,
    pub show_guides: bool,
    pub data: Option<SpectrogramData>,
    pub gen_id: u64,
    rendered_key: Option<(u64, SpectrogramPalette, Color32)>,
    texture: Option<TextureHandle>,
    scale_texture: Option<TextureHandle>,
    rgba_cache: Vec<u8>,
}

impl Default for SpectrogramDialog {
    fn default() -> Self {
        Self {
            open: false,
            palette: SpectrogramPalette::default(),
            show_guides: true,
            data: None,
            gen_id: 0,
            rendered_key: None,
            texture: None,
            scale_texture: None,
            rgba_cache: Vec::new(),
        }
    }
}

impl SpectrogramDialog {
    pub fn set_data(&mut self, data: SpectrogramData) {
        self.gen_id = self.gen_id.wrapping_add(1).max(1);
        self.data = Some(data);
        self.rendered_key = None;
        self.open = true;
    }

    fn ensure_textures(&mut self, ctx: &egui::Context, accent: Color32) {
        let Some(ref data) = self.data else {
            return;
        };
        let key_accent = if self.palette == SpectrogramPalette::Kassette {
            accent
        } else {
            Color32::BLACK
        };
        let key = (self.gen_id, self.palette, key_accent);
        if self.rendered_key == Some(key) && self.texture.is_some() {
            return;
        }

        let w = data.width;
        let h = data.height;
        let inv_span = 1.0 / (data.db_ceil - data.db_floor).max(1.0);
        self.rgba_cache.resize(w * h * 4, 255);

        // Invert Y so Nyquist (row = h - 1) is painted at the top of the image.
        for img_y in 0..h {
            let src_row = h - 1 - img_y;
            let src_off = src_row * w;
            let dst_off = img_y * w * 4;
            for col in 0..w {
                let db = data.bins_db[src_off + col];
                let norm = ((db - data.db_floor) * inv_span).clamp(0.0, 1.0);
                let c = self.palette.map_norm(norm, accent);
                let p = dst_off + col * 4;
                self.rgba_cache[p] = c.r();
                self.rgba_cache[p + 1] = c.g();
                self.rgba_cache[p + 2] = c.b();
                self.rgba_cache[p + 3] = 255;
            }
        }

        let img = ColorImage::from_rgba_unmultiplied([w, h], &self.rgba_cache);
        self.texture = Some(ctx.load_texture(
            format!("spectrogram_tex_{}", self.gen_id),
            img,
            egui::TextureOptions::LINEAR,
        ));

        let scale_h = 256_usize;
        let mut scale_rgba = Vec::with_capacity(scale_h * 4);
        for y in 0..scale_h {
            let norm = 1.0 - (y as f32 / (scale_h - 1) as f32);
            let c = self.palette.map_norm(norm, accent);
            scale_rgba.extend_from_slice(&[c.r(), c.g(), c.b(), 255]);
        }
        let scale_img = ColorImage::from_rgba_unmultiplied([1, scale_h], &scale_rgba);
        self.scale_texture = Some(ctx.load_texture(
            format!("spectrogram_scale_{}", self.gen_id),
            scale_img,
            egui::TextureOptions::LINEAR,
        ));
        self.rendered_key = Some(key);
    }
}

pub enum SpectrogramAction {
    SeekMs(u64),
}

pub fn show_spectrogram_dialog(
    ctx: &egui::Context,
    dlg: &mut SpectrogramDialog,
    playing_track_id: Option<rb_core::TrackId>,
    bg_tx: &Sender<BgJobMsg>,
    tokens: &ThemeTokens,
) -> Option<SpectrogramAction> {
    if !dlg.open {
        return None;
    }
    if dlg.data.is_none() {
        dlg.open = false;
        return None;
    }

    dlg.ensure_textures(ctx, tokens.accent);
    let data = dlg.data.as_ref()?.clone();
    let heading = tf("modals.spectrogram.title_named", &[("title", &data.title)]);

    let mut open = dlg.open;
    let mut action = None;

    super::show_themed_window(
        ctx,
        heading,
        &mut open,
        tokens,
        [860.0, 520.0],
        true,
        Some("kassette_spectrogram"),
        |ui| {
            let avail_rect = ui.available_rect_before_wrap();
            let space = if ui.is_sizing_pass() {
                Vec2::new(420.0, 260.0).min(avail_rect.size())
            } else {
                avail_rect.size()
            };
            ui.allocate_space(space);

            let top_bar_h = 26.0_f32;
            let bar_rect = Rect::from_min_max(
                avail_rect.min,
                Pos2::new(avail_rect.right(), avail_rect.top() + top_bar_h),
            );
            let mut bar_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(bar_rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            bar_ui.set_clip_rect(bar_rect);

            if bar_ui.button(t("modals.spectrogram.save_png")).clicked() && !dlg.rgba_cache.is_empty()
            {
                spawn_save_spectrogram_png(
                    data.title.clone(),
                    data.width as u32,
                    data.height as u32,
                    dlg.rgba_cache.clone(),
                    bg_tx.clone(),
                );
            }
            bar_ui
                .selectable_label(dlg.show_guides, t("modals.spectrogram.guides"))
                .on_hover_text(t("modals.spectrogram.guides_tip"))
                .clicked()
                .then(|| dlg.show_guides = !dlg.show_guides);
            for pal in SpectrogramPalette::ALL.into_iter().rev() {
                if bar_ui
                    .selectable_label(dlg.palette == pal, pal.label())
                    .clicked()
                {
                    dlg.palette = pal;
                }
            }

            let left_bar_w = bar_ui.available_width().max(80.0);
            bar_ui.allocate_ui_with_layout(
                Vec2::new(left_bar_w, top_bar_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let bits_part = data
                        .bit_depth
                        .map(|b| format!(" · {b}-bit"))
                        .unwrap_or_default();
                    let br_part = data
                        .bitrate_kbps
                        .map(|k| format!(" · {k} kbps"))
                        .unwrap_or_default();
                    let meta_line = format!(
                        "{} · {} Hz · {} ch{bits_part}{br_part} · {}",
                        data.codec,
                        data.sample_rate,
                        data.channels,
                        format_duration_ms(data.duration_ms)
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(meta_line)
                                .small()
                                .color(tokens.text_muted),
                        )
                        .truncate(),
                    );
                },
            );

            // Spectral Assessment / Transcode Diagnostics Banner
            let verdict_bar_h = 22.0_f32;
            let verdict_rect = Rect::from_min_max(
                Pos2::new(avail_rect.left(), bar_rect.bottom() + 2.0),
                Pos2::new(avail_rect.right(), bar_rect.bottom() + 2.0 + verdict_bar_h),
            );
            let mut v_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(verdict_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            v_ui.set_clip_rect(verdict_rect);
            let (badge_key, badge_col) = match data.assessment.verdict {
                TranscodeVerdict::LikelyLossless => {
                    ("modals.spectrogram.verdict_lossless", tokens.success)
                }
                TranscodeVerdict::FakeHiRes => ("modals.spectrogram.verdict_fake_hires", tokens.warn),
                TranscodeVerdict::SuspectedTranscode => {
                    ("modals.spectrogram.verdict_suspected", tokens.danger)
                }
                TranscodeVerdict::Inconclusive => {
                    ("modals.spectrogram.verdict_inconclusive", tokens.warn)
                }
                TranscodeVerdict::NativeLossy => {
                    ("modals.spectrogram.verdict_native_lossy", tokens.text_muted)
                }
            };
            v_ui.label(
                RichText::new(t(badge_key))
                    .small()
                    .strong()
                    .color(badge_col),
            );
            if let Some(cutoff_hz) = data.estimated_cutoff_hz {
                let khz = format!("{:.1}", cutoff_hz as f32 / 1000.0);
                v_ui.label(
                    RichText::new(tf("modals.spectrogram.cutoff", &[("khz", &khz)]))
                        .small()
                        .color(tokens.text_primary),
                );
            }
            v_ui.add(
                egui::Label::new(
                    RichText::new(&data.assessment.reason)
                        .small()
                        .color(tokens.text_muted),
                )
                .truncate(),
            )
            .on_hover_text(format!(
                "{}\nCliff: -{:.1} dB | Above floor: {:.1} dBFS | HF holes: {:.0}%",
                data.assessment.reason,
                data.assessment.cliff_drop_db,
                data.assessment.above_cutoff_floor_db,
                data.assessment.hf_hole_ratio * 100.0
            ));

            // Canvas region below toolbar + assessment bar
            let left_axis_w = 48.0_f32;
            let right_axis_w = 56.0_f32;
            let bottom_axis_h = 26.0_f32;
            let plot_rect = Rect::from_min_max(
                Pos2::new(avail_rect.left() + left_axis_w, verdict_rect.bottom() + 6.0),
                Pos2::new(
                    (avail_rect.right() - right_axis_w).max(avail_rect.left() + left_axis_w + 80.0),
                    (avail_rect.bottom() - bottom_axis_h).max(verdict_rect.bottom() + 60.0),
                ),
            );

            let p = ui.painter_at(avail_rect);
            p.rect_filled(plot_rect, 2.0, Color32::BLACK);
            if let Some(ref tex) = dlg.texture {
                p.image(
                    tex.id(),
                    plot_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            p.rect_stroke(
                plot_rect,
                2.0,
                Stroke::new(1.0, tokens.border_subtle),
                egui::StrokeKind::Inside,
            );

            // Frequency axis ticks (0 Hz .. Nyquist)
            let font = egui::FontId::monospace(10.0);
            let nyquist_khz = (data.sample_rate as f32 * 0.5) / 1000.0;
            let step_khz = if nyquist_khz > 30.0 {
                4.0
            } else if nyquist_khz > 14.0 {
                2.0
            } else {
                1.0
            };
            let mut k = 0.0_f32;
            while k <= nyquist_khz + 0.01 {
                let frac = (k / nyquist_khz).clamp(0.0, 1.0);
                let y = plot_rect.bottom() - frac * plot_rect.height();
                if frac > 0.02 && frac < 0.98 {
                    p.hline(
                        plot_rect.left()..=plot_rect.right(),
                        y,
                        Stroke::new(0.5, Color32::from_white_alpha(28)),
                    );
                }
                p.line_segment(
                    [Pos2::new(plot_rect.left() - 4.0, y), Pos2::new(plot_rect.left(), y)],
                    Stroke::new(1.0, tokens.border_subtle),
                );
                let lbl = if k == 0.0 {
                    "0 Hz".to_string()
                } else {
                    format!("{:.0} kHz", k)
                };
                p.text(
                    Pos2::new(plot_rect.left() - 6.0, y),
                    egui::Align2::RIGHT_CENTER,
                    lbl,
                    font.clone(),
                    tokens.text_muted,
                );
                k += step_khz;
            }

            // Reference codec cutoff guide lines (16 kHz / 18.5 kHz / 20 kHz / 22.05 kHz CD)
            if dlg.show_guides && nyquist_khz > 16.5 {
                let mut guides: Vec<(f32, &str, Color32)> = vec![
                    (16.0, "16k (~MP3 128)", Color32::from_rgba_unmultiplied(255, 110, 90, 145)),
                    (18.5, "18.5k (~192)", Color32::from_rgba_unmultiplied(255, 190, 80, 130)),
                    (20.0, "20k (~320)", Color32::from_rgba_unmultiplied(130, 215, 255, 115)),
                ];
                if nyquist_khz > 24.0 {
                    guides.push((
                        22.05,
                        "22.05k (CD)",
                        Color32::from_rgba_unmultiplied(180, 255, 140, 130),
                    ));
                }
                for (khz, lbl, col) in guides {
                    if khz < nyquist_khz * 0.97 {
                        let y = plot_rect.bottom() - (khz / nyquist_khz) * plot_rect.height();
                        p.hline(plot_rect.left()..=plot_rect.right(), y, Stroke::new(1.0, col));
                        p.text(
                            Pos2::new(plot_rect.right() - 4.0, y - 2.0),
                            egui::Align2::RIGHT_BOTTOM,
                            lbl,
                            font.clone(),
                            col,
                        );
                    }
                }
            }

            // Time axis ticks
            for i in 0..=8 {
                let frac = i as f32 / 8.0;
                let x = plot_rect.left() + frac * plot_rect.width();
                p.line_segment(
                    [Pos2::new(x, plot_rect.bottom()), Pos2::new(x, plot_rect.bottom() + 4.0)],
                    Stroke::new(1.0, tokens.border_subtle),
                );
                let ms = (data.duration_ms as f64 * frac as f64).round() as u64;
                let align = if i == 0 {
                    egui::Align2::LEFT_TOP
                } else if i == 8 {
                    egui::Align2::RIGHT_TOP
                } else {
                    egui::Align2::CENTER_TOP
                };
                p.text(
                    Pos2::new(x, plot_rect.bottom() + 6.0),
                    align,
                    format_duration_ms(ms),
                    font.clone(),
                    tokens.text_muted,
                );
            }

            // Right dBFS color scale bar
            let scale_rect = Rect::from_min_max(
                Pos2::new(plot_rect.right() + 10.0, plot_rect.top()),
                Pos2::new(plot_rect.right() + 22.0, plot_rect.bottom()),
            );
            if let Some(ref stex) = dlg.scale_texture {
                p.image(
                    stex.id(),
                    scale_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            p.rect_stroke(
                scale_rect,
                1.0,
                Stroke::new(1.0, tokens.border_subtle),
                egui::StrokeKind::Inside,
            );
            for (frac, lbl) in [(0.0_f32, "0 dB"), (0.5, "-60"), (1.0, "-120")] {
                let y = scale_rect.top() + frac * scale_rect.height();
                p.text(
                    Pos2::new(scale_rect.right() + 4.0, y),
                    egui::Align2::LEFT_CENTER,
                    lbl,
                    font.clone(),
                    tokens.text_muted,
                );
            }

            // Interactive hover readout + click-to-seek on currently playing track
            let is_playing_this = playing_track_id == Some(data.track_id);
            let resp = ui.interact(
                plot_rect,
                egui::Id::unique(("spectrogram_plot", dlg.gen_id)),
                Sense::click(),
            );
            if let Some(pos) = resp.hover_pos() {
                let u_x = ((pos.x - plot_rect.left()) / plot_rect.width()).clamp(0.0, 1.0);
                let v_y = ((plot_rect.bottom() - pos.y) / plot_rect.height()).clamp(0.0, 1.0);
                p.vline(
                    pos.x,
                    plot_rect.top()..=plot_rect.bottom(),
                    Stroke::new(1.0, Color32::from_white_alpha(95)),
                );
                p.hline(
                    plot_rect.left()..=plot_rect.right(),
                    pos.y,
                    Stroke::new(1.0, Color32::from_white_alpha(95)),
                );
                if let Some((hz, ms, db)) = data.sample_at(u_x, v_y) {
                    let tip = format!(
                        "{} · {} Hz · {:.1} dBFS{}",
                        format_duration_ms(ms),
                        hz,
                        db,
                        if is_playing_this {
                            "\nClick to seek"
                        } else {
                            ""
                        }
                    );
                    resp.clone().on_hover_text(tip);
                }
            }
            if is_playing_this
                && resp.clicked()
                && let Some(pos) = resp.interact_pointer_pos()
            {
                let u_x = ((pos.x - plot_rect.left()) / plot_rect.width()).clamp(0.0, 1.0);
                let target_ms = (u_x as f64 * data.duration_ms as f64).round() as u64;
                action = Some(SpectrogramAction::SeekMs(target_ms));
            }
        },
    );
    dlg.open = open;
    action
}

