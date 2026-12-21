use eframe::egui;

#[derive(Default)]
pub struct DrReportDialog {
    pub open: bool,
    pub title: String,
    pub summary: Option<rb_audio::AlbumDrSummary>,
}

pub fn format_dr_report_text(title: &str, summary: &rb_audio::AlbumDrSummary) -> String {
    let mut out = format!(
        "Kassette Dynamic Range Analysis: {title}\nOfficial DR Value: DR{}\nExact Mean DR: {:.2} dB\n\n",
        summary.album_dr, summary.album_dr_exact
    );
    out.push_str("DR   | Peak     | RMS (Top 20%) | Track\n");
    out.push_str("-----+----------+---------------+----------------------------------------\n");
    for t in &summary.tracks {
        out.push_str(&format!(
            "DR{:<2} | {:>6.2} dB | {:>10.2} dB | {}\n",
            t.dr_score, t.peak_dbfs, t.rms_top20_dbfs, t.title
        ));
    }
    out
}

pub fn show_dr_report_dialog(ctx: &egui::Context, dlg: &mut DrReportDialog) {
    if !dlg.open {
        return;
    }
    let Some(ref summary) = dlg.summary else {
        dlg.open = false;
        return;
    };
    let mut open = dlg.open;
    let heading = if dlg.title.is_empty() {
        "Dynamic Range Analysis".to_string()
    } else {
        format!("Dynamic Range — {}", dlg.title)
    };
    egui::Window::new(heading)
        .open(&mut open)
        .default_size([560.0, 340.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let badge_col = match summary.album_dr {
                    12..=40 => egui::Color32::from_rgb(76, 195, 118),
                    8..=11 => egui::Color32::from_rgb(235, 185, 65),
                    _ => egui::Color32::from_rgb(235, 95, 95),
                };
                ui.label(
                    egui::RichText::new(format!("DR{}", summary.album_dr))
                        .heading()
                        .strong()
                        .color(badge_col),
                );
                ui.label(format!(
                    "Exact mean: {:.2} dB across {} track(s)",
                    summary.album_dr_exact,
                    summary.tracks.len()
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Save .txt...").clicked()
                        && let Some(dest) = rfd::FileDialog::new()
                            .set_file_name("dr_report.txt")
                            .save_file()
                    {
                        let txt = format_dr_report_text(&dlg.title, summary);
                        let _ = std::fs::write(dest, txt);
                    }
                    if ui.button("Copy Report").clicked() {
                        let txt = format_dr_report_text(&dlg.title, summary);
                        ctx.copy_text(txt);
                    }
                });
            });
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("dr_report_grid")
                    .num_columns(4)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("DR");
                        ui.strong("Peak");
                        ui.strong("RMS (Top 20%)");
                        ui.strong("Track");
                        ui.end_row();
                        for t in &summary.tracks {
                            let col = match t.dr_score {
                                12..=40 => egui::Color32::from_rgb(76, 195, 118),
                                8..=11 => egui::Color32::from_rgb(235, 185, 65),
                                _ => egui::Color32::from_rgb(235, 95, 95),
                            };
                            ui.colored_label(col, format!("DR{}", t.dr_score));
                            ui.label(format!("{:.2} dB", t.peak_dbfs));
                            ui.label(format!("{:.2} dB", t.rms_top20_dbfs));
                            ui.label(&t.title);
                            ui.end_row();
                        }
                    });
            });
        });
    dlg.open = open;
}

