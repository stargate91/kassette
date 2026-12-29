use crate::i18n::{t, tf, ytdlp_quality_label};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_services::ytdlp::{YtdlpConfig, YtdlpMediaMode};

#[derive(Default)]
pub struct OpenLocationDialog {
    pub open: bool,
    pub url: String,
    pub name: String,
    pub save_locally: bool,
    pub(crate) cached_ytdlp_ready: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenLocationAction {
    Add,
    AddAndPlay,
    DownloadAndAdd,
    DownloadAddAndPlay,
}

impl OpenLocationAction {
    pub fn is_download(self) -> bool {
        matches!(self, Self::DownloadAndAdd | Self::DownloadAddAndPlay)
    }

    pub fn wants_play(self) -> bool {
        matches!(self, Self::AddAndPlay | Self::DownloadAddAndPlay)
    }
}

pub enum OpenLocationOutcome {
    Submit {
        urls: Vec<String>,
        title: Option<String>,
        action: OpenLocationAction,
    },
    OpenSettings,
}

fn is_valid_http_url(url: &str) -> bool {
    url.strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .is_some_and(|rest| !rest.is_empty())
}

/// Parses one or more whitespace/newline-separated URLs, deduplicating in order.
/// Returns `(urls, all_valid)` where `all_valid` is true only if at least one URL was
/// present and every non-whitespace token is a valid `http://` or `https://` URL.
pub(crate) fn parse_location_urls(raw: &str) -> (Vec<String>, bool) {
    let mut urls = Vec::new();
    let mut all_valid = true;
    for tok in raw.split_whitespace() {
        if !is_valid_http_url(tok) {
            all_valid = false;
            continue;
        }
        if !urls.iter().any(|existing| existing == tok) {
            urls.push(tok.to_string());
        }
    }
    if urls.is_empty() {
        all_valid = false;
    }
    (urls, all_valid)
}

pub fn show_open_location_dialog(
    ctx: &egui::Context,
    dlg: &mut OpenLocationDialog,
    ytdlp_cfg: &YtdlpConfig,
    mpv_available: bool,
    tools_installing: bool,
    tokens: &ThemeTokens,
) -> Option<OpenLocationOutcome> {
    if !dlg.open {
        dlg.cached_ytdlp_ready = None;
        return None;
    }
    let ytdlp_ready = *dlg.cached_ytdlp_ready.get_or_insert_with(|| {
        rb_core::tools::find_existing_tool_binary("yt-dlp", Some(&ytdlp_cfg.ytdlp_path)).is_some()
    });
    let mut outcome = None;
    let mut open = dlg.open;
    super::show_themed_window(
        ctx,
        t("modals.open_url.title"),
        &mut open,
        tokens,
        [520.0, 238.0],
        false,
        None,
        |ui| {
            let (urls, all_valid) = parse_location_urls(&dlg.url);
            let is_multi = all_valid && urls.len() > 1;
            let has_input = !dlg.url.trim().is_empty();

            ui.horizontal(|ui| {
                ui.label(t("modals.open_url.url"));
                if is_multi {
                    ui.label(
                        egui::RichText::new(tf(
                            "modals.open_url.url_count",
                            &[("count", &urls.len().to_string())],
                        ))
                        .small()
                        .color(tokens.text_muted),
                    );
                } else if has_input && !all_valid {
                    ui.label(
                        egui::RichText::new(t("modals.open_url.invalid_line_warn"))
                            .small()
                            .color(tokens.danger),
                    );
                }
            });
            egui::ScrollArea::vertical()
                .max_height(84.0)
                .show(ui, |ui| {
                    ui.add_sized(
                        [ui.available_width().max(120.0), 76.0],
                        egui::TextEdit::multiline(&mut dlg.url)
                            .desired_rows(4)
                            .hint_text(t("modals.open_url.url_hint_multi")),
                    );
                });
            ui.add_enabled_ui(!is_multi, |ui| {
                ui.horizontal(|ui| {
                    ui.label(t("modals.open_url.title_opt"));
                    ui.add_sized(
                        [ui.available_width().max(120.0), 20.0],
                        egui::TextEdit::singleline(&mut dlg.name)
                            .hint_text(t("modals.open_url.title_hint")),
                    );
                });
            });
            ui.separator();

            let any_yt = all_valid && urls.iter().any(|u| rb_services::ytdlp::is_youtube_url(u));
            let can_stream = all_valid && !urls.is_empty() && (!any_yt || ytdlp_ready);
            let can_yt_dl = any_yt && ytdlp_ready;
            let make_payload = |action: OpenLocationAction| {
                let name = dlg.name.trim();
                OpenLocationOutcome::Submit {
                    urls: urls.clone(),
                    title: (!is_multi && !name.is_empty()).then(|| name.to_string()),
                    action,
                }
            };
            let save_dl = can_yt_dl && dlg.save_locally;
            let add_action = if save_dl {
                OpenLocationAction::DownloadAndAdd
            } else {
                OpenLocationAction::Add
            };
            let play_action = if save_dl {
                OpenLocationAction::DownloadAddAndPlay
            } else {
                OpenLocationAction::AddAndPlay
            };
            let disabled_tip = if any_yt && !ytdlp_ready {
                t("modals.open_url.ytdlp_missing_warn")
            } else {
                t("modals.open_url.yt_only_tip")
            };
            let count_str = urls.len().to_string();
            let add_label = if is_multi {
                tf("modals.open_url.add_count", &[("count", &count_str)])
            } else {
                t("common.add").to_string()
            };
            let add_tip = if any_yt && !ytdlp_ready {
                t("modals.open_url.ytdlp_missing_warn").to_string()
            } else if is_multi && save_dl {
                tf(
                    "modals.open_url.download_add_multi_tip",
                    &[("count", &count_str)],
                )
            } else if is_multi {
                tf("modals.open_url.add_multi_tip", &[("count", &count_str)])
            } else if save_dl {
                t("modals.open_url.download_add_tip").to_string()
            } else {
                t("modals.open_url.add_tip").to_string()
            };

            ui.horizontal(|ui| {
                ui.add_enabled(
                    can_yt_dl,
                    egui::Checkbox::new(&mut dlg.save_locally, t("modals.open_url.save_locally")),
                )
                .on_hover_text(if can_yt_dl {
                    t("modals.open_url.save_locally_tip")
                } else {
                    disabled_tip
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !is_multi
                        && ui
                            .add_enabled(can_stream, egui::Button::new(t("modals.open_url.add_play")))
                            .on_hover_text(if any_yt && !ytdlp_ready {
                                t("modals.open_url.ytdlp_missing_warn")
                            } else if save_dl {
                                t("modals.open_url.download_add_play_tip")
                            } else {
                                t("modals.open_url.add_play_tip")
                            })
                            .clicked()
                    {
                        outcome = Some(make_payload(play_action));
                    }
                    if ui
                        .add_enabled(can_stream, egui::Button::new(add_label))
                        .on_hover_text(add_tip)
                        .clicked()
                    {
                        outcome = Some(make_payload(add_action));
                    }
                });
            });

            if !ytdlp_ready || any_yt || tools_installing {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if tools_installing {
                        ui.label(
                            egui::RichText::new(t("modals.open_url.tools_downloading_note"))
                                .small()
                                .color(tokens.accent),
                        );
                    } else if !ytdlp_ready {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_location_urls_splits_lines_dedups_and_validates() {
        let (empty, valid) = parse_location_urls("   \n\t ");
        assert!(empty.is_empty());
        assert!(!valid);

        let (single, valid) = parse_location_urls("  https://www.youtube.com/watch?v=abc  ");
        assert!(valid);
        assert_eq!(single, vec!["https://www.youtube.com/watch?v=abc"]);

        let (multi, valid) = parse_location_urls(
            "https://youtu.be/aaa\n\nhttps://youtu.be/bbb\nhttps://youtu.be/aaa\nhttp://stream.example.com:8000/live",
        );
        assert!(valid);
        assert_eq!(
            multi,
            vec![
                "https://youtu.be/aaa",
                "https://youtu.be/bbb",
                "http://stream.example.com:8000/live",
            ]
        );

        let (partial, valid) = parse_location_urls("https://youtu.be/aaa\nnot_a_url");
        assert!(!valid);
        assert_eq!(partial, vec!["https://youtu.be/aaa"]);
    }
}
