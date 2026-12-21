use crate::theme::ThemeTokens;
use eframe::egui;
use egui::Color32;
use rb_audio::{DspKind, OutputMode, SignalPathSnapshot};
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
    egui::Window::new("Audio Signal Path")
        .open(&mut is_open)
        .collapsible(false)
        .resizable(false)
        .default_width(360.0)
        .show(ctx, |ui| {
            let (badge_txt, badge_col) = if snap.source_sample_rate == 0 {
                ("Stopped", tokens.text_muted)
            } else if snap.is_bit_perfect {
                ("● Bit-Perfect", Color32::from_rgb(76, 195, 118))
            } else {
                ("● High-Precision 32-bit Float", tokens.accent)
            };
            ui.label(egui::RichText::new(badge_txt).strong().color(badge_col));
            ui.separator();

            let step_row =
                |ui: &mut egui::Ui, label: &str, detail: String, active: bool, col: Color32| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(if active { "●" } else { "○" }).color(col));
                        ui.strong(format!("{label}:"));
                        ui.label(egui::RichText::new(detail).color(if active {
                            tokens.text_primary
                        } else {
                            tokens.text_muted
                        }));
                    });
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
                    ui,
                    "Source",
                    format!("{codec} · {} Hz · {bit_str}", snap.source_sample_rate),
                    true,
                    tokens.accent,
                );
            } else {
                step_row(ui, "Source", "No active stream".into(), false, tokens.text_muted);
            }

            let rg_db = 20.0 * snap.replay_gain_linear.max(1e-6).log10();
            let rg_active = (snap.replay_gain_linear - 1.0).abs() > 1e-4;
            step_row(
                ui,
                "ReplayGain",
                if rg_active {
                    format!("{rg_db:+.2} dB")
                } else {
                    "Bypassed (0.00 dB)".into()
                },
                rg_active,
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
                ui,
                "DSP Rack",
                if active_dsps.is_empty() {
                    "All Bypassed".into()
                } else {
                    active_dsps.join(" → ")
                },
                !active_dsps.is_empty(),
                if active_dsps.is_empty() {
                    tokens.text_muted
                } else {
                    tokens.warn
                },
            );

            step_row(
                ui,
                "Resampler",
                if snap.resampling_active {
                    format!(
                        "Rubato FFT ({} Hz → {} Hz)",
                        snap.source_sample_rate, snap.output_sample_rate
                    )
                } else {
                    format!("Native / Bypassed ({} Hz)", snap.output_sample_rate)
                },
                snap.resampling_active,
                if snap.resampling_active {
                    tokens.warn
                } else {
                    Color32::from_rgb(76, 195, 118)
                },
            );

            let vol_pct = (snap.volume * 100.0).round();
            let vol_unity = (snap.volume - 1.0).abs() < 1e-4;
            step_row(
                ui,
                "Volume",
                if vol_unity {
                    "Unity Gain (100%)".into()
                } else {
                    format!("{vol_pct:.0}%")
                },
                !vol_unity,
                if vol_unity {
                    Color32::from_rgb(76, 195, 118)
                } else {
                    tokens.accent
                },
            );

            let mode_str = match snap.output_mode {
                OutputMode::WasapiExclusive => "WASAPI Exclusive",
                OutputMode::Shared => "OS Shared Mixer",
            };
            step_row(
                ui,
                "Output",
                format!(
                    "{device_name} ({mode_str}) · {} Hz · {} ch",
                    snap.output_sample_rate, snap.output_channels
                ),
                true,
                if snap.is_bit_perfect {
                    Color32::from_rgb(76, 195, 118)
                } else {
                    tokens.accent
                },
            );
            step_row(
                ui,
                "Buffer Health",
                if snap.underruns == 0 {
                    "800 ms ringbuffer · 0 underruns".into()
                } else {
                    format!("{} buffer underrun(s) detected", snap.underruns)
                },
                snap.underruns > 0,
                if snap.underruns == 0 {
                    Color32::from_rgb(76, 195, 118)
                } else {
                    tokens.warn
                },
            );
        });
    *open = is_open;
}

