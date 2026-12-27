mod tools;

use super::LibraryPrefActions;
use super::section::pref_section;
use crate::i18n::t;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use std::path::PathBuf;

pub(super) use tools::show_external_tools_tab;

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
