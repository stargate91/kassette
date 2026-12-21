use super::{PrefActions, PreferencesState};
use crate::theme::{PlayerDockPosition, ThemeConfig, ThemePreset, ThemeTokens};
use eframe::egui;

pub(super) fn show_appearance_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut PreferencesState,
    theme: &mut ThemeConfig,
    tokens: &ThemeTokens,
    actions: &mut PrefActions,
) {
    let accent = tokens.accent;

    ui.heading("Theme & Layout");
    ui.label("Preset:");
    ui.horizontal_wrapped(|ui| {
        for preset in ThemePreset::ALL {
            if ui
                .selectable_label(theme.preset == preset, preset.label())
                .clicked()
            {
                theme.preset = preset;
                theme.accent_rgb = preset.default_accent();
                actions.theme_changed = true;
            }
        }
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("Player Dock:");
        if ui
            .radio_value(&mut theme.dock_position, PlayerDockPosition::Bottom, "Bottom")
            .clicked()
        {
            actions.theme_changed = true;
        }
        if ui
            .radio_value(&mut theme.dock_position, PlayerDockPosition::Top, "Top")
            .clicked()
        {
            actions.theme_changed = true;
        }
    });
    if ui
        .add(
            egui::Slider::new(&mut theme.row_height, 18.0..=34.0)
                .text("Playlist Row Height (px)")
                .fixed_decimals(0),
        )
        .changed()
    {
        actions.theme_changed = true;
    }
    ui.horizontal(|ui| {
        let scale_resp = ui.add(
            egui::Slider::new(&mut theme.font_scale, 0.85..=1.4)
                .text("UI Scale")
                .fixed_decimals(2),
        );
        if scale_resp.dragged() {
            state.pending_scale_commit_at = None;
            ui.label(egui::RichText::new("(release to apply)").small().weak());
        } else if scale_resp.drag_stopped() || scale_resp.lost_focus() {
            state.pending_scale_commit_at = None;
            actions.theme_changed = true;
        } else if scale_resp.changed() {
            state.pending_scale_commit_at =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(160));
        }
        if ui.button("100%").clicked() {
            theme.font_scale = 1.0;
            state.pending_scale_commit_at = None;
            actions.theme_changed = true;
        }
    });
    if let Some(deadline) = state.pending_scale_commit_at {
        let now = std::time::Instant::now();
        if now >= deadline {
            state.pending_scale_commit_at = None;
            actions.theme_changed = true;
        } else {
            ctx.request_repaint_after(deadline - now);
        }
    }
    ui.horizontal(|ui| {
        ui.label("Base Accent Color:");
        let mut c = accent;
        if ui.color_edit_button_srgba(&mut c).changed() {
            theme.accent_rgb = [c.r(), c.g(), c.b()];
            actions.theme_changed = true;
        }
    });
    if ui
        .checkbox(
            &mut theme.adaptive_accent,
            "Adaptive Accent (extract vibrant color from playing album art)",
        )
        .changed()
    {
        actions.theme_changed = true;
    }
}

