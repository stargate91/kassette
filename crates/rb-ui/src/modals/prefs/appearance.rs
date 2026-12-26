use super::{PreferencesState, UiPrefActions};
use crate::theme::{
    PlayerDockPosition, ThemeConfig, ThemePreset, ThemeTokens, WorkspaceBackdropMode,
};
use eframe::egui;

#[allow(clippy::too_many_arguments)]
pub(super) fn show_appearance_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut PreferencesState,
    theme: &mut ThemeConfig,
    artist_art_dir: &std::path::Path,
    artist_art_stats: (usize, usize),
    artist_art_batch: Option<(usize, usize, usize)>,
    tokens: &ThemeTokens,
    actions: &mut UiPrefActions,
) {
    let accent = tokens.accent;

    egui::ScrollArea::vertical().show(ui, |ui| {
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
        if ui
            .checkbox(
                &mut theme.audio_reactive_glow,
                "Audio-Reactive Glow (bass-reactive window border, dock & artwork aura)",
            )
            .changed()
        {
            actions.theme_changed = true;
        }

        ui.add_space(8.0);
        ui.separator();
        ui.heading("Workspace Background & Glass");
        ui.horizontal_wrapped(|ui| {
            ui.label("Mode:");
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
                if ui.button("Browse Image...").clicked() {
                    actions.pick_background_image = true;
                }
                if let Some(ref p) = theme.background_image_path {
                    let name = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Selected image");
                    ui.add(egui::Label::new(egui::RichText::new(name).small()).truncate());
                    if ui.small_button("Clear").clicked() {
                        theme.background_image_path = None;
                        theme.background_mode = WorkspaceBackdropMode::None;
                        actions.theme_changed = true;
                    }
                } else {
                    ui.label(egui::RichText::new("No image selected").small().weak());
                }
            });
            if ui
                .checkbox(
                    &mut theme.accent_from_background,
                    "Match Accent to Background Image",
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
                            .text("Slideshow (s, 0 = off)")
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
                    "Fallback to Album Cover if no Artist image found",
                )
                .changed()
            {
                actions.theme_changed = true;
            }
            if ui
                .checkbox(
                    &mut theme.accent_from_background,
                    "Match Accent to Artist Backdrop",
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
                        .text("Blur (px)")
                        .fixed_decimals(1),
                );
                if blur_resp.dragged() {
                    state.pending_blur_commit_at = None;
                    ui.label(egui::RichText::new("(release to apply)").small().weak());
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
                        .text("Dim / Contrast (%)")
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
                        .text("Panel Opacity (Glass %)")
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
                    "Audio-Reactive Backdrop Pulse (subtle bass brightness lift)",
                )
                .changed()
            {
                actions.theme_changed = true;
            }
        }

        ui.add_space(8.0);
        ui.separator();
        ui.heading("Artist Artwork Collection");
        ui.horizontal(|ui| {
            ui.label("Folder:");
            if ui.button("Browse...").clicked() {
                actions.pick_artist_art_folder = true;
            }
            if ui
                .button("Open Folder")
                .on_hover_text("Create if needed and open in file manager")
                .clicked()
            {
                actions.open_artist_art_folder = true;
            }
            if theme.artist_art_folder.is_some() && ui.small_button("Reset Default").clicked() {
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
            format!("Collection: {with_art} / {total_artists} artists have custom photos")
        } else {
            format!("Indexed artist entries: {with_art}")
        };
        ui.label(egui::RichText::new(summary).small().color(tokens.text_muted));
        ui.horizontal(|ui| {
            if let Some((done, total, saved)) = artist_art_batch {
                ui.label(
                    egui::RichText::new(format!(
                        "Fetching photos: {done} / {total} ({saved} saved)..."
                    ))
                    .small()
                    .color(tokens.accent),
                );
                if ui.small_button("Stop").clicked() {
                    actions.cancel_artist_art_batch = true;
                }
            } else {
                let all_covered = total_artists > 0 && with_art >= total_artists;
                if ui
                    .add_enabled(!all_covered, egui::Button::new("Fetch Missing Photos Now"))
                    .on_hover_text("Look up and save missing artist photos in background")
                    .clicked()
                {
                    actions.fetch_missing_artist_art = true;
                }
            }
        });
        ui.checkbox(
            &mut theme.auto_fetch_artist_art,
            "Auto-fetch missing artist photos when playing tracks",
        );
        ui.checkbox(
            &mut theme.auto_fetch_artist_art_on_scan,
            "Auto-fetch missing artist photos after library scan",
        );
        ui.label(
            egui::RichText::new(
                "Tip: You can also drop JPG/PNG/WebP images directly onto any Artist card or Artist banner.",
            )
            .small()
            .weak(),
        );
    });
}

