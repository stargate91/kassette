mod tools;
mod ytdlp;

use super::{PrefActions, PreferencesState};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_services::acoustid::AcoustIdConfig;
use rb_services::ytdlp::YtdlpConfig;
use std::path::{Path, PathBuf};

#[allow(clippy::too_many_arguments)]
pub(super) fn show_library_tab(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    roots: &[PathBuf],
    acoustid: &mut AcoustIdConfig,
    ytdlp_cfg: &mut YtdlpConfig,
    yt_cache_dir: &Path,
    tokens: &ThemeTokens,
    actions: &mut PrefActions,
) {
    egui::ScrollArea::vertical()
        .id_salt("prefs_library_tab_scroll")
        .show(ui, |ui| {
            show_library_folders_and_acoustid(
                ui,
                roots,
                acoustid,
                tokens,
                &mut actions.library,
            );
            ui.separator();
            ytdlp::show_ytdlp_section(
                ui,
                state,
                ytdlp_cfg,
                yt_cache_dir,
                tokens,
                &mut actions.ytdlp,
            );
            ui.add_space(6.0);
            tools::show_external_tools_section(
                ui,
                state,
                &ytdlp_cfg.ytdlp_path,
                tokens,
                &mut actions.tools,
            );
        });
}

fn show_library_folders_and_acoustid(
    ui: &mut egui::Ui,
    roots: &[PathBuf],
    acoustid: &mut AcoustIdConfig,
    tokens: &ThemeTokens,
    actions: &mut super::LibraryPrefActions,
) {
    ui.horizontal(|ui| {
        if ui.button("Add Music Folder...").clicked() {
            actions.pick_add_root = true;
        }
        if ui.button("Rescan Library Now").clicked() {
            actions.rescan_now = true;
        }
    });
    ui.separator();
    ui.strong("Music Folders");
    egui::ScrollArea::vertical()
        .id_salt("prefs_library_roots")
        .max_height(110.0)
        .show(ui, |ui| {
            for r in roots {
                ui.horizontal(|ui| {
                    ui.label(r.to_string_lossy().as_ref());
                    if ui.button("Remove").clicked() {
                        actions.remove_root = Some(r.clone());
                    }
                });
            }
        });

    ui.separator();
    ui.strong("Acoustic Fingerprinting & AcoustID (Non-destructive DB Linking)");
    ui.label(
        egui::RichText::new(
            "Computes Chromaprint audio fingerprints (via fpcalc) and resolves MusicBrainz IDs into the local database without modifying audio files.",
        )
        .small()
        .color(tokens.text_muted),
    );
    ui.add_space(4.0);
    egui::Grid::new("acoustid_prefs_grid")
        .num_columns(3)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("fpcalc Binary:");
            ui.add(
                egui::TextEdit::singleline(&mut acoustid.fpcalc_path)
                    .hint_text("Auto (PATH / app directory)")
                    .desired_width(240.0),
            );
            if ui.button("Browse...").clicked() {
                actions.pick_fpcalc_binary = true;
            }
            ui.end_row();

            ui.label("AcoustID Key:");
            ui.add(
                egui::TextEdit::singleline(&mut acoustid.api_key)
                    .password(true)
                    .hint_text("Client API key")
                    .desired_width(240.0),
            );
            ui.hyperlink_to("Get free API key", "https://acoustid.org/api-key");
            ui.end_row();
        });
    ui.add_space(4.0);
    if ui.button("Identify Unlinked Library Tracks").clicked() {
        actions.identify_unlinked_library = true;
    }
}

