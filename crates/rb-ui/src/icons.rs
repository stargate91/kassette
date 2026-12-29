use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Prev,
    Play,
    Pause,
    Stop,
    Next,
    Random,
    Shuffle,
    Repeat,
    RepeatOne,
    Equalizer,
    #[allow(dead_code)]
    Search,
    Close,
    Maximize,
    Restore,
    ChevronUp,
    ChevronDown,
    ChevronRight,
    Plus,
    Disc,
    Star,
    StarOutline,
    Note,
    Heart,
    Warning,
    Download,
}

/// Paints a crisp vector icon centered inside `rect`.
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: IconKind, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.5;
    let stroke = Stroke::new((s * 0.16).clamp(1.2, 2.0), color);

    match icon {
        IconKind::Prev => {
            let bar_w = (s * 0.22).max(1.8);
            painter.rect_filled(
                Rect::from_center_size(c + Vec2::new(-s * 0.46, 0.0), Vec2::new(bar_w, s * 1.05)),
                0.5,
                color,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    c + Vec2::new(-s * 0.22, 0.0),
                    c + Vec2::new(s * 0.52, -s * 0.54),
                    c + Vec2::new(s * 0.52, s * 0.54),
                ],
                color,
                Stroke::NONE,
            ));
        }
        IconKind::Next => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    c + Vec2::new(s * 0.22, 0.0),
                    c + Vec2::new(-s * 0.52, -s * 0.54),
                    c + Vec2::new(-s * 0.52, s * 0.54),
                ],
                color,
                Stroke::NONE,
            ));
            let bar_w = (s * 0.22).max(1.8);
            painter.rect_filled(
                Rect::from_center_size(c + Vec2::new(s * 0.46, 0.0), Vec2::new(bar_w, s * 1.05)),
                0.5,
                color,
            );
        }
        IconKind::Play => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    c + Vec2::new(-s * 0.34, -s * 0.56),
                    c + Vec2::new(s * 0.58, 0.0),
                    c + Vec2::new(-s * 0.34, s * 0.56),
                ],
                color,
                Stroke::NONE,
            ));
        }
        IconKind::Pause => {
            let w = (s * 0.28).max(2.2);
            let dx = s * 0.28;
            painter.rect_filled(
                Rect::from_center_size(c + Vec2::new(-dx, 0.0), Vec2::new(w, s * 1.05)),
                0.8,
                color,
            );
            painter.rect_filled(
                Rect::from_center_size(c + Vec2::new(dx, 0.0), Vec2::new(w, s * 1.05)),
                0.8,
                color,
            );
        }
        IconKind::Stop => {
            painter.rect_filled(Rect::from_center_size(c, Vec2::splat(s * 0.92)), 1.5, color);
        }
        IconKind::Random => {
            let die = Rect::from_center_size(c, Vec2::splat(s * 1.18));
            let corner = (s * 0.22).max(1.5);
            painter.rect_stroke(die, corner, stroke, egui::StrokeKind::Middle);
            let pip_r = (s * 0.12).max(1.1);
            let d = s * 0.28;
            for offset in [
                Vec2::ZERO,
                Vec2::new(-d, -d),
                Vec2::new(d, -d),
                Vec2::new(-d, d),
                Vec2::new(d, d),
            ] {
                painter.circle_filled(c + offset, pip_r, color);
            }
        }
        IconKind::Shuffle => {
            // Two crossing paths with arrow heads
            let y1 = -s * 0.36;
            let y2 = s * 0.36;
            painter.line_segment([c + Vec2::new(-s * 0.62, y1), c + Vec2::new(-s * 0.22, y1)], stroke);
            painter.line_segment([c + Vec2::new(-s * 0.22, y1), c + Vec2::new(s * 0.22, y2)], stroke);
            painter.line_segment([c + Vec2::new(s * 0.22, y2), c + Vec2::new(s * 0.58, y2)], stroke);

            painter.line_segment([c + Vec2::new(-s * 0.62, y2), c + Vec2::new(-s * 0.22, y2)], stroke);
            painter.line_segment([c + Vec2::new(-s * 0.22, y2), c + Vec2::new(s * 0.22, y1)], stroke);
            painter.line_segment([c + Vec2::new(s * 0.22, y1), c + Vec2::new(s * 0.58, y1)], stroke);

            let ah = s * 0.22;
            for ay in [y1, y2] {
                let tip = c + Vec2::new(s * 0.65, ay);
                painter.line_segment([tip, tip + Vec2::new(-ah, -ah)], stroke);
                painter.line_segment([tip, tip + Vec2::new(-ah, ah)], stroke);
            }
        }
        IconKind::Repeat | IconKind::RepeatOne => {
            let r = Rect::from_center_size(c, Vec2::new(s * 1.15, s * 0.78));
            painter.line_segment([r.left_top() + Vec2::new(2.0, 0.0), r.right_top() - Vec2::new(2.0, 0.0)], stroke);
            painter.line_segment([r.right_top(), r.right_bottom() - Vec2::new(0.0, 2.0)], stroke);
            painter.line_segment([r.right_bottom() - Vec2::new(2.0, 0.0), r.left_bottom() + Vec2::new(2.0, 0.0)], stroke);
            painter.line_segment([r.left_bottom(), r.left_top() + Vec2::new(0.0, 2.0)], stroke);
            let ah = s * 0.20;
            let top_tip = r.right_top() - Vec2::new(1.0, 0.0);
            painter.line_segment([top_tip, top_tip + Vec2::new(-ah, -ah)], stroke);
            painter.line_segment([top_tip, top_tip + Vec2::new(-ah, ah)], stroke);
            if icon == IconKind::RepeatOne {
                painter.line_segment([c + Vec2::new(0.0, -s * 0.22), c + Vec2::new(0.0, s * 0.24)], stroke);
            }
        }
        IconKind::Equalizer => {
            for (dx, knob_y) in [(-0.42_f32, -0.18_f32), (0.0, 0.22), (0.42, -0.05)] {
                let x = c.x + s * dx;
                painter.line_segment(
                    [Pos2::new(x, c.y - s * 0.55), Pos2::new(x, c.y + s * 0.55)],
                    stroke,
                );
                painter.circle_filled(Pos2::new(x, c.y + s * knob_y), (s * 0.18).max(1.8), color);
            }
        }
        IconKind::Search => {
            let center = c + Vec2::new(-s * 0.12, -s * 0.12);
            let r = s * 0.42;
            painter.circle_stroke(center, r, stroke);
            let dir = Vec2::new(0.707, 0.707);
            painter.line_segment([center + dir * r, center + dir * (r + s * 0.45)], stroke);
        }
        IconKind::Close => {
            let d = s * 0.48;
            painter.line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], stroke);
            painter.line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, -d)], stroke);
        }
        IconKind::Maximize => {
            let sq = Rect::from_center_size(c, Vec2::splat(s * 0.96));
            painter.rect_stroke(
                sq,
                0.5,
                Stroke::new((s * 0.16).clamp(1.2, 1.8), color),
                egui::StrokeKind::Inside,
            );
        }
        IconKind::Restore => {
            let front = Rect::from_center_size(
                c + Vec2::new(-s * 0.12, s * 0.12),
                Vec2::splat(s * 0.80),
            );
            let back = Rect::from_center_size(
                c + Vec2::new(s * 0.14, -s * 0.14),
                Vec2::splat(s * 0.80),
            );
            let bstroke = Stroke::new((s * 0.15).clamp(1.1, 1.6), color);
            painter.line_segment(
                [Pos2::new(back.left() + s * 0.18, back.top()), back.right_top()],
                bstroke,
            );
            painter.line_segment(
                [back.right_top(), Pos2::new(back.right(), back.bottom() - s * 0.18)],
                bstroke,
            );
            painter.rect_stroke(front, 0.5, bstroke, egui::StrokeKind::Inside);
        }
        IconKind::ChevronUp => {
            let dx = s * 0.45;
            let dy = s * 0.22;
            painter.line_segment([c + Vec2::new(-dx, dy), c + Vec2::new(0.0, -dy)], stroke);
            painter.line_segment([c + Vec2::new(0.0, -dy), c + Vec2::new(dx, dy)], stroke);
        }
        IconKind::ChevronDown => {
            let dx = s * 0.45;
            let dy = s * 0.22;
            painter.line_segment([c + Vec2::new(-dx, -dy), c + Vec2::new(0.0, dy)], stroke);
            painter.line_segment([c + Vec2::new(0.0, dy), c + Vec2::new(dx, -dy)], stroke);
        }
        IconKind::ChevronRight => {
            let dx = s * 0.22;
            let dy = s * 0.45;
            painter.line_segment([c + Vec2::new(-dx, -dy), c + Vec2::new(dx, 0.0)], stroke);
            painter.line_segment([c + Vec2::new(dx, 0.0), c + Vec2::new(-dx, dy)], stroke);
        }
        IconKind::Plus => {
            let d = s * 0.50;
            painter.line_segment([c + Vec2::new(-d, 0.0), c + Vec2::new(d, 0.0)], stroke);
            painter.line_segment([c + Vec2::new(0.0, -d), c + Vec2::new(0.0, d)], stroke);
        }
        IconKind::Disc => {
            painter.circle_stroke(c, s * 0.62, stroke);
            painter.circle_stroke(c, s * 0.20, stroke);
        }
        IconKind::Star | IconKind::StarOutline => {
            let outer = s * 0.72;
            let inner = s * 0.30;
            let mut pts = Vec::with_capacity(10);
            for i in 0..10 {
                let ang = -std::f32::consts::FRAC_PI_2 + (i as f32) * (std::f32::consts::PI / 5.0);
                let r = if i % 2 == 0 { outer } else { inner };
                pts.push(c + Vec2::new(ang.cos(), ang.sin()) * r);
            }
            if icon == IconKind::Star {
                // Five triangles around center keep the concave star convex-safe in egui painter.
                for i in 0..5 {
                    let prev = pts[(i * 2 + 9) % 10];
                    let tip = pts[i * 2];
                    let next = pts[i * 2 + 1];
                    painter.add(egui::Shape::convex_polygon(
                        vec![c, prev, tip, next],
                        color,
                        Stroke::NONE,
                    ));
                }
            } else {
                pts.push(pts[0]);
                painter.add(egui::Shape::line(pts, Stroke::new((s * 0.14).clamp(1.0, 1.6), color)));
            }
        }
        IconKind::Note => {
            let head_c = c + Vec2::new(-s * 0.14, s * 0.34);
            painter.circle_filled(head_c, (s * 0.26).max(2.0), color);
            let stem_x = head_c.x + (s * 0.20).max(1.5);
            let stem_top = c.y - s * 0.56;
            painter.line_segment([Pos2::new(stem_x, head_c.y), Pos2::new(stem_x, stem_top)], stroke);
            painter.line_segment(
                [Pos2::new(stem_x, stem_top), Pos2::new(stem_x + s * 0.36, stem_top + s * 0.22)],
                stroke,
            );
        }
        IconKind::Heart => {
            let r = (s * 0.28).max(1.8);
            let lc = c + Vec2::new(-r * 0.72, -s * 0.12);
            let rc = c + Vec2::new(r * 0.72, -s * 0.12);
            painter.circle_filled(lc, r, color);
            painter.circle_filled(rc, r, color);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    lc + Vec2::new(-r * 0.92, r * 0.25),
                    rc + Vec2::new(r * 0.92, r * 0.25),
                    c + Vec2::new(0.0, s * 0.58),
                ],
                color,
                Stroke::NONE,
            ));
        }
        IconKind::Warning => {
            let top = c + Vec2::new(0.0, -s * 0.58);
            let bl = c + Vec2::new(-s * 0.58, s * 0.50);
            let br = c + Vec2::new(s * 0.58, s * 0.50);
            painter.add(egui::Shape::line(vec![top, br, bl, top], stroke));
            painter.line_segment([c + Vec2::new(0.0, -s * 0.20), c + Vec2::new(0.0, s * 0.12)], stroke);
            painter.circle_filled(c + Vec2::new(0.0, s * 0.30), (s * 0.10).max(1.1), color);
        }
        IconKind::Download => {
            // Downward arrow + tray base
            painter.line_segment([c + Vec2::new(0.0, -s * 0.55), c + Vec2::new(0.0, s * 0.24)], stroke);
            painter.line_segment(
                [c + Vec2::new(0.0, s * 0.24), c + Vec2::new(-s * 0.32, -s * 0.08)],
                stroke,
            );
            painter.line_segment(
                [c + Vec2::new(0.0, s * 0.24), c + Vec2::new(s * 0.32, -s * 0.08)],
                stroke,
            );
            painter.line_segment([c + Vec2::new(-s * 0.52, s * 0.50), c + Vec2::new(s * 0.52, s * 0.50)], stroke);
        }
    }
}

pub fn icon_button(
    ui: &mut egui::Ui,
    icon: IconKind,
    size: Vec2,
    tooltip: &str,
    active: bool,
    accent: Color32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let visuals = ui.style().interact(&resp);
    let fill = if active {
        accent.gamma_multiply(0.22)
    } else if resp.hovered() {
        visuals.bg_fill
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 5.0, fill);
    }
    if active {
        ui.painter().rect_stroke(
            rect,
            5.0,
            Stroke::new(1.0, accent.gamma_multiply(0.7)),
            egui::StrokeKind::Inside,
        );
    }
    let fg = if active { accent } else { visuals.text_color() };
    paint_icon(ui.painter(), rect.shrink(3.0), icon, fg);
    resp.on_hover_text(tooltip)
}

pub fn contrast_ink(bg: Color32) -> Color32 {
    let luma = (bg.r() as u32 * 299 + bg.g() as u32 * 587 + bg.b() as u32 * 114) / 1000;
    if luma > 140 {
        Color32::from_gray(16)
    } else {
        Color32::WHITE
    }
}

pub fn primary_play_button(
    ui: &mut egui::Ui,
    playing: bool,
    accent: Color32,
    tooltip: &str,
) -> egui::Response {
    let size = Vec2::new(34.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.hovered() {
        accent.gamma_multiply(1.12)
    } else {
        accent
    };
    ui.painter().rect_filled(rect, 15.0, fill);
    let ink = contrast_ink(accent);
    let icon = if playing { IconKind::Pause } else { IconKind::Play };
    paint_icon(ui.painter(), rect.shrink(5.0), icon, ink);
    resp.on_hover_text(tooltip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_ink_handles_max_rgb_without_overflow() {
        assert_eq!(contrast_ink(Color32::WHITE), Color32::from_gray(16));
        assert_eq!(contrast_ink(Color32::BLACK), Color32::WHITE);
        assert_eq!(contrast_ink(Color32::from_rgb(82, 214, 145)), Color32::from_gray(16));
    }
}

