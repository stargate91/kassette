use crate::color_utils::mix_rgb;
use eframe::egui;
use egui::{Color32, Pos2, Sense, Stroke, Vec2};
use std::f32::consts::TAU;

pub(crate) use rack_ui::{
    compute_restored_window_rect, draw_titlebar_drag_strip, handle_window_resize_edges,
};

fn paint_arc_polyline(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_cw_top_deg: f32,
    end_cw_top_deg: f32,
    stroke: Stroke,
    steps: usize,
) {
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let deg = start_cw_top_deg + (end_cw_top_deg - start_cw_top_deg) * t;
            let rad = (deg / 360.0) * TAU;
            Pos2::new(center.x + radius * rad.sin(), center.y - radius * rad.cos())
        })
        .collect();
    painter.add(egui::Shape::line(pts, stroke));
}

/// Modern minimalist vector Sonde emblem (Sonar / Cepheid Ring) drawn in the titlebar and About dialog.
pub(crate) fn draw_brand_badge(ui: &mut egui::Ui, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(19.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let accent_rgb = [accent.r(), accent.g(), accent.b()];
    let bg_rgb = mix_rgb([20, 25, 34], accent_rgb, 0.07);
    let rim_rgb = mix_rgb([46, 58, 76], accent_rgb, 0.16);
    let inner_rgb = mix_rgb(accent_rgb, [225, 240, 255], 0.46);

    let bg = Color32::from_rgb(bg_rgb[0], bg_rgb[1], bg_rgb[2]);
    let rim = Color32::from_rgb(rim_rgb[0], rim_rgb[1], rim_rgb[2]);
    let inner = Color32::from_rgb(inner_rgb[0], inner_rgb[1], inner_rgb[2]);
    let core = Color32::from_rgb(242, 246, 252);

    let badge = rect.shrink(0.5);
    painter.rect(badge, 4.0, bg, Stroke::new(0.8, rim), egui::StrokeKind::Inside);

    let c = badge.center();
    let half = badge.width() * 0.5;
    // Outer 270-deg orbital arc (12 o'clock clockwise to 9 o'clock)
    paint_arc_polyline(
        &painter,
        c,
        half * 0.72,
        0.0,
        270.0,
        Stroke::new(2.0, accent),
        24,
    );
    // Inner broken resonance arcs
    paint_arc_polyline(
        &painter,
        c,
        half * 0.41,
        252.0,
        355.0,
        Stroke::new(1.2, inner),
        12,
    );
    paint_arc_polyline(
        &painter,
        c,
        half * 0.41,
        52.0,
        178.0,
        Stroke::new(1.2, inner),
        14,
    );
    // Focal center dot
    painter.circle_filled(c, half * 0.16, core);
}

/// Vector-drawn Minimize / Maximize / Close buttons laid out right-to-left inside the titlebar.
pub(crate) fn draw_window_controls(ui: &mut egui::Ui) {
    let labels = rack_ui::WindowControlLabels {
        minimize: crate::i18n::t("window.minimize"),
        maximize: crate::i18n::t("window.maximize"),
        restore: crate::i18n::t("window.restore"),
        close: crate::i18n::t("window.close"),
    };
    rack_ui::draw_window_controls(ui, &labels);
}
