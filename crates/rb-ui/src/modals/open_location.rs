use crate::i18n::{t, tf, ytdlp_quality_label};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_services::tools_install::detect_external_tools;
use rb_services::ytdlp::{YtdlpConfig, YtdlpMediaMode};

#[derive(Default)]
pub struct OpenLocationDialog {
    pub open: bool,
    pub url: String,
    pub name: String,
    pub(crate) cached_ytdlp_ready: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenLocationAction {
    Add,
    AddAndPlay,
    DownloadAndAdd,
    DownloadAddAndPlay,
    DownloadAndPlay,
}

impl OpenLocationAction {
    pub fn is_download(self) -> bool {
        matches!(
            self,
            Self::DownloadAndAdd | Self::DownloadAddAndPlay | Self::DownloadAndPlay
        )
    }

    pub fn wants_play(self) -> bool {
        matches!(
            self,
            Self::AddAndPlay | Self::DownloadAddAndPlay | Self::DownloadAndPlay
        )
    }
}

pub enum OpenLocationOutcome {
    Submit {
        url: String,
        title: Option<String>,
        action: OpenLocationAction,
    },
    OpenSettings,
}

pub fn show_open_location_dialog(
    ctx: &egui::Context,
    dlg: &mut OpenLocationDialog,
    ytdlp_cfg: &YtdlpConfig,
    mpv_available: bool,
    tokens: &ThemeTokens,
) -> Option<OpenLocationOutcome> {
    if !dlg.open {
        dlg.cached_ytdlp_ready = None;
        return None;
    }
    let ytdlp_ready = *dlg.cached_ytdlp_ready.get_or_insert_with(|| {
        detect_external_tools(&ytdlp_cfg.ytdlp_path, std::path::Path::new("tools"))
            .ytdlp
            .is_some()
    });
    let mut outcome = None;
    let mut open = dlg.open;
    super::show_themed_window(
        ctx,
        t("modals.open_url.title"),
        &mut open,
        tokens,
        [520.0, 206.0],
        false,
        None,
        |ui| {
            ui.horizontal(|ui| {
                ui.label(t("modals.open_url.url"));
                ui.add_sized(
                    [ui.available_width().max(120.0), 20.0],
                    egui::TextEdit::singleline(&mut dlg.url)
                        .hint_text(t("modals.open_url.url_hint")),
                );
            });
            ui.horizontal(|ui| {
                ui.label(t("modals.open_url.title_opt"));
                ui.add_sized(
                    [ui.available_width().max(120.0), 20.0],
                    egui::TextEdit::singleline(&mut dlg.name)
                        .hint_text(t("modals.open_url.title_hint")),
                );
            });
            ui.separator();
            let trimmed_url = dlg.url.trim();
            let valid =
                trimmed_url.starts_with("http://") || trimmed_url.starts_with("https://");
            let is_yt = valid && rb_services::ytdlp::is_youtube_url(trimmed_url);
            let can_stream = valid && (!is_yt || ytdlp_ready);
            let can_yt_dl = is_yt && ytdlp_ready;
            let make_payload = |action: OpenLocationAction| {
                let name = dlg.name.trim();
                OpenLocationOutcome::Submit {
                    url: trimmed_url.to_string(),
                    title: (!name.is_empty()).then(|| name.to_string()),
                    action,
                }
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(t("modals.open_url.stream_label")).small().weak());
                if ui
                    .add_enabled(can_stream, egui::Button::new(t("common.add")))
                    .on_hover_text(if is_yt && !ytdlp_ready {
                        t("modals.open_url.ytdlp_missing_warn")
                    } else {
                        t("modals.open_url.add_tip")
                    })
                    .clicked()
                {
                    outcome = Some(make_payload(OpenLocationAction::Add));
                }
                if ui
                    .add_enabled(can_stream, egui::Button::new(t("modals.open_url.add_play")))
                    .on_hover_text(if is_yt && !ytdlp_ready {
                        t("modals.open_url.ytdlp_missing_warn")
                    } else {
                        t("modals.open_url.add_play_tip")
                    })
                    .clicked()
                {
                    outcome = Some(make_payload(OpenLocationAction::AddAndPlay));
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(t("modals.open_url.download_label"))
                        .small()
                        .weak(),
                );
                let tip_disabled = if is_yt && !ytdlp_ready {
                    t("modals.open_url.ytdlp_missing_warn")
                } else {
                    t("modals.open_url.yt_only_tip")
                };
                if ui
                    .add_enabled(can_yt_dl, egui::Button::new(t("modals.open_url.download_add")))
                    .on_hover_text(if can_yt_dl {
                        t("modals.open_url.download_add_tip")
                    } else {
                        tip_disabled
                    })
                    .clicked()
                {
                    outcome = Some(make_payload(OpenLocationAction::DownloadAndAdd));
                }
                if ui
                    .add_enabled(
                        can_yt_dl,
                        egui::Button::new(t("modals.open_url.download_add_play")),
                    )
                    .on_hover_text(if can_yt_dl {
                        t("modals.open_url.download_add_play_tip")
                    } else {
                        tip_disabled
                    })
                    .clicked()
                {
                    outcome = Some(make_payload(OpenLocationAction::DownloadAddAndPlay));
                }
                if ui
                    .add_enabled(can_yt_dl, egui::Button::new(t("modals.open_url.download_play")))
                    .on_hover_text(if can_yt_dl {
                        t("modals.open_url.download_play_tip")
                    } else {
                        tip_disabled
                    })
                    .clicked()
                {
                    outcome = Some(make_payload(OpenLocationAction::DownloadAndPlay));
                }
            });

            if !ytdlp_ready || is_yt {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if !ytdlp_ready {
                        ui.label(
                            egui::RichText::new(t("modals.open_url.ytdlp_missing_warn"))
                                .small()
                                .color(tokens.danger),
                        );
                    } else if !mpv_available {
                        ui.label(
                            egui::RichText::new(t("modals.open_url.audio_only_no_mpv"))
                                .small()
                                .color(tokens.warn),
                        );
                    } else {
                        let summary = match ytdlp_cfg.effective_media_mode(mpv_available) {
                            YtdlpMediaMode::AudioOnly => tf(
                                "modals.open_url.mode_audio_summary",
                                &[("ext", ytdlp_cfg.audio_format.ext())],
                            ),
                            YtdlpMediaMode::VideoAndAudio => tf(
                                "modals.open_url.mode_video_summary",
                                &[("quality", ytdlp_quality_label(ytdlp_cfg.preferred_quality))],
                            ),
                        };
                        ui.label(
                            egui::RichText::new(summary)
                                .small()
                                .color(tokens.text_muted),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(t("modals.open_url.open_settings_btn")).clicked() {
                            outcome = Some(OpenLocationOutcome::OpenSettings);
                        }
                    });
                });
            }
        },
    );
    if outcome.is_some() || !open {
        dlg.open = false;
        dlg.cached_ytdlp_ready = None;
    } else {
        dlg.open = open;
    }
    outcome
}
