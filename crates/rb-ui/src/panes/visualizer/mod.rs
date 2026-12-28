mod meters_view;
mod spectrum_view;

use crate::KassetteApp;
use crate::panes::{PaneKind, PendingAction, pane_count_in_tree, pane_header_bar};
use crate::theme::ThemeTokens;
use crate::visualizers::{VisualizerCategory, VisualizerMode};
use crate::widgets::pane_pill_button;
use eframe::egui;

pub(crate) fn show_visualizer_pane(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let active_cat = app.visualizers.mode.category();
    let close_kind = (pane_count_in_tree(&app.tree) > 1).then_some(PaneKind::Visualizer);
    pane_header_bar(ui, action, tokens, close_kind, |ui, _action| {
        for cat in VisualizerCategory::ALL {
            if pane_pill_button(ui, cat.label(), active_cat == cat, tokens).clicked()
                && active_cat != cat
            {
                app.visualizers.mode = cat.modes()[0];
            }
        }
        let sub_modes = active_cat.modes();
        if sub_modes.len() > 1 {
            ui.add_space(2.0);
            egui::ComboBox::from_id_salt("visualizer_substyle_combo")
                .selected_text(app.visualizers.mode.label())
                .show_ui(ui, |ui| {
                    for &mode in sub_modes {
                        ui.selectable_value(&mut app.visualizers.mode, mode, mode.label());
                    }
                });
        }
    });

    match active_cat {
        VisualizerCategory::Spectrum => spectrum_view::draw_spectrum_view(app, tokens, ui),
        VisualizerCategory::Meters => meters_view::draw_meters_view(app, tokens, ui),
    }
}

pub(super) fn visualizer_canvas_bg(app: &KassetteApp, tokens: ThemeTokens) -> egui::Color32 {
    if app.appearance.backdrop_rendered {
        egui::Color32::from_rgba_unmultiplied(
            tokens.bg_canvas.r(),
            tokens.bg_canvas.g(),
            tokens.bg_canvas.b(),
            72,
        )
    } else {
        tokens.bg_canvas
    }
}

pub(super) fn draw_mode_context_menu(ui: &mut egui::Ui, current: &mut VisualizerMode) {
    for (idx, &cat) in VisualizerCategory::ALL.iter().enumerate() {
        if idx > 0 {
            ui.separator();
        }
        for &mode in cat.modes() {
            if ui.radio_value(current, mode, mode.label()).clicked() {
                ui.close();
            }
        }
    }
}

