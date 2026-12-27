use crate::KassetteApp;
use crate::actions::ToolActions;
use crate::i18n::{t, tf};
use eframe::egui;
use rb_core::{Track, TrackId};

fn materialize_selection_tracks(app: &KassetteApp, sel_ids: &[TrackId]) -> Vec<Track> {
    sel_ids
        .iter()
        .filter_map(|id| app.get_track(*id).cloned())
        .collect()
}

fn format_tracks_batch_label(tracks: &[Track]) -> String {
    if tracks.len() == 1 {
        tracks[0]
            .tags
            .get_first("TITLE")
            .unwrap_or_else(|| t("ctx_menu.dr_single_track"))
            .to_string()
    } else {
        let count_s = tracks.len().to_string();
        tf("ctx_menu.dr_selected_tracks", &[("count", &count_s)])
    }
}

pub(crate) fn draw_selection_rg_and_verify(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    tools: &mut ToolActions,
    sel_ids: &[TrackId],
    include_dr: bool,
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
    if include_dr && ui.button(t("library.analyze_dr")).clicked() {
        let tracks = materialize_selection_tracks(app, sel_ids);
        let label = format_tracks_batch_label(&tracks);
        tools.analyze_dr_tracks = Some((label, tracks));
        ui.close();
    }
    if ui.button(t("ctx_menu.verify_integrity")).clicked() {
        let tracks = materialize_selection_tracks(app, sel_ids);
        let label = format_tracks_batch_label(&tracks);
        tools.verify_tracks = Some((label, tracks, false));
        ui.close();
    }
    if ui.button(t("ctx_menu.verify_transcodes")).clicked() {
        let tracks = materialize_selection_tracks(app, sel_ids);
        let label = format_tracks_batch_label(&tracks);
        tools.verify_tracks = Some((label, tracks, true));
        ui.close();
    }
}

pub(crate) fn draw_selection_spectrogram_and_compare(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    tools: &mut ToolActions,
    sel_ids: &[TrackId],
    include_abx: bool,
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
    if include_abx
        && sel_ids.len() == 2
        && ui.button(t("ctx_menu.abx_comparator")).clicked()
    {
        let tracks = materialize_selection_tracks(app, sel_ids);
        if tracks.len() == 2 {
            tools.open_abx = Some((tracks[0].clone(), tracks[1].clone()));
        }
        ui.close();
    }
    if sel_ids.len() == 2 && ui.button(t("ctx_menu.bit_compare")).clicked() {
        let tracks = materialize_selection_tracks(app, sel_ids);
        if tracks.len() == 2 {
            tools.bit_compare_tracks = Some((tracks[0].clone(), tracks[1].clone()));
        }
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

