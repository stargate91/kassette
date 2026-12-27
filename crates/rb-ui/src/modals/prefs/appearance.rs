use super::section::pref_section;
use super::{PreferencesState, UiPrefActions};
use crate::i18n::{Locale, t};
use crate::theme::{PlayerDockPosition, PlayerDockStyle, ThemeConfig, ThemePreset, ThemeTokens};
use eframe::egui;

#[allow(clippy::too_many_arguments)]
pub(super) fn show_appearance_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut PreferencesState,
    locale: &mut Locale,
    theme: &mut ThemeConfig,
    tokens: &ThemeTokens,
    actions: &mut UiPrefActions,
) {
    let accent = tokens.accent;

    pref_section(ui, tokens, t("prefs.appearance.theme_layout"), |ui| {
        ui.horizontal(|ui| {
            ui.label(t("prefs.appearance.language"));
            let prev = *locale;
            egui::ComboBox::from_id_salt("pref_language_combo")
                .selected_text(locale.native_name())
                .show_ui(ui, |ui| {
                    for &loc in Locale::ALL {
                        ui.selectable_value(locale, loc, loc.native_name());
                    }
                });
            if *locale != prev {
                actions.locale_changed = Some(*locale);
            }
        });

        ui.label(t("prefs.appearance.preset"));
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
    });

    pref_section(ui, tokens, t("prefs.appearance.layout_scale_heading"), |ui| {
        ui.horizontal(|ui| {
            ui.label(t("prefs.appearance.player_dock"));
            if ui
                .radio_value(
                    &mut theme.dock_position,
                    PlayerDockPosition::Bottom,
                    t("prefs.appearance.dock_bottom"),
                )
                .clicked()
            {
                actions.theme_changed = true;
            }
            if ui
                .radio_value(
                    &mut theme.dock_position,
                    PlayerDockPosition::Top,
                    t("prefs.appearance.dock_top"),
                )
                .clicked()
            {
                actions.theme_changed = true;
            }
        });

        ui.horizontal(|ui| {
            ui.label(t("prefs.appearance.dock_style"));
            if ui
                .radio_value(
                    &mut theme.dock_style,
                    PlayerDockStyle::Standard,
                    t("prefs.appearance.dock_standard"),
                )
                .clicked()
            {
                actions.theme_changed = true;
            }
            if ui
                .radio_value(
                    &mut theme.dock_style,
                    PlayerDockStyle::Compact,
                    t("prefs.appearance.dock_compact"),
                )
                .clicked()
            {
                actions.theme_changed = true;
            }
        });

        if ui
            .add(
                egui::Slider::new(&mut theme.row_height, 18.0..=34.0)
                    .text(t("prefs.appearance.row_height"))
                    .fixed_decimals(0),
            )
            .changed()
        {
            actions.theme_changed = true;
        }

        ui.horizontal(|ui| {
            let scale_resp = ui.add(
                egui::Slider::new(&mut theme.font_scale, 0.85..=1.4)
                    .text(t("prefs.appearance.ui_scale"))
                    .fixed_decimals(2),
            );
            if scale_resp.dragged() {
                state.pending_scale_commit_at = None;
                ui.label(
                    egui::RichText::new(t("prefs.appearance.release_to_apply"))
                        .small()
                        .weak(),
                );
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
    });

    pref_section(ui, tokens, t("prefs.appearance.accent_glow_heading"), |ui| {
        ui.horizontal(|ui| {
            ui.label(t("prefs.appearance.base_accent"));
            let mut c = accent;
            if ui.color_edit_button_srgba(&mut c).changed() {
                theme.accent_rgb = [c.r(), c.g(), c.b()];
                actions.theme_changed = true;
            }
        });
        if ui
            .checkbox(
                &mut theme.adaptive_accent,
                t("prefs.appearance.adaptive_accent"),
            )
            .changed()
        {
            actions.theme_changed = true;
        }
        if ui
            .checkbox(
                &mut theme.audio_reactive_glow,
                t("prefs.appearance.reactive_glow"),
            )
            .changed()
        {
            actions.theme_changed = true;
        }
    });
}
