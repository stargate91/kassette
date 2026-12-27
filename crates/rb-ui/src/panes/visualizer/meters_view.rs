use super::draw_mode_context_menu;
use crate::KassetteApp;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crate::visualizers::VisualizerMode;
use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use std::time::Instant;

pub(super) fn draw_meters_view(app: &mut KassetteApp, tokens: ThemeTokens, ui: &mut egui::Ui) {
    let (pk_l, pk_r) = app.audio.metrics.peaks();
    let (rms_l, rms_r) = app.audio.metrics.rms_peaks();
    let scope = app.audio.metrics.scope_samples();

    let now = Instant::now();
    let dt = app
        .visualizers
        .vu_ballistics
        .last_update
        .map(|prev| (now - prev).as_secs_f32())
        .unwrap_or(1.0 / 60.0);
    app.visualizers.vu_ballistics.last_update = Some(now);
    app.visualizers.vu_ballistics.step(rms_l, rms_r, dt);

    let (scope_l, scope_r) = app.audio.metrics.stereo_scope_samples();
    if app.visualizers.mode == VisualizerMode::PhaseScope {
        app.visualizers.phase_scope.push_frame(&scope_l, &scope_r);
    }

    match app.visualizers.mode {
        VisualizerMode::PhaseScope => {
            draw_phase_scope_view(ui, app, tokens);
        }
        VisualizerMode::AnalogNeedles => {
            let avail = ui.available_size().max(Vec2::new(140.0, 90.0));
            if avail.x >= 260.0 {
                ui.columns(2, |cols| {
                    let r0 = draw_analog_vu_gauge(
                        &mut cols[0],
                        "L",
                        app.visualizers.vu_ballistics.needle_l,
                        None,
                        tokens,
                    );
                    let r1 = draw_analog_vu_gauge(
                        &mut cols[1],
                        "R",
                        app.visualizers.vu_ballistics.needle_r,
                        None,
                        tokens,
                    );
                    r0.context_menu(|ui| draw_mode_context_menu(ui, &mut app.visualizers.mode));
                    r1.context_menu(|ui| draw_mode_context_menu(ui, &mut app.visualizers.mode));
                });
            } else {
                let each_h = ((avail.y - 6.0) * 0.5).max(70.0);
                egui::ScrollArea::vertical()
                    .id_salt("vu_stacked_scroll")
                    .show_kassette(ui, |ui| {
                        let r0 = draw_analog_vu_gauge(
                            ui,
                            "L",
                            app.visualizers.vu_ballistics.needle_l,
                            Some(each_h),
                            tokens,
                        );
                        ui.add_space(4.0);
                        let r1 = draw_analog_vu_gauge(
                            ui,
                            "R",
                            app.visualizers.vu_ballistics.needle_r,
                            Some(each_h),
                            tokens,
                        );
                        r0.context_menu(|ui| draw_mode_context_menu(ui, &mut app.visualizers.mode));
                        r1.context_menu(|ui| draw_mode_context_menu(ui, &mut app.visualizers.mode));
                    });
            }
        }
        _ => {
            draw_digital_and_scope(ui, app, pk_l, pk_r, rms_l, rms_r, &scope, tokens);
        }
    }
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
    let bg = tokens.bg_canvas;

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
        p.rect_filled(rect, 2.0, bg);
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
            p.rect_filled(r_rect, 2.0, bar_col.gamma_multiply(0.55));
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
    painter.rect_filled(rect, 3.0, bg);
    let mid_y = rect.center().y;
    painter.hline(rect.left()..=rect.right(), mid_y, Stroke::new(1.0, tokens.border_subtle));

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
        painter.add(egui::Shape::line(pts, Stroke::new(1.5, accent)));
    }
}

struct VuDialLut {
    arc_dirs: [(f32, f32); 29],
    tick_dirs: [(&'static str, f32, f32, bool); 5],
}

static VU_DIAL_LUT: std::sync::LazyLock<VuDialLut> = std::sync::LazyLock::new(|| {
    let start_ang = -138.0_f32.to_radians();
    let end_ang = -42.0_f32.to_radians();
    let arc_dirs = std::array::from_fn(|i| {
        let a = start_ang + (end_ang - start_ang) * (i as f32 / 28.0);
        (a.cos(), a.sin())
    });
    let ticks = [(0.0, "-20"), (0.35, "-10"), (0.60, "-6"), (0.80, "0"), (1.0, "+3")];
    let tick_dirs = ticks.map(|(t, lbl)| {
        let a = start_ang + (end_ang - start_ang) * t;
        (lbl, a.cos(), a.sin(), t >= 0.80)
    });
    VuDialLut { arc_dirs, tick_dirs }
});

fn draw_analog_vu_gauge(
    ui: &mut egui::Ui,
    channel: &str,
    level_norm: f32,
    max_h: Option<f32>,
    tokens: ThemeTokens,
) -> egui::Response {
    let avail = ui.available_size();
    let w = avail.x.max(84.0);
    let cap_h = max_h.unwrap_or(avail.y);
    let h = cap_h.min(w * 0.68).clamp(64.0, 170.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let p = ui.painter_at(rect);

    let dial_bg = if tokens.is_dark {
        Color32::from_rgb(28, 25, 22)
    } else {
        Color32::from_rgb(245, 238, 224)
    };
    p.rect_filled(rect, 6.0, dial_bg);
    p.rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0, tokens.border_subtle),
        egui::StrokeKind::Inside,
    );

    let pivot = Pos2::new(rect.center().x, rect.bottom() - 10.0);
    let radius = (rect.width() * 0.44).min(rect.height() - 24.0).max(16.0);
    let start_ang = -138.0_f32.to_radians();
    let end_ang = -42.0_f32.to_radians();

    // Draw scale arc & red overload zone (> 0.80) using precomputed trig directions
    let lut = &*VU_DIAL_LUT;
    let split = 23_usize; // step 22..28 corresponds to t >= 0.80 (23/28 = 0.82)
    let mut normal_pts = Vec::with_capacity(split + 1);
    for &(cx, cy) in &lut.arc_dirs[..=split] {
        normal_pts.push(pivot + Vec2::new(cx, cy) * radius);
    }
    p.add(egui::Shape::line(normal_pts, Stroke::new(1.5, tokens.text_muted)));

    let mut hot_pts = Vec::with_capacity(lut.arc_dirs.len() - split);
    for &(cx, cy) in &lut.arc_dirs[split..] {
        hot_pts.push(pivot + Vec2::new(cx, cy) * radius);
    }
    p.add(egui::Shape::line(hot_pts, Stroke::new(2.5, tokens.danger)));

    if radius >= 38.0 {
        let label_font = egui::FontId::monospace(9.5);
        for &(lbl, cx, cy, is_hot) in &lut.tick_dirs {
            let dir = Vec2::new(cx, cy);
            let col = if is_hot { tokens.danger } else { tokens.text_muted };
            p.line_segment([pivot + dir * (radius - 5.0), pivot + dir * radius], Stroke::new(1.2, col));
            p.text(
                pivot + dir * (radius - 14.0),
                egui::Align2::CENTER_CENTER,
                lbl,
                label_font.clone(),
                col,
            );
        }
    }

    p.text(
        Pos2::new(rect.left() + 12.0, rect.top() + 12.0),
        egui::Align2::LEFT_CENTER,
        format!("VU {channel}"),
        egui::FontId::monospace(10.5),
        tokens.accent,
    );

    let needle_ang = start_ang + (end_ang - start_ang) * level_norm.clamp(0.0, 1.0);
    let needle_dir = Vec2::new(needle_ang.cos(), needle_ang.sin());
    let needle_col = if level_norm > 0.82 { tokens.danger } else { tokens.accent };
    p.line_segment(
        [pivot, pivot + needle_dir * (radius - 2.0)],
        Stroke::new(2.0, needle_col),
    );
    p.circle_filled(pivot, 4.5, tokens.text_primary);
    resp
}

fn draw_phase_scope_view(ui: &mut egui::Ui, app: &mut KassetteApp, tokens: ThemeTokens) {
    let avail = ui.available_size().max(Vec2::new(110.0, 110.0));
    let corr_h = 26.0;
    let scope_size = Vec2::new(avail.x, (avail.y - corr_h - 6.0).max(76.0));
    let (rect, resp) = ui.allocate_exact_size(scope_size, Sense::click());
    resp.context_menu(|ui| draw_mode_context_menu(ui, &mut app.visualizers.mode));
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, tokens.bg_canvas);
    p.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, tokens.border_subtle),
        egui::StrokeKind::Inside,
    );

    let center = rect.center();
    let rad = (rect.width().min(rect.height()) * 0.44).max(24.0);
    let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;

    // 45-degree rotated Goniometer diamond (+M top, +L top-left, +R top-right, -S/+S sides)
    let top = center + Vec2::new(0.0, -rad);
    let bottom = center + Vec2::new(0.0, rad);
    let left = center + Vec2::new(-rad, 0.0);
    let right = center + Vec2::new(rad, 0.0);
    let grid_col = tokens.border_subtle.gamma_multiply(0.8);
    p.line_segment([top, right], Stroke::new(1.0, grid_col));
    p.line_segment([right, bottom], Stroke::new(1.0, grid_col));
    p.line_segment([bottom, left], Stroke::new(1.0, grid_col));
    p.line_segment([left, top], Stroke::new(1.0, grid_col));
    p.line_segment([left, right], Stroke::new(1.0, grid_col));
    p.line_segment([top, bottom], Stroke::new(1.0, grid_col));

    let axis_font = egui::FontId::monospace(9.5);
    for (pos, lbl) in [
        (center + Vec2::new(0.0, -rad - 6.0), "+M"),
        (center + Vec2::new(-rad * 0.62, -rad * 0.62), "L"),
        (center + Vec2::new(rad * 0.62, -rad * 0.62), "R"),
        (center + Vec2::new(-rad - 9.0, 0.0), "-S"),
        (center + Vec2::new(rad + 9.0, 0.0), "+S"),
    ] {
        if rect.contains(pos) {
            p.text(
                pos,
                egui::Align2::CENTER_CENTER,
                lbl,
                axis_font.clone(),
                tokens.text_muted,
            );
        }
    }

    let trail_len = app.visualizers.phase_scope.trail.len().max(1);
    for (t_idx, frame) in app.visualizers.phase_scope.trail.iter().enumerate() {
        let age_alpha = ((t_idx + 1) as f32 / trail_len as f32).powf(1.4);
        let dot_col = tokens.accent.gamma_multiply(0.22 + 0.68 * age_alpha);
        let line_col = tokens.accent.gamma_multiply(0.08 + 0.30 * age_alpha);
        let mut pts = Vec::with_capacity(frame.len());
        for &(l, r) in frame {
            let side = (l - r) * inv_sqrt2;
            let mid = (l + r) * inv_sqrt2;
            let pt = Pos2::new(
                center.x - side.clamp(-1.2, 1.2) * rad,
                center.y - mid.clamp(-1.2, 1.2) * rad,
            );
            pts.push(pt);
            if pt != center {
                p.circle_filled(pt, 1.3, dot_col);
            }
        }
        if pts.len() >= 2 && t_idx + 1 == trail_len {
            p.add(egui::Shape::line(pts, Stroke::new(1.0, line_col)));
        }
    }

    ui.add_space(4.0);
    let corr = app.visualizers.phase_scope.correlation;
    let (c_rect, _) = ui.allocate_exact_size(Vec2::new(avail.x, 20.0), Sense::hover());
    let cp = ui.painter_at(c_rect);
    cp.rect_filled(c_rect, 3.0, tokens.bg_canvas);
    let mid_x = c_rect.center().x;
    cp.vline(mid_x, c_rect.y_range(), Stroke::new(1.0, tokens.border_subtle));
    let bar_col = if corr < -0.15 {
        tokens.danger
    } else if corr < 0.15 {
        tokens.warn
    } else {
        tokens.success
    };
    let end_x = mid_x + (corr * (c_rect.width() * 0.48));
    let fill_rect = Rect::from_min_max(
        Pos2::new(mid_x.min(end_x), c_rect.top() + 3.0),
        Pos2::new(mid_x.max(end_x).max(mid_x.min(end_x) + 2.0), c_rect.bottom() - 3.0),
    );
    cp.rect_filled(fill_rect, 2.0, bar_col.gamma_multiply(0.75));
    let val_s = format!("{corr:+.2}");
    cp.text(
        c_rect.center(),
        egui::Align2::CENTER_CENTER,
        crate::i18n::tf("visualizer.correlation", &[("val", &val_s)]),
        egui::FontId::monospace(9.5),
        tokens.text_primary,
    );
}

