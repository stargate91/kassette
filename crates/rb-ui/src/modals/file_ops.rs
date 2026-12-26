use crate::file_dialogs::{FileDialogTarget, spawn_pick_folder};
use crate::jobs::BgJobMsg;
use crate::theme::ThemeTokens;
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
        "File Operations — Rename / Move",
        &mut open,
        tokens,
        [620.0, 360.0],
        true,
        None,
        |ui| {
            ui.horizontal(|ui| {
                ui.label("Base Folder:");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Browse...").clicked() {
                        spawn_pick_folder(FileDialogTarget::FileOpsTargetDir, bg_tx.clone());
                    }
                    ui.add_sized(
                        [ui.available_width().max(100.0), 20.0],
                        egui::TextEdit::singleline(&mut dlg.target_dir),
                    );
                });
            });
            ui.horizontal(|ui| {
                ui.label("Pattern:");
                ui.add_sized(
                    [ui.available_width().max(100.0), 20.0],
                    egui::TextEdit::singleline(&mut dlg.pattern),
                );
            });

            let compiled = TitleFormat::compile(&dlg.pattern);
            if let Err(ref e) = compiled {
                ui.colored_label(tokens.danger, format!("Pattern error: {e}"));
            }

            ui.separator();
            ui.strong("Preview:");
            let base = PathBuf::from(dlg.target_dir.trim());
            let mut has_collision = false;
            egui::ScrollArea::vertical().max_height(190.0).show(ui, |ui| {
                if let Ok(ref tf) = compiled {
                    let targets: Vec<PathBuf> = dlg
                        .tracks
                        .iter()
                        .map(|t| preview_target_path(t, &base, tf))
                        .collect();
                    let collisions = find_target_collisions(&targets);
                    has_collision = !collisions.is_empty();
                    if has_collision {
                        ui.colored_label(
                            tokens.danger,
                            "Target path collision detected: multiple tracks map to the same file!",
                        );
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
            if ui.add_enabled(ready, egui::Button::new("Execute Move / Rename")).clicked()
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
