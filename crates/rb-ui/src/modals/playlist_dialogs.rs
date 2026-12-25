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
    ("Genre", "%genre% HAS Rock"),
    ("Rating >= 4", "%rating% GREATER 3"),
    ("Unplayed", "%play_count% EQUAL 0"),
    ("Top Played", "%play_count% GREATER 5"),
    ("Lossless FLAC", "%codec% IS FLAC"),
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
        "Edit Autoplaylist"
    } else {
        "New Autoplaylist"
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
                ui.label("Name:");
                ui.add_sized(
                    [ui.available_width().max(120.0), 22.0],
                    egui::TextEdit::singleline(&mut dlg.name),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Query:");
                ui.add_sized(
                    [ui.available_width().max(120.0), 22.0],
                    egui::TextEdit::singleline(&mut dlg.query)
                        .hint_text("%genre% HAS Rock AND %rating% GREATER 3"),
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Insert:").small().weak());
                for &(label, snippet) in AUTOPLAYLIST_CHIPS {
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
                    ui.label(
                        egui::RichText::new(format!("Matches: {count} track(s)"))
                            .small()
                            .color(tokens.success),
                    );
                }
                Ok(None) => {
                    ui.label(egui::RichText::new("Enter a filter query.").small().weak());
                }
                Err(err) => {
                    ui.colored_label(tokens.danger, format!("Syntax error: {err}"));
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                let can_submit = !dlg.name.trim().is_empty() && matches!(valid, Ok(Some(_)));
                let btn_lbl = if is_edit { "Save" } else { "Create" };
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
        "Rename Playlist",
        &mut open,
        tokens,
        [320.0, 110.0],
        false,
        None,
        |ui| {
            ui.horizontal(|ui| {
                ui.label("Name:");
                let resp = ui.text_edit_singleline(&mut dlg.name);
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if enter && !dlg.name.trim().is_empty() {
                    result = Some((idx, dlg.name.trim().to_string()));
                }
            });
            ui.separator();
            let valid = !dlg.name.trim().is_empty();
            if ui.add_enabled(valid, egui::Button::new("Rename")).clicked() {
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
        "Open URL (HTTP Stream / YouTube)",
        &mut open,
        tokens,
        [510.0, 178.0],
        false,
        None,
        |ui| {
            ui.horizontal(|ui| {
                ui.label("URL:");
                ui.add_sized(
                    [ui.available_width().max(120.0), 20.0],
                    egui::TextEdit::singleline(&mut dlg.url)
                        .hint_text("https://www.youtube.com/watch?v=... or radio stream URL"),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Title (opt):");
                ui.add_sized(
                    [ui.available_width().max(120.0), 20.0],
                    egui::TextEdit::singleline(&mut dlg.name).hint_text("Optional Station Name"),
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
                ui.label(egui::RichText::new("Stream:").small().weak());
                if ui
                    .add_enabled(valid, egui::Button::new("Add"))
                    .on_hover_text("Add URL to playlist without starting playback")
                    .clicked()
                {
                    submitted = Some(make_payload(OpenLocationAction::Add));
                }
                if ui
                    .add_enabled(valid, egui::Button::new("Add & Play"))
                    .on_hover_text("Add URL to playlist and start streaming immediately")
                    .clicked()
                {
                    submitted = Some(make_payload(OpenLocationAction::AddAndPlay));
                }
            });
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Download:").small().weak());
                let tip_disabled = "Download actions are available for YouTube URLs";
                if ui
                    .add_enabled(is_yt, egui::Button::new("Download + Add"))
                    .on_hover_text(if is_yt {
                        "Download clip(s) to Download Folder and add local file to playlist"
                    } else {
                        tip_disabled
                    })
                    .clicked()
                {
                    submitted = Some(make_payload(OpenLocationAction::DownloadAndAdd));
                }
                if ui
                    .add_enabled(is_yt, egui::Button::new("Download + Add + Play"))
                    .on_hover_text(if is_yt {
                        "Download clip(s) to Download Folder, add to playlist, and play local file"
                    } else {
                        tip_disabled
                    })
                    .clicked()
                {
                    submitted = Some(make_payload(OpenLocationAction::DownloadAddAndPlay));
                }
                if ui
                    .add_enabled(is_yt, egui::Button::new("Download + Play"))
                    .on_hover_text(if is_yt {
                        "Download clip(s) to Download Folder and play without adding to playlist"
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

