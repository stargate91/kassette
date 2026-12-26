use crate::file_dialogs::{FileDialogTarget, spawn_pick_folder};
use crate::i18n::{t, tf};
use crate::jobs::BgJobMsg;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crossbeam_channel::Sender;
use eframe::egui;
use rb_core::Track;
use rb_library::file_ops::{find_target_collisions, preview_target_path};
use rb_titlefmt::TitleFormat;
use std::path::PathBuf;

pub struct FileOpsDialog {
    pub open: bool,
    pub target_dir: String,
    pub pattern: String,
    pub tracks: Vec<Track>,
}

impl Default for FileOpsDialog {
    fn default() -> Self {
        Self {
            open: false,
            target_dir: String::new(),
            pattern: "%album artist%/%album%/[%discnumber%.]%tracknumber% - %title%".into(),
            tracks: Vec::new(),
        }
    }
}

pub fn show_file_ops_dialog(
    ctx: &egui::Context,
    dlg: &mut FileOpsDialog,
    bg_tx: &Sender<BgJobMsg>,
    tokens: &ThemeTokens,
) -> Option<(PathBuf, TitleFormat, Vec<Track>)> {
    if !dlg.open {
        return None;
    }
    let mut run_job = None;
    let mut open = dlg.open;
    super::show_themed_window(
        ctx,
        t("modals.file_ops.title"),
        &mut open,
        tokens,
        [620.0, 360.0],
        true,
        None,
        |ui| {
            ui.horizontal(|ui| {
                ui.label(t("modals.file_ops.base_folder"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t("common.browse")).clicked() {
                        spawn_pick_folder(FileDialogTarget::FileOpsTargetDir, bg_tx.clone());
                    }
                    ui.add_sized(
                        [ui.available_width().max(100.0), 20.0],
                        egui::TextEdit::singleline(&mut dlg.target_dir),
                    );
                });
            });
            ui.horizontal(|ui| {
                ui.label(t("modals.file_ops.pattern"));
                ui.add_sized(
                    [ui.available_width().max(100.0), 20.0],
                    egui::TextEdit::singleline(&mut dlg.pattern),
                );
            });

            let compiled = TitleFormat::compile(&dlg.pattern);
            if let Err(ref e) = compiled {
                let err_s = e.to_string();
                ui.colored_label(
                    tokens.danger,
                    tf("modals.file_ops.pattern_error", &[("err", &err_s)]),
                );
            }

            ui.separator();
            ui.strong(t("modals.file_ops.preview"));
            let base = PathBuf::from(dlg.target_dir.trim());
            let mut has_collision = false;
            egui::ScrollArea::vertical().max_height(190.0).show_kassette(ui, |ui| {
                if let Ok(ref tf) = compiled {
                    let targets: Vec<PathBuf> = dlg
                        .tracks
                        .iter()
                        .map(|t| preview_target_path(t, &base, tf))
                        .collect();
                    let collisions = find_target_collisions(&targets);
                    has_collision = !collisions.is_empty();
                    if has_collision {
                        ui.colored_label(tokens.danger, t("modals.file_ops.collision_warning"));
                    }
                    for (idx, (t, dest)) in dlg.tracks.iter().zip(targets.iter()).take(30).enumerate() {
                        let text = format!(
                            "{}  ->  {}",
                            t.path.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                            dest.display()
                        );
                        let rich = egui::RichText::new(text).small().monospace();
                        if collisions.contains(&idx) {
                            ui.label(rich.color(tokens.danger));
                        } else {
                            ui.label(rich);
                        }
                    }
                }
            });

            ui.separator();
            let ready = !dlg.target_dir.trim().is_empty()
                && compiled.is_ok()
                && !dlg.tracks.is_empty()
                && !has_collision;
            if ui
                .add_enabled(ready, egui::Button::new(t("modals.file_ops.execute")))
                .clicked()
                && let Ok(tf) = compiled
            {
                run_job = Some((base, tf, dlg.tracks.clone()));
            }
        });
    if run_job.is_some() {
        dlg.open = false;
    } else {
        dlg.open = open;
    }
    run_job
}
