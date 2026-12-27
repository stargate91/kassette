use super::super::section::pref_section;
use super::super::{PreferencesState, ToolsPrefActions, YtdlpPrefActions};
use crate::i18n::{t, ytdlp_audio_format_label, ytdlp_quality_label};
use crate::run_services::{RunServiceEntry, default_run_services};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_services::tools_install::detect_external_tools;
use rb_services::ytdlp::{YtdlpAudioFormat, YtdlpConfig, YtdlpMediaMode, YtdlpVideoQuality};

#[allow(clippy::too_many_arguments)]
pub(in crate::modals::prefs) fn show_external_tools_tab(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    ytdlp: &mut YtdlpConfig,
    mpv_available: bool,
    run_services: &mut Vec<RunServiceEntry>,
    tokens: &ThemeTokens,
    ytdlp_actions: &mut YtdlpPrefActions,
    tools_actions: &mut ToolsPrefActions,
) {
    let (ff_ok, yt_ok, mpv_ok, missing_any) = {
        let fallback_tools = std::path::Path::new("tools");
        let tool_status = state
            .cached_tools_status
            .get_or_insert_with(|| detect_external_tools(&ytdlp.ytdlp_path, fallback_tools));
        (
            tool_status.has_ffmpeg_pair(),
            tool_status.ytdlp.is_some(),
            mpv_available || tool_status.has_mpv(),
            !tool_status.has_all_media_tools(),
        )
    };

    pref_section(ui, tokens, t("prefs.library.tools_heading"), |ui| {
        ui.horizontal_wrapped(|ui| {
            let ff_text = if ff_ok {
                t("prefs.library.ffmpeg_ready")
            } else {
                t("prefs.library.ffmpeg_missing")
            };
            ui.label(
                egui::RichText::new(ff_text)
                    .small()
                    .color(if ff_ok { tokens.success } else { tokens.danger }),
            );
            ui.label(egui::RichText::new("·").small().weak());
            let yt_text = if yt_ok {
                t("prefs.library.ytdlp_ready")
            } else {
                t("prefs.library.ytdlp_missing")
            };
            ui.label(
                egui::RichText::new(yt_text)
                    .small()
                    .color(if yt_ok { tokens.success } else { tokens.danger }),
            );
            ui.label(egui::RichText::new("·").small().weak());
            let mpv_text = if mpv_ok {
                t("prefs.library.mpv_ready")
            } else {
                t("prefs.library.mpv_missing")
            };
            ui.label(
                egui::RichText::new(mpv_text)
                    .small()
                    .color(if mpv_ok { tokens.success } else { tokens.danger }),
            );
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(t("prefs.library.ytdlp_binary"));
            let bin_resp = ui.add_sized(
                [240.0, 20.0],
                egui::TextEdit::singleline(&mut ytdlp.ytdlp_path)
                    .hint_text(t("prefs.library.auto_binary_hint")),
            );
            if bin_resp.changed() {
                state.cached_tools_status = None;
            }
            if ui.button(t("common.browse")).clicked() {
                ytdlp_actions.pick_binary = true;
            }
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let btn_label = if state.tools_installing {
                t("prefs.library.installing_tools")
            } else if missing_any {
                t("prefs.library.install_missing_tools")
            } else {
                t("prefs.library.update_tools")
            };
            if ui
                .add_enabled(!state.tools_installing, egui::Button::new(btn_label))
                .on_hover_text(t("prefs.library.tools_tip"))
                .clicked()
            {
                if missing_any {
                    tools_actions.install_missing = true;
                } else {
                    tools_actions.update_all = true;
                }
            }
            if ui.button(t("prefs.library.open_tools_folder")).clicked() {
                tools_actions.open_folder = true;
            }
        });
        if let Some(ref status_msg) = state.tools_install_status {
            ui.label(
                egui::RichText::new(status_msg)
                    .small()
                    .color(tokens.text_muted),
            );
        }
    });

    pref_section(ui, tokens, t("prefs.library.ytdlp_heading"), |ui| {
        if !yt_ok {
            ui.label(
                egui::RichText::new(t("prefs.library.ytdlp_missing_hint"))
                    .small()
                    .color(tokens.danger),
            );
            ui.add_space(4.0);
        } else {
            ui.label(
                egui::RichText::new(t("prefs.library.ytdlp_desc"))
                    .small()
                    .color(tokens.text_muted),
            );
            ui.add_space(4.0);
        }

        ui.add_enabled_ui(yt_ok, |ui| {
            egui::Grid::new("ytdlp_prefs_grid")
                .num_columns(3)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    let eff_mode = ytdlp.effective_media_mode(mpv_ok);
                    ui.label(t("prefs.library.media_mode"));
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                mpv_ok,
                                egui::RadioButton::new(
                                    eff_mode == YtdlpMediaMode::VideoAndAudio,
                                    t("prefs.library.mode_video"),
                                ),
                            )
                            .clicked()
                        {
                            ytdlp.media_mode = YtdlpMediaMode::VideoAndAudio;
                        }
                        if ui
                            .radio(
                                eff_mode == YtdlpMediaMode::AudioOnly,
                                t("prefs.library.mode_audio"),
                            )
                            .clicked()
                        {
                            ytdlp.media_mode = YtdlpMediaMode::AudioOnly;
                        }
                    });
                    if !mpv_ok {
                        ui.label(
                            egui::RichText::new(t("prefs.library.video_disabled_no_mpv"))
                                .small()
                                .color(tokens.warn),
                        );
                    } else {
                        ui.label("");
                    }
                    ui.end_row();

                    match eff_mode {
                        YtdlpMediaMode::AudioOnly => {
                            ui.label(t("prefs.library.audio_format"));
                            egui::ComboBox::from_id_salt("ytdlp_audio_format")
                                .selected_text(ytdlp_audio_format_label(ytdlp.audio_format))
                                .width(180.0)
                                .show_ui(ui, |ui| {
                                    for fmt in YtdlpAudioFormat::ALL {
                                        ui.selectable_value(
                                            &mut ytdlp.audio_format,
                                            fmt,
                                            ytdlp_audio_format_label(fmt),
                                        );
                                    }
                                });
                            if !ff_ok {
                                ui.label(
                                    egui::RichText::new(t("prefs.library.ffmpeg_needed_for_audio"))
                                        .small()
                                        .color(tokens.warn),
                                );
                            } else {
                                ui.label(
                                    egui::RichText::new(t("prefs.library.audio_format_note"))
                                        .small()
                                        .color(tokens.text_muted),
                                );
                            }
                            ui.end_row();
                        }
                        YtdlpMediaMode::VideoAndAudio => {
                            ui.label(t("prefs.library.preferred_quality"));
                            egui::ComboBox::from_id_salt("ytdlp_preferred_quality")
                                .selected_text(ytdlp_quality_label(ytdlp.preferred_quality))
                                .width(180.0)
                                .show_ui(ui, |ui| {
                                    for q in YtdlpVideoQuality::ALL {
                                        ui.selectable_value(
                                            &mut ytdlp.preferred_quality,
                                            q,
                                            ytdlp_quality_label(q),
                                        );
                                    }
                                });
                            ui.label(
                                egui::RichText::new(t("prefs.library.quality_fallback_note"))
                                    .small()
                                    .color(tokens.text_muted),
                            );
                            ui.end_row();
                        }
                    }

                    ui.label(t("prefs.library.browser_cookies"));
                    let cur_label = if ytdlp.cookies_from_browser.trim().is_empty() {
                        t("common.none")
                    } else {
                        ytdlp.cookies_from_browser.as_str()
                    };
                    egui::ComboBox::from_id_salt("ytdlp_cookies_browser")
                        .selected_text(cur_label)
                        .width(180.0)
                        .show_ui(ui, |ui| {
                            for (val, lbl) in [
                                ("", t("common.none")),
                                ("edge", "Edge"),
                                ("chrome", "Chrome"),
                                ("firefox", "Firefox"),
                                ("brave", "Brave"),
                                ("opera", "Opera"),
                                ("vivaldi", "Vivaldi"),
                            ] {
                                ui.selectable_value(
                                    &mut ytdlp.cookies_from_browser,
                                    val.to_string(),
                                    lbl,
                                );
                            }
                        });
                    ui.label(
                        egui::RichText::new(t("prefs.library.cookies_note"))
                            .small()
                            .color(tokens.text_muted),
                    );
                    ui.end_row();

                    ui.label(t("prefs.library.download_folder"));
                    ui.add_sized(
                        [240.0, 20.0],
                        egui::TextEdit::singleline(&mut ytdlp.download_dir)
                            .hint_text(t("prefs.library.download_folder_hint")),
                    );
                    ui.horizontal(|ui| {
                        if ui.button(t("common.browse")).clicked() {
                            ytdlp_actions.pick_download_dir = true;
                        }
                        if !ytdlp.download_dir.trim().is_empty() {
                            if ui.button(t("common.clear")).clicked() {
                                ytdlp.download_dir.clear();
                            }
                            if ui.button(t("common.open")).clicked() {
                                ytdlp_actions.open_download_dir = true;
                            }
                        }
                    });
                    ui.end_row();
                });
        });
    });

    pref_section(ui, tokens, t("prefs.library.run_services_heading"), |ui| {
        ui.label(
            egui::RichText::new(t("prefs.library.run_services_help"))
                .small()
                .color(tokens.text_muted),
        );
        let mut remove_idx: Option<usize> = None;
        for (idx, entry) in run_services.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add_sized([130.0, 20.0], egui::TextEdit::singleline(&mut entry.name));
                let cmd_w = (ui.available_width() - 125.0).clamp(120.0, 340.0);
                ui.add_sized([cmd_w, 20.0], egui::TextEdit::singleline(&mut entry.command));
                ui.checkbox(&mut entry.per_track, t("prefs.library.run_per_track"));
                if ui.small_button("×").clicked() {
                    remove_idx = Some(idx);
                }
            });
        }
        if let Some(idx) = remove_idx {
            run_services.remove(idx);
        }
        ui.horizontal(|ui| {
            if ui.button(t("prefs.library.run_add")).clicked() {
                run_services.push(RunServiceEntry {
                    name: "New Tool".into(),
                    command: r#""tool.exe" "%path%""#.into(),
                    per_track: false,
                });
            }
            if ui.button(t("common.reset")).clicked() {
                *run_services = default_run_services();
            }
        });
    });
}
