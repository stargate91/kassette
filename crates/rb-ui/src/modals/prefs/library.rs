use super::PrefActions;
use eframe::egui;
use std::path::PathBuf;

pub(super) fn show_library_tab(
    ui: &mut egui::Ui,
    roots: &[PathBuf],
    actions: &mut PrefActions,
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
    egui::ScrollArea::vertical().show(ui, |ui| {
        for r in roots {
            ui.horizontal(|ui| {
                ui.label(r.to_string_lossy().as_ref());
                if ui.button("Remove").clicked() {
                    actions.remove_root = Some(r.clone());
                }
            });
        }
    });
}

