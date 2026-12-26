use crate::cassette_icon::cassette_contrast_ink;
use crate::color_utils::mix_rgb;
use eframe::egui;
use egui::{Color32, CursorIcon, PointerButton, Pos2, Rect, ResizeDirection, Sense, Stroke, Vec2, ViewportCommand};

/// Clamps restored or initial window size and position to stay within the active monitor bounds.
pub(crate) fn compute_restored_window_rect(
    saved_size: Option<Vec2>,
    saved_pos: Option<Pos2>,
    cur_outer_pos: Option<Pos2>,
    monitor_size: Option<Vec2>,
) -> (Vec2, Option<Pos2>) {
    let mut size = saved_size.unwrap_or(Vec2::new(1200.0, 760.0));
    if let Some(mon) = monitor_size {
        size.x = size.x.clamp(640.0, (mon.x - 16.0).max(640.0));
        size.y = size.y.clamp(420.0, (mon.y - 48.0).max(420.0));
    } else {
        size.x = size.x.max(640.0);
        size.y = size.y.max(420.0);
    }

    let mut target_pos = saved_pos.or(cur_outer_pos);
    if let (Some(pos), Some(mon)) = (target_pos.as_mut(), monitor_size) {
        if pos.x >= 0.0 {
            pos.x = pos.x.clamp(0.0, (mon.x - size.x).max(0.0));
        }
        if pos.y >= 0.0 {
            pos.y = pos.y.clamp(0.0, (mon.y - size.y - 40.0).max(0.0));
        }
    }
    (size, target_pos)
}

/// Paints a 1px border around undecorated windows and handles 8-direction OS edge resizing.
pub(crate) fn handle_window_resize_edges(ctx: &egui::Context, border_color: Color32) {
    let skip_edges = ctx.input(|i| {
        i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)
    });
    if skip_edges {
        return;
    }

    let rect = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("custom_window_border"),
    ));
    painter.rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0, border_color),
        egui::StrokeKind::Inside,
    );

    let (hover_pos, primary_pressed) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed()));
    let Some(pos) = hover_pos else {
        return;
    };

    const EDGE: f32 = 5.0;
    const TOP_BUTTON_GUARD_W: f32 = 180.0;
    let on_top_buttons =
        pos.x > rect.right() - TOP_BUTTON_GUARD_W && pos.y <= rect.top() + 28.0;

    let left = pos.x <= rect.left() + EDGE;
    let right = pos.x >= rect.right() - EDGE;
    let top = !on_top_buttons && pos.y <= rect.top() + 3.0;
    let bottom = pos.y >= rect.bottom() - EDGE;

    let resize = match (left, right, top, bottom) {
        (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeNeSw)),
        (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeNwSe)),
        (true, _, false, false) => Some((ResizeDirection::West, CursorIcon::ResizeHorizontal)),
        (_, true, false, false) => Some((ResizeDirection::East, CursorIcon::ResizeHorizontal)),
        (false, false, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeVertical)),
        (false, false, _, true) => Some((ResizeDirection::South, CursorIcon::ResizeVertical)),
        _ => None,
    };

    if let Some((dir, icon)) = resize {
        ctx.set_cursor_icon(icon);
        if primary_pressed {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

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

    // Outer rounded cassette shell
    painter.rect_filled(rect, 2.5, accent);

    // Minimalist top label strip
    let strip = Rect::from_min_max(
        Pos2::new(rect.left() + 2.5, rect.top() + 1.8),
        Pos2::new(rect.right() - 2.5, rect.top() + 4.0),
    );
    painter.rect_filled(strip, 1.0, label_hi);

    // Center tape window
    let win = Rect::from_min_max(
        Pos2::new(rect.left() + 2.8, rect.top() + 5.0),
        Pos2::new(rect.right() - 2.8, rect.top() + 10.6),
    );
    painter.rect_filled(win, 1.8, ink);

    // Tape strip between reels
    let tape_rect = Rect::from_center_size(win.center(), Vec2::new(5.0, 2.4));
    painter.rect_filled(tape_rect, 0.5, accent.gamma_multiply(0.45));
    painter.hline(
        tape_rect.left()..=tape_rect.right(),
        win.center().y,
        Stroke::new(0.8, accent.gamma_multiply(0.85)),
    );

    // Reels with dark center spindle holes
    let reel_y = win.center().y;
    for rx in [rect.left() + 6.8, rect.right() - 6.8] {
        let c = Pos2::new(rx, reel_y);
        painter.circle_filled(c, 1.85, reel_col);
        painter.circle_filled(c, 0.8, ink);
    }

    // Bottom trapezoid capstan bridge + guide pins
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

#[derive(Clone)]
struct CachedTitleGalley {
    title: String,
    max_w_px: i32,
    color: Color32,
    galley: std::sync::Arc<egui::Galley>,
}

/// Interactive center drag strip + double-click maximize toggle for the custom titlebar.
pub(crate) fn draw_titlebar_drag_strip(ui: &mut egui::Ui, title: &str) {
    let avail = ui.available_size();
    if avail.x <= 24.0 {
        return;
    }
    let bar_h = ui.text_style_height(&egui::TextStyle::Body).max(22.0);
    let desired = Vec2::new(avail.x, bar_h);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());

    if !title.is_empty() {
        let painter = ui.painter_at(rect);
        let text_color = ui.visuals().weak_text_color();
        let max_w = (rect.width() - 16.0).max(20.0);
        let max_w_px = max_w.round() as i32;
        let cache_id = egui::Id::unique("titlebar_drag_galley");
        let galley = ui
            .ctx()
            .data(|d| {
                d.get_temp::<CachedTitleGalley>(cache_id)
                    .filter(|c| c.title == title && c.max_w_px == max_w_px && c.color == text_color)
                    .map(|c| std::sync::Arc::clone(&c.galley))
            })
            .unwrap_or_else(|| {
                let font_id = egui::FontId::proportional(11.5);
                let mut job = egui::text::LayoutJob::simple(
                    title.to_string(),
                    font_id,
                    text_color,
                    max_w,
                );
                job.wrap.max_rows = 1;
                job.wrap.break_anywhere = true;
                let g = painter.layout_job(job);
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        cache_id,
                        CachedTitleGalley {
                            title: title.to_string(),
                            max_w_px,
                            color: text_color,
                            galley: std::sync::Arc::clone(&g),
                        },
                    );
                });
                g
            });
        let text_pos = Pos2::new(
            (rect.center().x - galley.size().x * 0.5).max(rect.left() + 6.0),
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, text_color);
    }

    if resp.double_clicked() {
        let is_max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!is_max));
    } else if resp.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// Vector-drawn Minimize / Maximize / Close buttons laid out right-to-left inside the titlebar.
pub(crate) fn draw_window_controls(ui: &mut egui::Ui) {
    let is_maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let btn_size = Vec2::new(30.0, 22.0);
    let icon_color = ui.visuals().text_color();
    let hover_bg = ui.visuals().widgets.hovered.bg_fill;

    let (close_rect, close_resp) = ui.allocate_exact_size(btn_size, Sense::click());
    let close_hovered = close_resp.hovered();
    if close_hovered {
        ui.painter()
            .rect_filled(close_rect, 3.0, Color32::from_rgb(212, 42, 52));
    }
    let cx = close_rect.center();
    let d = 4.2;
    let x_color = if close_hovered { Color32::WHITE } else { icon_color };
    let stroke = Stroke::new(1.3, x_color);
    let p = ui.painter();
    p.line_segment([cx + Vec2::new(-d, -d), cx + Vec2::new(d, d)], stroke);
    p.line_segment([cx + Vec2::new(-d, d), cx + Vec2::new(d, -d)], stroke);
    if close_resp.on_hover_text(crate::i18n::t("window.close")).clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }

    let (max_rect, max_resp) = ui.allocate_exact_size(btn_size, Sense::click());
    if max_resp.hovered() {
        ui.painter().rect_filled(max_rect, 3.0, hover_bg);
    }
    let mc = max_rect.center();
    let box_stroke = Stroke::new(1.2, icon_color);
    if is_maximized {
        let front = Rect::from_center_size(mc + Vec2::new(-1.2, 1.2), Vec2::splat(7.2));
        let back = Rect::from_center_size(mc + Vec2::new(1.4, -1.4), Vec2::splat(7.2));
        ui.painter().line_segment(
            [Pos2::new(back.left() + 1.5, back.top()), back.right_top()],
            box_stroke,
        );
        ui.painter()
            .line_segment([back.right_top(), Pos2::new(back.right(), back.bottom() - 1.5)], box_stroke);
        ui.painter()
            .rect_stroke(front, 0.5, box_stroke, egui::StrokeKind::Inside);
    } else {
        let sq = Rect::from_center_size(mc, Vec2::splat(8.5));
        ui.painter()
            .rect_stroke(sq, 0.5, box_stroke, egui::StrokeKind::Inside);
    }
    let max_tip = if is_maximized {
        crate::i18n::t("window.restore")
    } else {
        crate::i18n::t("window.maximize")
    };
    if max_resp.on_hover_text(max_tip).clicked() {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
    }

    let (min_rect, min_resp) = ui.allocate_exact_size(btn_size, Sense::click());
    if min_resp.hovered() {
        ui.painter().rect_filled(min_rect, 3.0, hover_bg);
    }
    let min_c = min_resp.rect.center();
    ui.painter().line_segment(
        [
            Pos2::new(min_c.x - 4.5, min_c.y + 2.5),
            Pos2::new(min_c.x + 4.5, min_c.y + 2.5),
        ],
        Stroke::new(1.3, icon_color),
    );
    if min_resp.on_hover_text(crate::i18n::t("window.minimize")).clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_window_rect_clamps_bottom_right_overflow_onto_monitor() {
        let (size, pos) = compute_restored_window_rect(
            Some(Vec2::new(1200.0, 760.0)),
            None,
            Some(Pos2::new(1450.0, 880.0)),
            Some(Vec2::new(1920.0, 1080.0)),
        );
        assert_eq!(size, Vec2::new(1200.0, 760.0));
        let p = pos.unwrap();
        assert!(p.x <= 720.0 && p.x >= 0.0);
        assert!(p.y <= 280.0 && p.y >= 0.0);
    }

    #[test]
    fn restored_window_rect_prefers_saved_position_and_shrinks_oversized_window() {
        let (size, pos) = compute_restored_window_rect(
            Some(Vec2::new(1400.0, 1100.0)),
            Some(Pos2::new(120.0, 80.0)),
            Some(Pos2::new(1450.0, 880.0)),
            Some(Vec2::new(1280.0, 720.0)),
        );
        assert_eq!(size, Vec2::new(1264.0, 672.0));
        assert_eq!(pos, Some(Pos2::new(16.0, 8.0)));
    }
}

