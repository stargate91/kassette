use super::{draw_mode_context_menu, visualizer_canvas_bg};
use crate::KassetteApp;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Pos2, Rect, Sense, Stroke, Vec2};

pub(super) fn draw_meters_view(app: &mut KassetteApp, tokens: ThemeTokens, ui: &mut egui::Ui) {
    let (pk_l, pk_r) = app.audio.metrics.peaks();
    let (rms_l, rms_r) = app.audio.metrics.rms_peaks();
    let scope = app.audio.metrics.scope_samples();
    draw_digital_and_scope(ui, app, pk_l, pk_r, rms_l, rms_r, &scope, tokens);
}

#[allow(clippy::too_many_arguments)]
fn draw_digital_and_scope(
    ui: &mut egui::Ui,
    app: &mut KassetteApp,
    pk_l: f32,
    pk_r: f32,
    rms_l: f32,
    rms_r: f32,
    scope: &[f32],
    tokens: ThemeTokens,
) {
    let to_dbfs = |amp: f32| -> f32 {
        if amp <= 1e-5 { -90.0 } else { (20.0 * amp.log10()).clamp(-90.0, 0.0) }
    };
    let norm_db = |db: f32| -> f32 { ((db + 60.0) / 60.0).clamp(0.0, 1.0) };

    let accent = tokens.accent;
    let bg = visualizer_canvas_bg(app, tokens);
    let border = Stroke::new(1.0, tokens.border_subtle.gamma_multiply(0.55));

    for (ch, pk, rms) in [("L", pk_l, rms_l), ("R", pk_r, rms_r)] {
        let pk_db = to_dbfs(pk);
        let rms_db = to_dbfs(rms);
        let pk_s = format!("{pk_db:5.1}");
        let rms_s = format!("{rms_db:5.1}");
        ui.horizontal(|ui| {
            ui.monospace(crate::i18n::tf(
                "visualizer.peak_rms",
                &[("ch", ch), ("peak", &pk_s), ("rms", &rms_s)],
            ));
        });
        let w = ui.available_width().max(60.0);
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 12.0), Sense::click());
        resp.context_menu(|ui| draw_mode_context_menu(ui, &mut app.visualizers.mode));
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 3.0, bg);
        p.rect_stroke(rect, 3.0, border, egui::StrokeKind::Inside);
        let pk_norm = norm_db(pk_db);
        let rms_norm = norm_db(rms_db);
        let bar_col = if pk_db > -1.0 {
            tokens.danger
        } else if pk_db > -6.0 {
            tokens.warn
        } else {
            accent
        };
        if rms_norm > 0.0 {
            let r_rect = Rect::from_min_max(
                rect.min,
                Pos2::new(rect.left() + rect.width() * rms_norm, rect.bottom()),
            );
            p.rect_filled(r_rect, 2.0, bar_col.gamma_multiply(0.68));
        }
        if pk_norm > 0.0 {
            let p_rect = Rect::from_min_max(
                rect.min,
                Pos2::new(rect.left() + rect.width() * pk_norm, rect.bottom()),
            );
            p.rect_filled(
                Rect::from_min_max(
                    Pos2::new((p_rect.right() - 3.0).max(rect.left()), rect.top()),
                    p_rect.max,
                ),
                1.0,
                bar_col,
            );
        }
    }

    ui.add_space(6.0);
    let avail = ui.available_size().max(Vec2::new(80.0, 50.0));
    let (rect, resp) = ui.allocate_exact_size(avail, Sense::click());
    resp.context_menu(|ui| draw_mode_context_menu(ui, &mut app.visualizers.mode));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, bg);
    painter.rect_stroke(rect, 4.0, border, egui::StrokeKind::Inside);
    let mid_y = rect.center().y;
    painter.hline(
        rect.left()..=rect.right(),
        mid_y,
        Stroke::new(1.0, tokens.border_subtle.gamma_multiply(0.65)),
    );

    let n = scope.len();
    if n >= 2 {
        let half_h = (rect.height() - 8.0) * 0.5;
        let pts: Vec<Pos2> = scope
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let x = rect.left() + (i as f32 / (n - 1) as f32) * rect.width();
                let y = mid_y - s.clamp(-1.0, 1.0) * half_h;
                Pos2::new(x, y)
            })
            .collect();
        painter.add(egui::Shape::line(pts, Stroke::new(1.6, accent)));
    }
}

