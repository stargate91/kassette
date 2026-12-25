use crate::theme::ThemeTokens;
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
        "Audio Signal Path",
        &mut is_open,
        tokens,
        [400.0, 290.0],
        true,
        None,
        |ui| {
            let (badge_txt, badge_col) = if snap.source_sample_rate == 0 {
                ("Stopped", tokens.text_muted)
            } else if snap.is_bit_perfect {
                ("Bit-Perfect", tokens.success)
            } else {
                ("High-Precision 32-bit Float", tokens.accent)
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
            egui::ScrollArea::vertical().show(ui, |ui| {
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

                        if let Some(t) = playing_track {
                            let codec = if t.audio.codec.trim().is_empty() {
                                "PCM".to_string()
                            } else {
                                t.audio.codec.to_ascii_uppercase()
                            };
                            let bit_str = snap
                                .source_bit_depth
                                .map(|b| format!("{b}-bit"))
                                .unwrap_or_else(|| "Float".into());
                            step_row(
                                "Source",
                                format!("{codec} · {} Hz · {bit_str}", snap.source_sample_rate),
                                tokens.text_primary,
                            );
                        } else {
                            step_row("Source", "No active stream".into(), tokens.text_muted);
                        }

                        let rg_db = 20.0 * snap.replay_gain_linear.max(1e-6).log10();
                        let rg_active = (snap.replay_gain_linear - 1.0).abs() > 1e-4;
                        step_row(
                            "ReplayGain",
                            if rg_active {
                                format!("{rg_db:+.2} dB")
                            } else {
                                "Bypassed (0.00 dB)".into()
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
                            .map(|k| k.label())
                            .collect();
                        step_row(
                            "DSP Rack",
                            if active_dsps.is_empty() {
                                "All Bypassed".into()
                            } else {
                                active_dsps.join(" -> ")
                            },
                            if active_dsps.is_empty() {
                                tokens.text_muted
                            } else {
                                tokens.warn
                            },
                        );

                        step_row(
                            "Resampler",
                            if snap.resampling_active {
                                format!(
                                    "Rubato FFT ({} Hz -> {} Hz)",
                                    snap.source_sample_rate, snap.output_sample_rate
                                )
                            } else {
                                format!("Native / Bypassed ({} Hz)", snap.output_sample_rate)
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
                            "Volume",
                            if vol_unity {
                                "Unity Gain (100%)".into()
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
                            OutputMode::WasapiExclusive => "WASAPI Exclusive",
                            OutputMode::Shared => "OS Shared Mixer",
                        };
                        let dither_txt = if snap.dither_active {
                            format!("16-bit {}", snap.dither_mode.label())
                        } else if snap.output_bits_per_sample > 16 {
                            format!("Bypassed ({}-bit output)", snap.output_bits_per_sample)
                        } else if snap.dither_mode == DitherMode::Off {
                            "Off".into()
                        } else if snap.is_bit_perfect && snap.source_bit_depth == Some(16) {
                            "Bypassed (16-bit Bit-Perfect)".into()
                        } else {
                            "Bypassed".into()
                        };
                        step_row(
                            "Dither",
                            dither_txt,
                            if snap.dither_active {
                                tokens.text_primary
                            } else {
                                tokens.text_muted
                            },
                        );
                        step_row(
                            "Output",
                            format!(
                                "{device_name} ({mode_str}) · {} Hz · {} ch",
                                snap.output_sample_rate, snap.output_channels
                            ),
                            if snap.is_bit_perfect {
                                tokens.success
                            } else {
                                tokens.text_primary
                            },
                        );
                        let has_health_issue =
                            snap.underruns > 0 || snap.callback_jitters > 0 || snap.slow_callbacks > 0;
                        let health_text = if snap.source_sample_rate == 0 {
                            format!(
                                "Idle · {} underruns · {} cb jitters",
                                snap.underruns, snap.callback_jitters
                            )
                        } else {
                            format!(
                                "{} / 800 ms ringbuffer · {} underruns · {} cb jitters (max gap {:.1} ms, max exec {:.2} ms)",
                                snap.ring_buffered_ms,
                                snap.underruns,
                                snap.callback_jitters,
                                snap.max_callback_gap_ms,
                                snap.max_callback_exec_ms
                            )
                        };
                        step_row(
                            "Buffer Health",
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

