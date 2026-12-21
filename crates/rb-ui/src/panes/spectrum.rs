use crate::RustbarApp;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use rb_audio::SPECTRUM_BANDS;
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SpectrumStyle {
    #[default]
    SegmentedBars,
    SmoothCurve,
    MirroredBars,
    GlowBars,
    RadialRing,
}

impl SpectrumStyle {
    pub const ALL: [Self; 5] = [
        Self::SegmentedBars,
        Self::SmoothCurve,
        Self::MirroredBars,
        Self::GlowBars,
        Self::RadialRing,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SegmentedBars => "Segmented Bars",
            Self::SmoothCurve => "Smooth Curve",
            Self::MirroredBars => "Mirrored Bars",
            Self::GlowBars => "Glow Bars",
            Self::RadialRing => "Radial Ring",
        }
    }

    fn is_radial(self) -> bool {
        matches!(self, Self::RadialRing)
    }
}

pub(crate) struct SpectrumVisualState {
    pub(crate) smoothed: [f32; SPECTRUM_BANDS],
    pub(crate) peaks: [f32; SPECTRUM_BANDS],
    pub(crate) hold_timers: [f32; SPECTRUM_BANDS],
    pub(crate) bass_energy: f32,
    pub(crate) last_update: Option<Instant>,
}

impl Default for SpectrumVisualState {
    fn default() -> Self {
        Self {
            smoothed: [0.0; SPECTRUM_BANDS],
            peaks: [0.0; SPECTRUM_BANDS],
            hold_timers: [0.0; SPECTRUM_BANDS],
            bass_energy: 0.0,
            last_update: None,
        }
    }
}

impl SpectrumVisualState {
    pub(crate) fn sync_frame(&mut self, raw: &[f32; SPECTRUM_BANDS], now: Instant) {
        let dt = self
            .last_update
            .map(|prev| (now - prev).as_secs_f32())
            .unwrap_or(1.0 / 60.0);
        self.last_update = Some(now);
        self.step(raw, dt);
    }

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

        // Low-frequency energy across the first 4 bands with soft noise-floor gating.
        let weighted_low = 0.35 * self.smoothed[0]
            + 0.30 * self.smoothed[1]
            + 0.22 * self.smoothed[2]
            + 0.13 * self.smoothed[3];
        let target_bass = ((weighted_low - 0.06) / 0.72).clamp(0.0, 1.0);
        let bass_alpha = if target_bass >= self.bass_energy {
            1.0 - (-dt * 24.0).exp()
        } else {
            1.0 - (-dt * 7.5).exp()
        };
        self.bass_energy = (self.bass_energy + (target_bass - self.bass_energy) * bass_alpha)
            .clamp(0.0, 1.0);
        if self.bass_energy < 0.002 && target_bass == 0.0 {
            self.bass_energy = 0.0;
        }
    }
}

pub(crate) fn show_spectrum(app: &mut RustbarApp, tokens: ThemeTokens, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        for mode in SpectrumStyle::ALL {
            if ui
                .selectable_label(app.spectrum_style == mode, mode.label())
                .clicked()
            {
                app.spectrum_style = mode;
            }
        }
    });

    let avail = ui.available_size();
    let (rect, resp) = ui.allocate_exact_size(avail.max(Vec2::new(80.0, 60.0)), Sense::click());
    resp.context_menu(|ui| {
        for mode in SpectrumStyle::ALL {
            if ui
                .radio_value(&mut app.spectrum_style, mode, mode.label())
                .clicked()
            {
                ui.close();
            }
        }
    });

    let painter = ui.painter_at(rect);
    let bg_col = if app.backdrop_rendered {
        Color32::from_rgba_unmultiplied(
            tokens.bg_canvas.r(),
            tokens.bg_canvas.g(),
            tokens.bg_canvas.b(),
            72,
        )
    } else {
        tokens.bg_canvas
    };
    painter.rect_filled(rect, 4.0, bg_col);

    let plot_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 4.0, rect.top() + 4.0),
        Pos2::new(rect.right() - 4.0, rect.bottom() - 16.0),
    );

    if !app.spectrum_style.is_radial() {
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
            &[
                (0.08, "60"),
                (0.28, "250"),
                (0.50, "1k"),
                (0.72, "4k"),
                (0.93, "16k"),
            ]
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
            let mut mesh = egui::Mesh::default();
            for i in 0..n {
                let val = bands[i];
                let pk = peaks[i];
                let x = plot_rect.left() + gap + i as f32 * (bar_w + gap);
                let fill_h = plot_rect.height() * val;
                let mut y = plot_rect.bottom();
                while y - seg_h >= plot_rect.bottom() - fill_h {
                    let frac_y = (plot_rect.bottom() - y) / plot_rect.height().max(1.0);
                    let color = band_color(frac_y, tokens);
                    let seg =
                        Rect::from_min_max(Pos2::new(x, y - seg_h), Pos2::new(x + bar_w, y));
                    mesh.add_colored_rect(seg, color);
                    y -= step_h;
                }
                if pk > 0.02 {
                    let pk_y = (plot_rect.bottom() - plot_rect.height() * pk)
                        .clamp(plot_rect.top(), plot_rect.bottom() - 2.0);
                    let cap =
                        Rect::from_min_max(Pos2::new(x, pk_y), Pos2::new(x + bar_w, pk_y + 2.0));
                    mesh.add_colored_rect(cap, band_color(pk, tokens));
                }
            }
            painter.add(egui::Shape::mesh(mesh));
        }
        SpectrumStyle::SmoothCurve => {
            let mut pts = Vec::with_capacity(n);
            let mut pk_pts = Vec::with_capacity(n);
            for i in 0..n {
                let x =
                    plot_rect.left() + (i as f32 / (n - 1).max(1) as f32) * plot_rect.width();
                let y = plot_rect.bottom() - plot_rect.height() * bands[i];
                let py = plot_rect.bottom() - plot_rect.height() * peaks[i];
                pts.push(Pos2::new(x, y));
                pk_pts.push(Pos2::new(x, py));
            }
            if pts.len() >= 2 {
                let fill_col = tokens.accent.gamma_multiply(0.24);
                let mut mesh = egui::Mesh::default();
                let base_y = plot_rect.bottom();
                for &pt in &pts {
                    mesh.colored_vertex(pt, fill_col);
                    mesh.colored_vertex(Pos2::new(pt.x, base_y), fill_col);
                }
                for i in 0..pts.len() - 1 {
                    let idx = (i * 2) as u32;
                    mesh.add_triangle(idx, idx + 1, idx + 2);
                    mesh.add_triangle(idx + 1, idx + 3, idx + 2);
                }
                painter.add(egui::Shape::mesh(mesh));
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
            let cap_col = tokens.text_primary.gamma_multiply(0.85);
            let mut mesh = egui::Mesh::default();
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
                mesh.add_colored_rect(bar, color);
                if pk > 0.03 {
                    let ph = half_max * pk;
                    mesh.add_colored_rect(
                        Rect::from_min_max(
                            Pos2::new(x, mid_y - ph - 1.5),
                            Pos2::new(x + bar_w, mid_y - ph),
                        ),
                        cap_col,
                    );
                    mesh.add_colored_rect(
                        Rect::from_min_max(
                            Pos2::new(x, mid_y + ph),
                            Pos2::new(x + bar_w, mid_y + ph + 1.5),
                        ),
                        cap_col,
                    );
                }
            }
            painter.add(egui::Shape::mesh(mesh));
        }
        SpectrumStyle::GlowBars => {
            let mut glow_mesh = egui::Mesh::default();
            let mut core_mesh = egui::Mesh::default();
            for i in 0..n {
                let val = bands[i];
                let pk = peaks[i];
                let x = plot_rect.left() + gap + i as f32 * (bar_w + gap);
                let fill_h = (plot_rect.height() * val).max(1.5);
                let color = band_color(val, tokens);
                let bar = Rect::from_min_max(
                    Pos2::new(x, plot_rect.bottom() - fill_h),
                    Pos2::new(x + bar_w, plot_rect.bottom()),
                );
                if val > 0.02 {
                    glow_mesh.add_colored_rect(
                        bar.expand2(Vec2::new(2.5, 3.0)),
                        color.gamma_multiply(0.14 + 0.14 * val),
                    );
                    glow_mesh.add_colored_rect(
                        bar.expand2(Vec2::new(1.2, 1.5)),
                        color.gamma_multiply(0.28 + 0.18 * val),
                    );
                }
                core_mesh.add_colored_rect(bar, color);
                if pk > 0.02 {
                    let pk_y = (plot_rect.bottom() - plot_rect.height() * pk)
                        .clamp(plot_rect.top(), plot_rect.bottom() - 2.0);
                    let cap =
                        Rect::from_min_max(Pos2::new(x, pk_y), Pos2::new(x + bar_w, pk_y + 2.0));
                    glow_mesh.add_colored_rect(cap.expand(1.5), color.gamma_multiply(0.35));
                    core_mesh.add_colored_rect(cap, tokens.text_primary);
                }
            }
            painter.add(egui::Shape::mesh(glow_mesh));
            painter.add(egui::Shape::mesh(core_mesh));
        }
        SpectrumStyle::RadialRing => {
            let ring_rect = rect.shrink(8.0);
            let center = ring_rect.center();
            let max_r = (ring_rect.width().min(ring_rect.height()) * 0.46).max(20.0);
            let bass = app.spectrum_visual.bass_energy;
            let inner_r = max_r * 0.42 + bass * (max_r * 0.07);
            let bar_span = (max_r - inner_r).max(8.0);

            if bass > 0.02 {
                painter.circle_stroke(
                    center,
                    inner_r,
                    Stroke::new(5.0, tokens.accent.gamma_multiply(0.12 + 0.22 * bass)),
                );
            }
            painter.circle_stroke(
                center,
                inner_r,
                Stroke::new(1.5, tokens.border_subtle.gamma_multiply(0.9)),
            );

            let stroke_w = ((std::f32::consts::TAU * inner_r / n as f32) * 0.56).clamp(2.5, 7.5);
            let half_core = stroke_w * 0.5;
            let half_glow = (stroke_w + 3.0) * 0.5;
            let peak_r = (stroke_w * 0.42).max(1.3);
            let peak_col = tokens.text_primary.gamma_multiply(0.85);
            let mut glow_mesh = egui::Mesh::default();
            let mut core_mesh = egui::Mesh::default();

            for i in 0..n {
                let val = bands[i];
                let pk = peaks[i];
                let angle = -std::f32::consts::FRAC_PI_2
                    + (i as f32 / n as f32) * std::f32::consts::TAU;
                let dir = Vec2::new(angle.cos(), angle.sin());
                let perp = Vec2::new(-dir.y, dir.x);
                let p0 = center + dir * (inner_r + 2.0);
                let len = (bar_span * val).max(2.0);
                let p1 = center + dir * (inner_r + 2.0 + len);
                let col = band_color(val, tokens);

                if val > 0.04 {
                    push_oriented_quad(
                        &mut glow_mesh,
                        p0,
                        p1,
                        perp * half_glow,
                        col.gamma_multiply(0.18 + 0.14 * val),
                    );
                }
                push_oriented_quad(&mut core_mesh, p0, p1, perp * half_core, col);

                if pk > 0.03 {
                    let pk_pos = center + dir * (inner_r + 2.0 + bar_span * pk);
                    core_mesh.add_colored_rect(
                        Rect::from_center_size(pk_pos, Vec2::splat(peak_r * 2.0)),
                        peak_col,
                    );
                }
            }
            painter.add(egui::Shape::mesh(glow_mesh));
            painter.add(egui::Shape::mesh(core_mesh));
        }
    }
}

fn push_oriented_quad(
    mesh: &mut egui::Mesh,
    p0: Pos2,
    p1: Pos2,
    offset: Vec2,
    color: Color32,
) {
    let base = mesh.vertices.len() as u32;
    mesh.colored_vertex(p0 - offset, color);
    mesh.colored_vertex(p0 + offset, color);
    mesh.colored_vertex(p1 + offset, color);
    mesh.colored_vertex(p1 - offset, color);
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base, base + 2, base + 3);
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

    #[test]
    fn bass_energy_tracks_low_bands_and_decays_to_zero() {
        let mut st = SpectrumVisualState::default();
        let mut bass_hit = [0.0_f32; SPECTRUM_BANDS];
        bass_hit[0] = 0.95;
        bass_hit[1] = 0.85;
        bass_hit[2] = 0.70;
        for _ in 0..10 {
            st.step(&bass_hit, 0.016);
        }
        assert!(st.bass_energy > 0.65, "expected high bass energy, got {}", st.bass_energy);

        let silence = [0.0_f32; SPECTRUM_BANDS];
        for _ in 0..120 {
            st.step(&silence, 0.016);
        }
        assert!(st.bass_energy < 0.02, "expected bass energy decay, got {}", st.bass_energy);
    }
}

