use crate::i18n::{dither_mode_label, dsp_kind_label, t, tf};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use rb_audio::{DitherMode, DspKind, OutputMode, SignalPathSnapshot};
use rb_core::Track;

pub(crate) fn draw_signal_path_popover(
    ctx: &egui::Context,
    open: &mut bool,
    playing_track: Option<&Track>,
    snap: &SignalPathSnapshot,
    dsp_order: &[DspKind],
    device_name: &str,
    tokens: &ThemeTokens,
) {
    let mut is_open = *open;
    super::show_themed_window(
        ctx,
        t("modals.signal_path.title"),
        &mut is_open,
        tokens,
        [400.0, 290.0],
        true,
        None,
        |ui| {
            let (badge_txt, badge_col) = if snap.source_sample_rate == 0 {
                (t("modals.signal_path.stopped"), tokens.text_muted)
            } else if snap.is_bit_perfect {
                (t("modals.signal_path.bit_perfect"), tokens.success)
            } else {
                (t("modals.signal_path.float_32"), tokens.accent)
            };
            egui::Frame::NONE
                .fill(badge_col.gamma_multiply(0.14))
                .stroke(egui::Stroke::new(1.0, badge_col.gamma_multiply(0.45)))
                .corner_radius(4.0)
                .inner_margin(egui::Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(badge_txt).strong().color(badge_col));
                });
            ui.add_space(4.0);
            ui.separator();
            egui::ScrollArea::vertical().show_kassette(ui, |ui| {
                egui::Grid::new("signal_path_grid")
                    .num_columns(2)
                    .spacing([14.0, 7.0])
                    .min_col_width(88.0)
                    .show(ui, |ui| {
                        let mut step_row =
                            |label: &str, detail: String, val_col: egui::Color32| {
                                ui.label(
                                    egui::RichText::new(label)
                                        .strong()
                                        .color(tokens.text_muted),
                                );
                                ui.add(
                                    egui::Label::new(egui::RichText::new(detail).color(val_col))
                                        .wrap(),
                                );
                                ui.end_row();
                            };

                        if let Some(t_track) = playing_track {
                            let codec = if t_track.audio.codec.trim().is_empty() {
                                "PCM".to_string()
                            } else {
                                t_track.audio.codec.to_ascii_uppercase()
                            };
                            let bit_str = snap
                                .source_bit_depth
                                .map(|b| {
                                    let b_s = b.to_string();
                                    tf("modals.signal_path.bits_value", &[("bits", &b_s)])
                                })
                                .unwrap_or_else(|| t("modals.signal_path.float_label").into());
                            let rate_s = snap.source_sample_rate.to_string();
                            step_row(
                                t("modals.signal_path.source"),
                                tf(
                                    "modals.signal_path.source_detail",
                                    &[("codec", &codec), ("rate", &rate_s), ("bits", &bit_str)],
                                ),
                                tokens.text_primary,
                            );
                        } else {
                            step_row(
                                t("modals.signal_path.source"),
                                t("modals.signal_path.no_active_stream").into(),
                                tokens.text_muted,
                            );
                        }

                        let rg_db = 20.0 * snap.replay_gain_linear.max(1e-6).log10();
                        let rg_active = (snap.replay_gain_linear - 1.0).abs() > 1e-4;
                        step_row(
                            t("modals.signal_path.replay_gain"),
                            if rg_active {
                                format!("{rg_db:+.2} dB")
                            } else {
                                t("modals.signal_path.rg_bypassed").into()
                            },
                            if rg_active {
                                tokens.warn
                            } else {
                                tokens.text_muted
                            },
                        );

                        let active_dsps: Vec<&'static str> = dsp_order
                            .iter()
                            .filter(|k| {
                                let bit = match k {
                                    DspKind::Crossfeed => 0,
                                    DspKind::Equalizer => 1,
                                    DspKind::ParametricEq => 2,
                                    DspKind::SkipSilence => 3,
                                    DspKind::Downmix => 4,
                                    DspKind::Limiter => 5,
                                };
                                (snap.active_dsp_mask & (1 << bit)) != 0
                            })
                            .map(|k| dsp_kind_label(*k))
                            .collect();
                        step_row(
                            t("modals.signal_path.dsp_rack"),
                            if active_dsps.is_empty() {
                                t("modals.signal_path.all_bypassed").into()
                            } else {
                                active_dsps.join(" -> ")
                            },
                            if active_dsps.is_empty() {
                                tokens.text_muted
                            } else {
                                tokens.warn
                            },
                        );

                        let src_s = snap.source_sample_rate.to_string();
                        let out_s = snap.output_sample_rate.to_string();
                        step_row(
                            t("modals.signal_path.resampler"),
                            if snap.resampling_active {
                                tf(
                                    "modals.signal_path.resampler_active",
                                    &[("src", &src_s), ("out", &out_s)],
                                )
                            } else {
                                tf("modals.signal_path.resampler_native", &[("out", &out_s)])
                            },
                            if snap.resampling_active {
                                tokens.warn
                            } else {
                                tokens.success
                            },
                        );

                        let vol_pct = (snap.volume * 100.0).round();
                        let vol_unity = (snap.volume - 1.0).abs() < 1e-4;
                        step_row(
                            t("modals.signal_path.volume"),
                            if vol_unity {
                                t("modals.signal_path.unity_gain").into()
                            } else {
                                format!("{vol_pct:.0}%")
                            },
                            if vol_unity {
                                tokens.success
                            } else {
                                tokens.text_primary
                            },
                        );

                        let mode_str = match snap.output_mode {
                            OutputMode::WasapiExclusive => {
                                t("modals.signal_path.wasapi_exclusive")
                            }
                            OutputMode::Shared => t("modals.signal_path.shared_mixer"),
                        };
                        let dither_txt = if snap.dither_active {
                            tf(
                                "modals.signal_path.dither_val",
                                &[("mode", dither_mode_label(snap.dither_mode))],
                            )
                        } else if snap.output_bits_per_sample > 16 {
                            let bits_s = snap.output_bits_per_sample.to_string();
                            tf(
                                "modals.signal_path.dither_bypassed_bits",
                                &[("bits", &bits_s)],
                            )
                        } else if snap.dither_mode == DitherMode::Off {
                            t("common.none").into()
                        } else if snap.is_bit_perfect && snap.source_bit_depth == Some(16) {
                            t("modals.signal_path.dither_bypassed_16bp").into()
                        } else {
                            t("modals.signal_path.dither_bypassed").into()
                        };
                        step_row(
                            t("modals.signal_path.dither"),
                            dither_txt,
                            if snap.dither_active {
                                tokens.text_primary
                            } else {
                                tokens.text_muted
                            },
                        );
                        let ch_s = snap.output_channels.to_string();
                        step_row(
                            t("modals.signal_path.output"),
                            tf(
                                "modals.signal_path.output_detail",
                                &[
                                    ("device", device_name),
                                    ("mode", mode_str),
                                    ("rate", &out_s),
                                    ("ch", &ch_s),
                                ],
                            ),
                            if snap.is_bit_perfect {
                                tokens.success
                            } else {
                                tokens.text_primary
                            },
                        );
                        let has_health_issue =
                            snap.underruns > 0 || snap.callback_jitters > 0 || snap.slow_callbacks > 0;
                        let underruns_s = snap.underruns.to_string();
                        let jitters_s = snap.callback_jitters.to_string();
                        let health_text = if snap.source_sample_rate == 0 {
                            tf(
                                "modals.signal_path.idle_health",
                                &[("underruns", &underruns_s), ("jitters", &jitters_s)],
                            )
                        } else {
                            let buf_s = snap.ring_buffered_ms.to_string();
                            let gap_s = format!("{:.1}", snap.max_callback_gap_ms);
                            let exec_s = format!("{:.2}", snap.max_callback_exec_ms);
                            tf(
                                "modals.signal_path.active_health",
                                &[
                                    ("buffered", &buf_s),
                                    ("underruns", &underruns_s),
                                    ("jitters", &jitters_s),
                                    ("max_gap", &gap_s),
                                    ("max_exec", &exec_s),
                                ],
                            )
                        };
                        step_row(
                            t("modals.signal_path.buffer_health"),
                            health_text,
                            if has_health_issue {
                                tokens.warn
                            } else {
                                tokens.success
                            },
                        );
                    });
            });
        },
    );
    *open = is_open;
}

