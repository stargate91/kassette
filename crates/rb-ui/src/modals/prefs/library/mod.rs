mod tools;
mod ytdlp;

use super::LibraryPrefActions;
use super::section::pref_section;
use crate::i18n::t;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use rb_services::acoustid::AcoustIdConfig;
use rb_services::discogs::DiscogsConfig;
use std::path::PathBuf;

pub(super) use tools::show_external_tools_tab;
pub(super) use ytdlp::show_ytdlp_tab;

pub(super) fn show_library_tab(
    ui: &mut egui::Ui,
    roots: &[PathBuf],
    tokens: &ThemeTokens,
    actions: &mut LibraryPrefActions,
) {
    pref_section(ui, tokens, t("prefs.library.music_folders"), |ui| {
        ui.horizontal(|ui| {
            if ui.button(t("prefs.library.add_folder")).clicked() {
                actions.pick_add_root = true;
            }
            if ui.button(t("prefs.library.rescan_now")).clicked() {
                actions.rescan_now = true;
            }
        });
        egui::ScrollArea::vertical()
            .id_salt("prefs_library_roots")
            .max_height(260.0)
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
    });
}

pub(super) fn show_acoustid_tab(
    ui: &mut egui::Ui,
    acoustid: &mut AcoustIdConfig,
    tokens: &ThemeTokens,
    actions: &mut LibraryPrefActions,
) {
    pref_section(ui, tokens, t("prefs.library.acoustid_heading"), |ui| {
        ui.label(
            egui::RichText::new(t("prefs.library.acoustid_desc"))
                .small()
                .color(tokens.text_muted),
        );
        ui.add_space(2.0);
        egui::Grid::new("acoustid_prefs_grid")
            .num_columns(3)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label(t("prefs.library.fpcalc_binary"));
                ui.add_sized(
                    [240.0, 20.0],
                    egui::TextEdit::singleline(&mut acoustid.fpcalc_path)
                        .hint_text(t("prefs.library.auto_binary_hint")),
                );
                if ui.button(t("common.browse")).clicked() {
                    actions.pick_fpcalc_binary = true;
                }
                ui.end_row();

                ui.label(t("prefs.library.acoustid_key"));
                ui.add_sized(
                    [240.0, 20.0],
                    egui::TextEdit::singleline(&mut acoustid.api_key)
                        .password(true)
                        .hint_text(t("prefs.library.acoustid_key_hint")),
                );
                ui.hyperlink_to(t("prefs.library.get_api_key"), "https://acoustid.org/api-key");
                ui.end_row();
            });
        ui.add_space(4.0);
        if ui.button(t("prefs.library.identify_missing_acoustid")).clicked() {
            actions.identify_missing_acoustid = true;
        }
    });
}

pub(super) fn show_discogs_tab(
    ui: &mut egui::Ui,
    discogs: &mut DiscogsConfig,
    tokens: &ThemeTokens,
) {
    pref_section(ui, tokens, t("prefs.library.discogs_heading"), |ui| {
        ui.label(
            egui::RichText::new(t("prefs.library.discogs_desc"))
                .small()
                .color(tokens.text_muted),
        );
        ui.add_space(4.0);
        egui::Grid::new("discogs_prefs_grid")
            .num_columns(3)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label(t("prefs.library.discogs_token"));
                ui.add_sized(
                    [260.0, 20.0],
                    egui::TextEdit::singleline(&mut discogs.token)
                        .password(true)
                        .hint_text(t("prefs.library.discogs_token_hint")),
                );
                ui.hyperlink_to(
                    t("prefs.library.discogs_get_token"),
                    "https://www.discogs.com/settings/developers",
                );
                ui.end_row();
            });
    });
}
