use crate::i18n::{t, tf};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_core::Track;
use rb_titlefmt::QueryExpr;
use std::borrow::Borrow;

#[derive(Default)]
pub struct AutoplaylistDialog {
    pub open: bool,
    pub editing_playlist_idx: Option<usize>,
    pub name: String,
    pub query: String,
}

#[derive(Default)]
pub struct RenamePlaylistDialog {
    pub open: bool,
    pub playlist_idx: Option<usize>,
    pub name: String,
}

#[derive(Default)]
pub struct OpenLocationDialog {
    pub open: bool,
    pub url: String,
    pub name: String,
}

const AUTOPLAYLIST_CHIPS: &[(&str, &str)] = &[
    ("modals.autoplaylist.chip_genre", "%genre% HAS Rock"),
    ("modals.autoplaylist.chip_rating_4", "%rating% GREATER 3"),
    ("modals.autoplaylist.chip_unplayed", "%play_count% EQUAL 0"),
    ("modals.autoplaylist.chip_top_played", "%play_count% GREATER 5"),
    ("modals.autoplaylist.chip_flac", "%codec% IS FLAC"),
    ("AND", "AND"),
    ("OR", "OR"),
    ("NOT", "NOT"),
];

pub fn show_autoplaylist_dialog(
    ctx: &egui::Context,
    dlg: &mut AutoplaylistDialog,
    tracks: &[impl Borrow<Track>],
    tokens: &ThemeTokens,
) -> Option<(Option<usize>, String, String)> {
    if !dlg.open {
        return None;
    }
    let mut submitted = None;
    let mut open = dlg.open;
    let is_edit = dlg.editing_playlist_idx.is_some();
    let title = if is_edit {
        t("modals.autoplaylist.edit_title")
    } else {
        t("modals.autoplaylist.new_title")
    };
    super::show_themed_window(
        ctx,
        title,
        &mut open,
        tokens,
        [480.0, 230.0],
        true,
        Some("kassette_autoplaylist"),
        |ui| {
            ui.horizontal(|ui| {
                ui.label(t("modals.autoplaylist.name"));
                ui.add_sized(
                    [ui.available_width().max(120.0), 22.0],
                    egui::TextEdit::singleline(&mut dlg.name),
                );
            });
            ui.horizontal(|ui| {
                ui.label(t("modals.autoplaylist.query"));
                ui.add_sized(
                    [ui.available_width().max(120.0), 22.0],
                    egui::TextEdit::singleline(&mut dlg.query)
                        .hint_text("%genre% HAS Rock AND %rating% GREATER 3"),
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(t("modals.autoplaylist.insert")).small().weak());
                for &(label_or_key, snippet) in AUTOPLAYLIST_CHIPS {
                    let label = if label_or_key.contains('.') {
                        t(label_or_key)
                    } else {
                        label_or_key
                    };
                    if ui.small_button(label).clicked() {
                        if !dlg.query.is_empty() && !dlg.query.ends_with(' ') {
                            dlg.query.push(' ');
                        }
                        dlg.query.push_str(snippet);
                    }
                }
            });
            let valid = QueryExpr::parse(&dlg.query);
            match &valid {
                Ok(Some(expr)) => {
                    let count = tracks
                        .iter()
                        .map(Borrow::borrow)
                        .filter(|t| t.in_library && expr.matches(t))
                        .count();
                    let count_s = count.to_string();
                    ui.label(
                        egui::RichText::new(tf(
                            "modals.autoplaylist.matches",
                            &[("count", &count_s)],
                        ))
                        .small()
                        .color(tokens.success),
                    );
                }
                Ok(None) => {
                    ui.label(
                        egui::RichText::new(t("modals.autoplaylist.enter_query"))
                            .small()
                            .weak(),
                    );
                }
                Err(err) => {
                    let err_s = err.to_string();
                    ui.colored_label(
                        tokens.danger,
                        tf("modals.autoplaylist.syntax_error", &[("err", &err_s)]),
                    );
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                let can_submit = !dlg.name.trim().is_empty() && matches!(valid, Ok(Some(_)));
                let btn_lbl = if is_edit {
                    t("common.save")
                } else {
                    t("common.create")
                };
                if ui.add_enabled(can_submit, egui::Button::new(btn_lbl)).clicked() {
                    submitted = Some((
                        dlg.editing_playlist_idx,
                        dlg.name.trim().to_string(),
                        dlg.query.trim().to_string(),
                    ));
                }
            });
        });
    if submitted.is_some() || !open {
        dlg.open = false;
        dlg.editing_playlist_idx = None;
    } else {
        dlg.open = open;
    }
    submitted
}

pub fn show_rename_playlist_dialog(
    ctx: &egui::Context,
    dlg: &mut RenamePlaylistDialog,
    tokens: &ThemeTokens,
) -> Option<(usize, String)> {
    if !dlg.open {
        return None;
    }
    let Some(idx) = dlg.playlist_idx else {
        dlg.open = false;
        return None;
    };
    let mut result = None;
    let mut open = dlg.open;
    super::show_themed_window(
        ctx,
        t("modals.rename_playlist.title"),
        &mut open,
        tokens,
        [320.0, 110.0],
        false,
        None,
        |ui| {
            ui.horizontal(|ui| {
                ui.label(t("modals.rename_playlist.name"));
                let resp = ui.text_edit_singleline(&mut dlg.name);
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if enter && !dlg.name.trim().is_empty() {
                    result = Some((idx, dlg.name.trim().to_string()));
                }
            });
            ui.separator();
            let valid = !dlg.name.trim().is_empty();
            if ui
                .add_enabled(valid, egui::Button::new(t("common.rename")))
                .clicked()
            {
                result = Some((idx, dlg.name.trim().to_string()));
            }
        });
    if result.is_some() || !open {
        dlg.open = false;
        dlg.playlist_idx = None;
    } else {
        dlg.open = open;
    }
    result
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
        });
    if submitted.is_some() || !open {
        dlg.open = false;
    } else {
        dlg.open = open;
    }
    submitted
}

