use crate::i18n::{t, tf};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{RichText, Vec2};
use rb_audio::{BitCompareResult, BitCompareStatus};
use rb_core::format_duration_ms;

#[derive(Default)]
pub struct BitCompareDialog {
    pub open: bool,
    pub result: Option<BitCompareResult>,
}

pub fn format_bit_compare_text(res: &BitCompareResult) -> String {
    let mut out = format!(
        "Kassette Bit-Compare Report\nTrack A: {} ({}, {} Hz, {} ch, {} frames)\nTrack B: {} ({}, {} Hz, {} ch, {} frames)\nResult: ",
        res.label_a,
        res.codec_a,
        res.sample_rate_a,
        res.channels_a,
        res.frames_a,
        res.label_b,
        res.codec_b,
        res.sample_rate_b,
        res.channels_b,
        res.frames_b,
    );
    match &res.status {
        BitCompareStatus::Identical { frames } => {
            out.push_str(&format!("Bit-identical ({frames} frames)\n"));
        }
        BitCompareStatus::MetadataMismatch { reason } => {
            out.push_str(&format!("Stream format mismatch ({reason})\n"));
        }
        BitCompareStatus::LengthMismatch {
            common_frames,
            frames_a,
            frames_b,
            common_prefix_identical,
            diff_stats,
        } => {
            out.push_str(&format!(
                "Length mismatch ({frames_a} vs {frames_b} frames; common {common_frames} frames identical={common_prefix_identical})\n"
            ));
            if let Some(st) = diff_stats {
                out.push_str(&format!(
                    "Differing frames: {} | First diff: {} ms (frame {}) | Max diff: {:.2} dBFS\n",
                    st.differing_frames, st.first_diff_ms, st.first_diff_frame, st.max_diff_dbfs
                ));
            }
        }
        BitCompareStatus::SamplesDiffer(st) => {
            out.push_str(&format!(
                "Samples differ ({} frame(s), first at {} ms / frame {}, max diff {:.2} dBFS)\n",
                st.differing_frames, st.first_diff_ms, st.first_diff_frame, st.max_diff_dbfs
            ));
        }
        BitCompareStatus::Failed(err) => {
            out.push_str(&format!("Error: {err}\n"));
        }
    }
    out
}

pub fn show_bit_compare_dialog(
    ctx: &egui::Context,
    dlg: &mut BitCompareDialog,
    tokens: &ThemeTokens,
) {
    if !dlg.open {
        return;
    }
    let Some(ref res) = dlg.result else {
        dlg.open = false;
        return;
    };
    let mut open = dlg.open;
    let mut close_clicked = false;

    super::show_themed_window(
        ctx,
        t("modals.bit_compare.title"),
        &mut open,
        tokens,
        [520.0, 290.0],
        false,
        Some("kassette_bit_compare"),
        |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    RichText::new(format!(
                        "A: {}  ({} · {} Hz · {} ch · {} frames)",
                        res.label_a, res.codec_a, res.sample_rate_a, res.channels_a, res.frames_a
                    ))
                    .small()
                    .color(tokens.text_primary),
                );
                ui.label(
                    RichText::new(format!(
                        "B: {}  ({} · {} Hz · {} ch · {} frames)",
                        res.label_b, res.codec_b, res.sample_rate_b, res.channels_b, res.frames_b
                    ))
                    .small()
                    .color(tokens.text_primary),
                );
                ui.separator();

                match &res.status {
                    BitCompareStatus::Identical { frames } => {
                        let frames_s = frames.to_string();
                        ui.label(
                            RichText::new(t("modals.bit_compare.identical_heading"))
                                .heading()
                                .strong()
                                .color(tokens.success),
                        );
                        ui.label(tf(
                            "modals.bit_compare.identical_detail",
                            &[("frames", &frames_s)],
                        ));
                    }
                    BitCompareStatus::MetadataMismatch { reason } => {
                        ui.label(
                            RichText::new(t("modals.bit_compare.format_mismatch_heading"))
                                .heading()
                                .strong()
                                .color(tokens.warn),
                        );
                        ui.label(reason);
                    }
                    BitCompareStatus::LengthMismatch {
                        common_frames,
                        frames_a,
                        frames_b,
                        common_prefix_identical,
                        diff_stats,
                    } => {
                        ui.label(
                            RichText::new(t("modals.bit_compare.length_mismatch_heading"))
                                .heading()
                                .strong()
                                .color(tokens.warn),
                        );
                        let fa = frames_a.to_string();
                        let fb = frames_b.to_string();
                        let cf = common_frames.to_string();
                        ui.label(tf(
                            if *common_prefix_identical {
                                "modals.bit_compare.length_prefix_ok"
                            } else {
                                "modals.bit_compare.length_prefix_diff"
                            },
                            &[("a", &fa), ("b", &fb), ("common", &cf)],
                        ));
                        if let Some(st) = diff_stats {
                            render_diff_stats(ui, st, tokens);
                        }
                    }
                    BitCompareStatus::SamplesDiffer(st) => {
                        ui.label(
                            RichText::new(t("modals.bit_compare.differ_heading"))
                                .heading()
                                .strong()
                                .color(tokens.danger),
                        );
                        render_diff_stats(ui, st, tokens);
                    }
                    BitCompareStatus::Failed(err) => {
                        ui.label(
                            RichText::new(t("modals.bit_compare.failed_heading"))
                                .heading()
                                .strong()
                                .color(tokens.danger),
                        );
                        ui.label(RichText::new(err).small().color(tokens.text_muted));
                    }
                }

                ui.add_space(6.0);
                let footer_w = ui.available_width().max(160.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(footer_w, 26.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if ui
                            .add(egui::Button::new(t("common.close")).min_size(Vec2::new(72.0, 24.0)))
                            .clicked()
                        {
                            close_clicked = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(t("modals.dr.copy_report"))
                                    .min_size(Vec2::new(92.0, 24.0)),
                            )
                            .clicked()
                        {
                            ctx.copy_text(format_bit_compare_text(res));
                        }
                    },
                );
            });
        },
    );
    dlg.open = open && !close_clicked;
}

fn render_diff_stats(
    ui: &mut egui::Ui,
    st: &rb_audio::SampleDiffStats,
    tokens: &ThemeTokens,
) {
    let diff_s = st.differing_frames.to_string();
    let frame_s = st.first_diff_frame.to_string();
    let time_s = format_duration_ms(st.first_diff_ms);
    let db_s = format!("{:.2}", st.max_diff_dbfs);
    ui.label(
        RichText::new(tf(
            "modals.bit_compare.diff_stats_line",
            &[
                ("count", &diff_s),
                ("time", &time_s),
                ("frame", &frame_s),
                ("db", &db_s),
            ],
        ))
        .small()
        .color(tokens.text_primary),
    );
}

