use crate::cassette_icon::cassette_contrast_ink;
use crate::color_utils::mix_rgb;
use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};

pub(crate) use rack_ui::{
    compute_restored_window_rect, draw_titlebar_drag_strip, handle_window_resize_edges,
};

/// Modern minimalist vector cassette emblem drawn next to the app name inside the custom titlebar.
pub(crate) fn draw_brand_badge(ui: &mut egui::Ui, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(24.0, 15.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let accent_rgb = [accent.r(), accent.g(), accent.b()];
    let ink_rgb = cassette_contrast_ink(accent_rgb);
    let ink = Color32::from_rgb(ink_rgb[0], ink_rgb[1], ink_rgb[2]);
    let hi_rgb = mix_rgb(accent_rgb, [255, 255, 255], 0.24);
    let label_hi = Color32::from_rgb(hi_rgb[0], hi_rgb[1], hi_rgb[2]);
    let reel_col = Color32::from_rgb(242, 245, 250);

    painter.rect_filled(rect, 2.5, accent);

    let strip = Rect::from_min_max(
        Pos2::new(rect.left() + 2.5, rect.top() + 1.8),
        Pos2::new(rect.right() - 2.5, rect.top() + 4.0),
    );
    painter.rect_filled(strip, 1.0, label_hi);

    let win = Rect::from_min_max(
        Pos2::new(rect.left() + 2.8, rect.top() + 5.0),
        Pos2::new(rect.right() - 2.8, rect.top() + 10.6),
    );
    painter.rect_filled(win, 1.8, ink);

    let tape_rect = Rect::from_center_size(win.center(), Vec2::new(5.0, 2.4));
    painter.rect_filled(tape_rect, 0.5, accent.gamma_multiply(0.45));
    painter.hline(
        tape_rect.left()..=tape_rect.right(),
        win.center().y,
        Stroke::new(0.8, accent.gamma_multiply(0.85)),
    );

    let reel_y = win.center().y;
    for rx in [rect.left() + 6.8, rect.right() - 6.8] {
        let c = Pos2::new(rx, reel_y);
        painter.circle_filled(c, 1.85, reel_col);
        painter.circle_filled(c, 0.8, ink);
    }

    let trap = vec![
        Pos2::new(rect.left() + 5.4, rect.bottom() - 3.2),
        Pos2::new(rect.right() - 5.4, rect.bottom() - 3.2),
        Pos2::new(rect.right() - 4.0, rect.bottom()),
        Pos2::new(rect.left() + 4.0, rect.bottom()),
    ];
    painter.add(egui::Shape::convex_polygon(trap, ink, Stroke::NONE));
    for px in [rect.left() + 8.0, rect.right() - 8.0] {
        painter.circle_filled(Pos2::new(px, rect.bottom() - 1.5), 0.7, accent);
    }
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
