use crate::icons::{IconKind, paint_icon};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Pos2, Sense, Stroke, Vec2};

/// Compact vector clear ("x") button for filter inputs.
pub(crate) fn clear_icon_button(ui: &mut egui::Ui, tooltip: &str) -> egui::Response {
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

pub(crate) struct SearchFilterResponse {
    pub(crate) changed: bool,
    pub(crate) cleared: bool,
    pub(crate) submitted: bool,
    pub(crate) response: egui::Response,
}

/// Unified single-line search/filter input with leading search icon, focus accent border,
/// and inline clear button.
#[allow(clippy::too_many_arguments)]
pub(crate) fn search_filter_input(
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
        .inner_margin(egui::Margin::symmetric(6, 2));

    let resp = frame
        .show(ui, |ui| {
            ui.set_height(18.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (ico_r, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                paint_icon(
                    ui.painter(),
                    ico_r,
                    IconKind::Search,
                    if focused { tokens.accent } else { tokens.text_muted },
                );
                let has_text = !query.is_empty();
                let clear_reserve = if has_text { 20.0 } else { 0.0 };
                let edit_w = (box_w - 30.0 - clear_reserve).max(28.0);
                let te_resp = ui.add(
                    egui::TextEdit::singleline(query)
                        .id(edit_id)
                        .frame(egui::Frame::NONE)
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

/// Uniform compact pill button used across pane toolbars (`Follow`, `Fullscreen`, mode toggles).
pub(crate) fn pane_pill_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tokens: ThemeTokens,
) -> egui::Response {
    let enabled = ui.is_enabled();
    let font = egui::TextStyle::Small.resolve(ui.style());
    let text_col = if !enabled {
        tokens.text_muted.gamma_multiply(0.55)
    } else if active {
        tokens.accent
    } else {
        tokens.text_primary
    };
    let text_galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font, text_col));
    let desired = Vec2::new((text_galley.size().x + 14.0).max(28.0), 20.0);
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

/// Interactive 5-star rating selector; returns `Some(new_rating)` on click.
pub(crate) fn draw_rating_stars(
    ui: &mut egui::Ui,
    current: Option<u8>,
    tokens: &ThemeTokens,
) -> Option<Option<u8>> {
    let mut updated = None;
    let cur = current.unwrap_or(0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for star in 1..=5_u8 {
            let filled = star <= cur;
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
            let hovered = resp.hovered();
            let col = if filled {
                tokens.rating_star
            } else if hovered {
                tokens.accent
            } else {
                tokens.text_muted.gamma_multiply(0.65)
            };
            paint_icon(
                ui.painter(),
                rect.shrink(1.5),
                if filled { IconKind::Star } else { IconKind::StarOutline },
                col,
            );
            let star_s = star.to_string();
            if resp
                .on_hover_text(crate::i18n::tf("widgets.rate_star_tip", &[("star", &star_s)]))
                .clicked()
            {
                updated = Some(if current == Some(star) { None } else { Some(star) });
            }
        }
        if current.is_some()
            && ui
                .small_button(crate::i18n::t("common.clear"))
                .on_hover_text(crate::i18n::t("widgets.clear_rating_tip"))
                .clicked()
        {
            updated = Some(None);
        }
    });
    updated
}

