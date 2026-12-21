use crate::RustbarApp;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use rb_audio::SPECTRUM_BANDS;
use serde::{Deserialize, Serialize};
use std::time::Instant;
use tracing::warn;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SpectrumStyle {
    #[default]
    SegmentedBars,
    SmoothCurve,
    MirroredBars,
}

impl SpectrumStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::SegmentedBars => "Segmented Bars",
            Self::SmoothCurve => "Smooth Curve",
            Self::MirroredBars => "Mirrored Bars",
        }
    }
}

pub(crate) struct SpectrumVisualState {
    pub(crate) smoothed: [f32; SPECTRUM_BANDS],
    pub(crate) peaks: [f32; SPECTRUM_BANDS],
    pub(crate) hold_timers: [f32; SPECTRUM_BANDS],
    pub(crate) last_update: Option<Instant>,
}

impl Default for SpectrumVisualState {
    fn default() -> Self {
        Self {
            smoothed: [0.0; SPECTRUM_BANDS],
            peaks: [0.0; SPECTRUM_BANDS],
            hold_timers: [0.0; SPECTRUM_BANDS],
            last_update: None,
        }
    }
}

impl SpectrumVisualState {
    pub(crate) fn step(&mut self, raw: &[f32; SPECTRUM_BANDS], dt: f32) {
        let dt = dt.clamp(0.001, 0.1);
        let alpha_up = 1.0 - (-dt * 28.0).exp();
        let alpha_down = 1.0 - (-dt * 9.0).exp();

        for (i, &raw_val) in raw.iter().enumerate() {
            let target = raw_val.clamp(0.0, 1.0);
            let cur = self.smoothed[i];
            let alpha = if target >= cur { alpha_up } else { alpha_down };
            let next = (cur + (target - cur) * alpha).clamp(0.0, 1.0);
            self.smoothed[i] = next;

            if next >= self.peaks[i] {
                self.peaks[i] = next;
                self.hold_timers[i] = 0.35;
            } else if self.hold_timers[i] > 0.0 {
                self.hold_timers[i] = (self.hold_timers[i] - dt).max(0.0);
            } else {
                self.peaks[i] = (self.peaks[i] - dt * 0.65).max(next);
            }
        }
    }
}

pub(crate) fn show_artwork(app: &mut RustbarApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let lbl = if app.artwork_follow_selection {
            "Follow: Selection"
        } else {
            "Follow: Playing"
        };
        if ui
            .small_button(lbl)
            .on_hover_text("Toggle whether artwork follows selected track or playing track")
            .clicked()
        {
            app.artwork_follow_selection = !app.artwork_follow_selection;
        }
    });

    let selected_tid = app
        .primary_row
        .and_then(|r| app.visible_track_ids.get(r).copied())
        .or(app.selected_library_track_id);
    let target_tid = if app.artwork_follow_selection {
        selected_tid.or(app.playback.playing_track_id)
    } else {
        app.playback.playing_track_id.or(selected_tid)
    };
    let tex_id = target_tid.and_then(|tid| {
        app.get_track(tid).and_then(|t| {
            app.artwork_cache
                .borrow_mut()
                .get_or_request_full(tid, &t.path)
        })
    });

    if let Some(tid) = tex_id {
        let avail = ui.available_size();
        let side = avail.x.min(avail.y).max(32.0);
        ui.centered_and_justified(|ui| {
            ui.add(
                egui::Image::new((tid, Vec2::splat(side)))
                    .corner_radius(6.0),
            );
        });
    } else {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("No Cover Art").weak());
        });
    }
}

pub(crate) fn show_spectrum(app: &mut RustbarApp, tokens: ThemeTokens, ui: &mut egui::Ui) {
    let raw = app.audio.metrics.spectrum();
    let now = Instant::now();
    let dt = app
        .spectrum_visual
        .last_update
        .map(|prev| (now - prev).as_secs_f32())
        .unwrap_or(1.0 / 60.0);
    app.spectrum_visual.last_update = Some(now);
    app.spectrum_visual.step(&raw, dt);

    ui.horizontal(|ui| {
        ui.label(RichText::new("Spectrum").strong().small());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for mode in [
                SpectrumStyle::MirroredBars,
                SpectrumStyle::SmoothCurve,
                SpectrumStyle::SegmentedBars,
            ] {
                if ui
                    .selectable_label(app.spectrum_style == mode, mode.label())
                    .clicked()
                {
                    app.spectrum_style = mode;
                }
            }
        });
    });

    let avail = ui.available_size();
    let (rect, resp) = ui.allocate_exact_size(avail.max(Vec2::new(80.0, 60.0)), Sense::click());
    resp.context_menu(|ui| {
        for mode in [
            SpectrumStyle::SegmentedBars,
            SpectrumStyle::SmoothCurve,
            SpectrumStyle::MirroredBars,
        ] {
            if ui
                .radio_value(&mut app.spectrum_style, mode, mode.label())
                .clicked()
            {
                ui.close();
            }
        }
    });

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, tokens.bg_canvas);

    let plot_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 4.0, rect.top() + 4.0),
        Pos2::new(rect.right() - 4.0, rect.bottom() - 16.0),
    );

    for frac in [0.25_f32, 0.5, 0.75] {
        let y = plot_rect.bottom() - plot_rect.height() * frac;
        painter.hline(
            plot_rect.left()..=plot_rect.right(),
            y,
            Stroke::new(1.0, tokens.border_subtle.gamma_multiply(0.65)),
        );
    }

    // Frequency scale markers
    let font = egui::FontId::monospace(9.5);
    let markers: &[(f32, &str)] = if plot_rect.width() >= 180.0 {
        &[(0.08, "60"), (0.28, "250"), (0.50, "1k"), (0.72, "4k"), (0.93, "16k")]
    } else if plot_rect.width() >= 95.0 {
        &[(0.08, "60"), (0.50, "1k"), (0.92, "16k")]
    } else {
        &[]
    };
    let min_x = plot_rect.left() + 12.0;
    let max_x = (plot_rect.right() - 12.0).max(min_x);
    for &(frac, lbl) in markers {
        let x = (plot_rect.left() + plot_rect.width() * frac).clamp(min_x, max_x);
        painter.text(
            Pos2::new(x, rect.bottom() - 8.0),
            egui::Align2::CENTER_CENTER,
            lbl,
            font.clone(),
            tokens.text_muted,
        );
    }

    let bands = &app.spectrum_visual.smoothed;
    let peaks = &app.spectrum_visual.peaks;
    let n = bands.len();
    let gap = 2.0;
    let bar_w = ((plot_rect.width() - gap * (n as f32 + 1.0)) / n as f32).max(2.0);

    match app.spectrum_style {
        SpectrumStyle::SegmentedBars => {
            let seg_h = 3.0_f32;
            let seg_gap = 1.5_f32;
            let step_h = seg_h + seg_gap;
            for i in 0..n {
                let val = bands[i];
                let pk = peaks[i];
                let x = plot_rect.left() + gap + i as f32 * (bar_w + gap);
                let fill_h = plot_rect.height() * val;
                let mut y = plot_rect.bottom();
                while y - seg_h >= plot_rect.bottom() - fill_h {
                    let frac_y = (plot_rect.bottom() - y) / plot_rect.height().max(1.0);
                    let color = band_color(frac_y, tokens);
                    let seg = Rect::from_min_max(
                        Pos2::new(x, y - seg_h),
                        Pos2::new(x + bar_w, y),
                    );
                    painter.rect_filled(seg, 0.8, color);
                    y -= step_h;
                }
                if pk > 0.02 {
                    let pk_y = (plot_rect.bottom() - plot_rect.height() * pk)
                        .clamp(plot_rect.top(), plot_rect.bottom() - 2.0);
                    let cap = Rect::from_min_max(
                        Pos2::new(x, pk_y),
                        Pos2::new(x + bar_w, pk_y + 2.0),
                    );
                    painter.rect_filled(cap, 0.5, band_color(pk, tokens));
                }
            }
        }
        SpectrumStyle::SmoothCurve => {
            let mut pts = Vec::with_capacity(n);
            let mut pk_pts = Vec::with_capacity(n);
            for i in 0..n {
                let x = plot_rect.left() + (i as f32 / (n - 1).max(1) as f32) * plot_rect.width();
                let y = plot_rect.bottom() - plot_rect.height() * bands[i];
                let py = plot_rect.bottom() - plot_rect.height() * peaks[i];
                pts.push(Pos2::new(x, y));
                pk_pts.push(Pos2::new(x, py));
            }
            if pts.len() >= 2 {
                // Fill under curve using vertical strips to avoid concave polygon artifacts
                for w in pts.windows(2) {
                    let quad = vec![
                        w[0],
                        w[1],
                        Pos2::new(w[1].x, plot_rect.bottom()),
                        Pos2::new(w[0].x, plot_rect.bottom()),
                    ];
                    painter.add(egui::Shape::convex_polygon(
                        quad,
                        tokens.accent.gamma_multiply(0.24),
                        Stroke::NONE,
                    ));
                }
                painter.add(egui::Shape::line(pts, Stroke::new(2.0, tokens.accent)));
                painter.add(egui::Shape::line(
                    pk_pts,
                    Stroke::new(1.0, tokens.warn.gamma_multiply(0.7)),
                ));
            }
        }
        SpectrumStyle::MirroredBars => {
            let mid_y = plot_rect.center().y;
            let half_max = plot_rect.height() * 0.48;
            for i in 0..n {
                let val = bands[i];
                let pk = peaks[i];
                let x = plot_rect.left() + gap + i as f32 * (bar_w + gap);
                let hh = (half_max * val).max(1.0);
                let color = band_color(val, tokens);
                let bar = Rect::from_min_max(
                    Pos2::new(x, mid_y - hh),
                    Pos2::new(x + bar_w, mid_y + hh),
                );
                painter.rect_filled(bar, 1.5, color);
                if pk > 0.03 {
                    let ph = half_max * pk;
                    painter.rect_filled(
                        Rect::from_min_max(Pos2::new(x, mid_y - ph - 1.5), Pos2::new(x + bar_w, mid_y - ph)),
                        0.5,
                        tokens.text_primary.gamma_multiply(0.85),
                    );
                    painter.rect_filled(
                        Rect::from_min_max(Pos2::new(x, mid_y + ph), Pos2::new(x + bar_w, mid_y + ph + 1.5)),
                        0.5,
                        tokens.text_primary.gamma_multiply(0.85),
                    );
                }
            }
        }
    }
}

fn band_color(level: f32, tokens: ThemeTokens) -> Color32 {
    if level > 0.84 {
        tokens.danger
    } else if level > 0.56 {
        tokens.warn
    } else {
        tokens.accent
    }
}

pub(crate) fn show_console(app: &mut RustbarApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        if ui.small_button("Open Log Folder").clicked() {
            let log_dir = app
                .db_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("logs");
            if let Err(e) = std::fs::create_dir_all(&log_dir) {
                warn!("Failed to create log folder {}: {e}", log_dir.display());
                app.log(format!("Failed to create log folder: {e}"));
            } else {
                #[cfg(target_os = "windows")]
                let res = std::process::Command::new("explorer").arg(&log_dir).spawn();
                #[cfg(target_os = "macos")]
                let res = std::process::Command::new("open").arg(&log_dir).spawn();
                #[cfg(all(unix, not(target_os = "macos")))]
                let res = std::process::Command::new("xdg-open").arg(&log_dir).spawn();

                if let Err(e) = res {
                    warn!("Failed to open log folder {}: {e}", log_dir.display());
                    app.log(format!("Failed to open log folder: {e}"));
                }
            }
        }
        if ui.small_button("Clear").clicked() {
            app.console_log.clear();
        }
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for line in &app.console_log {
                ui.label(RichText::new(line).monospace().small());
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrum_visual_state_tracks_and_holds_peaks() {
        let mut st = SpectrumVisualState::default();
        let mut raw = [0.0_f32; SPECTRUM_BANDS];
        raw[4] = 0.9;
        for _ in 0..8 {
            st.step(&raw, 0.016);
        }
        assert!(st.smoothed[4] > 0.75);
        let peak_after_burst = st.peaks[4];
        assert!(peak_after_burst >= st.smoothed[4]);

        raw[4] = 0.0;
        st.step(&raw, 0.05);
        // Peak stays held during 0.35s hold window even as smoothed bar falls
        assert_eq!(st.peaks[4], peak_after_burst);
        assert!(st.smoothed[4] < peak_after_burst);
    }
}
