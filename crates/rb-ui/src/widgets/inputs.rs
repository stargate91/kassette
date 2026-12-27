use crate::icons::{IconKind, paint_icon};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Sense, Vec2};

pub(crate) use rack_ui::SearchFilterResponse;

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
    rack_ui::search_filter_input(
        ui,
        id_salt,
        query,
        hint,
        width,
        request_focus,
        clear_tooltip,
        &tokens.to_rack(),
    )
}

/// Uniform compact pill button used across pane toolbars (`Follow`, `Fullscreen`, mode toggles).
pub(crate) fn pane_pill_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tokens: ThemeTokens,
) -> egui::Response {
    rack_ui::pane_pill_button(ui, label, active, &tokens.to_rack())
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
                if filled {
                    IconKind::Star
                } else {
                    IconKind::StarOutline
                },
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
