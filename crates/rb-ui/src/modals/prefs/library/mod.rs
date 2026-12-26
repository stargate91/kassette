mod tools;
mod ytdlp;

use super::{PrefActions, PreferencesState};
use crate::i18n::t;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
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
        .show_kassette(ui, |ui| {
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
        if ui.button(t("prefs.library.add_folder")).clicked() {
            actions.pick_add_root = true;
        }
        if ui.button(t("prefs.library.rescan_now")).clicked() {
            actions.rescan_now = true;
        }
    });
    ui.separator();
    ui.strong(t("prefs.library.music_folders"));
    egui::ScrollArea::vertical()
        .id_salt("prefs_library_roots")
        .max_height(110.0)
        .show_kassette(ui, |ui| {
            for r in roots {
                ui.horizontal(|ui| {
                    ui.label(r.to_string_lossy().as_ref());
                    if ui.button(t("common.remove")).clicked() {
                        actions.remove_root = Some(r.clone());
                    }
                });
            }
        });

    ui.separator();
    ui.strong(t("prefs.library.acoustid_heading"));
    ui.label(
        egui::RichText::new(t("prefs.library.acoustid_desc"))
            .small()
            .color(tokens.text_muted),
    );
    ui.add_space(4.0);
    egui::Grid::new("acoustid_prefs_grid")
        .num_columns(3)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label(t("prefs.library.fpcalc_binary"));
            ui.add(
                egui::TextEdit::singleline(&mut acoustid.fpcalc_path)
                    .hint_text(t("prefs.library.auto_binary_hint"))
                    .desired_width(240.0),
            );
            if ui.button(t("common.browse")).clicked() {
                actions.pick_fpcalc_binary = true;
            }
            ui.end_row();

            ui.label(t("prefs.library.acoustid_key"));
            ui.add(
                egui::TextEdit::singleline(&mut acoustid.api_key)
                    .password(true)
                    .hint_text(t("prefs.library.acoustid_key_hint"))
                    .desired_width(240.0),
            );
            ui.hyperlink_to(t("prefs.library.get_api_key"), "https://acoustid.org/api-key");
            ui.end_row();
        });
    ui.add_space(4.0);
    if ui.button(t("prefs.library.identify_unlinked")).clicked() {
        actions.identify_unlinked_library = true;
    }
}

