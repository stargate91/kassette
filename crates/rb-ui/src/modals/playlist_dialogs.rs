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

