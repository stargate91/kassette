use eframe::egui;
use egui::{Color32, CursorIcon, PointerButton, Pos2, Rect, ResizeDirection, Sense, Stroke, Vec2, ViewportCommand};

/// Paints a 1px border around undecorated windows and handles 8-direction OS edge resizing.
pub(crate) fn handle_window_resize_edges(ctx: &egui::Context, border_color: Color32) {
    let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if is_maximized {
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

fn mix_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    [
        (a[0] as f32 * inv + b[0] as f32 * t).round() as u8,
        (a[1] as f32 * inv + b[1] as f32 * t).round() as u8,
        (a[2] as f32 * inv + b[2] as f32 * t).round() as u8,
    ]
}

fn cassette_contrast_ink(accent: [u8; 3]) -> [u8; 3] {
    let luma = 0.2126 * accent[0] as f32 + 0.7152 * accent[1] as f32 + 0.0722 * accent[2] as f32;
    if luma < 45.0 {
        [240, 244, 250]
    } else {
        [20, 23, 30]
    }
}

fn in_rounded_rect(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> bool {
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    let cx = if x < x0 + r {
        x0 + r
    } else if x > x1 - r {
        x1 - r
    } else {
        x
    };
    let cy = if y < y0 + r {
        y0 + r
    } else if y > y1 - r {
        y1 - r
    } else {
        y
    };
    let dx = x - cx;
    let dy = y - cy;
    dx * dx + dy * dy <= r * r
}

fn sample_cassette(nx: f32, ny: f32, accent: [u8; 3]) -> [u8; 4] {
    if !in_rounded_rect(nx, ny, 0.05, 0.185, 0.95, 0.815, 0.085) {
        return [0, 0, 0, 0];
    }

    let ink = cassette_contrast_ink(accent);
    let label_hi = mix_rgb(accent, [255, 255, 255], 0.24);
    let reel_col = [242, 245, 250];
    let tape_bg = mix_rgb(ink, accent, 0.35);
    let tape_bar = mix_rgb(ink, accent, 0.72);

    // Bottom trapezoid capstan cutout
    if (0.68..=0.815).contains(&ny) {
        let t = (ny - 0.68) / (0.815 - 0.68);
        let left = 0.255 - 0.05 * t;
        let right = 0.745 + 0.05 * t;
        if (left..=right).contains(&nx) {
            for gx in [0.35_f32, 0.65] {
                let dx = nx - gx;
                let dy = ny - 0.752;
                if dx * dx + dy * dy <= 0.025 * 0.025 {
                    return [accent[0], accent[1], accent[2], 255];
                }
            }
            return [ink[0], ink[1], ink[2], 255];
        }
    }

    // Center tape window
    if in_rounded_rect(nx, ny, 0.145, 0.395, 0.855, 0.625, 0.06) {
        for rx in [0.31_f32, 0.69] {
            let dx = nx - rx;
            let dy = ny - 0.51;
            let d2 = dx * dx + dy * dy;
            if d2 <= 0.074 * 0.074 {
                if d2 <= 0.032 * 0.032 {
                    return [ink[0], ink[1], ink[2], 255];
                }
                return [reel_col[0], reel_col[1], reel_col[2], 255];
            }
        }
        if in_rounded_rect(nx, ny, 0.415, 0.455, 0.585, 0.565, 0.02) {
            if (0.495..=0.525).contains(&ny) {
                return [tape_bar[0], tape_bar[1], tape_bar[2], 255];
            }
            return [tape_bg[0], tape_bg[1], tape_bg[2], 255];
        }
        return [ink[0], ink[1], ink[2], 255];
    }

    // Top minimalist label highlight strip
    if in_rounded_rect(nx, ny, 0.13, 0.25, 0.87, 0.34, 0.032) {
        return [label_hi[0], label_hi[1], label_hi[2], 255];
    }

    [accent[0], accent[1], accent[2], 255]
}

/// Renders an anti-aliased (4x4 supersampled) modern minimalist cassette RGBA icon tinted with `accent_rgb`.
pub fn build_cassette_icon_rgba(accent_rgb: [u8; 3], size: u32) -> Vec<u8> {
    let size = size.max(16);
    let mut rgba = vec![0_u8; (size * size * 4) as usize];
    let inv = 1.0 / size as f32;
    for py in 0..size {
        for px in 0..size {
            let mut r_acc = 0_u32;
            let mut g_acc = 0_u32;
            let mut b_acc = 0_u32;
            let mut a_acc = 0_u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let nx = (px as f32 + (sx as f32 + 0.5) * 0.25) * inv;
                    let ny = (py as f32 + (sy as f32 + 0.5) * 0.25) * inv;
                    let [r, g, b, a] = sample_cassette(nx, ny, accent_rgb);
                    let a32 = a as u32;
                    r_acc += r as u32 * a32;
                    g_acc += g as u32 * a32;
                    b_acc += b as u32 * a32;
                    a_acc += a32;
                }
            }
            let idx = ((py * size + px) * 4) as usize;
            if let (Some(r), Some(g), Some(b)) = (
                r_acc.checked_div(a_acc),
                g_acc.checked_div(a_acc),
                b_acc.checked_div(a_acc),
            ) {
                rgba[idx] = r as u8;
                rgba[idx + 1] = g as u8;
                rgba[idx + 2] = b as u8;
                rgba[idx + 3] = (a_acc / 16) as u8;
            }
        }
    }
    rgba
}

/// Builds an `egui::IconData` for the window/taskbar icon tinted with `accent_rgb`.
pub fn build_cassette_icon_data(accent_rgb: [u8; 3], size: u32) -> egui::IconData {
    let size = size.max(16);
    egui::IconData {
        rgba: build_cassette_icon_rgba(accent_rgb, size),
        width: size,
        height: size,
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
        let font_id = egui::FontId::proportional(11.5);
        let mut job = egui::text::LayoutJob::simple(
            title.to_string(),
            font_id,
            text_color,
            (rect.width() - 16.0).max(20.0),
        );
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = painter.layout_job(job);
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
    if close_resp.on_hover_text("Close").clicked() {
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
    let max_tip = if is_maximized { "Restore" } else { "Maximize" };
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
    if min_resp.on_hover_text("Minimize").clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cassette_icon_rgba_reflects_accent_and_has_transparent_background() {
        let icon_a = build_cassette_icon_data([82, 214, 145], 32);
        let icon_b = build_cassette_icon_data([235, 148, 72], 32);
        assert_eq!(icon_a.width, 32);
        assert_eq!(icon_a.height, 32);
        assert_eq!(icon_a.rgba.len(), 32 * 32 * 4);
        assert_ne!(icon_a.rgba, icon_b.rgba);
        // Top-left corner outside cassette body is transparent
        assert_eq!(icon_a.rgba[3], 0);
        // Contains opaque pixels tinted with the requested accent color
        assert!(
            icon_a
                .rgba
                .as_chunks::<4>()
                .0
                .contains(&[82, 214, 145, 255])
        );
    }
}

