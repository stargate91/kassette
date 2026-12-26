use super::section::pref_section;
use super::{AudioPrefActions, PreferencesState};
use crate::audio_config::AudioChainConfig;
use crate::i18n::{downmix_mode_label, dsp_kind_label, peq_filter_kind_label, t};
use crate::icons::{IconKind, icon_button};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use rb_audio::dsp::{
    DownmixMode, DspKind, EQ_BAND_CENTERS_HZ, EqConfig, ParametricBand, ParametricFilterKind,
};

pub(super) fn show_equalizer_tab(
    ui: &mut egui::Ui,
    state: &PreferencesState,
    audio_cfg: &mut AudioChainConfig,
    tokens: &ThemeTokens,
    actions: &mut AudioPrefActions,
) {
    let accent = tokens.accent;

    pref_section(ui, tokens, t("prefs.eq.geq_heading"), |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(&mut audio_cfg.eq_config.enabled, t("prefs.eq.enable_10band"))
                .changed()
            {
                actions.eq_changed = true;
            }
            if ui.button(t("prefs.eq.flat")).clicked() {
                audio_cfg.eq_config = EqConfig::preset_flat();
                actions.eq_changed = true;
            }
            if ui.button(t("prefs.eq.rock")).clicked() {
                audio_cfg.eq_config = EqConfig::preset_rock();
                actions.eq_changed = true;
            }
            if ui.button(t("prefs.eq.bass_boost")).clicked() {
                audio_cfg.eq_config = EqConfig::preset_bass_boost();
                actions.eq_changed = true;
            }
            if ui.button(t("prefs.eq.vocal")).clicked() {
                audio_cfg.eq_config = EqConfig::preset_vocal();
                actions.eq_changed = true;
            }
        });
        if ui
            .add(
                egui::Slider::new(&mut audio_cfg.eq_config.preamp_db, -12.0..=12.0)
                    .text(t("prefs.eq.preamp_db"))
                    .fixed_decimals(1),
            )
            .changed()
        {
            actions.eq_changed = true;
        }

        egui::ScrollArea::horizontal()
            .id_salt("eq_bands_hscroll")
            .show_kassette(ui, |ui| {
                let n = EQ_BAND_CENTERS_HZ.len() as f32;
                let spacing_x = ui.spacing().item_spacing.x;
                let col_w = ((ui.available_width() - spacing_x * (n - 1.0)) / n).clamp(36.0, 48.0);
                ui.horizontal(|ui| {
                    for (i, &freq) in EQ_BAND_CENTERS_HZ.iter().enumerate() {
                        ui.vertical(|ui| {
                            ui.set_width(col_w);
                            let resp = ui.add(
                                egui::Slider::new(
                                    &mut audio_cfg.eq_config.bands_db[i],
                                    -12.0..=12.0,
                                )
                                .vertical()
                                .show_value(false),
                            );
                            if resp.changed() {
                                actions.eq_changed = true;
                            }
                            let lbl = if freq >= 1000.0 {
                                format!("{}k", (freq / 1000.0) as u32)
                            } else {
                                format!("{}", freq as u32)
                            };
                            ui.label(egui::RichText::new(lbl).small());
                            ui.label(
                                egui::RichText::new(format!(
                                    "{:+.1}",
                                    audio_cfg.eq_config.bands_db[i]
                                ))
                                .small()
                                .weak(),
                            );
                        });
                    }
                });
            });
    });

    pref_section(ui, tokens, t("prefs.eq.peq_heading"), |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(
                    &mut audio_cfg.parametric_eq.enabled,
                    t("prefs.eq.enable_peq"),
                )
                .changed()
            {
                actions.peq_changed = true;
            }
            if ui.button(t("prefs.eq.import_autoeq")).clicked() {
                actions.import_autoeq = true;
            }
            if ui.button(t("prefs.eq.add_band")).clicked() {
                audio_cfg.parametric_eq.bands.push(ParametricBand::default());
                actions.peq_changed = true;
            }
            if !audio_cfg.parametric_eq.bands.is_empty() && ui.button(t("common.clear")).clicked()
            {
                audio_cfg.parametric_eq.bands.clear();
                actions.peq_changed = true;
            }
        });
        if let Some(ref err) = state.peq_import_error {
            ui.colored_label(tokens.danger, err);
        }
        if ui
            .add(
                egui::Slider::new(&mut audio_cfg.parametric_eq.preamp_db, -24.0..=24.0)
                    .text(t("prefs.eq.peq_preamp_db"))
                    .fixed_decimals(1),
            )
            .changed()
        {
            actions.peq_changed = true;
        }
        if !audio_cfg.parametric_eq.bands.is_empty() {
            let mut remove_idx = None;
            egui::ScrollArea::vertical()
                .id_salt("peq_bands_scroll")
                .max_height(130.0)
                .show_kassette(ui, |ui| {
                    for (idx, band) in audio_cfg.parametric_eq.bands.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut band.enabled, "").changed() {
                                actions.peq_changed = true;
                            }
                            if ui.small_button(peq_filter_kind_label(band.kind)).clicked() {
                                band.kind = match band.kind {
                                    ParametricFilterKind::Peaking => ParametricFilterKind::LowShelf,
                                    ParametricFilterKind::LowShelf => {
                                        ParametricFilterKind::HighShelf
                                    }
                                    ParametricFilterKind::HighShelf => {
                                        ParametricFilterKind::Peaking
                                    }
                                };
                                actions.peq_changed = true;
                            }
                            ui.label(t("prefs.eq.fc"));
                            if ui
                                .add(
                                    egui::DragValue::new(&mut band.freq_hz)
                                        .range(10.0..=22000.0)
                                        .speed(10.0)
                                        .suffix(" Hz"),
                                )
                                .changed()
                            {
                                actions.peq_changed = true;
                            }
                            ui.label(t("prefs.eq.gain"));
                            if ui
                                .add(
                                    egui::DragValue::new(&mut band.gain_db)
                                        .range(-24.0..=24.0)
                                        .speed(0.1)
                                        .suffix(" dB"),
                                )
                                .changed()
                            {
                                actions.peq_changed = true;
                            }
                            ui.label(t("prefs.eq.q"));
                            if ui
                                .add(
                                    egui::DragValue::new(&mut band.q)
                                        .range(0.1..=20.0)
                                        .speed(0.05),
                                )
                                .changed()
                            {
                                actions.peq_changed = true;
                            }
                            if icon_button(
                                ui,
                                IconKind::Close,
                                egui::vec2(18.0, 18.0),
                                t("prefs.eq.remove_band"),
                                false,
                                tokens.danger,
                            )
                            .clicked()
                            {
                                remove_idx = Some(idx);
                            }
                        });
                    }
                });
            if let Some(rm) = remove_idx {
                audio_cfg.parametric_eq.bands.remove(rm);
                actions.peq_changed = true;
            }
        }
    });

    pref_section(ui, tokens, t("prefs.eq.dsp_chain_heading"), |ui| {
        if ui
            .checkbox(&mut audio_cfg.limiter_enabled, t("prefs.eq.enable_limiter"))
            .changed()
        {
            actions.limiter_changed = true;
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(
                    &mut audio_cfg.crossfeed.enabled,
                    t("prefs.eq.enable_crossfeed"),
                )
                .changed()
            {
                actions.crossfeed_changed = true;
            }
            if ui.button(t("common.default")).clicked() {
                audio_cfg.crossfeed.cutoff_hz = 700.0;
                audio_cfg.crossfeed.feed_db = 4.5;
                actions.crossfeed_changed = true;
            }
            if ui.button(t("prefs.eq.cmoy")).clicked() {
                audio_cfg.crossfeed.cutoff_hz = 700.0;
                audio_cfg.crossfeed.feed_db = 6.0;
                actions.crossfeed_changed = true;
            }
            if ui.button(t("prefs.eq.jan_meier")).clicked() {
                audio_cfg.crossfeed.cutoff_hz = 650.0;
                audio_cfg.crossfeed.feed_db = 9.5;
                actions.crossfeed_changed = true;
            }
        });
        ui.add_enabled_ui(audio_cfg.crossfeed.enabled, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Slider::new(&mut audio_cfg.crossfeed.cutoff_hz, 200.0..=1500.0)
                            .text(t("prefs.eq.cutoff_hz"))
                            .fixed_decimals(0),
                    )
                    .changed()
                {
                    actions.crossfeed_changed = true;
                }
                if ui
                    .add(
                        egui::Slider::new(&mut audio_cfg.crossfeed.feed_db, 1.0..=15.0)
                            .text(t("prefs.eq.feed_db"))
                            .fixed_decimals(1),
                    )
                    .changed()
                {
                    actions.crossfeed_changed = true;
                }
            });
        });
    });

    pref_section(ui, tokens, t("prefs.eq.skip_silence_heading"), |ui| {
        if ui
            .checkbox(
                &mut audio_cfg.skip_silence.enabled,
                t("prefs.eq.enable_skip_silence"),
            )
            .changed()
        {
            actions.skip_silence_changed = true;
        }
        ui.add_enabled_ui(audio_cfg.skip_silence.enabled, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Slider::new(&mut audio_cfg.skip_silence.threshold_db, -80.0..=-18.0)
                            .text(t("prefs.eq.threshold_dbfs"))
                            .fixed_decimals(0),
                    )
                    .changed()
                {
                    actions.skip_silence_changed = true;
                }
                if ui
                    .add(
                        egui::Slider::new(&mut audio_cfg.skip_silence.min_silence_ms, 50..=3000)
                            .text(t("prefs.eq.min_ms")),
                    )
                    .changed()
                {
                    actions.skip_silence_changed = true;
                }
            });
        });

        ui.horizontal(|ui| {
            ui.label(t("prefs.eq.channel_mode"));
            for mode in [DownmixMode::Off, DownmixMode::MonoFold, DownmixMode::SwapChannels] {
                if ui
                    .radio_value(&mut audio_cfg.downmix_mode, mode, downmix_mode_label(mode))
                    .changed()
                {
                    actions.downmix_changed = true;
                }
            }
        });
    });

    pref_section(ui, tokens, t("prefs.eq.dsp_order_heading"), |ui| {
        if ui.small_button(t("prefs.eq.reset_order")).clicked() {
            audio_cfg.dsp_order = DspKind::DEFAULT_ORDER.to_vec();
            actions.dsp_order_changed = true;
        }
        let len = audio_cfg.dsp_order.len();
        let mut swap_idx: Option<(usize, usize)> = None;
        for (idx, kind) in audio_cfg.dsp_order.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(idx > 0, |ui| {
                        icon_button(
                            ui,
                            IconKind::ChevronUp,
                            egui::vec2(20.0, 20.0),
                            t("prefs.eq.move_up"),
                            false,
                            accent,
                        )
                    })
                    .inner
                    .clicked()
                {
                    swap_idx = Some((idx, idx - 1));
                }
                if ui
                    .add_enabled_ui(idx + 1 < len, |ui| {
                        icon_button(
                            ui,
                            IconKind::ChevronDown,
                            egui::vec2(20.0, 20.0),
                            t("prefs.eq.move_down"),
                            false,
                            accent,
                        )
                    })
                    .inner
                    .clicked()
                {
                    swap_idx = Some((idx, idx + 1));
                }
                ui.label(format!("{}. {}", idx + 1, dsp_kind_label(*kind)));
            });
        }
        if let Some((a, b)) = swap_idx {
            audio_cfg.dsp_order.swap(a, b);
            actions.dsp_order_changed = true;
        }
    });
}
