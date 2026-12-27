use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Pos2, Rect, Sense, Stroke, Vec2};

pub(crate) fn draw_peak_meter(
    ui: &mut egui::Ui,
    left: f32,
    right: f32,
    tokens: &ThemeTokens,
    width: f32,
) {
    let desired = Vec2::new(width.max(32.0), 16.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, tokens.bg_canvas);

    let half_h = (rect.height() - 3.0) * 0.5;
    for (idx, level) in [left, right].into_iter().enumerate() {
        let clamped = level.clamp(0.0, 1.0);
        let y = rect.top() + 1.0 + idx as f32 * (half_h + 1.0);
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 1.0, y),
            Pos2::new(
                rect.left() + 1.0 + (rect.width() - 2.0) * clamped,
                y + half_h,
            ),
        );
        let color = if clamped > 0.92 {
            tokens.danger
        } else if clamped > 0.7 {
            tokens.warn
        } else {
            tokens.accent
        };
        painter.rect_filled(bar, 1.0, color);
    }
}

/// Speaker / Mute toggle icon button.
pub(crate) fn mute_button(
    ui: &mut egui::Ui,
    muted: bool,
    volume: f32,
    tokens: &ThemeTokens,
) -> egui::Response {
    let size = Vec2::new(22.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().widgets.hovered.bg_fill);
    }
    let c = rect.center();
    let fg = if muted || volume <= 0.001 {
        tokens.danger
    } else {
        ui.visuals().text_color()
    };
    let p = ui.painter();
    p.rect_filled(
        Rect::from_center_size(c + Vec2::new(-4.5, 0.0), Vec2::new(3.0, 4.8)),
        0.5,
        fg,
    );
    p.add(egui::Shape::convex_polygon(
        vec![
            c + Vec2::new(-3.2, -2.4),
            c + Vec2::new(0.8, -5.2),
            c + Vec2::new(0.8, 5.2),
            c + Vec2::new(-3.2, 2.4),
        ],
        fg,
        Stroke::NONE,
    ));
    if muted || volume <= 0.001 {
        let s = Stroke::new(1.5, fg);
        p.line_segment([c + Vec2::new(2.2, -2.8), c + Vec2::new(6.8, 2.8)], s);
        p.line_segment([c + Vec2::new(2.2, 2.8), c + Vec2::new(6.8, -2.8)], s);
    } else {
        let s = Stroke::new(1.3, fg);
        p.line_segment([c + Vec2::new(2.8, -2.5), c + Vec2::new(3.8, 0.0)], s);
        p.line_segment([c + Vec2::new(3.8, 0.0), c + Vec2::new(2.8, 2.5)], s);
        if volume > 0.45 {
            p.line_segment([c + Vec2::new(5.2, -4.2), c + Vec2::new(6.6, 0.0)], s);
            p.line_segment([c + Vec2::new(6.6, 0.0), c + Vec2::new(5.2, 4.2)], s);
        }
    }
    resp.on_hover_text(if muted {
        crate::i18n::t("player.unmute_tip")
    } else {
        crate::i18n::t("player.mute_tip")
    })
}

/// Compact volume slider that strictly honors `width` instead of egui's default `100 px` minimum.
pub(crate) fn volume_slider(
    ui: &mut egui::Ui,
    volume: &mut f32,
    width: f32,
    height: f32,
) -> egui::Response {
    let prev = ui.spacing().slider_width;
    ui.spacing_mut().slider_width = width;
    let resp = ui.add_sized(
        [width, height],
        egui::Slider::new(volume, 0.0..=1.0).show_value(false),
    );
    ui.spacing_mut().slider_width = prev;
    resp
}

