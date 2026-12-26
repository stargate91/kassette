use super::{PreferencesState, UiPrefActions};
use crate::i18n::{Locale, t, tf};
use crate::theme::{
    KassetteScrollAreaExt, PlayerDockPosition, ThemeConfig, ThemePreset, ThemeTokens,
    WorkspaceBackdropMode,
};
use eframe::egui;

#[allow(clippy::too_many_arguments)]
pub(super) fn show_appearance_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut PreferencesState,
    locale: &mut Locale,
    theme: &mut ThemeConfig,
    artist_art_dir: &std::path::Path,
    artist_art_stats: (usize, usize),
    artist_art_batch: Option<(usize, usize, usize)>,
    tokens: &ThemeTokens,
    actions: &mut UiPrefActions,
) {
    let accent = tokens.accent;

    egui::ScrollArea::vertical().show_kassette(ui, |ui| {
        ui.heading(t("prefs.appearance.theme_layout"));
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
        ui.add_space(4.0);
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
        ui.add_space(6.0);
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

        ui.add_space(8.0);
        ui.separator();
        ui.heading(t("prefs.appearance.backdrop_heading"));
        ui.horizontal_wrapped(|ui| {
            ui.label(t("prefs.appearance.mode"));
            for mode in WorkspaceBackdropMode::ALL {
                if ui
                    .selectable_label(theme.background_mode == mode, mode.label())
                    .clicked()
                {
                    theme.background_mode = mode;
                    actions.theme_changed = true;
                }
            }
        });

        if theme.background_mode == WorkspaceBackdropMode::CustomImage {
            ui.horizontal(|ui| {
                if ui.button(t("prefs.appearance.browse_image")).clicked() {
                    actions.pick_background_image = true;
                }
                if let Some(ref p) = theme.background_image_path {
                    let name = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or_else(|| t("prefs.appearance.selected_image"));
                    ui.add(egui::Label::new(egui::RichText::new(name).small()).truncate());
                    if ui.small_button(t("common.clear")).clicked() {
                        theme.background_image_path = None;
                        theme.background_mode = WorkspaceBackdropMode::None;
                        actions.theme_changed = true;
                    }
                } else {
                    ui.label(
                        egui::RichText::new(t("prefs.appearance.no_image_selected"))
                            .small()
                            .weak(),
                    );
                }
            });
            if ui
                .checkbox(
                    &mut theme.accent_from_background,
                    t("prefs.appearance.match_accent_bg"),
                )
                .changed()
            {
                actions.theme_changed = true;
            }
        }

        if theme.background_mode == WorkspaceBackdropMode::ArtistArt {
            ui.horizontal(|ui| {
                let mut slide_secs = theme.artist_slideshow_secs as f32;
                if ui
                    .add(
                        egui::Slider::new(&mut slide_secs, 0.0..=60.0)
                            .step_by(5.0)
                            .text(t("prefs.appearance.slideshow_secs"))
                            .fixed_decimals(0),
                    )
                    .changed()
                {
                    theme.artist_slideshow_secs = slide_secs.round() as u64;
                }
            });
            if ui
                .checkbox(
                    &mut theme.artist_fallback_to_album,
                    t("prefs.appearance.artist_fallback_album"),
                )
                .changed()
            {
                actions.theme_changed = true;
            }
            if ui
                .checkbox(
                    &mut theme.accent_from_background,
                    t("prefs.appearance.match_accent_artist"),
                )
                .changed()
            {
                actions.theme_changed = true;
            }
        }

        if theme.background_mode != WorkspaceBackdropMode::None {
            ui.horizontal(|ui| {
                let blur_resp = ui.add(
                    egui::Slider::new(&mut theme.background_blur, 0.0..=24.0)
                        .text(t("prefs.appearance.blur_px"))
                        .fixed_decimals(1),
                );
                if blur_resp.dragged() {
                    state.pending_blur_commit_at = None;
                    ui.label(
                        egui::RichText::new(t("prefs.appearance.release_to_apply"))
                            .small()
                            .weak(),
                    );
                } else if blur_resp.drag_stopped() || blur_resp.lost_focus() {
                    state.pending_blur_commit_at = None;
                    actions.theme_changed = true;
                } else if blur_resp.changed() {
                    state.pending_blur_commit_at =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(120));
                }
            });
            if let Some(deadline) = state.pending_blur_commit_at {
                let now = std::time::Instant::now();
                if now >= deadline {
                    state.pending_blur_commit_at = None;
                    actions.theme_changed = true;
                } else {
                    ctx.request_repaint_after(deadline - now);
                }
            }

            let mut dim_pct = (theme.background_dim * 100.0).round();
            if ui
                .add(
                    egui::Slider::new(&mut dim_pct, 0.0..=92.0)
                        .text(t("prefs.appearance.dim_pct"))
                        .fixed_decimals(0),
                )
                .changed()
            {
                theme.background_dim = (dim_pct / 100.0).clamp(0.0, 0.92);
                actions.theme_changed = true;
            }

            let mut glass_pct = (theme.panel_opacity * 100.0).round();
            if ui
                .add(
                    egui::Slider::new(&mut glass_pct, 45.0..=100.0)
                        .text(t("prefs.appearance.panel_opacity"))
                        .fixed_decimals(0),
                )
                .changed()
            {
                theme.panel_opacity = (glass_pct / 100.0).clamp(0.45, 1.0);
                actions.theme_changed = true;
            }

            if ui
                .checkbox(
                    &mut theme.audio_reactive_backdrop,
                    t("prefs.appearance.reactive_backdrop"),
                )
                .changed()
            {
                actions.theme_changed = true;
            }
        }

        ui.add_space(8.0);
        ui.separator();
        ui.heading(t("prefs.appearance.artist_art_heading"));
        ui.horizontal(|ui| {
            ui.label(t("prefs.appearance.folder"));
            if ui.button(t("common.browse")).clicked() {
                actions.pick_artist_art_folder = true;
            }
            if ui
                .button(t("prefs.appearance.open_folder"))
                .on_hover_text(t("prefs.appearance.open_folder_tip"))
                .clicked()
            {
                actions.open_artist_art_folder = true;
            }
            if theme.artist_art_folder.is_some()
                && ui.small_button(t("prefs.appearance.reset_default")).clicked()
            {
                theme.artist_art_folder = None;
                actions.theme_changed = true;
            }
        });
        ui.add(
            egui::Label::new(
                egui::RichText::new(artist_art_dir.to_string_lossy().as_ref())
                    .small()
                    .color(tokens.text_muted),
            )
            .truncate(),
        );
        let (with_art, total_artists) = artist_art_stats;
        let summary = if total_artists > 0 {
            let with_s = with_art.to_string();
            let total_s = total_artists.to_string();
            tf(
                "prefs.appearance.collection_stats",
                &[("with_art", &with_s), ("total", &total_s)],
            )
        } else {
            let count_s = with_art.to_string();
            tf("prefs.appearance.indexed_stats", &[("count", &count_s)])
        };
        ui.label(egui::RichText::new(summary).small().color(tokens.text_muted));
        ui.horizontal(|ui| {
            if let Some((done, total, saved)) = artist_art_batch {
                let done_s = done.to_string();
                let total_s = total.to_string();
                let saved_s = saved.to_string();
                ui.label(
                    egui::RichText::new(tf(
                        "prefs.appearance.fetching_batch",
                        &[("done", &done_s), ("total", &total_s), ("saved", &saved_s)],
                    ))
                    .small()
                    .color(tokens.accent),
                );
                if ui.small_button(t("common.stop")).clicked() {
                    actions.cancel_artist_art_batch = true;
                }
            } else {
                let all_covered = total_artists > 0 && with_art >= total_artists;
                if ui
                    .add_enabled(!all_covered, egui::Button::new(t("prefs.appearance.fetch_missing_now")))
                    .on_hover_text(t("prefs.appearance.fetch_missing_tip"))
                    .clicked()
                {
                    actions.fetch_missing_artist_art = true;
                }
            }
        });
        ui.checkbox(
            &mut theme.auto_fetch_artist_art,
            t("prefs.appearance.auto_fetch_playing"),
        );
        ui.checkbox(
            &mut theme.auto_fetch_artist_art_on_scan,
            t("prefs.appearance.auto_fetch_scan"),
        );
        ui.label(
            egui::RichText::new(t("prefs.appearance.drop_tip"))
                .small()
                .weak(),
        );
    });
}

