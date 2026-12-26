use super::section::pref_section;
use super::{AudioPrefActions, PreferencesState};
use crate::audio_config::AudioChainConfig;
use crate::i18n::{dither_mode_label, playback_order_label, t};
use crate::playback::PlaybackController;
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_audio::{DitherMode, OutputMode};
use rb_core::{PlaybackOrder, ReplayGainMode};

pub(super) fn show_playback_tab(
    ui: &mut egui::Ui,
    audio_cfg: &mut AudioChainConfig,
    playback: &mut PlaybackController,
    tokens: &ThemeTokens,
    actions: &mut AudioPrefActions,
) {
    pref_section(ui, tokens, t("prefs.playback.playback_order"), |ui| {
        ui.horizontal_wrapped(|ui| {
            for ord in PlaybackOrder::ALL {
                ui.radio_value(&mut playback.order, ord, playback_order_label(ord));
            }
        });
    });

    pref_section(ui, tokens, t("prefs.playback.replay_gain"), |ui| {
        ui.horizontal(|ui| {
            ui.label(t("prefs.playback.mode"));
            ui.radio_value(
                &mut playback.replay_gain_mode,
                ReplayGainMode::Off,
                t("prefs.playback.rg_off"),
            );
            ui.radio_value(
                &mut playback.replay_gain_mode,
                ReplayGainMode::Track,
                t("prefs.playback.rg_track"),
            );
            ui.radio_value(
                &mut playback.replay_gain_mode,
                ReplayGainMode::Album,
                t("prefs.playback.rg_album"),
            );
        });
        ui.add(
            egui::Slider::new(&mut playback.rg_preamp_db, -12.0..=12.0)
                .text(t("prefs.playback.preamp_db"))
                .fixed_decimals(1),
        );
        ui.checkbox(
            &mut playback.rg_prevent_clipping,
            t("prefs.playback.prevent_clipping"),
        );
    });

    pref_section(ui, tokens, t("prefs.playback.track_crossfade"), |ui| {
        if ui
            .checkbox(
                &mut audio_cfg.track_crossfade.enabled,
                t("prefs.playback.enable_crossfade"),
            )
            .changed()
        {
            actions.track_crossfade_changed = true;
        }
        ui.add_enabled_ui(audio_cfg.track_crossfade.enabled, |ui| {
            let mut secs = audio_cfg.track_crossfade.duration_ms as f32 / 1000.0;
            if ui
                .add(
                    egui::Slider::new(&mut secs, 0.5..=10.0)
                        .text(t("prefs.playback.duration_s"))
                        .fixed_decimals(1),
                )
                .changed()
            {
                audio_cfg.track_crossfade.duration_ms = (secs * 1000.0).round() as u32;
                actions.track_crossfade_changed = true;
            }
            if ui
                .checkbox(
                    &mut audio_cfg.track_crossfade.skip_same_album,
                    t("prefs.playback.gapless_same_album"),
                )
                .changed()
            {
                actions.track_crossfade_changed = true;
            }
        });
    });

    pref_section(ui, tokens, t("prefs.playback.skip_heading"), |ui| {
        if ui
            .checkbox(
                &mut playback.skip_query_enabled,
                t("prefs.playback.skip_enable"),
            )
            .changed()
        {
            actions.requeue_next = true;
        }
        let mut query_buf = playback.skip_query.clone();
        ui.horizontal(|ui| {
            ui.label(t("prefs.playback.skip_query_label"));
            let w = (ui.available_width() - 12.0).clamp(160.0, 380.0);
            if ui
                .add_sized(
                    [w, 20.0],
                    egui::TextEdit::singleline(&mut query_buf)
                        .hint_text(t("prefs.playback.skip_hint")),
                )
                .changed()
            {
                playback.set_skip_query(query_buf);
                actions.requeue_next = true;
            }
        });
        if let Some(ref err) = playback.skip_query_error {
            ui.label(egui::RichText::new(err).small().color(tokens.danger));
        } else {
            ui.label(
                egui::RichText::new(t("prefs.playback.skip_help"))
                    .small()
                    .color(tokens.text_muted),
            );
        }
    });

    pref_section(ui, tokens, t("prefs.playback.auto_dj_heading"), |ui| {
        if ui
            .checkbox(
                &mut playback.auto_dj.enabled,
                t("prefs.playback.auto_dj_enable"),
            )
            .changed()
        {
            actions.requeue_next = true;
        }
        ui.add_enabled_ui(playback.auto_dj.enabled, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(
                    &mut playback.auto_dj.match_genre,
                    t("prefs.playback.auto_dj_genre"),
                );
                ui.checkbox(
                    &mut playback.auto_dj.match_bpm,
                    t("prefs.playback.auto_dj_bpm"),
                );
            });
            ui.add(
                egui::Slider::new(&mut playback.auto_dj.bpm_tolerance_pct, 2.0..=25.0)
                    .text(t("prefs.playback.auto_dj_bpm_tol"))
                    .fixed_decimals(0),
            );
            let mut avoid = playback.auto_dj.avoid_recent_count as u32;
            if ui
                .add(
                    egui::Slider::new(&mut avoid, 0..=100)
                        .text(t("prefs.playback.auto_dj_avoid_recent")),
                )
                .changed()
            {
                playback.auto_dj.avoid_recent_count = avoid as usize;
            }
        });
    });
}

pub(super) fn show_output_tab(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    audio_cfg: &mut AudioChainConfig,
    tokens: &ThemeTokens,
    actions: &mut AudioPrefActions,
) {
    if !state.devices_loaded && !state.devices_loading {
        state.devices_loading = true;
        actions.refresh_devices = true;
    }

    pref_section(ui, tokens, t("prefs.playback.output_device"), |ui| {
        ui.horizontal(|ui| {
            let current_label = audio_cfg
                .output_device
                .as_deref()
                .unwrap_or_else(|| t("prefs.playback.system_default"));
            let combo_w = (ui.available_width() - 80.0).clamp(140.0, 360.0);
            egui::ComboBox::from_id_salt("output_device_combo")
                .selected_text(current_label)
                .width(combo_w)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            audio_cfg.output_device.is_none(),
                            t("prefs.playback.system_default"),
                        )
                        .clicked()
                    {
                        audio_cfg.output_device = None;
                        actions.set_output_config = Some((None, audio_cfg.output_mode));
                    }
                    for dev in &state.available_devices {
                        let is_sel = audio_cfg.output_device.as_deref() == Some(dev.as_str());
                        if ui.selectable_label(is_sel, dev).clicked() {
                            audio_cfg.output_device = Some(dev.clone());
                            actions.set_output_config =
                                Some((Some(dev.clone()), audio_cfg.output_mode));
                        }
                    }
                });
            if ui
                .add_enabled(!state.devices_loading, egui::Button::new(t("common.refresh")))
                .clicked()
            {
                state.devices_loading = true;
                actions.refresh_devices = true;
            }
        });

        #[cfg(target_os = "windows")]
        ui.horizontal(|ui| {
            ui.label(t("prefs.playback.output_mode"));
            if ui
                .radio_value(
                    &mut audio_cfg.output_mode,
                    OutputMode::Shared,
                    t("prefs.playback.shared_mixer"),
                )
                .clicked()
            {
                actions.set_output_config =
                    Some((audio_cfg.output_device.clone(), OutputMode::Shared));
            }
            if ui
                .radio_value(
                    &mut audio_cfg.output_mode,
                    OutputMode::WasapiExclusive,
                    t("prefs.playback.wasapi_exclusive"),
                )
                .clicked()
            {
                actions.set_output_config =
                    Some((audio_cfg.output_device.clone(), OutputMode::WasapiExclusive));
            }
        });
    });

    pref_section(ui, tokens, t("prefs.playback.dither_heading"), |ui| {
        ui.horizontal(|ui| {
            ui.label(t("prefs.playback.dither"));
            for mode in DitherMode::ALL {
                if ui
                    .radio_value(&mut audio_cfg.dither_mode, mode, dither_mode_label(mode))
                    .clicked()
                {
                    actions.dither_changed = true;
                }
            }
        })
        .response
        .on_hover_text(t("prefs.playback.dither_tip"));
    });
}
