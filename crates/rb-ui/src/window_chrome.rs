use crate::sonde_icon::sonde_mark_texture;
use eframe::egui;
use egui::{Color32, Vec2};

pub(crate) use rack_ui::{
    compute_restored_window_rect, draw_titlebar_drag_strip, handle_window_resize_edges,
};

/// Transparent geometric Sonde mark PNG drawn in the custom titlebar (no background box).
pub(crate) fn draw_brand_badge(ui: &mut egui::Ui, _accent: Color32) {
    draw_brand_logo_sized(ui, Vec2::splat(17.0));
}

/// Transparent geometric Sonde mark PNG drawn at the given logical size (titlebar and About).
pub(crate) fn draw_brand_logo_sized(ui: &mut egui::Ui, size: Vec2) {
    let tex = sonde_mark_texture(ui.ctx());
    ui.add(egui::Image::new((tex.id(), size)));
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
