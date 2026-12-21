use crate::file_dialogs::{FileDialogTarget, spawn_pick_folder};
use crate::jobs::BgJobMsg;
use crate::theme::ThemeTokens;
use crossbeam_channel::Sender;
use eframe::egui;
use rb_audio::ConverterFormat;
use rb_core::Track;
use std::path::PathBuf;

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

