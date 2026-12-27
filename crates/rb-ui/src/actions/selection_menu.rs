use crate::KassetteApp;
use crate::actions::ToolActions;
use crate::i18n::t;
use eframe::egui;
use rb_core::{Track, TrackId};

fn materialize_selection_tracks(app: &KassetteApp, sel_ids: &[TrackId]) -> Vec<Track> {
    sel_ids
        .iter()
        .filter_map(|id| app.get_track(*id).cloned())
        .collect()
}

pub(crate) fn draw_selection_replay_gain(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    tools: &mut ToolActions,
    sel_ids: &[TrackId],
) {
    if ui.button(t("ctx_menu.scan_rg_track")).clicked() {
        tools
            .scan_rg_tracks
            .extend(materialize_selection_tracks(app, sel_ids));
        ui.close();
    }
    if sel_ids.len() >= 2 && ui.button(t("library.scan_rg_album")).clicked() {
        tools.scan_album_rg_tracks = Some(materialize_selection_tracks(app, sel_ids));
        ui.close();
    }
}

pub(crate) fn draw_selection_spectrogram(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    tools: &mut ToolActions,
    sel_ids: &[TrackId],
) {
    if sel_ids.len() == 1
        && let Some(single) = materialize_selection_tracks(app, sel_ids)
            .into_iter()
            .next()
        && !single.is_stream()
        && ui.button(t("ctx_menu.spectrogram")).clicked()
    {
        tools.open_spectrogram = Some(single);
        ui.close();
    }
}

pub(crate) fn draw_open_containing_folder_button(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    tools: &mut ToolActions,
    sel_ids: &[TrackId],
) {
    if let Some(first_local) = sel_ids
        .iter()
        .filter_map(|id| app.get_track(*id))
        .find(|t| !t.is_stream())
        && ui.button(t("ctx_menu.open_containing_folder")).clicked()
    {
        tools.open_containing_folder = Some(first_local.path.clone());
        ui.close();
    }
}

