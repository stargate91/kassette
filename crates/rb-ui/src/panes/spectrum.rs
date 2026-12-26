use crate::KassetteApp;
use crate::panes::{PaneKind, PendingAction, pane_count_in_tree, pane_header_bar};
use crate::theme::ThemeTokens;
use crate::visualizers::SpectrumStyle;
use crate::widgets::pane_pill_button;
use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};

pub(crate) fn show_spectrum(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let close_kind = (pane_count_in_tree(&app.tree) > 1).then_some(PaneKind::Spectrum);
    pane_header_bar(ui, action, tokens, close_kind, |ui, _action| {
        for mode in SpectrumStyle::ALL {
            if pane_pill_button(ui, mode.label(), app.visualizers.spectrum_style == mode, tokens)
                .clicked()
            {
                app.visualizers.spectrum_style = mode;
            }
        }
    });

    let avail = ui.available_size();
    let (rect, resp) = ui.allocate_exact_size(avail.max(Vec2::new(80.0, 60.0)), Sense::click());
    resp.context_menu(|ui| {
        for mode in SpectrumStyle::ALL {
            if ui
                .radio_value(&mut app.visualizers.spectrum_style, mode, mode.label())
                .clicked()
            {
                ui.close();
            }
        }
    });

    let painter = ui.painter_at(rect);
    let bg_col = if app.appearance.backdrop_rendered {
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

    let plot_rect = if app.visualizers.spectrum_style.is_waterfall() {
        Rect::from_min_max(
            Pos2::new(rect.left() + 4.0, rect.top() + 4.0),
            Pos2::new(rect.right() - 34.0, rect.bottom() - 4.0),
        )
    } else {
        Rect::from_min_max(
            Pos2::new(rect.left() + 4.0, rect.top() + 4.0),
            Pos2::new(rect.right() - 4.0, rect.bottom() - 16.0),
        )
    };

    if !app.visualizers.spectrum_style.is_radial() && !app.visualizers.spectrum_style.is_waterfall() {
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

    let bands = &app.visualizers.spectrum_visual.smoothed;
    let peaks = &app.visualizers.spectrum_visual.peaks;
    let n = bands.len();
    let gap = 2.0;
    let bar_w = ((plot_rect.width() - gap * (n as f32 + 1.0)) / n as f32).max(2.0);

    match app.visualizers.spectrum_style {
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
            let bass = app.visualizers.spectrum_visual.bass_energy;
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
        SpectrumStyle::Waterfall => {
            if let Some(tex) = app.visualizers.waterfall.ensure_texture(ui.ctx(), tokens.accent) {
                painter.image(
                    tex.id(),
                    plot_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            let max_hz = (app.visualizers.waterfall.sample_rate as f32 * 0.5).clamp(8_000.0, 24_000.0);
            let font = egui::FontId::monospace(9.0);
            // Draw cutoff guides at 16 / 18.5 / 20 kHz so lossy transcode shelves stand out cleanly.
            for (hz, label, col) in [
                (16_000.0_f32, "16k", tokens.danger.gamma_multiply(0.55)),
                (18_500.0_f32, "18.5k", tokens.warn.gamma_multiply(0.45)),
                (20_000.0_f32, "20k", tokens.accent.gamma_multiply(0.50)),
            ] {
                if hz <= max_hz * 0.98 {
                    let y = plot_rect.bottom() - (hz / max_hz) * plot_rect.height();
                    painter.hline(plot_rect.left()..=plot_rect.right(), y, Stroke::new(1.0, col));
                    painter.text(
                        Pos2::new(plot_rect.right() + 3.0, y),
                        egui::Align2::LEFT_CENTER,
                        label,
                        font.clone(),
                        tokens.text_muted,
                    );
                }
            }
            for frac in [0.0_f32, 0.35, 1.0] {
                let y = plot_rect.bottom() - frac * plot_rect.height();
                let khz = (frac * max_hz / 1000.0).round() as u32;
                let lbl = if khz == 0 { "0".to_string() } else { format!("{khz}k") };
                painter.text(
                    Pos2::new(plot_rect.right() + 3.0, y.clamp(plot_rect.top() + 6.0, plot_rect.bottom() - 6.0)),
                    egui::Align2::LEFT_CENTER,
                    lbl,
                    font.clone(),
                    tokens.text_muted,
                );
            }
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

