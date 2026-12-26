use crate::i18n::t;
use crate::theme::ThemeTokens;
use eframe::egui;

#[derive(Default)]
pub struct OpenLocationDialog {
    pub open: bool,
    pub url: String,
    pub name: String,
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

pub fn show_open_location_dialog(
    ctx: &egui::Context,
    dlg: &mut OpenLocationDialog,
    tokens: &ThemeTokens,
) -> Option<(String, Option<String>, OpenLocationAction)> {
    if !dlg.open {
        return None;
    }
    let mut submitted = None;
    let mut open = dlg.open;
    super::show_themed_window(
        ctx,
        t("modals.open_url.title"),
        &mut open,
        tokens,
        [510.0, 178.0],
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
            let make_payload = |action: OpenLocationAction| {
                let name = dlg.name.trim();
                (
                    trimmed_url.to_string(),
                    (!name.is_empty()).then(|| name.to_string()),
                    action,
                )
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(t("modals.open_url.stream_label")).small().weak());
                if ui
                    .add_enabled(valid, egui::Button::new(t("common.add")))
                    .on_hover_text(t("modals.open_url.add_tip"))
                    .clicked()
                {
                    submitted = Some(make_payload(OpenLocationAction::Add));
                }
                if ui
                    .add_enabled(valid, egui::Button::new(t("modals.open_url.add_play")))
                    .on_hover_text(t("modals.open_url.add_play_tip"))
                    .clicked()
                {
                    submitted = Some(make_payload(OpenLocationAction::AddAndPlay));
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(t("modals.open_url.download_label"))
                        .small()
                        .weak(),
                );
                let tip_disabled = t("modals.open_url.yt_only_tip");
                if ui
                    .add_enabled(is_yt, egui::Button::new(t("modals.open_url.download_add")))
                    .on_hover_text(if is_yt {
                        t("modals.open_url.download_add_tip")
                    } else {
                        tip_disabled
                    })
                    .clicked()
                {
                    submitted = Some(make_payload(OpenLocationAction::DownloadAndAdd));
                }
                if ui
                    .add_enabled(
                        is_yt,
                        egui::Button::new(t("modals.open_url.download_add_play")),
                    )
                    .on_hover_text(if is_yt {
                        t("modals.open_url.download_add_play_tip")
                    } else {
                        tip_disabled
                    })
                    .clicked()
                {
                    submitted = Some(make_payload(OpenLocationAction::DownloadAddAndPlay));
                }
                if ui
                    .add_enabled(is_yt, egui::Button::new(t("modals.open_url.download_play")))
                    .on_hover_text(if is_yt {
                        t("modals.open_url.download_play_tip")
                    } else {
                        tip_disabled
                    })
                    .clicked()
                {
                    submitted = Some(make_payload(OpenLocationAction::DownloadAndPlay));
                }
            });
        },
    );
    if submitted.is_some() || !open {
        dlg.open = false;
    } else {
        dlg.open = open;
    }
    submitted
}

