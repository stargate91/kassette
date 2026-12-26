use crate::file_dialogs::spawn_save_text_report;
use crate::i18n::{t, tf};
use crate::jobs::BgJobMsg;
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crossbeam_channel::Sender;
use eframe::egui;
use egui::{Color32, RichText, Vec2};
use rb_audio::{TranscodeVerdict, VerifyStatus, VerifySummary};
use rb_core::{TrackId, format_duration_ms};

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

fn transcode_label_and_color(verdict: TranscodeVerdict, tokens: &ThemeTokens) -> (&'static str, Color32) {
    match verdict {
        TranscodeVerdict::LikelyLossless => (t("modals.verify.tc_lossless"), tokens.success),
        TranscodeVerdict::FakeHiRes => (t("modals.verify.tc_fake_hires"), tokens.warn),
        TranscodeVerdict::SuspectedTranscode => (t("modals.verify.tc_suspected"), tokens.danger),
        TranscodeVerdict::Inconclusive => (t("modals.verify.tc_inconclusive"), tokens.warn),
        TranscodeVerdict::NativeLossy => (t("modals.verify.tc_lossy"), tokens.text_muted),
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
        _ => {
            let base = format!(
                "{} | {} Hz | {} ch | {} frames",
                format_duration_ms(r.duration_ms),
                r.sample_rate,
                r.channels,
                r.decoded_frames
            );
            if let Some(ref tc) = r.transcode {
                if let Some(cut) = tc.cutoff_hz {
                    format!("{base} | Cutoff {:.1} kHz", cut as f32 / 1000.0)
                } else {
                    base
                }
            } else {
                base
            }
        }
    }
}

pub fn format_verify_report_text(title: &str, summary: &VerifySummary) -> String {
    let mut out = format!(
        "Kassette Integrity Verification: {title}\nTotal: {} | OK: {} | Warnings: {} | Errors: {}",
        summary.total, summary.ok_count, summary.warn_count, summary.error_count
    );
    if summary.transcode_checked {
        out.push_str(&format!(" | Suspected transcodes: {}", summary.suspected_transcodes));
    }
    out.push_str("\n\n");
    for r in &summary.results {
        let tc_part = if let Some(ref tc) = r.transcode {
            format!(" | {:?}: {}", tc.verdict, tc.reason)
        } else {
            String::new()
        };
        out.push_str(&format!(
            "[{}] {} ({}) - {}{tc_part}\n",
            verify_status_label(&r.status),
            r.title,
            r.codec,
            verify_details_line(r)
        ));
    }
    out
}

/// Renders the integrity / transcode verification report dialog.
/// Returns `Some(track_id)` if the user clicks `Spectrogram` on a track row.
pub fn show_verify_report_dialog(
    ctx: &egui::Context,
    dlg: &mut VerifyReportDialog,
    bg_tx: &Sender<BgJobMsg>,
    tokens: &ThemeTokens,
) -> Option<TrackId> {
    if !dlg.open {
        return None;
    }
    let Some(ref summary) = dlg.summary else {
        dlg.open = false;
        return None;
    };
    let mut open = dlg.open;
    let mut inspect_track_id: Option<TrackId> = None;
    let heading = if dlg.title.is_empty() {
        t("modals.verify.title").to_string()
    } else {
        tf("modals.verify.title_named", &[("title", &dlg.title)])
    };

    let win_w = if summary.transcode_checked { 780.0 } else { 680.0 };
    super::show_themed_window(
        ctx,
        heading,
        &mut open,
        tokens,
        [win_w, 420.0],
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
                            let badge_col = if summary.error_count > 0 || summary.suspected_transcodes > 0 {
                                tokens.danger
                            } else if summary.warn_count > 0 {
                                tokens.warn
                            } else {
                                tokens.success
                            };
                            let ok_s = summary.ok_count.to_string();
                            let warn_s = summary.warn_count.to_string();
                            let err_s = summary.error_count.to_string();
                            let text = if summary.transcode_checked {
                                let tc_s = summary.suspected_transcodes.to_string();
                                tf(
                                    "modals.verify.summary_line_tc",
                                    &[("ok", &ok_s), ("warn", &warn_s), ("err", &err_s), ("tc", &tc_s)],
                                )
                            } else {
                                tf(
                                    "modals.verify.summary_line",
                                    &[("ok", &ok_s), ("warn", &warn_s), ("err", &err_s)],
                                )
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(text).strong().color(badge_col),
                                )
                                .truncate(),
                            );
                        },
                    );
                },
            );
            ui.separator();

            let num_cols = if summary.transcode_checked { 6 } else { 4 };
            egui::ScrollArea::vertical()
                .id_salt("verify_report_scroll")
                .auto_shrink([false, false])
                .show_kassette(ui, |ui| {
                    egui::Grid::new("verify_report_grid")
                        .num_columns(num_cols)
                        .striped(true)
                        .show(ui, |ui| {
                            ui.strong(t("modals.verify.col_status"));
                            if summary.transcode_checked {
                                ui.strong(t("modals.verify.col_transcode"));
                            }
                            ui.strong(t("modals.verify.col_codec"));
                            ui.strong(t("modals.verify.col_track"));
                            ui.strong(t("modals.verify.col_details"));
                            if summary.transcode_checked {
                                ui.strong("");
                            }
                            ui.end_row();
                            for r in &summary.results {
                                let is_tc_issue = r.transcode.as_ref().is_some_and(|tc| {
                                    !matches!(
                                        tc.verdict,
                                        TranscodeVerdict::LikelyLossless | TranscodeVerdict::NativeLossy
                                    )
                                });
                                if dlg.issues_only && r.status.is_ok() && !is_tc_issue {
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
                                if summary.transcode_checked {
                                    if let Some(ref tc) = r.transcode {
                                        let (lbl, tc_col) = transcode_label_and_color(tc.verdict, tokens);
                                        ui.colored_label(tc_col, lbl).on_hover_text(&tc.reason);
                                    } else {
                                        ui.label("-");
                                    }
                                }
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
                                if summary.transcode_checked {
                                    if !matches!(r.status, VerifyStatus::SkippedStream | VerifyStatus::Failed(_))
                                        && ui.small_button(t("ctx_menu.spectrogram")).clicked()
                                    {
                                        inspect_track_id = Some(r.track_id);
                                    } else {
                                        ui.label("");
                                    }
                                }
                                ui.end_row();
                            }
                        });
                });
        },
    );
    dlg.open = open;
    inspect_track_id
}

