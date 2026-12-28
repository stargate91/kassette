use crate::fonts::semibold_font;
use crate::tokens::ThemeTokens;
use egui::{CornerRadius, Margin, Pos2, Sense, Stroke, Vec2};

/// Section heading with subtle accent pill and bottom hairline separator.
pub fn section_header(ui: &mut egui::Ui, title: &str, tokens: &ThemeTokens) {
    ui.horizontal(|ui| {
        let (pill, _) = ui.allocate_exact_size(Vec2::new(3.0, 13.0), Sense::hover());
        ui.painter().rect_filled(pill, 1.5, tokens.accent);
        ui.label(
            egui::RichText::new(title)
                .font(semibold_font(12.5))
                .color(tokens.text_primary),
        );
    });
    ui.add_space(2.0);
}

/// Elevated panel card container with a subtle border and section header.
pub fn section_card<R>(
    ui: &mut egui::Ui,
    title: &str,
    tokens: &ThemeTokens,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Frame::new()
        .fill(tokens.bg_elevated)
        .stroke(Stroke::new(1.0, tokens.border_subtle))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            section_header(ui, title, tokens);
            ui.add_space(4.0);
            add_contents(ui)
        })
        .inner
}

/// Compact vector clear ("x") button for filter inputs.
pub fn clear_icon_button(ui: &mut egui::Ui, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(16.0, 16.0), Sense::click());
    let visuals = ui.style().interact(&resp);
    if resp.hovered() {
        ui.painter().rect_filled(rect, 3.0, visuals.bg_fill);
    }
    let c = rect.center();
    let d = 3.2;
    let s = Stroke::new(1.3, visuals.text_color());
    ui.painter().line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], s);
    ui.painter().line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, -d)], s);
    resp.on_hover_text(tooltip)
}

pub struct SearchFilterResponse {
    pub changed: bool,
    pub cleared: bool,
    pub submitted: bool,
    pub response: egui::Response,
}

/// Single-line search/filter input with vector magnifying glass, accent focus border, and clear button.
#[allow(clippy::too_many_arguments)]
pub fn search_filter_input(
    ui: &mut egui::Ui,
    id_salt: &str,
    query: &mut String,
    hint: &str,
    width: f32,
    request_focus: bool,
    clear_tooltip: &str,
    tokens: &ThemeTokens,
) -> SearchFilterResponse {
    let box_w = width.max(72.0);
    let edit_id = ui.make_persistent_id(id_salt);
    let focused = ui.memory(|m| m.has_focus(edit_id));
    let border_col = if focused {
        tokens.accent.gamma_multiply(0.85)
    } else {
        tokens.border_subtle
    };

    let mut changed = false;
    let mut cleared = false;
    let mut submitted = false;

    let frame = egui::Frame::new()
        .fill(tokens.bg_canvas)
        .stroke(Stroke::new(1.0, border_col))
        .corner_radius(4.0)
        .inner_margin(Margin::symmetric(6, 1));

    let resp = frame
        .show(ui, |ui| {
            // Keep total input height (18 px content + 2x2 px inner margin = 22 px) identical
            // to adjacent 22 px header pills and playlist tabs.
            ui.spacing_mut().interact_size.y = 18.0;
            ui.set_height(18.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (ico_r, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                let ico_col = if focused {
                    tokens.accent
                } else {
                    tokens.text_muted
                };
                paint_search_icon(ui.painter(), ico_r, ico_col);
                let has_text = !query.is_empty();
                let clear_reserve = if has_text { 20.0 } else { 0.0 };
                let edit_w = (box_w - 30.0 - clear_reserve).max(28.0);
                let te_resp = ui.add_sized(
                    [edit_w, 18.0],
                    egui::TextEdit::singleline(query)
                        .id(edit_id)
                        .frame(egui::Frame::NONE)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text(hint)
                        .desired_width(edit_w),
                );
                if request_focus {
                    te_resp.request_focus();
                }
                changed = te_resp.changed();
                let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
                if enter_pressed && (te_resp.has_focus() || te_resp.lost_focus()) {
                    submitted = true;
                }
                if has_text {
                    let esc_clear = (te_resp.has_focus() || te_resp.lost_focus())
                        && ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if clear_icon_button(ui, clear_tooltip).clicked() || esc_clear {
                        query.clear();
                        changed = true;
                        cleared = true;
                    }
                }
                te_resp
            })
            .inner
        })
        .inner;

    SearchFilterResponse {
        changed,
        cleared,
        submitted,
        response: resp,
    }
}

fn paint_search_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let center = rect.center() - Vec2::splat(1.2);
    let r = (rect.width().min(rect.height()) * 0.28).max(2.5);
    let stroke = Stroke::new(1.3, color);
    painter.circle_stroke(center, r, stroke);
    let handle_start = center + Vec2::splat(r * 0.72);
    let handle_end = rect.max - Vec2::splat(1.5);
    painter.line_segment([handle_start, handle_end], stroke);
}

/// Compact pill toggle button used across pane toolbars and mode switches.
pub fn pane_pill_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tokens: &ThemeTokens,
) -> egui::Response {
    let enabled = ui.is_enabled();
    let font = egui::TextStyle::Small.resolve(ui.style());
    let text_col = if !enabled {
        tokens.text_muted.gamma_multiply(0.55)
    } else if active {
        tokens.accent_text
    } else {
        tokens.text_primary
    };
    let text_galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font, text_col));
    let desired = Vec2::new((text_galley.size().x + 14.0).max(28.0), 22.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hovered = enabled && resp.hovered();
    let fill = if active {
        tokens.accent.gamma_multiply(if hovered { 0.26 } else { 0.18 })
    } else if hovered {
        tokens.bg_elevated
    } else {
        tokens.bg_surface.gamma_multiply(0.75)
    };
    let stroke_col = if active {
        tokens.accent.gamma_multiply(if hovered { 0.85 } else { 0.60 })
    } else if hovered {
        tokens.accent.gamma_multiply(0.45)
    } else {
        tokens.border_subtle
    };
    let p = ui.painter();
    p.rect_filled(rect, 5.0, fill);
    p.rect_stroke(rect, 5.0, Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
    let text_pos = Pos2::new(
        rect.center().x - text_galley.size().x * 0.5,
        rect.center().y - text_galley.size().y * 0.5,
    );
    p.galley(text_pos, text_galley, text_col);
    resp
}

