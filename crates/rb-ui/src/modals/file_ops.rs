use crate::file_dialogs::{FileDialogTarget, spawn_pick_folder};
use crate::jobs::BgJobMsg;
use crate::theme::ThemeTokens;
use crossbeam_channel::Sender;
use eframe::egui;
use rb_audio::ConverterFormat;
use rb_core::Track;
use rb_library::ops::preview_target_path;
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

pub struct ConverterDialog {
    pub open: bool,
    pub output_dir: String,
    pub format: ConverterFormat,
    pub tracks: Vec<Track>,
}

impl Default for ConverterDialog {
    fn default() -> Self {
        Self {
            open: false,
            output_dir: String::new(),
            format: ConverterFormat::Flac,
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
            egui::ScrollArea::vertical().max_height(190.0).show(ui, |ui| {
                if let Ok(ref tf) = compiled {
                    for t in dlg.tracks.iter().take(30) {
                        let dest = preview_target_path(t, &base, tf);
                        ui.label(
                            egui::RichText::new(format!(
                                "{}  ->  {}",
                                t.path.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                                dest.display()
                            ))
                            .small()
                            .monospace(),
                        );
                    }
                }
            });

            ui.separator();
            let ready =
                !dlg.target_dir.trim().is_empty() && compiled.is_ok() && !dlg.tracks.is_empty();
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

pub fn show_converter_dialog(
    ctx: &egui::Context,
    dlg: &mut ConverterDialog,
    bg_tx: &Sender<BgJobMsg>,
    tokens: &ThemeTokens,
) -> Option<(PathBuf, ConverterFormat, Vec<Track>)> {
    if !dlg.open {
        return None;
    }
    let mut run_job = None;
    let mut open = dlg.open;
    super::show_themed_window(
        ctx,
        "Converter (Batch Audio Transcode)",
        &mut open,
        tokens,
        [500.0, 240.0],
        true,
        None,
        |ui| {
            ui.label(format!("Selected tracks: {}", dlg.tracks.len()));
            ui.horizontal(|ui| {
                ui.label("Output Folder:");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Browse...").clicked() {
                        spawn_pick_folder(FileDialogTarget::ConverterOutputDir, bg_tx.clone());
                    }
                    ui.add_sized(
                        [ui.available_width().max(100.0), 20.0],
                        egui::TextEdit::singleline(&mut dlg.output_dir),
                    );
                });
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Format:");
                for fmt in [
                    ConverterFormat::Flac,
                    ConverterFormat::Mp3Lame,
                    ConverterFormat::Opus,
                    ConverterFormat::AacM4a,
                    ConverterFormat::Wav,
                ] {
                    ui.radio_value(&mut dlg.format, fmt, fmt.label());
                }
            });
            ui.separator();
            let ready = !dlg.output_dir.trim().is_empty() && !dlg.tracks.is_empty();
            if ui.add_enabled(ready, egui::Button::new("Start Conversion")).clicked() {
                run_job = Some((
                    PathBuf::from(dlg.output_dir.trim()),
                    dlg.format,
                    dlg.tracks.clone(),
                ));
            }
        });
    if run_job.is_some() {
        dlg.open = false;
    } else {
        dlg.open = open;
    }
    run_job
}

