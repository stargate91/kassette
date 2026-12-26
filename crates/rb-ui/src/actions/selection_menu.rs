use crate::KassetteApp;
use crate::actions::{QueueActions, ToolActions};
use crate::i18n::{t, tf};
use crate::modals::PrefTab;
use eframe::egui;
use rb_core::{Track, TrackId};

pub(crate) fn materialize_selection_tracks(app: &KassetteApp, sel_ids: &[TrackId]) -> Vec<Track> {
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

pub(crate) fn draw_selection_queue_items(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    queue: &mut QueueActions,
    sel_ids: &[TrackId],
    show_queue_mgmt: bool,
) {
    if ui.button(t("ctx_menu.add_to_queue")).clicked() {
        queue.queue_add = Some((sel_ids.to_vec(), false));
        ui.close();
    }
    if ui.button(t("ctx_menu.queue_next")).clicked() {
        queue.queue_add = Some((sel_ids.to_vec(), true));
        ui.close();
    }
    if show_queue_mgmt {
        let any_queued = sel_ids
            .iter()
            .any(|id| app.playback.queue_labels.contains_key(id));
        if any_queued && ui.button(t("ctx_menu.remove_from_queue")).clicked() {
            queue.queue_remove_ids.extend(sel_ids.iter().copied());
            ui.close();
        }
        if !app.playback.queue.is_empty() && ui.button(t("ctx_menu.flush_queue")).clicked() {
            queue.queue_flush = true;
            ui.close();
        }
    }
}

pub(crate) fn draw_selection_rg_verify_bpm(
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
    draw_bpm_scan_submenu(ui, tools, || materialize_selection_tracks(app, sel_ids));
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

pub(crate) fn draw_selection_batch_tools(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    tools: &mut ToolActions,
    sel_ids: &[TrackId],
    include_discogs: bool,
) {
    if ui.button(t("ctx_menu.file_ops")).clicked() {
        tools.open_file_ops = Some(materialize_selection_tracks(app, sel_ids));
        ui.close();
    }
    if ui.button(t("ctx_menu.masstagger")).clicked() {
        tools.open_masstagger = Some(materialize_selection_tracks(app, sel_ids));
        ui.close();
    }
    if include_discogs && ui.button(t("library.discogs_lookup")).clicked() {
        tools.open_discogs = Some(materialize_selection_tracks(app, sel_ids));
        ui.close();
    }
    if ui.button(t("ctx_menu.convert")).clicked() {
        tools.open_converter = Some(materialize_selection_tracks(app, sel_ids));
        ui.close();
    }
}

pub(crate) fn draw_bpm_scan_submenu(
    ui: &mut egui::Ui,
    tools: &mut ToolActions,
    build_tracks: impl FnOnce() -> Vec<Track>,
) {
    let mut selected_range = None;
    ui.menu_button(t("ctx_menu.detect_bpm"), |ui| {
        for (range, key) in [
            (rb_audio::BpmRange::Auto, "ctx_menu.bpm_auto"),
            (rb_audio::BpmRange::DnbJungle, "ctx_menu.bpm_dnb"),
            (rb_audio::BpmRange::TechnoHouse, "ctx_menu.bpm_techno"),
        ] {
            if ui.button(t(key)).clicked() {
                selected_range = Some(range);
                ui.close();
            }
        }
    });
    if let Some(range) = selected_range {
        tools.scan_bpm_tracks = Some((build_tracks(), range));
    }
}

pub(crate) fn draw_text_and_run_submenus(
    ui: &mut egui::Ui,
    app: &KassetteApp,
    tools: &mut ToolActions,
    build_tracks: impl FnOnce() -> Vec<Track>,
) {
    let mut picked_preset = None;
    let mut open_custom_text = false;
    ui.menu_button(t("ctx_menu.text_tools"), |ui| {
        for preset in &app.text_tool_presets {
            if ui.button(&preset.name).clicked() {
                picked_preset = Some(preset.clone());
                ui.close();
            }
        }
        ui.separator();
        if ui.button(t("ctx_menu.text_tools_edit")).clicked() {
            open_custom_text = true;
            ui.close();
        }
    });

    let mut picked_run = None;
    let mut open_run_prefs = false;
    ui.menu_button(t("ctx_menu.run_services"), |ui| {
        for entry in &app.run_services {
            if ui.button(&entry.name).clicked() {
                picked_run = Some(entry.clone());
                ui.close();
            }
        }
        ui.separator();
        if ui.button(t("ctx_menu.configure_run")).clicked() {
            open_run_prefs = true;
            ui.close();
        }
    });

    if let Some(preset) = picked_preset {
        tools.copy_text_preset = Some((preset, build_tracks()));
    } else if open_custom_text {
        tools.open_text_tools = Some(build_tracks());
    } else if let Some(entry) = picked_run {
        tools.run_service = Some((entry, build_tracks()));
    } else if open_run_prefs {
        tools.open_prefs_tab = Some(PrefTab::ExternalTools);
    }
}

