use crate::file_dialogs::spawn_save_dr_report;
use crate::i18n::{t, tf};
use crate::jobs::BgJobMsg;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crossbeam_channel::Sender;
use eframe::egui;

#[derive(Default)]
pub struct DrReportDialog {
    pub open: bool,
    pub title: String,
    pub summary: Option<rb_audio::AlbumDrSummary>,
}

pub fn format_dr_report_text(title: &str, summary: &rb_audio::AlbumDrSummary) -> String {
    let dr_s = summary.album_dr.to_string();
    let exact_s = format!("{:.2}", summary.album_dr_exact);
    let mut out = tf(
        "modals.dr.report_header",
        &[("title", title), ("dr", &dr_s), ("exact", &exact_s)],
    );
    for t in &summary.tracks {
        out.push_str(&format!(
            "DR{:<2} | {:>6.2} dB | {:>10.2} dB | {}\n",
            t.dr_score, t.peak_dbfs, t.rms_top20_dbfs, t.title
        ));
    }
    if !summary.errors.is_empty() {
        out.push_str(t("modals.dr.report_skipped"));
        for e in &summary.errors {
            out.push_str(&format!("  - {e}\n"));
        }
    }
    out
}

pub fn show_dr_report_dialog(
    ctx: &egui::Context,
    dlg: &mut DrReportDialog,
    bg_tx: &Sender<BgJobMsg>,
    tokens: &ThemeTokens,
) {
    if !dlg.open {
        return;
    }
    let Some(ref summary) = dlg.summary else {
        dlg.open = false;
        return;
    };
    let mut open = dlg.open;
    let heading = if dlg.title.is_empty() {
        t("modals.dr.title").to_string()
    } else {
        tf("modals.dr.title_named", &[("title", &dlg.title)])
    };
    super::show_themed_window(
        ctx,
        heading,
        &mut open,
        tokens,
        [560.0, 340.0],
        true,
        Some("kassette_dr_report"),
        |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t("modals.dr.save_txt")).clicked() {
                    let txt = format_dr_report_text(&dlg.title, summary);
                    spawn_save_dr_report(txt, bg_tx.clone());
                }
                if ui.button(t("modals.dr.copy_report")).clicked() {
                    let txt = format_dr_report_text(&dlg.title, summary);
                    ctx.copy_text(txt);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let badge_col = match summary.album_dr {
                        12..=40 => tokens.success,
                        8..=11 => tokens.warn,
                        _ => tokens.danger,
                    };
                    ui.label(
                        egui::RichText::new(format!("DR{}", summary.album_dr))
                            .heading()
                            .strong()
                            .color(badge_col),
                    );
                    let exact_s = format!("{:.2}", summary.album_dr_exact);
                    let count_s = summary.tracks.len().to_string();
                    ui.add(
                        egui::Label::new(tf(
                            "modals.dr.exact_mean",
                            &[("exact", &exact_s), ("count", &count_s)],
                        ))
                        .truncate(),
                    );
                });
            });
            ui.separator();
            egui::ScrollArea::vertical().show_kassette(ui, |ui| {
                egui::Grid::new("dr_report_grid")
                    .num_columns(4)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong(t("modals.dr.col_dr"));
                        ui.strong(t("modals.dr.col_peak"));
                        ui.strong(t("modals.dr.col_rms"));
                        ui.strong(t("modals.dr.col_track"));
                        ui.end_row();
                        for t in &summary.tracks {
                            let col = match t.dr_score {
                                12..=40 => tokens.success,
                                8..=11 => tokens.warn,
                                _ => tokens.danger,
                            };
                            ui.colored_label(col, format!("DR{}", t.dr_score));
                            ui.label(format!("{:.2} dB", t.peak_dbfs));
                            ui.label(format!("{:.2} dB", t.rms_top20_dbfs));
                            ui.add(egui::Label::new(&t.title).wrap());
                            ui.end_row();
                        }
                    });
                if !summary.errors.is_empty() {
                    ui.add_space(6.0);
                    let err_count_s = summary.errors.len().to_string();
                    ui.colored_label(
                        tokens.warn,
                        tf("modals.dr.skipped_count", &[("count", &err_count_s)]),
                    );
                    for err in &summary.errors {
                        ui.label(egui::RichText::new(err).small().color(tokens.text_muted));
                    }
                }
            });
        });
    dlg.open = open;
}

