use crate::file_dialogs::spawn_save_text_report;
use crate::i18n::{t, tf};
use crate::jobs::BgJobMsg;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crossbeam_channel::Sender;
use eframe::egui;
use egui::{RichText, Vec2};
use rb_audio::{VerifyStatus, VerifySummary};
use rb_core::format_duration_ms;

#[derive(Default)]
pub struct VerifyReportDialog {
    pub open: bool,
    pub title: String,
    pub issues_only: bool,
    pub summary: Option<VerifySummary>,
}

fn verify_status_label(status: &VerifyStatus) -> String {
    match status {
        VerifyStatus::OkMd5Verified => t("modals.verify.status_md5_ok").to_string(),
        VerifyStatus::OkDecodedClean => t("modals.verify.status_clean").to_string(),
        VerifyStatus::NoMd5Header => t("modals.verify.status_no_md5").to_string(),
        VerifyStatus::Md5Mismatch => t("modals.verify.status_md5_mismatch").to_string(),
        VerifyStatus::DecodedWithErrors { error_count, .. } => {
            let s = error_count.to_string();
            tf("modals.verify.status_decode_err", &[("count", &s)])
        }
        VerifyStatus::SkippedStream => t("modals.verify.status_stream").to_string(),
        VerifyStatus::Failed(_) => t("modals.verify.status_failed").to_string(),
    }
}

fn verify_details_line(r: &rb_audio::TrackVerifyResult) -> String {
    match &r.status {
        VerifyStatus::DecodedWithErrors { first_error, .. } | VerifyStatus::Failed(first_error) => {
            first_error.clone()
        }
        VerifyStatus::Md5Mismatch => format!(
            "{} frames decoded (MD5 mismatch)",
            r.decoded_frames
        ),
        _ => format!(
            "{} | {} Hz | {} ch | {} frames",
            format_duration_ms(r.duration_ms),
            r.sample_rate,
            r.channels,
            r.decoded_frames
        ),
    }
}

pub fn format_verify_report_text(title: &str, summary: &VerifySummary) -> String {
    let mut out = format!(
        "Kassette Integrity Verification: {title}\nTotal: {} | OK: {} | Warnings: {} | Errors: {}\n\n",
        summary.total, summary.ok_count, summary.warn_count, summary.error_count
    );
    for r in &summary.results {
        out.push_str(&format!(
            "[{}] {} ({}) - {}\n",
            verify_status_label(&r.status),
            r.title,
            r.codec,
            verify_details_line(r)
        ));
    }
    out
}

pub fn show_verify_report_dialog(
    ctx: &egui::Context,
    dlg: &mut VerifyReportDialog,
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
        t("modals.verify.title").to_string()
    } else {
        tf("modals.verify.title_named", &[("title", &dlg.title)])
    };

    super::show_themed_window(
        ctx,
        heading,
        &mut open,
        tokens,
        [680.0, 400.0],
        true,
        Some("kassette_verify_report"),
        |ui| {
            let hdr_w = ui.available_width().max(200.0);
            ui.allocate_ui_with_layout(
                Vec2::new(hdr_w, 26.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if ui.button(t("modals.dr.save_txt")).clicked() {
                        let txt = format_verify_report_text(&dlg.title, summary);
                        spawn_save_text_report("verify_report.txt", txt, bg_tx.clone());
                    }
                    if ui.button(t("modals.dr.copy_report")).clicked() {
                        let txt = format_verify_report_text(&dlg.title, summary);
                        ctx.copy_text(txt);
                    }
                    ui.checkbox(&mut dlg.issues_only, t("modals.verify.issues_only"));

                    let left_w = ui.available_width().max(120.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, 26.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let badge_col = if summary.error_count > 0 {
                                tokens.danger
                            } else if summary.warn_count > 0 {
                                tokens.warn
                            } else {
                                tokens.success
                            };
                            let ok_s = summary.ok_count.to_string();
                            let warn_s = summary.warn_count.to_string();
                            let err_s = summary.error_count.to_string();
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tf(
                                        "modals.verify.summary_line",
                                        &[("ok", &ok_s), ("warn", &warn_s), ("err", &err_s)],
                                    ))
                                    .strong()
                                    .color(badge_col),
                                )
                                .truncate(),
                            );
                        },
                    );
                },
            );
            ui.separator();

            egui::ScrollArea::vertical()
                .id_salt("verify_report_scroll")
                .auto_shrink([false, false])
                .show_kassette(ui, |ui| {
                    egui::Grid::new("verify_report_grid")
                        .num_columns(4)
                        .striped(true)
                        .show(ui, |ui| {
                            ui.strong(t("modals.verify.col_status"));
                            ui.strong(t("modals.verify.col_codec"));
                            ui.strong(t("modals.verify.col_track"));
                            ui.strong(t("modals.verify.col_details"));
                            ui.end_row();
                            for r in &summary.results {
                                if dlg.issues_only && r.status.is_ok() {
                                    continue;
                                }
                                let col = if r.status.is_ok() {
                                    tokens.success
                                } else if r.status.is_warning() {
                                    tokens.warn
                                } else {
                                    tokens.danger
                                };
                                ui.colored_label(col, verify_status_label(&r.status));
                                ui.label(&r.codec);
                                ui.add(egui::Label::new(&r.title).wrap());
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(verify_details_line(r))
                                            .small()
                                            .color(tokens.text_muted),
                                    )
                                    .wrap(),
                                );
                                ui.end_row();
                            }
                        });
                });
        },
    );
    dlg.open = open;
}

